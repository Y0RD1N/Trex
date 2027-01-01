//! La interfaz en una terminal de verdad: une [`App`] con el teclado, el reloj y el servidor.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ratatui::crossterm::event::{self, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::DefaultTerminal;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use trex_protocol::client::{Client, Error};
use trex_protocol::*;

use crate::app::{Action, App, Effect, Event, Loaded, Outcome, What};
use crate::art::Qr;
use crate::look::Look;
use crate::{clock, view};

/// Cada cuánto se vuelve a buscar el servidor.
const RETRY: Duration = Duration::from_secs(1);
/// Lo que se espera al abrir antes de pintar nada: así no parpadea una pantalla que nadie llega a leer.
const FIRST: Duration = Duration::from_millis(300);
/// Preguntar la versión de un asistente es arrancarlo, y en un equipo pequeño eso tarda. Abrir una red, también.
const SLOW: Duration = Duration::from_secs(45);
const LOG_LINES: usize = 500;

/// Lo que hace falta para poner en marcha el servidor en este equipo. Cada llamada espera a que acabe.
pub trait Launcher: Send + Sync + 'static {
    /// Arranca solo.
    fn installed(&self) -> bool;
    /// Lo deja en marcha aparte y espera a que conteste.
    fn start(&self) -> Result<(), String>;
    /// Que arranque ahora y, desde entonces, solo. Devuelve lo que la persona deba saber, si hay algo.
    fn install(&self) -> Result<Vec<String>, String>;
}

enum Message {
    Event(Event),
    Connected(Client),
    /// La terminal ya no está o algo ha fallado sin remedio.
    Gone,
}

/// Abre la interfaz y espera a que se salga de ella. Devuelve si el servidor queda en marcha.
pub async fn run(data: PathBuf, launcher: Arc<dyn Launcher>) -> Result<bool, String> {
    let (messages, inbox) = unbounded_channel();
    let mut screen = Screen::open(&messages)?;
    std::thread::spawn({ let messages = messages.clone(); move || listen_keys(&messages) });
    tokio::spawn({ let messages = messages.clone(); async move { asked_to_leave().await; let _ = messages.send(Message::Event(ctrl_c())); } });
    tokio::spawn(keep_connected(data, launcher.clone(), messages.clone()));
    show(&mut screen.0, inbox, messages, launcher).await
}

/// La terminal mientras es nuestra: a pantalla completa y tecla a tecla. Se devuelve como estaba pase lo que pase.
struct Screen(DefaultTerminal);

impl Screen {
    fn open(messages: &UnboundedSender<Message>) -> Result<Self, String> {
        let terminal = ratatui::try_init().map_err(|error| {
            let _ = ratatui::try_restore();
            format!("No se pudo usar esta terminal: {error}")
        })?;
        // `try_init` ya deja preparado que un fallo la devuelva antes de contarlo. Si el fallo es en otro
        // hilo, además hay que dejar de pintar encima de lo que haya escrito.
        let (restore, messages) = (std::panic::take_hook(), messages.clone());
        std::panic::set_hook(Box::new(move |info| {
            restore(info);
            let _ = messages.send(Message::Gone);
        }));
        Ok(Self(terminal))
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // Con un fallo ya se ha devuelto: hacerlo otra vez taparía el mensaje.
        if !std::thread::panicking() { let _ = ratatui::try_restore(); }
    }
}

async fn show(screen: &mut DefaultTerminal, mut inbox: UnboundedReceiver<Message>, messages: UnboundedSender<Message>, launcher: Arc<dyn Launcher>) -> Result<bool, String> {
    let mut app = App::new(look(), clock::now(), clock::offset());
    let mut client: Option<Client> = None;
    let mut actions = JoinSet::new();
    let mut next = timeout(FIRST, inbox.recv()).await.ok().flatten();
    loop {
        // Todo lo que haya llegado se atiende antes de pintar una sola vez.
        while let Some(message) = next {
            app.now = clock::now();
            let event = match message {
                Message::Gone => return Ok(false),
                Message::Connected(new) => { client = Some(new); Event::Online }
                Message::Event(event) => event,
            };
            if matches!(event, Event::Offline { .. }) { client = None; }
            for effect in app.handle(event) {
                let messages = messages.clone();
                match effect {
                    Effect::Quit => {
                        // Anular el código tarda un instante, y sin servidor no hay nada que esperar.
                        let _ = timeout(Duration::from_secs(1), async { while actions.join_next().await.is_some() {} }).await;
                        return Ok(client.is_some());
                    }
                    Effect::Load(what) => if let Some(client) = client.clone() {
                        tokio::spawn(async move { let _ = messages.send(Message::Event(Event::Loaded(what, load(&client, what).await))); });
                    },
                    Effect::Do(action) => {
                        let (client, launcher) = (client.clone(), launcher.clone());
                        actions.spawn(async move {
                            let result = carry_out(client, launcher, action.clone()).await;
                            let _ = messages.send(Message::Event(Event::Done(action, result)));
                        });
                    }
                }
            }
            next = inbox.try_recv().ok();
        }
        app.now = clock::now();
        screen.draw(|frame| view::draw(&app, frame)).map_err(|error| format!("No se pudo escribir en la terminal: {error}"))?;
        next = tokio::select! {
            message = inbox.recv() => message,
            () = sleep(Duration::from_millis(if app.animated() { 250 } else { 1000 })) => Some(Message::Event(Event::Tick)),
        };
    }
}

fn listen_keys(messages: &UnboundedSender<Message>) {
    loop {
        let message = match event::read() {
            // Windows avisa también al soltar la tecla.
            Ok(event::Event::Key(key)) if key.kind != KeyEventKind::Release => Message::Event(Event::Key(key)),
            Ok(event::Event::Resize(..)) => Message::Event(Event::Tick),
            Ok(_) => continue,
            Err(_) => { let _ = messages.send(Message::Gone); return; }
        };
        if messages.send(message).is_err() { return; }
    }
}

fn ctrl_c() -> Event { Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)) }

/// Espera a que se corte la sesión SSH o alguien termine el programa: se sale igual que con el teclado.
pub async fn asked_to_leave() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let wait = |kind| async move { match signal(kind) { Ok(mut signal) => { signal.recv().await; } Err(_) => std::future::pending().await } };
        tokio::select! { () = wait(SignalKind::terminate()) => {} () = wait(SignalKind::hangup()) => {} () = wait(SignalKind::interrupt()) => {} }
    }
    #[cfg(not(unix))]
    if tokio::signal::ctrl_c().await.is_err() { std::future::pending::<()>().await; }
}

/// Mantiene una conexión con el servidor: avisa de cada cambio y, si se corta, lo sigue intentando.
async fn keep_connected(data: PathBuf, launcher: Arc<dyn Launcher>, messages: UnboundedSender<Message>) {
    loop {
        let error = match connect(&data).await {
            Ok((client, mut notices)) => {
                if messages.send(Message::Connected(client)).is_err() { return; }
                while let Some(notice) = notices.recv().await {
                    if messages.send(Message::Event(Event::Changed(notice.notice))).is_err() { return; }
                }
                Error::Closed
            }
            Err(error) => error,
        };
        let launcher = launcher.clone();
        let installed = tokio::task::spawn_blocking(move || launcher.installed()).await.unwrap_or(false);
        if messages.send(Message::Event(Event::Offline { error, installed })).is_err() { return; }
        sleep(RETRY).await;
    }
}

async fn connect(data: &Path) -> Result<(Client, UnboundedReceiver<Notice>), Error> {
    let client = Client::connect(data).await?;
    let notices = client.watch(&[Topic::Status, Topic::Remote, Topic::Sessions, Topic::Projects, Topic::Log]).await?;
    Ok((client, notices))
}

async fn load(client: &Client, what: What) -> Result<Loaded, Error> {
    Ok(match what {
        What::Status => Loaded::Status(client.call(GetStatus {}).await?),
        What::Remote => Loaded::Remote(client.call(GetRemote {}).await?),
        What::Projects => Loaded::Projects(client.call(GetProjects {}).await?),
        What::Chats => Loaded::Chats(client.call(GetSessions {}).await?),
        What::Assistants => Loaded::Assistants(client.call_within(GetAssistants {}, SLOW).await?),
        What::Log => Loaded::Log(client.call(GetLog { lines: LOG_LINES }).await?),
    })
}

async fn carry_out(client: Option<Client>, launcher: Arc<dyn Launcher>, action: Action) -> Result<Outcome, String> {
    let aside = |work: fn(&dyn Launcher) -> Result<Outcome, String>| async move {
        tokio::task::spawn_blocking(move || work(&*launcher)).await.map_err(|error| error.to_string())?
    };
    let result = match (action, client) {
        (Action::StartServer, _) => return aside(|launcher| launcher.start().map(|()| Outcome::Done)).await,
        (Action::InstallServer, _) => return aside(|launcher| launcher.install().map(Outcome::Installed)).await,
        (_, None) => Err(Error::Closed),
        (Action::Configure(settings), Some(client)) => client.call_within(ConfigureRemote { settings }, SLOW).await.map(Outcome::Remote),
        (Action::StartPairing, Some(client)) => client.call(StartPairing {}).await.map(Outcome::Code),
        (Action::CancelPairing, Some(client)) => client.call(CancelPairing {}).await.map(|()| Outcome::Done),
        (Action::Revoke { id, .. }, Some(client)) => client.call(RevokeDevice { id }).await.map(|()| Outcome::Done),
        (Action::AddProject { path }, Some(client)) => client.call(AddProject { path: absolute(&path), name: None }).await.map(Outcome::Project),
        (Action::RemoveProject { id, .. }, Some(client)) => client.call(RemoveProject { id }).await.map(|()| Outcome::Done),
    };
    result.map_err(|error| error.to_string())
}

/// La ruta como la entendería una consola: `~` es la carpeta personal y lo relativo cuelga de la carpeta actual.
pub fn absolute(path: &str) -> String {
    let inside = path.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
    let full = inside.and_then(|rest| Some(std::env::home_dir()?.join(rest.trim_start_matches(['/', '\\'])))).unwrap_or_else(|| path.into());
    std::path::absolute(&full).unwrap_or(full).display().to_string()
}

/// Un QR para imprimirlo sin abrir la interfaz. `None` si no cabe.
pub fn qr(url: &str) -> Option<String> {
    let columns = usize::from(ratatui::crossterm::terminal::size().ok()?.0);
    let qr = Qr::new(url)?;
    let margin = [4, 2].into_iter().find(|margin| qr.size(*margin).0 <= columns)?;
    // Una consola antigua de Windows no entiende los colores hasta que se le pide.
    #[cfg(windows)]
    let colors = ratatui::crossterm::ansi_support::supports_ansi();
    #[cfg(not(windows))]
    let colors = true;
    let (on, off) = if colors && look().has_color() { ("\x1b[97;40m", "\x1b[0m") } else { ("", "") };
    Some(qr.lines(margin).iter().map(|line| format!("{on}{line}{off}\n")).collect())
}

fn look() -> Look { Look::detect(|name| std::env::var(name).ok()) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_read_like_in_a_shell() {
        let (home, here) = (std::env::home_dir().unwrap(), std::env::current_dir().unwrap());
        for (path, means) in [("~/proyectos/mangi", home.join("proyectos/mangi")), ("~", home), ("notas", here.join("notas")), ("~notas", here.join("~notas"))] {
            assert_eq!(PathBuf::from(absolute(path)), means, "{path}");
        }
    }
}
