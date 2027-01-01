//! La voz de Trex: dictado, «oye trex», llamadas con Gemini Live, respuestas en alto y la esfera.
//!
//! No sabe nada de ventanas. Quien la aloja (la app de escritorio o la ventana en Rust) pone su [`Host`]: dónde están
//! las carpetas, a quién se avisa de las novedades y qué dicen los ajustes. El micrófono y los altavoces son siempre los
//! del equipo donde corre ([`Device`]); las pruebas ponen los suyos.
//!
//! De momento solo funciona en Windows. En los demás sistemas compila y dice que no está disponible.
#[cfg(any(test, feature = "pruebas"))]
pub mod bench;
mod chime;
mod cloud;
mod dictation;
#[cfg(windows)]
mod engine;
mod keys;
mod live;
mod models;
pub mod orb;
#[cfg(windows)]
mod screen;
mod sound;
mod voice;
mod wake;
// Lo que habla con Windows.
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod playback;
#[cfg(windows)]
mod speech;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;

pub use cloud::CloudVoice;
pub use live::{DEFAULT_VOICE, ENDPOINT, VOICES};
pub use sound::{AudioChunk, Detector, Device, Meter, Microphone, Recognizer, Sound, Speaker};
pub use voice::{ThinkingGuard, Voice, VoiceSettings, VoiceStatus};

pub type Later<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Quien aloja la voz.
pub trait Host: Send + Sync + 'static {
    /// Carpeta de datos: la configuración de la voz y las claves cifradas.
    fn data_dir(&self) -> Result<PathBuf, String>;
    /// Carpeta de lo que pesa: los modelos que se descargan.
    fn local_data_dir(&self) -> Result<PathBuf, String> { self.data_dir() }
    /// Una novedad para quien muestra la interfaz.
    fn emit(&self, event: &str, payload: Value);
    /// El Tokio donde corren las llamadas.
    fn runtime(&self) -> tokio::runtime::Handle;
    /// En los ajustes se pidió menos movimiento.
    fn still(&self) -> bool { false }
    /// La persona permite compartir su pantalla en una llamada.
    fn screen_allowed(&self) -> bool { false }
    /// Le pregunta algo que tiene que aprobar. Sin respuesta es que no.
    fn approve(&self, _question: String) -> Later<bool> { Box::pin(std::future::ready(false)) }
    /// El programa que maneja el escritorio (`trex-agent`).
    fn desktop_tool(&self) -> Result<PathBuf, String> { Err("Este equipo no puede compartir la pantalla.".into()) }
    /// La ventana de la esfera.
    fn orb(&self) -> Option<Arc<dyn orb::Pane>> { None }
    fn sound(&self) -> Arc<dyn Sound> { Arc::new(Device) }
    /// A dónde se llama. Las pruebas ponen un servidor suyo.
    fn endpoint(&self) -> String { ENDPOINT.into() }
}

pub(crate) type App = Arc<dyn Host>;

#[cfg(all(test, windows))]
mod tests;

pub(crate) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> { mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }
