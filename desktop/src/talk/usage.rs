//! Cuánto llevan la conversación y la cuenta: el anillo junto a la caja y su menú, con el contexto, la cuota y los tokens.
use std::f32::consts::TAU;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::format::{format_clock, format_day_month, format_number, format_tokens, format_weekday, get_time_format};
use trex_engine::chat::models::{context_percent, context_tokens_label, shown_usage};
use trex_engine::chat::plan_usage::{extra_label, headline_window, reset_label, usage_window_state, PlanUsage, PlanWindow, UsageSeverity};
use trex_engine::chat::state::ContextUsage;
use trex_engine::chat::token_usage::{cache_hit_rate, cache_hit_rate_label, cost_kind, cost_label, new_tokens, ApiUsage};
use trex_engine::session::Provider;

use super::composer::Composer;
use super::menus::Menu;
use crate::accounts::Wanted;
use crate::clock::now;
use crate::git::branches::{Branches, Leave};
use crate::home::product;
use crate::look::{icon, Look, MONO};
use crate::ui::{chevron, entry, icon_button, leads, menu_head, off, press, rule, scratch, tip, tip_closed, u, Pressable};

fn percent_label(percent: f64) -> String { if percent > 0. && percent < 1. { "<1 %".into() } else { format!("{} %", percent.round()) } }

fn severity_of(percent: Option<f64>) -> UsageSeverity { match percent { Some(percent) if percent >= 90. => UsageSeverity::Critical, Some(percent) if percent >= 70. => UsageSeverity::Warning, _ => UsageSeverity::Normal } }
fn rank(severity: UsageSeverity) -> u8 { match severity { UsageSeverity::Normal => 0, UsageSeverity::Warning => 1, UsageSeverity::Critical => 2 } }
fn severity_ink(severity: UsageSeverity, usual: Hsla, look: Look) -> Hsla { match severity { UsageSeverity::Normal => usual, UsageSeverity::Warning => look.warn, UsageSeverity::Critical => look.danger } }

/// La ventana que antes se agota: una secundaria puede llegar al límite aunque la principal vaya bien.
fn limiting(plan: Option<&PlanUsage>, now: u64) -> Option<(&PlanWindow, f64, UsageSeverity)> {
    let read = |window: &'_ PlanWindow| { let state = usage_window_state(window, now); (state.percent, state.severity) };
    let first = headline_window(plan);
    plan?.windows.iter().fold(first, |best, window| match best {
        Some(best) if { let ((percent, severity), (most, worst)) = (read(window), read(best)); (rank(severity), percent) <= (rank(worst), most) } => Some(best),
        _ => Some(window),
    }).map(|window| { let (percent, severity) = read(window); (window, percent, severity) })
}

/// Cuándo se reinicia, en corto: «en 3 h 20 min», «jue 18:59», «7 ene 18:59».
pub fn reset_short(at: u64, now: u64) -> String {
    let minutes = ((at as f64 - now as f64) / 60_000.).round() as i64;
    match minutes {
        ..=0 => "ahora".into(),
        1..=59 => format!("en {minutes} min"),
        60..=1439 => match minutes % 60 { 0 => format!("en {} h", minutes / 60), rest => format!("en {} h {rest} min", minutes / 60) },
        1440..=10_079 => format!("{} {}", format_weekday(at).chars().take(3).collect::<String>(), format_clock(at)),
        _ => format!("{} {}", format_day_month(at), format_clock(at)),
    }
}

/// Un círculo de rayas que se llena. `from` y `long` son las de cada raya, en la medida del dibujo.
#[expect(clippy::too_many_arguments, reason = "todo sale de dibujar una vez")]
fn ring(size: f32, count: usize, percent: f64, from: f32, long: f32, stroke: f32, ink: Hsla, empty: Hsla) -> impl IntoElement {
    let filled = if percent > 0. { ((count as f64 * percent / 100.).round() as usize).max(1) } else { 0 };
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (center, scale) = (bounds.center(), bounds.size.width / size);
        for tick in 0..count {
            let (sin, cos) = (TAU * tick as f32 / count as f32).sin_cos();
            let at = |far: f32| point(center.x + scale * (far * sin), center.y - scale * (far * cos));
            let mut path = PathBuilder::stroke(scale * stroke);
            path.move_to(at(size / 2. - from));
            path.line_to(at(size / 2. - from - long));
            if let Ok(path) = path.build() { window.paint_path(path, if tick < filled { ink } else { empty }); }
        }
    }).size(u(size))
}

/// Lo que se sabe del uso de un chat.
struct Reading { usage: Option<ContextUsage>, plan: Option<PlanUsage>, api: Option<ApiUsage>, cost: Option<String>, provider: Provider, busy: bool, compacts: bool, auto_at: Option<u64>, controls: Option<(bool, Option<String>)> }

impl Reading {
    fn supports_compact(&self) -> bool { self.usage.is_some() && self.compacts }
}

impl Composer {
    fn reading(&self, cx: &App) -> Reading {
        let chat = self.chat.read(cx);
        let state = &chat.talk.state;
        let api = state.api_usage.clone();
        let partial = api.as_ref().is_some_and(|api| api.cost_usd.is_some() && api.cost_partial);
        Reading { usage: shown_usage(state), plan: state.plan.clone(), cost: cost_label(api.as_ref().and_then(|api| api.cost_usd).or(state.cost_usd)).map(|cost| if partial { format!("{cost} (parcial)") } else { cost }), api, provider: chat.provider, busy: chat.talk.working(),
            compacts: chat.talk.extras.supports_compact.unwrap_or(matches!(chat.provider, Provider::Claude | Provider::Codex)), auto_at: chat.talk.auto_compact_at, controls: chat.talk.extras.usage.as_ref().map(|usage| (usage.loading, usage.error.clone())) }
    }

    pub(super) fn usage_menu(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let reading = self.reading(cx);
        let percent = context_percent(reading.usage.as_ref());
        let now = now();
        let limit = limiting(reading.plan.as_ref(), now);
        // El anillo mide el contexto; el color avisa también si se agota una cuota.
        let worst = [severity_of(percent), limit.map_or(UsageSeverity::Normal, |(.., severity)| severity)].into_iter().max_by_key(|severity| rank(*severity)).unwrap_or(UsageSeverity::Normal);
        let context = reading.usage.as_ref().map_or("Contexto: no disponible".to_string(), |usage| format!("Contexto: {} · {}", percent.map_or("porcentaje no disponible".into(), percent_label), context_tokens_label(usage)));
        let plan = reading.plan.as_ref().filter(|plan| !plan.windows.is_empty()).map(|plan| format!("Uso del plan: {}", plan.windows.iter().map(|window| format!("{}: {}", window.label, percent_label(usage_window_state(window, now).percent))).collect::<Vec<_>>().join(" · ")));
        let branch = self.repo.read(cx).branch.as_ref().map(|branch| format!("Rama de Git: {branch}"));
        let said = [Some(context), plan, branch].into_iter().flatten().collect::<Vec<_>>().join("\n");
        let open = matches!(self.menu, Some(Menu::Usage | Menu::Context | Menu::Plan | Menu::Tokens | Menu::Branches));
        let trigger = tip_closed(press("uso", format!("Uso y contexto: {said}"), look), said, open).size(u(36.)).justify_center().rounded(u(12.)).hover(move |button| button.bg(look.hover))
            .child(ring(24., 30, percent.or(limit.map(|(_, percent, _)| percent)).unwrap_or(0.), 2.2, 2.15, 1.26, severity_ink(worst, look.accent_strong, look), look.text.opacity(0.27)));
        self.popover("menu-uso", &[Menu::Usage, Menu::Context, Menu::Plan, Menu::Tokens, Menu::Branches], 342., trigger, true, Self::usage_page, look, cx)
    }

    fn compact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.done(window, cx);
        if !self.run("compact", "", cx) { self.deliver(json!({ "do": "write", "message": { "text": "/compact" } }), None, window, cx); }
    }

    fn compact_button(&self, reading: &Reading, look: Look, cx: &mut Context<Self>) -> Option<Pressable> {
        let busy = reading.busy;
        reading.supports_compact().then(|| off(entry("resumir", Some("compact"), "Resumir chat", look).child(div().flex_1().flex().justify_end().font_family(MONO).font_weight(FontWeight::NORMAL).text_size(u(12.)).text_color(look.muted).child("/compact")), busy)
            .when(!busy, |button| button.on_click(cx.listener(|composer, _, window, cx| composer.compact(window, cx)))))
    }

    /// Las ramas del repositorio, sin salir del menú de uso.
    fn show_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.branches.get_or_insert_with(|| {
            let menu = cx.new(|cx| Branches::new(self.repo.clone(), true, window, cx));
            cx.subscribe_in(&menu, window, |composer, _, leave: &Leave, window, cx| match leave { Leave::Back => composer.open(Menu::Usage, cx), Leave::Close => composer.done(window, cx) }).detach();
            menu
        }).clone();
        menu.update(cx, |menu, cx| menu.open(window, cx));
        self.open(Menu::Branches, cx);
    }

    fn branch_button(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let branch = self.repo.read(cx).branch.clone()?;
        Some(tip(press("ver-ramas", format!("Rama de Git: {branch}. Ver ramas"), look), branch.clone()).min_w_0().max_w(relative(0.42)).gap(u(6.)).mr(u(4.)).p(u(6.)).rounded(u(8.)).text_color(look.muted).font_family(MONO).text_size(u(12.)).font_weight(FontWeight::NORMAL).hover(move |button| button.bg(look.hover).text_color(look.text))
            .child(icon("branch", 14.)).child(div().min_w_0().truncate().child(branch)).child(icon("chevron", 11.).with_transformation(Transformation::rotate(percentage(0.25))))
            .on_click(cx.listener(|composer, _, window, cx| composer.show_branches(window, cx))).into_any_element())
    }

    fn usage_page(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let (Some(Menu::Branches), Some(menu)) = (self.menu, &self.branches) { return menu.clone().into_any_element(); }
        let reading = self.reading(cx);
        let page = self.menu.unwrap_or(Menu::Usage);
        let title = match page { Menu::Context => "Contexto", Menu::Plan => "Uso del plan", Menu::Tokens => "Tokens del chat", _ => "Uso y contexto" };
        let back = (page != Menu::Usage).then(|| self.back_button("volver-a-uso", Menu::Usage, look, cx));
        let refresh = reading.controls.as_ref().map(|(loading, _)| {
            let stuck = *loading || reading.busy;
            if *loading { return div().size(u(28.)).flex().items_center().justify_center().child(scratch("leyendo-uso", 14., look.muted, window, cx)).into_any_element(); }
            off(icon_button("actualizar-uso", "refresh", "Actualizar uso", 28., look), stuck).when(!stuck, |button| button.on_click(cx.listener(|composer, _, _, cx| composer.act(json!({ "do": "refreshUsage" }), cx)))).into_any_element()
        });
        let branch = if page == Menu::Usage { self.branch_button(look, cx) } else { None };
        let head = menu_head(title, back, branch.into_iter().chain(refresh).collect(), self.close_button("cerrar-uso", "Cerrar uso y contexto", look, cx), look);
        let failed = reading.controls.as_ref().and_then(|(_, error)| error.clone()).map(|error| note(format!("No se pudo actualizar el uso: {error} Se conserva la última lectura."), look).text_color(look.danger));
        let body = match page {
            Menu::Context => self.context_page(&reading, look, cx),
            Menu::Plan => plan_page(&reading, look),
            Menu::Tokens => tokens_page(&reading, look, window, cx),
            _ => self.dials(&reading, look, cx),
        };
        div().id("uso-abierto").role(Role::Dialog).aria_label(title).flex().flex_col().child(head).children(failed).child(body).into_any_element()
    }

    fn dials(&self, reading: &Reading, look: Look, cx: &mut Context<Self>) -> Div {
        let now = now();
        let percent = context_percent(reading.usage.as_ref());
        let limit = limiting(reading.plan.as_ref(), now);
        let caption = match &reading.usage {
            None => "Sin medición".to_string(),
            Some(usage) if usage.measured == Some(false) => "Sin medición".to_string(),
            Some(usage) => usage.window.map_or_else(|| context_tokens_label(usage), |window| format!("{} / {}", format_tokens(usage.used), format_tokens(window))),
        };
        let context = dial("Contexto", percent, severity_of(percent), look.accent, div().child(caption), look).on_click(cx.listener(|composer, _, _, cx| composer.open(Menu::Context, cx)));
        let plan = reading.plan.as_ref().map(|plan| {
            let (label, percent, severity, resets) = match limit { Some((window, percent, severity)) => (if window.label == "Semana" { "Cuota semanal".to_string() } else { window.label.clone() }, Some(percent), severity, window.resets_at), None => ("Plan".into(), None, UsageSeverity::Normal, None) };
            let caption = match resets { Some(at) => div().flex().items_center().gap(u(4.)).child(icon("history", 13.)).child(reset_short(at, now)), None => div().child(plan.plan.clone().unwrap_or_else(|| product(reading.provider).into())) };
            dial(label, percent, severity, look.muted, caption, look).on_click(cx.listener(|composer, _, _, cx| composer.open(Menu::Plan, cx)))
        });
        let tokens = (reading.api.is_some() || reading.cost.is_some()).then(|| {
            let value = reading.cost.clone().unwrap_or_else(|| new_tokens(reading.api.as_ref()).map_or("Sin datos".into(), |tokens| format!("{} nuevos", format_tokens(tokens))));
            entry("tokens", Some("bars"), "Tokens del chat", look).child(leads(value, look)).on_click(cx.listener(|composer, _, _, cx| composer.open(Menu::Tokens, cx)))
        });
        let compact = self.compact_button(reading, look, cx);
        let account = match reading.plan.as_ref().and_then(|plan| plan.plan.as_ref()) { Some(plan) => format!("{} · {plan}", product(reading.provider)), None => product(reading.provider).into() };
        let accounts = entry("cuentas", Some("profiles"), "Cuentas", look).child(leads(account, look)).on_click(cx.listener(|composer, _, window, cx| { composer.done(window, cx); let chat = composer.chat.read(cx).id.clone(); cx.set_global(Wanted(chat)); }));
        div().flex().flex_col().child(div().flex().gap(u(4.)).pt(u(4.)).pb(u(3.)).child(context).when(plan.is_some(), |row| row.child(div().w(px(1.)).my(u(14.)).bg(look.border))).children(plan)).child(rule(look)).children(compact).children(tokens).child(accounts)
    }

    fn context_page(&self, reading: &Reading, look: Look, cx: &mut Context<Self>) -> Div {
        let Some(usage) = &reading.usage else { return note("El proveedor aún no ha informado del contexto.", look) };
        let (percent, measured, name) = (context_percent(Some(usage)), usage.measured != Some(false), product(reading.provider));
        let ink = severity_ink(severity_of(percent), look.accent, look);
        let shown = if !measured { "Sin medición".into() } else { percent.map_or_else(|| format_tokens(usage.used), percent_label) };
        let shades = [look.muted, look.dim, look.strong, look.app.blend(look.text.opacity(0.65)), look.app.blend(look.text.opacity(0.4)), look.app.blend(look.text.opacity(0.25))];
        let mut parts: Vec<(SharedString, u64, Hsla)> = usage.parts.iter().enumerate().map(|(at, part)| (part.name.clone().into(), part.tokens, shades[at % shades.len()])).collect();
        let fixed: u64 = usage.parts.iter().map(|part| part.tokens).sum();
        parts.push((if usage.parts.is_empty() { "Conversación" } else { "Mensajes" }.into(), usage.used.saturating_sub(fixed), ink));
        let window = usage.window.filter(|window| *window > 0 && measured);
        let reserve = usage.reserve.filter(|reserve| *reserve > 0 && window.is_some());
        let share = |tokens: u64| relative(window.map_or(0., |window| (tokens as f32 / window as f32).min(1.)));
        let line = |color: Option<Hsla>, name: SharedString, tokens: u64| div().flex().items_center().gap(u(8.)).text_color(look.muted).child(div().flex_none().size(u(8.)).rounded(u(3.)).when_some(color, |dot, color| dot.bg(color)).when(color.is_none(), |dot| dot.border_1().border_color(look.text.opacity(0.24))))
            .child(div().flex_1().min_w_0().truncate().child(name)).child(div().font_family(MONO).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(if color.is_some() { look.text } else { look.dim }).child(format_tokens(tokens)));
        let mut lines: Vec<Div> = if measured { parts.iter().map(|(name, tokens, color)| line(Some(*color), name.clone(), *tokens)).collect() } else { Vec::new() };
        if let Some(reserve) = reserve { lines.push(line(None, "Reserva para resumir".into(), reserve)); }
        if let Some(window) = window { lines.push(line(None, "Libre".into(), window.saturating_sub(usage.used + reserve.unwrap_or(0)))); }
        div().flex().flex_col().pb(u(6.))
            .child(div().flex().flex_wrap().items_baseline().gap(u(8.)).px(u(10.)).pb(u(10.)).child(div().text_size(u(20.)).font_weight(FontWeight::SEMIBOLD).text_color(if ink == look.accent { look.text } else { ink }).child(shown)).child(div().text_size(u(12.)).text_color(look.muted).child(context_tokens_label(usage))))
            .when(window.is_some(), |page| page.child(div().mx(u(10.)).mb(u(12.)).h(u(6.)).flex().gap(px(1.)).rounded_full().overflow_hidden().bg(look.text.opacity(0.08)).children(parts.iter().filter(|(_, tokens, _)| *tokens > 0).map(|(_, tokens, color)| div().h_full().flex_none().min_w(px(2.)).w(share(*tokens)).bg(*color)))
                .children(reserve.map(|reserve| div().ml_auto().h_full().flex_none().w(share(reserve)).bg(look.text.opacity(0.18))))))
            .child(div().flex().flex_col().gap(u(6.)).px(u(10.)).pb(u(10.)).text_size(u(12.)).children(lines))
            .children(Some(context_notes(usage, name, reading.compacts, reading.auto_at)).filter(|notes| !notes.is_empty()).map(|notes| note(notes, look)))
            .children(self.compact_button(reading, look, cx))
    }
}

/// Lo que conviene saber del contexto: cuándo se resume solo y qué no se pudo medir.
fn context_notes(usage: &ContextUsage, product: &str, compacts: bool, auto_at: Option<u64>) -> String {
    let measured = usage.measured != Some(false);
    let window = usage.window.filter(|window| *window > 0);
    let reserve = usage.reserve.filter(|reserve| *reserve > 0 && measured);
    let own = window.map(|window| window.saturating_sub(reserve.unwrap_or(0)));
    // El umbral de Ajustes solo cambia algo si queda por debajo de donde el asistente resume por sí mismo.
    let chosen = auto_at.filter(|at| compacts && *at > 0 && own.is_none_or(|own| *at < own));
    let summary = match (chosen, window, reserve) {
        (Some(at), ..) => Some(format!("Al llegar a {}, {product} resume la conversación por sí solo: es el umbral que elegiste en Ajustes.", format_tokens(at))),
        (None, Some(window), Some(reserve)) if compacts => Some(format!("Al llegar a {}, {product} resume la conversación por sí solo.", format_tokens(window.saturating_sub(reserve)))),
        (None, Some(_), None) if compacts => Some(format!("{product} resume la conversación por sí solo cuando se acerca al límite.")),
        _ => None,
    };
    [(!measured).then(|| "El uso se mostrará cuando el proveedor informe los tokens.".to_string()), window.is_none().then(|| "El proveedor no informó el límite de contexto de este modelo.".to_string()),
        (measured && product == "Trex CLI").then(|| "Contexto medido en la última solicitud.".to_string()), summary,
        usage.total.filter(|total| *total > 0).map(|total| format!("{} tokens procesados en toda la conversación.", format_tokens(total)))].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

fn note(text: impl Into<SharedString>, look: Look) -> Div { div().px(u(10.)).py(u(8.)).border_t_1().border_color(look.border).text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child(text.into()) }

fn dial(label: impl Into<SharedString>, percent: Option<f64>, severity: UsageSeverity, usual: Hsla, caption: Div, look: Look) -> Pressable {
    let label = label.into();
    let said = percent.map_or("sin datos".into(), percent_label);
    let face = match percent {
        Some(percent) => div().flex().items_baseline().child(if percent > 0. && percent < 1. { "<1".to_string() } else { percent.round().to_string() }).child(div().text_size(u(17.)).child("\u{202f}%")),
        None => div().child("—"),
    };
    press(SharedString::from(format!("medidor-{label}")), format!("{label}: {said}"), look).flex_1().min_w_0().flex_col().gap(u(3.)).px(px(1.)).py(u(7.)).rounded(u(12.)).hover(move |dial| dial.bg(look.hover))
        .child(div().relative().size(u(84.)).mb(u(6.)).flex().items_center().justify_center().child(div().absolute().top_0().left_0().child(ring(84., 48, percent.unwrap_or(0.), 2.8, 6.4, 2.35, severity_ink(severity, usual, look), look.text.opacity(0.16))))
            .child(face.text_size(u(23.)).font_weight(FontWeight::SEMIBOLD).text_color(severity_ink(severity, look.text, look))))
        .child(div().text_size(u(14.)).font_weight(FontWeight::MEDIUM).child(label)).child(div().text_size(u(12.)).text_color(look.muted).child(caption))
}

fn plan_page(reading: &Reading, look: Look) -> Div {
    let Some(plan) = &reading.plan else { return note("Sin datos de cuota.", look) };
    let now = now();
    let account = match &plan.plan { Some(name) => format!("{} · {name}", product(reading.provider)), None => product(reading.provider).into() };
    let extras = [extra_label(plan.extra.as_ref()), (plan.reset_credits > 0.).then(|| format!("{} {}", format_number(plan.reset_credits), if plan.reset_credits == 1. { "reinicio gratuito disponible" } else { "reinicios gratuitos disponibles" }))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    div().flex().flex_col().pb(u(6.)).child(div().px(u(10.)).pb(u(4.)).text_size(u(12.)).text_color(look.muted).child(account))
        .when(plan.windows.is_empty(), |page| page.child(div().px(u(10.)).py(u(8.)).text_size(u(12.)).text_color(look.dim).child("Sin datos de cuota.")))
        .child(div().flex().flex_col().gap(u(12.)).px(u(10.)).pt(u(6.)).pb(u(12.)).children(plan.windows.iter().map(|window| {
            let state = usage_window_state(window, now);
            div().flex().flex_col().gap(u(4.)).child(div().flex().items_baseline().justify_between().gap(u(10.)).text_size(u(12.)).text_color(look.muted).child(div().min_w_0().child(window.label.clone())).child(div().flex_none().font_family(MONO).font_weight(FontWeight::MEDIUM).text_color(severity_ink(state.severity, look.text, look)).child(percent_label(state.percent))))
                .child(div().h(u(5.)).rounded_full().overflow_hidden().bg(look.text.opacity(0.09)).child(div().h_full().rounded_full().w(relative(if state.percent > 0. { (state.percent as f32 / 100.).clamp(0.02, 1.) } else { 0. })).bg(severity_ink(state.severity, look.muted, look))))
                .children(reset_label(window.resets_at, now, get_time_format()).map(|reset| div().text_size(u(11.)).text_color(look.dim).child(reset)))
        }))).when(!extras.is_empty(), |page| page.child(note(extras, look)))
}

fn tokens_page(reading: &Reading, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let explains = window.use_keyed_state("como-se-calcula", cx, |_, _| false);
    let open = *explains.read(cx);
    let cost = reading.cost.as_ref().map(|cost| div().flex().gap(u(4.)).px(u(10.)).pt(u(4.)).text_size(u(12.)).text_color(look.muted).child(format!("{} ·", cost_kind(reading.api.as_ref()))).child(div().font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(cost.clone())));
    let Some(api) = &reading.api else { return div().flex().flex_col().pb(u(6.)).child(note("Sin datos de tokens.", look)).children(cost) };
    let rate = cache_hit_rate_label(cache_hit_rate(Some(api)));
    let rows = [("Tokens nuevos", new_tokens(Some(api))), ("Entrada", api.input_tokens), ("Salida", api.output_tokens), ("Razonamiento", api.reasoning_tokens), ("Lectura de caché", api.cached_read_tokens), ("Escritura de caché", api.cached_write_tokens), ("Total procesado", api.total_tokens), ("Intentos de API", api.requests)]
        .into_iter().filter_map(|(label, value)| Some((label, format_number(value? as f64)))).chain(rate.clone().map(|rate| ("Aciertos de caché", rate)));
    let how = format!("Los tokens nuevos incluyen la entrada sin caché, la salida y la escritura de caché. Las lecturas reutilizan contenido anterior.{}", if rate.is_some() { " Los aciertos indican qué parte de la entrada vino de caché en las solicitudes con datos." } else { "" });
    div().flex().flex_col().pb(u(6.)).child(div().flex().flex_col().gap(u(7.)).px(u(10.)).pb(u(6.)).text_size(u(12.)).children(rows.map(|(label, value)| div().flex().justify_between().gap(u(16.)).child(div().text_color(look.muted).child(label)).child(div().flex_none().font_weight(FontWeight::MEDIUM).child(value)))))
        .when(api.partial, |page| page.child(note("Consumo parcial. Faltan contadores del proveedor.", look)))
        .child(press("calculo", "Cómo se calcula", look).aria_expanded(open).gap(u(6.)).mx(u(4.)).px(u(6.)).py(u(6.)).rounded(u(8.)).text_size(u(12.)).text_color(look.muted).hover(move |button| button.bg(look.hover)).child(chevron(open, 11., look.dim)).child("Cómo se calcula").on_click(move |_, _, cx| explains.update(cx, |open, cx| { *open = !*open; cx.notify(); })))
        .when(open, |page| page.child(div().px(u(10.)).pb(u(6.)).text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).child(how))).children(cost)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn window(label: &str, percent: f64, headline: bool) -> PlanWindow {
        serde_json::from_value(json!({ "id": label, "label": label, "percent": percent, "resetsAt": 10_000_000_000_u64, "severity": if percent >= 90. { "critical" } else { "normal" }, "headline": headline })).unwrap()
    }

    #[test]
    fn the_window_that_runs_out_first_is_the_one_shown() {
        let plan = |windows| PlanUsage { plan: None, windows, extra: None, reset_credits: 0. };
        let shown = |plan: &PlanUsage| limiting(Some(plan), 0).map(|(window, ..)| window.label.clone());
        assert_eq!(shown(&plan(vec![window("5 h", 20., true), window("Semana", 95., false)])).as_deref(), Some("Semana"));
        assert_eq!(shown(&plan(vec![window("5 h", 40., true), window("Semana", 30., false)])).as_deref(), Some("5 h"));
        assert_eq!(shown(&plan(vec![])), None);
    }

    #[test]
    fn the_chosen_threshold_only_counts_below_the_assistants_own() {
        let usage = ContextUsage { used: 10_000, window: Some(200_000), measured: None, parts: Vec::new(), reserve: Some(30_000), total: None };
        assert!(context_notes(&usage, "Claude Code", true, Some(100_000)).contains("umbral que elegiste"));
        assert!(!context_notes(&usage, "Claude Code", true, Some(190_000)).contains("umbral que elegiste"));
        assert_eq!(context_notes(&usage, "Antigravity", false, Some(100_000)), "");
    }

    #[test]
    fn the_reset_is_told_in_short() {
        assert_eq!([0, 59 * 60_000, 60 * 60_000, 200 * 60_000].map(|at| reset_short(at, 0)), ["ahora", "en 59 min", "en 1 h", "en 3 h 20 min"]);
    }
}
