//! La voz en la ventana: el micrófono y los altavoces son los de este equipo; los chats, los del servidor.
//!
//! El motor es `crates/trex-voice` y trabaja en sus hilos; lo que cuenta llega aquí por un canal y de [`Voice`] lo leen la cabecera
//! (`indicator.rs`), el cuadro de texto (`dictation.rs`) y Ajustes › Voz. Lo que se pide de viva voz se atiende en `call.rs`.
//! Todo nace apagado: hasta que se activa, aquí no hay nada en marcha.
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use trex_engine::voice::memory::{Memory, Options};
use trex_voice::{CloudVoice, Microphone, Voice as Engine, VoiceSettings, VoiceStatus};

use crate::host::{self as app, Source};
use crate::memo::Memo;
use crate::over::{confirm, Ask};
use crate::{clock, nav};

mod call;
mod desk;
mod dictation;
mod host;
pub mod indicator;
mod orb;
pub mod words;

use call::Call;
pub use call::Usage;
pub use dictation::{Dictation, Phase, Told, What};
use host::{Desktop, Said, Wishes};
use words::{Level, Utterance};

/// Con qué nombre guarda la ventana las opciones de las llamadas y lo que se recuerda de una a otra.
const OPTIONS: &str = "voz";
const TOPICS: &str = "voz-recuerdos";
/// Las frases que se enseñan en Ajustes.
const HEARD: usize = 6;
/// Durante una descarga el avance se consulta cada segundo.
const PROGRESS: Duration = Duration::from_secs(1);

/// Si Gemini puede ver la pantalla en esta llamada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sharing { pub available: bool, pub on: bool, pub failed: bool, pub asking: bool }

pub struct Voice {
    engine: Engine,
    host: Arc<Desktop>,
    /// Nada mientras no se ha preguntado por primera vez.
    status: Option<VoiceStatus>,
    /// Va aparte: cambia cuatro veces por segundo y casi nadie lo mira.
    pub level: Entity<Option<Level>>,
    pub heard: Vec<Utterance>,
    pub dictation: Entity<Dictation>,
    call: Call,
    sharing: Sharing,
    memory: Rc<RefCell<Memory>>,
    /// Se está preguntando por el estado, y si cambió algo mientras tanto.
    asking: Option<bool>,
    progress: Option<Task<()>>,
}

struct Here(Entity<Voice>);
impl Global for Here {}

struct Motor(Engine);
impl dictation::Motor for Motor {
    fn start(&self, target: &str, id: &str) -> Result<(), String> { self.0.start_dictation(target.into(), id.into()).map(|_| ()) }
    fn stop(&self, id: &str, flush: bool) -> bool { self.0.stop_dictation(id, flush) }
}

pub fn whole(cx: &App) -> Option<Entity<Voice>> { cx.try_global::<Here>().map(|here| here.0.clone()) }

/// Se pone una vez, al abrir la app. Si la persona dejó la escucha activada, empieza ya.
pub fn install(source: &Source, cx: &mut App) {
    let (said, mut asked) = mpsc::unbounded_channel();
    let wishes = Arc::new(Wishes::default());
    let host = Arc::new(Desktop::new(source, said, wishes.clone(), orb::start(cx)));
    let engine = Engine::new(host.clone());
    let voice = cx.new(|cx| Voice::new(engine.clone(), host, cx));
    cx.set_global(Here(voice.clone()));
    // Los ajustes llegan del servidor, y la ventana se abre después que esto.
    cx.defer(move |cx| if let Some(home) = nav::whole(cx) { cx.observe(&home, move |home, cx| wishes.read(home.read(cx))).detach(); });
    cx.spawn(async move |cx| {
        while let Some(said) = asked.recv().await {
            match said {
                Said::Event(name, what) => voice.update(cx, |voice, cx| voice.hear(&name, what, cx)),
                Said::Ask(question, answer) => {
                    let asked = cx.update(|cx| { app::show(cx); confirm(Ask::new("Trex · Gemini Live").message(question).confirm("Permitir"), None, cx) });
                    cx.spawn(async move |_| { let _ = answer.send(asked.await == Ok(true)); }).detach();
                }
            }
        }
    }).detach();
    // Lo que toque al salir (la esfera, el micrófono, la llamada) se recoge en el hilo principal.
    let leaving = engine.clone();
    cx.on_app_quit(move |_| { leaving.shutdown(); async {} }).detach();
    engine.begin();
}

impl Voice {
    fn new(engine: Engine, host: Arc<Desktop>, cx: &mut Context<Self>) -> Self {
        let read = |name| Memo::get(name, cx).unwrap_or_default();
        let memory = Memory::read(&read(OPTIONS), &read(TOPICS), clock::now());
        let motor = Rc::new(Motor(engine.clone()));
        let mut voice = Self {
            level: cx.new(|_| None), dictation: cx.new(|_| Dictation::new(motor)), call: Call::new(cx), engine, host, status: None, heard: Vec::new(), sharing: Sharing::default(),
            memory: Rc::new(RefCell::new(memory)), asking: None, progress: None,
        };
        // Lo que caducó se borra aunque no haya más llamadas.
        voice.keep(cx);
        voice.refresh(cx);
        voice
    }

    pub fn status(&self) -> Option<&VoiceStatus> { self.status.as_ref() }
    pub fn sharing(&self) -> Sharing { self.sharing }

    fn hear(&mut self, name: &str, what: Value, cx: &mut Context<Self>) {
        match name {
            "voice://status" => {
                // La fase se aplica al momento; lo demás se confirma preguntando.
                if let (Some(status), Some(phase)) = (&mut self.status, what["phase"].as_str()) { status.phase = known(phase); cx.notify(); }
                self.refresh(cx);
            }
            "voice://level" => if let Ok(level) = serde_json::from_value(what) { self.level.update(cx, |now, cx| if *now != Some(level) { *now = Some(level); cx.notify(); }); },
            "voice://dictation" => if let Ok(event) = serde_json::from_value(what) { self.dictation.update(cx, |dictation, cx| dictation.hear(event, cx)); },
            "voice://utterance" => if let Ok(said) = serde_json::from_value::<Utterance>(what) {
                self.heard.insert(0, said.clone());
                self.heard.truncate(HEARD);
                self.call.attend(said);
                cx.notify();
            },
            "voice://live" => self.hear_call(&what, cx),
            "voice://tool" => self.tool(&what, cx),
            "voice://desktop" => { (self.sharing.on, self.sharing.failed) = (what["sharing"] == true, what["error"] == true); cx.notify(); }
            _ => {}
        }
    }

    /// Pregunta cómo está todo sin parar la ventana. Si algo cambia mientras tanto, se vuelve a preguntar.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(again) = &mut self.asking { *again = true; return; }
        self.asking = Some(false);
        let engine = self.engine.clone();
        let status = cx.background_spawn(async move { engine.status() });
        cx.spawn(async move |voice, cx| {
            let status = status.await;
            let _ = voice.update(cx, |voice, cx| if voice.asking.take() == Some(true) { voice.refresh(cx) } else { voice.put(status, cx) });
        }).detach();
    }

    fn put(&mut self, status: VoiceStatus, cx: &mut Context<Self>) {
        if !words::listening(&status) { self.level.update(cx, |level, cx| if level.take().is_some() { cx.notify(); }); }
        self.progress = status.downloading.then(|| cx.spawn(async move |voice, cx| {
            cx.background_executor().timer(PROGRESS).await;
            let _ = voice.update(cx, |voice, cx| voice.refresh(cx));
        }));
        if self.status.as_ref() != Some(&status) { self.status = Some(status); cx.notify(); }
    }

    // --- Lo que se cambia en Ajustes ----------------------------------------------------------------

    /// Algo que puede tardar, hecho fuera de la interfaz. Al acabar se vuelve a mirar el estado.
    fn work<T: Send + 'static>(&self, work: impl FnOnce(Engine) -> Result<T, String> + Send + 'static, cx: &mut Context<Self>) -> oneshot::Receiver<Result<T, String>> {
        let (done, worked) = oneshot::channel();
        let engine = self.engine.clone();
        let result = cx.background_spawn(async move { work(engine) });
        cx.spawn(async move |voice, cx| {
            let result = result.await;
            let _ = voice.update(cx, |voice, cx| voice.refresh(cx));
            let _ = done.send(result);
        }).detach();
        worked
    }

    pub fn configure(&self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) -> oneshot::Receiver<Result<(), String>> {
        let mut settings = self.status.as_ref().map(VoiceSettings::from);
        if let Some(settings) = &mut settings { change(settings); }
        self.work(move |engine| engine.configure(settings.ok_or("La voz todavía se está comprobando.")?).map(|_| ()), cx)
    }

    pub fn microphones(&self, cx: &mut Context<Self>) -> oneshot::Receiver<Result<Vec<Microphone>, String>> { self.work(|engine| engine.microphones(), cx) }
    pub fn cloud_voices(&self, cx: &mut Context<Self>) -> oneshot::Receiver<Result<Vec<CloudVoice>, String>> { self.work(|engine| engine.cloud_voices(), cx) }

    /// Guarda una clave, o la quita con `None`. No se puede volver a leer.
    pub fn key(&self, provider: &'static str, key: Option<String>, cx: &mut Context<Self>) -> oneshot::Receiver<Result<(), String>> {
        self.work(move |engine| match key { Some(key) => engine.set_key(provider, &key), None => engine.clear_key(provider) }, cx)
    }

    /// Solo tras un clic: son cientos de megas.
    pub fn download(&mut self, dictation: bool, cx: &mut Context<Self>) -> oneshot::Receiver<Result<(), String>> {
        let done = self.work(move |engine| if dictation { engine.download_dictation() } else { engine.download_models() }.map(|_| ()), cx);
        if let Some(status) = &mut self.status {
            (status.downloading, status.downloaded_bytes) = (true, 0);
            if dictation { status.total_bytes = status.dictation_bytes; }
        }
        self.progress = Some(cx.spawn(async move |voice, cx| { cx.background_executor().timer(PROGRESS).await; let _ = voice.update(cx, |voice, cx| voice.refresh(cx)); }));
        cx.notify();
        done
    }

    pub fn try_orb(&self) -> Result<(), String> { self.engine.try_orb() }

    // --- Lo que se pulsa en la cabecera -----------------------------------------------------------

    pub fn hang_up(&self) { self.engine.hang_up(); }
    pub fn hush(&self) { self.engine.hush(); }

    /// Empieza o deja de enseñarle la pantalla a Gemini. Sin `on`, solo pregunta si se puede.
    pub fn share(&mut self, on: Option<bool>, cx: &mut Context<Self>) {
        self.sharing.asking = on.is_some();
        let engine = self.engine.clone();
        let asked = trex_voice::Host::runtime(&*self.host).spawn(async move { engine.share_screen(on).await });
        cx.spawn(async move |voice, cx| {
            let told = asked.await;
            let _ = voice.update(cx, |voice, cx| {
                voice.sharing.asking = false;
                match told { Ok(Ok((available, on))) => voice.sharing = Sharing { available, on, ..Default::default() }, _ => voice.sharing.failed = true }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    // --- Las opciones de las llamadas ---------------------------------------------------------------

    pub fn options(&self) -> Options { self.memory.borrow().options() }
    pub fn memories(&self) -> usize { self.memory.borrow().topics().len() }

    pub fn set_options(&mut self, change: impl FnOnce(&mut Options), cx: &mut Context<Self>) {
        let mut options = self.options();
        change(&mut options);
        self.memory.borrow_mut().configure(options);
        self.keep(cx);
    }

    pub fn forget(&mut self, cx: &mut Context<Self>) { self.memory.borrow_mut().forget(); self.keep(cx); }

    fn keep(&self, cx: &mut Context<Self>) {
        let (options, topics) = { let memory = self.memory.borrow(); (json!(memory.options()), json!(memory.topics())) };
        // Sin nada que guardar no se apunta nada.
        for (name, value, empty) in [(OPTIONS, options, json!(Options::default())), (TOPICS, topics, json!([]))] {
            if Memo::get(name, cx).is_some() || value != empty { Memo::set(name, value, cx); }
        }
        cx.notify();
    }
}

fn known(phase: &str) -> &'static str { ["loading", "idle", "hearing", "transcribing", "speaking", "live", "dictating"].into_iter().find(|known| *known == phase).unwrap_or("off") }
