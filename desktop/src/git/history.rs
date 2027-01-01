//! Los commits del repositorio con el dibujo de sus ramas. Puede haber dos mil: cada fila dibuja solo su trozo.
use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::format::{format_clock, format_date_time, format_day_month, TimeFormat};
use trex_engine::chat::repository::{layout_git_history, GitCommit, GitHistory, GitRefKind, HistoryEdge, HistoryLayout, HISTORY_LIMIT, HISTORY_PAGE};
use trex_engine::text::parse_date;

use super::{answer, empty, failed, framed, link, Breadth, Repo};
use crate::link::run;
use crate::look::{Look, MONO};
use crate::ui::{button, icon_button, off, press, tip, u, Kind};

const ROW: f32 = 44.;
/// Lo que ocupa como mucho la curva de una rama a otra.
const BEND: f32 = 25.;

pub struct History {
    repo: Entity<Repo>,
    known: Option<GitHistory>,
    layout: Rc<HistoryLayout>,
    /// Las líneas que pasan por cada fila.
    through: Rc<Vec<Vec<HistoryEdge>>>,
    chosen: Option<String>,
    limit: usize,
    loading: bool,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    /// El padre que se busca mientras se cargan más.
    wanted: Option<String>,
    /// De qué momento del repositorio es lo leído.
    revision: Option<String>,
    round: u64,
    rows: ListState,
    breadth: Breadth,
    focus: FocusHandle,
    /// Lo que crece la fila elegida: las líneas de las demás se estiran lo mismo.
    extra: Rc<Cell<f32>>,
}

/// Los colores de las ramas, en oscuro y en claro. La primera va en gris.
fn color(lane: usize, look: Look) -> Hsla {
    let pick = |dark: u32, light: u32| rgb(if look.dark { dark } else { light }).into();
    match lane % 6 { 0 => look.dim, 1 => pick(0x68d6b4, 0x14765e), 2 => pick(0xe5a8ff, 0x793b9e), 3 => pick(0xfac779, 0x845708), 4 => pick(0xf898a6, 0xa23352), _ => pick(0x83d5ee, 0x146980) }
}

fn short(sha: &str) -> String { sha.chars().take(7).collect() }
fn day(date: &str) -> String { parse_date(date).map_or("Fecha desconocida".into(), format_day_month) }
/// Con el año y la hora, sin los segundos.
fn moment(date: &str) -> String {
    let Some(at) = parse_date(date) else { return "Fecha desconocida".into() };
    let whole = format_date_time(at, TimeFormat::Hours24);
    format!("{}, {}", whole.rsplit_once(", ").map_or(whole.as_str(), |(day, _)| day), format_clock(at))
}

/// Qué líneas pasan por cada fila: así una fila no recorre las de todo el historial.
fn through(layout: &HistoryLayout) -> Vec<Vec<HistoryEdge>> {
    let mut rows: Vec<Vec<HistoryEdge>> = vec![Vec::new(); layout.nodes.len()];
    for edge in layout.nodes.iter().flat_map(|node| &node.edges) { for row in rows.iter_mut().take(edge.to + 1).skip(edge.from) { row.push(edge.clone()); } }
    rows
}

/// Un tramo de una línea: recto o curvo, con sus alturas dentro de la fila.
#[derive(Debug, PartialEq)]
enum Piece { Straight { lane: usize, from: f32, to: f32 }, Curve { start: usize, end: usize, from: f32, to: f32 } }

/// De qué está hecha una línea que va de la altura `from` a la altura `to`: cambia de carril al salir hacia fuera y al
/// llegar hacia dentro.
fn pieces(edge: &HistoryEdge, from: f32, to: f32) -> Vec<Piece> {
    let bend = BEND.min((to - from) / 2.);
    let curve = |from: f32| Piece::Curve { start: edge.start, end: edge.end, from, to: from + 2. * bend };
    match edge.start.cmp(&edge.end) {
        std::cmp::Ordering::Equal => vec![Piece::Straight { lane: edge.start, from, to }],
        std::cmp::Ordering::Less => vec![curve(from), Piece::Straight { lane: edge.end, from: from + 2. * bend, to }],
        std::cmp::Ordering::Greater => vec![Piece::Straight { lane: edge.start, from, to: to - 2. * bend }, curve(to - 2. * bend)],
    }
}

impl History {
    pub fn new(repo: Entity<Repo>, cx: &mut Context<Self>) -> Self {
        Self { repo, known: None, layout: Rc::default(), through: Rc::default(), chosen: None, limit: HISTORY_PAGE, loading: false, error: None, notice: None, wanted: None, revision: None, round: 0,
            rows: ListState::new(0, ListAlignment::Top, px(1200.)), breadth: Breadth::default(), focus: cx.focus_handle().tab_stop(true), extra: Rc::default() }
    }

    /// El repositorio está en otro momento, o el historial se acaba de abrir.
    pub fn revise(&mut self, revision: String, active: bool, cx: &mut Context<Self>) {
        if !active { self.revision = None; return; }
        if self.revision.as_ref() == Some(&revision) { return; }
        self.revision = Some(revision);
        self.read(self.limit, cx);
    }

    fn read(&mut self, limit: usize, cx: &mut Context<Self>) {
        self.round += 1;
        (self.limit, self.loading, self.error) = (limit, true, None);
        let (round, cwd) = (self.round, self.repo.read(cx).cwd.clone());
        let asked = run("git_project_history", json!({ "cwd": cwd, "limit": limit }), cx);
        cx.spawn(async move |history, cx| {
            let read = answer::<GitHistory>(asked).await;
            let _ = history.update(cx, |history, cx| {
                if history.round != round { return; }
                history.loading = false;
                match read { Ok(known) => history.know(known, cx), Err(why) => history.error = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn know(&mut self, known: GitHistory, _: &mut Context<Self>) {
        let layout = layout_git_history(&known.commits);
        (self.through, self.layout) = (Rc::new(through(&layout)), Rc::new(layout));
        let count = known.commits.len() + 1;
        self.known = Some(known);
        let had = self.rows.item_count();
        if had == 0 { self.rows.reset(count); } else if had != count { self.rows.splice(had.min(count) - 1..had, count + 1 - had.min(count)); }
        self.rows.remeasure();
        let Some(sha) = self.wanted.take() else { return };
        match self.layout.positions.get(&sha) { Some(at) => self.choose(*at), None => self.notice = Some("El padre está fuera del historial disponible.".into()) }
    }

    fn commits(&self) -> &[GitCommit] { self.known.as_ref().map_or(&[], |known| &known.commits) }
    fn at(&self) -> usize { self.chosen.as_ref().and_then(|sha| self.layout.positions.get(sha)).copied().unwrap_or(0) }

    fn choose(&mut self, at: usize) {
        let Some(sha) = self.commits().get(at).map(|commit| commit.sha.clone()) else { return };
        (self.chosen, self.notice) = (Some(sha), None);
        self.rows.remeasure();
        self.rows.scroll_to_reveal_item(at);
    }

    fn go(&mut self, sha: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (at, more) = (self.layout.positions.get(sha).copied(), self.known.as_ref().is_some_and(|known| known.has_more) && self.commits().len() < HISTORY_LIMIT);
        window.focus(&self.focus, cx);
        match at {
            Some(at) => self.choose(at),
            None if more => { (self.wanted, self.notice) = (Some(sha.into()), None); self.read(HISTORY_LIMIT, cx); }
            None => self.notice = Some("El padre está fuera del historial disponible.".into()),
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || self.commits().is_empty() { return; }
        let (at, last) = (self.at(), self.commits().len() - 1);
        let to = match event.keystroke.key.as_str() { "down" => last.min(at + 1), "up" => at.saturating_sub(1), "home" => 0, "end" => last, _ => return };
        self.choose(to);
        cx.stop_propagation();
        cx.notify();
    }

    fn detail(&self, commit: &GitCommit, look: Look, cx: &mut Context<Self>) -> Div {
        let small = || div().mt(u(4.)).text_size(u(11.)).text_color(look.dim);
        let refs = (!commit.refs.is_empty()).then(|| div().id("referencias").role(Role::Group).aria_label("Referencias del commit").flex().flex_wrap().gap(u(4.)).mt(u(4.)).max_h(u(38.)).overflow_y_scroll().children(commit.refs.iter().map(|name| {
            let remote = name.kind == GitRefKind::Remote;
            div().max_w_full().px(u(4.)).rounded(u(4.)).border_1().border_color(look.border).when(remote, |tag| tag.border_dashed()).bg(if remote { look.inset } else { look.selected }).text_color(if remote { look.ok } else { look.accent_strong }).font_family(MONO).text_size(u(11.)).line_height(u(14.)).truncate().child(name.name.clone())
        })));
        let parents = commit.parents.iter().map(|sha| {
            let parent = self.layout.positions.get(sha).and_then(|at| self.commits().get(*at));
            let (label, stuck, target) = (format!("Ir al padre {}{}", short(sha), parent.map(|parent| format!(": {}", parent.subject)).unwrap_or_default()), self.loading && parent.is_none(), sha.clone());
            off(press(SharedString::from(format!("padre-{sha}")), label, look).min_h(u(24.)).px(u(5.)).rounded(u(4.)).border_color(look.border).bg(look.inset).text_color(look.accent_strong).font_family(MONO).text_size(u(11.)).child(short(sha)), stuck)
                .when(!stuck, |parent| parent.on_click(cx.listener(move |history, _, window, cx| history.go(&target, window, cx))))
        });
        div().px(u(8.)).pt(u(3.)).pb(u(10.)).flex().flex_col()
            .child(small().flex().flex_wrap().child(div().font_family(MONO).child(short(&commit.sha))).child(format!(" · {} · {}", commit.author, moment(&commit.date)))).children(refs)
            .child(small().flex().flex_wrap().items_center().gap(u(4.)).child(match commit.parents.len() { 0 => "Sin padres en este historial", 1 => "Padre", _ => "Padres del merge" }).children(parents))
            .children(self.notice.clone().map(|text| small().id("padre-lejos").role(Role::Status).aria_label(text.clone()).child(text)))
    }

    /// El trozo de dibujo de una fila: las líneas que la cruzan y el punto de su commit.
    fn graph(&self, at: usize, width: f32, pitch: f32, look: Look, cx: &mut Context<Self>) -> Div {
        let (chosen, edges, count) = (self.at(), self.through.clone(), self.commits().len());
        let (extra, history) = (self.extra.clone(), cx.entity().downgrade());
        let (lane, merge) = (self.layout.nodes[at].lane, self.commits()[at].parents.len() > 1);
        let drawing = canvas(move |bounds, window, cx| {
            // La fila elegida mide lo que su detalle; al cambiar, las demás recolocan sus líneas.
            let more = (bounds.size.height / u(1.).to_pixels(window.rem_size()) - ROW).max(0.);
            if at == chosen && (extra.get() - more).abs() > 0.5 { extra.set(more); let history = history.clone(); cx.defer(move |cx| { let _ = history.update(cx, |_, cx| cx.notify()); }); }
            extra.get()
        }, move |bounds, extra, window, _| {
            let scale = u(1.).to_pixels(window.rem_size());
            let middle = |row: usize| (row as f32 - at as f32) * ROW + ROW / 2. + if row > chosen && at <= chosen { extra } else if row <= chosen && at > chosen { -extra } else { 0. };
            let place = |lane: usize, y: f32| point(bounds.left() + scale * (12. + lane as f32 * pitch), bounds.top() + scale * y);
            let tall = bounds.size.height / scale;
            window.with_content_mask(Some(ContentMask { bounds }), |window| for edge in &edges[at] {
                let loose = edge.to >= count;
                let to = if loose { middle(count - 1) + ROW / 2. + if chosen == count - 1 { extra } else { 0. } } else { middle(edge.to) };
                let ink = color(edge.start.max(edge.end), look);
                for piece in pieces(edge, middle(edge.from), to) {
                    let mut path = PathBuilder::stroke(scale * 1.4);
                    if loose { path = path.dash_array(&[scale * 3., scale * 3.]); }
                    match piece {
                        Piece::Straight { lane, from, to } => { let (from, to) = (from.max(-6.), to.min(tall + 6.)); if from >= to { continue; } path.move_to(place(lane, from)); path.line_to(place(lane, to)); }
                        Piece::Curve { start, end, from, to } => { if to < 0. || from > tall { continue; } let half = (from + to) / 2.; path.move_to(place(start, from)); path.cubic_bezier_to(place(end, to), place(start, half), place(end, half)); }
                    }
                    if let Ok(path) = path.build() { window.paint_path(path, ink); }
                }
            });
        }).size_full();
        let here = at == chosen;
        let size = if merge { 10. } else { 8. };
        let dot = div().absolute().top(u(ROW / 2. - size / 2.)).left(u(12. + lane as f32 * pitch - size / 2.)).size(u(size)).flex().items_center().justify_center().rounded_full().border_1().border_color(if here { look.accent_strong } else { color(lane, look) }).bg(if here { look.accent } else { look.surface })
            .when(merge, |dot| dot.child(div().size(u(3.)).rounded_full().bg(color(lane, look))));
        div().flex_none().relative().w(u(width)).child(div().absolute().inset_0().child(drawing)).child(dot)
    }

    fn row(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = Look::of(cx);
        let Some(commit) = self.commits().get(at).cloned() else { return self.more(look, cx) };
        let lanes = self.layout.lanes;
        let pitch = 18_f32.min(72. / lanes.saturating_sub(1).max(1) as f32);
        let width = 34_f32.max(24. + lanes.saturating_sub(1) as f32 * pitch);
        let here = at == self.at();
        let subject = if commit.subject.is_empty() { "Sin asunto".to_string() } else { commit.subject.clone() };
        let row = tip(press(SharedString::from(format!("commit-{}", commit.sha)), format!("{subject} · {}", day(&commit.date)), look), subject.clone()).tab_stop(here).aria_toggled(if here { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .w_full().min_h(u(ROW)).when(!here, |row| row.h(u(ROW))).justify_between().gap(u(10.)).px(u(8.)).py(u(6.)).rounded(u(10.)).when(here, |row| row.track_focus(&self.focus).bg(look.selected)).when(!here, |row| row.hover(move |row| row.bg(look.hover)))
            .child(div().min_w_0().font_weight(FontWeight::MEDIUM).when(!here, |text| text.truncate()).child(subject)).child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(day(&commit.date)))
            .on_click(cx.listener(move |history, _, window, cx| { window.focus(&history.focus, cx); history.choose(at); cx.notify(); }));
        div().flex().px(u(8.)).child(self.graph(at, width, pitch, look, cx)).child(div().flex_1().min_w_0().flex().flex_col().child(row).when(here, |cell| cell.child(self.detail(&commit, look, cx)))).into_any_element()
    }

    fn more(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        if !self.known.as_ref().is_some_and(|known| known.has_more) { return div().h(px(1.)).into_any_element(); }
        let (count, stuck) = (self.commits().len(), self.loading);
        let foot = div().flex().px(u(12.)).py(u(8.)).text_size(u(11.)).text_color(look.dim);
        if count >= HISTORY_LIMIT { return foot.child(format!("Se muestran hasta {HISTORY_LIMIT} commits.")).into_any_element(); }
        foot.child(off(button("mas-commits", "Cargar más commits", Kind::Plain, look), stuck).when(!stuck, |more| more.on_click(cx.listener(move |history, _, _, cx| history.read((count + HISTORY_PAGE).min(HISTORY_LIMIT), cx))))).into_any_element()
    }
}

impl Render for History {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let blank = match &self.known { None if self.error.is_none() => Some("Cargando historial…"), Some(known) if known.commits.is_empty() && !self.loading && self.error.is_none() => Some("El repositorio aún no tiene commits."), _ => None };
        let refresh = icon_button("actualizar-historial", "refresh", "Actualizar historial", 28., look);
        let again = |history: &mut Self, cx: &mut Context<Self>| history.read(history.limit, cx);
        div().id("historial-de-git").role(Role::Group).aria_label("Historial").relative().flex_initial().min_h_0().flex().flex_col().on_key_down(cx.listener(Self::key))
            .child(self.breadth.watch(&self.rows, cx.entity_id())).child(div().flex_none().flex().items_center().justify_between().px(u(12.)).pt(u(4.)).pb(u(8.)).child(div().text_size(u(12.)).font_weight(FontWeight::BOLD).child("Historial"))
                .child(off(refresh, self.loading).when(!self.loading, |button| button.on_click(cx.listener(move |history, _, _, cx| again(history, cx))))))
            .children(self.error.clone().map(|why| framed(failed("fallo-del-historial", why, look), look).child(link("reintentar-historial", "Reintentar", look).on_click(cx.listener(move |history, _, _, cx| again(history, cx))))))
            .children(blank.map(|text| empty("sin-historial", text, look)))
            .when(!self.commits().is_empty(), |history| history.child(list(self.rows.clone(), cx.processor(|history, at, window, cx| { let row = history.row(at, window, cx); history.breadth.row(row) })).with_sizing_behavior(ListSizingBehavior::Infer).flex_initial().min_h_0().w_full()))
            .when(self.known.is_some() && self.loading, |history| history.child(div().id("leyendo-historial").role(Role::Status).aria_label("Actualizando historial…").flex_none().mx(u(12.)).my(u(4.)).text_size(u(11.)).text_color(look.dim).child("Actualizando historial…")))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn edge(from: usize, to: usize, start: usize, end: usize) -> HistoryEdge { HistoryEdge { sha: "x".into(), from, to, start, end } }

    #[test]
    fn a_line_leaves_its_lane_at_once_and_comes_back_at_the_end() {
        assert_eq!(pieces(&edge(0, 3, 0, 0), 22., 154.), [Piece::Straight { lane: 0, from: 22., to: 154. }]);
        assert_eq!(pieces(&edge(0, 3, 0, 1), 22., 154.), [Piece::Curve { start: 0, end: 1, from: 22., to: 72. }, Piece::Straight { lane: 1, from: 72., to: 154. }]);
        assert_eq!(pieces(&edge(0, 3, 1, 0), 22., 154.), [Piece::Straight { lane: 1, from: 22., to: 104. }, Piece::Curve { start: 1, end: 0, from: 104., to: 154. }]);
        // Entre dos filas seguidas la curva ocupa todo el hueco.
        assert_eq!(pieces(&edge(0, 1, 0, 1), 22., 66.)[0], Piece::Curve { start: 0, end: 1, from: 22., to: 66. });
    }

    #[test]
    fn a_row_only_knows_the_lines_that_cross_it() {
        let commit = |sha: &str, parents: &[&str]| GitCommit { sha: sha.into(), parents: parents.iter().map(|sha| sha.to_string()).collect(), author: String::new(), date: String::new(), subject: String::new(), refs: vec![] };
        let rows = through(&layout_git_history(&[commit("a", &["c"]), commit("b", &["fuera"]), commit("c", &[])]));
        assert_eq!(rows.iter().map(Vec::len).collect::<Vec<_>>(), [1, 2, 2]);
    }

    #[test]
    fn a_date_shows_its_year_and_time_without_seconds() {
        assert_eq!(day("no es una fecha"), "Fecha desconocida");
        let shown = moment("2026-12-30T12:05:09Z");
        assert!(shown.starts_with("30 dic 2026, ") && shown.matches(':').count() == 1, "{shown}");
    }
}
