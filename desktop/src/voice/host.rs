//! Lo que la voz necesita de la app: sus carpetas, sus ajustes, a quién avisar y la ventana de la esfera. El motor lo llama desde sus
//! hilos, así que lo que es de la interfaz va por un canal.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::{mpsc, oneshot};
use trex_voice::orb::Pane;
use trex_voice::{Host, Later};

use crate::home::Home;
use crate::host::{id, Source};

/// Lo que llega del motor.
pub enum Said {
    Event(String, Value),
    /// Algo que la persona tiene que permitir.
    Ask(String, oneshot::Sender<bool>),
}

/// Lo que dicen los ajustes y el motor consulta cuando le hace falta.
#[derive(Default)]
pub struct Wishes { still: AtomicBool, screen: AtomicBool }

impl Wishes {
    pub fn read(&self, home: &Home) {
        self.still.store(home.settings.rest.get("motion").is_some_and(|motion| motion == "reduced"), Ordering::Relaxed);
        let (all, live) = (&home.settings, home.on("desktopLive", false));
        self.screen.store(all.desktop_enabled && all.desktop_fast && all.desktop_assist && live, Ordering::Relaxed);
    }
}

pub struct Desktop { data: PathBuf, local: PathBuf, said: mpsc::UnboundedSender<Said>, wishes: Arc<Wishes>, orb: Arc<dyn Pane>, runtime: OnceLock<Runtime>, #[cfg(feature = "pruebas")] bench: Option<Bench> }

impl Desktop {
    pub fn new(source: &Source, said: mpsc::UnboundedSender<Said>, wishes: Arc<Wishes>, orb: Arc<dyn Pane>) -> Self {
        let local = heavy(source);
        Self {
            #[cfg(feature = "pruebas")]
            bench: Bench::asked(&local),
            data: source.data().into(), local, said, wishes, orb, runtime: OnceLock::new(),
        }
    }
}

/// Dónde van los modelos, que pesan cientos de megas: en Windows, fuera de la carpeta que se lleva de un equipo a otro.
fn heavy(source: &Source) -> PathBuf {
    match source {
        Source::Own(_) if cfg!(windows) => std::env::var_os("LOCALAPPDATA").map(|folder| Path::new(&folder).join(id())).unwrap_or_else(|| source.data().into()),
        _ => source.data().into(),
    }
}

impl Host for Desktop {
    fn data_dir(&self) -> Result<PathBuf, String> { Ok(self.data.clone()) }
    fn local_data_dir(&self) -> Result<PathBuf, String> { Ok(self.local.clone()) }
    fn emit(&self, event: &str, payload: Value) { let _ = self.said.send(Said::Event(event.into(), payload)); }

    /// Solo hace falta en una llamada: hasta la primera no hay hilos de más.
    fn runtime(&self) -> Handle {
        self.runtime.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("voz").enable_all().build().expect("sin hilos para la voz")).handle().clone()
    }

    fn still(&self) -> bool { self.wishes.still.load(Ordering::Relaxed) }
    fn screen_allowed(&self) -> bool { self.wishes.screen.load(Ordering::Relaxed) }

    fn approve(&self, question: String) -> Later<bool> {
        let (answer, answered) = oneshot::channel();
        let _ = self.said.send(Said::Ask(question, answer));
        Box::pin(async move { answered.await.unwrap_or(false) })
    }

    /// Va junto al de la app.
    fn desktop_tool(&self) -> Result<PathBuf, String> {
        let name = format!("trex-agent{}", std::env::consts::EXE_SUFFIX);
        let beside = std::env::current_exe().map_err(|error| error.to_string())?.with_file_name(&name);
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../trex-cli/target/debug").join(&name);
        [Some(beside), cfg!(debug_assertions).then_some(built)].into_iter().flatten().find(|path| path.is_file()).ok_or_else(|| "Trex CLI no está instalado. Activa «Instalar Trex CLI» al ejecutar el instalador de Trex.".into())
    }

    fn orb(&self) -> Option<Arc<dyn Pane>> { Some(self.orb.clone()) }

    #[cfg(feature = "pruebas")]
    fn sound(&self) -> Arc<dyn trex_voice::Sound> { match &self.bench { Some(bench) => Arc::new(bench.sound.clone()), None => Arc::new(trex_voice::Device) } }
    #[cfg(feature = "pruebas")]
    fn endpoint(&self) -> String { self.bench.as_ref().and_then(|bench| bench.endpoint.clone()).unwrap_or_else(|| trex_voice::ENDPOINT.into()) }
}

/// Sin micrófono ni altavoces: con `TREX_VOZ=<carpeta>` oye las líneas que se añadan a `oye.txt` y apunta en `sonado.txt` lo que diría.
/// Llama a `TREX_VOZ_DESTINO` en vez de a Google.
#[cfg(feature = "pruebas")]
struct Bench { sound: trex_voice::bench::Bench, endpoint: Option<String> }

#[cfg(feature = "pruebas")]
impl Bench {
    fn asked(data: &Path) -> Option<Self> {
        let folder = PathBuf::from(std::env::var_os("TREX_VOZ")?);
        let endpoint = std::env::var("TREX_VOZ_DESTINO").ok();
        // Los modelos tampoco son de verdad. Solo en los datos de una prueba.
        if std::env::var_os("TREX_VOZ_MODELOS").is_some() { let _ = trex_voice::bench::pretend(data, true); }
        Some(Self { sound: trex_voice::bench::Bench::reading(folder.join("oye.txt")), endpoint: Some(endpoint.unwrap_or_else(|| "ws://127.0.0.1:9".into())) })
    }
}
