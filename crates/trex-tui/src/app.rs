//! El estado de la interfaz y cómo cambia. Aquí ni se pinta ni se habla con nadie: entra un [`Event`]
//! y sale una lista de [`Effect`], así que se puede probar entera sin terminal ni servidor.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use trex_protocol::client::Error;
use trex_protocol::{
    Assistant, LogLine, Network, PairingCode, ProjectSummary, RemoteSettings, RemoteStatus, ServerStatus, SessionStatus, SessionSummary, Topic,
};

use crate::field::Field;
use crate::look::Look;
use crate::text::{clean, count};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab { Status, Remote, Pair, Devices, Projects, Chats, Assistants, Log }

impl Tab {
    pub const ALL: [Self; 8] = [Self::Status, Self::Remote, Self::Pair, Self::Devices, Self::Projects, Self::Chats, Self::Assistants, Self::Log];

    pub fn title(self) -> &'static str {
        match self {
            Self::Status => "Estado",
            Self::Remote => "Conexiones",
            Self::Pair => "Vincular",
            Self::Devices => "Dispositivos",
            Self::Projects => "Proyectos",
            Self::Chats => "Chats",
            Self::Assistants => "Asistentes",
            Self::Log => "Registro",
        }
    }

    /// Lo que enseña. El estado general va siempre: sale en la cabecera.
    fn needs(self) -> [What; 2] {
        [What::Status, match self {
            Self::Status | Self::Remote | Self::Pair | Self::Devices => What::Remote,
            Self::Projects => What::Projects,
            Self::Chats => What::Chats,
            Self::Assistants => What::Assistants,
            Self::Log => What::Log,
        }]
    }

    fn step(self, by: usize) -> Self { Self::ALL[(self as usize + by) % Self::ALL.len()] }
}

/// Lo que se le pregunta al servidor para enseñarlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What { Status, Remote, Projects, Chats, Assistants, Log }

#[derive(Debug, Clone)]
pub enum Loaded {
    Status(ServerStatus),
    Remote(RemoteStatus),
    Projects(Vec<ProjectSummary>),
    Chats(Vec<SessionSummary>),
    Assistants(Vec<Assistant>),
    Log(Vec<LogLine>),
}

/// Lo último que contestó el servidor. `None`: todavía nada.
#[derive(Debug, Default)]
pub struct Data {
    pub status: Option<ServerStatus>,
    pub remote: Option<RemoteStatus>,
    pub projects: Option<Vec<ProjectSummary>>,
    pub chats: Option<Vec<SessionSummary>>,
    pub assistants: Option<Vec<Assistant>>,
    pub log: Option<Vec<LogLine>>,
}

/// Lo que cambia algo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Configure(RemoteSettings),
    StartPairing,
    CancelPairing,
    Revoke { id: String, name: String },
    AddProject { path: String },
    RemoveProject { id: String, name: String, path: String },
    StartServer,
    InstallServer,
}

#[derive(Debug, Clone)]
pub enum Outcome {
    Done,
    Remote(RemoteStatus),
    Code(PairingCode),
    Project(ProjectSummary),
    /// Lleva lo que la persona deba saber, si hay algo.
    Installed(Vec<String>),
}

#[derive(Debug)]
pub enum Event {
    Key(KeyEvent),
    /// Pasa el tiempo o cambia el tamaño: basta con volver a pintar.
    Tick,
    Online,
    /// No hay conexión; se repite en cada intento. `installed`: el servidor arranca solo.
    Offline { error: Error, installed: bool },
    /// Un aviso del servidor.
    Changed(Topic),
    Loaded(What, Result<Loaded, Error>),
    Done(Action, Result<Outcome, String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Load(What),
    Do(Action),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Online,
    /// Se acaba de cortar: lo normal es que vuelva enseguida, así que se deja en pantalla lo que había.
    Lost { since: u64 },
    /// No hay servidor. `before`: lo hubo mientras se miraba.
    Absent { installed: bool, before: bool, reason: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone { Good, Warn, Bad }

/// Lo que se cuenta en la penúltima línea.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note { pub tone: Tone, pub text: String, until: u64 }

/// Una pregunta que ocupa la pantalla hasta que se contesta.
#[derive(Debug)]
pub enum Page { Choice(Choice), Ask(Ask) }

#[derive(Debug)]
pub struct Choice { pub title: String, pub text: Vec<String>, pub options: Vec<Choose>, pub at: usize }

/// Una opción. Sin acción, solo se cierra la pregunta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choose { pub label: &'static str, pub hint: &'static str, pub action: Option<Action> }

#[derive(Debug)]
pub struct Ask { pub about: About, pub field: Field, pub error: Option<String> }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About { Port, Project }

/// Las filas de Conexiones en las que se puede parar el cursor.
#[derive(Debug, Clone, Copy)]
pub enum RemoteRow<'a> {
    Network(&'a Network),
    /// La elegida, que ahora no está conectada.
    Missing(&'a str),
    Port,
    Https,
    Switch,
}

const POLL: u64 = 5_000;
/// Lo que se espera a que vuelva antes de darlo por parado: systemd tarda cinco segundos en levantarlo.
const PATIENCE: u64 = 8_000;
/// Filas que se saltan con AvPág y RePág.
const LEAP: usize = 10;

pub struct App {
    pub tab: Tab,
    pub link: Link,
    pub look: Look,
    /// La hora la pone quien lleva la interfaz; aquí no se mira ningún reloj.
    pub now: u64,
    pub offset: i64,
    pub data: Data,
    pub code: Option<PairingCode>,
    pub page: Option<Page>,
    pub note: Option<Note>,
    /// Lo que se está haciendo.
    pub busy: Option<&'static str>,
    cursors: [usize; Tab::ALL.len()],
    start: usize,
    asked: Vec<What>,
    /// Cambió mientras se preguntaba: al recibir la respuesta hay que volver a preguntar.
    again: Vec<What>,
    polled: u64,
}

impl App {
    pub fn new(look: Look, now: u64, offset: i64) -> Self {
        Self {
            tab: Tab::Status, link: Link::Connecting, look, now, offset, data: Data::default(), code: None, page: None, note: None, busy: None,
            cursors: [0; Tab::ALL.len()], start: 0, asked: Vec::new(), again: Vec::new(), polled: 0,
        }
    }

    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Key(key) => self.key(key),
            Event::Tick => self.tick(),
            Event::Online => self.online(),
            Event::Offline { error, installed } => { self.offline(&error, installed); Vec::new() }
            Event::Changed(topic) => self.changed(topic),
            Event::Loaded(what, result) => self.loaded(what, result),
            Event::Done(action, result) => self.done(action, result),
        }
    }

    /// Hay algo moviéndose en pantalla.
    pub fn animated(&self) -> bool {
        let working = || self.data.status.as_ref().is_some_and(|status| status.sessions.working > 0);
        self.busy.is_some() || matches!(self.link, Link::Connecting | Link::Lost { .. })
            || self.link == Link::Online && matches!(self.tab, Tab::Status | Tab::Chats) && working()
    }

    pub fn cursor(&self) -> usize { self.cursors[self.tab as usize] }

    /// El cursor de la pantalla en la que no hay servidor.
    pub fn start(&self) -> usize { self.start }

    pub fn can_move(&self) -> bool { self.rows(self.tab) > 1 }

    /// Lo que hace Intro donde está el cursor, para contarlo abajo.
    pub fn on_enter(&self) -> Option<&'static str> {
        let remote = self.data.remote.as_ref();
        Some(match self.tab {
            Tab::Status | Tab::Chats | Tab::Log => return None,
            Tab::Assistants => "volver a mirar",
            Tab::Remote => match (remote_rows(remote?).get(self.cursor())?, &remote?.settings) {
                (RemoteRow::Network(network), settings) if network.address != settings.address => "usar esta red",
                (RemoteRow::Network(_) | RemoteRow::Missing(_), _) => return None,
                (RemoteRow::Port, _) => "cambiarlo",
                (RemoteRow::Https, settings) => if settings.tailscale_serve { "dejar de publicar" } else { "publicar" },
                (RemoteRow::Switch, settings) => if settings.enabled { "apagar" } else { "activar" },
            },
            Tab::Pair => match (remote?.running, &self.code) {
                (false, _) => "ir a Conexiones",
                (true, None) => "crear un código",
                (true, Some(_)) => "crear otro",
            },
            Tab::Devices => if self.cursor() < remote?.devices.len() { "desvincular" } else { "vincular" },
            Tab::Projects => if self.cursor() < self.data.projects.as_ref()?.len() { "quitar de la lista" } else { "añadir" },
        })
    }

    fn say(&mut self, tone: Tone, text: impl Into<String>) {
        let lasts = match tone { Tone::Good => 6_000, Tone::Warn => 10_000, Tone::Bad => 20_000 };
        self.note = Some(Note { tone, text: text.into(), until: self.now + lasts });
    }

    // --- El servidor -------------------------------------------------------------------------

    fn online(&mut self) -> Vec<Effect> {
        if matches!(self.link, Link::Lost { .. }) { self.say(Tone::Good, "El servidor ha vuelto."); }
        self.link = Link::Online;
        self.busy = None;
        self.refresh()
    }

    fn offline(&mut self, error: &Error, installed: bool) {
        self.asked.clear();
        self.again.clear();
        // El código era de aquel servidor.
        self.code = None;
        let since = match self.link { Link::Online => self.now, Link::Lost { since } => since, _ => 0 };
        let before = matches!(self.link, Link::Online | Link::Lost { .. } | Link::Absent { before: true, .. });
        self.link = if since > 0 && self.now < since + PATIENCE && !matches!(error, Error::Version(_)) {
            Link::Lost { since }
        } else {
            if since > 0 { self.page = None; }
            let reason = match error {
                Error::NotRunning | Error::Closed => None,
                Error::Version(_) => Some(format!("{error} Páralo con «trex-server stop» y vuelve a arrancarlo.")),
                _ => Some(error.to_string()),
            };
            Link::Absent { installed, before, reason }
        };
    }

    fn load(&mut self, what: What) -> Option<Effect> {
        if self.link != Link::Online { return None; }
        let list = if self.asked.contains(&what) { &mut self.again } else { &mut self.asked };
        let first = !list.contains(&what);
        if first { list.push(what); }
        (first && !self.again.contains(&what)).then_some(Effect::Load(what))
    }

    /// Todo lo de esta pestaña otra vez.
    fn refresh(&mut self) -> Vec<Effect> {
        self.polled = self.now;
        self.tab.needs().into_iter().filter_map(|what| self.load(what)).collect()
    }

    fn changed(&mut self, topic: Topic) -> Vec<Effect> {
        let changed: &[What] = match topic {
            Topic::Status => &[What::Status],
            Topic::Remote => &[What::Remote],
            Topic::Sessions => &[What::Status, What::Chats],
            Topic::Projects => &[What::Projects],
            Topic::Log => &[What::Log],
        };
        let needs = self.tab.needs();
        changed.iter().filter(|what| needs.contains(what)).filter_map(|what| self.load(*what)).collect()
    }

    fn tick(&mut self) -> Vec<Effect> {
        if self.note.as_ref().is_some_and(|note| note.until <= self.now) { self.note = None; }
        if self.code.as_ref().is_some_and(|code| code.expires_at <= self.now) {
            self.code = None;
            self.say(Tone::Warn, "El código ha caducado. Pide otro con Intro.");
        }
        if self.now < self.polled + POLL { return Vec::new(); }
        self.polled = self.now;
        // La memoria y las redes cambian sin que nadie avise.
        let what = [Some(What::Status), matches!(self.tab, Tab::Status | Tab::Remote).then_some(What::Remote)];
        what.into_iter().flatten().filter_map(|what| self.load(what)).collect()
    }

    fn loaded(&mut self, what: What, result: Result<Loaded, Error>) -> Vec<Effect> {
        self.asked.retain(|asked| *asked != what);
        match result {
            Ok(Loaded::Status(status)) => self.data.status = Some(status),
            Ok(Loaded::Remote(remote)) => self.set_remote(remote),
            Ok(Loaded::Projects(new)) => {
                self.move_cursor(Tab::Projects, |at, old| follow(at, old.projects.as_deref(), &new, |a, b| a.id == b.id).unwrap_or(new.len()));
                self.data.projects = Some(new);
            }
            Ok(Loaded::Chats(mut new)) => {
                // Primero lo que te espera; dentro de cada grupo, lo más reciente.
                new.sort_by_key(|chat| (rank(chat.status), std::cmp::Reverse(chat.updated_at)));
                self.move_cursor(Tab::Chats, |at, old| follow(at, old.chats.as_deref(), &new, |a, b| a.id == b.id).unwrap_or(0));
                self.data.chats = Some(new);
            }
            Ok(Loaded::Assistants(new)) => self.data.assistants = Some(new),
            Ok(Loaded::Log(new)) => {
                let last = new.len().saturating_sub(1);
                self.move_cursor(Tab::Log, |at, old| {
                    // En la última línea se sigue al registro; en otra, esa línea se queda quieta.
                    let at_end = old.log.as_ref().is_none_or(|old| at + 1 >= old.len());
                    if at_end { last } else { follow(at, old.log.as_deref(), &new, |a, b| a.at == b.at && a.text == b.text).unwrap_or(last) }
                });
                self.data.log = Some(new);
            }
            // De los cortes ya avisa la conexión.
            Err(Error::Closed) => {}
            Err(error) => self.say(Tone::Bad, error.to_string()),
        }
        let again = self.again.iter().position(|again| *again == what).map(|at| self.again.remove(at));
        again.and_then(|what| self.load(what)).into_iter().collect()
    }

    fn set_remote(&mut self, new: RemoteStatus) {
        let known = self.data.remote.as_ref().map(|old| old.devices.as_slice());
        // El código solo sirve una vez: un dispositivo que antes no estaba es quien lo ha usado.
        if let (Some(_), Some(known)) = (&self.code, known) {
            if let Some(device) = new.devices.iter().find(|device| known.iter().all(|old| old.id != device.id)) {
                self.code = None;
                self.say(Tone::Good, format!("Vinculado: {}. Ya puede entrar.", clean(&device.name)));
            }
        }
        self.move_cursor(Tab::Devices, |at, old| {
            follow(at, old.remote.as_ref().map(|old| old.devices.as_slice()), &new.devices, |a, b| a.id == b.id).unwrap_or(new.devices.len())
        });
        // La primera vez, el cursor va a la red en uso; si no hay, a la primera.
        if self.data.remote.is_none() {
            let used = new.networks.iter().position(|network| network.address == new.settings.address);
            self.cursors[Tab::Remote as usize] = used.unwrap_or(0);
        }
        self.data.remote = Some(new);
        let rows = self.rows(Tab::Remote);
        let cursor = &mut self.cursors[Tab::Remote as usize];
        *cursor = (*cursor).min(rows.saturating_sub(1));
    }

    fn move_cursor(&mut self, tab: Tab, to: impl FnOnce(usize, &Data) -> usize) { self.cursors[tab as usize] = to(self.cursors[tab as usize], &self.data); }

    fn done(&mut self, action: Action, result: Result<Outcome, String>) -> Vec<Effect> {
        self.busy = None;
        let outcome = match result {
            Ok(outcome) => outcome,
            // Quien escribía algo lo tiene delante para corregirlo.
            Err(error) => {
                match &mut self.page { Some(Page::Ask(ask)) => ask.error = Some(error), _ => self.say(Tone::Bad, error) }
                return Vec::new();
            }
        };
        if matches!(self.page, Some(Page::Ask(_))) { self.page = None; }
        match (action, outcome) {
            (Action::Configure(settings), Outcome::Remote(remote)) => {
                let before = self.data.remote.as_ref().is_some_and(|remote| remote.settings.enabled);
                self.set_remote(remote);
                match (before, settings.enabled) {
                    (false, true) => self.say(Tone::Good, "Conexiones activadas. Ahora puedes vincular tu móvil."),
                    (true, false) => self.say(Tone::Good, "Conexiones apagadas. Tus móviles siguen vinculados."),
                    _ => self.say(Tone::Good, "Guardado."),
                }
            }
            (Action::StartPairing, Outcome::Code(code)) => self.code = Some(code),
            (Action::Revoke { name, .. }, _) => self.say(Tone::Good, format!("Desvinculado: {}.", clean(&name))),
            (Action::AddProject { .. }, Outcome::Project(project)) => {
                self.cursors[Tab::Projects as usize] = usize::MAX;
                self.say(Tone::Good, format!("Añadido: {}.", clean(&project.name)));
            }
            (Action::RemoveProject { name, .. }, _) => self.say(Tone::Good, format!("«{}» ya no está en la lista. Su carpeta sigue en su sitio.", clean(&name))),
            (Action::StartServer, _) => self.link = Link::Connecting,
            (Action::InstallServer, Outcome::Installed(text)) if !text.is_empty() => {
                self.link = Link::Connecting;
                let options = vec![Choose { label: "Entendido", hint: "", action: None }];
                self.page = Some(Page::Choice(Choice { title: "El servicio está instalado".into(), text, options, at: 0 }));
            }
            (Action::InstallServer, _) => {
                self.link = Link::Connecting;
                self.say(Tone::Good, "Instalado. Desde ahora arranca solo.");
            }
            _ => {}
        }
        self.refresh()
    }

    // --- El teclado ----------------------------------------------------------------------------

    fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) { return self.quit(); }
        self.note = None;
        if self.page.is_some() { return self.page_key(key); }
        if matches!(self.link, Link::Absent { .. }) { return self.start_key(key); }
        let last = self.rows(self.tab).saturating_sub(1);
        let cursor = &mut self.cursors[self.tab as usize];
        match key.code {
            KeyCode::Tab | KeyCode::Right => return self.open(self.tab.step(1)),
            KeyCode::BackTab | KeyCode::Left => return self.open(self.tab.step(Tab::ALL.len() - 1)),
            KeyCode::Char(digit @ '1'..='8') => return self.open(Tab::ALL[digit as usize - '1' as usize]),
            KeyCode::Up => *cursor = cursor.saturating_sub(1),
            KeyCode::Down => *cursor = (*cursor + 1).min(last),
            KeyCode::PageUp => *cursor = cursor.saturating_sub(LEAP),
            KeyCode::PageDown => *cursor = (*cursor + LEAP).min(last),
            KeyCode::Home => *cursor = 0,
            KeyCode::End => *cursor = last,
            KeyCode::Enter => return self.enter(),
            KeyCode::Esc if self.tab == Tab::Pair && self.code.is_some() => {
                self.code = None;
                self.say(Tone::Good, "Ese código ya no vale.");
                return vec![Effect::Do(Action::CancelPairing)];
            }
            KeyCode::Esc | KeyCode::Char('q') => return self.quit(),
            _ => {}
        }
        Vec::new()
    }

    /// Salir solo cierra la pantalla. Un código a medias se anula: ya no lo ve nadie.
    fn quit(&mut self) -> Vec<Effect> {
        let pending = self.code.take().map(|_| Effect::Do(Action::CancelPairing));
        pending.into_iter().chain([Effect::Quit]).collect()
    }

    fn open(&mut self, tab: Tab) -> Vec<Effect> {
        self.tab = tab;
        self.refresh()
    }

    fn act(&mut self, action: Action) -> Vec<Effect> {
        if self.busy.is_some() { return Vec::new(); }
        self.busy = Some(match &action {
            Action::Configure(settings) => match self.data.remote.as_ref().is_some_and(|remote| remote.settings.enabled) {
                false if settings.enabled => "Activando las conexiones",
                true if !settings.enabled => "Apagando las conexiones",
                _ => "Guardando",
            },
            Action::StartPairing => "Creando el código",
            Action::CancelPairing => "Anulando el código",
            Action::Revoke { .. } => "Desvinculando",
            Action::AddProject { .. } => "Añadiendo el proyecto",
            Action::RemoveProject { .. } => "Quitando el proyecto",
            Action::StartServer => "Arrancando el servidor",
            Action::InstallServer => "Instalando el servicio",
        });
        vec![Effect::Do(action)]
    }

    /// Cuántas filas tiene el cursor en esa pestaña.
    fn rows(&self, tab: Tab) -> usize {
        let len = |list: Option<usize>, extra: usize| list.map_or(0, |len| len + extra);
        match tab {
            Tab::Status | Tab::Pair | Tab::Assistants => 0,
            Tab::Remote => self.data.remote.as_ref().map_or(0, |remote| remote_rows(remote).len()),
            // La última fila es la de añadir.
            Tab::Devices => len(self.data.remote.as_ref().map(|remote| remote.devices.len()), 1),
            Tab::Projects => len(self.data.projects.as_ref().map(Vec::len), 1),
            Tab::Chats => len(self.data.chats.as_ref().map(Vec::len), 0),
            Tab::Log => len(self.data.log.as_ref().map(Vec::len), 0),
        }
    }

    fn enter(&mut self) -> Vec<Effect> {
        if self.link != Link::Online {
            self.say(Tone::Warn, "Ahora no hay conexión con el servidor. Espera a que vuelva.");
            return Vec::new();
        }
        let cursor = self.cursor();
        match self.tab {
            Tab::Status | Tab::Chats | Tab::Log => Vec::new(),
            Tab::Assistants => self.load(What::Assistants).into_iter().collect(),
            Tab::Remote => self.enter_remote(cursor),
            Tab::Pair => match &self.data.remote {
                None => Vec::new(),
                Some(remote) if remote.running => self.act(Action::StartPairing),
                Some(_) => self.open(Tab::Remote),
            },
            Tab::Devices => match self.data.remote.as_ref().map(|remote| remote.devices.get(cursor)) {
                None => Vec::new(),
                Some(None) => self.open(Tab::Pair),
                Some(Some(device)) => {
                    let name = clean(&device.name);
                    self.page = Some(Page::Choice(Choice {
                        title: format!("¿Desvincular «{name}»?"),
                        text: vec![
                            "No podrá volver a entrar hasta que lo vincules con un código nuevo.".into(),
                            "No se borra nada: tus chats y proyectos siguen aquí, y la app, en el móvil.".into(),
                        ],
                        options: vec![keep(), Choose { label: "Desvincularlo", hint: "", action: Some(Action::Revoke { id: device.id.clone(), name }) }],
                        at: 0,
                    }));
                    Vec::new()
                }
            },
            Tab::Projects => {
                self.page = match self.data.projects.as_ref().map(|projects| projects.get(cursor)) {
                    None => None,
                    Some(None) => Some(Page::Ask(Ask { about: About::Project, field: Field::new("~/"), error: None })),
                    Some(Some(project)) => Some(Page::Choice(remove_project(project))),
                };
                Vec::new()
            }
        }
    }

    fn enter_remote(&mut self, cursor: usize) -> Vec<Effect> {
        let Some(remote) = &self.data.remote else { return Vec::new() };
        let mut settings = remote.settings.clone();
        match remote_rows(remote).get(cursor) {
            Some(RemoteRow::Network(network)) if network.address != settings.address => settings.address.clone_from(&network.address),
            Some(RemoteRow::Https) => settings.tailscale_serve = !settings.tailscale_serve,
            Some(RemoteRow::Port) => {
                self.page = Some(Page::Ask(Ask { about: About::Port, field: Field::new(&settings.port.to_string()), error: None }));
                return Vec::new();
            }
            Some(RemoteRow::Switch) => {
                settings.enabled = !settings.enabled;
                if settings.enabled && settings.address.is_empty() {
                    // Igual que en el escritorio: se propone la VPN, nunca una red que nadie ha elegido.
                    let vpn = ["wireguard", "tailscale"].iter().find_map(|kind| remote.networks.iter().find(|network| network.kind == *kind));
                    let Some(vpn) = vpn else {
                        self.say(Tone::Warn, "Elige primero por qué red entran.");
                        return Vec::new();
                    };
                    settings.address.clone_from(&vpn.address);
                }
            }
            _ => return Vec::new(),
        }
        self.act(Action::Configure(settings))
    }

    fn page_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        if key.code == KeyCode::Esc { self.page = None; return Vec::new(); }
        match &mut self.page {
            Some(Page::Choice(choice)) => match key.code {
                KeyCode::Up | KeyCode::BackTab => choice.at = choice.at.saturating_sub(1),
                KeyCode::Down | KeyCode::Tab => choice.at = (choice.at + 1).min(choice.options.len() - 1),
                KeyCode::Enter => {
                    let action = choice.options[choice.at].action.take();
                    self.page = None;
                    return action.map_or_else(Vec::new, |action| self.act(action));
                }
                _ => {}
            },
            Some(Page::Ask(ask)) if key.code == KeyCode::Enter => match (ask.about, ask.field.text().trim()) {
                (About::Project, path) if path.is_empty() => ask.error = Some("Escribe la ruta de una carpeta.".into()),
                (About::Project, path) => {
                    let action = Action::AddProject { path: path.into() };
                    return self.act(action);
                }
                (About::Port, port) => {
                    let port = port.parse().unwrap_or(0);
                    let settings = self.data.remote.as_ref().map(|remote| RemoteSettings { port, ..remote.settings.clone() }).unwrap_or_default();
                    match settings.check() {
                        Err(error) => ask.error = Some(error),
                        Ok(()) => return self.act(Action::Configure(settings)),
                    }
                }
            },
            Some(Page::Ask(ask)) => {
                ask.error = None;
                ask.field.key(key, if ask.about == About::Port { |letter: char| letter.is_ascii_digit() } else { |letter: char| !letter.is_control() });
            }
            None => {}
        }
        Vec::new()
    }

    fn start_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let options = start_options(&self.link);
        match key.code {
            KeyCode::Up | KeyCode::BackTab => self.start = self.start.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => self.start = (self.start + 1).min(options.len() - 1),
            KeyCode::Enter => match options.into_iter().nth(self.start).and_then(|option| option.action) {
                Some(action) => return self.act(action),
                None => return self.quit(),
            },
            KeyCode::Esc | KeyCode::Char('q') => return self.quit(),
            _ => {}
        }
        Vec::new()
    }
}

/// Qué se puede hacer cuando no hay servidor. La última opción es salir.
pub fn start_options(link: &Link) -> Vec<Choose> {
    let leave = Choose { label: "Salir", hint: "", action: None };
    match link {
        // Hay uno, aunque no se le entienda: arrancar otro no arregla nada.
        Link::Absent { reason: Some(_), .. } => return vec![leave],
        Link::Absent { installed: true, .. } => return vec![Choose { label: "Arrancarlo", hint: "", action: Some(Action::StartServer) }, leave],
        _ => {}
    }
    vec![
        Choose { label: "Arrancarlo ahora", hint: "Sigue en marcha al cerrar esta pantalla, hasta que apagues el equipo.", action: Some(Action::StartServer) },
        Choose { label: "Instalarlo como servicio", hint: "Se pone en marcha ahora y, desde hoy, arranca solo.", action: Some(Action::InstallServer) },
        leave,
    ]
}

pub fn remote_rows(remote: &RemoteStatus) -> Vec<RemoteRow<'_>> {
    let address = &remote.settings.address;
    let missing = !address.is_empty() && remote.networks.iter().all(|network| network.address != *address);
    let tailscale = remote.settings.tailscale_serve || remote.networks.iter().any(|network| network.kind == "tailscale");
    let mut rows: Vec<_> = remote.networks.iter().map(RemoteRow::Network).collect();
    if missing { rows.push(RemoteRow::Missing(address)); }
    rows.push(RemoteRow::Port);
    if tailscale { rows.push(RemoteRow::Https); }
    rows.push(RemoteRow::Switch);
    rows
}

fn remove_project(project: &ProjectSummary) -> Choice {
    let (name, path) = (clean(&project.name), clean(&project.path));
    let mut text = vec![
        "Deja de salir en Trex y en los móviles vinculados.".into(),
        format!("No se borra nada: la carpeta {path} y sus conversaciones se quedan como están."),
    ];
    if project.sessions > 0 { text.push(format!("Ahora mismo tiene {}.", count(project.sessions as usize, "chat abierto", "chats abiertos"))); }
    let action = Action::RemoveProject { id: project.id.clone(), name: name.clone(), path };
    Choice { title: format!("¿Quitar «{name}» de la lista?"), text, options: vec![keep(), Choose { label: "Quitarlo", hint: "", action: Some(action) }], at: 0 }
}

/// La primera opción de una pregunta es siempre la que no cambia nada.
fn keep() -> Choose { Choose { label: "Dejarlo como está", hint: "", action: None } }

fn rank(status: SessionStatus) -> u8 {
    match status { SessionStatus::Needs => 0, SessionStatus::Working => 1, SessionStatus::Idle => 2, SessionStatus::Exited => 3 }
}

/// Dónde queda el cursor al llegar otra lista: en el mismo elemento o, si ya no está, en el mismo
/// sitio. `None` si no estaba en ninguno (la lista estaba vacía o era la fila de añadir).
fn follow<T>(at: usize, old: Option<&[T]>, new: &[T], same: impl Fn(&T, &T) -> bool) -> Option<usize> {
    let Some(old) = old else { return Some(0) };
    // Recién añadido: el último que antes no estaba.
    if at == usize::MAX { return new.iter().rposition(|item| old.iter().all(|known| !same(item, known))); }
    let item = old.get(at)?;
    Some(new.iter().position(|other| same(item, other)).unwrap_or(at.min(new.len().saturating_sub(1))))
}
