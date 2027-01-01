//! Los chats abiertos, los proyectos y los ajustes: lo que en la ventana lleva `App`, sin ventana.
//!
//! [`Chats`] abre y cierra chats, los guarda para recuperarlos tras un reinicio y atiende al móvil
//! (`phone.rs`). Cada [`Chat`] se vigila a sí mismo. Todo sale y entra por el [`Backend`]: la
//! configuración es la misma `config.json` del escritorio.
mod actions;
mod aside;
mod carry;
mod chat;
mod deliveries;
mod errands;
mod flows;
mod mirror;
mod observed;
mod peers;
mod phone;
mod pictures;
mod replies;
mod search;
mod tab;
mod voice;
mod window;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, watch, Notify, Semaphore};

use errands::Journal;
use peers::Peers;

pub use actions::ChatAction;
pub use carry::{Carried, Stage};
pub use chat::{Chat, Sent, When, Written};
pub use flows::{HandOff, Packed, Plan, Seat, TeamSeat};
pub use mirror::Mirror;
pub use observed::Turns;
pub use phone::Phone;
pub(crate) use search::delivered;
pub use tab::{is_general, Tab, GENERAL_ID, GENERAL_NAME};
pub use window::Away;

use crate::backend::{Backend, Failure};
use crate::chat::describe::AgentActivity;
use crate::chat::{normalize_effort_choice, normalize_model_choice};
use crate::config::{Config, LauncherProfile, PersistedTab, Project, Settings};
use crate::coordination::CoordinationHub;
use crate::group::GroupContext;
use crate::launch::profiles::{default_profile, normalize_profiles, profiles_for_installation};
use crate::launch::Launcher;
use crate::session::{ChatSession, Provider, SessionEvent, SessionOptions};

/// Con cambios seguidos se guarda igualmente: 400 ms después del último y como mucho 2 s después del primero.
const SAVE_AFTER: Duration = Duration::from_millis(400);
const SAVE_AT_MOST: Duration = Duration::from_secs(2);

/// Crea la sesión de un asistente; `None` si este programa no sabe dirigirlo.
pub type OpenSession = Arc<dyn Fn(&Arc<Launcher>, Provider, SessionOptions, mpsc::UnboundedSender<SessionEvent>) -> Option<Arc<dyn ChatSession>> + Send + Sync>;

/// Crea la sala o el equipo que guarda una pestaña; `None` si lo guardado no vale. Lo segundo es su campo.
pub type OpenGroup = Arc<dyn Fn(GroupContext, &'static str, &Value) -> Option<Arc<dyn ChatSession>> + Send + Sync>;

/// Los asistentes que sabe dirigir este programa y cómo se abren.
#[derive(Clone)]
pub struct Assistants {
    pub providers: Vec<Provider>,
    pub session: OpenSession,
    pub group: OpenGroup,
}

impl Assistants {
    /// Los que se compilaron con el motor.
    pub fn native() -> Self { Self { providers: native_providers(), session: native_sessions(), group: native_groups() } }
}

#[cfg_attr(not(any(feature = "claude", feature = "codex", feature = "trex", feature = "antigravity")), allow(unused_variables))]
fn native_sessions() -> OpenSession {
    Arc::new(|launcher, provider, options, events| match provider {
        #[cfg(feature = "claude")]
        Provider::Claude => Some(crate::claude::ClaudeSession::new(launcher.clone(), options, events)),
        #[cfg(feature = "codex")]
        Provider::Codex => Some(crate::codex::CodexSession::new(launcher.clone(), options, events)),
        #[cfg(feature = "antigravity")]
        Provider::Antigravity => Some(crate::antigravity::AntigravitySession::new(launcher.clone(), options, events)),
        #[cfg(feature = "trex")]
        Provider::Trex => Some(crate::trex::TrexSession::new(launcher.clone(), options, events)),
        #[allow(unreachable_patterns)]
        _ => None,
    })
}

fn native_groups() -> OpenGroup {
    Arc::new(|context, field, saved| match field {
        "agentRoom" => crate::room::RoomSession::new(context, saved).map(|room| room as Arc<dyn ChatSession>),
        "agentTeam" => crate::team::TeamSession::new(context, saved).map(|team| team as Arc<dyn ChatSession>),
        _ => None,
    })
}

/// Mueve uno junto a otro de su mismo grupo sin tocar el sitio de los demás grupos. `None` si no se puede.
fn move_beside<T, G: PartialEq>(items: &mut Vec<T>, id: &str, beside: &str, after: bool, id_of: impl Fn(&T) -> String, group_of: impl Fn(&T) -> G) -> Option<()> {
    let at = |wanted: &str| items.iter().position(|item| id_of(item) == wanted);
    let (from, to) = (at(id)?, at(beside)?);
    if from == to { return Some(()); }
    let group = group_of(&items[from]);
    if group_of(&items[to]) != group { return None; }
    // Los huecos del grupo se quedan donde están: solo cambia quién ocupa cada uno.
    let places: Vec<usize> = (0..items.len()).filter(|at| group_of(&items[*at]) == group).collect();
    let mut order = places.clone();
    order.retain(|at| *at != from);
    let target = order.iter().position(|at| *at == to)? + usize::from(after);
    order.insert(target, from);
    let mut held: Vec<Option<T>> = items.drain(..).map(Some).collect();
    let moved: Vec<Option<T>> = order.iter().map(|at| held[*at].take()).collect();
    for (place, item) in places.into_iter().zip(moved) { held[place] = item; }
    items.extend(held.into_iter().flatten());
    Some(())
}

/// Los asistentes que ofrece [`native_sessions`].
pub fn native_providers() -> Vec<Provider> {
    Provider::ALL.into_iter().filter(|provider| match provider {
        Provider::Claude => cfg!(feature = "claude"),
        Provider::Codex => cfg!(feature = "codex"),
        Provider::Antigravity => cfg!(feature = "antigravity"),
        Provider::Trex => cfg!(feature = "trex"),
    }).collect()
}

/// Algo de un chat que merece la atención de la persona.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatNotice {
    /// Pide permiso o hace una pregunta.
    Attention,
    /// Terminó su trabajo.
    Ready,
    Error,
    /// Le llegó algo de otro proyecto y espera a que la persona escriba.
    Waiting,
}

#[derive(Debug, Clone)]
pub struct Announcement { pub chat: String, pub title: String, pub project: String, pub notice: ChatNotice }

/// Con qué se abre un chat nuevo o se retoma una conversación.
#[derive(Debug, Clone, Default)]
pub struct NewChat {
    pub project: String,
    pub profile: String,
    /// Id y título de la conversación que se retoma.
    pub conversation: Option<(String, String)>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub fast: Option<bool>,
    pub mode: Option<String>,
}

pub struct Chats {
    launcher: Arc<Launcher>,
    backend: Arc<dyn Backend>,
    hub: Arc<CoordinationHub>,
    assistants: Assistants,
    phone: Phone,
    inner: Mutex<Inner>,
    /// Sube cuando cambia la lista de chats o de proyectos, o algo que se ve de ellos.
    changes: watch::Sender<u64>,
    announcements: broadcast::Sender<Announcement>,
    /// La ventana de Trex está abierta y a cargo de los chats (`window.rs`).
    attended: watch::Sender<bool>,
    /// Lo que se piden los proyectos (`errands.rs`).
    requests: watch::Sender<Journal>,
    /// Cuántos asistentes contestan a la vez por chats ocupados (`replies.rs`).
    replying: Arc<Semaphore>,
    /// Trex CLI está instalado en este equipo: sin él no se ofrecen sus perfiles.
    has_trex: AtomicBool,
    dirty: Notify,
    saving: tokio::sync::Mutex<()>,
}

/// Lo que hay abierto. De las terminales solo se lleva lo que se guarda: su proceso es cosa de quien las enseña.
#[derive(Clone)]
pub enum Entry { Chat(Arc<Chat>), Terminal(PersistedTab) }

impl Entry {
    pub fn id(&self) -> &str { match self { Self::Chat(chat) => chat.id(), Self::Terminal(tab) => tab.id.as_deref().unwrap_or_default() } }
    fn project(&self) -> String { match self { Self::Chat(chat) => chat.tab().project_id, Self::Terminal(tab) => tab.project_id.clone() } }
    fn chat(&self) -> Option<&Arc<Chat>> { match self { Self::Chat(chat) => Some(chat), Self::Terminal(_) => None } }
}

struct Inner {
    config: Config,
    /// Los chats y las terminales, en el orden de la persona.
    open: Vec<Entry>,
    /// Lo que la ventana tendrá que saber al volver; nada si este servidor no trabaja para una.
    away: Option<Away>,
    unsaved: bool,
    closed: bool,
}

impl Chats {
    /// Lee la configuración y recupera los chats que estaban abiertos. Ninguno arranca su asistente
    /// hasta que alguien lo mira o le escribe. Devuelve también lo que la persona deba saber.
    pub async fn load(launcher: Arc<Launcher>, hub: Arc<CoordinationHub>, assistants: Assistants) -> Result<(Arc<Self>, Vec<String>), String> {
        let backend = launcher.backend();
        let (mut config, warning) = read_config(&*backend).await?;
        normalize(&mut config);
        if let Some(path) = backend.call("general_folder", json!({})).await.ok().and_then(|path| path.as_str().map(String::from)) {
            config.projects.push(Project { id: GENERAL_ID.into(), name: GENERAL_NAME.into(), path, ..Project::default() });
        }

        let saved = std::mem::take(&mut config.ui.last_tabs);
        let away = config.ui.rest.shift_remove(window::AWAY).and_then(|away| serde_json::from_value(away).ok());
        let chats = Arc::new(Self {
            launcher,
            backend,
            hub,
            assistants,
            phone: Phone::default(),
            inner: Mutex::new(Inner { config, open: Vec::new(), away, unsaved: false, closed: false }),
            changes: watch::channel(0).0,
            announcements: broadcast::channel(64).0,
            attended: watch::channel(false).0,
            requests: watch::channel(Journal::default()).0,
            replying: Arc::new(Semaphore::new(replies::MAX_ACTIVE)),
            has_trex: AtomicBool::new(false),
            dirty: Notify::new(),
            saving: tokio::sync::Mutex::new(()),
        });
        chats.look_for_trex().await;
        for tab in &saved {
            if chats.project(&tab.project_id).is_none() { continue; }
            let settings = chats.settings();
            if let Some(terminal) = tab::restored_terminal(tab, &settings, || chats.new_session_id()) { chats.lock().open.push(Entry::Terminal(terminal)); continue; }
            let Some(mut tab) = Tab::restored(tab, &settings, || chats.new_session_id(), chats.backend.now()) else { continue };
            tab.pause_group();
            chats.start(tab);
        }
        tokio::spawn(chats.clone().save_loop());
        tokio::spawn(chats.clone().publish_loop());
        tokio::spawn(chats.clone().errands_loop(chats.all().iter().map(|chat| chat.id().to_string()).collect()));
        chats.phone_catalog();
        Ok((chats, warning.into_iter().collect()))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    pub fn backend(&self) -> &Arc<dyn Backend> { &self.backend }
    pub fn launcher(&self) -> &Arc<Launcher> { &self.launcher }
    pub(crate) fn hub(&self) -> &Arc<CoordinationHub> { &self.hub }
    pub fn phone(&self) -> &Phone { &self.phone }
    pub fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    pub fn announcements(&self) -> broadcast::Receiver<Announcement> { self.announcements.subscribe() }

    /// Los chats y las terminales, en su orden. Lo demás de aquí es solo de los chats.
    pub fn entries(&self) -> Vec<Entry> { self.lock().open.clone() }
    pub fn all(&self) -> Vec<Arc<Chat>> { self.lock().open.iter().filter_map(Entry::chat).cloned().collect() }
    pub fn get(&self, id: &str) -> Option<Arc<Chat>> { self.lock().open.iter().filter_map(Entry::chat).find(|chat| chat.id() == id).cloned() }

    /// `t-<momento>-<cuatro letras>`, como los que crea la ventana.
    fn new_session_id(&self) -> String { format!("t-{}-{}", self.backend.now(), short_id(&self.backend.uuid())) }

    // --- Cambios y guardado --------------------------------------------------------------------

    /// Algo de un chat (o de la lista, sin `chat`) cambió: se guarda, se enseña y se manda al móvil.
    fn changed(&self, chat: Option<&str>) {
        self.lock().unsaved = true;
        self.dirty.notify_one();
        self.changes.send_modify(|version| *version += 1);
        match chat {
            Some(chat) => self.phone.changed(chat),
            None => self.phone.list_changed(),
        }
    }

    async fn save_loop(self: Arc<Self>) {
        loop {
            self.dirty.notified().await;
            let first = tokio::time::Instant::now();
            loop {
                let deadline = (tokio::time::Instant::now() + SAVE_AFTER).min(first + SAVE_AT_MOST);
                tokio::select! {
                    () = tokio::time::sleep_until(deadline) => break,
                    () = self.dirty.notified() => {}
                }
            }
            // Si falla queda pendiente: el próximo cambio, o el cierre, lo vuelve a intentar.
            let _ = self.save().await;
            if self.lock().closed { return; }
        }
    }

    /// Guarda ya lo que haya cambiado.
    pub async fn save(&self) -> Result<(), String> {
        let _turn = self.saving.lock().await;
        let config = {
            let mut inner = self.lock();
            if !std::mem::take(&mut inner.unsaved) { return Ok(()); }
            let mut config = inner.config.clone();
            config.projects.retain(|project| !is_general(&project.id));
            config.ui.last_tabs = inner.open.iter().map(|entry| match entry { Entry::Chat(chat) => chat.tab().persisted(), Entry::Terminal(tab) => tab.clone() }).collect();
            if let Some(away) = &inner.away { config.ui.rest.insert(window::AWAY.into(), json!(away)); }
            config
        };
        let saved = self.backend.call("save_config", json!({ "config": config })).await;
        if saved.is_err() { self.lock().unsaved = true; }
        saved.map(|_| ()).map_err(|error| format!("No se pudo guardar la configuración: {error}"))
    }

    // --- Proyectos y ajustes ---------------------------------------------------------------------

    pub fn settings(&self) -> Settings { self.lock().config.settings.clone() }

    /// Cambia los ajustes. Los chats abiertos usan los nuevos desde su próximo arranque.
    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) {
        let settings = {
            let mut inner = self.lock();
            change(&mut inner.config.settings);
            inner.config.settings.clone()
        };
        for chat in self.all() { chat.apply_settings(&settings); }
        self.changed(None);
        self.phone_catalog();
    }

    /// Cambia los ajustes que vienen en `changes`, con sus nombres de `config.json`. Con una ventana a cargo no: los
    /// suyos mandan y los pisaría con el siguiente aviso.
    pub fn change_settings(&self, changes: serde_json::Map<String, Value>) -> Result<(), String> {
        if self.attended() { return Err("Trex está abierto en ese equipo: cambia los ajustes en su ventana.".into()); }
        let Value::Object(mut all) = json!(self.settings()) else { return Err("Los ajustes no se pueden leer.".into()) };
        all.extend(changes);
        let mut settings: Settings = serde_json::from_value(Value::Object(all)).map_err(|error| format!("Ese ajuste no es válido: {error}"))?;
        normalize_settings(&mut settings);
        self.update_settings(|current| *current = settings);
        Ok(())
    }

    /// Lo que se guarda de la ventana, sin los chats.
    pub fn ui(&self) -> Value {
        let mut ui = self.lock().config.ui.clone();
        ui.last_tabs.clear();
        ui.rest.shift_remove(window::AWAY);
        json!(ui)
    }

    fn remember_mode(&self, provider: Provider, mode: &str) {
        {
            let mut inner = self.lock();
            if inner.config.ui.chat_mode(provider) == Some(mode) { return; }
            inner.config.ui.chat_modes.insert(provider.name().into(), json!(mode));
        }
        self.changed(None);
        self.phone_catalog();
    }

    /// General delante y después los de la persona, en su orden.
    pub fn projects(&self) -> Vec<Project> {
        let mut projects = self.lock().config.projects.clone();
        projects.sort_by_key(|project| !is_general(&project.id));
        projects
    }

    pub fn project(&self, id: &str) -> Option<Project> { self.lock().config.projects.iter().find(|project| project.id == id).cloned() }

    fn project_order(&self, id: &str) -> usize { self.projects().iter().position(|project| project.id == id).unwrap_or(usize::MAX) }

    /// Añade una carpeta que ya existe. Si ya estaba, devuelve el proyecto que la tiene.
    pub fn add_project(&self, path: &str, name: Option<&str>) -> Result<Project, String> {
        let path = expand_home(path.trim());
        if path.is_empty() { return Err("Escribe la ruta de la carpeta del proyecto.".into()); }
        let folder = std::fs::canonicalize(&path).map_err(|_| format!("La carpeta «{path}» no existe."))?;
        if !folder.is_dir() { return Err(format!("«{path}» no es una carpeta.")); }
        let path = folder.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        if let Some(existing) = self.lock().config.projects.iter().find(|project| same_folder(&project.path, &path)) { return Ok(existing.clone()); }
        let name = name.map(str::trim).filter(|name| !name.is_empty()).map(String::from).unwrap_or_else(|| folder_name(&path));
        let now = self.backend.now();
        let project = Project { id: format!("p-{now}-{}", short_id(&self.backend.uuid())), name, path, created_at: now, ..Project::default() };
        self.register(project.clone());
        Ok(project)
    }

    fn register(&self, project: Project) {
        {
            let mut inner = self.lock();
            if inner.config.projects.iter().any(|known| known.id == project.id) { return; }
            if let Some(away) = inner.away.as_mut().filter(|_| !self.attended()) { away.projects.push(project.clone()); }
            inner.config.projects.push(project);
        }
        self.changed(None);
        self.phone_catalog();
    }

    /// Quita un proyecto de la lista y cierra sus chats y sus terminales. No toca la carpeta ni las conversaciones guardadas.
    pub async fn remove_project(&self, id: &str) -> Result<(), String> {
        if is_general(id) { return Err("General no es un proyecto: siempre está disponible.".into()); }
        if self.all().iter().any(|chat| chat.tab().project_id == id && chat.running()) { return Err("Un chat de este proyecto está trabajando. Detenlo o espera a que termine.".into()); }
        {
            let mut inner = self.lock();
            let before = inner.config.projects.len();
            inner.config.projects.retain(|project| project.id != id);
            if inner.config.projects.len() == before { return Err("Ese proyecto ya no existe.".into()); }
        }
        for entry in self.entries().iter().filter(|entry| entry.project() == id) { let _ = self.close(entry.id()).await; }
        self.changed(None);
        self.phone_catalog();
        Ok(())
    }

    pub fn set_favorite(&self, id: &str, favorite: bool) -> Result<(), String> {
        if is_general(id) { return Err("General no es un proyecto: siempre aparece el primero.".into()); }
        {
            let mut inner = self.lock();
            let project = inner.config.projects.iter_mut().find(|project| project.id == id).ok_or("Ese proyecto ya no existe.")?;
            project.favorite = favorite;
            if let Some(away) = inner.away.as_mut().filter(|_| !self.attended()) { away.favorites.insert(id.into(), favorite); }
        }
        self.changed(None);
        self.phone_catalog();
        Ok(())
    }

    /// Cambia el nombre con el que se ve un proyecto. La carpeta sigue llamándose igual.
    pub fn rename_project(&self, id: &str, name: &str) -> Result<(), String> {
        if is_general(id) { return Err("General no es un proyecto: su nombre no se cambia.".into()); }
        let name = name.trim();
        if name.is_empty() { return Err("Escribe un nombre para el proyecto.".into()); }
        self.lock().config.projects.iter_mut().find(|project| project.id == id).ok_or("Ese proyecto ya no existe.")?.name = name.into();
        self.changed(None);
        self.phone_catalog();
        Ok(())
    }

    /// Pone un proyecto antes o después de otro. Los favoritos y los demás se ordenan por separado.
    pub fn move_project(&self, id: &str, beside: &str, after: bool) -> Result<(), String> {
        move_beside(&mut self.lock().config.projects, id, beside, after, |project| project.id.clone(), |project| (is_general(&project.id), project.favorite)).ok_or("Ese proyecto no se puede poner ahí.")?;
        self.changed(None);
        self.phone_catalog();
        Ok(())
    }

    /// Pone un chat o una terminal antes o después de otro del mismo proyecto.
    pub fn move_chat(&self, id: &str, beside: &str, after: bool) -> Result<(), String> {
        move_beside(&mut self.lock().open, id, beside, after, |entry| entry.id().to_string(), Entry::project).ok_or("Ese chat no se puede poner ahí.")?;
        self.changed(None);
        Ok(())
    }

    /// Los perfiles que este servidor puede abrir como chat.
    pub fn profiles(&self) -> Vec<LauncherProfile> {
        let known = &self.assistants.providers;
        profiles_for_installation(&self.settings(), self.has_trex.load(Ordering::Relaxed)).into_iter()
            .filter(|profile| known.contains(&profile.provider) && opens_as_chat(profile)).collect()
    }

    /// Trex CLI se puede instalar con el servidor en marcha.
    async fn look_for_trex(&self) {
        let found = self.assistants.providers.contains(&Provider::Trex) && self.backend.call("trex_cli_installed", json!({})).await.is_ok_and(|found| found == true);
        if self.has_trex.swap(found, Ordering::Relaxed) == found { return; }
        self.changes.send_modify(|version| *version += 1);
        self.phone_catalog();
    }

    fn default_profile_id(&self) -> String { default_profile(&self.settings()).id.clone() }

    // --- Abrir y cerrar --------------------------------------------------------------------------

    /// Abre un chat o vuelve al que ya tiene esa conversación. Devuelve su id.
    pub fn open(self: &Arc<Self>, new: NewChat) -> Result<Arc<Chat>, String> {
        let project = self.project(&new.project).ok_or("Ese proyecto ya no existe.")?;
        let settings = self.settings();
        let profile = self.profiles().into_iter().find(|profile| profile.id == new.profile).ok_or("Ese asistente no está configurado en este servidor.")?;
        if let Some((id, _)) = &new.conversation {
            // Dos chats sobre la misma conversación se pisarían.
            let open = self.all().into_iter().find(|chat| { let tab = chat.tab(); tab.launch.profile_id.as_deref() == Some(&*profile.id) && tab.conversation_id.as_deref() == Some(id) });
            if let Some(chat) = open { return Ok(chat); }
        }
        let title = self.next_title(&project.id, &profile);
        let mut tab = Tab::new(self.new_session_id(), &project.id, &profile, &settings, title, self.backend.now());
        if let Some((id, title)) = new.conversation {
            tab.conversation_id = Some(id);
            tab.title = if title.trim().is_empty() { "Conversación".into() } else { title };
        }
        tab.model = normalize_model_choice(new.model.as_deref());
        tab.effort = normalize_effort_choice(new.effort.as_deref());
        tab.fast = new.fast;
        tab.mode = new.mode;
        let chat = self.start(tab).ok_or("Este servidor todavía no puede abrir chats de ese asistente.")?;
        self.opened(&chat);
        Ok(chat)
    }

    /// La persona acaba de abrirlo: arranca, y su proyecto es el último que usó.
    fn opened(&self, chat: &Chat) {
        let (project, now) = (chat.tab().project_id, self.backend.now());
        if let Some(project) = self.lock().config.projects.iter_mut().find(|item| item.id == project) { project.last_opened_at = Some(now); }
        chat.session().clone().show();
        self.changed(None);
    }

    /// Pone otro chat en el sitio de uno, que se cierra.
    fn swap(self: &Arc<Self>, chat: &Arc<Chat>, tab: Tab) -> Option<Arc<Chat>> {
        let next = self.create(tab)?;
        {
            let mut inner = self.lock();
            let Some(place) = inner.open.iter_mut().find(|entry| entry.chat().is_some_and(|other| Arc::ptr_eq(other, chat))) else { drop(inner); next.close(); return None };
            *place = Entry::Chat(next.clone());
        }
        chat.close();
        Some(next)
    }

    /// El nombre de un chat recién abierto: el de su cuenta, numerado si ya hay otros.
    fn next_title(&self, project: &str, profile: &LauncherProfile) -> String {
        let same_kind = self.all().iter().filter(|chat| { let tab = chat.tab(); tab.project_id == project && tab.launch.profile_id.as_deref() == Some(&*profile.id) }).count();
        if same_kind == 0 { profile.name.clone() } else { format!("{} {}", profile.name, same_kind + 1) }
    }

    /// Crea la sesión de un chat y empieza a vigilarlo, sin arrancar su asistente.
    fn start(self: &Arc<Self>, tab: Tab) -> Option<Arc<Chat>> {
        let chat = self.create(tab)?;
        self.lock().open.push(Entry::Chat(chat.clone()));
        Some(chat)
    }

    fn create(self: &Arc<Self>, tab: Tab) -> Option<Arc<Chat>> {
        let project = self.project(&tab.project_id)?;
        let options = {
            let inner = self.lock();
            tab.options(&project.path, &inner.config.settings, &inner.config.ui)
        };
        let (events, received) = mpsc::unbounded_channel();
        let session = match tab.group() {
            Some((field, saved)) => (self.assistants.group)(GroupContext {
                launcher: self.launcher.clone(),
                open_session: self.assistants.session.clone(),
                options,
                project_id: project.id.clone(),
                project_name: project.name.clone(),
                title: tab.title.clone(),
                events,
            }, field, saved)?,
            None => (self.assistants.session)(&self.launcher, tab.provider, options, events)?,
        };
        Some(Chat::open(self, tab, &project.path, session, received))
    }

    /// Una terminal en la carpeta del proyecto, sin proceso todavía. Devuelve su id.
    pub fn open_terminal(&self, project: &str) -> Result<String, String> {
        self.project(project).ok_or("Ese proyecto ya no existe.")?;
        let id = self.new_session_id();
        {
            let mut inner = self.lock();
            let others = inner.open.iter().filter(|entry| matches!(entry, Entry::Terminal(tab) if tab.project_id == project)).count();
            let title = if others == 0 { "shell".into() } else { format!("shell {}", others + 1) };
            let tab = tab::terminal(id.clone(), project, title, &inner.config.settings);
            inner.open.push(Entry::Terminal(tab));
        }
        self.changed(None);
        Ok(id)
    }

    pub fn terminal(&self, id: &str) -> Option<PersistedTab> {
        self.lock().open.iter().find_map(|entry| match entry { Entry::Terminal(tab) if entry.id() == id => Some(tab.clone()), _ => None })
    }

    pub fn rename_terminal(&self, id: &str, title: &str) -> Result<(), String> {
        let title = title.trim();
        if title.is_empty() { return Err("Escribe un nombre para la terminal.".into()); }
        let mut inner = self.lock();
        let tab = inner.open.iter_mut().find_map(|entry| match entry { Entry::Terminal(tab) if tab.id.as_deref() == Some(id) => Some(tab), _ => None });
        tab.ok_or("Esa terminal ya no está abierta.")?.subtitle = title.into();
        drop(inner);
        self.changed(None);
        Ok(())
    }

    /// Cambió algo que se ve de una terminal y no se guarda: su título o que terminó.
    pub fn touched(&self) { self.changes.send_modify(|version| *version += 1); }

    /// Cierra el chat y su asistente, o quita la terminal. La conversación se puede volver a abrir.
    pub async fn close(&self, id: &str) -> Result<(), String> {
        let entry = {
            let mut inner = self.lock();
            let index = inner.open.iter().position(|entry| entry.id() == id).ok_or("Ese chat ya no está abierto.")?;
            let entry = inner.open.remove(index);
            if let Some(away) = inner.away.as_mut().filter(|_| !self.attended() && entry.chat().is_some()) { away.closed.push(id.into()); }
            entry
        };
        let Entry::Chat(chat) = entry else { self.changed(None); return Ok(()) };
        chat.close();
        self.changed(None);
        // Pierde el acceso al navegador, si lo tenía.
        let _ = self.backend.call("browser_bridge_end_session", json!({ "session": id })).await;
        Ok(())
    }

    /// Cuántos chats están trabajando o esperando una respuesta.
    pub fn working(&self) -> usize { self.busy().len() }

    /// Los que trabajan o esperan una respuesta.
    pub fn busy(&self) -> Vec<String> { self.all().iter().map(|chat| chat.tab()).filter(|tab| tab.activity != AgentActivity::Idle).map(|tab| tab.id).collect() }

    fn notify(&self, chat: &Chat, notice: ChatNotice) {
        let tab = chat.tab();
        let project = self.project(&tab.project_id).map(|project| project.name).unwrap_or_default();
        let _ = self.announcements.send(Announcement { chat: tab.id, title: tab.title, project, notice });
    }

    /// Guarda y cierra todos los asistentes. Los chats siguen en la lista para el próximo arranque.
    pub async fn shutdown(&self) -> Result<(), String> {
        self.lock().unsaved = true;
        let saved = self.save().await;
        let open = { let mut inner = self.lock(); inner.closed = true; std::mem::take(&mut inner.open) };
        for chat in open.iter().filter_map(Entry::chat) { chat.close(); }
        saved
    }

    /// Lo que avisa `trex-core`: los móviles entran, miran un chat o piden algo.
    pub fn event(self: &Arc<Self>, name: &str, payload: Value) {
        if name == "browser-bridge://status" { let chats = self.clone(); tokio::spawn(async move { chats.launcher().refresh_chrome().await }); return; }
        if name == "images-changed" {
            if let Some(chat) = payload.as_str().and_then(|id| self.get(id)) { tokio::spawn(async move { chat.images_changed().await }); }
            return;
        }
        self.phone_event(name, payload)
    }
}

/// Deja la configuración como la usa el motor: perfiles que se pueden abrir y sin General, que no se guarda.
fn normalize(config: &mut Config) {
    normalize_settings(&mut config.settings);
    config.projects.retain(|project| !is_general(&project.id));
}

fn normalize_settings(settings: &mut Settings) {
    settings.profiles = normalize_profiles(&json!(settings.profiles), settings);
    if !settings.profiles.iter().any(|profile| profile.id == settings.default_profile_id) { settings.default_profile_id = settings.profiles[0].id.clone(); }
}

/// La configuración guardada. Un servidor tiene que volver solo tras un corte de luz: si el archivo se
/// dañó, usa la copia del último arranque bueno. El dañado se conserva aparte y se avisa.
async fn read_config(backend: &dyn Backend) -> Result<(Config, Option<String>), String> {
    let (stored, warning) = match backend.call("load_config", json!({})).await {
        Ok(stored) => (stored, None),
        Err(Failure(failure)) if failure["kind"] == "corrupt" => {
            let reason = failure["message"].as_str().unwrap_or("La configuración está dañada");
            match backend.call("restore_config_backup", json!({})).await {
                Ok(previous) => (previous, Some(format!("{reason}. Se usa la copia del último arranque correcto."))),
                Err(_) => (json!({}), Some(format!("{reason}. No hay una copia anterior: se empieza sin proyectos ni chats."))),
            }
        }
        Err(error) => return Err(error.to_string()),
    };
    let config = serde_json::from_value(stored).map_err(|error| format!("La configuración no se entiende: {error}"))?;
    Ok((config, warning))
}

/// Un perfil de Codex con argumentos de la terminal solo funciona allí.
fn opens_as_chat(profile: &LauncherProfile) -> bool {
    #[cfg(feature = "codex")]
    if profile.provider == Provider::Codex { return crate::codex::codex_chat_supported(Some(&profile.args)); }
    // El modelo y lo demás se eligen dentro del chat.
    profile.provider != Provider::Antigravity || profile.args.trim().is_empty()
}

/// Cuatro letras de un UUID: bastan para no repetir un id creado en el mismo milisegundo.
fn short_id(uuid: &str) -> String { uuid.chars().filter(char::is_ascii_alphanumeric).take(4).collect() }

fn folder_name(path: &str) -> String {
    path.split(['/', '\\']).rfind(|part| !part.is_empty()).unwrap_or(path).to_string()
}

fn expand_home(path: &str) -> String {
    let Some(rest) = path.strip_prefix('~') else { return path.into() };
    if !rest.is_empty() && !rest.starts_with(['/', '\\']) { return path.into(); }
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    if home.is_empty() { path.into() } else { format!("{home}{rest}") }
}

/// La misma carpeta escrita de otra forma. Solo Windows y macOS ignoran las mayúsculas.
fn same_folder(a: &str, b: &str) -> bool {
    let clean = |path: &str| {
        let path = Path::new(path).components().collect::<std::path::PathBuf>().to_string_lossy().into_owned();
        if cfg!(any(windows, target_os = "macos")) { path.to_lowercase() } else { path }
    };
    clean(a) == clean(b)
}
