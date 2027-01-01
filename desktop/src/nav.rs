//! Dónde está la ventana y lo que se hace con los proyectos y los chats desde cualquier sitio: la barra lateral, la cabecera, la
//! paleta y los atajos llaman a lo mismo. Aquí se decide qué se ve; [`crate::shell::Shell`] lo enseña.
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::*;
use serde_json::{json, Value};
use trex_protocol::ProjectSummary;

use crate::far;
use crate::home::{changes, Home};
use crate::launcher;
use crate::link::ask;
use crate::memo::Memo;
use crate::over::{confirm, report, say, Ask};
use crate::shelf::{exists, is_general, landing, still, usual_profile, Filter, GENERAL_ID};
#[cfg(test)]
use crate::shelf::own;
use crate::split::{Layout, Way};

/// Lo que la ventana recuerda de un día para otro.
const PLACE: &str = "lugar";
const FILTER: &str = "filtro";
const PANES: &str = "paneles";

/// El subagente que se mira en el sitio de su chat. `team` si es de un equipo de Trex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inside { pub chat: String, pub id: String, pub team: bool }

pub struct Place {
    home: Entity<Home>,
    pub project: Option<String>,
    pub chat: Option<String>,
    pub inside: Option<Inside>,
    /// Los proyectos con sus chats a la vista.
    pub unfolded: HashSet<String>,
    pub filter: Filter,
    /// Cómo está dividida la ventana en cada proyecto que lo está.
    layouts: HashMap<String, Layout>,
    /// El panel que se ve solo sin deshacer la división.
    single: Option<String>,
    /// Se llegó pulsando en su panel: el foco ya está donde se pulsó.
    pub pointed: bool,
    /// Mover la separación cambia muchas veces por segundo: se guarda al acabar.
    saving: Option<Task<()>>,
    /// Lo que se acaba de pedir y todavía no está en la lista: al llegar, se va allí.
    awaited: Option<Awaited>,
    /// Donde se estaba la última vez, si era de otro equipo que todavía no ha contestado: el proyecto y el chat.
    back: Option<(String, Option<String>)>,
    /// La oficina tapa el área de trabajo. Cualquier paso hacia un chat o un proyecto la cierra.
    pub office: bool,
    /// Cuántas veces se ha pulsado un proyecto en la barra lateral con la oficina abierta, y cuál fue el último: se va a su planta.
    pub visit: (usize, String),
    /// Ya se sabe qué hay en el servidor.
    ready: bool,
}

enum Awaited { Chat(String), Pane(usize, String), Project(String) }

struct Spot(Entity<Place>);
impl Global for Spot {}

pub fn install(home: Entity<Home>, cx: &mut App) -> Entity<Place> {
    let place = cx.new(|cx| {
        cx.observe(&home, |place: &mut Place, home, cx| { let now = home.read(cx); if place.settle(now) { place.keep(cx); } }).detach();
        Place { home, project: None, chat: None, inside: None, unfolded: HashSet::new(), filter: Filter::default(), layouts: HashMap::new(), single: None, pointed: false, saving: None, awaited: None, back: None, office: false, visit: (0, String::new()), ready: false }
    });
    cx.set_global(Spot(place.clone()));
    place
}

impl Place {
    /// Pone de acuerdo lo que se ve con lo que hay. Contesta si cambió algo.
    fn settle(&mut self, home: &Home) -> bool {
        if home.projects.is_empty() && home.chats.is_empty() { let had = self.chat.take().is_some() | self.project.take().is_some(); return had; }
        let before = (self.project.clone(), self.chat.clone(), self.split().cloned());
        match &self.awaited {
            Some(Awaited::Chat(id)) if home.chat(id).is_some() => { let id = id.clone(); self.awaited = None; self.enter(home, &id); }
            Some(Awaited::Pane(at, id)) if home.chat(id).is_some() => { let (at, id) = (*at, id.clone()); self.awaited = None; self.seat(home, at, &id); }
            Some(Awaited::Project(id)) if home.projects.iter().any(|project| project.id == *id) => { let id = id.clone(); self.awaited = None; self.pick(home, &id); }
            _ => {}
        }
        if let Some((project, chat)) = self.back.clone() {
            if home.far_of(&project).is_none_or(|far| far.ready) { self.back = None; }
            if home.projects.iter().any(|known| known.id == project) { match chat.filter(|id| home.chat(id).is_some()) { Some(chat) => self.enter(home, &chat), None => self.pick(home, &project) } }
        }
        if self.chat.as_ref().is_some_and(|id| home.chat(id).is_none()) { self.chat = self.project.as_ref().and_then(|project| self.last(home, project)); }
        if !self.project.as_ref().is_some_and(|id| home.projects.iter().any(|project| project.id == *id)) {
            self.project = None;
            // Que desaparezca el proyecto no es un paso de nadie.
            if let Some(id) = landing(home) { let office = self.office; self.pick(home, &id); self.office = office; }
        }
        still(&mut self.unfolded, home);
        self.layouts.retain(|id, _| exists(id, home));
        self.arrange(home);
        before != (self.project.clone(), self.chat.clone(), self.split().cloned())
    }

    /// El chat que se mira siempre tiene un panel, y los cerrados dejan el suyo libre.
    fn arrange(&mut self, home: &Home) {
        let (Some(project), Some(chat)) = (&self.project, &self.chat) else { return };
        if let Some(layout) = self.layouts.get_mut(project) { layout.settle(&chats(home, project), chat); }
    }

    /// Cómo está dividida la ventana, aunque ahora se vea un panel solo.
    pub fn split(&self) -> Option<&Layout> { self.chat.as_ref()?; self.layouts.get(self.project.as_ref()?) }
    /// Se ve un panel solo.
    pub fn alone(&self) -> bool { self.single.is_some() && self.single == self.chat && self.split().is_some() }
    /// La división que se ve.
    pub fn divided(&self) -> Option<&Layout> { self.split().filter(|_| !self.alone()) }
    /// Los chats a la vista.
    pub fn visible(&self) -> Vec<String> { if self.office { return Vec::new(); } self.divided().map_or_else(|| self.chat.iter().cloned().collect(), |layout| layout.panes.iter().flatten().cloned().collect()) }

    fn seat(&mut self, home: &Home, at: usize, chat: &str) {
        let Some(layout) = self.project.as_ref().and_then(|project| self.layouts.get_mut(project)) else { return self.enter(home, chat) };
        if !layout.put(at, chat) { return; }
        if self.single.is_some() { self.single = Some(chat.into()); }
        self.enter(home, chat);
    }

    /// El chat de un proyecto que se abrió el último, mejor uno de los que tienen panel.
    fn last(&self, home: &Home, project: &str) -> Option<String> {
        let all = chats(home, project);
        let layout = self.layouts.get(project);
        all.iter().rev().find(|id| layout.is_some_and(|layout| layout.has(id))).or(all.last()).cloned()
    }

    fn enter(&mut self, home: &Home, chat: &str) {
        let Some(open) = home.chat(chat) else { return };
        self.office = false;
        if self.chat.as_deref() != Some(chat) { self.unfolded.insert(open.tab.project_id.clone()); self.inside = None; }
        (self.project, self.chat) = (Some(open.tab.project_id.clone()), Some(chat.into()));
        self.arrange(home);
    }

    /// Un proyecto se abre por su último chat; sin ninguno, por su inicio.
    fn pick(&mut self, home: &Home, project: &str) {
        (self.single, self.office) = (None, false);
        match self.last(home, project) { Some(chat) => self.enter(home, &chat), None => (self.project, self.chat) = (Some(project.into()), None) }
    }

    /// Lo recuerda y avisa a quien lo enseña.
    fn keep(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        // Hasta haber vuelto a donde se estaba, no se pisa lo que se recordaba.
        if !self.ready { return; }
        // Mientras no conteste el otro equipo, se sigue recordando que se estaba en él.
        let (project, chat) = self.back.clone().map_or_else(|| (self.project.clone(), self.chat.clone()), |(project, chat)| (Some(project), chat));
        Memo::set(PLACE, json!({ "project": project, "chat": chat }), cx);
        Memo::set(PANES, self.layouts.iter().map(|(project, layout)| (project.clone(), layout.value())).collect::<serde_json::Map<_, _>>().into(), cx);
    }

    /// La primera vez que se sabe qué hay: se vuelve a donde se estaba, o a donde estaba la app de siempre en este servidor.
    fn arrive(&mut self, cx: &mut Context<Self>) {
        let home = self.home.clone();
        let home = home.read(cx);
        if self.ready || home.projects.is_empty() && home.chats.is_empty() { return; }
        self.ready = true;
        let (kept, theirs) = (Memo::get(PLACE, cx).unwrap_or_default(), &home.ui.rest);
        self.filter = Filter::read(Memo::get(FILTER, cx).as_ref().or(theirs.get("projectFilter")));
        let panes = Memo::get(PANES, cx).or_else(|| theirs.get("splitLayouts").cloned());
        self.layouts = panes.as_ref().and_then(Value::as_object).into_iter().flatten().filter_map(|(project, raw)| Some((project.clone(), Layout::read(raw)?))).collect();
        let project = [kept["project"].as_str(), theirs.get("activeProjectId").and_then(Value::as_str)].into_iter().flatten().find(|id| home.projects.iter().any(|project| project.id == *id));
        match kept["chat"].as_str().filter(|id| home.chat(id).is_some()) {
            Some(chat) => self.enter(home, chat),
            None => if let Some(project) = project.map(String::from).or_else(|| landing(home)) { self.pick(home, &project); }
        }
        self.back = kept["project"].as_str().filter(|id| home.far_of(id).is_some_and(|far| !far.ready)).map(|id| (id.to_string(), kept["chat"].as_str().map(String::from)));
        self.keep(cx);
    }
}

fn chats(home: &Home, project: &str) -> Vec<String> { home.of_project(project).map(|chat| chat.id().to_string()).collect() }

// --- Moverse ---------------------------------------------------------------------------------

fn spot(cx: &App) -> Option<Entity<Place>> { cx.try_global::<Spot>().map(|spot| spot.0.clone()) }

fn change(cx: &mut App, act: impl FnOnce(&mut Place, &Home)) {
    let Some(place) = spot(cx) else { return };
    place.update(cx, |place, cx| { let (home, before) = (place.home.clone(), (place.project.clone(), place.chat.clone())); act(place, home.read(cx)); if before != (place.project.clone(), place.chat.clone()) { place.back = None; } place.keep(cx); });
}

/// Lo que se sabe del servidor.
pub fn home(cx: &App) -> Option<&Home> { cx.try_global::<Spot>().map(|spot| spot.0.read(cx).home.read(cx)) }
/// Lo mismo, para una vista que tiene que enterarse cuando cambie.
pub fn whole(cx: &App) -> Option<Entity<Home>> { cx.try_global::<Spot>().map(|spot| spot.0.read(cx).home.clone()) }

pub fn arrive(cx: &mut App) { if let Some(place) = spot(cx) { place.update(cx, |place, cx| place.arrive(cx)); } }

/// Va a un chat.
pub fn go(chat: &str, cx: &mut App) { change(cx, |place, home| { place.enter(home, chat); place.inside = None; }); }

/// Va a un chat y enseña uno de sus subagentes en su sitio.
pub fn look(inside: Inside, cx: &mut App) { change(cx, |place, home| { place.enter(home, &inside.chat); if place.chat.as_ref() == Some(&inside.chat) { place.inside = Some(inside); } }); }

/// Vuelve del subagente a su chat.
pub fn leave(cx: &mut App) { change(cx, |place, _| place.inside = None); }

/// Va a un proyecto.
pub fn pick(project: &str, cx: &mut App) { change(cx, |place, home| if place.project.as_deref() != Some(project) { place.pick(home, project) } else { place.office = false }); }

/// Se pulsó un proyecto en la barra lateral: con la oficina abierta no se sale de ella, se va a su planta.
pub fn choose(project: &str, cx: &mut App) {
    change(cx, |place, home| {
        let office = place.office;
        if place.project.as_deref() != Some(project) { place.pick(home, project); }
        if office { (place.office, place.visit) = (true, (place.visit.0 + 1, project.into())); }
    });
}

/// Abre la oficina, o vuelve a lo que había.
pub fn office(open: bool, cx: &mut App) { change(cx, |place, _| place.office = open); }
/// Está abierta.
pub fn in_office(cx: &App) -> bool { spot(cx).is_some_and(|place| place.read(cx).office) }

pub fn unfold(project: &str, open: bool, cx: &mut App) { change(cx, |place, _| if open { place.unfolded.insert(project.into()); } else { place.unfolded.remove(project); }); }

/// El proyecto en el que se está.
pub fn here(cx: &App) -> Option<String> { cx.try_global::<Spot>()?.0.read(cx).project.clone() }

/// El chat que se ve.
pub fn current(cx: &App) -> Option<String> { cx.try_global::<Spot>()?.0.read(cx).chat.clone() }

/// Los chats del proyecto a la vista y cuál es el que se ve.
fn around(cx: &App) -> Option<(Vec<String>, Option<usize>)> {
    let place = cx.try_global::<Spot>()?.0.read(cx);
    let chats: Vec<String> = place.home.read(cx).of_project(place.project.as_ref()?).map(|chat| chat.id().to_string()).collect();
    let at = chats.iter().position(|chat| Some(chat) == place.chat.as_ref());
    Some((chats, at))
}

/// Pasa al chat siguiente o al anterior del mismo proyecto, dando la vuelta.
pub fn turn(by: isize, cx: &mut App) {
    let Some((chats, at)) = around(cx).filter(|(chats, _)| !chats.is_empty()) else { return };
    let to = at.map_or(0, |at| (at as isize + by).rem_euclid(chats.len() as isize) as usize);
    go(&chats[to], cx);
}

pub fn nth(at: usize, cx: &mut App) { if let Some(chat) = around(cx).and_then(|(chats, _)| chats.get(at).cloned()) { go(&chat, cx); } }

// --- Los paneles -----------------------------------------------------------------------------

/// Divide la ventana, o la deja con un solo chat.
pub fn divide(way: Option<Way>, cx: &mut App) {
    change(cx, |place, home| {
        let (Some(project), Some(chat)) = (place.project.clone(), place.chat.clone()) else { return };
        (place.single, place.office) = (None, false);
        match way {
            Some(way) => { let layout = Layout::new(way, &chats(home, &project), &chat, place.layouts.get(&project)); place.layouts.insert(project, layout); }
            None => { place.layouts.remove(&project); }
        }
    });
}

/// Cómo está dividida la ventana ahora.
pub fn way(cx: &App) -> Option<Way> { spot(cx)?.read(cx).split().map(|layout| layout.way) }

/// Las columnas pasan a filas, y al revés.
pub fn rotate(cx: &mut App) { match way(cx) { Some(Way::Columns) => divide(Some(Way::Rows), cx), Some(Way::Rows) => divide(Some(Way::Columns), cx), _ => {} } }

/// Pone un chat del proyecto en un panel.
pub fn seat(at: usize, chat: &str, cx: &mut App) { change(cx, |place, home| place.seat(home, at, chat)); }

/// Abre un chat nuevo, o una terminal si no se dice con quién, en un panel.
pub fn fill(at: usize, profile: Option<&str>, cx: &mut App) {
    let Some(project) = here(cx) else { return };
    let made = match profile { Some(profile) => ask("chat.new", json!({ "project": project, "profile": profile }), cx), None => ask("terminal.new", json!({ "project": project }), cx) };
    await_new(made, Some(at), cx);
}

/// Enseña un panel solo, o vuelve a enseñarlos todos.
pub fn single(chat: &str, cx: &mut App) { change(cx, |place, home| { let alone = place.alone(); place.enter(home, chat); place.single = (!alone).then(|| chat.into()); }); }

/// Pasa al panel siguiente que tenga algo.
pub fn next_pane(cx: &mut App) {
    let Some(place) = spot(cx) else { return };
    let place = place.read(cx);
    let Some(layout) = place.split() else { return };
    let seated: Vec<&String> = layout.panes.iter().flatten().collect();
    let at = seated.iter().position(|id| Some(*id) == place.chat.as_ref()).map_or(0, |at| (at + 1) % seated.len());
    let id = seated[at].clone();
    go(&id, cx);
}

/// Se pulsó dentro del panel de un chat: pasa a ser el que se mira, sin mover el foco.
pub fn point(chat: &str, cx: &mut App) {
    if current(cx).as_deref() == Some(chat) { return; }
    change(cx, |place, home| { place.pointed = true; place.enter(home, chat); });
}

/// Mueve la separación entre las columnas o entre las filas.
pub fn share(across: bool, part: impl FnOnce(f32) -> f32, cx: &mut App) {
    let Some(place) = spot(cx) else { return };
    place.update(cx, |place, cx| {
        let Some(layout) = place.project.as_ref().and_then(|project| place.layouts.get_mut(project)) else { return };
        layout.share_out(across, part);
        place.saving = Some(cx.spawn(async move |place, cx| { cx.background_executor().timer(Duration::from_millis(400)).await; let _ = place.update(cx, |place, cx| place.keep(cx)); }));
        cx.notify();
    });
}

// --- Los chats -------------------------------------------------------------------------------

/// Abre un chat nuevo en un proyecto y va a él. Sin perfil, con el predeterminado.
pub fn create(project: &str, profile: Option<&str>, cx: &mut App) { create_with(json!({ "project": project, "profile": profile }), cx); }

/// Abre un chat con lo que diga `chat.new`: una conversación anterior, un modelo…
pub fn create_with(mut wanted: Value, cx: &mut App) {
    if wanted["profile"].is_null() {
        let Some(profile) = home(cx).and_then(|home| usual_profile(home, wanted["project"].as_str().unwrap_or_default())).map(String::from) else { say("No hay ningún asistente configurado. Añade uno en Ajustes › Asistentes.", cx); return };
        wanted["profile"] = profile.into();
    }
    await_new(ask("chat.new", wanted, cx), None, cx);
}

/// Abre una terminal en la carpeta de un proyecto y va a ella.
pub fn create_terminal(project: &str, cx: &mut App) { await_new(ask("terminal.new", json!({ "project": project }), cx), None, cx); }

/// En cuanto lo que se acaba de pedir está en la lista, se va a él.
fn await_new(made: tokio::sync::oneshot::Receiver<Result<Value, String>>, pane: Option<usize>, cx: &mut App) {
    cx.spawn(async move |cx| match made.await {
        Ok(Ok(id)) => cx.update(|cx| { let id = id.as_str().unwrap_or_default().to_string(); await_for(match pane { Some(at) => Awaited::Pane(at, id), None => Awaited::Chat(id) }, cx) }),
        Ok(Err(why)) => cx.update(|cx| say(why, cx)),
        Err(_) => {}
    }).detach();
}

/// Va a un chat recién creado en cuanto esté en la lista.
pub fn expect(id: String, cx: &mut App) { await_for(Awaited::Chat(id), cx) }

fn await_for(what: Awaited, cx: &mut App) { change(cx, |place, home| { place.awaited = Some(what); place.settle(home); }) }

/// Cierra un chat, preguntando antes si así se quiere. `at` es donde se pulsó.
pub fn close(chat: &str, at: Option<Point<Pixels>>, cx: &mut App) {
    let Some(home) = home(cx) else { return };
    let Some(title) = home.chat(chat).map(|open| open.title.clone()) else { return };
    let (sure, chat) = (home.on("confirmCloseTab", true), chat.to_string());
    if !sure { report(ask("chat.close", json!({ "chat": chat }), cx), cx); return; }
    let answer = confirm(Ask::new(format!("Cerrar «{title}»")).message("El proceso que se está ejecutando en esta pestaña se terminará.").detail("Puedes volver a abrirla cuando quieras desde Nueva sesión (+).").confirm("Cerrar pestaña").danger(), at, cx);
    cx.spawn(async move |cx| if answer.await == Ok(true) { cx.update(|cx| report(ask("chat.close", json!({ "chat": chat }), cx), cx)); }).detach();
}

pub fn rename_chat(chat: &str, title: &str, cx: &mut App) { report(ask("chat.act", json!({ "chat": chat, "action": { "do": "title", "value": title } }), cx), cx); }

pub fn move_chat(chat: &str, beside: &str, after: bool, cx: &mut App) { report(ask("chat.move", json!({ "chat": chat, "beside": beside, "after": after }), cx), cx); }

// --- Los proyectos ---------------------------------------------------------------------------

/// Pide una carpeta y la añade. Si ya estaba, va a ella.
pub fn add_project(cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Añadir proyecto".into()) });
    cx.spawn(async move |cx| match chosen.await {
        Ok(Ok(Some(paths))) => if let Some(path) = paths.first() { let path = path.to_string_lossy().into_owned(); cx.update(|cx| add_folder(path, None, cx)); },
        Ok(Err(why)) => cx.update(|cx| say(format!("No se pudo elegir la carpeta: {why}"), cx)),
        _ => {}
    }).detach();
}

/// Dos rutas de la misma carpeta. En este equipo no importan las mayúsculas; en otro pueden ser dos carpetas.
fn same(one: &str, other: &str) -> bool { if far::server_of(one).or(far::server_of(other)).is_some() { one.trim_end_matches('/') == other.trim_end_matches('/') } else { launcher::key(one) == launcher::key(other) } }

/// Añade una carpeta y va a ella. `open` es el perfil con el que se le abre un chat.
pub fn add_folder(path: String, open: Option<String>, cx: &mut App) {
    let known = home(cx).and_then(|home| home.projects.iter().find(|project| !is_general(&project.id) && same(&project.path, &path)).map(|project| (project.id.clone(), project.name.clone())));
    if let Some((id, name)) = known {
        change(cx, |place, _| place.filter.include(&id));
        match open { Some(profile) => create(&id, Some(&profile), cx), None => { pick(&id, cx); say(format!("Ese proyecto ya está en la lista: {name}"), cx); } }
        return;
    }
    let added = ask("project.add", json!({ "path": path }), cx);
    cx.spawn(async move |cx| {
        let answer = match added.await { Ok(Ok(project)) => serde_json::from_value::<ProjectSummary>(project).map_err(|error| error.to_string()), Ok(Err(why)) => Err(why), Err(_) => return };
        cx.update(|cx| match answer {
            Ok(project) => {
                change(cx, |place, home| { place.filter.include(&project.id); place.awaited = Some(Awaited::Project(project.id.clone())); place.settle(home); });
                keep_filter(cx);
                match open { Some(profile) => create(&project.id, Some(&profile), cx), None => say(format!("Proyecto añadido: {}", project.name), cx) }
            }
            Err(why) => say(format!("No se pudo añadir el proyecto: {why}"), cx),
        });
    }).detach();
}

pub fn remove_project(project: &str, at: Option<Point<Pixels>>, cx: &mut App) {
    let Some(name) = home(cx).and_then(|home| home.projects.iter().find(|known| known.id == project)).map(|project| project.name.clone()) else { return };
    let (answer, id) = (confirm(Ask::new(format!("Eliminar «{name}»")).message("Se quitará el proyecto de la lista y se cerrarán sus pestañas abiertas.").detail("La carpeta del proyecto no se modifica: solo desaparece de trex.").confirm("Eliminar").danger(), at, cx), project.to_string());
    cx.spawn(async move |cx| if answer.await == Ok(true) { cx.update(|cx| report(ask("project.remove", json!({ "id": id }), cx), cx)); }).detach();
}

pub fn rename_project(project: &str, name: &str, cx: &mut App) { report(ask("desk.project.change", json!({ "id": project, "name": name }), cx), cx); }

pub fn favorite(project: &str, on: bool, cx: &mut App) { report(ask("desk.project.change", json!({ "id": project, "favorite": on }), cx), cx); }

pub fn move_project(project: &str, beside: &str, after: bool, cx: &mut App) { report(ask("desk.project.move", json!({ "id": project, "beside": beside, "after": after }), cx), cx); }

/// Abre la carpeta de un proyecto en el explorador. Las de otro equipo no se pueden.
pub fn reveal(project: &str, cx: &mut App) {
    if far::server_of(project).is_some() { return; }
    if let Some(path) = path_of(project, cx) { crate::files::open(&path, cx); }
}

pub fn copy_path(project: &str, cx: &mut App) {
    if let Some(path) = path_of(project, cx) { cx.write_to_clipboard(ClipboardItem::new_string(far::bare(&path).into())); say("Ruta copiada al portapapeles", cx); }
}

fn path_of(project: &str, cx: &App) -> Option<String> { home(cx)?.projects.iter().find(|known| known.id == project).map(|project| project.path.clone()) }

/// General deja de verse en la barra lateral. Si se estaba en él, se pasa a un proyecto.
pub fn hide_general(cx: &mut App) {
    report(ask("desk.settings", changes("showGeneral", false.into()), cx), cx);
    let here = spot(cx).is_some_and(|place| place.read(cx).project.as_deref() == Some(GENERAL_ID));
    if here { if let Some(next) = home(cx).and_then(landing).filter(|id| id != GENERAL_ID) { pick(&next, cx); } }
    say("General está oculto. Puedes volver a mostrarlo en Ajustes › Proyectos.", cx);
}

pub fn set_filter(filter: Filter, cx: &mut App) { change(cx, |place, _| place.filter = filter); keep_filter(cx); }

fn keep_filter(cx: &mut App) { if let Some(filter) = spot(cx).map(|place| place.read(cx).filter.value()) { Memo::set(FILTER, filter, cx); } }

/// Los proyectos a la vista, en el orden de la barra lateral.
#[cfg(test)]
fn shelf(home: &Home, filter: &Filter) -> Vec<String> {
    let shown: Vec<_> = own(home).into_iter().filter(|project| filter.shows(project)).collect();
    crate::shelf::sections(&shown).into_iter().flat_map(|(_, projects)| projects).map(|project| project.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use trex_protocol::{HomeChat, SessionStatus};

    use super::*;
    use crate::link::Link;

    fn told(projects: &[&str], chats: &[(&str, &str)]) -> trex_protocol::Home {
        trex_protocol::Home {
            projects: projects.iter().map(|id| json!({ "id": id, "name": id.to_uppercase(), "path": format!("C:/{id}"), "createdAt": 1 })).collect(),
            profiles: vec![json!({ "id": "claude-default", "name": "Claude", "provider": "claude", "command": "claude" })],
            settings: json!({}), ui: json!({ "activeProjectId": "b" }),
            chats: chats.iter().map(|(id, project)| HomeChat { title: id.to_string(), provider: "claude".into(), tab: json!({ "id": id, "projectId": project, "kind": "claude" }), status: SessionStatus::Idle, activity: None, waits: None, updated_at: 0, branches: Vec::new() }).collect(),
        }
    }

    fn start(cx: &mut TestAppContext) -> (Entity<Home>, Entity<Place>) {
        cx.update(|cx| {
            cx.set_global(Link::nowhere());
            let home = cx.new(|_| Home::default());
            let place = install(home.clone(), cx);
            (home, place)
        })
    }

    fn hear(home: &Entity<Home>, news: trex_protocol::Home, cx: &mut TestAppContext) {
        home.update(cx, |home, cx| { home.update(news); cx.notify(); });
        cx.update(arrive);
        cx.run_until_parked();
    }

    fn at(place: &Entity<Place>, cx: &mut TestAppContext) -> (Option<String>, Option<String>) { place.read_with(cx, |place, _| (place.project.clone(), place.chat.clone())) }
    fn some(project: &str, chat: &str) -> (Option<String>, Option<String>) { (Some(project.into()), Some(chat.into())) }

    #[gpui_kit::test]
    fn the_first_time_it_goes_where_the_other_app_was(cx: &mut TestAppContext) {
        let (home, place) = start(cx);
        hear(&home, told(&["a", "b"], &[("1", "a"), ("2", "b"), ("3", "b")]), cx);
        assert_eq!(at(&place, cx), some("b", "3"));
        cx.update(|cx| pick("a", cx));
        assert_eq!(at(&place, cx), some("a", "1"));
        assert!(place.read_with(cx, |place, _| ["a", "b"].iter().all(|id| place.unfolded.contains(*id))));
    }

    #[gpui_kit::test]
    fn what_disappears_leaves_its_place_to_the_last_of_the_same_project(cx: &mut TestAppContext) {
        let (home, place) = start(cx);
        hear(&home, told(&["a", "b"], &[("1", "a"), ("2", "b"), ("3", "b")]), cx);
        hear(&home, told(&["a", "b"], &[("1", "a"), ("2", "b")]), cx);
        assert_eq!(at(&place, cx), some("b", "2"));
        hear(&home, told(&["a", "b"], &[("1", "a")]), cx);
        assert_eq!(at(&place, cx), (Some("b".into()), None));
        hear(&home, told(&["a"], &[("1", "a")]), cx);
        assert_eq!(at(&place, cx), some("a", "1"));
        hear(&home, told(&[], &[]), cx);
        assert_eq!(at(&place, cx), (None, None));
    }

    #[gpui_kit::test]
    fn the_keys_go_round_the_chats_of_the_project(cx: &mut TestAppContext) {
        let (home, place) = start(cx);
        hear(&home, told(&["a", "b"], &[("1", "b"), ("2", "a"), ("3", "b"), ("4", "b")]), cx);
        let mut to = |act: &dyn Fn(&mut App)| { cx.update(|cx| act(cx)); at(&place, cx).1.unwrap() };
        assert_eq!([to(&|cx| turn(1, cx)), to(&|cx| turn(-1, cx)), to(&|cx| nth(1, cx)), to(&|cx| nth(7, cx))], ["1", "4", "3", "3"]);
    }

    #[gpui_kit::test]
    fn any_step_closes_the_office_but_a_project_of_the_sidebar(cx: &mut TestAppContext) {
        let (home, place) = start(cx);
        hear(&home, told(&["a", "b"], &[("1", "a"), ("2", "b"), ("3", "b")]), cx);
        let after = |act: &dyn Fn(&mut App)| { cx.update(|cx| { office(true, cx); act(cx); }); place.read_with(cx, |place, _| (place.office, place.visible().len(), place.visit.0)) };
        assert_eq!(after(&|_| {}), (true, 0, 0), "con ella abierta no se ve ningún chat");
        assert_eq!([after(&|cx| go("3", cx)), after(&|cx| pick("b", cx)), after(&|cx| turn(1, cx)), after(&|cx| office(false, cx))], [(false, 1, 0); 4]);
        assert_eq!([after(&|cx| choose("a", cx)), after(&|cx| choose("a", cx))], [(true, 0, 1), (true, 0, 2)], "pulsarlo otra vez también lleva a su planta");
        assert_eq!(at(&place, cx), some("a", "1"));
        hear(&home, told(&["b"], &[("2", "b")]), cx);
        assert!(place.read_with(cx, |place, _| place.office), "que desaparezca el proyecto no es un paso de nadie");
    }

    #[gpui_kit::test]
    fn a_new_chat_is_shown_when_it_appears(cx: &mut TestAppContext) {
        let (home, place) = start(cx);
        hear(&home, told(&["a", "b"], &[("1", "a")]), cx);
        cx.update(|cx| change(cx, |place, home| { place.awaited = Some(Awaited::Chat("9".into())); place.settle(home); }));
        assert_eq!(at(&place, cx), (Some("b".into()), None));
        hear(&home, told(&["a", "b"], &[("1", "a"), ("9", "a")]), cx);
        assert_eq!(at(&place, cx), some("a", "9"));
        assert_eq!(home.read_with(cx, |home, _| shelf(home, &Filter::default())), ["a", "b"]);
    }

    #[gpui_kit::test]
    fn a_project_of_another_computer_is_waited_for(cx: &mut TestAppContext) {
        use crate::home::{Far, State};
        let (home, place) = start(cx);
        let (key, id) = ("0a1b2c3d", |id: &str| far::tag(Some("0a1b2c3d"), id));
        let file = std::env::temp_dir().join(format!("trex-lugar-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        cx.update(|cx| { Memo::install(file.clone(), cx); Memo::set(PLACE, json!({ "project": id("web"), "chat": id("7") }), cx); });
        home.update(cx, |home, _| home.join(Far::new(key.into(), "pi".into(), trex_ssh::Host::parse("pi@casa").unwrap())));
        hear(&home, told(&["a", "b"], &[("1", "a")]), cx);
        assert_eq!(at(&place, cx), (Some("b".into()), None), "mientras no contesta se ve lo de aquí");
        let back = |cx: &mut TestAppContext| { home.update(cx, |home, cx| { home.change(key, |far| { far.update(told(&["web"], &[("7", "web")])); far.state = State::On; }); cx.notify(); }); cx.run_until_parked(); at(&place, cx) };
        assert_eq!(cx.update(|cx| Memo::get(PLACE, cx)).unwrap()["chat"], json!(id("7")), "y se sigue recordando");
        assert_eq!(back(cx), (Some(id("web")), Some(id("7"))));
        cx.update(|cx| pick("a", cx));
        assert_eq!(back(cx), some("a", "1"), "solo se vuelve una vez");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn the_same_folder_is_not_added_twice() {
        assert!(same("C:\\Web", "c:/web/") && same("trex://0a1b2c3d/srv/web", "trex://0a1b2c3d/srv/web/"));
        assert!(!same("trex://0a1b2c3d/srv/web", "trex://0a1b2c3d/srv/Web") && !same("trex://0a1b2c3d/srv/web", "/srv/web"));
    }
}
