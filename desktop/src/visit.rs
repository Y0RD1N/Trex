//! Las visitas a los servidores de otros equipos. Cada una entra por SSH, atiende lo que pide la ventana y, si se corta, vuelve a entrar
//! sola. Lo que necesita a la persona (una contraseña, confiar en un equipo nuevo, instalar el servidor) solo se pregunta cuando ella
//! lo ha pedido: al abrir Trex no salta ninguna ventana.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch, OnceCell};
use tokio::task::AbortHandle;
use trex_protocol::{Client, Home};
use trex_ssh::{Host, Package, Question, Questions, Trouble};

use crate::link::{serve, News, Order, Screens, CUT};

const SHORTEST: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(60);
/// De dónde baja el otro equipo su servidor cuando la app no lo lleva al lado.
const RELEASES: &str = "https://github.com/Y0RD1N/Trex/releases/download";

/// Cómo va una visita.
pub enum Visit {
    Entering,
    Installing,
    On,
    Home(Box<Home>),
    /// Hace falta la persona para entrar, y no estaba pidiéndolo.
    Locked,
    /// No hay conexión, y si se volverá a probar sola.
    Off(Trouble, bool),
    Asks(Question),
    /// Este equipo ya puede entrar sin contraseña, o por qué no.
    Admitted(Result<(), Trouble>),
}

/// Lo que se le dice a una visita.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call { Enter, Install }

struct Going { host: Host, by_hand: Arc<AtomicBool>, calls: mpsc::UnboundedSender<Call>, task: AbortHandle }

#[derive(Clone)]
pub struct Visits(Arc<Inner>);

struct Inner { runtime: Handle, place: PathBuf, news: mpsc::UnboundedSender<News>, facing: watch::Receiver<bool>, questions: OnceCell<Questions>, going: Mutex<HashMap<String, Going>> }

impl Visits {
    /// `place` es una carpeta solo para las preguntas de `ssh`.
    pub fn new(runtime: Handle, place: PathBuf, news: mpsc::UnboundedSender<News>, facing: watch::Receiver<bool>) -> Self { Self(Arc::new(Inner { runtime, place, news, facing, questions: OnceCell::new(), going: Mutex::default() })) }

    pub fn start(&self, key: &str, host: Host, by_hand: bool, asked: mpsc::UnboundedReceiver<Order>, now: watch::Sender<u64>, screens: Screens) {
        self.stop(key);
        let (calls, called) = mpsc::unbounded_channel();
        let by_hand = Arc::new(AtomicBool::new(by_hand));
        let trip = Trip { inner: self.0.clone(), key: key.into(), host: host.clone(), by_hand: by_hand.clone(), called, asked, now, screens };
        let task = self.0.runtime.spawn(async move { let _ = trip.go().await; }).abort_handle();
        self.0.going.lock().unwrap().insert(key.into(), Going { host, by_hand, calls, task });
    }

    pub fn call(&self, key: &str, call: Call) {
        if let Some(going) = self.0.going.lock().unwrap().get(key) { going.by_hand.store(true, Ordering::Relaxed); let _ = going.calls.send(call); }
    }

    /// Pide al otro equipo que deje entrar a este con su clave, sin contraseña.
    pub fn admit(&self, key: &str) {
        let Some(host) = self.0.going.lock().unwrap().get(key).map(|going| going.host.clone()) else { return };
        let (inner, key) = (self.0.clone(), key.to_string());
        self.0.runtime.spawn(async move {
            let done = match inner.questions().await { Ok(questions) => trex_ssh::admit(&host, questions).await, Err(trouble) => Err(trouble) };
            let _ = inner.news.send(News::Visit(key, Visit::Admitted(done)));
        });
    }

    pub fn stop(&self, key: &str) {
        let Some(gone) = self.0.going.lock().unwrap().remove(key) else { return };
        gone.task.abort();
        if let Some(questions) = self.0.questions.get() { questions.forget(&gone.host); }
    }
}

impl Inner {
    /// El sitio al que pregunta `ssh`. Lo que pregunte una visita que no pidió la persona se queda sin contestar.
    async fn questions(self: &Arc<Self>) -> Result<&Questions, Trouble> {
        self.questions.get_or_try_init(|| async {
            let program = std::env::current_exe()?;
            std::fs::create_dir_all(&self.place)?;
            let (questions, mut asked) = Questions::open(&self.place, program).await?;
            let inner = Arc::downgrade(self);
            tokio::spawn(async move {
                while let Some(question) = asked.recv().await {
                    let Some(inner) = inner.upgrade() else { return };
                    let key = inner.going.lock().unwrap().iter().find(|(_, going)| going.host == question.host && going.by_hand.load(Ordering::Relaxed)).map(|(key, _)| key.clone());
                    if let Some(key) = key { let _ = inner.news.send(News::Visit(key, Visit::Asks(question))); }
                }
            });
            Ok(questions)
        }).await.map_err(|error: std::io::Error| Trouble::Other(format!("No se pudo preparar la entrada por SSH: {error}")))
    }
}

struct Trip { inner: Arc<Inner>, key: String, host: Host, by_hand: Arc<AtomicBool>, called: mpsc::UnboundedReceiver<Call>, asked: mpsc::UnboundedReceiver<Order>, now: watch::Sender<u64>, screens: Screens }

impl Trip {
    fn tell(&self, how: Visit) -> Option<()> { self.inner.news.send(News::Visit(self.key.clone(), how)).ok() }

    /// `None` cuando ya no hay ventana o se quitó el servidor.
    async fn go(mut self) -> Option<()> {
        let (mut count, mut pause, mut installs) = (0, SHORTEST, false);
        loop {
            self.tell(if installs { Visit::Installing } else { Visit::Entering })?;
            let entered = tokio::select! { entered = enter(&self.inner, &self.host, installs) => entered, () = refuse(&mut self.asked) => return None };
            let trouble = match entered {
                Ok(client) => {
                    self.by_hand.store(false, Ordering::Relaxed);
                    (count, pause) = (count + 1, SHORTEST);
                    self.now.send_replace(count);
                    installs = tokio::select! { served = serve(client, Some(&self.key), &mut self.asked, &self.inner.news, &self.screens, self.inner.facing.clone()) => { served?; false } () = update(&mut self.called) => true };
                    self.now.send_replace(0);
                    if installs { continue; }
                    Trouble::Other("Se cortó la conexión con el equipo.".into())
                }
                Err(trouble) => trouble,
            };
            let (asked_for, again) = (self.by_hand.swap(false, Ordering::Relaxed), matches!(trouble, Trouble::Other(_)) && !installs);
            self.tell(if trouble == Trouble::Cancelled && !asked_for { Visit::Locked } else { Visit::Off(trouble, again) })?;
            installs = tokio::select! {
                call = self.called.recv() => { pause = SHORTEST; call? == Call::Install }
                () = tokio::time::sleep(pause), if again => { pause = (pause * 2).min(LONGEST); false }
                () = refuse(&mut self.asked) => return None,
            };
        }
    }
}

/// Acaba cuando la persona pide poner al día el servidor. Entrar donde ya se está no es nada.
async fn update(called: &mut mpsc::UnboundedReceiver<Call>) { loop { match called.recv().await { Some(Call::Install) => return, Some(Call::Enter) => {} None => std::future::pending().await } } }

/// Lo que se pide sin conexión no se queda esperando. Acaba cuando ya nadie puede pedir nada.
async fn refuse(asked: &mut mpsc::UnboundedReceiver<Order>) { while let Some(order) = asked.recv().await { order.refuse(CUT); } }

async fn enter(inner: &Arc<Inner>, host: &Host, installs: bool) -> Result<Client, Trouble> {
    let questions = inner.questions().await?;
    if installs {
        let (system, machine) = trex_ssh::look(host, questions).await?;
        trex_ssh::install(host, questions, package(&system, &machine)?).await?;
    }
    trex_ssh::connect(host, questions).await
}

/// Cómo se llama el paquete del servidor para un equipo.
fn named(system: &str, machine: &str) -> Result<String, Trouble> {
    let arch = match machine { "aarch64" | "arm64" => "arm64", "x86_64" | "amd64" => "x64", _ => return Err(Trouble::Other(format!("El servidor de Trex necesita un sistema de 64 bits y el de ese equipo es «{machine}»."))) };
    let system = match system { "Linux" => "linux", "Darwin" => "macos", _ => return Err(Trouble::Other(format!("Todavía no se puede instalar el servidor de Trex en «{system}» desde aquí."))) };
    Ok(format!("trex-server-{system}-{arch}.tar.gz"))
}

/// El servidor que se instala: el que la app lleva al lado o el publicado con esta misma versión, que se baja el propio equipo.
fn package(system: &str, machine: &str) -> Result<Package, Trouble> {
    let name = named(system, machine)?;
    let beside = std::env::current_exe().ok().and_then(|app| Some(app.parent()?.join("servidores")));
    let built = cfg!(any(debug_assertions, feature = "pruebas")).then(|| std::env::var_os("TREX_SERVER_PACKAGES").map_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../crates/target/package").into(), PathBuf::from));
    let found = [beside, built].into_iter().flatten().find_map(|folder| std::fs::read(folder.join(&name)).ok());
    Ok(found.map_or_else(|| Package::From(format!("{RELEASES}/v{}/{name}", env!("CARGO_PKG_VERSION"))), Package::Bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_computer_gets_its_own_server() {
        for (system, machine, name) in [("Linux", "aarch64", "trex-server-linux-arm64.tar.gz"), ("Linux", "x86_64", "trex-server-linux-x64.tar.gz"), ("Darwin", "arm64", "trex-server-macos-arm64.tar.gz")] { assert_eq!(named(system, machine).as_deref(), Ok(name)); }
        for (system, machine) in [("Linux", "armv7l"), ("MINGW64_NT-10.0", "x86_64"), ("", "")] { assert!(named(system, machine).is_err(), "{system} {machine}"); }
    }
}
