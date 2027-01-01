//! Un Trex simulado para las pruebas: apunta cada comando y responde lo que diga la prueba.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::lock;
use crate::backend::{AgentEvent, Backend, BoxFuture, Failure};

pub type Reply = BoxFuture<Result<Value, Failure>>;
type Answer = Box<dyn Fn(&str, Value) -> Reply + Send + Sync>;

pub struct FakeBackend {
    calls: Mutex<Vec<(String, Value)>>,
    answer: Answer,
    /// Por donde habla el último proceso que se lanzó.
    agent: Mutex<Option<UnboundedSender<AgentEvent>>>,
    clock: AtomicU64,
    ids: AtomicU64,
}

/// Una respuesta que ya está lista.
pub fn ready(result: Result<Value, Failure>) -> Reply { Box::pin(async move { result }) }

impl FakeBackend {
    pub fn new(answer: impl Fn(&str, &Value) -> Result<Value, Failure> + Send + Sync + 'static) -> Arc<Self> {
        Self::slow(move |command, args| ready(answer(command, &args)))
    }

    /// Como `new`, para respuestas que tardan.
    pub fn slow(answer: impl Fn(&str, Value) -> Reply + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { calls: Mutex::default(), answer: Box::new(answer), agent: Mutex::default(), clock: AtomicU64::new(0), ids: AtomicU64::new(0) })
    }

    pub fn calls(&self) -> Vec<(String, Value)> { lock(&self.calls).clone() }
    /// Los argumentos de cada llamada a ese comando.
    pub fn args(&self, command: &str) -> Vec<Value> { lock(&self.calls).iter().filter(|(name, _)| name == command).map(|(_, args)| args.clone()).collect() }
    pub fn count(&self, command: &str) -> usize { self.args(command).len() }
    /// El último proceso dice o hace algo. Solo lo usan las pruebas que se compilan con los asistentes.
    #[allow(dead_code)]
    pub fn emit(&self, event: AgentEvent) { if let Some(agent) = &*lock(&self.agent) { let _ = agent.send(event); } }
    pub fn advance(&self, ms: u64) { self.clock.fetch_add(ms, Ordering::Relaxed); }
}

impl Backend for FakeBackend {
    fn call(&self, command: &str, args: Value) -> Reply {
        lock(&self.calls).push((command.to_string(), args.clone()));
        (self.answer)(command, args)
    }
    fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> {
        *lock(&self.agent) = Some(events);
        let reply = self.call("agent_spawn", request);
        Box::pin(async move { reply.await.map(|_| ()) })
    }
    fn now(&self) -> u64 { self.clock.load(Ordering::Relaxed) }
    fn uuid(&self) -> String { format!("uuid-{}", self.ids.fetch_add(1, Ordering::Relaxed) + 1) }
}

/// Deja avanzar a las tareas que ya pueden hacerlo.
pub async fn settle() { for _ in 0..20 { tokio::task::yield_now().await; } }
