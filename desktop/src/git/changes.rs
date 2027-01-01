//! La pestaña Git: en qué rama está el proyecto y si está al día, los archivos cambiados con sus diferencias, el commit y
//! la comparación con otra rama. El historial, las solicitudes y los espacios de trabajo son vistas suyas.
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::format::format_clock;
use trex_engine::chat::repository::{git_diff_rows, short_names, GitBranches, GitDiff, GitFile, GitStatus};
use trex_engine::chat::{DiffKind, DiffLine};

use super::branches::{Branches, Leave};
use super::history::History;
use super::pulls::Pulls;
use super::spaces::Spaces;
use super::{answer, delta, empty, failed, framed, hint, link, moved, tick, Breadth, Moved, Repo};
use crate::clock::now;
use crate::link::run;
use crate::look::{icon, Look, MONO};
use crate::over::say;
use crate::ui::{button, chevron, floating, icon_button, off, press, scratch, select, tip, tip_closed, u, Choice, Kind, Opener};

/// Cada cuánto se vuelve a mirar el repositorio, y cada cuánto se pregunta además al remoto.
const LOOK: Duration = Duration::from_secs(10);
const FETCH: Duration = Duration::from_secs(60);
/// El ancho de los selectores: el del panel sin sus márgenes.
const WIDE: f32 = 274.;
/// Lo que se dibuja de más por debajo de lo que se ve: el panel mide lo que su contenido hasta llenar el chat.
const AHEAD: Pixels = px(1200.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section { Changes, Compare, Pulls, Spaces }

impl Section {
    const ALL: [Self; 4] = [Self::Changes, Self::Compare, Self::Pulls, Self::Spaces];
    fn label(self) -> &'static str { match self { Self::Changes => "Cambios", Self::Compare => "Comparar", Self::Pulls => "PRs", Self::Spaces => "Espacios" } }
}

/// Lo que se hace con el repositorio.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act { Commit, Push, Pull }

/// Si el panel se está viendo: lo que no se ve no se consulta.
pub type Seen = Rc<dyn Fn(&App) -> bool>;

/// Las diferencias del archivo abierto.
enum Patch { Reading, Shown { rows: Rc<Vec<DiffLine>>, widest: usize, cut: bool }, Failed }

pub struct GitPanel {
    repo: Entity<Repo>,
    seen: Seen,
    branches: Entity<Branches>,
    choosing: bool,
    history: Entity<History>,
    pulls: Entity<Pulls>,
    spaces: Entity<Spaces>,
    cwd: String,
    state: Option<GitStatus>,
    known: Option<GitBranches>,
    loading: bool,
    pending: Option<Act>,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    message: Entity<TextareaState>,
    selected: Vec<String>,
    section: Section,
    /// Con qué se compara: `incoming` son los cambios del remoto que faltan por traer.
    base: SharedString,
    remote: Option<SharedString>,
    path: Option<String>,
    comparison: Option<GitDiff>,
    patch: Option<Patch>,
    trouble: Option<SharedString>,
    checked: Option<u64>,
    /// La sincronización, abierta o cerrada a mano. Sin tocar, se abre cuando hay algo que atender.
    options: Option<bool>,
    past: bool,
    /// Cambia con la carpeta y con cada acción: lo que se pidió antes ya no vale.
    round: u64,
    compared: u64,
    opened: u64,
    fetched: Instant,
    watch: Option<Task<()>>,
    rows: ListState,
    breadth: Breadth,
    /// El nombre corto de cada archivo de la lista.
    names: Rc<Vec<String>>,
    stops: [FocusHandle; 4],
    clock: FocusHandle,
}

impl GitPanel {
    pub fn new(repo: Entity<Repo>, seen: Seen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let branches = cx.new(|cx| Branches::new(repo.clone(), false, window, cx));
        cx.subscribe(&branches, |panel, _, _: &Leave, cx| { panel.choosing = false; cx.notify(); }).detach();
        let message = cx.new(|cx| TextareaState::new(window, cx).placeholder("Mensaje de commit…").auto_grow(2, 7));
        cx.subscribe(&message, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); }).detach();
        cx.observe(&repo, |panel, repo, cx| { if repo.read(cx).cwd != panel.cwd { panel.start(cx); } cx.notify(); }).detach();
        cx.subscribe(&repo, |panel, _, _: &Moved, cx| if (panel.seen)(cx) { panel.refresh(false, false, cx); }).detach();
        cx.observe_window_activation(window, |panel, window, cx| if window.is_window_active() && (panel.seen)(cx) { panel.look(cx); }).detach();
        let history = cx.new(|cx| History::new(repo.clone(), cx));
        let pulls = cx.new(|cx| Pulls::new(repo.clone(), window, cx));
        cx.observe(&pulls, |_, _, cx| cx.notify()).detach();
        let spaces = cx.new(|cx| Spaces::new(repo.clone(), cx));
        let mut panel = Self { repo, seen, branches, choosing: false, history, pulls, spaces, cwd: String::new(), state: None, known: None, loading: false, pending: None, error: None, notice: None, message, selected: Vec::new(), section: Section::Changes,
            base: "incoming".into(), remote: None, path: None, comparison: None, patch: None, trouble: None, checked: None, options: None, past: false, round: 0, compared: 0, opened: 0, fetched: Instant::now(), watch: None,
            rows: ListState::new(0, ListAlignment::Top, AHEAD), breadth: Breadth::default(), names: Rc::default(), stops: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)), clock: cx.focus_handle().tab_stop(true) };
        panel.start(cx);
        panel
    }

    /// Otra carpeta: nada de lo anterior vale.
    fn start(&mut self, cx: &mut Context<Self>) {
        self.cwd = self.repo.read(cx).cwd.clone();
        self.round += 1;
        (self.state, self.known, self.checked, self.error, self.notice, self.loading, self.remote) = (None, None, None, None, None, false, None);
        self.selected.clear();
        self.close_file();
        self.watch = None;
    }

    // --- Leer -------------------------------------------------------------------------------

    /// Se mira al abrirlo y mientras se vea; al dejar de verse, se para hasta la próxima vez.
    fn attend(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_some() || self.repo.read(cx).branch.is_none() { return; }
        self.fetched = Instant::now();
        self.watch = Some(cx.spawn(async move |panel, cx| {
            // La primera lectura va fuera del dibujo que la pidió.
            let _ = panel.update(cx, |panel, cx| panel.refresh(true, false, cx));
            loop {
                cx.background_executor().timer(LOOK).await;
                let more = panel.update(cx, |panel, cx| { let seen = (panel.seen)(cx); if seen { panel.look(cx); } else { panel.watch = None; } seen });
                if !more.unwrap_or(false) { return; }
            }
        }));
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let fetch = self.fetched.elapsed() >= FETCH;
        if fetch { self.fetched = Instant::now(); }
        self.refresh(fetch, false, cx);
    }

    fn refresh(&mut self, fetch: bool, keep_error: bool, cx: &mut Context<Self>) {
        if self.loading || self.pending.is_some() || self.repo.read(cx).branch.is_none() { return; }
        self.loading = true;
        let (round, cwd) = (self.round, self.cwd.clone());
        let asked = run("git_project_status", json!({ "cwd": cwd, "fetch": fetch, "remote": self.remote }), cx);
        cx.spawn(async move |panel, cx| {
            let state = answer::<GitStatus>(asked).await;
            let more = panel.update(cx, |panel, cx| {
                if panel.round != round { return None; }
                cx.notify();
                match state {
                    Ok(state) => {
                        if !keep_error { panel.error = None; }
                        if fetch { panel.checked = state.remote_error.is_none().then(now); }
                        panel.accept(state, cx);
                        Some(run("git_branches", json!({ "cwd": cwd }), cx))
                    }
                    Err(why) => { panel.loading = false; if !keep_error { panel.error = Some(why.into()); } None }
                }
            });
            let Ok(Some(asked)) = more else { return };
            let known = answer::<GitBranches>(asked).await;
            let _ = panel.update(cx, |panel, cx| {
                if panel.round != round { return; }
                panel.loading = false;
                match known {
                    Ok(known) => {
                        if panel.base == "incoming" && panel.state.as_ref().is_some_and(|state| state.upstream.is_none()) {
                            if let Some(other) = known.branches.iter().find(|branch| !branch.current) { panel.base = other.reference.clone().into(); panel.compare(cx); }
                        }
                        panel.known = Some(known);
                    }
                    Err(why) => if !keep_error { panel.error = Some(why.into()); },
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// El estado recién leído. Lo elegido y lo abierto siguen si siguen existiendo.
    fn accept(&mut self, state: GitStatus, cx: &mut Context<Self>) {
        let (mut other, mut moved, mut fresh) = (false, false, true);
        if let Some(old) = &self.state {
            other = old.branch != state.branch;
            moved = (&old.remote, &old.remote_error, &old.operation, old.behind, old.ahead) != (&state.remote, &state.remote_error, &state.operation, state.behind, state.ahead);
            fresh = old.token != state.token || old.behind != state.behind;
        }
        if other || moved { self.options = None; }
        let branch = state.branch.clone().or_else(|| state.head.as_ref().map(|head| head.chars().take(7).collect()));
        let section = self.section(cx);
        if other { self.selected.clear(); }
        self.selected.retain(|path| state.files.iter().any(|file| file.path == *path && !file.conflicted));
        if other || section == Section::Changes && self.path.as_ref().is_some_and(|path| !state.files.iter().any(|file| file.path == *path)) { self.close_file(); }
        self.state = Some(state);
        self.repo.update(cx, |repo, cx| repo.set_branch(branch, cx));
        self.count(cx);
        if fresh {
            if section == Section::Compare { self.compare(cx); } else if let Some(path) = self.path.clone() { self.read_patch(path, cx); }
        }
        self.follow_past(cx);
        let target = self.state.as_ref().map(pull_target).unwrap_or_default();
        self.pulls.update(cx, |pulls, cx| pulls.aim(target, cx));
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        if self.section(cx) != Section::Compare || self.state.is_none() { return; }
        self.compared += 1;
        (self.comparison, self.trouble) = (None, None);
        self.close_file();
        self.count(cx);
        let compared = self.compared;
        let asked = run("git_project_diff", json!({ "cwd": self.cwd, "path": null, "base": self.base, "remote": self.remote }), cx);
        cx.spawn(async move |panel, cx| {
            let read = answer::<GitDiff>(asked).await;
            let _ = panel.update(cx, |panel, cx| {
                if panel.compared != compared { return; }
                match read { Ok(diff) => panel.comparison = Some(diff), Err(why) => panel.trouble = Some(why.into()) }
                panel.count(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn close_file(&mut self) { (self.path, self.patch) = (None, None); self.opened += 1; self.rows.remeasure(); }

    fn read_patch(&mut self, path: String, cx: &mut Context<Self>) {
        self.opened += 1;
        let opened = self.opened;
        // Al releer el mismo archivo se sigue viendo lo de antes hasta que llega lo nuevo.
        if self.path.as_ref() != Some(&path) || self.patch.is_none() { self.patch = Some(Patch::Reading); }
        self.trouble = None;
        let base = (self.section(cx) == Section::Compare).then(|| self.base.clone());
        let asked = run("git_project_diff", json!({ "cwd": self.cwd, "path": path, "base": base, "remote": self.remote }), cx);
        self.path = Some(path);
        self.rows.remeasure();
        cx.spawn(async move |panel, cx| {
            let read = answer::<GitDiff>(asked).await;
            let _ = panel.update(cx, |panel, cx| {
                if panel.opened != opened { return; }
                panel.patch = Some(match read {
                    Ok(diff) => {
                        let rows: Vec<DiffLine> = git_diff_rows(&diff.patch).into_iter().map(|row| DiffLine::new(row.kind, row.text.replace('\t', "    "))).collect();
                        let widest = rows.iter().enumerate().max_by_key(|(_, row)| row.text.chars().count()).map_or(0, |(at, _)| at);
                        Patch::Shown { rows: Rc::new(rows), widest, cut: diff.truncated }
                    }
                    Err(why) => { panel.trouble = Some(why.into()); Patch::Failed }
                });
                panel.rows.remeasure();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Pone al día cuántas filas hay: la cabecera, los archivos y el pie.
    fn count(&mut self, cx: &App) {
        let files = self.files(self.section(cx));
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        let (names, count, had) = (short_names(&paths), files.len() + 2, self.rows.item_count());
        self.names = Rc::new(names);
        if had == 0 { self.rows.reset(count); } else if had != count { self.rows.splice(had.min(count).saturating_sub(1)..had, count + 1 - had.min(count)); }
        self.rows.remeasure();
    }

    // --- Lo que se hace ---------------------------------------------------------------------

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.state else { return };
        if self.pending.is_some() || self.loading || self.repo.read(cx).busy(cx) { return; }
        let (name, done) = match act { Act::Commit => ("commit", "Commit creado"), Act::Push => ("push", "Rama subida al remoto"), Act::Pull => ("pull", "Cambios remotos incorporados") };
        let paths = if act == Act::Commit { self.selected.clone() } else { Vec::new() };
        let asked = run("git_project_action", json!({ "cwd": self.cwd, "token": state.token, "action": name, "paths": paths, "message": self.message.read(cx).value(), "remote": self.remote }), cx);
        (self.pending, self.error, self.notice) = (Some(act), None, None);
        let (round, cwd) = (self.round, self.cwd.clone());
        cx.spawn_in(window, async move |panel, cx| {
            let read = answer::<GitStatus>(asked).await;
            let _ = panel.update_in(cx, |panel, window, cx| {
                let here = panel.round == round;
                if here { panel.pending = None; }
                match read {
                    Ok(state) => {
                        let told: SharedString = state.warning.as_ref().map_or_else(|| done.to_string(), |warning| format!("{done}. {warning}")).into();
                        say(told.clone(), cx);
                        if here {
                            panel.accept(state, cx);
                            panel.notice = Some(told);
                            if act == Act::Commit { panel.message.update(cx, |message, cx| message.set_value("", window, cx)); panel.selected.clear(); }
                        }
                        moved(&cwd, cx);
                    }
                    // La lista pudo cambiar mientras tanto: se vuelve a leer sin borrar el fallo.
                    Err(why) => if here { panel.error = Some(why.into()); panel.refresh(false, true, cx); },
                }
                panel.rows.remeasure();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn sections(&self, cx: &App) -> Vec<Section> {
        let repo = self.repo.read(cx);
        let branch = repo.branch.is_some();
        Section::ALL.into_iter().filter(|section| match section { Section::Changes | Section::Compare => branch, Section::Pulls => repo.github(cx), Section::Spaces => branch && repo.project(cx).is_some() }).collect()
    }

    /// La que se ve: la elegida si se ofrece.
    fn section(&self, cx: &App) -> Section { let sections = self.sections(cx); if sections.contains(&self.section) { self.section } else { sections.first().copied().unwrap_or(Section::Changes) } }

    fn go(&mut self, section: Section, cx: &mut Context<Self>) {
        (self.section, self.past, self.trouble) = (section, false, None);
        self.follow_past(cx);
        self.close_file();
        self.rows.reset(0);
        self.count(cx);
        self.compare(cx);
        cx.notify();
    }

    fn files(&self, section: Section) -> &[GitFile] {
        match section { Section::Changes => self.state.as_ref().map_or(&[], |state| &state.files), Section::Compare => self.comparison.as_ref().map_or(&[], |diff| &diff.files), _ => &[] }
    }

    fn toggle_past(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.past = !self.past;
        if !self.past { window.focus(&self.clock, cx); }
        self.follow_past(cx);
        cx.notify();
    }

    /// El historial abierto se relee cuando hay otro commit, otra rama o novedades del remoto.
    fn follow_past(&mut self, cx: &mut Context<Self>) {
        let state = self.state.as_ref();
        let (revision, past) = (format!("{:?}:{:?}:{:?}", state.and_then(|state| state.branch.as_ref()), state.and_then(|state| state.head.as_ref()), self.checked), self.past);
        self.history.update(cx, |history, cx| history.revise(revision, past, cx));
    }

    // --- La cabecera ------------------------------------------------------------------------

    fn head(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(branch) = self.repo.read(cx).branch.clone() else { return div() };
        let section = self.section(cx);
        let open = self.choosing;
        let trigger = tip_closed(press("rama-actual", format!("Rama de Git: {branch}. Ver ramas"), look), format!("Rama de Git: {branch}"), open).w_full().px(u(6.)).py(u(4.)).gap(u(4.)).rounded(u(8.)).font_family(MONO).text_size(u(11.)).text_color(look.text).hover(move |button| button.bg(look.hover))
            .child(icon("branch", 16.)).child(div().flex_1().min_w_0().truncate().child(branch)).child(icon("chevron", 11.).with_transformation(Transformation::rotate(percentage(if open { 0.75 } else { 0.25 }))));
        let branches = self.branches.clone();
        let menu = Popover::new("menu-de-ramas").anchor(Anchor::TopLeft).appearance(false).open(open).on_open_change(cx.listener(|panel, open: &bool, window, cx| {
            panel.choosing = *open;
            if *open { panel.branches.update(cx, |branches, cx| branches.open(window, cx)); }
            cx.notify();
        })).trigger(Opener::new(trigger, look)).content(move |_, _, _| floating(look).w(u(316.)).max_h(u(440.)).child(branches.clone()));
        let sync = self.state.as_ref().map(|state| {
            let expanded = self.expanded(state);
            let words = move |text: &'static str| div().child(text).into_any_element();
            let inside: Vec<AnyElement> = if state.ahead > 0 || state.behind > 0 {
                vec![icon("arrow-up", 13.).text_color(look.accent_strong).into_any_element(), div().child(state.ahead.to_string()).into_any_element(), icon("arrow-down", 13.).text_color(look.accent_strong).into_any_element(), div().child(state.behind.to_string()).into_any_element()]
            } else if state.detached { vec![words("HEAD")] } else if state.remote_error.is_some() || state.operation.is_some() { vec![words("Revisar")] } else if state.upstream.is_none() { vec![words("Remoto")] }
            else if self.checked.is_some() { vec![icon("check", 14.).text_color(look.accent_strong).into_any_element(), words("Al día")] } else { vec![words("Sincronizar")] };
            let help = state.remote_error.clone().or_else(|| self.checked.map(|at| format!("Remoto comprobado a las {}", format_clock(at)))).unwrap_or_else(|| "Rama y sincronización".into());
            tip(press("sincronizacion", format!("Sincronización de Git, {} por subir, {} por traer", state.ahead, state.behind), look), help).aria_expanded(expanded).gap(u(4.)).px(u(6.)).py(u(4.)).rounded(u(8.)).text_size(u(12.)).text_color(if expanded { look.text } else { look.muted }).when(expanded, |button| button.bg(look.hover))
                .hover(move |button| button.bg(look.hover).text_color(look.text)).children(inside).on_click(cx.listener(move |panel, _, _, cx| { panel.options = Some(!expanded); panel.rows.remeasure(); cx.notify(); }))
        });
        let past = self.past;
        let history = tip(press("historial", "Historial", look), if past { "Volver a archivos" } else { "Historial de commits" }).track_focus(&self.clock).aria_toggled(if past { accesskit::Toggled::True } else { accesskit::Toggled::False }).size(u(28.)).justify_center().rounded(u(12.))
            .text_color(if past { look.accent_strong } else { look.muted }).when(past, |button| button.bg(look.selected)).hover(move |button| button.bg(look.hover)).child(icon("history", 16.)).on_click(cx.listener(|panel, _, window, cx| panel.toggle_past(window, cx)));
        let refresh = (!past && matches!(section, Section::Changes | Section::Compare)).then(|| {
            if self.loading { return div().size(u(28.)).flex().items_center().justify_center().child(scratch("leyendo-git", 13., look.muted, window, cx)).into_any_element(); }
            let stuck = self.pending.is_some();
            off(icon_button("actualizar-git", "refresh", "Actualizar archivos y consultar el remoto", 28., look).aria_label("Comprobar cambios remotos"), stuck).when(!stuck, |button| button.on_click(cx.listener(|panel, _, _, cx| { panel.fetched = Instant::now(); panel.refresh(true, false, cx); }))).into_any_element()
        });
        div().flex_none().flex().items_center().justify_between().gap(u(8.)).px(u(12.)).pt(u(12.)).pb(u(4.)).child(div().flex_1().min_w_0().child(menu))
            .child(div().flex().flex_none().items_center().gap(u(4.)).children(sync).child(history).children(refresh))
    }

    fn expanded(&self, state: &GitStatus) -> bool { self.options.unwrap_or(state.ahead > 0 || state.behind > 0 || state.detached || state.operation.is_some() || state.remote_error.is_some()) }

    /// Nada que cambie el repositorio mientras trabaja el agente o hay algo a medias.
    fn stuck(&self, state: &GitStatus, busy: bool) -> bool { busy || self.pending.is_some() || self.loading || state.operation.is_some() || state.files.iter().any(|file| file.conflicted) }

    fn sync(&self, state: &GitStatus, busy: bool, look: Look, cx: &mut Context<Self>) -> Div {
        let panel = cx.entity();
        let remotes = (state.remotes.len() > 1).then(|| {
            let chosen = self.remote.clone().or_else(|| state.remote.clone().map(Into::into)).unwrap_or_default();
            select("remoto-de-git", "Remoto de Git", state.remotes.iter().map(|name| Choice::new(name.clone(), name.clone())).collect(), &chosen, WIDE, look, move |name, _, cx| panel.update(cx, |panel, cx| { panel.remote = Some(name); panel.round += 1; panel.loading = false; panel.refresh(true, false, cx); }))
        });
        let follows = state.upstream.as_ref().map(|upstream| upstream.strip_prefix("refs/remotes/").unwrap_or(upstream).to_string()).unwrap_or_else(|| state.remote.as_ref().map_or("Sin remoto".into(), |remote| format!("{remote} · Sin seguimiento")));
        let checked = self.checked.filter(|_| state.remote_error.is_none()).map(|at| format!(" · {}", format_clock(at))).unwrap_or_default();
        let (stuck, diverged) = (self.stuck(state, busy), state.ahead > 0 && state.behind > 0);
        let action = |id: &'static str, mark: &'static str, label: &'static str, help: &'static str, count: u64, said: String, stuck: bool, act: Act, cx: &mut Context<Self>| off(tip(press(id, format!("{label}. {said}"), look), help).flex_1().min_w_0().h(u(28.)).px(u(10.)).gap(u(8.)).rounded(u(12.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM)
            .child(icon(mark, 13.)).child(div().flex_1().child(label)).child(div().min_w(u(18.)).text_right().font_family(MONO).font_weight(FontWeight::NORMAL).text_size(u(11.)).text_color(look.dim).child(count.to_string())), stuck)
            .when(!stuck, |button| button.hover(move |button| button.bg(look.hover)).on_click(cx.listener(move |panel, _, window, cx| panel.act(act, window, cx))));
        let actions = (state.remote.is_some() && (state.upstream.is_none() || state.ahead > 0 || state.behind > 0)).then(|| div().flex().gap(u(4.)).pt(u(8.)).border_t_1().border_color(look.border)
            .child(action("subir-rama", "arrow-up", if self.pending == Some(Act::Push) { "Subiendo…" } else { "Push" }, "Subir los commits de esta rama al remoto", state.ahead, format!("{} commits por subir", state.ahead), stuck || state.head.is_none() || state.ahead == 0 && state.upstream.is_some(), Act::Push, cx))
            .child(action("traer-rama", "arrow-down", if self.pending == Some(Act::Pull) { "Trayendo…" } else { "Pull" }, "Traer los commits remotos a esta rama", state.behind, format!("{} commits por traer", state.behind), stuck || state.behind == 0 || diverged || state.total_files > 0, Act::Pull, cx)));
        div().id("rama-y-sincronizacion").role(Role::Group).aria_label("Rama y sincronización").flex().flex_col().gap(u(6.)).mt(u(2.)).mx(u(14.)).mb(u(10.)).pt(u(6.)).pb(u(10.)).border_b_1().border_color(look.border).children(remotes)
            .child(div().min_w_0().px(u(4.)).pb(u(2.)).truncate().text_size(u(11.)).text_color(look.dim).child(format!("{follows}{checked}"))).children(actions)
            .when(diverged, |card| card.child(div().flex().flex_wrap().items_center().child(hint("Las ramas han divergido.", look)).child(press("comparar-ramas", "Comparar ramas", look).px(u(6.)).py(u(4.)).rounded(u(8.)).text_size(u(12.)).text_color(look.accent_strong).hover(move |button| button.bg(look.hover).text_color(look.text)).child("Comparar ramas")
                .on_click(cx.listener(|panel, _, _, cx| { panel.base = "incoming".into(); panel.go(Section::Compare, cx); })))))
            .when(state.behind > 0 && state.total_files > 0, |card| card.child(hint("Confirma o guarda tus cambios locales para poder hacer pull.", look)))
            .when(state.detached, |card| card.child(hint("HEAD separado. Elige una rama para confirmar o sincronizar.", look)))
            .children(state.operation.as_ref().map(|operation| hint(format!("Git tiene una operación pendiente: {operation}. Resuélvela antes de continuar."), look)))
            .children(state.remote_error.as_ref().map(|why| failed("remoto-fallido", format!("No se pudo comprobar el remoto: {why}"), look))).into_div()
    }

    /// Lo que va encima de cualquier sección: la sincronización, los avisos y las pestañas.
    fn top(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let busy = self.repo.read(cx).busy(cx);
        let branch = self.repo.read(cx).branch.is_some();
        let sync = self.state.as_ref().filter(|state| branch && self.expanded(state)).map(|state| self.sync(state, busy, look, cx));
        let alert = self.error.clone().map(|why| framed(failed("fallo-de-git", why, look), look).child(link("releer-git", "Actualizar estado", look).on_click(cx.listener(|panel, _, _, cx| panel.refresh(false, false, cx)))));
        let notice = self.notice.clone().map(|text| div().id("hecho-en-git").role(Role::Status).aria_label(text.clone()).flex().items_center().gap(u(6.)).mx(u(16.)).mb(u(12.)).text_size(u(11.)).text_color(look.ok).child(icon("check", 13.)).child(div().min_w_0().child(text)));
        div().flex().flex_col().children(sync).when(busy, |top| top.child(hint("Podrás sincronizar cuando termine el agente.", look).mx(u(16.)).mb(u(12.)))).children(alert).children(notice).when(!self.past, |top| top.child(self.tabs(look, window, cx)))
    }

    fn tabs(&self, look: Look, _: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (sections, shown, count) = (self.sections(cx), self.section(cx), self.repo.read(cx).links.len());
        let order: Vec<(Section, FocusHandle)> = sections.iter().map(|section| (*section, self.stops[*section as usize].clone())).collect();
        div().id("vista-de-git").role(Role::TabList).aria_label("Vista de Git").flex().flex_none().items_center().gap(u(2.)).px(u(8.)).py(u(4.)).overflow_x_scroll()
            .on_key_down(cx.listener(move |panel, event: &KeyDownEvent, window, cx| {
                let Some(at) = order.iter().position(|(_, stop)| stop.is_focused(window)) else { return };
                let to = match event.keystroke.key.as_str() { "left" => (at + order.len() - 1) % order.len(), "right" => (at + 1) % order.len(), "home" => 0, "end" => order.len() - 1, _ => return };
                window.focus(&order[to].1, cx);
                panel.go(order[to].0, cx);
                cx.stop_propagation();
            }))
            .children(sections.into_iter().map(|section| {
                let on = section == shown;
                press(SharedString::from(format!("git-{}", section.label())), section.label(), look).role(Role::Tab).aria_selected(on).track_focus(&self.stops[section as usize]).flex_grow_1().justify_center().min_h(u(28.)).px(u(8.)).py(u(4.)).rounded(u(8.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM)
                    .map(|tab| if on { tab.bg(look.selected).text_color(look.text) } else { tab.text_color(look.muted).hover(move |tab| tab.text_color(look.text)) }).child(section.label())
                    .when(section == Section::Pulls && count > 0, |tab| tab.child(div().ml(u(6.)).font_weight(FontWeight::NORMAL).text_color(look.dim).child(count.to_string())))
                    .on_click(cx.listener(move |panel, _, _, cx| panel.go(section, cx)))
            }))
    }

    // --- Los archivos -----------------------------------------------------------------------

    fn comparison(&self, state: &GitStatus, look: Look, cx: &mut Context<Self>) -> Div {
        let panel = cx.entity();
        let mut choices: Vec<Choice> = state.upstream.iter().map(|_| Choice::new("incoming", "Cambios remotos por traer")).collect();
        choices.extend(self.known.iter().flat_map(|known| &known.branches).filter(|branch| !branch.current).map(|branch| Choice::new(branch.reference.clone(), format!("Mi rama frente a {}", branch.name)).group(if branch.remote { "Remotas" } else { "Locales" })));
        div().flex().flex_col().gap(u(6.)).p(u(12.)).child(select("comparar-con", "Comparar con una rama", choices, &self.base, WIDE + 4., look, move |base, _, cx| panel.update(cx, |panel, cx| { panel.base = base; panel.compare(cx); })))
            .child(hint(if self.base == "incoming" { "Cambios de la rama remota desde el punto común." } else { "Cambios confirmados de tu rama desde el punto común." }, look))
    }

    fn selection(&self, section: Section, look: Look, cx: &mut Context<Self>) -> Div {
        let files = self.files(section);
        if files.is_empty() { return div(); }
        let open: Vec<String> = files.iter().filter(|file| !file.conflicted).map(|file| file.path.clone()).collect();
        let (chosen, count) = (self.selected.len(), files.len());
        let all = chosen > 0 && chosen == open.len();
        let (added, removed, known) = files.iter().filter_map(|file| file.lines).fold((0, 0, 0), |sum, lines| (sum.0 + lines.added, sum.1 + lines.removed, sum.2 + 1));
        let stuck = self.pending.is_some() || open.is_empty();
        div().flex().items_center().gap(u(10.)).px(u(16.)).py(u(10.)).text_size(u(12.)).text_color(look.muted)
            .when(section == Section::Changes, |row| row.child(off(tick("todos-los-archivos", "Seleccionar todos los archivos sin conflictos", if chosen > 0 && !all { None } else { Some(all) }, look), stuck)
                .when(!stuck, |tick| tick.on_click(cx.listener(move |panel, _, _, cx| { panel.selected = if all { Vec::new() } else { open.clone() }; panel.rows.remeasure(); cx.notify(); })))))
            .child(format!("{}{count} {}", if chosen > 0 && section == Section::Changes { format!("{chosen} de ") } else { String::new() }, if count == 1 { "archivo" } else { "archivos" }))
            .when(known > 0, |row| row.child(div().ml_auto().child(delta(added, removed, look))))
    }

    fn file(&self, at: usize, section: Section, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(file) = self.files(section).get(at) else { return div().into_any_element() };
        let (open, chosen, label) = (self.path.as_ref() == Some(&file.path), self.selected.contains(&file.path), file.label());
        let said = format!("{} · {label}{}", file.path, file.lines.map(|lines| format!(" · +{} −{}", lines.added, lines.removed)).unwrap_or_default());
        let help = format!("{}{} · {label}", file.original_path.as_ref().map(|from| format!("{from} → ")).unwrap_or_default(), file.path);
        let last = match file.lines.filter(|lines| !file.conflicted && (lines.added > 0 || lines.removed > 0)) {
            Some(lines) => delta(lines.added, lines.removed, look),
            None => div().flex_none().text_size(u(11.)).text_color(if file.conflicted { look.danger } else { look.dim }).when(file.conflicted, |text| text.font_weight(FontWeight::MEDIUM)).child(label),
        };
        let (path, chosen_path) = (file.path.clone(), file.path.clone());
        let check = (section == Section::Changes).then(|| {
            let stuck = self.pending.is_some() || file.conflicted;
            off(tick(SharedString::from(format!("incluir-{}", file.path)), format!("Incluir {} en el commit", file.path), Some(chosen), look), stuck).when(!stuck, |tick| tick.on_click(cx.listener(move |panel, _, _, cx| {
                if chosen { panel.selected.retain(|path| *path != chosen_path); } else { panel.selected.push(chosen_path.clone()); }
                panel.rows.remeasure();
                cx.notify();
            })))
        });
        let row = tip(press(SharedString::from(format!("archivo-{}", file.path)), said, look), help).aria_expanded(open).flex_1().min_w_0().min_h(u(46.)).gap(u(8.)).px(u(6.)).py(u(8.)).rounded(u(10.)).text_size(u(12.))
            .child(icon("file", 15.).text_color(look.dim)).child(div().flex_1().min_w_0().truncate().child(self.names.get(at).cloned().unwrap_or_default())).child(last).child(chevron(open, 12., look.dim))
            .on_click(cx.listener(move |panel, _, _, cx| if open { panel.close_file(); cx.notify(); } else { panel.read_patch(path.clone(), cx); }));
        let first = at == 0;
        div().px(u(8.)).when(first, |item| item.pt(u(4.))).child(div().flex().flex_col().pl(u(6.)).rounded(u(10.)).map(|item| if open { item.bg(look.selected) } else { item.hover(move |item| item.bg(look.hover)) })
            .child(div().flex().items_center().gap(u(6.)).children(check).child(row)).when(open, |item| item.child(self.preview(&file.path, look, window, cx)))).into_any_element()
    }

    fn preview(&self, path: &str, look: Look, _: &mut Window, _: &mut Context<Self>) -> Div {
        let folder = path.rfind('/').map_or("./", |at| &path[..=at]).to_string();
        let quiet = |text: &'static str| div().px(u(10.)).py(u(8.)).text_size(u(12.)).text_color(look.muted).child(text).into_any_element();
        let (body, cut) = match &self.patch {
            None | Some(Patch::Reading) => (div().id("leyendo-diferencias").role(Role::Status).aria_label("Cargando diferencias…").child(quiet("Cargando diferencias…")).into_any_element(), false),
            Some(Patch::Failed) => (quiet("Sin diferencias de contenido para mostrar."), false),
            Some(Patch::Shown { rows, cut, .. }) if rows.is_empty() => (quiet("Sin diferencias de contenido para mostrar."), *cut),
            Some(Patch::Shown { rows, widest, cut }) => (patch_rows(rows.clone(), *widest, look).into_any_element(), *cut),
        };
        div().mb(u(8.)).mr(u(6.)).min_w_0().flex().flex_col().overflow_hidden().rounded(u(12.)).border_1().border_color(look.border)
            .child(div().px(u(10.)).py(u(8.)).border_b_1().border_color(look.border).text_size(u(11.)).font_weight(FontWeight::MEDIUM).child(div().truncate().child(folder)))
            .child(div().rounded_b(u(11.)).bg(look.code).child(body)).when(cut, |card| card.child(hint("Vista previa abreviada por el tamaño del archivo.", look).px(u(10.)).py(u(8.))))
    }

    /// Lo que va debajo de los archivos: que no hay, los fallos y el commit.
    fn foot(&self, section: Section, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let foot = div().flex().flex_col().pb(u(10.));
        let Some(state) = &self.state else { return if self.loading { foot.child(empty("leyendo-repositorio", "Consultando el repositorio…", look)) } else { foot } };
        let files = self.files(section);
        let compare = section == Section::Compare;
        let blank = (files.is_empty() && self.trouble.is_none()).then(|| if !compare { "Sin cambios locales." } else if self.comparison.is_none() { "Consultando comparación…" } else { "Las ramas no tienen diferencias en esta dirección." });
        let writing = !self.message.read(cx).value().is_empty();
        foot.children(blank.map(|text| empty("sin-cambios", text, look)))
            .when(state.total_files > state.files.len(), |foot| foot.child(hint(format!("Mostrando {} de {} archivos.", state.files.len(), state.total_files), look).mx(u(16.)).mb(u(12.))))
            .children(self.trouble.clone().map(|why| framed(failed("fallo-de-diferencias", why, look), look)))
            .when(!compare && (writing || !self.selected.is_empty()), |foot| foot.child(self.commit(state, look, window, cx)))
    }

    fn commit(&self, state: &GitStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = self.selected.len();
        let stuck = self.stuck(state, self.repo.read(cx).busy(cx)) || count == 0 || self.message.read(cx).value().trim().is_empty() || matches!(self.patch, Some(Patch::Reading));
        let label = if self.pending == Some(Act::Commit) { "Creando commit…".to_string() } else if count > 0 { format!("Crear commit · {count}") } else { "Crear commit".into() };
        let here = self.message.focus_handle(cx).contains_focused(window, cx);
        div().mt(u(4.)).flex().flex_col().gap(u(8.)).px(u(16.)).py(u(14.)).border_t_1().border_color(look.border)
            .child(div().text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).child("Commit"))
            .child(div().min_h(u(64.)).py(u(2.)).rounded(u(10.)).border_1().border_color(if here { look.accent_strong } else { look.border }).bg(look.surface).child(Textarea::new(&self.message).appearance(false).bordered(false).p_0().text_size(u(12.)).line_height(relative(1.6)).readonly(self.pending.is_some()).aria_label("Commit")))
            .child(off(button("crear-commit", label, Kind::Primary, look), stuck).when(!stuck, |button| button.on_click(cx.listener(|panel, _, window, cx| panel.act(Act::Commit, window, cx)))))
            .child(div().text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child("Se incluirá la versión actual de la selección."))
    }

    fn item(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (look, section) = (Look::of(cx), self.section(cx));
        let files = self.files(section).len();
        if at == 0 {
            let compare = self.state.clone().filter(|_| section == Section::Compare).map(|state| self.comparison(&state, look, cx));
            return div().flex().flex_col().child(self.top(look, window, cx)).children(compare).child(self.selection(section, look, cx)).into_any_element();
        }
        if at <= files { self.file(at - 1, section, look, window, cx) } else { self.foot(section, look, window, cx).into_any_element() }
    }
}

/// En qué remoto y con qué rama se buscan las solicitudes: la que sigue la local si es de ese remoto.
fn pull_target(state: &GitStatus) -> Option<(String, String)> {
    let remote = state.remote.clone()?;
    let follows = state.upstream.as_ref().and_then(|upstream| upstream.strip_prefix(&format!("refs/remotes/{remote}/"))).map(String::from);
    Some((remote, follows.or_else(|| state.branch.clone())?))
}

/// Las líneas de un parche. Pueden ser miles: solo se dibujan las que se ven.
fn patch_rows(rows: Rc<Vec<DiffLine>>, widest: usize, look: Look) -> impl IntoElement {
    const LINE: f32 = 24.;
    let tall = (rows.len() as f32 * LINE + 8.).min(280.);
    uniform_list("diferencias", rows.len(), move |range, _, _| range.map(|at| {
        let row = &rows[at];
        let (ink, back, sign) = match row.kind { DiffKind::Add => (look.added, look.added_back, "+"), DiffKind::Del => (look.removed, look.removed_back, "−"), DiffKind::Ctx => (look.muted, transparent_black(), " "), DiffKind::Gap => (look.dim, transparent_black(), " ") };
        div().h(u(LINE)).min_w_full().flex().items_center().pl(u(8.)).pr(u(10.)).border_l_2().border_color(if back.a > 0. { ink } else { transparent_black() }).bg(back).text_color(ink).whitespace_nowrap().child(format!("{sign}{}", row.text))
    }).collect()).with_width_from_item(Some(widest)).with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained).h(u(tall)).py(u(4.)).font_family(MONO).text_size(u(12.))
}

/// Un grupo con nombre que se sigue tratando como una caja cualquiera.
trait Boxed { fn into_div(self) -> Div; }
impl Boxed for Stateful<Div> { fn into_div(self) -> Div { div().child(self) } }

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        self.attend(cx);
        let section = self.section(cx);
        let head = self.head(look, window, cx);
        let files = !self.past && matches!(section, Section::Changes | Section::Compare);
        let body = if files {
            if self.rows.item_count() == 0 { self.count(cx); }
            list(self.rows.clone(), cx.processor(|panel, at, window, cx| { let row = panel.item(at, window, cx); panel.breadth.row(row) })).with_sizing_behavior(ListSizingBehavior::Infer).flex_initial().min_h_0().w_full().into_any_element()
        } else if self.past {
            div().flex_initial().min_h_0().flex().flex_col().child(div().flex_none().child(self.top(look, window, cx))).child(self.history.clone()).into_any_element()
        } else {
            let page: AnyView = if section == Section::Pulls { self.pulls.clone().into() } else { self.spaces.clone().into() };
            div().id("git-abierto").flex_initial().min_h_0().overflow_y_scroll().child(self.top(look, window, cx)).child(page).into_any_element()
        };
        div().id("panel-git").role(Role::Group).aria_label("Git").relative().flex_initial().min_h_0().min_w_0().flex().flex_col().text_size(u(13.)).line_height(relative(1.45)).text_color(look.text)
            // Con el historial abierto, Escape vuelve a los archivos y no cierra el panel.
            .on_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| if event.keystroke.key == "escape" && panel.past { panel.toggle_past(window, cx); cx.stop_propagation(); }))
            .child(self.breadth.watch(&self.rows, cx.entity_id())).child(head).child(body)
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn state(upstream: Option<&str>, remote: Option<&str>) -> GitStatus {
        GitStatus { root: "C:/tienda".into(), branch: Some("pago".into()), head: None, detached: false, upstream: upstream.map(Into::into), remote: remote.map(Into::into), remotes: vec![], ahead: 0, behind: 0, files: vec![], total_files: 0, token: String::new(), operation: None, remote_error: None, warning: None }
    }

    #[test]
    fn pull_requests_are_looked_up_with_the_branch_of_the_remote() {
        assert_eq!(pull_target(&state(Some("refs/remotes/origin/feature/pago"), Some("origin"))), Some(("origin".into(), "feature/pago".into())));
        assert_eq!(pull_target(&state(Some("refs/remotes/otro/pago-viejo"), Some("origin"))), Some(("origin".into(), "pago".into())));
        assert_eq!(pull_target(&state(None, None)), None);
    }
}
