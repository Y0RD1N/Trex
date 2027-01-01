//! Con qué arranca un chat: integraciones, memoria, límites y los servidores de herramientas de Trex.
pub mod accessibility;
mod accounts;
pub mod api;
pub mod apps;
pub mod auto_compact;
pub mod browser;
pub mod connections;
#[cfg(test)]
pub(crate) mod fake;
pub mod images;
pub mod integrations;
pub mod memory;
pub mod profiles;
pub mod programs;
pub mod safety;
mod search;
pub mod team;

pub use accounts::AccountReading;

use std::sync::{Arc, Mutex, MutexGuard};

use crate::backend::Backend;

/// Lo que comparten todas las sesiones de un servidor. En la ventana eran variables globales: qué se
/// detectó en cada carpeta, la memoria ya cargada, si el navegador de la persona está listo y la cuota de cada cuenta.
pub struct Launcher {
    backend: Arc<dyn Backend>,
    accounts: Mutex<accounts::Accounts>,
    chrome: Mutex<browser::Chrome>,
    detections: Mutex<integrations::Detections>,
    memories: Mutex<memory::Memories>,
}

impl Launcher {
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Self> {
        Arc::new(Self { backend, accounts: Mutex::default(), chrome: Mutex::default(), detections: Mutex::default(), memories: Mutex::default() })
    }

    pub fn backend(&self) -> Arc<dyn Backend> { self.backend.clone() }
}

/// El candado, también si quien lo tenía entró en pánico: los datos siguen siendo válidos.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

/// La ruta de Windows `C:\…` como la ve WSL (`/mnt/c/…`); nada si no lo es.
pub(crate) fn wsl_path(path: &str) -> Option<String> {
    let local = path.strip_prefix(r"\\?\").unwrap_or(path);
    let (drive, rest) = (local.chars().next().filter(char::is_ascii_alphabetic)?, local.get(1..)?);
    let rest = rest.strip_prefix(":\\").or_else(|| rest.strip_prefix(":/"))?;
    if rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) { return None; }
    Some(format!("/mnt/{}/{}", drive.to_ascii_lowercase(), rest.replace('\\', "/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_reach_wsl_through_mnt() {
        for path in [r"C:\Users\Mi PC\trex.exe", "C:/Users/Mi PC/trex.exe", r"\\?\C:\Users\Mi PC\trex.exe"] {
            assert_eq!(wsl_path(path).as_deref(), Some("/mnt/c/Users/Mi PC/trex.exe"));
        }
        for path in ["", "C", "C:", "/opt/trex/bin/trex", r"\\wsl$\Ubuntu\trex", "ñ:/trex", "CC:/trex"] { assert_eq!(wsl_path(path), None, "{path}"); }
    }
}
