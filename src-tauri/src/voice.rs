//! La voz en la app de escritorio: presta a `trex-voice` sus carpetas, sus ajustes y la ventana de la esfera, y pasa a la
//! ventana lo que pide. Todo lo demás está en `crates/trex-voice`.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use trex_core::config::{load_settings, Settings};
use trex_core::runtime::blocking;
use trex_voice::orb::{placement, size_points, Frame, Look, Pane, Rect};
use trex_voice::{CloudVoice, Host, Later, Microphone, Voice, VoiceSettings, VoiceStatus};

struct Desktop { app: AppHandle, orb: Arc<OrbWindow> }

impl Desktop { fn settings(&self) -> Settings { load_settings(&crate::host::core(&self.app)) } }

impl Host for Desktop {
    fn data_dir(&self) -> Result<PathBuf, String> { self.app.path().app_data_dir().map_err(|error| format!("No se encontró la carpeta de datos de la app: {error}")) }
    fn local_data_dir(&self) -> Result<PathBuf, String> { self.app.path().app_local_data_dir().map_err(|error| error.to_string()) }
    fn emit(&self, event: &str, payload: Value) { let _ = self.app.emit(event, payload); }
    fn runtime(&self) -> tokio::runtime::Handle { tauri::async_runtime::handle().inner().clone() }
    fn still(&self) -> bool { self.settings().window.motion == "reduced" }

    fn screen_allowed(&self) -> bool {
        let engine = self.settings().engine;
        engine.desktop_enabled && engine.desktop_fast && engine.desktop_assist && engine.desktop_live
    }

    fn approve(&self, question: String) -> Later<bool> {
        let (answer, answered) = tokio::sync::oneshot::channel();
        self.app.dialog().message(question).title("Trex · Gemini Live").buttons(MessageDialogButtons::OkCancelCustom("Permitir".into(), "Cancelar".into()))
            .show(move |yes| { let _ = answer.send(yes); });
        Box::pin(async move { answered.await.unwrap_or(false) })
    }

    fn desktop_tool(&self) -> Result<PathBuf, String> { trex_core::trex_cli::installed_cli_path().map_err(|error| error.to_string()) }
    fn orb(&self) -> Option<Arc<dyn Pane>> { Some(self.orb.clone()) }
}

/// Deja la voz en el estado de la app. Antes de `run`, que es cuando se crean las ventanas.
pub fn install(app: &AppHandle) {
    let orb = Arc::new(OrbWindow { app: app.clone(), ready: AtomicBool::new(false) });
    app.manage(orb.clone());
    app.manage(Voice::new(Arc::new(Desktop { app: app.clone(), orb })));
}

/// Claude empieza o termina de preparar una respuesta hablada: la esfera lo enseña.
pub fn thinking(app: &AppHandle, payload: &Value) {
    static NOW: std::sync::Mutex<Vec<trex_voice::ThinkingGuard>> = std::sync::Mutex::new(Vec::new());
    let mut now = NOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if payload["on"] == true { now.push(app.state::<Voice>().thinking()); } else { now.pop(); }
}

// --- La esfera: una página (`orb.html`) en una ventana transparente -----------------------------

const LABEL: &str = "orb";
const READY_WAIT: Duration = Duration::from_secs(3);

struct OrbWindow {
    app: AppHandle,
    /// La página de la esfera cargó y ya escucha sus eventos.
    ready: AtomicBool,
}

impl OrbWindow {
    fn window(&self) -> Option<WebviewWindow> { self.app.get_webview_window(LABEL) }

    /// Pone la ventana en el monitor donde está trex (o en el principal si trex está minimizado).
    fn place(&self, window: &WebviewWindow, look: &Look) {
        let main = self.app.get_webview_window("main").filter(|main| main.is_visible().unwrap_or(false) && !main.is_minimized().unwrap_or(false));
        let monitor = main.as_ref().and_then(|main| main.current_monitor().ok().flatten()).or_else(|| self.app.primary_monitor().ok().flatten());
        let Some(monitor) = monitor else { return };
        let scale = monitor.scale_factor();
        let side = (size_points(&look.size) * scale).round() as u32;
        let margin = (16.0 * scale).round() as i32;
        let work = monitor.work_area();
        let area = Rect { x: work.position.x, y: work.position.y, width: work.size.width, height: work.size.height };
        let trex = main.as_ref().and_then(|main| {
            let (position, size) = (main.outer_position().ok()?, main.outer_size().ok()?);
            Some(Rect { x: position.x, y: position.y, width: size.width, height: size.height })
        });
        let (x, y) = placement(&look.position, side, margin, area, trex);
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = window.set_size(PhysicalSize::new(side, side));
    }
}

impl Pane for OrbWindow {
    fn exists(&self) -> bool { self.window().is_some() }

    fn create(&self) -> Result<(), String> {
        if self.exists() { return Ok(()); }
        let side = size_points("medium");
        let builder = WebviewWindowBuilder::new(&self.app, LABEL, WebviewUrl::App("orb.html".into()));
        // En macOS la transparencia exige la API privada de Tauri, que trex no activa; allí
        // la voz (y con ella la esfera) aún no existe.
        #[cfg(not(target_os = "macos"))]
        let builder = builder.transparent(true);
        let window = builder
            .title("trex")
            .inner_size(side, side)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focusable(false)
            .focused(false)
            .visible(false)
            .background_color(tauri::window::Color(0, 0, 0, 0))
            .build()
            .map_err(|error| error.to_string())?;
        let _ = window.set_ignore_cursor_events(true);
        Ok(())
    }

    fn show(&self, look: &Look) {
        let Some(window) = self.window() else { return };
        self.place(&window, look);
        let waiting = Instant::now();
        while !self.ready.load(Ordering::SeqCst) && waiting.elapsed() < READY_WAIT {
            std::thread::sleep(Duration::from_millis(15));
        }
        let _ = self.app.emit_to(LABEL, "orb://show", json!({ "reduced": look.reduced }));
        let _ = window.show();
        // Algunas versiones de Windows olvidan estos ajustes al mostrar la ventana.
        let _ = window.set_ignore_cursor_events(true);
        let _ = window.set_always_on_top(true);
    }

    fn frame(&self, frame: Frame) { let _ = self.app.emit_to(LABEL, "orb://frame", frame); }

    fn hide(&self) { if let Some(window) = self.window() { let _ = window.hide(); } }

    fn destroy(&self) {
        if let Some(window) = self.window() { let _ = window.destroy(); }
        self.ready.store(false, Ordering::SeqCst);
    }
}

// --- Lo que pide la ventana ---------------------------------------------------------------------

#[tauri::command]
pub async fn voice_status(voice: State<'_, Voice>) -> Result<VoiceStatus, String> {
    let voice = voice.inner().clone();
    blocking(move || Ok(voice.status())).await
}

#[tauri::command]
pub async fn voice_cloud_voices(voice: State<'_, Voice>) -> Result<Vec<CloudVoice>, String> {
    let voice = voice.inner().clone();
    blocking(move || voice.cloud_voices()).await
}

#[tauri::command]
pub async fn voice_microphones(voice: State<'_, Voice>) -> Result<Vec<Microphone>, String> {
    let voice = voice.inner().clone();
    blocking(move || voice.microphones()).await
}

#[tauri::command]
pub fn voice_configure(voice: State<'_, Voice>, settings: VoiceSettings) -> Result<VoiceStatus, String> { voice.configure(settings) }

#[tauri::command]
pub async fn voice_speak(voice: State<'_, Voice>, text: String) -> Result<(), String> {
    let voice = voice.inner().clone();
    blocking(move || voice.speak(&text)).await
}

#[tauri::command]
pub fn voice_hush(voice: State<'_, Voice>) { voice.hush(); }

/// La página de la esfera avisa de que ya escucha (también tras recargarse).
#[tauri::command]
pub fn voice_orb_ready(app: AppHandle) { app.state::<Arc<OrbWindow>>().ready.store(true, Ordering::SeqCst); }

#[tauri::command]
pub fn voice_orb_test(voice: State<'_, Voice>) -> Result<(), String> { voice.try_orb() }

#[tauri::command]
pub fn voice_conversation_end(voice: State<'_, Voice>) { voice.end_conversation(); }

#[tauri::command]
pub fn voice_dictation_start(voice: State<'_, Voice>, target: String, id: String) -> Result<VoiceStatus, String> { voice.start_dictation(target, id) }

#[tauri::command]
pub fn voice_dictation_stop(voice: State<'_, Voice>, id: String, flush: bool) -> bool { voice.stop_dictation(&id, flush) }

#[tauri::command]
pub async fn voice_download_dictation(voice: State<'_, Voice>) -> Result<VoiceStatus, String> {
    let voice = voice.inner().clone();
    blocking(move || voice.download_dictation()).await
}

#[tauri::command]
pub async fn voice_download_models(voice: State<'_, Voice>) -> Result<VoiceStatus, String> {
    let voice = voice.inner().clone();
    blocking(move || voice.download_models()).await
}

#[tauri::command]
pub fn voice_key_set(voice: State<'_, Voice>, provider: String, key: String) -> Result<(), String> { voice.set_key(&provider, &key) }

#[tauri::command]
pub fn voice_key_clear(voice: State<'_, Voice>, provider: String) -> Result<(), String> { voice.clear_key(&provider) }

#[tauri::command]
pub fn voice_live_tool_result(voice: State<'_, Voice>, id: String, result: Value) { voice.answer_tool(&id, result); }

#[tauri::command]
pub fn voice_live_progress(voice: State<'_, Voice>, call: u64, agent: String, status: String, task: u64) { voice.progress(call, &agent, &status, task); }

#[tauri::command]
pub fn voice_live_hangup(voice: State<'_, Voice>) { voice.hang_up(); }

#[tauri::command]
pub async fn voice_live_screen(voice: State<'_, Voice>, enabled: Option<bool>) -> Result<Value, String> {
    let (available, sharing) = voice.share_screen(enabled).await?;
    Ok(json!({ "available": available, "sharing": sharing }))
}
