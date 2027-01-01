//! Lo que ofrece una sesión de chat, sea del asistente que sea, y lo que necesita para arrancar.
//!
//! Es la `ChatSession` de la ventana. Allí cada asistente era un hook y aquí es un tipo que
//! implementa [`ChatSession`]. Una sesión comparte su estado entre varias tareas con un `Mutex`:
//! lo que en JavaScript ocurría entre dos `await` aquí ocurre con el candado puesto, y **nunca se
//! espera con el candado puesto**. Así el orden de las cosas es el mismo que en el motor anterior.
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::backend::BoxFuture;
use crate::chat::subagents::NativeSubagents;
use crate::chat::terminals::AgentTerminals;
use crate::chat::{ChatState, OutgoingImage, QuestionChoice, Tone};
use crate::group::GroupSession;
use crate::queue::ChatQueue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider { Claude, Codex, Trex, Antigravity }

impl Provider {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Trex, Self::Antigravity];

    /// Su nombre en los datos («claude»), no el que se enseña.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Trex => "trex",
            Self::Antigravity => "antigravity",
        }
    }
}

/// El equipo y la generación cuyas herramientas recibe el agente principal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamBinding { pub id: String, pub epoch: String }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplicationIntegrations { pub github: bool, pub blender: bool, pub hyperframes: bool }
impl Default for ApplicationIntegrations { fn default() -> Self { Self { github: true, blender: true, hyperframes: true } } }

/// Resumen automático de un asistente; `tokens` a 0 usa el umbral que propone Trex.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoCompactRule { pub enabled: bool, pub tokens: u64 }
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoCompactSettings { pub claude: AutoCompactRule, pub codex: AutoCompactRule, pub trex: AutoCompactRule }

/// Datos con los que se abre un chat. Los mismos nombres que `ChatSessionOptions`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionOptions {
    pub session_id: String,
    /// Identidad estable de la cola cuando el proceso de un equipo cambia de generación.
    pub queue_id: Option<String>,
    pub cwd: String,
    pub worktree_root: Option<String>,
    /// Chat del espacio General: sin proyecto, con la guía para trabajar sobre el equipo.
    pub general: bool,
    /// Un chat normal: recibe las herramientas para preguntar y encargar a otros proyectos.
    pub project_requests: bool,
    pub team: Option<TeamBinding>,
    /// Nombre del chat (cuenta · título).
    pub chat_label: Option<String>,
    pub desktop_enabled: bool,
    pub desktop_fast: bool,
    pub desktop_assist: bool,
    pub a11y_enabled: bool,
    pub integrations: Option<ApplicationIntegrations>,
    /// Ofrecer las imágenes de Codex a este chat.
    pub images: bool,
    pub auto_compact: Option<AutoCompactSettings>,
    pub command: Option<String>,
    pub args: Option<String>,
    pub shell: String,
    pub env: Option<BTreeMap<String, String>>,
    pub conversation_id: Option<String>,
    /// Modo de permisos, modelo, esfuerzo y velocidad elegidos antes de abrirlo; `None` conserva los del perfil.
    pub mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub fast: Option<bool>,
    /// Chat de planificación de un workflow; no puede abandonar plan durante su vida.
    pub planning_only: bool,
    /// Función de lectura del equipo; no sustituye las restricciones nativas.
    pub planning_instruction: Option<String>,
    /// Respuesta automática con una conversación nueva y sin herramientas de coordinación.
    pub peer_reply: bool,
}

/// Un mensaje tal como se manda. `display` es lo que se ve en el hilo si no es el texto enviado.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outgoing {
    pub text: String,
    pub images: Vec<OutgoingImage>,
    pub previews: Vec<String>,
    pub display: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery { Accepted, Defer, Uncertain }

/// Lo que ofrecen solo algunos asistentes, aparte del estado. Lo que falta no lo tiene ese asistente.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionExtras {
    /// Los modos de permisos que anuncia el propio asistente, en vez de los que conoce Trex.
    pub modes: Option<Vec<ModeChoice>>,
    /// Lo que falta para poder usarlo: instalar su componente o iniciar sesión.
    pub setup: Option<Setup>,
    /// Se puede volver a leer el uso de su cuenta (`refresh_usage`).
    pub usage: Option<UsageReading>,
    pub supports_compact: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeChoice { pub value: String, pub label: String, pub description: Option<String> }

/// `actions` son los nombres de los botones, que es también como se piden (`run_setup`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup { pub busy: bool, pub description: String, pub actions: Vec<String> }

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReading { pub loading: bool, pub error: Option<String> }

/// Algo que le pasa a la sesión y no está en su estado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// El proceso arrancó o volvió a arrancar.
    Running,
    Exited(Option<i32>),
    /// Un grupo empezó su primera tarea: así se llama el chat si nadie le puso nombre.
    Titled(String),
}

/// Una sesión en marcha. Los métodos que devuelven un futuro terminan cuando la acción se escribió al
/// asistente (o falló), no cuando este responde.
pub trait ChatSession: Send + Sync {
    fn provider(&self) -> Provider;
    /// Mira el estado sin copiarlo. `look` corre con el candado puesto: que sea breve y no llame a la
    /// sesión. Para sacar un valor es más cómodo `read`.
    fn inspect(&self, look: &mut dyn FnMut(&ChatState));
    /// Copia del estado de ahora mismo. En una conversación larga pesa: mejor `inspect`.
    fn state(&self) -> ChatState {
        let mut copy = None;
        self.inspect(&mut |state| copy = Some(state.clone()));
        copy.expect("inspect llama a lo que recibe")
    }
    /// Cambia cada vez que lo hace el estado. No lleva los datos: quien los quiera llama a `inspect`.
    fn changes(&self) -> watch::Receiver<u64>;
    /// Los mensajes que esperan en este chat.
    fn queue(&self) -> Arc<ChatQueue>;
    /// Las terminales que dejó en segundo plano, si el asistente las ofrece.
    fn terminals(&self) -> Option<Arc<AgentTerminals>> { None }
    /// Los subagentes que lanzó, si el asistente los ofrece.
    fn subagents(&self) -> Option<Arc<NativeSubagents>> { None }
    /// Umbral de resumen automático con el que arrancó el proceso en curso; nada si decide el asistente.
    fn auto_compact_at(&self) -> Option<u64> { None }
    /// Un cambio aquí también sube el contador de `changes`.
    fn extras(&self) -> SessionExtras { SessionExtras::default() }
    /// Las conversaciones que lleva dentro, si es una sala o un equipo.
    fn group(self: Arc<Self>) -> Option<Arc<dyn GroupSession>> { None }
    /// Cambia los datos con los que nació (ajustes, nombre del chat). Los que se usan al arrancar
    /// valen desde el próximo arranque; no reinicia nada.
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions));

    /// Arranca el proceso la primera vez que alguien mira el chat, y carga su historial.
    fn show(self: Arc<Self>);
    /// Arranca el proceso o lo reanuda tras cerrarse.
    fn start(self: Arc<Self>) -> BoxFuture<()>;
    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool>;
    /// Envío inmediato explícito; `false` puede dejar una entrega incierta.
    fn send_now(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.send(message) }
    /// Añade texto al turno en curso. Nunca interrumpe ni lanza otro proceso.
    fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery>;
    /// El asistente lee la cola él mismo durante el turno (Trex CLI): en vez de `steer`, basta con avisarle.
    fn reads_inbox(&self) -> bool { false }
    /// Avisa al turno en curso de que hay mensajes en la cola. Falla si ya no hay turno que pueda leerlos.
    fn notify_inbox(self: Arc<Self>) -> BoxFuture<Result<(), String>> { Box::pin(async { Err("Este asistente no lee la cola él mismo.".into()) }) }
    /// Reemplaza el mensaje `id` y regenera desde ese punto en una rama del historial.
    fn edit(self: Arc<Self>, id: String, message: Outgoing) -> BoxFuture<Result<(), String>>;
    /// Entrega lo que haya en la cola como el siguiente turno.
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool>;
    /// Empieza una conversación nueva en el mismo chat.
    fn reset(self: Arc<Self>);
    /// Ejecuta un comando local del proveedor; `false` si no lo conoce.
    fn run_command(self: Arc<Self>, _name: &str, _args: &str) -> bool { false }
    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>>;
    fn notice(&self, tone: Tone, text: &str);
    fn interrupt(self: Arc<Self>);
    /// Vuelve a leer el uso de la cuenta. Si falla, el motivo queda en `extras`.
    fn refresh_usage(self: Arc<Self>) -> BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
    /// Hace lo que ofrece uno de los botones de `extras().setup`.
    fn run_setup(self: Arc<Self>, _action: &str) -> BoxFuture<()> { Box::pin(async {}) }
    /// Confirmación explícita de revisión tras una operación nativa incierta.
    fn recover(self: Arc<Self>) -> BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
    /// Responde a la tarjeta de permiso o de preguntas `item`.
    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>);
    fn set_mode(self: Arc<Self>, mode: &str);
    fn set_model(self: Arc<Self>, model: &str);
    fn set_effort(self: Arc<Self>, effort: &str);
    fn set_fast(self: Arc<Self>, fast: bool);
    /// Cierra el proceso y descarta lo que estuviera en marcha. Después no se puede usar.
    fn close(self: Arc<Self>);
}

impl dyn ChatSession {
    /// `inspect` con un resultado.
    pub fn read<T>(&self, look: impl FnOnce(&ChatState) -> T) -> T {
        let (mut look, mut out) = (Some(look), None);
        self.inspect(&mut |state| if let Some(look) = look.take() { out = Some(look(state)); });
        out.expect("inspect llama a lo que recibe")
    }
}
