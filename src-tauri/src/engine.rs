//! El servidor de este equipo (`trex-server`), cuando la persona lo activa en Ajustes.
//!
//! Con él, los chats de Claude y Codex no viven en la ventana: esta los muestra y manda lo que pide la
//! persona. Mientras Trex está abierto es quien atiende a los móviles y al navegador; en cuanto se cierra, o
//! falla, lo hace el servidor con los mismos datos, y los chats siguen. Apagado, aquí no se arranca nada.
//!
//! La ventana habla con él por `server_call` y recibe cómo van sus chats por el canal de `server_listen`.
//! Lo que se dicen los dos está en `trex-protocol`.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::ipc::{Channel, Invoke, InvokeBody, InvokeError};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{mpsc, oneshot, watch, Notify};
use trex_core::{config, runtime, Core};
use trex_protocol::client::{Client, Error};
use trex_protocol::{
    ActOnChat, AnswerDesk, Ask, AskImages, AttendDesk, BrowserDesk, Call, CloseChat, FollowChat, ForgetMemory, GetStatus, OpenChat, Push, ReviewDesk, Stop, SyncDesk,
    UnfollowChat, ASK, CHAT, IMAGES, PROTOCOL,
};

/// Lo que la ventana puede pedirle: sus chats. Lo demás lo lleva este módulo.
const FOR_THE_WINDOW: [&str; 8] = [
    OpenChat::METHOD, CloseChat::METHOD, FollowChat::METHOD, UnfollowChat::METHOD, ActOnChat::METHOD, ReviewDesk::METHOD, ForgetMemory::METHOD,
    AskImages::METHOD,
];
/// Con esto pide la ventana (ver [`answer`]).
pub const CALL: &str = "server_call";
/// Lo que se espera a que arranque. Él ya se rinde antes y dice por qué.
const START: Duration = Duration::from_secs(45);
const ATTEND: Duration = Duration::from_secs(30);
/// Entregar un mensaje puede esperar a que arranque el asistente.
const ANSWER: Duration = Duration::from_secs(300);
/// Al parar, cierra antes a sus asistentes.
const FAREWELL: Duration = Duration::from_secs(10);
/// Los ajustes se guardan muy seguidos mientras se mueve un control.
const SETTLE: Duration = Duration::from_millis(200);
/// Si se corta, se vuelve a arrancar. No sin fin: tres veces, salvo que haya aguantado un buen rato.
const ATTEMPTS: u32 = 3;
const STEADY: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase { Off, Starting, On, Failed }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    state: Phase,
    /// Por qué no está, si falló.
    error: Option<String>,
    /// Cuántas conexiones van: con cada una nueva la ventana vuelve a seguir sus chats.
    link: u64,
}

/// Una petición de la ventana y a quién contestar.
struct Post { method: String, params: Value, to: oneshot::Sender<Result<Value, Error>> }

struct Link { client: Client, posts: mpsc::UnboundedSender<Post> }

/// Dónde está cada cosa de este escritorio.
struct Place {
    /// La carpeta del servidor.
    home: PathBuf,
    /// `config.json` de la ventana.
    config: PathBuf,
    /// Su identificador, con el que el servidor encuentra las mismas carpetas.
    desktop: String,
}

pub struct Engine(Arc<Inner>);

struct Inner {
    core: Core,
    place: Place,
    status: watch::Sender<Status>,
    tell: Box<dyn Fn(&Status) + Send + Sync>,
    /// El ajuste de la persona.
    wanted: AtomicBool,
    /// Ya hay quien mantiene la conexión.
    kept: AtomicBool,
    /// Los móviles y el navegador ya los atiende esta app.
    attending: AtomicBool,
    link: Mutex<Option<Link>>,
    window: Mutex<Option<Channel<Value>>>,
    /// La configuración cambió y el servidor aún no lo sabe.
    stale: Notify,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

/// Lo deja en el estado de la app, todavía sin hacer nada.
pub fn install(app: &AppHandle) {
    let folder = |found: tauri::Result<PathBuf>| found.unwrap_or_default();
    let place = Place {
        home: folder(app.path().app_data_dir()).join("server"),
        config: folder(app.path().app_config_dir()).join("config.json"),
        desktop: app.config().identifier.clone(),
    };
    let window = app.clone();
    app.manage(Engine::new(crate::host::core(app), place, move |status| { let _ = window.emit("server://status", status); }));
}

/// Al abrir la app: pone a atender al núcleo, con el servidor o sin él.
pub fn init(app: &AppHandle) { app.state::<Engine>().start(config::load_settings(&crate::host::core(app)).window.local_server); }

/// Se guardó la configuración.
pub fn saved(app: &AppHandle, wanted: bool) { app.state::<Engine>().saved(wanted); }

/// El puente con el navegador se abrió, se cerró o cambió de ajustes: los chats del servidor lo usan.
pub fn browser_changed(app: &AppHandle) {
    let Some(engine) = app.try_state::<Engine>() else { return };
    let client = lock(&engine.0.link).as_ref().map(|link| link.client.clone());
    if let Some(client) = client { runtime::spawn(async move { let _ = client.call(BrowserDesk {}).await; }); }
}

/// Al salir. Si la persona apagó el servidor con Trex abierto, se va con él; si no, sus chats siguen.
pub fn closing(app: &AppHandle) {
    let engine = app.state::<Engine>();
    if engine.0.wanted.load(Ordering::SeqCst) { return; }
    let link = lock(&engine.0.link).take();
    if let Some(link) = link { runtime::block_on(async { let _ = tokio::time::timeout(FAREWELL, link.client.call(Stop { wait: false })).await; }); }
}

impl Engine {
    fn new(core: Core, place: Place, tell: impl Fn(&Status) + Send + Sync + 'static) -> Self {
        Self(Arc::new(Inner {
            core, place, tell: Box::new(tell), status: watch::channel(Status { state: Phase::Off, error: None, link: 0 }).0, wanted: AtomicBool::default(),
            kept: AtomicBool::default(), attending: AtomicBool::default(), link: Mutex::default(), window: Mutex::default(), stale: Notify::new(),
        }))
    }

    fn start(&self, wanted: bool) {
        let me = self.0.clone();
        if wanted { me.want(); return; }
        // Sin haberlo usado nunca, abrir Trex no espera a nada.
        if !me.place.home.exists() { me.attend_devices(); return; }
        runtime::spawn(async move { me.discard().await; me.attend_devices(); });
    }

    fn saved(&self, wanted: bool) {
        self.0.stale.notify_one();
        if wanted { self.0.clone().want(); return; }
        self.0.wanted.store(false, Ordering::SeqCst);
        // Los chats que ya están en él siguen ahí hasta que se cierre Trex.
        if self.0.status.borrow().state == Phase::Failed { self.0.say(Phase::Off, None); }
    }

    /// Espera a que se sepa si hay servidor.
    async fn ready(&self) -> Status {
        let mut status = self.0.status.subscribe();
        let ready = status.wait_for(|status| status.state != Phase::Starting).await.map(|status| status.clone());
        ready.unwrap_or_else(|_| self.0.status.borrow().clone())
    }

    /// Lo deja de camino en el orden en que se pide y devuelve la espera de la respuesta.
    fn call(&self, method: &str, params: Value) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let (to, answer) = oneshot::channel();
        let refused = if FOR_THE_WINDOW.contains(&method) {
            let sent = lock(&self.0.link).as_ref().is_some_and(|link| link.posts.send(Post { method: method.into(), params, to }).is_ok());
            (!sent).then(|| Error::NotRunning.to_string())
        } else { Some(format!("La ventana no puede pedir «{method}» al servidor.")) };
        async move {
            if let Some(refused) = refused { return Err(refused); }
            answer.await.unwrap_or(Err(Error::Closed)).map_err(|error| error.to_string())
        }
    }
}

impl Inner {
    fn say(&self, state: Phase, error: Option<String>) {
        let before = self.status.borrow().clone();
        let status = Status { state, error, link: before.link + u64::from(state == Phase::On) };
        if status == before { return; }
        self.status.send_replace(status.clone());
        (self.tell)(&status);
    }

    fn attend_devices(&self) { if !self.attending.swap(true, Ordering::SeqCst) { self.core.start(); } }

    fn want(self: Arc<Self>) {
        self.wanted.store(true, Ordering::SeqCst);
        if self.kept.swap(true, Ordering::SeqCst) { return; }
        self.say(Phase::Starting, None);
        runtime::spawn(self.keep());
    }

    /// Mantiene la conexión mientras la persona lo quiera.
    async fn keep(self: Arc<Self>) {
        let mut attempts = 0;
        let failure = loop {
            if !self.wanted.load(Ordering::SeqCst) { break None; }
            self.say(Phase::Starting, None);
            let since = Instant::now();
            let ended = match self.connect().await { Ok(client) => self.attend(client).await, Err(error) => Err(error) };
            // Pase lo que pase con él, los móviles y el navegador se atienden.
            self.attend_devices();
            if let Err(error) = ended { break Some(error); }
            attempts = if since.elapsed() > STEADY { 1 } else { attempts + 1 };
            if attempts >= ATTEMPTS { break Some("El servidor de este equipo se cerró varias veces seguidas. Mira por qué con: trex-server logs".into()); }
            tokio::time::sleep(Duration::from_millis(500)).await;
        };
        self.kept.store(false, Ordering::SeqCst);
        self.say(if failure.is_some() { Phase::Failed } else { Phase::Off }, failure);
        // Se volvió a activar justo ahora.
        if self.status.borrow().state == Phase::Off && self.wanted.load(Ordering::SeqCst) { self.want(); }
    }

    /// Conecta con el que esté en marcha o arranca uno.
    async fn connect(&self) -> Result<Client, String> {
        match Client::connect_any(&self.place.home).await {
            Ok(client) => {
                let welcome = client.server();
                let same = welcome.protocol == PROTOCOL;
                // Tras actualizar Trex se cambia por el nuevo, sin cortar a quien esté trabajando si aún se entienden.
                if same && (welcome.version == env!("CARGO_PKG_VERSION") || works(&client).await) { return Ok(client); }
                self.stop(&client).await;
            }
            Err(Error::NotRunning) => {}
            Err(error) => return Err(error.to_string()),
        }
        launch(&self.place.desktop).await?;
        Client::connect(&self.place.home).await.map_err(|error| error.to_string())
    }

    /// Se pone a cargo y atiende hasta que se corte la conexión. Falla si no llega a ponerse.
    async fn attend(self: &Arc<Self>, client: Client) -> Result<(), String> {
        let mut pushes = client.pushes();
        let (me, link) = (self.clone(), client.clone());
        let listening = runtime::spawn(async move { while let Some(push) = pushes.recv().await { me.received(&link, push); } });
        let desk = client.call_within(AttendDesk { config: self.config() }, ATTEND).await.map_err(|error| error.to_string())?;
        // Antes de abrir el puente: los asistentes que ya lo usaban vuelven a llamar enseguida.
        for grant in desk.grants { if let Ok(grant) = serde_json::from_value(grant) { self.core.bridge().adopt(&grant); } }
        self.attend_devices();
        *lock(&self.link) = Some(Link { client: client.clone(), posts: deliver(client.clone()) });
        let _ = client.call(BrowserDesk {}).await;
        self.say(Phase::On, None);
        loop {
            tokio::select! {
                () = client.closed() => break,
                () = self.stale.notified() => {
                    tokio::time::sleep(SETTLE).await;
                    let _ = client.call(SyncDesk { config: self.config() }).await;
                }
            }
        }
        *lock(&self.link) = None;
        listening.abort();
        Ok(())
    }

    fn received(self: &Arc<Self>, link: &Client, push: Push) {
        match push.push.as_str() {
            CHAT => if let Some(window) = lock(&self.window).as_ref() { let _ = window.send(push.data); },
            // Con el mismo nombre que si las creara la ventana.
            IMAGES => self.core.emit("images-changed", push.data),
            ASK => {
                let Ok(ask) = serde_json::from_value::<Ask>(push.data) else { return };
                let (core, link) = (self.core.clone(), link.clone());
                runtime::spawn(async move {
                    let (result, error) = match core.call(&ask.command, ask.args).await { Ok(result) => (result, None), Err(error) => (Value::Null, Some(error)) };
                    let _ = link.call(AnswerDesk { id: ask.id, result, error }).await;
                });
            }
            _ => {}
        }
    }

    fn config(&self) -> Value { std::fs::read(&self.place.config).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_else(|| json!({})) }

    async fn stop(&self, client: &Client) {
        let _ = client.call_within(Stop { wait: false }, FAREWELL).await;
        let _ = tokio::time::timeout(FAREWELL, client.closed()).await;
    }

    /// Está apagado: se para el que quedara de otra vez y se olvidan sus copias de los chats.
    async fn discard(&self) {
        if let Ok(client) = Client::connect_any(&self.place.home).await { self.stop(&client).await; }
        if matches!(Client::connect_any(&self.place.home).await, Err(Error::NotRunning)) { let _ = std::fs::remove_dir_all(&self.place.home); }
    }
}

/// Manda las peticiones de la ventana de una en una, sin esperar a sus respuestas.
fn deliver(client: Client) -> mpsc::UnboundedSender<Post> {
    let (posts, mut waiting) = mpsc::unbounded_channel::<Post>();
    runtime::spawn(async move {
        while let Some(Post { method, params, to }) = waiting.recv().await {
            match client.post(&method, params, ANSWER).await {
                Ok(answer) => { runtime::spawn(async move { let _ = to.send(answer.await); }); }
                Err(error) => { let _ = to.send(Err(error)); }
            }
        }
    });
    posts
}

async fn works(client: &Client) -> bool { client.call(GetStatus {}).await.is_ok_and(|status| status.sessions.working + status.sessions.needs > 0) }

/// El programa va junto al de la app.
fn program() -> Result<PathBuf, String> {
    let name = format!("trex-server{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().map_err(|error| error.to_string())?.with_file_name(&name);
    if beside.is_file() { return Ok(beside); }
    // En desarrollo, el que se compiló en `crates`.
    if cfg!(debug_assertions) {
        let built = std::env::var_os("TREX_SERVER_PROGRAM").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/target/debug").join(&name));
        if built.is_file() { return Ok(built); }
    }
    Err("Falta el servidor de Trex junto a la app. Vuelve a instalar Trex.".into())
}

/// Lo arranca de fondo y espera a que conteste.
async fn launch(desktop: &str) -> Result<(), String> {
    let mut command = tokio::process::Command::new(program()?);
    command.args(["start", "--for-window", "--desktop", desktop]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let done = tokio::time::timeout(START, command.output()).await.map_err(|_| "El servidor de Trex no arrancó a tiempo.".to_string())?.map_err(|error| format!("No se pudo arrancar el servidor de Trex: {error}"))?;
    if done.status.success() { return Ok(()); }
    let said = String::from_utf8_lossy(&done.stderr).trim().to_string();
    Err(if said.is_empty() { "El servidor de Trex no arrancó.".into() } else { said })
}

#[tauri::command]
pub fn server_status(engine: State<'_, Engine>) -> Status { engine.0.status.borrow().clone() }

#[tauri::command]
pub async fn server_ready(engine: State<'_, Engine>) -> Result<Status, String> { Ok(engine.ready().await) }

/// La persona pide otro intento tras un fallo. Lo que pase se sabe con [`server_ready`].
#[tauri::command]
pub fn server_retry(engine: State<'_, Engine>) { if engine.0.wanted.load(Ordering::SeqCst) { engine.0.clone().want(); } }

/// `invoke("server_call", { method, params })`. No es un comando de Tauri como los demás porque esos no conservan
/// el orden: aquí se pasa por el hilo principal, y un mensaje no adelanta al cambio de permisos que iba antes.
pub fn answer(invoke: Invoke) {
    let (method, params) = match invoke.message.payload() {
        InvokeBody::Json(args) => (args["method"].as_str().unwrap_or_default().to_string(), args["params"].clone()),
        InvokeBody::Raw(_) => Default::default(),
    };
    let answer = invoke.message.webview_ref().state::<Engine>().call(&method, params);
    invoke.resolver.respond_async(async move { answer.await.map_err(InvokeError::from) });
}

/// Por aquí le llega cómo van sus chats. Al recargarse, la ventana pone otro.
#[tauri::command]
pub fn server_listen(engine: State<'_, Engine>, channel: Channel<Value>) { *lock(&engine.0.window) = Some(channel); }

#[cfg(test)]
mod tests {
    use super::*;
    use trex_core::Host;
    use trex_protocol::local::Listener;

    struct Folder(PathBuf);
    impl Host for Folder {
        fn data_dir(&self) -> Result<PathBuf, String> { Ok(self.0.clone()) }
        fn config_dir(&self) -> Result<PathBuf, String> { Ok(self.0.clone()) }
        fn local_data_dir(&self) -> Result<PathBuf, String> { Ok(self.0.clone()) }
        fn emit(&self, _: &str, _: Value) {}
    }

    fn engine(name: &str) -> (Engine, PathBuf) {
        let folder = std::env::temp_dir().join(format!("trex-motor-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("server")).unwrap();
        std::fs::write(folder.join("config.json"), r#"{"settings":{"localServer":true}}"#).unwrap();
        let place = Place { home: folder.join("server"), config: folder.join("config.json"), desktop: "com.trex.prueba".into() };
        (Engine::new(Core::new(Folder(folder.clone())), place, |_| {}), folder)
    }

    #[tokio::test]
    async fn the_window_only_reaches_its_chats() {
        let (engine, folder) = engine("permisos");
        assert!(engine.call("stop", json!({ "wait": false })).await.unwrap_err().contains("no puede pedir"));
        assert_eq!(engine.call(ReviewDesk::METHOD, json!({})).await.unwrap_err(), Error::NotRunning.to_string());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn turned_off_leaves_nothing_behind_and_still_attends() {
        let (engine, folder) = engine("apagado");
        engine.start(false);
        for _ in 0..200 { if engine.0.attending.load(Ordering::SeqCst) { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
        assert!(engine.0.attending.load(Ordering::SeqCst) && !folder.join("server").exists());
        assert_eq!(engine.ready().await, Status { state: Phase::Off, error: None, link: 0 });
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Un servidor que se corta nada más contestar no se reinicia sin fin.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_that_answers_nonsense_is_a_failure_and_not_a_wait() {
        let (engine, folder) = engine("averiado");
        let mut listener = Listener::bind(&folder.join("server")).await.unwrap();
        tokio::spawn(async move { while let Ok(stream) = listener.accept().await { drop(stream); } });
        engine.start(true);
        let status = engine.ready().await;
        assert!(status.state == Phase::Failed && status.error.is_some(), "{status:?}");
        assert!(engine.0.attending.load(Ordering::SeqCst), "sin servidor atiende la app");
        // Apagarlo quita el error; los chats nuevos ya no lo buscan.
        engine.saved(false);
        assert_eq!(engine.ready().await.state, Phase::Off);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
