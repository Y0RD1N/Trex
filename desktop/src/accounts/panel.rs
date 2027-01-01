//! «Uso de las cuentas» en una ventana, para cuando no hay ningún chat a la vista: la más cargada en grande, una regla con todas y sus
//! límites en celdas. De `AccountUsage.tsx`, `UsageDialog.tsx` y `src/usageRuler.ts`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::plan_usage::{current_percent, extra_label, usage_window_state, PaceTone, PlanWindow, UsageSeverity};

use super::{accounts, ago, blend, credits, ledger, quiet_note, ticking, Account, Accounts, Ledger, FRESH};
use crate::clock::now;
use crate::home::{emblem, product, Home};
use crate::look::{icon, Look, MONO};
use crate::over::{self, Sheet};
use crate::talk::usage::reset_short;
use crate::ui::{press, scratch, tip, u, BASE};

const WIDTH: f32 = 400.;
/// Cada barra tiene 25 celdas: una celda son 4 puntos.
const CELLS: usize = 25;
/// El alto de una fila de banderas de la regla y lo mínimo que se ve de su mástil.
const FLAG: f32 = 22.;
const STEM: f32 = 12.;

/// Abre la ventana.
pub fn open(home: Entity<Home>, cx: &mut App) {
    let panel = cx.new(|cx| Panel::new(home, cx));
    let first = panel.read(cx).refresh.clone();
    over::open(Sheet::titled("Uso de las cuentas", WIDTH), panel, Some(first), cx);
}

/// Las celdas llenas y la que marca el tiempo que ya pasó. Cualquier uso enciende al menos una: un 1 % no es nada.
fn cells(percent: f64, elapsed: Option<f64>) -> (usize, Option<usize>) {
    let one = 100. / CELLS as f64;
    let filled = if percent <= 0. { 0 } else { ((percent.min(100.) / one).round() as usize).clamp(1, CELLS) };
    (filled, elapsed.map(|elapsed| ((elapsed.max(0.) / one).floor() as usize).min(CELLS - 1)))
}

/// Dónde cae una bandera de la regla: el borde izquierdo de su nombre, su mástil y en qué fila va; la 0 es la más alta.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place { left: f32, stem: f32, level: usize }

/// El mástil cae en el valor exacto y el nombre se centra encima sin salirse. Si choca con otro de su fila, o un mástil atraviesa un
/// nombre, baja una fila. `flags` son el valor y el ancho del nombre de cada una.
fn layout(flags: &[(f64, f32)], track: f32) -> Vec<Place> {
    /// El hueco entre dos nombres, y entre un nombre y un mástil ajeno; y cuánto entra el mástil en un nombre colgado a un lado.
    const GAP: f32 = 4.;
    const ANCHOR: f32 = 6.;
    let mut order: Vec<usize> = (0..flags.len()).collect();
    order.sort_by(|a, b| flags[*a].0.total_cmp(&flags[*b].0));
    let mut done: Vec<(usize, Place, f32)> = Vec::new();
    for at in order {
        let (percent, width) = (flags[at].0, flags[at].1.min(track));
        let stem = (percent.clamp(0., 100.) / 100.) as f32 * track;
        let lefts = [stem - width / 2., stem - ANCHOR, stem + ANCHOR - width].map(|left| left.clamp(0., (track - width).max(0.)));
        let crosses = |x: f32, from: f32, to: f32| x > from - GAP && x < to + GAP;
        let same = |level: usize, left: f32| done.iter().any(|(_, other, wide)| other.level == level && left < other.left + wide + GAP && left + width + GAP > other.left);
        let through = |level: usize, left: f32| done.iter().any(|(_, other, wide)| other.level < level && crosses(other.stem, left, left + width) || other.level > level && crosses(stem, other.left, other.left + wide));
        // Si dos valores casi coinciden, un mástil puede tener que pasar por detrás de un nombre.
        let (level, left) = (0..=done.len()).find_map(|level| lefts.into_iter().find(|left| !same(level, *left) && !through(level, *left)).map(|left| (level, left)))
            .unwrap_or_else(|| ((0..).find(|level| !same(*level, lefts[0])).unwrap_or_default(), lefts[0]));
        done.push((at, Place { left, stem, level }, width));
    }
    done.sort_by_key(|(at, ..)| *at);
    done.into_iter().map(|(_, place, _)| place).collect()
}

/// «sesión 5 h».
fn short(window: &PlanWindow) -> String { window.label.replace(" (5 h)", " 5 h").to_lowercase() }

fn small(look: Look) -> Div { div().flex().items_center().gap(u(4.)).font_family(MONO).text_size(u(11.)).text_color(look.dim) }

fn resets(window: &PlanWindow, now: u64, look: Look) -> Option<Div> { window.resets_at.map(|at| small(look).child(icon("refresh", 11.)).child(reset_short(at, now))) }

/// El ritmo, siempre con su icono y no solo con el color.
fn pace(tone: PaceTone, look: Look) -> Div {
    let (mark, color) = match tone { PaceTone::Easy => ("gauge-low", look.ok), PaceTone::Even => ("gauge-mid", look.muted), PaceTone::Fast => ("gauge", look.warn) };
    small(look).text_color(color).child(icon(mark, 12.)).child(tone.label().to_lowercase())
}

/// El icono de la cuenta sobre su tono.
fn mark(account: &Account, size: f32) -> Div { div().flex_none().size(u(size)).flex().items_center().justify_center().rounded(u(if size > 24. { 10. } else { 8. })).bg(account.hue.opacity(0.16)).text_color(account.hue).child(icon(emblem(account.profile.provider), if size > 24. { 15. } else { 12. })) }

/// Las cuentas sin límites, sin una tarjeta para cada una. `framed` es en la ventana, con su marco y sus comandos.
pub(super) fn quiet(accounts: &[Account], framed: bool, look: Look) -> Div {
    div().py(u(10.)).when(framed, |all| all.px(u(12.)).rounded(u(12.)).border_1().border_dashed().border_color(look.border))
        .child(div().mb(u(4.)).text_color(if framed { look.dim } else { look.muted }).text_size(u(if framed { 11. } else { 12. })).when(framed, |title| title.font_weight(FontWeight::SEMIBOLD)).child(if framed { "SIN LÍMITES DE PLAN" } else { "Sin límites de plan" }))
        .children(accounts.iter().map(|account| {
            let (short, long) = quiet_note(account.profile.provider);
            // Se lee entero al pasar por encima.
            tip(press(SharedString::from(format!("sin-limites-{}", account.profile.id)), format!("{}: {long}", account.profile.name), look).cursor_default(), long).w_full().gap(u(8.)).py(u(3.)).text_size(u(12.)).child(mark(account, 22.))
                .child(div().flex_1().min_w_0().flex().items_baseline().gap(u(6.)).child(div().min_w_0().truncate().text_color(look.text).child(account.profile.name.clone())).when(framed, |name| name.child(div().min_w_0().truncate().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(account.profile.command.clone()))))
                .child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(short))
        }))
}

struct Panel { home: Entity<Home>, ledger: Entity<Ledger>, refresh: FocusHandle, _clock: Task<()> }

impl Panel {
    fn new(home: Entity<Home>, cx: &mut Context<Self>) -> Self {
        let ledger = ledger(&home, cx);
        cx.observe(&ledger, |_, _, cx| cx.notify()).detach();
        cx.observe(&home, |_, _, cx| cx.notify()).detach();
        ledger.update(cx, |ledger, cx| ledger.look(FRESH, false, cx));
        Self { home, ledger, refresh: cx.focus_handle().tab_stop(true), _clock: ticking(cx) }
    }

    fn hero(&self, all: &Accounts, now: u64, look: Look, window: &mut Window) -> Stateful<Div> {
        let peaks: Vec<(&Account, &PlanWindow, f64)> = all.limited.iter().filter_map(|account| { let window = account.reading.peak(now)?; Some((account, window, current_percent(window, now))) }).collect();
        let top = peaks.iter().copied().reduce(|best, peak| if peak.2 > best.2 { peak } else { best });
        let state = top.map(|(_, window, _)| usage_window_state(window, now));
        let severity = state.map_or(UsageSeverity::Normal, |state| state.severity);
        let color = match severity { UsageSeverity::Normal => look.text, UsageSeverity::Warning => look.warn, UsageSeverity::Critical => look.danger };
        let count = format!("USO · {} {}", peaks.len(), if peaks.len() == 1 { "CUENTA" } else { "CUENTAS" });
        let told = if all.loading { small(look).child("leyendo…") } else if all.newest > 0 { small(look).child(icon("refresh", 11.)).child(ago(all.newest, now)) } else { small(look).child("sin leer") };
        let title = match top { Some((account, window, _)) => format!("{} · {}", account.profile.name, short(window)), None if all.loading => "Leyendo el uso…".into(), None => "Sin datos todavía".into() };
        let said = peaks.iter().map(|(account, _, percent)| format!("{} {percent} %", account.profile.name)).collect::<Vec<_>>().join(", ");
        let number = match top { Some((.., percent)) => div().flex().items_baseline().child(percent.to_string()).child(div().text_size(u(22.)).child("\u{a0}%")), None => div().child("—") };
        div().id("resumen-uso").role(Role::Group).aria_label(format!("Resumen del uso de las cuentas. {said}")).px(u(14.)).pt(u(14.)).pb(u(10.)).rounded(u(20.)).border_1().border_color(look.edge).bg(look.elevated)
            .child(div().flex().items_center().gap(u(8.)).child(small(look).font_weight(FontWeight::MEDIUM).child(count)).child(div().flex_1().min_w(u(12.)).h(px(1.)).bg(look.border)).child(told))
            .child(div().mt(u(12.)).flex().items_center().gap(u(12.)).child(number.flex_none().font_family(MONO).font_weight(FontWeight::SEMIBOLD).text_size(u(44.)).line_height(relative(1.)).text_color(color))
                .child(div().min_w_0().flex().flex_col().gap(u(3.)).child(div().truncate().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .children(match severity { UsageSeverity::Normal => state.and_then(|state| state.pace?.tone).map(|tone| pace(tone, look)), _ => Some(small(look).text_color(color).child(icon("alert", 12.)).child(if severity == UsageSeverity::Critical { "al límite" } else { "cerca del límite" })) })
                    .children(top.and_then(|(_, window, _)| resets(window, now, look)))))
            .when(!peaks.is_empty(), |hero| hero.child(ruler(&peaks, now, look, window)))
    }

    fn card(&self, account: &Account, at: usize, now: u64, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Account { profile, reading, hue } = account;
        let (usage, stale) = (reading.usage.as_ref(), reading.stale(now));
        let meta = match (reading.loading, reading.at) {
            (true, Some(at)) => format!("{} · actualizando…", ago(at, now)), (true, None) => "leyendo el uso…".into(),
            (_, Some(at)) if reading.error.is_some() => format!("{} · no se pudo actualizar", ago(at, now)), (_, Some(at)) if stale => ago(at, now),
            _ if profile.command.is_empty() => product(profile.provider).into(), _ => profile.command.clone(),
        };
        let end = if reading.loading { Some(scratch(SharedString::from(format!("leyendo-{}", profile.id)), 13., look.dim, window, cx).into_any_element()) }
            else { usage.and_then(|usage| usage.plan.clone()).map(|plan| div().flex_none().px(u(7.)).py(px(2.)).rounded(u(8.)).bg(look.inset).font_family(MONO).font_weight(FontWeight::SEMIBOLD).text_size(u(11.)).text_color(look.muted).child(plan).into_any_element()) };
        let windows = usage.map(|usage| usage.windows.as_slice()).unwrap_or_default();
        let chip = |mark: Option<&'static str>, text: String| div().flex().items_center().gap(u(5.)).px(u(8.)).py(u(3.)).rounded_full().bg(look.inset).text_size(u(11.)).text_color(look.muted).children(mark.map(|mark| icon(mark, 11.))).child(text);
        let chips: Vec<Div> = [usage.and_then(|usage| extra_label(usage.extra.as_ref())).map(|extra| chip(None, extra)), usage.filter(|usage| usage.reset_credits > 0.).map(|usage| chip(Some("bolt"), credits(usage.reset_credits)))].into_iter().flatten().collect();
        div().id(SharedString::from(format!("uso-{}", profile.id))).role(Role::Group).aria_label(profile.name.clone()).px(u(12.)).pt(u(12.)).pb(u(8.)).rounded(u(18.)).border_1().border_color(look.edge).bg(look.elevated)
            .child(div().flex().items_center().gap(u(10.)).child(mark(account, 28.)).child(div().flex_1().min_w_0().child(div().truncate().text_size(u(13.)).line_height(relative(1.3)).font_weight(FontWeight::SEMIBOLD).child(profile.name.clone())).child(div().truncate().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(format!("n.º {:02} · {meta}", at + 1)))).children(end))
            .when(!windows.is_empty(), |card| card.child(div().mt(u(10.)).children(windows.iter().enumerate().map(|(at, window)| limit(window, at + 1 == windows.len(), *hue, stale, now, look)))))
            .children(reading.error.clone().filter(|_| usage.is_none()).map(|why| div().id("uso-fallo").role(Role::Status).mt(u(10.)).mb(u(4.)).text_size(u(12.)).text_color(look.danger).child(format!("No se pudo leer el uso: {why}"))))
            .when(usage.is_none() && reading.error.is_none() && reading.loading, |card| card.child(div().mt(u(12.)).mb(u(4.)).flex().flex_col().gap(u(10.)).children([(); 2].map(|()| bar(0., None, *hue, *hue, false, look)))))
            .when(!chips.is_empty(), |card| card.child(div().flex().flex_wrap().gap(u(6.)).mt(u(6.)).mb(u(4.)).children(chips)))
    }
}

/// La regla de 0 a 100 con una bandera por cuenta.
fn ruler(peaks: &[(&Account, &PlanWindow, f64)], now: u64, look: Look, window: &mut Window) -> Div {
    let scale = f32::from(window.rem_size()) / BASE;
    // La ventana grande deja 24 a cada lado; dentro van sus bordes y los márgenes de aquí.
    let track = WIDTH.min(f32::from(window.viewport_size().width) / scale - 48.) - 80.;
    let flags: Vec<(SharedString, f32)> = peaks.iter().map(|(account, _, percent)| {
        let text = SharedString::from(format!("{} {percent}", account.profile.name));
        let mut font = font(MONO);
        font.weight = FontWeight::MEDIUM;
        let run = TextRun { len: text.len(), font, color: look.text, background_color: None, underline: None, strikethrough: None };
        let wide = f32::from(window.text_system().shape_line(text.clone(), px(11. * scale), &[run], None).width) / scale;
        (text, (wide + 15.).min(132.))
    }).collect();
    let places = layout(&peaks.iter().zip(&flags).map(|((.., percent), (_, wide))| (*percent, *wide)).collect::<Vec<_>>(), track);
    let base = (places.iter().map(|place| place.level).max().unwrap_or_default() + 1) as f32 * FLAG + STEM;
    let mut all = div().relative().w(u(track)).h(u(base + 18.));
    for tick in 0..=20 {
        let long = tick % 5 == 0;
        all = all.child(div().absolute().left(u(track * tick as f32 / 20.)).top(u(base - if long { 14. } else { 6. })).h(u(if long { 14. } else { 6. })).w(px(1.)).bg(if long { look.strong } else { look.border }));
    }
    all = all.child(div().absolute().left_0().top(u(base)).w_full().h(px(1.)).bg(look.strong));
    for ((account, ..), ((text, wide), place)) in peaks.iter().zip(flags.into_iter().zip(places)) {
        let (top, hue) = (place.level as f32 * FLAG, account.hue);
        all = all.child(div().absolute().inset_0().when(account.reading.stale(now), |flag| flag.opacity(0.55))
            .child(div().absolute().left(u(place.stem - 0.75)).top(u(top + 19.)).w(u(1.5)).h(u(base - top - 19.)).bg(hue))
            .child(div().absolute().left(u(place.stem - 6.5)).top(u(base - 6.5)).size(u(13.)).rounded_full().bg(look.elevated).p(u(2.)).child(div().size_full().rounded_full().bg(hue)))
            .child(div().absolute().left(u(place.left)).top(u(top)).w(u(wide)).h(u(19.)).px(u(6.)).flex().items_center().rounded(u(8.)).border_1().border_color(hue.opacity(0.45)).bg(blend(hue, 0.16, look.elevated)).font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(u(11.)).text_color(look.text).child(div().min_w_0().truncate().child(text))));
    }
    let number = |value: usize| {
        let place = div().absolute().top(u(base + 4.)).w(u(30.)).flex().child(value.to_string());
        match value { 0 => place.left_0(), 100 => place.right_0().justify_end(), _ => place.left(u(track * value as f32 / 100. - 15.)).justify_center() }
    };
    div().pt(u(14.)).px(u(4.)).child(all.child(div().absolute().inset_0().font_family(MONO).text_size(u(11.)).line_height(relative(1.)).text_color(look.dim).children([0, 25, 50, 75, 100].map(number))))
}

/// Una barra de celdas; la del contorno es por dónde va el tiempo.
fn bar(percent: f64, elapsed: Option<f64>, hue: Hsla, on: Hsla, old: bool, look: Look) -> Div {
    let ((filled, time), empty) = (cells(percent, elapsed), blend(hue, 0.14, look.inset));
    div().flex().gap(u(2.)).max_w(u(280.)).mt(u(3.)).mb(px(2.)).children((0..CELLS).map(|at| div().relative().flex_1().h(u(12.)).rounded(u(2.5)).bg(empty).when(at < filled, |cell| cell.child(div().absolute().inset_0().rounded(u(2.5)).bg(if old { on.opacity(0.55) } else { on })))
        .when(time == Some(at), |cell| cell.child(div().absolute().inset(u(-2.5)).rounded(u(4.)).border(u(1.5)).border_color(look.text)))))
}

/// Un límite de una cuenta, colgado de su rama.
fn limit(window: &PlanWindow, last: bool, hue: Hsla, stale: bool, now: u64, look: Look) -> Stateful<Div> {
    let state = usage_window_state(window, now);
    let (text, on) = match state.severity { UsageSeverity::Normal => (look.text, hue), UsageSeverity::Warning => (look.warn, look.warn_tint.solid), UsageSeverity::Critical => (look.danger, look.danger_tint.solid) };
    let elapsed = state.pace.map(|pace| pace.elapsed);
    let said = format!("{}: {} % usado{}", window.label, state.percent, elapsed.map(|elapsed| format!("; ha pasado el {elapsed} % de la ventana")).unwrap_or_default());
    let foot: Vec<Div> = [resets(window, now, look), state.pace.and_then(|pace| pace.tone).map(|tone| pace(tone, look))].into_iter().flatten().collect();
    div().id(SharedString::from(format!("celdas-{}", window.id))).role(Role::Meter).aria_label(said).aria_numeric_value(state.percent).aria_min_numeric_value(0.).aria_max_numeric_value(100.).relative().pl(u(22.)).pb(u(4.))
        .child(div().absolute().left(u(5.)).top_0().w(px(1.)).bg(look.strong).map(|branch| if last { branch.h(u(10.)) } else { branch.bottom_0() })).child(div().absolute().left(u(5.)).top(u(10.)).w(u(11.)).h(px(1.)).bg(look.strong))
        .child(div().min_h(u(20.)).flex().items_center().justify_between().gap(u(8.)).font_family(MONO).text_size(u(12.)).text_color(look.muted).child(div().min_w_0().child(short(window))).child(div().flex_none().flex().items_center().gap(u(4.)).text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).text_color(text).when(state.severity != UsageSeverity::Normal, |text| text.child(icon("alert", 12.))).child(format!("{} %", state.percent))))
        .child(bar(state.percent, elapsed, hue, on, stale, look))
        .when(!foot.is_empty(), |all| { let both = foot.len() > 1; let mut foot = foot.into_iter(); all.child(small(look).flex_wrap().gap_x(u(6.)).min_h(u(20.)).children(foot.next()).when(both, |row| row.child("·")).children(foot)) })
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, now) = (Look::of(cx), now());
        let all = accounts(self.home.read(cx), self.ledger.read(cx), look);
        let page = div().id("uso-de-las-cuentas").min_h_0().overflow_y_scroll().flex().flex_col().gap(u(10.)).px(u(20.)).pt(u(12.)).pb(u(20.));
        if all.limited.is_empty() && all.quiet.is_empty() {
            return page.child(div().px(u(16.)).py(u(20.)).rounded(u(12.)).bg(look.inset).flex().flex_col().items_center().gap(u(8.)).child(div().text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).child("No hay cuentas configuradas")).child(div().text_size(u(12.)).text_color(look.muted).child("Añade un perfil en Ajustes para ver su uso.")));
        }
        let (loading, live) = (all.loading, all.newest > 0 && now.saturating_sub(all.newest) < FRESH);
        let told = if loading { "Actualizando…".into() } else if all.newest > 0 { format!("Al día · {}", ago(all.newest, now)) } else { "Sin leer todavía".into() };
        let dot = div().flex_none().size(u(13.)).p(u(3.)).rounded_full().when(live, |dot| dot.bg(look.ok_tint.back)).child(div().size_full().rounded_full().bg(if live { look.ok } else { look.dim }));
        let fresh = small(look).min_h(u(26.)).gap(u(5.)).child(dot).child(div().id("uso-al-dia").role(Role::Status).flex_1().min_w_0().child(told))
            .child(press("actualizar-todas", "Actualizar", look).track_focus(&self.refresh).h(u(26.)).px(u(8.)).gap(u(6.)).rounded(u(10.)).border_color(look.border).text_size(u(11.)).text_color(look.muted).when(loading, |button| button.opacity(0.55).cursor_default())
                .when(!loading, |button| button.hover(move |button| button.bg(look.hover).text_color(look.text)).on_click(cx.listener(|panel, _, _, cx| panel.ledger.update(cx, |ledger, cx| ledger.look(0, false, cx))))).child(icon("refresh", 12.)).child("Actualizar"));
        let legend = small(look).flex_wrap().gap_x(u(14.)).gap_y(u(6.)).mx(u(2.))
            .child(small(look).gap(u(6.)).child(div().w(u(9.)).h(u(12.)).rounded(u(2.5)).bg(look.dim)).child("1 celda = 4 %"))
            .child(small(look).gap(u(6.)).child(div().w(u(12.)).h(u(15.)).rounded(u(4.)).border(u(1.5)).border_color(look.text)).child("tiempo transcurrido de la ventana")).child("Leer el uso no gasta tokens.");
        let hero = self.hero(&all, now, look, window);
        let cards: Vec<_> = all.limited.iter().enumerate().map(|(at, account)| self.card(account, at, now, look, window, cx)).collect();
        page.child(hero).child(fresh).children(cards).when(!all.quiet.is_empty(), |page| page.child(quiet(&all.quiet, true, look))).child(legend)
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_little_use_lights_one_cell() {
        assert_eq!([0., 1., 50., 99., 100., 140.].map(|percent| cells(percent, None).0), [0, 1, 13, 25, 25, 25]);
        assert_eq!([0., 3.9, 4., 100.].map(|elapsed| cells(0., Some(elapsed)).1), [Some(0), Some(0), Some(1), Some(24)]);
    }

    #[test]
    fn the_flags_never_step_on_each_other() {
        let flags = [(50., 60.), (52., 60.), (0., 60.), (100., 60.), (51., 60.)];
        let places = layout(&flags, 320.);
        assert_eq!((places[2].left, places[3].left, places[0].stem), (0., 260., 160.));
        for (a, one) in places.iter().enumerate() { for (b, other) in places.iter().enumerate().skip(a + 1) {
            assert!(one.level != other.level || one.left + flags[a].1 + 4. <= other.left || other.left + flags[b].1 + 4. <= one.left, "{a} y {b} chocan: {places:?}");
        } }
        assert_eq!(layout(&[], 320.), []);
        assert_eq!(layout(&[(30., 900.)], 100.)[0].left, 0.);
    }
}
