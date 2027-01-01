//! El servidor en marcha: une el núcleo, los chats y el control desde este equipo.
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, Mutex};
use trex_core::Core;
use trex_engine::chat::remote::{self, RemoteSession};
use trex_engine::chats::{is_general, Announcement, Assistants, ChatNotice, Chats};
use trex_engine::coordination::CoordinationHub;
use trex_engine::launch::Launcher;
use trex_engine::Backend;
use trex_protocol::local::Listener;
use trex_protocol::server::Link;
use trex_protocol::{
    Alert, AlertKind, Assistant, Device, LogLine, Network, PairingCode, ProjectSummary, RemoteSettings, RemoteStatus, ServerStatus, SessionCounts, SessionStatus, SessionSummary, Topic,
};

use crate::assistants;
use crate::control::{self, Control};
use crate::host::{Event, ServerHost};
use crate::log::{now_ms, Log};
use crate::paths::Paths;
use crate::relay::Relay;
use crate::window::Window;
use crate::{service, system, web};

/// Al cerrar, lo que se espera a que terminen los asistentes. A los dos segundos el núcleo ya los fuerza.
#[cfg(unix)]
const FAREWELL: Duration = Duration::from_secs(3);

/// Los proyectos del servidor del escritorio son los que se ven en su ventana.
const THEIRS: &str = "Este servidor usa los proyectos de Trex. Añádelos o quítalos en su ventana.";

struct Daemon {
    core: Core,
    /// Para lo que atiende la ventana de Trex mientras está abierta.
    relay: Arc<Relay>,
    window: Arc<Window>,
    chats: Arc<Chats>,
    log: Arc<Log>,
    paths: Paths,
    started_at: u64,
    notices: broadcast::Sender<Topic>,
    /// Ya se recogió todo.
    closed: Mutex<bool>,
}

/// Atiende hasta que alguien lo para o el sistema pide que termine. `for_window`: lo arrancó la ventana de Trex.
pub async fn run(paths: Paths, for_window: bool) -> Result<(), String> {
    // El socket va primero: si ya hay un servidor con estos datos, este no toca nada.
    let listener = Listener::bind(&paths.home).await.map_err(|error| error.to_string())?;
    let (notices, _) = broadcast::channel(64);
    let log = {
        let notices = notices.clone();
        Arc::new(Log::open(&paths.home, move || { let _ = notices.send(Topic::Log); }))
    };
    // Un fallo interno solo detiene lo que lo provocó: queda escrito para poder arreglarlo.
    let failures = log.clone();
    std::panic::set_hook(Box::new(move |failure| failures.error(format!("Fallo interno: {}", failure.to_string().replace('\n', " ")))));
    log.info(format!("Trex {} en marcha", env!("CARGO_PKG_VERSION")));
    if !web::included() { log.warn("Este programa se compiló sin la app móvil: el iPhone puede conectarse, pero la página web no se verá."); }

    trex_core::runtime::use_handle(tokio::runtime::Handle::current());
    let (events, received) = mpsc::unbounded_channel();
    let core = Core::new(ServerHost { paths: paths.clone(), events });
    let relay = Relay::new(core.clone());
    let backend: Arc<dyn Backend> = relay.clone();
    let (chats, warnings) = Chats::load(Launcher::new(backend.clone()), CoordinationHub::new(backend), Assistants::native()).await
        .inspect_err(|error| log.error(error.clone()))?;
    for warning in warnings { log.warn(warning); }
    if let Some(desktop) = &paths.desktop {
        chats.expect_window();
        // Lo que la persona cambió con el servidor parado. Si no se lee, vale lo de la última vez.
        let config = std::fs::read(desktop).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        if let Some(error) = config.and_then(|config| chats.absorb(config).err()) { log.warn(error); }
    }

    let window = Window::new(core.clone(), chats.clone(), relay.clone(), log.clone());
    let daemon = Arc::new(Daemon { core, relay, window, chats, log, paths, started_at: now_ms(), notices, closed: Mutex::new(false) });
    tokio::spawn(daemon.clone().listen_to_core(received));
    tokio::spawn(daemon.clone().listen_to_chats());
    let window = daemon.window.clone();
    // La ventana de antes se pone a cargo al llegar; la de ahora solo mira.
    let waits = for_window && daemon.paths.desktop.is_some();
    tokio::spawn(async move { window.start(waits).await });

    tokio::select! {
        () = control::serve(listener, daemon.clone()) => {}
        reason = asked_to_end() => daemon.log.info(format!("Cerrando: {reason}")),
        () = daemon.window.idle(), if for_window => daemon.log.info("Cerrando: Trex está cerrado y no hay nada en marcha"),
    }
    daemon.close().await
}

/// Espera a que el sistema o la persona pidan terminar.
async fn asked_to_end() -> &'static str {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let wait = |kind| async move {
            match signal(kind) { Ok(mut signal) => { signal.recv().await; } Err(_) => std::future::pending().await }
        };
        // Con `nohup` llega ya ignorada, y escucharla sería deshacer lo que pidió la persona.
        // SAFETY: con un puntero nulo solo se consulta; `sigaction` es un struct de C que admite ceros.
        let stays = unsafe {
            let mut now: libc::sigaction = std::mem::zeroed();
            libc::sigaction(libc::SIGHUP, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_IGN
        };
        tokio::select! {
            () = wait(SignalKind::terminate()) => "lo pidió el sistema",
            () = wait(SignalKind::interrupt()) => "Ctrl+C",
            () = wait(SignalKind::hangup()), if !stays => "se cerró la terminal",
        }
    }
    #[cfg(not(unix))]
    {
        if tokio::signal::ctrl_c().await.is_err() { std::future::pending::<()>().await; }
        "Ctrl+C"
    }
}

impl Daemon {
    fn notify(&self, topics: &[Topic]) { for topic in topics { let _ = self.notices.send(*topic); } }

    async fn listen_to_core(self: Arc<Self>, mut events: mpsc::UnboundedReceiver<Event>) {
        let mut last_error = None;
        while let Some((name, payload)) = events.recv().await {
            match name.as_str() {
                "remote://paired" => {
                    self.log.info(format!("Dispositivo vinculado: {}", payload["name"].as_str().unwrap_or("sin nombre")));
                    self.notify(&[Topic::Remote]);
                }
                "remote://status" => {
                    if let Ok(remote) = self.remote_status().await {
                        // Mientras la red no está, se reintenta cada pocos segundos: se cuenta una vez.
                        if remote.running { self.log.info(format!("Conexiones abiertas en {}", remote.urls.join(" y "))); }
                        else if let Some(error) = remote.error.clone().filter(|error| last_error.as_ref() != Some(error)) { self.log.warn(error); }
                        last_error = remote.error;
                    }
                    self.notify(&[Topic::Remote]);
                }
                "remote://notice-failed" => self.log.warn(format!("No se pudo avisar a un móvil. {}", payload["error"].as_str().unwrap_or_default())),
                _ => {
                    // Entró o salió un móvil: cambia qué dispositivos están conectados.
                    if name == "remote://active" { self.notify(&[Topic::Remote]); }
                    if let Some(process) = name.strip_prefix("pty-exit-") { self.window.terminals().exited(process, payload["code"].as_i64().unwrap_or(-1)); continue; }
                    if let ("images-changed", Some(chat)) = (&*name, payload.as_str()) { self.window.images_changed(chat); }
                    self.chats.event(&name, payload);
                }
            }
        }
    }

    async fn listen_to_chats(self: Arc<Self>) {
        let (mut changes, mut announcements) = (self.chats.changes(), self.chats.announcements());
        loop {
            tokio::select! {
                changed = changes.changed() => {
                    if changed.is_err() { return; }
                    self.notify(&[Topic::Sessions, Topic::Projects, Topic::Status]);
                }
                said = announcements.recv() => match said {
                    Ok(said) => self.announce(&said),
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                },
            }
        }
    }

    fn announce(&self, said: &Announcement) {
        let chat = format!("«{}» ({})", said.title, said.project);
        match said.notice {
            ChatNotice::Attention => self.log.info(format!("{chat} espera tu respuesta")),
            ChatNotice::Ready => self.log.info(format!("{chat} terminó")),
            ChatNotice::Error => self.log.warn(format!("{chat} se detuvo por un error")),
            ChatNotice::Waiting => self.log.info(format!("{chat} recibió algo de otro proyecto y espera a que le escribas")),
        }
        self.window.alert(&Alert { chat: said.chat.clone(), kind: match said.notice {
            ChatNotice::Attention => AlertKind::Attention, ChatNotice::Ready => AlertKind::Ready, ChatNotice::Error => AlertKind::Error, ChatNotice::Waiting => AlertKind::Answer,
        } });
        let need = self.chats.get(&said.chat).and_then(|chat| chat.summary().need).map(|need| need.label);
        let body = match said.notice {
            ChatNotice::Attention => need.unwrap_or_else(|| "Espera tu respuesta".into()),
            ChatNotice::Ready => "Terminó".into(),
            ChatNotice::Error => "Se detuvo por un error".into(),
            ChatNotice::Waiting => "Recibió algo de otro proyecto y espera a que le escribas".into(),
        };
        if self.window.in_front() { return; }
        // Lo manda quien atiende a los móviles, que sabe cuáles tienen la app a la vista.
        let notice = self.relay.call("remote_notify", json!({ "session": said.chat, "title": format!("{} · {}", said.title, said.project), "body": body }));
        tokio::spawn(async move { let _ = notice.await; });
    }

    /// Guarda y termina todo lo que se lanzó. Llamarla dos veces no hace nada.
    async fn close(&self) -> Result<(), String> {
        let mut closed = self.closed.lock().await;
        if std::mem::replace(&mut *closed, true) { return Ok(()); }
        let saved = self.chats.shutdown().await;
        if let Err(error) = &saved { self.log.error(error.clone()); }
        let core = self.core.clone();
        let _ = tokio::task::spawn_blocking(move || core.shutdown()).await;
        #[cfg(target_os = "linux")]
        {
            let limit = tokio::time::Instant::now() + FAREWELL;
            while system::children() > 0 && tokio::time::Instant::now() < limit { tokio::time::sleep(Duration::from_millis(100)).await; }
        }
        #[cfg(all(unix, not(target_os = "linux")))]
        tokio::time::sleep(FAREWELL).await;
        self.log.info("Servidor detenido");
        saved
    }

    async fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        self.relay.call(command, args).await.map_err(|error| error.to_string())
    }

    async fn remote_status(&self) -> Result<RemoteStatus, String> { remote_status(self.call("remote_status", json!({})).await?) }
}

/// De lo que cuenta el núcleo a lo que se enseña aquí.
fn remote_status(status: Value) -> Result<RemoteStatus, String> {
    let list = |name: &str| status[name].as_array().cloned().unwrap_or_default();
    let networks = list("interfaces").iter().map(|network| {
        let text = |name: &str| network[name].as_str().unwrap_or_default().to_string();
        Network { name: text("name"), address: text("ip"), kind: text("kind") }
    }).collect();
    let devices = list("devices").into_iter().map(serde_json::from_value::<Device>).collect::<Result<_, _>>().map_err(|error| error.to_string())?;
    let settings: RemoteSettings = serde_json::from_value(status.clone()).map_err(|error| error.to_string())?;
    let running = status["running"].as_bool().unwrap_or(false);
    let mut urls: Vec<String> = list("urls").iter().filter_map(Value::as_str).map(Into::into).collect();
    // El núcleo no cuenta la dirección que solo vale en este equipo, y es la buena para un túnel SSH.
    if running && urls.is_empty() { urls.push(format!("http://{}:{}/", settings.address, settings.port)); }
    let tailscale = serde_json::from_value(status["tailscale"].clone()).unwrap_or_default();
    Ok(RemoteStatus { settings, running, error: status["error"].as_str().map(Into::into), urls, networks, devices, tailscale })
}

pub(crate) fn session_status(chat: &RemoteSession) -> SessionStatus {
    match chat.status {
        remote::RemoteStatus::Needs => SessionStatus::Needs,
        remote::RemoteStatus::Working => SessionStatus::Working,
        remote::RemoteStatus::Idle => SessionStatus::Idle,
        remote::RemoteStatus::Exited => SessionStatus::Exited,
    }
}

impl Control for Daemon {
    fn version(&self) -> String { env!("CARGO_PKG_VERSION").into() }
    fn notices(&self) -> broadcast::Receiver<Topic> { self.notices.subscribe() }

    async fn status(&self) -> Result<ServerStatus, String> {
        let mut sessions = SessionCounts::default();
        for chat in self.chats.all() {
            match session_status(&chat.summary()) {
                SessionStatus::Working => sessions.working += 1,
                SessionStatus::Needs => sessions.needs += 1,
                SessionStatus::Idle => sessions.idle += 1,
                SessionStatus::Exited => sessions.exited += 1,
            }
        }
        let (memory, installed) = tokio::task::spawn_blocking(|| (system::memory(), service::installed())).await.map_err(|error| error.to_string())?;
        Ok(ServerStatus {
            version: self.version(),
            host: system::host_name(),
            platform: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            pid: std::process::id(),
            program: service::program().unwrap_or_default(),
            started_at: self.started_at,
            data_dir: self.paths.data.display().to_string(),
            sessions,
            memory,
            installed,
        })
    }

    async fn log(&self, lines: usize) -> Result<Vec<LogLine>, String> { Ok(self.log.last(lines)) }

    async fn stop(&self, wait: bool) -> Result<(), String> {
        if wait {
            let mut changes = self.chats.changes();
            while self.chats.working() > 0 { if changes.changed().await.is_err() { break; } }
        }
        self.log.info("Cerrando: lo pidió una persona");
        self.close().await
    }

    async fn remote(&self) -> Result<RemoteStatus, String> { self.remote_status().await }

    async fn configure_remote(&self, settings: RemoteSettings) -> Result<RemoteStatus, String> {
        let status = remote_status(self.call("remote_configure", json!({ "settings": settings })).await?)?;
        self.log.info(if settings.enabled { format!("Conexiones activadas en {}:{}", settings.address, settings.port) } else { "Conexiones apagadas".into() });
        self.notify(&[Topic::Remote]);
        Ok(status)
    }

    async fn start_pairing(&self) -> Result<PairingCode, String> {
        let mut code = self.call("remote_pairing_start", json!({})).await?;
        if code["url"].is_null() {
            let address = self.remote_status().await?.urls.into_iter().next().ok_or("Las conexiones aún no están listas. Prueba en unos segundos.")?;
            code["url"] = format!("{address}#pair={}", code["code"].as_str().unwrap_or_default()).into();
        }
        serde_json::from_value(code).map_err(|error| error.to_string())
    }

    async fn cancel_pairing(&self) -> Result<(), String> { self.call("remote_pairing_cancel", json!({})).await.map(|_| ()) }

    async fn revoke_device(&self, id: String) -> Result<(), String> {
        let name = self.remote_status().await?.devices.into_iter().find(|device| device.id == id).ok_or("Ese dispositivo ya no está vinculado.")?.name;
        self.call("remote_revoke", json!({ "device": id })).await?;
        self.log.info(format!("Dispositivo desvinculado: {name}"));
        self.notify(&[Topic::Remote]);
        Ok(())
    }

    /// General no sale: no es una carpeta que se añada o se quite.
    async fn projects(&self) -> Result<Vec<ProjectSummary>, String> {
        let chats: Vec<String> = self.chats.all().iter().map(|chat| chat.tab().project_id).collect();
        Ok(self.chats.projects().into_iter().filter(|project| !is_general(&project.id)).map(|project| ProjectSummary {
            sessions: chats.iter().filter(|id| **id == project.id).count() as u32,
            id: project.id,
            name: project.name,
            path: project.path,
            favorite: project.favorite,
        }).collect())
    }

    async fn add_project(&self, path: String, name: Option<String>) -> Result<ProjectSummary, String> {
        if self.paths.desktop.is_some() { return Err(THEIRS.into()); }
        let project = self.chats.add_project(&path, name.as_deref())?;
        self.log.info(format!("Proyecto añadido: {}", project.name));
        Ok(ProjectSummary { sessions: self.chats.all().iter().filter(|chat| chat.tab().project_id == project.id).count() as u32,
            id: project.id, name: project.name, path: project.path, favorite: project.favorite })
    }

    async fn remove_project(&self, id: String) -> Result<(), String> {
        if self.paths.desktop.is_some() { return Err(THEIRS.into()); }
        let name = self.chats.project(&id).map(|project| project.name).unwrap_or_default();
        self.chats.remove_project(&id).await?;
        self.window.terminals().tidy();
        self.log.info(format!("Proyecto quitado de la lista: {name}"));
        Ok(())
    }

    async fn sessions(&self) -> Result<Vec<SessionSummary>, String> {
        Ok(self.chats.all().iter().map(|chat| {
            let summary = chat.summary();
            SessionSummary {
                status: session_status(&summary),
                activity: summary.need.map(|need| need.label).or(summary.activity),
                id: summary.id,
                title: summary.title,
                project: summary.project.name,
                provider: summary.provider.name().into(),
                model: summary.model,
                updated_at: summary.updated_at,
            }
        }).collect())
    }

    async fn assistants(&self) -> Result<Vec<Assistant>, String> {
        assistants::installed(&self.core).await
    }

    /// Los chats y las terminales se pueden ver y usar en cualquier servidor. Ponerse a cargo de él, solo en el de la ventana de este equipo.
    async fn desk(&self, link: Link, method: &str, params: Value) -> Result<Value, String> {
        if self.paths.desktop.is_none() && !crate::window::SHARED.contains(&method) { return Err("Este servidor no es el de la ventana de Trex de este equipo.".into()); }
        self.window.answer(link, method, params).await
    }
}
