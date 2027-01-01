//! Un chat con varias conversaciones dentro: una sala (dos agentes que se pasan el plan) o un equipo.
//!
//! Por fuera es una [`ChatSession`] más: su hilo junta los de sus miembros y lo que se le pide va a quien toca.
//! Así un chat, el móvil y la ventana la tratan igual que a las demás. Lo que además tiene un grupo está en
//! [`GroupSession`]. En la ventana eran `AgentRoomView.tsx` y `AgentTeamView.tsx`, con una sesión por miembro.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::BoxFuture;
use crate::chat::subagents::Branch;
use crate::chat::tasks::ChatTask;
use crate::chats::OpenSession;
use crate::launch::Launcher;
use crate::session::{ChatSession, Outgoing, SessionEvent, SessionOptions};

/// Una de las conversaciones del grupo.
#[derive(Clone)]
pub struct Member {
    /// Su nombre dentro del grupo: `planner`, `executor` o el id que tiene en el equipo.
    pub id: String,
    /// Con qué nombre lo ven las demás sesiones del proyecto.
    pub label: String,
    /// Quién es en el registro del proyecto. No cambia aunque su asistente se vuelva a arrancar.
    pub peer: String,
    pub session: Arc<dyn ChatSession>,
}

/// Lo que guarda la pestaña de un grupo, con el campo y la forma de siempre (`agentRoom` o `agentTeam`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Saved { pub field: &'static str, pub value: Value }

/// Qué pasa con un mensaje de la persona antes de tratarlo como en un chat cualquiera.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BeforeSend {
    /// Que siga su camino: a la cola si alguien trabaja o al agente activo si no.
    Continue,
    /// El grupo ya se ocupó de él.
    Accepted,
    /// No se puede ahora. El texto dice por qué y el borrador se conserva.
    Blocked(String),
}

/// Algo que decirle a la persona sin que quede en el hilo. La ventana enseña cada `id` una sola vez.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said { pub id: u64, pub text: String }

/// Lo que hace falta para abrir un grupo, además de lo que guarda su pestaña.
#[derive(Clone)]
pub struct GroupContext {
    pub launcher: Arc<Launcher>,
    /// Cómo se abre la sesión de cada miembro.
    pub open_session: OpenSession,
    /// Lo común a todos: carpeta, ajustes y `session_id`, que es el id del chat. Lo propio de cada miembro lo pone el grupo.
    pub options: SessionOptions,
    pub project_id: String,
    pub project_name: String,
    pub title: String,
    pub events: UnboundedSender<SessionEvent>,
}

pub trait GroupSession: ChatSession {
    fn members(&self) -> Vec<Member>;
    /// Cambia a la vez que `changes()`.
    fn saved(&self) -> Saved;
    /// Lo demás que se ve de un grupo: qué está haciendo, por qué está parado, sus tareas… También sube `changes()`.
    fn view(&self) -> Value;
    /// Por qué no se le puede escribir ni contestar ahora mismo; nada si se puede.
    fn locked(&self) -> Option<String> { None }
    /// Sus tareas, si no son las que se leen del hilo.
    fn tasks(&self) -> Option<Vec<ChatTask>> { None }
    /// Los subagentes del grupo que ya han trabajado. Lo que trabaje cada uno también sube `changes()`.
    fn workers(&self) -> Vec<Branch> { Vec::new() }
    /// Con qué nombre se ve desde el móvil: el del perfil que recibe los mensajes. Vacío usa el de la pestaña.
    fn agent(&self) -> String { String::new() }
    /// Por qué un mensaje de la cola no se puede entregar ya, sin esperar su turno; nada si se puede.
    fn send_reason(&self, message: &str) -> Option<String>;
    fn before_send(self: Arc<Self>, message: Outgoing) -> BoxFuture<BeforeSend>;
    /// Lo que solo se le puede pedir a este tipo de grupo: `{ "do": "resume", … }`.
    fn request(self: Arc<Self>, action: Value) -> BoxFuture<Result<Value, String>>;
    /// El nombre que tiene ahora el chat.
    fn rename(&self, title: &str);
}
