//! La pestaña «Uso» de la barra derecha: un anillo por cuenta y, al elegir una, sus límites. De `AccountSummary.tsx` y su `.css`.
use std::collections::HashMap;
use std::f32::consts::TAU;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::plan_usage::{extra_label, usage_window_state, PaceTone, PlanWindow, UsageSeverity};
use trex_engine::Provider;

use super::{accounts, ago, blend, credits, ledger, panel, ticking, Account, Accounts, Ledger, FRESH, STALE};
use crate::chat::Chat;
use crate::clock::now;
use crate::home::{emblem, Home};
use crate::look::{icon, Icon, Look};
use crate::talk::usage::reset_short;
use crate::ui::{chevron, press, scratch, tip, u, Pressable};

pub struct Summary { home: Entity<Home>, ledger: Entity<Ledger>, chosen: Option<String>, help: bool, back: FocusHandle, rows: HashMap<String, FocusHandle>, first: FocusHandle, scroll: ScrollHandle, _clock: Task<()> }

/// «Sesión de 5 h» en vez de «Sesión (5 h)».
fn short(window: &PlanWindow) -> String { match window.label.split_once(" (5 h)") { Some((before, after)) if before.eq_ignore_ascii_case("sesión") => format!("{before} de 5 h{after}"), _ => window.label.clone() } }

fn ink(severity: UsageSeverity, usual: Hsla, look: Look) -> Hsla { match severity { UsageSeverity::Normal => usual, UsageSeverity::Warning => look.warn, UsageSeverity::Critical => look.danger } }

/// Un anillo que se llena, con el icono de la cuenta dentro.
fn orbit(percent: f64, provider: Provider, color: Hsla, size: f32) -> Div {
    let ring = canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (center, unit) = (bounds.center(), bounds.size.width / 42.);
        let at = |turn: f32| { let (sin, cos) = (TAU * turn).sin_cos(); point(center.x + unit * (18.5 * sin), center.y - unit * (18.5 * cos)) };
        let mut arc = |to: f32, color: Hsla| {
            let mut path = PathBuilder::stroke(unit * 2.6);
            path.move_to(at(0.));
            // Un arco de vuelta entera empieza donde acaba: va en trozos.
            let pieces = (to * 4.).ceil().max(1.) as usize;
            for piece in 1..=pieces { path.arc_to(point(unit * 18.5, unit * 18.5), px(0.), false, true, at(to * piece as f32 / pieces as f32)); }
            if let Ok(path) = path.build() { window.paint_path(path, color); }
        };
        arc(1., color.opacity(0.19));
        if percent > 0. { arc((percent / 100.).min(1.) as f32, color); }
    }).absolute().inset_0();
    div().relative().flex_none().size(u(size)).flex().items_center().justify_center().text_color(color).child(ring).child(icon(emblem(provider), 19.))
}

fn note(text: impl Into<SharedString>, look: Look) -> Div { div().my(u(6.)).text_size(u(13.)).line_height(relative(1.5)).text_color(look.muted).child(text.into()) }

/// La flecha de quien gasta más deprisa de lo que dura el periodo.
fn fast(size: f32, look: Look) -> Icon { icon("arrow-up", size).text_color(look.warn).with_transformation(Transformation::rotate(percentage(0.125))) }

impl Summary {
    pub fn new(chat: &Entity<Chat>, home: Entity<Home>, cx: &mut Context<Self>) -> Self {
        let ledger = ledger(&home, cx);
        cx.observe(&ledger, |_, _, cx| cx.notify()).detach();
        cx.observe(&home, |_, _, cx| cx.notify()).detach();
        cx.observe(chat, |summary, chat, cx| summary.hear(&chat, cx)).detach();
        // Lo reciente ya está a la vista: solo se relee lo que tenga unos minutos.
        ledger.update(cx, |ledger, cx| ledger.look(FRESH, false, cx));
        let mut summary = Self { home, ledger, chosen: None, help: false, back: cx.focus_handle().tab_stop(true), rows: HashMap::new(), first: cx.focus_handle(), scroll: ScrollHandle::new(), _clock: ticking(cx) };
        summary.hear(chat, cx);
        summary
    }

    /// Lo que cuenta este chat de su cuenta ya es una lectura.
    fn hear(&mut self, chat: &Entity<Chat>, cx: &mut Context<Self>) {
        let (chat, home) = (chat.read(cx), self.home.read(cx));
        let Some(usage) = chat.talk.state.plan.clone() else { return };
        let Some(profile) = home.chat(&chat.id).and_then(|open| home.profile_of(open)).filter(|profile| profile.provider != Provider::Trex).cloned() else { return };
        self.ledger.update(cx, |ledger, cx| ledger.hear(&profile, &usage, cx));
    }

    fn choose(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.help = false;
        let before = std::mem::replace(&mut self.chosen, id);
        // El teclado entra en el detalle y al volver sigue en la misma cuenta.
        let focus = if self.chosen.is_some() { Some(&self.back) } else { before.and_then(|id| self.rows.get(&id)) };
        if let Some(focus) = focus { window.focus(focus, cx); }
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    fn row(&self, account: &Account, now: u64, look: Look, cx: &mut Context<Self>) -> Pressable {
        let Account { profile, reading, hue } = account;
        let window = reading.peak(now);
        let state = window.map(|window| usage_window_state(window, now));
        let severity = state.map_or(UsageSeverity::Normal, |state| state.severity);
        let reset = window.and_then(|window| window.resets_at).map(|at| reset_short(at, now));
        let (alert, failed) = (severity != UsageSeverity::Normal, reading.error.is_some());
        let tone = state.and_then(|state| state.pace).and_then(|pace| pace.tone);
        let plan = reading.usage.as_ref().and_then(|usage| usage.plan.clone());
        let period = match (window, &reading.usage) { (Some(window), _) => short(window), (None, Some(usage)) => extra_label(usage.extra.as_ref()).unwrap_or_else(|| "Ver plan".into()), _ if reading.loading => "Actualizando…".into(), _ => "Sin lectura".into() };
        let status = if failed { Some(reading.at.map_or("Sin conexión".into(), |at| format!("Última lectura {}", ago(at, now)))) }
            else if let Some(state) = state.filter(|_| alert) { Some(if state.percent >= 100. { "Al límite".into() } else { format!("{} % libre", 100. - state.percent) }) } else { reset.clone() };
        let said = [Some(profile.name.clone()), plan.clone(), Some(period.clone()), state.map(|state| format!("{} % usado", state.percent)), reset.map(|reset| format!("Reinicio {reset}")), tone.map(|tone| tone.label().into()), failed.then(|| "Error al actualizar".into())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let id = profile.id.clone();
        let color = ink(severity, look.muted, look);
        let meta = div().flex().flex_wrap().text_size(u(12.5)).line_height(u(16.)).text_color(look.muted).map(|meta| match (failed, status) {
            (true, status) => meta.child(status.unwrap_or_default()),
            (_, Some(status)) => meta.child(format!("{period} ·\u{a0}")).child(div().text_color(color).child(status)),
            _ => meta.child(period),
        });
        press(SharedString::from(format!("cuenta-{id}")), said, look).when_some(self.rows.get(&id), |row, focus| row.track_focus(focus)).w_full().px(u(8.)).py(u(14.)).gap(u(10.)).rounded(u(12.)).hover(move |row| row.bg(look.hover))
            .child(orbit(state.map_or(0., |state| state.percent), profile.provider, blend(*hue, 0.8, look.text), 40.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(4.))
                .child(div().min_w_0().flex().items_baseline().gap(u(6.)).line_height(u(20.)).child(div().min_w_0().truncate().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(profile.name.clone()))
                    .children(plan.map(|plan| div().flex_none().max_w(relative(0.42)).truncate().text_size(u(12.)).text_color(look.muted).child(plan)))
                    .when(tone == Some(PaceTone::Fast) && !failed && !alert, |name| name.child(div().flex_1().flex().justify_end().child(fast(15., look)))))
                .child(meta))
            .when(failed || alert, |row| row.child(icon("alert", 15.).text_color(ink(severity, look.warn, look))))
            .children(state.map(|state| div().flex_none().flex().items_baseline().gap(u(2.)).line_height(relative(1.)).text_color(ink(severity, look.text, look)).child(div().text_size(u(21.)).font_weight(FontWeight::MEDIUM).child(state.percent.to_string())).child(div().text_size(u(14.)).opacity(0.85).child("%"))))
            .child(chevron(false, 13., look.dim).ml(u(-5.)))
            .on_click(cx.listener(move |summary, _, window, cx| summary.choose(Some(id.clone()), window, cx)))
    }

    fn detail(&self, account: &Account, now: u64, look: Look, cx: &mut Context<Self>) -> Div {
        let Account { profile, reading, hue } = account;
        let usage = reading.usage.as_ref();
        let windows = usage.map(|usage| usage.windows.as_slice()).unwrap_or_default();
        let paced = windows.iter().any(|window| usage_window_state(window, now).pace.is_some());
        let credit = |mark: Option<&'static str>, text: String| div().flex().items_center().gap(u(5.)).my(u(6.)).text_size(u(12.5)).line_height(relative(1.5)).text_color(look.muted).children(mark.map(|mark| icon(mark, 15.))).child(text);
        div().px(u(19.)).pt(u(3.)).pb(u(8.))
            .child(div().flex().child(tip(press("volver-a-cuentas", "Todas las cuentas", look), "Volver al resumen · Esc").track_focus(&self.back).gap(u(7.)).px(u(8.)).py(u(6.)).mb(u(9.)).ml(u(-7.)).rounded(u(10.)).text_size(u(13.)).text_color(look.muted).hover(move |back| back.bg(look.hover).text_color(look.text))
                .child(icon("chevron", 13.).with_transformation(Transformation::rotate(percentage(0.5)))).child("Todas las cuentas").on_click(cx.listener(|summary, _, window, cx| summary.choose(None, window, cx)))))
            .child(div().flex().items_center().gap(u(11.)).pt(px(1.)).pb(u(3.)).child(icon(emblem(profile.provider), 21.).text_color(blend(*hue, 0.8, look.text))).child(div().flex_1().min_w_0().text_size(u(17.)).line_height(u(23.)).font_weight(FontWeight::SEMIBOLD).child(profile.name.clone()))
                .children(usage.and_then(|usage| usage.plan.clone()).map(|plan| div().flex_none().text_size(u(12.5)).text_color(look.muted).child(plan))))
            .children(reading.error.clone().map(|why| div().id("cuenta-fallo").role(Role::Status).my(u(6.)).text_size(u(13.)).line_height(relative(1.5)).text_color(look.warn).child(why)))
            .when(usage.is_none() && reading.error.is_none(), |all| all.child(note(if reading.loading { "Leyendo el uso…" } else { "Sin lectura todavía." }, look)))
            .children(windows.iter().enumerate().map(|(at, window)| period(window, *hue, now, at == 0, windows.len() == 1, look)))
            .when(windows.len() > 1 && paced, |all| all.child(div().flex().items_center().gap(u(7.)).pt(u(4.)).text_size(u(12.)).text_color(look.muted).child(div().w(px(2.)).h(u(10.)).bg(look.muted)).child("La marca indica el tiempo transcurrido.")))
            .children(usage.and_then(|usage| extra_label(usage.extra.as_ref())).map(|extra| credit(None, extra)))
            .children(usage.filter(|usage| usage.reset_credits > 0.).map(|usage| credit(Some("bolt"), credits(usage.reset_credits))))
    }

    fn quiet(&self, accounts: &[Account], look: Look) -> Option<Div> { (!accounts.is_empty()).then(|| panel::quiet(accounts, false, look)) }

    fn foot(&self, all: &Accounts, chosen: Option<&Account>, now: u64, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shown: Vec<&Account> = match chosen { Some(account) => vec![account], None => all.limited.iter().collect() };
        let oldest = shown.iter().map(|account| account.reading.at.unwrap_or_default()).min().unwrap_or_default();
        let failed = shown.iter().any(|account| account.reading.error.is_some());
        let status = if all.loading { "Actualizando…".into() } else if failed { "Error al actualizar".into() } else if oldest > 0 { format!("Actualizado {}", ago(oldest, now)) } else { "Actualizar uso".into() };
        let readable = all.limited.iter().chain(&all.quiet).any(|account| account.profile.provider != Provider::Trex);
        let (loading, old, one) = (all.loading, failed || oldest > 0 && now.saturating_sub(oldest) > STALE, chosen.map(|account| account.profile.clone()));
        let update = readable.then(|| tip(press("actualizar-cuentas", format!("Actualizar uso. {status}"), look), "Actualizar uso · No consume tokens").gap(u(7.)).px(u(8.)).py(u(6.)).ml(u(-7.)).rounded(u(10.)).text_size(u(12.5)).text_color(if old { look.warn } else { look.muted })
            .when(loading, |button| button.cursor_default()).when(!loading, |button| button.hover(move |button| button.bg(look.hover).text_color(look.text)).on_click(cx.listener(move |summary, _, _, cx| {
                let one = one.clone();
                summary.ledger.update(cx, |ledger, cx| match one { Some(profile) => ledger.read(vec![profile], 0, cx), None => ledger.look(0, false, cx) });
            })))
            .child(if loading { scratch("leyendo-cuentas", 15., look.muted, window, cx).into_any_element() } else { icon("refresh", 15.).into_any_element() }).child(status));
        div().flex_none().mx(u(17.)).min_h(u(51.)).flex().items_center().justify_between().border_t_1().border_color(look.subtle).text_size(u(12.5)).text_color(look.muted)
            .child(match update { Some(update) => update.into_any_element(), None => "Uso en cada chat".into_any_element() })
            .child(tip(press("leer-uso", "Cómo leer el uso", look), "Cómo leer el uso").aria_expanded(self.help).size(u(30.)).mr(u(-6.)).justify_center().rounded(u(10.)).when(self.help, |mark| mark.bg(look.selected).text_color(look.accent_strong)).when(!self.help, |mark| mark.hover(move |mark| mark.bg(look.hover).text_color(look.text))).child(icon("info", 16.))
                .on_click(cx.listener(|summary, _, _, cx| { summary.help = !summary.help; if summary.help { summary.scroll.scroll_to_bottom(); } cx.notify(); })))
    }
}

/// Un límite de una cuenta: cuánto se usó, cuánto tiempo pasó y cuándo vuelve a empezar.
fn period(window: &PlanWindow, hue: Hsla, now: u64, first: bool, only: bool, look: Look) -> Div {
    let state = usage_window_state(window, now);
    let (percent, tight, label) = (state.percent, state.severity != UsageSeverity::Normal, short(window));
    let passed = state.pace.map(|pace| format!("{} % del periodo transcurrido", pace.elapsed));
    let said = match &passed { Some(passed) => format!("{label}: {percent} % usado · {passed}"), None => format!("{label}: {percent} % usado") };
    let color = ink(state.severity, look.text, look);
    let tone = state.pace.and_then(|pace| pace.tone);
    let small = || div().flex().items_center().gap(u(5.));
    let verdict = if percent >= 100. { Some(small().text_color(ink(state.severity, look.warn, look)).child("Límite alcanzado")) }
        else { tone.map(|tone| small().text_color(match tone { PaceTone::Easy => look.ok, _ => ink(state.severity, look.warn, look) }).when(tone == PaceTone::Fast, |tone| tone.child(fast(13., look))).child(tone.label())) };
    div().pt(u(if first { 16. } else { 13. })).pb(u(8.))
        .child(div().flex().items_baseline().justify_between().gap(u(6.)).text_size(u(14.)).child(div().min_w_0().child(label)).child(div().flex_none().flex().items_center().gap(u(5.)).font_weight(FontWeight::MEDIUM).text_color(color).when(tight, |text| text.child(icon("alert", 14.))).child(format!("{percent} %"))))
        .child(div().id(SharedString::from(format!("limite-{}", window.id))).role(Role::Meter).aria_label(said).aria_numeric_value(percent).aria_min_numeric_value(0.).aria_max_numeric_value(100.).relative().h(u(5.)).my(u(9.)).rounded(u(6.)).bg(look.hover).child(div().absolute().inset_0().rounded(u(6.)).bg(hue.opacity(0.14)))
            .child(div().absolute().top_0().left_0().h_full().w(relative((percent / 100.).clamp(0., 1.) as f32)).rounded(u(6.)).bg(hue))
            .children(state.pace.map(|pace| div().absolute().top(u(-3.)).bottom(u(-3.)).left(relative((pace.elapsed / 100.) as f32)).w(u(4.)).ml(px(-1.)).p(px(1.)).rounded(u(2.)).bg(look.elevated).child(div().size_full().rounded(u(2.)).bg(look.muted)))))
        .child(div().flex().flex_wrap().items_center().justify_between().gap(u(5.)).text_size(u(12.5)).line_height(u(18.)).text_color(look.muted).child(small().children(window.resets_at.map(|at| div().flex().items_center().gap(u(5.)).child(icon("refresh", 13.)).child(format!("Reinicio {}", reset_short(at, now)))))).children(verdict))
        .children(passed.filter(|_| only).map(|passed| note(passed, look)))
}

impl Render for Summary {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, now) = (Look::of(cx), now());
        let all = accounts(self.home.read(cx), self.ledger.read(cx), look);
        for account in &all.limited { if !self.rows.contains_key(&account.profile.id) { self.rows.insert(account.profile.id.clone(), cx.focus_handle().tab_stop(true)); } }
        // Una cuenta que se quitó de los ajustes no se queda abierta.
        let chosen = self.chosen.as_ref().and_then(|id| all.limited.iter().find(|account| account.profile.id == *id));
        if chosen.is_none() { self.chosen = None; }
        let none = all.limited.is_empty() && all.quiet.is_empty();
        let body = match chosen {
            Some(account) => self.detail(account, now, look, cx),
            None => div().flex().flex_col().gap(u(3.)).px(u(9.)).pt(u(3.)).pb(u(6.)).children(all.limited.iter().map(|account| self.row(account, now, look, cx)))
                .when(all.limited.is_empty(), |list| list.children(self.quiet(&all.quiet, look).map(|quiet| quiet.px(u(8.))))).when(none, |list| list.child(note("Añade un perfil en Ajustes para ver su uso.", look).px(u(8.)))),
        };
        let help = self.help.then(|| div().px(u(18.)).pb(u(14.)).child(note(if chosen.is_some() { "La marca de tiempo permite comparar cuánto ha pasado del periodo con el porcentaje consumido. Actualizar no consume tokens." }
            else { "Cada anillo indica el límite más usado de esa cuenta y la fecha de reinicio aparece debajo del nombre. La flecha indica un ritmo de consumo alto. Actualizar no consume tokens." }, look)).when(chosen.is_none() && !all.limited.is_empty(), |help| help.children(self.quiet(&all.quiet, look))));
        div().id("uso-cuentas").track_focus(&self.first).min_h_0().flex().flex_col().overflow_y_scroll().track_scroll(&self.scroll)
            .on_key_down(cx.listener(|summary, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" || !summary.help && summary.chosen.is_none() { return; }
                if summary.help { summary.help = false; cx.notify(); } else { summary.choose(None, window, cx); }
                cx.stop_propagation();
            }))
            .child(body).when(!none, |page| page.child(self.foot(&all, chosen, now, look, window, cx))).children(help)
    }
}
