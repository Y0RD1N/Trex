//! Las ramas de un repositorio: verlas, cambiar de una a otra y crear una nueva. Es el mismo menú en la pestaña Git y en el
//! de uso; quien lo abre decide dónde sale y a qué vuelve.
use gpui_kit::component::input::{Input, InputEvent, InputState, MoveDown};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::repository::{GitBranch, GitBranches};

use super::{answer, moved, Repo};
use crate::link::run;
use crate::look::{icon, Look, MONO};
use crate::over::say;
use crate::ui::{button, entry, field, icon_button, menu_head, off, press, scratch, u, Kind};

/// Las que se dibujan: con más, se busca.
const MOST: usize = 200;
const ROW: f32 = 37.;

/// Lo que pide el menú a quien lo tiene abierto.
pub enum Leave { Close, Back }

pub struct Branches {
    repo: Entity<Repo>,
    query: Entity<InputState>,
    name: Entity<InputState>,
    known: Option<GitBranches>,
    creating: bool,
    loading: bool,
    /// La rama a la que se está cambiando, o vacío si se está creando una.
    pending: Option<String>,
    error: Option<SharedString>,
    round: u64,
    /// El foco de cada fila, para recorrerlas con las flechas.
    stops: Vec<FocusHandle>,
    scroll: ScrollHandle,
    /// Se abrió desde otro menú y se puede volver a él.
    inside: bool,
}

impl EventEmitter<Leave> for Branches {}

/// Lo que explica una rama debajo del ratón: a cuál sigue o qué pasa al elegirla.
fn detail(branch: &GitBranch, all: &[GitBranch]) -> Option<String> {
    if let Some(upstream) = &branch.upstream { return Some(upstream.strip_prefix("refs/remotes/").unwrap_or(upstream).into()); }
    branch.remote.then(|| all.iter().find(|local| !local.remote && local.upstream.as_ref() == Some(&branch.reference)).map_or("Crear rama local al elegirla".into(), |local| format!("Usar {}", local.name)))
}

/// El remoto de una rama y su nombre sin él.
fn origin(branch: &GitBranch) -> (Option<&str>, &str) {
    let origin = branch.reference.strip_prefix("refs/remotes/").and_then(|rest| rest.split_once('/')).map(|(origin, _)| origin);
    (origin, origin.and_then(|origin| branch.name.strip_prefix(origin)?.strip_prefix('/')).unwrap_or(&branch.name))
}

impl Branches {
    pub fn new(repo: Entity<Repo>, inside: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar rama…"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("feature/nueva-idea"));
        cx.subscribe_in(&query, window, |menu, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => if let Some(first) = menu.shown(cx).0.first().cloned() { menu.change(Some(first), window, cx); },
            _ => {}
        }).detach();
        cx.subscribe_in(&name, window, |menu, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => { menu.error = None; cx.notify(); }
            InputEvent::PressEnter { .. } => menu.change(None, window, cx),
            _ => {}
        }).detach();
        cx.observe(&repo, |_, _, cx| cx.notify()).detach();
        Self { repo, query, name, known: None, creating: false, loading: false, pending: None, error: None, round: 0, stops: Vec::new(), scroll: ScrollHandle::new(), inside }
    }

    /// Lo que se hace al abrirlo: empieza de cero y vuelve a leer las ramas.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |query, cx| query.set_value("", window, cx));
        self.name.update(cx, |name, cx| name.set_value("", window, cx));
        self.creating = false;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.focus(&self.query.clone(), window, cx);
        self.refresh(cx);
    }

    /// Después de que el menú se coloque: al abrirse se lleva el foco.
    fn focus(&self, field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        let focus = field.focus_handle(cx);
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.round += 1;
        (self.loading, self.error) = (true, None);
        let (round, cwd) = (self.round, self.repo.read(cx).cwd.clone());
        let read = run("git_branches", json!({ "cwd": cwd }), cx);
        cx.spawn(async move |menu, cx| {
            let read = answer::<GitBranches>(read).await;
            let _ = menu.update(cx, |menu, cx| {
                if menu.round != round { return; }
                menu.loading = false;
                match read { Ok(known) => menu.know(known, cx), Err(why) => menu.error = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn know(&mut self, known: GitBranches, cx: &mut Context<Self>) {
        let current = known.current.clone();
        self.known = Some(known);
        self.repo.update(cx, |repo, cx| repo.set_branch(current, cx));
    }

    /// Cambia a una rama o, sin ninguna, crea la que se escribió.
    fn change(&mut self, branch: Option<GitBranch>, window: &mut Window, cx: &mut Context<Self>) {
        if branch.as_ref().is_some_and(|branch| branch.current) { cx.emit(Leave::Close); return; }
        if self.repo.read(cx).busy(cx) || self.pending.is_some() || self.loading || self.known.is_none() { return; }
        let (cwd, name) = (self.repo.read(cx).cwd.clone(), self.name.read(cx).value().trim().to_string());
        if branch.is_none() && name.is_empty() { self.focus(&self.name.clone(), window, cx); return; }
        self.round += 1;
        (self.pending, self.error) = (Some(branch.as_ref().map(|branch| branch.reference.clone()).unwrap_or_default()), None);
        let made = branch.is_none();
        let asked = match branch { Some(branch) => run("git_switch_branch", json!({ "cwd": cwd, "reference": branch.reference }), cx), None => run("git_create_branch", json!({ "cwd": cwd, "name": name }), cx) };
        cx.spawn(async move |menu, cx| {
            let done = answer::<GitBranches>(asked).await;
            let _ = menu.update(cx, |menu, cx| {
                menu.pending = None;
                match done {
                    Ok(known) => {
                        let current = known.current.clone().unwrap_or_default();
                        if menu.repo.read(cx).cwd == cwd { menu.know(known, cx); cx.emit(Leave::Close); }
                        say(format!("{}: {current}", if made { "Rama creada" } else { "Rama actual" }), cx);
                    }
                    Err(why) => { if menu.repo.read(cx).cwd == cwd { menu.error = Some(why.clone().into()); } }
                }
                // Git pudo cambiar de rama antes de que fallara uno de sus guiones: se vuelve a mirar en los dos casos.
                moved(&cwd, cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Las que se ven, con las locales delante, y cuántas hay en total.
    fn shown(&self, cx: &App) -> (Vec<GitBranch>, usize) {
        let wanted = self.query.read(cx).value().trim().to_lowercase();
        let found: Vec<&GitBranch> = self.known.iter().flat_map(|known| &known.branches).filter(|branch| branch.name.to_lowercase().contains(&wanted)).collect();
        let (all, mut shown) = (found.len(), found.into_iter().take(MOST).cloned().collect::<Vec<_>>());
        shown.sort_by_key(|branch| branch.remote);
        (shown, all)
    }

    fn step(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.shown(cx).0.len().min(self.stops.len());
        let Some(at) = self.stops.iter().take(count).position(|stop| stop.is_focused(window)) else { return };
        let to = match event.keystroke.key.as_str() {
            "down" => (at + 1) % count, "up" if at == 0 => { self.focus(&self.query.clone(), window, cx); cx.stop_propagation(); return; }
            "up" => at - 1, "home" => 0, "end" => count - 1, _ => return,
        };
        self.go(to, window, cx);
        cx.stop_propagation();
    }

    fn go(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stop) = self.stops.get(to) else { return };
        window.focus(stop, cx);
        self.scroll.scroll_to_item(to);
        cx.notify();
    }

    fn row(&self, at: usize, branch: &GitBranch, stuck: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let all = self.known.as_ref().map_or(&[][..], |known| &known.branches);
        let said = [Some(branch.name.clone()), detail(branch, all)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let (origin, label) = origin(branch);
        let (chosen, pending) = (branch.current, self.pending.as_ref() == Some(&branch.reference));
        let stuck = stuck && !chosen || self.pending.is_some();
        let picked = branch.clone();
        let row = crate::ui::tip(press(SharedString::from(format!("rama-{}", branch.reference)), said.clone(), look), said).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False }).when_some(self.stops.get(at), |row, stop| row.track_focus(stop))
            .w_full().h(u(ROW)).px(u(10.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).when(chosen, |row| row.bg(look.accent.opacity(0.12))).when(!stuck, |row| row.hover(move |row| row.bg(look.hover)))
            .child(icon("branch", 14.).text_color(if chosen { look.accent_strong } else { look.muted }))
            .child(div().flex_1().min_w_0().truncate().font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(u(12.)).child(label.to_string()))
            .when(branch.remote, |row| row.child(div().flex_none().text_size(u(12.)).text_color(look.muted).child(origin.unwrap_or("Remota").to_string())))
            .when(pending, |row| row.child(scratch("cambiando-rama", 14., look.muted, window, cx))).when(chosen && !pending, |row| row.child(icon("check", 15.).text_color(look.accent_strong)));
        off(row, stuck).when(!stuck, |row| row.on_click(cx.listener(move |menu, _, window, cx| menu.change(Some(picked.clone()), window, cx)))).into_any_element()
    }

    fn list(&mut self, stuck: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (shown, all) = self.shown(cx);
        while self.stops.len() < shown.len() { self.stops.push(cx.focus_handle().tab_stop(true)); }
        let rows: Vec<AnyElement> = shown.iter().enumerate().map(|(at, branch)| self.row(at, branch, stuck, look, window, cx)).collect();
        let quiet = move |text: &'static str, wheel: Option<Svg>| div().id("sin-ramas").role(Role::Status).aria_label(text).size_full().flex().items_center().justify_center().gap(u(8.)).px(u(12.)).py(u(20.)).text_size(u(12.)).text_color(look.dim).children(wheel).child(text);
        let blank = if self.known.is_none() && self.loading { Some(quiet("Cargando ramas…", Some(scratch("cargando-ramas", 14., look.muted, window, cx)))) }
            else if !self.loading && shown.is_empty() && self.error.is_none() { Some(quiet(if self.query.read(cx).value().trim().is_empty() { "No hay ramas disponibles" } else { "No hay ramas con ese nombre" }, None)) } else { None };
        let tall = self.known.as_ref().map_or(2, |known| known.branches.len().clamp(1, 7)) as f32 * ROW;
        let ready = !stuck && self.known.is_some();
        let search = div().flex().items_center().gap(u(8.)).mt(u(4.)).mx(u(5.)).mb(u(9.)).px(u(10.)).py(u(4.)).rounded(u(10.)).border_1().border_color(if self.query.focus_handle(cx).contains_focused(window, cx) { look.strong } else { look.border }).bg(look.inset).text_color(look.dim)
            .capture_action(cx.listener(|menu, _: &MoveDown, window, cx| { menu.go(0, window, cx); cx.stop_propagation(); }))
            .child(icon("search", 14.)).child(div().flex_1().min_w_0().child(Input::new(&self.query).appearance(false).bordered(false).p_0().h(u(24.)).text_size(u(13.)).text_color(look.text).aria_label("Buscar ramas")));
        div().flex().flex_col().min_h_0().child(search)
            .when(self.repo.read(cx).busy(cx), |menu| menu.child(note("ramas-ocupado", "Puedes cambiar de rama cuando termine la tarea del agente.", look)))
            .child(div().id("lista-de-ramas").role(Role::Group).aria_label("Ramas").track_scroll(&self.scroll).h(u(tall)).flex_shrink_1().min_h_0().overflow_y_scroll().on_key_down(cx.listener(Self::step)).children(self.error.clone().map(|why| wrong(why, look))).children(blank).children(rows))
            .when(all > shown.len(), |menu| menu.child(note("ramas-de-mas", format!("{} de {all} ramas. Usa la búsqueda para encontrar otra.", shown.len()), look)))
            .child(div().mt(u(6.)).pt(u(6.)).border_t_1().border_color(look.subtle).child(off(entry("crear-rama", Some("plus"), "Crear rama", look), !ready)
                .when(ready, |row| row.on_click(cx.listener(|menu, _, window, cx| {
                    let typed = menu.query.read(cx).value();
                    menu.name.update(cx, |name, cx| name.set_value(typed.trim().to_string(), window, cx));
                    (menu.creating, menu.error) = (true, None);
                    menu.focus(&menu.name.clone(), window, cx);
                    cx.notify();
                })))))
    }

    fn form(&self, stuck: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let pending = self.pending.is_some();
        let stuck = stuck || self.name.read(cx).value().trim().is_empty();
        let from = self.known.as_ref().and_then(|known| known.current.clone()).or_else(|| self.repo.read(cx).branch.clone()).unwrap_or_default();
        let make = button("crear-y-cambiar", if pending { "Creando…" } else { "Crear y cambiar" }, Kind::Primary, look);
        div().px(u(6.)).pt(u(4.)).pb(u(6.)).flex().flex_col()
            .child(div().mb(u(8.)).text_size(u(12.)).text_color(look.muted).child("Nombre de la nueva rama"))
            .child(off_field(field(&self.name, "Nombre de la nueva rama", look, window, cx).font_family(MONO), pending))
            .child(div().flex().items_center().gap(u(6.)).mt(u(12.)).mb(u(20.)).text_size(u(11.)).text_color(look.dim).child("Desde").child(div().min_w_0().flex().items_center().gap(u(4.)).font_family(MONO).text_color(look.muted).child(icon("branch", 12.)).child(div().min_w_0().truncate().child(from))))
            .children(self.error.clone().map(|why| wrong(why, look)))
            .when(self.repo.read(cx).busy(cx), |form| form.child(note("crear-ocupado", "Puedes crear una rama cuando termine la tarea del agente.", look)))
            .child(div().flex().justify_end().child(off(if pending { make.child(scratch("creando-rama", 13., look.app, window, cx)) } else { make }, stuck).when(!stuck, |make| make.on_click(cx.listener(|menu, _, window, cx| menu.change(None, window, cx))))))
    }
}

fn off_field(field: Div, off: bool) -> Div { field.when(off, |field| field.opacity(0.55)) }
fn note(id: &'static str, text: impl Into<SharedString>, look: Look) -> Stateful<Div> { let text = text.into(); div().id(id).role(Role::Status).aria_label(text.clone()).px(u(10.)).py(u(8.)).text_size(u(11.)).line_height(relative(1.5)).text_color(look.muted).child(text) }
fn wrong(why: SharedString, look: Look) -> Stateful<Div> { div().id("fallo-de-ramas").role(Role::Alert).aria_label(why.clone()).m(u(4.)).px(u(10.)).py(u(8.)).rounded(u(10.)).bg(look.danger.opacity(0.08)).text_color(look.danger).text_size(u(11.)).line_height(relative(1.5)).child(why) }

impl Render for Branches {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let title = if self.creating { "Crear rama" } else { "Ramas" };
        let (pending, creating) = (self.pending.is_some(), self.creating);
        let stuck = self.repo.read(cx).busy(cx) || pending || self.loading;
        let back = (!pending && (creating || self.inside)).then(|| press("ramas-volver", "Volver", look).size(u(28.)).justify_center().rounded(u(8.)).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("chevron", 14.).with_transformation(Transformation::rotate(percentage(0.5))))
            .on_click(cx.listener(move |menu, _, window, cx| if creating { (menu.creating, menu.error) = (false, None); menu.focus(&menu.query.clone(), window, cx); cx.notify(); } else { cx.emit(Leave::Back); })));
        let refresh = (!creating).then(|| if self.loading { div().size(u(28.)).flex().items_center().justify_center().child(scratch("leyendo-ramas", 14., look.muted, window, cx)).into_any_element() }
            else { off(icon_button("actualizar-ramas", "refresh", "Actualizar ramas", 28., look), pending).when(!pending, |button| button.on_click(cx.listener(|menu, _, _, cx| menu.refresh(cx)))).into_any_element() });
        let close = icon_button("cerrar-ramas", "close", "Cerrar", 28., look).on_click(cx.listener(|_, _, _, cx| cx.emit(Leave::Close)));
        let head = menu_head(title, back, refresh.into_iter().collect(), close, look);
        let body = if creating { self.form(stuck, look, window, cx) } else { self.list(stuck, look, window, cx) };
        div().id("ramas").role(Role::Dialog).aria_label(if creating { "Crear rama" } else { "Ramas de Git" }).min_h_0().flex().flex_col().child(head).child(body)
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn branch(reference: &str, upstream: Option<&str>) -> GitBranch {
        let remote = reference.starts_with("refs/remotes/");
        GitBranch { name: reference.trim_start_matches("refs/heads/").trim_start_matches("refs/remotes/").into(), reference: reference.into(), remote, current: false, upstream: upstream.map(String::from) }
    }

    #[test]
    fn a_remote_branch_says_what_happens_when_it_is_chosen() {
        let all = [branch("refs/heads/main", Some("refs/remotes/origin/main")), branch("refs/remotes/origin/main", None), branch("refs/remotes/origin/feature/pago", None), branch("refs/heads/suelta", None)];
        assert_eq!([0, 1, 2, 3].map(|at: usize| detail(&all[at], &all)), [Some("origin/main".into()), Some("Usar main".into()), Some("Crear rama local al elegirla".into()), None]);
        assert_eq!([0, 2].map(|at: usize| origin(&all[at])), [(None, "main"), (Some("origin"), "feature/pago")]);
    }
}
