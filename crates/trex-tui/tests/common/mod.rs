//! Lo que comparten las pruebas: la interfaz con un servidor inventado que contesta al momento.
#![allow(dead_code)] // Cada archivo de pruebas usa una parte.
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::Terminal;
use trex_protocol::{LogLine, ProjectSummary, RemoteStatus, SessionSummary};
use trex_tui::app::{Action, App, Effect, Event, Loaded, Outcome, Tab, What};
use trex_tui::look::Look;
use trex_tui::{sample, view};

/// 30 de diciembre de 2026, 18:30:05 en Madrid.
pub const NOW: u64 = 1_798_651_805_000;
pub const OFFSET: i64 = 3600;

pub struct Desk {
    pub app: App,
    pub remote: RemoteStatus,
    pub projects: Vec<ProjectSummary>,
    pub chats: Vec<SessionSummary>,
    pub log: Vec<LogLine>,
    /// Lo que la interfaz ha pedido, en orden.
    pub loads: Vec<What>,
    pub done: Vec<Action>,
    /// Con esto se niega el servidor a todo.
    pub refusal: Option<&'static str>,
    pub closed: bool,
}

impl Desk {
    /// Recién abierta: todavía no se sabe si hay servidor.
    pub fn new(look: Look) -> Self {
        Self {
            app: App::new(look, NOW, OFFSET), remote: sample::remote(NOW), projects: sample::projects(), chats: sample::sessions(NOW), log: sample::log(NOW),
            loads: Vec::new(), done: Vec::new(), refusal: None, closed: false,
        }
    }

    /// Conectada y en esa pestaña.
    pub fn on(tab: Tab) -> Self { Self::new(Look::FULL).open(tab) }

    pub fn open(mut self, tab: Tab) -> Self {
        self.send(Event::Online);
        self.press(&[KeyCode::Char(char::from(b'1' + tab as u8))]);
        self
    }

    pub fn press(&mut self, keys: &[KeyCode]) { for key in keys { self.send(Event::Key(KeyEvent::from(*key))); } }

    pub fn write(&mut self, text: &str) { for letter in text.chars() { self.press(&[KeyCode::Char(letter)]); } }

    pub fn send(&mut self, event: Event) {
        for effect in self.app.handle(event) {
            let answer = match effect {
                Effect::Quit => { self.closed = true; continue; }
                Effect::Load(what) => { self.loads.push(what); Event::Loaded(what, Ok(self.look_up(what))) }
                Effect::Do(action) => {
                    self.done.push(action.clone());
                    let result = self.refusal.map_or_else(|| Ok(self.carry_out(&action)), |error| Err(error.into()));
                    Event::Done(action, result)
                }
            };
            self.send(answer);
        }
    }

    pub fn look_up(&self, what: What) -> Loaded {
        match what {
            What::Status => Loaded::Status(trex_protocol::ServerStatus { sessions: sample::counts(&self.chats), ..sample::status(NOW) }),
            What::Remote => Loaded::Remote(self.remote.clone()),
            What::Projects => Loaded::Projects(self.projects.clone()),
            What::Chats => Loaded::Chats(self.chats.clone()),
            What::Assistants => Loaded::Assistants(sample::assistants()),
            What::Log => Loaded::Log(self.log.clone()),
        }
    }

    fn carry_out(&mut self, action: &Action) -> Outcome {
        match action {
            Action::Configure(settings) => {
                self.remote = sample::configured(self.remote.clone(), settings.clone());
                Outcome::Remote(self.remote.clone())
            }
            Action::StartPairing => Outcome::Code(sample::pairing(self.app.now, "http://10.8.0.1:7340/")),
            Action::Revoke { id, .. } => { self.remote.devices.retain(|device| device.id != *id); Outcome::Done }
            Action::AddProject { path } => {
                let name = path.rsplit('/').next().unwrap_or_default().to_string();
                let project = ProjectSummary { id: format!("p-{}", self.projects.len() + 1), name, path: path.clone(), favorite: false, sessions: 0 };
                self.projects.push(project.clone());
                Outcome::Project(project)
            }
            Action::RemoveProject { id, .. } => { self.projects.retain(|project| project.id != *id); Outcome::Done }
            Action::InstallServer => Outcome::Installed(Vec::new()),
            Action::CancelPairing | Action::StartServer => Outcome::Done,
        }
    }

    /// Lo que se ve, sin los espacios del final de cada línea.
    pub fn screen(&self, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| view::draw(&self.app, frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows = (0..height).map(|y| {
            // Una letra de dos columnas deja una casilla vacía detrás: no es un espacio.
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_string() + "\n"
        });
        rows.collect()
    }
}
