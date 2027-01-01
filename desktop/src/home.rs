//! Lo que los servidores saben y no es de un chat: los proyectos, los perfiles, los ajustes y qué chats hay abiertos. Lo de este equipo y
//! lo de los demás va junto; lo de otro equipo lleva su marca ([`crate::far`]).
use std::path::PathBuf;

use gpui_kit::SharedString;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use trex_engine::chat::format::{apply_time_format, normalize_time_format};
use trex_engine::chat::subagents::Branch;
use trex_engine::config::{LauncherProfile, PersistedTab, Project, Settings, TabKind, Ui};
use trex_engine::Provider;
use trex_protocol::{Assistant, SessionStatus};
use trex_ssh::{Host, Trouble};

use crate::far;

/// El espacio de los chats que no son de ningún proyecto.
pub const GENERAL: &str = "General";

/// Un chat o una terminal abiertos. Una terminal no la atiende nadie: su `provider` no dice nada, así que antes se mira [`Open::is_terminal`].
#[derive(Debug, Clone, PartialEq)]
pub struct Open { pub tab: PersistedTab, pub title: String, pub provider: Provider, pub status: SessionStatus, pub activity: Option<String>, pub waits: Option<String>, pub updated_at: u64, pub branches: Vec<Branch> }

impl Open {
    pub fn id(&self) -> &str { self.tab.id.as_deref().unwrap_or_default() }
    pub fn is_terminal(&self) -> bool { self.tab.kind == TabKind::Shell }
    /// Su icono en las listas.
    pub fn mark(&self) -> &'static str { if self.is_terminal() { "terminal" } else { emblem(self.provider) } }
}

/// Cómo va la conexión con un servidor de otro equipo.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Entering,
    Installing,
    On,
    /// Hace falta la persona para entrar.
    Locked,
    /// No hay conexión. `again` dice si se volverá a probar sola.
    Off { why: Trouble, again: bool },
}

/// Un servidor de otro equipo. Lo suyo se queda a la vista aunque se corte la conexión.
pub struct Far { pub key: String, pub name: String, pub host: Host, pub state: State, pub settings: Settings, pub assistants: Option<Vec<Assistant>>, pub ready: bool, share: Share }

impl Far {
    pub fn new(key: String, name: String, host: Host) -> Self { Self { key, name, host, state: State::Entering, settings: Settings::default(), assistants: None, ready: false, share: Share::default() } }

    pub fn update(&mut self, home: trex_protocol::Home) { (self.ready, (self.share, self.settings, _)) = (true, Share::read(home, Some(&self.key))); }
}

/// Lo que pone cada servidor en las listas de todos.
#[derive(Default)]
struct Share { projects: Vec<Project>, profiles: Vec<LauncherProfile>, chats: Vec<Open> }

#[derive(Default)]
pub struct Home {
    /// Los de este equipo y, detrás, los de los demás. Igual con los perfiles y los chats.
    pub projects: Vec<Project>,
    pub profiles: Vec<LauncherProfile>,
    /// Los ajustes de este equipo. Los de otro, en [`Home::settings_of`].
    pub settings: Settings,
    pub ui: Ui,
    pub chats: Vec<Open>,
    /// Los asistentes de ese equipo, cuando ya se han buscado.
    pub assistants: Option<Vec<Assistant>>,
    /// Ya llegó lo del servidor: antes de eso, no tener proyectos no quiere decir nada.
    pub ready: bool,
    /// Por qué no hay conexión, o el último fallo que no es de un chat.
    pub trouble: Option<SharedString>,
    pub far: Vec<Far>,
    near: Share,
}

/// Lo que se entienda de una lista: una entrada de un servidor más nuevo no deja sin las demás.
fn known<T: DeserializeOwned>(list: Vec<Value>) -> Vec<T> { list.into_iter().filter_map(|value| serde_json::from_value(value).ok()).collect() }

impl Share {
    /// Lo que manda un servidor. `key` es la clave de uno de otro equipo.
    fn read(home: trex_protocol::Home, key: Option<&str>) -> (Self, Settings, Ui) {
        let tag = |value: &mut String| if !value.is_empty() { *value = far::tag(key, value); };
        let (mut projects, mut profiles): (Vec<Project>, Vec<LauncherProfile>) = (known(home.projects), known(home.profiles));
        let (mut settings, ui): (Settings, Ui) = (serde_json::from_value(home.settings).unwrap_or_default(), serde_json::from_value(home.ui).unwrap_or_default());
        let mut chats: Vec<Open> = home.chats.into_iter().filter_map(|chat| {
            let tab: PersistedTab = serde_json::from_value(chat.tab).ok()?;
            let provider = if tab.kind == TabKind::Shell { Provider::Claude } else { serde_json::from_value(chat.provider.into()).ok()? };
            Some(Open { tab, title: chat.title, provider, status: chat.status, activity: chat.activity, waits: chat.waits, updated_at: chat.updated_at, branches: known(chat.branches) })
        }).collect();
        if key.is_some() {
            for project in &mut projects { tag(&mut project.id); tag(&mut project.path); }
            for profile in profiles.iter_mut().chain(&mut settings.profiles) { tag(&mut profile.id); }
            tag(&mut settings.default_profile_id);
            if let Some(Value::String(profile)) = settings.image_generation.as_mut().and_then(|images| images.get_mut("profileId")) { tag(profile); }
            for tab in chats.iter_mut().map(|chat| &mut chat.tab) {
                tag(&mut tab.project_id);
                let launch = tab.launch.as_mut().and_then(|launch| launch.profile_id.as_mut());
                for value in [tab.id.as_mut(), tab.workspace.as_mut(), launch].into_iter().flatten() { tag(value); }
            }
        }
        (Self { projects, profiles, chats }, settings, ui)
    }
}

impl Home {
    /// Una copia con lo que hace falta para dibujar: los proyectos, los chats, los ajustes y qué asistentes hay en este equipo.
    pub fn sketch(&self) -> Self { Self { projects: self.projects.clone(), chats: self.chats.clone(), settings: self.settings.clone(), assistants: self.assistants.clone(), ready: self.ready, ..Self::default() } }

    pub fn update(&mut self, home: trex_protocol::Home) {
        self.ready = true;
        (self.near, self.settings, self.ui) = Share::read(home, None);
        apply_time_format(normalize_time_format(self.settings.rest.get("timeFormat").and_then(Value::as_str).unwrap_or_default()));
        self.gather();
    }

    /// Cambia algo de un servidor de otro equipo.
    pub fn change(&mut self, key: &str, change: impl FnOnce(&mut Far)) { if let Some(far) = self.far.iter_mut().find(|far| far.key == key) { change(far); self.gather(); } }

    pub fn join(&mut self, far: Far) { self.far.push(far); }

    pub fn part(&mut self, key: &str) { self.far.retain(|far| far.key != key); self.gather(); }

    /// Junta lo de todos.
    fn gather(&mut self) {
        let all = || std::iter::once(&self.near).chain(self.far.iter().map(|far| &far.share));
        (self.projects, self.profiles, self.chats) = (all().flat_map(|share| share.projects.clone()).collect(), all().flat_map(|share| share.profiles.clone()).collect(), all().flat_map(|share| share.chats.clone()).collect());
    }

    /// El servidor de otro equipo al que pertenece un chat, un proyecto o una ruta.
    pub fn far_of(&self, id: &str) -> Option<&Far> { let key = far::server_of(id)?; self.far.iter().find(|far| far.key == key) }

    /// Los ajustes que valen para un chat o un proyecto: los de su servidor.
    pub fn settings_of(&self, id: &str) -> &Settings { self.far_of(id).map_or(&self.settings, |far| &far.settings) }

    /// Con qué servidores se puede hablar ahora, como lo quiere `link::ask_near`: el de este equipo y los demás conectados.
    pub fn connected(&self) -> Vec<String> { [String::new()].into_iter().chain(self.far.iter().filter(|far| far.state == State::On).map(|far| far::tag(Some(&far.key), ""))).collect() }

    pub fn chat(&self, id: &str) -> Option<&Open> { self.chats.iter().find(|chat| chat.id() == id) }

    pub fn project_of(&self, chat: &Open) -> Option<&Project> { self.projects.iter().find(|project| project.id == chat.tab.project_id) }

    /// Cuántos trabajan y cuántos esperan a la persona. Las terminales no cuentan.
    pub fn busy(&self) -> (usize, usize) {
        let count = |status| self.chats.iter().filter(|chat| !chat.is_terminal() && chat.status == status).count();
        (count(SessionStatus::Working), count(SessionStatus::Needs))
    }

    /// Los chats de un proyecto, en el orden en que están abiertos.
    pub fn of_project<'a>(&'a self, project: &'a str) -> impl Iterator<Item = &'a Open> { self.chats.iter().filter(move |chat| chat.tab.project_id == project) }

    /// Dónde trabaja un chat: su copia aislada si la tiene o la carpeta del proyecto.
    pub fn folder(&self, chat: &str) -> PathBuf {
        let Some(chat) = self.chat(chat) else { return PathBuf::new() };
        chat.tab.workspace.clone().or_else(|| self.project_of(chat).map(|project| project.path.clone())).unwrap_or_default().into()
    }

    pub fn profile_of(&self, chat: &Open) -> Option<&LauncherProfile> {
        let id = chat.tab.launch.as_ref()?.profile_id.as_deref()?;
        self.profiles.iter().find(|profile| profile.id == id)
    }

    /// Si un asistente está instalado en este equipo. Mientras no se sepa, se da por hecho.
    pub fn has(&self, provider: Provider) -> bool { has(self.assistants.as_deref(), provider) }

    /// Los perfiles que se pueden abrir en este equipo: los de Trex CLI solo si está instalado, porque es opcional.
    pub fn agents(&self) -> impl Iterator<Item = &LauncherProfile> { self.agents_of("") }

    /// Los que se pueden abrir en un proyecto, que son los de su servidor.
    pub fn agents_of(&self, project: &str) -> impl Iterator<Item = &LauncherProfile> {
        let far = self.far_of(project);
        let (key, trex) = (far.map(|far| far.key.as_str()), has(far.map_or(self.assistants.as_deref(), |far| far.assistants.as_deref()), Provider::Trex));
        self.profiles.iter().filter(move |profile| far::server_of(&profile.id) == key && (trex || profile.provider != Provider::Trex))
    }

    /// Un ajuste que solo usa la ventana, con el nombre que tiene en `config.json`.
    pub fn number(&self, name: &str, usual: f32) -> f32 { self.settings.rest.get(name).and_then(Value::as_f64).map_or(usual, |value| value as f32) }
    pub fn on(&self, name: &str, usual: bool) -> bool { self.settings.rest.get(name).and_then(Value::as_bool).unwrap_or(usual) }
}

fn has(assistants: Option<&[Assistant]>, provider: Provider) -> bool { assistants.is_none_or(|all| all.iter().find(|one| one.provider == provider.name()).is_none_or(|one| one.installed)) }

/// El icono con el que se reconoce a un asistente.
pub fn emblem(provider: Provider) -> &'static str {
    match provider { Provider::Claude => "asterisk", Provider::Codex => "code", Provider::Antigravity => "antigravity", Provider::Trex => "starburst" }
}

/// Cómo se llama un asistente en los textos.
pub fn agent_name(provider: Provider) -> &'static str {
    match provider { Provider::Claude => "Claude", Provider::Codex => "Codex", Provider::Antigravity => "Antigravity", Provider::Trex => "Trex CLI" }
}

/// El programa que lo mueve, para cuando no arranca o se cierra.
pub fn product(provider: Provider) -> &'static str { match provider { Provider::Claude => "Claude Code", provider => agent_name(provider) } }

/// Los ajustes que se cambian, para `desk.settings`.
pub fn changes(name: &str, value: Value) -> Value { json!({ "changes": { name: value } }) }

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Home {
        let mut home = Home::default();
        home.update(trex_protocol::Home {
            projects: vec![json!({ "id": "p", "name": "Tienda", "path": "C:/tienda", "createdAt": 1 }), json!("de otra versión")],
            profiles: vec![],
            settings: json!({ "fontSize": 15, "chatTree": true }),
            ui: json!({}),
            chats: ["a", "b"].map(|id| trex_protocol::HomeChat { title: id.into(), provider: "claude".into(), tab: json!({ "id": id, "projectId": "p", "kind": "claude", "workspace": (id == "b").then_some("D:/copia") }), status: SessionStatus::Idle, activity: None, waits: None, updated_at: 3, branches: Vec::new() }).into(),
        });
        home
    }

    #[test]
    fn what_a_newer_server_adds_does_not_hide_the_rest() {
        let home = home();
        assert_eq!((home.projects.len(), home.chats.len()), (1, 2));
        assert_eq!((home.number("fontSize", 14.), home.number("otra", 14.), home.on("chatTree", false), home.on("otra", false)), (15., 14., true, false));
    }

    #[test]
    fn a_terminal_is_one_more_of_the_list() {
        let mut home = Home::default();
        let entry = |id: &str, kind: &str| trex_protocol::HomeChat { title: id.into(), provider: kind.into(), tab: json!({ "id": id, "projectId": "p", "kind": kind }), status: SessionStatus::Idle, activity: None, waits: None, updated_at: 3, branches: Vec::new() };
        home.update(trex_protocol::Home { projects: vec![], profiles: vec![], settings: json!({}), ui: json!({}), chats: vec![entry("a", "codex"), entry("b", "shell"), entry("c", "otra cosa")] });
        assert_eq!(home.chats.iter().map(|chat| (chat.id(), chat.is_terminal(), chat.mark())).collect::<Vec<_>>(), [("a", false, "code"), ("b", true, "terminal")]);
    }

    /// Dos servidores recién instalados tienen los mismos identificadores: cada cosa tiene que seguir siendo de quien es.
    #[test]
    fn what_belongs_to_another_computer_never_gets_mixed_up() {
        let mut home = home();
        let share = || trex_protocol::Home {
            projects: vec![json!({ "id": "p", "name": "Casa", "path": "/home/pi/casa", "createdAt": 1 })],
            profiles: vec![json!({ "id": "claude-default", "name": "Claude", "provider": "claude", "command": "claude" }), json!({ "id": "cli", "name": "Trex", "provider": "trex", "command": "trex" })],
            settings: json!({ "fontSize": 20, "defaultProfileId": "claude-default", "autoDeliverMessages": false, "imageGeneration": { "profileId": "codex" } }), ui: json!({}),
            chats: vec![trex_protocol::HomeChat { title: "z".into(), provider: "claude".into(), tab: json!({ "id": "a", "projectId": "p", "kind": "claude", "launch": { "profileId": "claude-default", "profileName": "Claude", "command": "claude", "shell": "default" } }), status: SessionStatus::Working, activity: None, waits: None, updated_at: 3, branches: Vec::new() }],
        };
        home.join(Far::new("0a1b2c3d".into(), "raspberrypi".into(), Host::parse("pi@raspberrypi").unwrap()));
        home.change("0a1b2c3d", |far| far.update(share()));
        home.change("0a1b2c3d", |far| far.assistants = Some(vec![Assistant { provider: "trex".into(), name: "Trex".into(), installed: false, version: None, problem: None }]));
        let pi = |id: &str| far::tag(Some("0a1b2c3d"), id);
        assert_eq!((home.projects.len(), home.chats.len(), home.chat("a").unwrap().title.as_str(), home.chat(&pi("a")).unwrap().title.as_str()), (2, 3, "a", "z"));
        assert_eq!((home.of_project("p").count(), home.of_project(&pi("p")).count()), (2, 1));
        assert_eq!(home.folder(&pi("a")), PathBuf::from(pi("/home/pi/casa")));
        assert_eq!(home.profile_of(home.chat(&pi("a")).unwrap()).map(|profile| profile.id.clone()), Some(pi("claude-default")));
        assert_eq!((home.agents().count(), home.agents_of(&pi("p")).map(|profile| profile.name.as_str()).collect::<Vec<_>>()), (0, vec!["Claude"]));
        let settings = home.settings_of(&pi("a"));
        assert_eq!((settings.auto_deliver_messages, settings.default_profile_id.as_str(), home.settings_of("a").auto_deliver_messages), (false, pi("claude-default").as_str(), true));
        assert_eq!(settings.image_generation.as_ref().unwrap()["profileId"], pi("codex"));
        assert_eq!((home.number("fontSize", 14.), home.busy()), (15., (1, 0)));
        home.part("0a1b2c3d");
        assert_eq!((home.projects.len(), home.chats.len(), home.far_of(&pi("a")).is_none()), (1, 2, true));
    }

    #[test]
    fn a_chat_works_in_its_own_copy_when_it_has_one() {
        let home = home();
        assert_eq!([home.folder("a"), home.folder("b"), home.folder("z")], ["C:/tienda", "D:/copia", ""].map(PathBuf::from));
        assert_eq!(home.of_project("p").map(Open::id).collect::<Vec<_>>(), ["a", "b"]);
    }
}
