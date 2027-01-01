//! Lo que el motor necesita del resto de Trex.
//!
//! Es la misma frontera que había entre la ventana y Rust: comandos por nombre con argumentos en
//! JSON (`invoke`) y las líneas de cada proceso. El servidor la cumple con `trex-core`; las pruebas,
//! con respuestas preparadas, y por eso el motor se puede comparar paso a paso con el anterior.
use std::future::Future;
use std::pin::Pin;

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Lo que devuelve un comando que falla: casi siempre texto, a veces un objeto con el motivo.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure(pub Value);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Value::String(text) => f.write_str(text),
            Value::Object(object) => match object.get("message").and_then(Value::as_str) {
                Some(message) => f.write_str(message),
                None => write!(f, "{}", self.0),
            },
            other => write!(f, "{other}"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<String> for Failure { fn from(text: String) -> Self { Self(Value::String(text)) } }
impl From<&str> for Failure { fn from(text: &str) -> Self { Self(Value::String(text.into())) } }

/// Lo que llega de un proceso, siempre en orden. `Exit` es lo último.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    Line(String),
    Stderr(String),
    Exit(Option<i32>),
}

pub trait Backend: Send + Sync + 'static {
    /// Ejecuta un comando de Trex por su nombre, como `invoke` en la ventana.
    fn call(&self, command: &str, args: Value) -> BoxFuture<Result<Value, Failure>>;

    /// Lanza el proceso de un asistente (`agent_spawn`). Lo que diga llega por `events`; el proceso
    /// sigue vivo hasta que termina o se pide `agent_kill`.
    fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>>;

    /// Milisegundos desde epoch. Las pruebas ponen su propio reloj.
    fn now(&self) -> u64;

    /// Un UUID v4 nuevo. Las pruebas los dan en orden.
    fn uuid(&self) -> String;
}
