//! Lo que el núcleo y el motor necesitan de este programa: sus carpetas, por dónde avisan y cómo se
//! llaman entre ellos.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;
use trex_core::agent::{self, AgentSpawnRequest};
use trex_core::remote::RemoteText;
use trex_core::{Asset, Core, Host};
use trex_engine::backend::BoxFuture;
use trex_engine::{AgentEvent, Backend, Failure};

use crate::log::now_ms;
use crate::paths::Paths;
use crate::{system, web};

/// Una novedad del núcleo: su nombre y sus datos.
pub type Event = (String, Value);

pub struct ServerHost {
    pub paths: Paths,
    pub events: UnboundedSender<Event>,
}

impl Host for ServerHost {
    fn data_dir(&self) -> Result<PathBuf, String> { Ok(self.paths.data.clone()) }
    fn config_dir(&self) -> Result<PathBuf, String> { Ok(self.paths.config.clone()) }
    fn local_data_dir(&self) -> Result<PathBuf, String> { Ok(self.paths.local.clone()) }
    fn resource_dir(&self) -> Option<PathBuf> { resources(&std::env::current_exe().ok()?) }
    fn emit(&self, event: &str, payload: Value) { let _ = self.events.send((event.into(), payload)); }
    fn asset(&self, path: &str) -> Option<Asset> { web::file(path) }
    fn version(&self) -> String { env!("CARGO_PKG_VERSION").into() }
    fn computer_name(&self) -> String { system::host_name() }

    fn remote_text(&self, text: RemoteText) -> String {
        match text {
            RemoteText::AttachmentGone => "Un adjunto ya no está en el servidor. Vuelve a adjuntarlo.",
            RemoteText::PairingClosed => "No hay ningún código en marcha. Crea uno en el servidor, con «trex-server».",
            RemoteText::CodeExpired => "El código caducó. Crea otro en el servidor.",
            RemoteText::TooManyAttempts => "Demasiados intentos. Crea un código nuevo en el servidor.",
            RemoteText::Unpaired => "Este dispositivo se desvinculó desde el servidor.",
            RemoteText::NoAnswer => "El servidor no respondió a tiempo.",
            RemoteText::AnswerTooLarge => "La respuesta del servidor es demasiado grande.",
            RemoteText::TailscaleMissing => "Tailscale no está instalado en el servidor.",
        }.into()
    }
}

/// Donde el instalador de cada sistema deja lo que va con la app: la extensión del navegador. Un servidor suelto no la lleva.
fn resources(program: &Path) -> Option<PathBuf> {
    let beside = program.parent()?;
    if cfg!(windows) { return Some(beside.into()); }
    Some(beside.parent()?.join(if cfg!(target_os = "macos") { "Resources" } else { "lib/trex" }))
}

/// El motor pide las cosas al núcleo por su nombre, igual que la ventana con `invoke`.
pub struct CoreBackend(pub Core);

impl Backend for CoreBackend {
    fn call(&self, command: &str, args: Value) -> BoxFuture<Result<Value, Failure>> {
        let running = self.0.call(command, args);
        Box::pin(async move { running.await.map_err(Failure) })
    }

    fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> {
        let core = self.0.clone();
        Box::pin(async move {
            let request: AgentSpawnRequest = serde_json::from_value(request).map_err(|error| Failure::from(format!("Arranque no válido: {error}")))?;
            let forward = Arc::new(move |event| {
                let _ = events.send(match event {
                    agent::AgentEvent::Line(line) => AgentEvent::Line(line),
                    agent::AgentEvent::Stderr(line) => AgentEvent::Stderr(line),
                    agent::AgentEvent::Exit(code) => AgentEvent::Exit(code),
                });
            });
            // Lanzar un proceso bloquea el hilo un momento.
            let started = tokio::task::spawn_blocking(move || core.agents().spawn(request, forward)).await;
            started.map_err(|error| error.to_string()).and_then(|result| result).map(|_| ()).map_err(Failure::from)
        })
    }

    fn now(&self) -> u64 { now_ms() }

    fn uuid(&self) -> String {
        let mut bytes = [0u8; 16];
        // Sin números aleatorios del sistema no hay identificadores fiables: es un fallo del equipo.
        getrandom::fill(&mut bytes).expect("el sistema no da números aleatorios");
        bytes[6] = bytes[6] & 0x0f | 0x40;
        bytes[8] = bytes[8] & 0x3f | 0x80;
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_travels_with_the_app_is_where_each_installer_leaves_it() {
        let (program, folder) = if cfg!(windows) { (r"C:\trex\trex-server.exe", r"C:\trex") }
            else if cfg!(target_os = "macos") { ("/Applications/trex.app/Contents/MacOS/trex-server", "/Applications/trex.app/Contents/Resources") }
            else { ("/usr/bin/trex-server", "/usr/lib/trex") };
        assert_eq!(resources(Path::new(program)), Some(folder.into()));
    }
}
