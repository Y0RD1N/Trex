//! La frontera entre el socket y el servidor de verdad.
//!
//! [`Control`] es lo que se le puede pedir: un método por petición del protocolo. Lo cumplen el
//! demonio y, para ver la interfaz sin motor, `demo`. [`serve`] lo pone en el socket.
use std::future::Future;
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::broadcast;
use trex_protocol::local::Listener;
use trex_protocol::server::{self, Link, Service};
use trex_protocol::*;

/// El error es una frase para la persona: se le enseña tal cual.
pub type Answer<T> = Result<T, String>;

/// Cada petición se atiende en su propia tarea, varias a la vez, y termina aunque quien la hizo
/// cierre su pantalla. La única excepción es [`Control::stop`].
///
/// Los métodos se pueden escribir como `async fn`.
pub trait Control: Send + Sync + 'static {
    fn version(&self) -> String { env!("CARGO_PKG_VERSION").into() }

    /// Por aquí se avisa de qué ha cambiado. Quien mira lo vuelve a pedir, así que basta con avisar
    /// después de cada cambio, también de los que se piden por aquí.
    fn notices(&self) -> broadcast::Receiver<Topic>;

    fn status(&self) -> impl Future<Output = Answer<ServerStatus>> + Send;

    /// Las últimas `lines` líneas, de la más antigua a la más reciente.
    fn log(&self, lines: usize) -> impl Future<Output = Answer<Vec<LogLine>>> + Send;

    /// Lo deja todo recogido para terminar. Con `wait`, espera antes a que ningún chat esté
    /// trabajando; si mientras tanto quien lo pidió se va, este futuro se abandona y todo sigue. Al
    /// devolver `Ok`, [`serve`] contesta, cierra el socket y termina.
    fn stop(&self, wait: bool) -> impl Future<Output = Answer<()>> + Send;

    fn remote(&self) -> impl Future<Output = Answer<RemoteStatus>> + Send;

    /// Llega ya comprobado con [`RemoteSettings::check`]: nunca son todas las redes.
    fn configure_remote(&self, settings: RemoteSettings) -> impl Future<Output = Answer<RemoteStatus>> + Send;

    /// Un código nuevo; el anterior deja de valer.
    fn start_pairing(&self) -> impl Future<Output = Answer<PairingCode>> + Send;

    fn cancel_pairing(&self) -> impl Future<Output = Answer<()>> + Send;

    fn revoke_device(&self, id: String) -> impl Future<Output = Answer<()>> + Send;

    fn projects(&self) -> impl Future<Output = Answer<Vec<ProjectSummary>>> + Send;

    /// `path` es absoluta. Sin `name`, el de la carpeta.
    fn add_project(&self, path: String, name: Option<String>) -> impl Future<Output = Answer<ProjectSummary>> + Send;

    /// Lo quita de la lista. Nunca toca su carpeta ni sus conversaciones: es lo que se le promete a la persona.
    fn remove_project(&self, id: String) -> impl Future<Output = Answer<()>> + Send;

    fn sessions(&self) -> impl Future<Output = Answer<Vec<SessionSummary>>> + Send;

    fn assistants(&self) -> impl Future<Output = Answer<Vec<Assistant>>> + Send;

    /// Lo que solo pide la ventana de Trex (`desk.…`, `chat.…` y `terminal.…`).
    fn desk(&self, _link: Link, method: &str, _params: Value) -> impl Future<Output = Answer<Value>> + Send {
        let unknown = unknown(method);
        async move { Err(unknown) }
    }
}

/// Cómo empiezan esas peticiones.
pub(crate) const WINDOW: [&str; 3] = ["desk.", "chat.", "terminal."];

pub(crate) fn unknown(method: &str) -> String { format!("Este servidor no conoce la petición «{method}».") }

/// Atiende el socket hasta que alguien pide parar y [`Control::stop`] lo da por hecho. Abandonarlo
/// corta todas las conexiones.
pub async fn serve<C: Control>(listener: Listener, control: Arc<C>) { server::serve(listener, Arc::new(Front(control))).await }

/// Lleva cada petición del socket a su método.
pub(crate) struct Front<C>(pub(crate) Arc<C>);

impl<C: Control> Service for Front<C> {
    fn version(&self) -> String { self.0.version() }

    fn notices(&self) -> broadcast::Receiver<Topic> { self.0.notices() }

    async fn call(&self, link: Link, method: &str, params: Value) -> Answer<Value> {
        let to = &*self.0;
        match method {
            GetStatus::METHOD => run(params, |_: GetStatus| to.status()).await,
            GetLog::METHOD => run(params, |call: GetLog| to.log(call.lines)).await,
            Stop::METHOD => run(params, |call: Stop| to.stop(call.wait)).await,
            GetRemote::METHOD => run(params, |_: GetRemote| to.remote()).await,
            ConfigureRemote::METHOD => run(params, |call: ConfigureRemote| async {
                call.settings.check()?;
                to.configure_remote(call.settings).await
            }).await,
            StartPairing::METHOD => run(params, |_: StartPairing| to.start_pairing()).await,
            CancelPairing::METHOD => run(params, |_: CancelPairing| to.cancel_pairing()).await,
            RevokeDevice::METHOD => run(params, |call: RevokeDevice| to.revoke_device(call.id)).await,
            GetProjects::METHOD => run(params, |_: GetProjects| to.projects()).await,
            AddProject::METHOD => run(params, |call: AddProject| to.add_project(call.path, call.name)).await,
            RemoveProject::METHOD => run(params, |call: RemoveProject| to.remove_project(call.id)).await,
            GetSessions::METHOD => run(params, |_: GetSessions| to.sessions()).await,
            GetAssistants::METHOD => run(params, |_: GetAssistants| to.assistants()).await,
            _ if WINDOW.iter().any(|family| method.starts_with(family)) => to.desk(link, method, params).await,
            _ => Err(unknown(method)),
        }
    }
}

/// Los tipos de la petición y de su respuesta van juntos en [`Call`]: no se pueden cruzar.
pub(crate) async fn run<C: Call, F: Future<Output = Answer<C::Answer>>>(params: Value, method: impl FnOnce(C) -> F) -> Answer<Value> {
    let call = serde_json::from_value(params).map_err(|error| format!("Petición «{}» no válida: {error}", C::METHOD))?;
    serde_json::to_value(method(call).await?).map_err(|error| error.to_string())
}
