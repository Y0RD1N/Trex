//! El repositorio de un chat: en qué carpeta y en qué rama trabaja y qué solicitudes de cambios tiene vinculadas. Lo
//! comparten la pestaña Git y la rama del menú de uso.
pub mod branches;
mod changes;
mod history;
mod pulls;
mod spaces;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::oneshot;
use trex_engine::chat::pulls::{merge_pull_request_links, pull_request_activity, read_pull_request_links, LinkSource, PullRequestLink};

pub use changes::{GitPanel, Seen};

use crate::chat::{Changed, Chat};
use crate::home::Home;
use crate::look::Look;
use crate::memo::{note, noted, Memo};
use crate::shelf::is_general;
use crate::ui::{press, u, Pressable};

/// Las solicitudes vinculadas a cada chat, y de cuántos se recuerdan.
const STORE: (&str, usize) = ("solicitudes", 200);

/// Lo que contesta el servidor, ya leído. Un corte de la conexión también es un fallo que contar.
pub async fn answer<T: DeserializeOwned>(asked: oneshot::Receiver<Result<Value, String>>) -> Result<T, String> {
    let value = asked.await.unwrap_or_else(|_| Err("Se cortó la conexión con el servidor.".into()))?;
    serde_json::from_value(value).map_err(|_| "No se entendió la respuesta del servidor.".into())
}

/// La rama o los commits de una carpeta cambiaron desde esta ventana.
pub struct Moved(String);
struct Bell;
impl EventEmitter<Moved> for Bell {}
struct Moves(Entity<Bell>);
impl Global for Moves {}

fn moves(cx: &mut App) -> Entity<Bell> {
    if let Some(moves) = cx.try_global::<Moves>() { return moves.0.clone(); }
    let bell = cx.new(|_| Bell);
    cx.set_global(Moves(bell.clone()));
    bell
}

/// Se lo cuenta a todos los chats que trabajan en esa carpeta.
fn moved(cwd: &str, cx: &mut App) { moves(cx).update(cx, |_, cx| cx.emit(Moved(cwd.into()))); }

pub struct Repo {
    pub chat: Entity<Chat>,
    pub home: Entity<Home>,
    pub cwd: String,
    /// La rama actual o, con HEAD separado, el commit abreviado. Nada si la carpeta no es un repositorio.
    pub branch: Option<String>,
    pub links: Vec<PullRequestLink>,
    /// La última herramienta del chat que cambió una solicitud.
    pub updated: String,
    /// Bajo qué nombre se guardan sus solicitudes.
    key: String,
    /// Las que creó el agente y ya se vincularon: quitarlas de la lista no las trae de vuelta.
    seen: HashSet<String>,
    asked: u64,
}

/// La carpeta de un repositorio cambió por dentro: quien lo enseña lo vuelve a leer.
impl EventEmitter<Moved> for Repo {}

impl Repo {
    pub fn new(chat: Entity<Chat>, home: Entity<Home>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&home, |repo, _, cx| repo.settle(cx)).detach();
        cx.observe(&chat, |repo, _, cx| repo.rename(cx)).detach();
        cx.subscribe(&chat, |repo, _, changed: &Changed, cx| if changed.whole { repo.read_activity(cx); }).detach();
        cx.observe_window_activation(window, |repo, window, cx| if window.is_window_active() { repo.read_branch(cx); }).detach();
        let bell = moves(cx);
        cx.subscribe(&bell, |repo, _, Moved(cwd), cx| if repo.cwd == *cwd { repo.read_branch(cx); cx.emit(Moved(cwd.clone())); }).detach();
        let mut repo = Self { chat, home, cwd: String::new(), branch: None, links: Vec::new(), updated: String::new(), key: String::new(), seen: HashSet::new(), asked: 0 };
        repo.settle(cx);
        repo.rename(cx);
        repo.read_activity(cx);
        repo
    }

    fn general(&self, cx: &App) -> bool { self.home.read(cx).chat(&self.chat.read(cx).id).is_some_and(|open| is_general(&open.tab.project_id)) }

    /// Si se vinculan solicitudes de GitHub a los chats.
    pub fn github(&self, cx: &App) -> bool { self.home.read(cx).settings_of(&self.chat.read(cx).id).integrations.github }

    /// Si hay algo que enseñar en la pestaña Git.
    pub fn available(&self, cx: &App) -> bool { !self.general(cx) && (self.branch.is_some() || self.github(cx) && !self.links.is_empty()) }

    pub fn busy(&self, cx: &App) -> bool { self.chat.read(cx).talk.working() }

    /// La carpeta del proyecto, aunque el chat trabaje en una copia.
    pub fn project(&self, cx: &App) -> Option<String> {
        let home = self.home.read(cx);
        home.chat(&self.chat.read(cx).id).and_then(|open| home.project_of(open)).map(|project| project.path.clone())
    }

    /// Las carpetas en las que trabaja algún chat abierto: un espacio en uso no se limpia.
    fn open_paths(&self, cx: &App) -> Vec<String> {
        let home = self.home.read(cx);
        let mut paths: Vec<String> = home.chats.iter().map(|open| home.folder(open.id()).to_string_lossy().into_owned()).filter(|path| !path.is_empty()).collect();
        paths.sort_unstable();
        paths.dedup();
        paths
    }

    /// Un chat puede pasar a una copia aislada del proyecto.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let cwd = self.home.read(cx).folder(&self.chat.read(cx).id).to_string_lossy().into_owned();
        if cwd == self.cwd || cwd.is_empty() { cx.notify(); return; }
        (self.cwd, self.branch) = (cwd, None);
        self.read_branch(cx);
        cx.notify();
    }

    pub fn read_branch(&mut self, cx: &mut Context<Self>) {
        if self.cwd.is_empty() || self.general(cx) { return; }
        self.asked += 1;
        let (asked, read) = (self.asked, crate::link::run("git_branch", json!({ "cwd": self.cwd }), cx));
        cx.spawn(async move |repo, cx| {
            // Sin respuesta se queda la que había: un corte no convierte la carpeta en otra cosa.
            let Ok(branch) = answer::<Option<String>>(read).await else { return };
            let _ = repo.update(cx, |repo, cx| if repo.asked == asked { repo.set_branch(branch, cx); });
        }).detach();
    }

    pub fn set_branch(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        self.asked += 1;
        if self.branch != branch { self.branch = branch; cx.notify(); }
    }

    // --- Solicitudes ------------------------------------------------------------------------

    /// Una conversación guarda las suyas aunque se cierre el chat. Mientras no tiene nombre, son de la pestaña.
    fn rename(&mut self, cx: &mut Context<Self>) {
        let chat = self.chat.read(cx);
        let tab = format!("chat:{}", chat.id);
        let key = chat.talk.state.session_id.as_ref().map_or(tab.clone(), |id| format!("conversación:{id}"));
        if key == self.key { return; }
        let first = std::mem::replace(&mut self.key, key.clone()) == tab;
        let mut links = kept(&key, cx);
        let waiting = if first && key != tab { kept(&tab, cx) } else { Vec::new() };
        self.seen.clear();
        if merge_pull_request_links(&mut links, waiting) { keep(&key, &links, cx); keep(&tab, &[], cx); }
        self.links = links;
        self.read_activity(cx);
        cx.notify();
    }

    fn read_activity(&mut self, cx: &mut Context<Self>) {
        if !self.github(cx) { return; }
        let activity = pull_request_activity(&self.chat.read(cx).talk.state.items);
        if activity.updated != self.updated { self.updated = activity.updated; cx.notify(); }
        let fresh: Vec<_> = activity.created.into_iter().filter(|at| self.seen.insert(at.key())).map(|at| PullRequestLink { at, source: LinkSource::Agent, snapshot: None, checked_at: None }).collect();
        if !fresh.is_empty() { self.add(fresh, cx); }
    }

    /// Vincula solicitudes o apunta el estado que se acaba de leer de ellas.
    pub fn add(&mut self, links: Vec<PullRequestLink>, cx: &mut Context<Self>) {
        // Otro chat con la misma conversación pudo guardar las suyas.
        let stored = kept(&self.key, cx);
        if !merge_pull_request_links(&mut self.links, stored.into_iter().chain(links)) { return; }
        keep(&self.key, &self.links, cx);
        cx.notify();
    }
}

fn kept(key: &str, cx: &App) -> Vec<PullRequestLink> {
    noted(Memo::get(STORE.0, cx), key).and_then(|saved| serde_json::from_str(&saved).ok()).map(|saved: Value| read_pull_request_links(&saved)).unwrap_or_default()
}

fn keep(key: &str, links: &[PullRequestLink], cx: &mut App) {
    let list = note(Memo::get(STORE.0, cx), key, &serde_json::to_string(links).unwrap_or_default(), STORE.1);
    Memo::set(STORE.0, list, cx);
}

// --- Piezas del panel ------------------------------------------------------------------------

/// Las filas de una lista que mide lo que ocupa se colocan antes de saber su ancho: lo que salta de línea ahí parece caber en una,
/// y el final queda cortado. Se les da el ancho de la vez anterior.
#[derive(Clone)]
struct Breadth(Rc<Cell<Pixels>>);

impl Default for Breadth { fn default() -> Self { Self(Rc::new(Cell::new(px(302.)))) } }

impl Breadth {
    /// Va dentro de lo que contiene a la lista, que ha de ser `relative`.
    fn watch(&self, rows: &ListState, view: EntityId) -> impl IntoElement {
        let (kept, rows) = (self.0.clone(), rows.clone());
        canvas(move |bounds, window, _| if kept.replace(bounds.size.width) != bounds.size.width { rows.remeasure(); window.on_next_frame(move |_, cx| cx.notify(view)); }, |_, _, _, _| {}).absolute().top_0().left_0().right_0().h(px(1.))
    }

    fn row(&self, row: AnyElement) -> AnyElement { div().w(self.0.get()).child(row).into_any_element() }
}

/// Una explicación corta en gris.
fn hint(text: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(11.)).line_height(relative(1.65)).text_color(look.dim).child(text.into()) }

/// Lo que se enseña donde no hay nada.
fn empty(id: impl Into<ElementId>, text: impl Into<SharedString>, look: Look) -> Stateful<Div> {
    let text = text.into();
    div().id(id).role(Role::Status).aria_label(text.clone()).px(u(16.)).py(u(20.)).text_size(u(11.)).line_height(relative(1.8)).text_color(look.dim).child(text)
}

/// Un fallo, con lo que se puede hacer si hay algo.
fn failed(id: impl Into<ElementId>, text: impl Into<SharedString>, look: Look) -> Stateful<Div> {
    let text = text.into();
    div().id(id).role(Role::Alert).aria_label(text.clone()).min_w_0().text_size(u(11.)).line_height(relative(1.65)).text_color(look.danger).child(text)
}

/// El recuadro de un fallo que no es de una fila.
fn framed(alert: Stateful<Div>, look: Look) -> Stateful<Div> { alert.mx(u(16.)).mb(u(12.)).px(u(10.)).py(u(8.)).rounded(u(10.)).border_1().border_color(look.danger_tint.edge).bg(look.danger_tint.back) }

/// Un botón que se lee como un enlace.
fn link(id: impl Into<ElementId>, label: impl Into<SharedString>, look: Look) -> Pressable {
    let label = label.into();
    press(id, label.clone(), look).gap(u(6.)).min_h(u(24.)).rounded(u(4.)).text_color(look.accent_strong).font_weight(FontWeight::MEDIUM).hover(|link| link.underline()).child(label)
}

/// Líneas añadidas y quitadas.
fn delta(added: u64, removed: u64, look: Look) -> Div {
    div().flex().flex_none().gap(u(6.)).font_family(crate::look::MONO).font_weight(FontWeight::SEMIBOLD).text_size(u(12.)).child(div().text_color(look.added).child(format!("+{added}"))).child(div().text_color(look.removed).child(format!("−{removed}")))
}

/// Una casilla. `None`: hay algunas elegidas, pero no todas.
fn tick(id: impl Into<ElementId>, label: impl Into<SharedString>, on: Option<bool>, look: Look) -> Pressable {
    let (full, state) = match on { Some(true) => (true, accesskit::Toggled::True), Some(false) => (false, accesskit::Toggled::False), None => (true, accesskit::Toggled::Mixed) };
    press(id, label, look).role(Role::CheckBox).aria_toggled(state).justify_center().size(u(14.)).rounded(u(3.)).border_color(if full { look.accent_strong } else { look.dim.opacity(0.75) }).when(full, |tick| tick.bg(look.accent_strong).text_color(look.app))
        .when(on == Some(true), |tick| tick.child(crate::look::icon("check", 10.))).when(on.is_none(), |tick| tick.child(crate::look::icon("minus", 10.)))
}
