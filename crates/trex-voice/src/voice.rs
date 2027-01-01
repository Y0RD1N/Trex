//! Modo llamada: trex escucha el micrófono y entiende lo que se le dice.
//!
//! Apagado por defecto. Al activarlo en Ajustes, un hilo captura el micrófono,
//! un detector de voz (Silero VAD) recorta cada frase y Whisper la transcribe,
//! todo en este equipo. Solo las frases que empiezan llamando a trex ("oye
//! trex…") y las que siguen durante la ventana de conversación se envían al
//! frontend; el resto se descarta aquí mismo.
//!
//! En silencio solo quedan abiertos el micrófono y el detector de voz: Whisper
//! (~400 MB en memoria) se carga al oír voz y se libera tras dos minutos sin uso.
//!
//! Los modelos (~150 MB) no vienen con trex: se descargan tras un clic explícito (ver `models.rs`).
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cloud::{self, CloudVoice, Failure};
use crate::live::{self, LiveState};
use crate::models::{dictation_bytes, dictation_installed, download_dictation, download_models, models_installed, pending_download, runtime_ready, speech_installed};
use crate::orb::{self, Look, Orb, Signals};
use crate::{keys, lock, App, Host, Microphone};

const CONFIG_FILE: &str = "voice.json";
const EVENT_STATUS: &str = "voice://status";
const EVENT_DICTATION: &str = "voice://dictation";
/// Tras llamar a trex, cuánto tiempo se sigue escuchando sin repetir su nombre.
#[cfg(windows)]
pub(crate) const CONVERSATION_WINDOW: Duration = Duration::from_secs(20);
#[cfg(not(windows))]
pub(crate) const ONLY_WINDOWS: &str = "El modo llamada solo funciona en Windows por ahora.";
/// Lo que trex dice al probar la esfera.
const PRACTICE: &str = "Hola, soy trex. Así me verás mientras hablamos.";

// --- Configuración guardada ---------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct VoiceConfig {
    pub enabled: bool,
    /// Capturar sin el procesado del controlador (ver `capture.rs`).
    pub raw_capture: bool,
    /// Micrófono elegido (su id en Windows); vacío = el predeterminado del sistema.
    pub device: String,
    /// Quién conversa: "local" (Whisper + Claude, sin costo) o "live" (Gemini Live, de pago).
    pub mode: String,
    /// Voz de Gemini en el modo en tiempo real.
    pub live_voice: String,
    /// En tiempo real, dejar que la persona interrumpa a trex. Requiere auriculares.
    pub barge_in: bool,
    /// Voz de las respuestas en el modo local: "local" o "elevenlabs".
    pub speech: String,
    /// Voz elegida de ElevenLabs (su id).
    pub cloud_voice: String,
    /// Enseñar la esfera al llamar a trex (ver `orb.rs`).
    pub orb: bool,
    /// Sonidos de activación y cierre de la esfera.
    pub orb_sounds: bool,
    /// Dónde aparece: "corner" | "center" | "trex".
    pub orb_position: String,
    /// Tamaño: "small" | "medium" | "large".
    pub orb_size: String,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            enabled: false, raw_capture: true, device: String::new(),
            mode: "local".into(), live_voice: live::DEFAULT_VOICE.into(), barge_in: true,
            speech: "local".into(), cloud_voice: String::new(),
            orb: true, orb_sounds: true, orb_position: "corner".into(), orb_size: "medium".into(),
        }
    }
}

fn config_path(app: &dyn Host) -> Result<PathBuf, String> { Ok(app.data_dir()?.join(CONFIG_FILE)) }

fn load_config(app: &dyn Host) -> VoiceConfig {
    let Ok(path) = config_path(app) else { return VoiceConfig::default() };
    let Ok(text) = std::fs::read_to_string(path) else { return VoiceConfig::default() };
    serde_json::from_str(&text).unwrap_or_default()
}

fn save_config(app: &dyn Host, config: &VoiceConfig) -> Result<(), String> {
    let path = config_path(app)?;
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, text).map_err(|e| format!("No se pudo guardar la configuración de voz: {e}"))?;
    std::fs::rename(&temporary, &path).map_err(|e| format!("No se pudo guardar la configuración de voz: {e}"))
}

// --- Estado -------------------------------------------------------------------

pub(crate) struct Inner {
    pub app: App,
    pub config: Mutex<VoiceConfig>,
    /// "off" | "loading" | "idle" | "hearing" | "transcribing" | "speaking" | "live" | "dictating"
    phase: Mutex<&'static str>,
    error: Mutex<Option<String>>,
    /// Último fallo de la voz de nube; se borra cuando vuelve a sonar bien.
    speech_error: Mutex<Option<String>>,
    /// Una captura por vez, ligada tanto al chat como al intento que la abrió.
    pub dictation: Mutex<Option<Arc<DictationRequest>>>,
    downloading: AtomicBool,
    pub downloaded: AtomicU64,
    /// Bytes de la descarga en curso (lo que faltaba al empezarla).
    pub download_total: AtomicU64,
    /// trex está hablando: el motor ignora el micrófono para no oírse a sí mismo.
    pub speaking: AtomicBool,
    /// Cada frase nueva interrumpe a la anterior.
    speech: AtomicU64,
    /// Generación del motor: al apagar o reconfigurar, el hilo anterior se retira solo.
    pub generation: AtomicU64,
    engine_control: Mutex<()>,
    /// Hasta cuándo se aceptan frases sin «oye trex» (la ventana de conversación).
    pub conversation: Mutex<Option<Instant>>,
    /// Respuestas que Claude está preparando ahora mismo.
    thinking: AtomicU32,
    /// La llamada en tiempo real.
    pub live: LiveState,
    /// La esfera que aparece al llamar a trex.
    pub orb: Orb,
}

/// La voz en marcha. Copiarla es barato: todas las copias comparten el mismo estado.
#[derive(Clone)]
pub struct Voice(Arc<Inner>);

/// Mientras vive, cuenta como una respuesta que Claude está preparando.
pub struct ThinkingGuard(Arc<Inner>);

impl Drop for ThinkingGuard {
    fn drop(&mut self) { self.0.thinking.fetch_sub(1, Ordering::SeqCst); }
}

pub(crate) struct DictationRequest {
    target: String,
    id: String,
    pub started_at: Instant,
    finish_at: Mutex<Option<Instant>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationEvent<'a> {
    target: &'a str,
    id: &'a str,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    segment: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl DictationRequest {
    pub fn finish_at(&self) -> Option<Instant> { *lock(&self.finish_at) }

    pub fn current(&self, inner: &Inner) -> bool {
        lock(&inner.dictation).as_deref().is_some_and(|current| std::ptr::eq(current, self))
    }

    pub fn emit(&self, inner: &Inner, kind: &'static str, segment: Option<u32>, text: Option<String>) {
        if self.current(inner) {
            inner.emit(EVENT_DICTATION, DictationEvent { target: &self.target, id: &self.id, kind, segment, text, error: None });
        }
    }

    pub fn end(&self, inner: &Inner, error: Option<String>) {
        let mut current = lock(&inner.dictation);
        if current.as_deref().is_none_or(|entry| !std::ptr::eq(entry, self)) { return; }
        *current = None;
        drop(current);
        inner.emit(EVENT_DICTATION, DictationEvent {
            target: &self.target, id: &self.id, kind: "ended", segment: None, text: None, error,
        });
    }
}

fn interrupt_dictation(inner: &Inner, reason: String) {
    let request = lock(&inner.dictation).clone();
    if let Some(request) = request { request.end(inner, Some(reason)); }
}

impl Inner {
    pub fn emit(&self, event: &str, payload: impl Serialize) {
        if let Ok(payload) = serde_json::to_value(payload) { self.app.emit(event, payload); }
    }

    pub fn set_phase(&self, phase: &'static str) {
        {
            let mut current = lock(&self.phase);
            if *current == phase { return; }
            *current = phase;
        }
        self.emit(EVENT_STATUS, json!({ "phase": phase }));
    }
}

fn stop(inner: &Arc<Inner>) {
    inner.generation.fetch_add(1, Ordering::SeqCst);
    // Sin motor no hay conversación: la esfera, si estaba a la vista, se despide.
    *lock(&inner.conversation) = None;
    inner.set_phase("off");
}

// --- Esfera -----------------------------------------------------------------------

/// Cómo debe verse la esfera, o `None` si está desactivada.
fn orb_look(inner: &Inner) -> Option<Look> {
    let config = lock(&inner.config).clone();
    config.orb.then(|| Look { position: config.orb_position, size: config.orb_size, sounds: config.orb_sounds, reduced: inner.app.still() })
}

/// Lo que la esfera necesita saber del motor y de la llamada en tiempo real.
#[cfg_attr(not(windows), allow(dead_code))]
fn orb_signals(inner: &Inner) -> Signals {
    Signals {
        open: lock(&inner.conversation).is_some_and(|until| Instant::now() < until),
        thinking: inner.thinking.load(Ordering::SeqCst) > 0,
        transcribing: *lock(&inner.phase) == "transcribing",
        speaking: inner.speaking.load(Ordering::SeqCst),
        live: inner.live.active().then(|| inner.live.connecting()),
        live_tools: inner.live.tools_pending(),
    }
}

/// trex oyó su nombre: abre la ventana de conversación y enseña la esfera si no está ya.
#[cfg(windows)]
pub(crate) fn summon(inner: &Arc<Inner>) {
    *lock(&inner.conversation) = Some(Instant::now() + CONVERSATION_WINDOW);
    let Some(look) = orb_look(inner) else { return };
    let watched = inner.clone();
    inner.orb.wake(look, move || orb_signals(&watched));
}

/// Arranca el motor con la configuración actual (o deja anotado por qué no).
fn start(state: &Voice) {
    let _control = lock(&state.0.engine_control);
    start_locked(state);
}

fn start_locked(state: &Voice) {
    let inner = state.0.clone();
    stop(&inner);
    *lock(&inner.error) = None;
    let config = lock(&inner.config).clone();
    // Con el modo llamada apagado, el motor solo corre mientras se dicta.
    if !config.enabled && lock(&inner.dictation).is_none() { return; }
    #[cfg(not(windows))]
    {
        *lock(&inner.error) = Some(ONLY_WINDOWS.into());
    }
    #[cfg(windows)]
    {
        let Some(models) = inner.models_dir().filter(|dir| models_installed(dir)) else {
            *lock(&inner.error) = Some("Faltan los modelos de voz: descárgalos para empezar a escuchar.".into());
            return;
        };
        let generation = inner.generation.load(Ordering::SeqCst);
        inner.set_phase("loading");
        let spawned = std::thread::Builder::new().name("trex-voice".into()).spawn({
            let inner = inner.clone();
            move || {
                let result = crate::engine::run(&inner, generation, &models, &config);
                if cfg!(debug_assertions) { eprintln!("[voz] el motor terminó: {result:?}"); }
                // Un motor reemplazado no toca el estado del que lo sustituyó.
                let _control = lock(&inner.engine_control);
                if inner.generation.load(Ordering::SeqCst) != generation { return; }
                if let Err(error) = result {
                    // El intento recibe el fallo incluso si todavía estaba abriendo el micrófono.
                    inner.set_phase("off");
                    interrupt_dictation(&inner, error.clone());
                    *lock(&inner.error) = Some(error);
                }
                inner.set_phase("off");
                inner.emit(EVENT_STATUS, json!({ "phase": "off" }));
                // Una solicitud puede llegar justo cuando se está cerrando el micrófono.
                if lock(&inner.dictation).as_ref().is_some_and(|request| request.finish_at().is_none()) {
                    start_locked(&Voice(inner.clone()));
                }
            }
        });
        if let Err(error) = spawned {
            *lock(&inner.error) = Some(format!("No se pudo iniciar el motor de voz: {error}"));
            inner.set_phase("off");
        }
    }
}

// --- Estado para Ajustes ------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    /// `false` en los sistemas donde el modo llamada aún no existe.
    pub supported: bool,
    pub enabled: bool,
    pub raw_capture: bool,
    /// Micrófono elegido; vacío = el predeterminado del sistema.
    pub device: String,
    pub mode: String,
    pub live_voice: String,
    pub live_voices: &'static [&'static str],
    pub barge_in: bool,
    pub speech: String,
    pub cloud_voice: String,
    /// Hay clave guardada. El valor de la clave nunca sale de Rust.
    pub has_gemini_key: bool,
    pub has_cloud_key: bool,
    /// Por qué la voz de nube no sonó la última vez (se usó la local).
    pub speech_error: Option<String>,
    pub phase: &'static str,
    pub error: Option<String>,
    pub models_installed: bool,
    /// La voz neuronal de trex está instalada; si no, habla con la de Windows.
    pub speech_installed: bool,
    /// El modelo del dictado está instalado; si no, se dicta con el modelo base.
    pub dictation_installed: bool,
    pub dictation_bytes: u64,
    /// Chat al que se está dictando ahora, si hay alguno.
    pub dictating: Option<String>,
    pub downloading: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub orb: bool,
    pub orb_sounds: bool,
    pub orb_position: String,
    pub orb_size: String,
}

fn status_of(state: &Voice) -> VoiceStatus {
    let inner = &state.0;
    let config = lock(&inner.config).clone();
    let downloading = inner.downloading.load(Ordering::SeqCst);
    let missing = match (inner.models_dir(), inner.speech_dir()) {
        (Some(listen), Some(speech)) => pending_download(&listen, &speech, cfg!(windows) && !runtime_ready(inner)).2,
        _ => 0,
    };
    VoiceStatus {
        supported: inner.app.sound().available(),
        enabled: config.enabled,
        raw_capture: config.raw_capture,
        device: config.device.clone(),
        mode: config.mode.clone(),
        live_voice: config.live_voice.clone(),
        live_voices: live::VOICES,
        barge_in: config.barge_in,
        speech: config.speech.clone(),
        cloud_voice: config.cloud_voice.clone(),
        has_gemini_key: keys::has(&*inner.app, "gemini"),
        has_cloud_key: keys::has(&*inner.app, "elevenlabs"),
        speech_error: lock(&inner.speech_error).clone(),
        phase: *lock(&inner.phase),
        error: lock(&inner.error).clone(),
        // Sin las bibliotecas de reconocimiento los modelos no sirven: cuentan como una sola descarga.
        models_installed: inner.models_dir().is_some_and(|dir| models_installed(&dir)) && runtime_ready(inner),
        speech_installed: inner.speech_dir().is_some_and(|dir| speech_installed(&dir)),
        dictation_installed: inner.dictation_dir().is_some_and(|dir| dictation_installed(&dir)),
        dictation_bytes: dictation_bytes(),
        dictating: lock(&inner.dictation).as_ref().map(|request| request.target.clone()),
        downloading,
        downloaded_bytes: inner.downloaded.load(Ordering::SeqCst),
        // Durante la descarga, lo que faltaba al empezar; si no, lo que falta ahora.
        total_bytes: if downloading { inner.download_total.load(Ordering::SeqCst) } else { missing },
        orb: config.orb,
        orb_sounds: config.orb_sounds,
        orb_position: config.orb_position.clone(),
        orb_size: config.orb_size.clone(),
    }
}

// --- Lo que se le puede pedir ---------------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    pub enabled: bool,
    pub raw_capture: bool,
    #[serde(default)] pub device: String,
    #[serde(default)] pub mode: String,
    #[serde(default)] pub live_voice: String,
    #[serde(default = "yes")] pub barge_in: bool,
    #[serde(default)] pub speech: String,
    #[serde(default)] pub cloud_voice: String,
    #[serde(default = "yes")] pub orb: bool,
    #[serde(default = "yes")] pub orb_sounds: bool,
    #[serde(default)] pub orb_position: String,
    #[serde(default)] pub orb_size: String,
}

impl From<&VoiceStatus> for VoiceSettings {
    fn from(status: &VoiceStatus) -> Self {
        let VoiceStatus { enabled, raw_capture, barge_in, orb, orb_sounds, .. } = *status;
        let VoiceStatus { device, mode, live_voice, speech, cloud_voice, orb_position, orb_size, .. } = status.clone();
        Self { enabled, raw_capture, device, mode, live_voice, barge_in, speech, cloud_voice, orb, orb_sounds, orb_position, orb_size }
    }
}

fn yes() -> bool { true }

/// Un valor de una lista cerrada, o el primero de la lista si no está.
fn one_of(value: &str, allowed: &[&str], fallback: &str) -> String {
    if allowed.contains(&value) { value.into() } else { fallback.into() }
}

/// ¿Hace falta reiniciar la escucha? La voz de las respuestas y la esfera se cambian en caliente.
fn engine_changed(previous: &VoiceConfig, next: &VoiceConfig) -> bool {
    let unchanged = VoiceConfig {
        speech: previous.speech.clone(), cloud_voice: previous.cloud_voice.clone(),
        orb: previous.orb, orb_sounds: previous.orb_sounds, orb_position: previous.orb_position.clone(), orb_size: previous.orb_size.clone(),
        ..next.clone()
    };
    unchanged != *previous
}

/// Una descarga en curso. Al soltarla deja de estarlo, también si falló.
struct Downloading(Arc<Inner>);

impl Downloading {
    fn begin(inner: &Arc<Inner>) -> Result<Self, String> {
        if inner.downloading.swap(true, Ordering::SeqCst) { return Err("Ya hay una descarga de modelos de voz en curso.".into()); }
        Ok(Self(inner.clone()))
    }
}

impl Drop for Downloading {
    fn drop(&mut self) { self.0.downloading.store(false, Ordering::SeqCst); }
}

const NO_FOLDER: &str = "No se encontró la carpeta de datos de la app.";

/// Lo que dice «bloquea» lee del disco, de la red o espera a que algo suene: se llama fuera del hilo de la ventana.
impl Voice {
    /// La voz con la configuración guardada. No escucha hasta [`Voice::begin`].
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self(Arc::new(Inner {
            config: Mutex::new(load_config(&*host)), orb: Orb::new(host.clone()), app: host, phase: Mutex::new("off"),
            error: Mutex::new(None), speech_error: Mutex::new(None), dictation: Mutex::new(None), downloading: AtomicBool::new(false), downloaded: AtomicU64::new(0),
            download_total: AtomicU64::new(0), speaking: AtomicBool::new(false), speech: AtomicU64::new(0),
            generation: AtomicU64::new(0), engine_control: Mutex::new(()), conversation: Mutex::new(None), thinking: AtomicU32::new(0), live: LiveState::default(),
        }))
    }

    /// Al abrir trex: escucha solo si la persona lo dejó activado.
    pub fn begin(&self) { if lock(&self.0.config).enabled { start(self); } }

    /// Se cierra trex: la esfera se va y ya no vuelve a crearse. Desde el hilo principal.
    pub fn shutdown(&self) {
        stop(&self.0);
        self.0.live.hang_up();
        self.0.orb.shutdown();
    }

    /// La esfera piensa mientras dure la guarda.
    pub fn thinking(&self) -> ThinkingGuard {
        self.0.thinking.fetch_add(1, Ordering::SeqCst);
        ThinkingGuard(self.0.clone())
    }

    /// Cómo está todo. Bloquea un instante: mira qué archivos hay.
    pub fn status(&self) -> VoiceStatus { status_of(self) }

    /// Voces de la cuenta de ElevenLabs, para elegir una en Ajustes. Bloquea.
    pub fn cloud_voices(&self) -> Result<Vec<CloudVoice>, String> {
        cloud::voices(&keys::load(&*self.0.app, "elevenlabs").ok_or("Primero guarda tu clave de ElevenLabs.")?)
    }

    /// Micrófonos conectados, para elegir uno en Ajustes. Bloquea.
    pub fn microphones(&self) -> Result<Vec<Microphone>, String> { self.0.app.sound().microphones() }

    /// Guarda una clave, cifrada. No vuelve a salir de aquí.
    pub fn set_key(&self, provider: &str, key: &str) -> Result<(), String> { keys::save(&*self.0.app, provider, key) }

    pub fn clear_key(&self, provider: &str) -> Result<(), String> { keys::remove(&*self.0.app, provider) }

    pub fn configure(&self, settings: VoiceSettings) -> Result<VoiceStatus, String> {
        let inner = &self.0;
        let previous = lock(&inner.config).clone();
        let next = VoiceConfig {
            enabled: settings.enabled,
            raw_capture: settings.raw_capture,
            device: settings.device.chars().take(512).collect(),
            mode: one_of(&settings.mode, &["live"], "local"),
            live_voice: one_of(&settings.live_voice, live::VOICES, live::DEFAULT_VOICE),
            barge_in: settings.barge_in,
            speech: one_of(&settings.speech, &["elevenlabs"], "local"),
            cloud_voice: if cloud::valid_voice(&settings.cloud_voice) { settings.cloud_voice } else { String::new() },
            orb: settings.orb,
            orb_sounds: settings.orb_sounds,
            orb_position: one_of(&settings.orb_position, orb::POSITIONS, "corner"),
            orb_size: one_of(&settings.orb_size, orb::SIZES, "medium"),
        };
        *lock(&inner.config) = next.clone();
        save_config(&*inner.app, &next)?;
        // Cambiar solo la voz de las respuestas o la esfera no reinicia la escucha.
        let same_engine = !engine_changed(&previous, &next);
        let _control = lock(&inner.engine_control);
        if previous.orb && !next.orb { inner.orb.disable(); }
        if !next.enabled {
            if previous.enabled || !same_engine {
                interrupt_dictation(inner, "Cambió la configuración del micrófono durante el dictado.".into());
                stop(inner);
            }
            *lock(&inner.error) = None;
            // Apagada la voz, su modelo neuronal tampoco tiene por qué seguir en memoria.
            #[cfg(windows)]
            crate::speech::release();
        }
        else if !same_engine || *lock(&inner.phase) == "off" {
            interrupt_dictation(inner, "Se reinició el motor de voz.".into());
            start_locked(self);
        }
        if next.speech != previous.speech || next.cloud_voice != previous.cloud_voice { *lock(&inner.speech_error) = None; }
        Ok(status_of(self))
    }

    /// Lee un texto en alto. Mientras suena, el motor no escucha. Una frase nueva corta la anterior. Bloquea hasta que termina.
    pub fn speak(&self, text: &str) -> Result<(), String> {
        let text: String = text.trim().chars().take(2000).collect();
        if text.is_empty() { return Ok(()); }
        say(&self.0, &text)
    }

    /// Corta lo que trex esté diciendo.
    pub fn hush(&self) {
        self.0.speech.fetch_add(1, Ordering::SeqCst);
        self.0.speaking.store(false, Ordering::SeqCst);
        if *lock(&self.0.phase) == "speaking" { self.0.set_phase("idle"); }
    }

    /// La persona se despidió: trex vuelve a necesitar «oye trex» y la esfera se va.
    pub fn end_conversation(&self) { *lock(&self.0.conversation) = None; }

    /// Enseña la esfera unos segundos desde Ajustes: escucha una voz simulada, piensa y dice una frase de verdad.
    pub fn try_orb(&self) -> Result<(), String> {
        use std::sync::atomic::AtomicU8;
        let inner = self.0.clone();
        if !inner.app.sound().available() { return Err("La esfera solo funciona en Windows por ahora.".into()); }
        let look = orb_look(&inner).ok_or("Activa la esfera para probarla.")?;
        let stage = Arc::new(AtomicU8::new(0));
        let script = stage.clone();
        let shown = inner.orb.wake(look, move || match script.load(Ordering::SeqCst) {
            0 => Signals { open: true, ..Default::default() },
            1 => Signals { open: true, thinking: true, ..Default::default() },
            2 => Signals { open: true, speaking: true, ..Default::default() },
            _ => Signals::default(),
        });
        if !shown { return Err("La esfera ya está a la vista.".into()); }
        std::thread::Builder::new().name("trex-orb-test".into()).spawn(move || {
            let started = Instant::now();
            // Tras el despertar, una frase simulada.
            std::thread::sleep(Duration::from_millis(900));
            while started.elapsed() < Duration::from_millis(3600) {
                inner.orb.feed_mic(practice_voice(started.elapsed().as_secs_f32()) * 0.3);
                std::thread::sleep(Duration::from_millis(30));
            }
            stage.store(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1600));
            stage.store(2, Ordering::SeqCst);
            let _ = say(&inner, PRACTICE);
            // Que la prueba no deje abierta una conversación: lo siguiente vuelve a necesitar «oye trex».
            *lock(&inner.conversation) = None;
            stage.store(3, Ordering::SeqCst);
        }).map_err(|error| format!("No se pudo probar la esfera: {error}"))?;
        Ok(())
    }

    /// Empieza a dictar en un chat: desde ahora, lo que se oiga se escribe allí.
    pub fn start_dictation(&self, target: String, id: String) -> Result<VoiceStatus, String> {
        let inner = &self.0;
        if !inner.app.sound().available() { return Err("El dictado solo funciona en Windows por ahora.".into()); }
        if target.is_empty() || target.len() > 128 { return Err("Chat no válido para dictar.".into()); }
        if id.is_empty() || id.len() > 128 || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
            return Err("Identificador de dictado no válido.".into());
        }
        if inner.live.active() { return Err("Hay una llamada en curso: cuelga para poder dictar.".into()); }
        if !inner.models_dir().is_some_and(|dir| models_installed(&dir)) || !runtime_ready(inner) {
            return Err("Para dictar hacen falta los modelos de voz: descárgalos en Ajustes › Voz.".into());
        }
        let _control = lock(&inner.engine_control);
        {
            let mut current = lock(&inner.dictation);
            if current.is_some() { return Err("Espera a que termine el dictado anterior.".into()); }
            *current = Some(Arc::new(DictationRequest { target, id, started_at: Instant::now(), finish_at: Mutex::new(None) }));
        }
        // Con el modo llamada apagado el motor no está corriendo: se enciende solo para dictar.
        if *lock(&inner.phase) == "off" {
            start_locked(self);
            if let Some(error) = lock(&inner.error).clone() {
                *lock(&inner.dictation) = None;
                return Err(error);
            }
        }
        Ok(status_of(self))
    }

    /// Deja de dictar: con `flush`, tras escribir lo que falte. Si el motor solo estaba encendido para eso, se apaga solo.
    pub fn stop_dictation(&self, id: &str, flush: bool) -> bool {
        let mut current = lock(&self.0.dictation);
        let Some(request) = current.as_ref().filter(|request| request.id == id) else { return false };
        if flush { lock(&request.finish_at).get_or_insert_with(Instant::now); }
        else { *current = None; }
        true
    }

    /// Descarga el modelo del dictado (Whisper small). Solo se llama tras un clic explícito en Ajustes. Bloquea.
    pub fn download_dictation(&self) -> Result<VoiceStatus, String> {
        let guard = Downloading::begin(&self.0)?;
        download_dictation(&self.0, &self.0.dictation_dir().ok_or(NO_FOLDER)?)?;
        drop(guard);
        Ok(status_of(self))
    }

    /// Descarga los modelos. Solo se llama tras un clic explícito en Ajustes. Bloquea.
    pub fn download_models(&self) -> Result<VoiceStatus, String> {
        let inner = &self.0;
        let guard = Downloading::begin(inner)?;
        let listen = inner.models_dir().ok_or(NO_FOLDER)?;
        let speech = inner.speech_dir().ok_or(NO_FOLDER)?;
        let was_listening = models_installed(&listen) && runtime_ready(inner);
        let runtime = inner.runtime_dir().filter(|_| cfg!(windows) && !runtime_ready(inner));
        download_models(inner, &listen, &speech, runtime.as_deref())?;
        drop(guard);
        // Si ya estaba escuchando y solo se añadió la voz, no hace falta reiniciar el motor.
        if lock(&inner.config).enabled && !was_listening { start(self); }
        Ok(status_of(self))
    }

    // --- La llamada ---

    /// Lo que contestó la ventana a una herramienta que pidió Gemini.
    pub fn answer_tool(&self, id: &str, result: Value) { self.0.live.answer(id, result); }

    /// Un agente avanzó durante la llamada `call`.
    pub fn progress(&self, call: u64, agent: &str, status: &str, task: u64) { self.0.live.progress(call, agent, status, task); }

    pub fn hang_up(&self) { self.0.live.hang_up(); }

    /// Si se puede compartir la pantalla en la llamada y si se está compartiendo. Con `enabled` se empieza o se deja.
    pub async fn share_screen(&self, enabled: Option<bool>) -> Result<(bool, bool), String> { self.0.live.share(self.0.app.clone(), enabled).await }
}

/// Dice `text` y vuelve cuando termina de sonar. Una frase nueva corta la anterior.
fn say(inner: &Arc<Inner>, text: &str) -> Result<(), String> {
    let sound = inner.app.sound();
    if !sound.available() { return Err("La voz de trex solo funciona en Windows por ahora.".into()); }
    let turn = inner.speech.fetch_add(1, Ordering::SeqCst) + 1;
    inner.speaking.store(true, Ordering::SeqCst);
    let listening = !matches!(*lock(&inner.phase), "off" | "loading");
    if listening { inner.set_phase("speaking"); }
    // Con la voz neuronal instalada se usa esa; si no (o si falla), la de Windows.
    let neural = inner.speech_dir().filter(|dir| speech_installed(dir) && sound.prepare(inner.runtime_dir().as_deref()));
    if cfg!(debug_assertions) { eprintln!("[voz] hablando (neuronal: {}): «{text}»", neural.is_some()); }
    let cancelled = || inner.speech.load(Ordering::SeqCst) != turn;
    // Voz de nube, si está elegida y hay clave. Si no llega a sonar, se dice con la voz local.
    let config = lock(&inner.config).clone();
    let cloud_key = (config.speech == "elevenlabs").then(|| keys::load(&*inner.app, "elevenlabs")).flatten();
    let mut said = false;
    if let Some(key) = cloud_key {
        match cloud::speak(&*sound, &key, &config.cloud_voice, text, cancelled) {
            Ok(()) => { said = true; *lock(&inner.speech_error) = None; }
            Err(Failure::Midway(error)) => { said = true; *lock(&inner.speech_error) = Some(error); }
            Err(Failure::BeforeSound(error)) => { *lock(&inner.speech_error) = Some(error); }
        }
    }
    let result = if said { Ok(()) } else { sound.say(text, neural.as_deref(), &cancelled) };
    if cfg!(debug_assertions) { eprintln!("[voz] terminó de hablar: {result:?}"); }
    // Si otra frase tomó el relevo, es ella la que cierra el turno.
    if inner.speech.load(Ordering::SeqCst) == turn {
        inner.speaking.store(false, Ordering::SeqCst);
        if *lock(&inner.phase) == "speaking" { inner.set_phase("idle"); }
    }
    result
}

/// Voz simulada para la prueba de la esfera: sílabas, palabras y pausas (pico de 0 a 1).
fn practice_voice(t: f32) -> f32 {
    use std::f32::consts::TAU;
    let syllable = (t * TAU * 4.4 + 1.3).sin().max(0.0).powf(0.6);
    let gate = 0.5 + 0.5 * (t * TAU * 0.37 + 2.2).sin() * (t * TAU * 0.61 + 1.3).sin();
    let word = ((gate - 0.18) / 0.24).clamp(0.0, 1.0);
    syllable * word * word * (3.0 - 2.0 * word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_is_off_by_default() {
        let config = VoiceConfig::default();
        assert!(!config.enabled);
        assert!(config.raw_capture);
        assert_eq!(serde_json::from_str::<VoiceConfig>("{}").unwrap(), config);
    }

    #[test]
    fn the_orb_is_on_by_default_and_changes_without_restarting_the_engine() {
        let config = VoiceConfig::default();
        assert!(config.orb && config.orb_sounds);
        assert_eq!((config.orb_position.as_str(), config.orb_size.as_str()), ("corner", "medium"));
        // Un voice.json de antes de la esfera la trae activada.
        assert!(serde_json::from_str::<VoiceConfig>(r#"{"enabled":true}"#).unwrap().orb);
        let orb_only = VoiceConfig {
            orb: false, orb_sounds: false, orb_position: "trex".into(), orb_size: "large".into(), speech: "elevenlabs".into(), ..config.clone()
        };
        assert!(!engine_changed(&config, &orb_only));
        assert!(engine_changed(&config, &VoiceConfig { device: "mic-2".into(), ..config.clone() }));
        assert_eq!(one_of("trex", orb::POSITIONS, "corner"), "trex");
        assert_eq!(one_of("../fuera", orb::POSITIONS, "corner"), "corner");
    }

    #[test]
    fn the_practice_voice_is_a_level() {
        let levels: Vec<f32> = (0..400).map(|i| practice_voice(i as f32 * 0.025)).collect();
        assert!(levels.iter().all(|level| (0.0..=1.0).contains(level)));
        // Tiene sílabas y pausas: ni plano ni siempre arriba.
        assert!(levels.iter().any(|level| *level > 0.6) && levels.iter().filter(|level| **level < 0.05).count() > 40);
    }
}
