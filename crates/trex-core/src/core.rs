//! `Core` es el núcleo en marcha y `Host` lo que necesita de quien lo aloja.
use std::path::PathBuf;
use std::sync::{Arc, Weak};

use serde::Serialize;
use serde_json::Value;

use crate::agent::AgentState;
use crate::browser_bridge::{self, BridgeState};
use crate::commands::{self, Args, CommandFuture};
use crate::config::Settings;
use crate::executable;
use crate::images::Images;
use crate::pty::PtyState;
use crate::remote::{self, RemoteState, RemoteText};

/// Un archivo de la app móvil ya compilada.
pub struct Asset {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// Quien aloja el núcleo: la app de escritorio, el servidor o una prueba.
pub trait Host: Send + Sync + 'static {
    /// Carpeta de datos: memoria, cola, adjuntos, equipos…
    fn data_dir(&self) -> Result<PathBuf, String>;
    /// Carpeta de `config.json`.
    fn config_dir(&self) -> Result<PathBuf, String>;
    /// Carpeta de lo que pesa y no debe seguir a la persona a otro equipo: adjuntos y programas descargados.
    /// Solo Windows distingue las dos.
    fn local_data_dir(&self) -> Result<PathBuf, String> { self.data_dir() }
    /// Carpeta de los recursos que se instalan con la app, si la hay.
    fn resource_dir(&self) -> Option<PathBuf> { None }
    /// Una novedad para quien muestra la interfaz.
    fn emit(&self, event: &str, payload: Value);
    /// Se guardó la configuración: quien aloja aplica lo suyo (el escritorio, la bandeja).
    fn settings_saved(&self, _settings: &Settings) {}
    /// La persona tiene la app delante: no hace falta avisarla en el móvil.
    fn in_front(&self) -> bool { false }
    /// Un archivo de la app móvil (`remote.html`, `assets/…`).
    fn asset(&self, _path: &str) -> Option<Asset> { None }
    /// Versión que se enseña a la persona y a los móviles.
    fn version(&self) -> String { env!("CARGO_PKG_VERSION").into() }
    /// Nombre del equipo, el que ven los móviles.
    fn computer_name(&self) -> String { remote::computer_name_from_environment() }
    /// Lo que se dice a los móviles y depende de dónde corre el núcleo. Por defecto, lo que dice el escritorio.
    fn remote_text(&self, text: RemoteText) -> String { text.on_desktop().into() }
}

/// El núcleo en marcha. Copiarlo es barato: todas las copias comparten el mismo estado.
#[derive(Clone)]
pub struct Core(Arc<Inner>);

struct Inner {
    host: Box<dyn Host>,
    ptys: PtyState,
    agents: AgentState,
    images: Images,
    remote: RemoteState,
    bridge: BridgeState,
}

/// El núcleo sin mantenerlo vivo. Es lo que guardan sus propias partes: con una copia normal,
/// el núcleo se sujetaría a sí mismo y no se soltaría nunca.
#[derive(Clone)]
pub(crate) struct WeakCore(Weak<Inner>);

impl WeakCore {
    pub fn upgrade(&self) -> Option<Core> { self.0.upgrade().map(Core) }
}

impl Core {
    pub fn new(host: impl Host) -> Self {
        let _ = executable::path();
        Self(Arc::new(Inner {
            host: Box::new(host),
            ptys: PtyState::default(),
            agents: AgentState::default(),
            images: Images::default(),
            remote: RemoteState::default(),
            bridge: BridgeState::default(),
        }))
    }

    /// Pone en marcha lo que atiende por su cuenta si la persona lo dejó activado: el control remoto y el
    /// puente con el navegador. Hasta entonces no se leen ni se escriben sus ajustes.
    pub fn start(&self) {
        remote::init(self);
        browser_bridge::init(self);
    }

    /// Deja de atender a los móviles y al navegador, sin olvidar quién está vinculado: lo hace otro núcleo de
    /// este equipo con la misma carpeta de datos. [`Core::start`] vuelve a leerlo todo y a atenderlos. Al
    /// terminar, el otro ya puede escuchar en los mismos puertos.
    pub async fn step_aside(&self) {
        let bound = remote::step_aside(self).into_iter().chain(browser_bridge::step_aside(self));
        for address in bound {
            for _ in 0..50 {
                if std::net::TcpListener::bind(address).is_ok() { break; }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    }

    /// Termina todo lo que se lanzó: navegadores de pruebas, imágenes, terminales y asistentes.
    pub fn shutdown(&self) {
        self.bridge().close_labs();
        self.images().shutdown();
        self.ptys().kill_all();
        self.agents().kill_all();
    }

    pub fn host(&self) -> &dyn Host { &*self.0.host }

    pub fn data_dir(&self) -> Result<PathBuf, String> { self.0.host.data_dir() }

    pub fn config_dir(&self) -> Result<PathBuf, String> { self.0.host.config_dir() }

    pub fn local_data_dir(&self) -> Result<PathBuf, String> { self.0.host.local_data_dir() }

    /// Las terminales.
    pub fn ptys(&self) -> &PtyState { &self.0.ptys }

    /// Los procesos de los asistentes.
    pub fn agents(&self) -> &AgentState { &self.0.agents }

    pub fn images(&self) -> &Images { &self.0.images }

    /// El servidor al que se conectan los móviles.
    pub fn remote(&self) -> &RemoteState { &self.0.remote }

    /// El puente con la extensión del navegador y los navegadores de pruebas.
    pub fn bridge(&self) -> &BridgeState { &self.0.bridge }

    pub(crate) fn downgrade(&self) -> WeakCore { WeakCore(Arc::downgrade(&self.0)) }

    /// Avisa de una novedad. Un dato que no se puede convertir a JSON se descarta: es un aviso,
    /// no una respuesta que alguien espere.
    pub fn emit(&self, event: &str, payload: impl Serialize) {
        if let Ok(payload) = serde_json::to_value(payload) { self.0.host.emit(event, payload); }
    }

    /// Ejecuta un comando por su nombre, como hace la ventana con `invoke`.
    pub fn call(&self, name: &str, args: Value) -> CommandFuture {
        let (Some(command), core) = (commands::find(name), self.clone()) else {
            let error = Value::String(format!("Orden desconocida: {name}"));
            return Box::pin(async move { Err(error) });
        };
        match Args::new(args) {
            Ok(args) => (command.run)(core, args),
            Err(error) => Box::pin(async move { Err(error) }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Una carpeta propia de cada prueba; se borra al terminar.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("trex-core-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    struct Quiet(PathBuf);
    impl Host for Quiet {
        fn data_dir(&self) -> Result<PathBuf, String> { Ok(self.0.join("datos")) }
        fn config_dir(&self) -> Result<PathBuf, String> { Ok(self.0.join("ajustes")) }
        fn emit(&self, _: &str, _: Value) {}
    }

    #[tokio::test]
    async fn commands_are_called_by_name_and_an_unknown_one_says_so() {
        let folder = Folder::new("call");
        let core = Core::new(Quiet(folder.0.clone()));
        assert_eq!(core.call("pty_list", Value::Null).await, Ok(json!([])));
        assert_eq!(core.call("remote_status", json!({})).await.unwrap()["enabled"], false);
        assert_eq!(core.call("no_existe", Value::Null).await, Err(json!("Orden desconocida: no_existe")));
        assert!(core.call("pty_list", json!("texto")).await.is_err());
    }

    #[tokio::test]
    async fn a_running_core_does_not_keep_itself_alive() {
        let folder = Folder::new("weak");
        let core = Core::new(Quiet(folder.0.clone()));
        core.start();
        let weak = core.downgrade();
        core.shutdown();
        drop(core);
        assert!(weak.upgrade().is_none());
    }
}
