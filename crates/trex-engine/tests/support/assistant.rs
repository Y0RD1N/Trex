//! El asistente simulado y los comandos de Trex, según el guion. Contesta igual que `scripts/motor/guion.mjs`.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Weak};
use std::time::Duration;

use regex::{Captures, Regex};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;
use tokio::time::Instant;
use trex_engine::backend::BoxFuture;
use trex_engine::{AgentEvent, Backend, Failure, Provider};

use super::compare::Call;

static MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{(request|message|session)(?::([^}]+))?\}").unwrap());
/// Vueltas que se dan a las tareas para que el motor se quede quieto. Sobran: cada una pasa por todas.
const TURNS: usize = 200;

pub struct Assistant {
    this: Weak<Self>,
    provider: Provider,
    /// Respuestas de los comandos de Trex y del asistente, por nombre.
    backend: Value,
    replies: Value,
    start: u64,
    origin: Instant,
    uuids: AtomicU64,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    calls: Vec<Call>,
    /// Cuántas veces se contestó ya a cada cosa: las respuestas van en orden y la última se repite.
    answered: HashMap<String, usize>,
    processes: Vec<(String, UnboundedSender<AgentEvent>)>,
    dead: HashSet<String>,
    /// Lo último que preguntó el motor de cada tipo, los mensajes que mandó y la conversación que eligió.
    requests: HashMap<String, Value>,
    messages: Vec<Value>,
    session: Option<Value>,
    pending: VecDeque<Pending>,
}

/// Lo que hará el asistente cuando el motor se quede quieto.
enum Pending { Reply { process: String, kind: String, id: Value }, Exit(String) }

impl Assistant {
    pub fn new(provider: Provider, backend: Value, replies: Value, start: u64) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            this: this.clone(), provider, backend, replies, start, origin: Instant::now(), uuids: AtomicU64::new(0), inner: Mutex::default(),
        })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap() }

    pub fn take_calls(&self) -> Vec<Call> { std::mem::take(&mut self.inner().calls) }

    /// El proceso número `index` (el primero es el 1); sin número, el último.
    pub fn process(&self, index: Option<u64>) -> String {
        let inner = self.inner();
        let found = match index { Some(index) => inner.processes.get(index as usize - 1), None => inner.processes.last() };
        found.map(|(id, _)| id.clone()).unwrap_or_default()
    }

    pub fn emit(&self, process: &str, event: AgentEvent) {
        let mut inner = self.inner();
        if inner.dead.contains(process) { return; }
        if matches!(event, AgentEvent::Exit(_)) { inner.dead.insert(process.into()); }
        if let Some((_, sender)) = inner.processes.iter().find(|(id, _)| id == process) { let _ = sender.send(event); }
    }

    /// Una línea del asistente a la última petición de tipo `kind`.
    pub fn reply_line(&self, id: Value, answer: &Value) -> String {
        let (result, error) = (&answer["result"], &answer["error"]);
        let result = if result.is_null() { json!({}) } else { result.clone() };
        let rpc = matches!(self.provider, Provider::Antigravity | Provider::Trex);
        let mut line = match (self.provider, error) {
            (Provider::Claude, Value::Null) => json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": result } }),
            (Provider::Claude, error) => json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": error } }),
            (_, Value::Null) => json!({ "id": id, "result": result }),
            (_, Value::String(message)) => json!({ "id": id, "error": { "code": -32000, "message": message } }),
            (_, error) => json!({ "id": id, "error": error }),
        };
        if rpc { line["jsonrpc"] = json!("2.0"); }
        line.to_string()
    }

    /// Cambia `${request:initialize}`, `${message:2}`, `${message:last}` y `${session}` por lo que valen ahora.
    pub fn fill(&self, value: &Value) -> Value {
        match value {
            Value::Array(items) => items.iter().map(|item| self.fill(item)).collect(),
            Value::Object(object) => object.iter().map(|(key, item)| (key.clone(), self.fill(item))).collect(),
            Value::String(text) => {
                let whole = MARKER.captures(text).filter(|found| found[0].len() == text.len()).map(|found| self.lookup(&found));
                whole.unwrap_or_else(|| MARKER.replace_all(text, |found: &Captures| match self.lookup(found) {
                    Value::String(text) => text,
                    other => other.to_string(),
                }).into())
            }
            other => other.clone(),
        }
    }

    fn lookup(&self, marker: &Captures) -> Value {
        let (inner, key) = (self.inner(), marker.get(2).map_or("", |key| key.as_str()));
        let found = match (&marker[1], key) {
            ("session", _) => inner.session.clone(),
            ("request", kind) => inner.requests.get(kind).cloned(),
            (_, "last") => inner.messages.last().cloned(),
            (_, index) => index.parse::<usize>().ok().and_then(|index| inner.messages.get(index - 1).cloned()),
        };
        drop(inner);
        found.unwrap_or_else(|| panic!("aún no existe {}", &marker[0]))
    }

    /// Cuando el motor no tiene más que hacer, contesta a lo que le preguntaron, de una en una.
    pub async fn quiet(&self) {
        settle(TURNS).await;
        while let Some(next) = self.next_pending() {
            match next {
                Pending::Exit(process) => self.emit(&process, AgentEvent::Exit(None)),
                Pending::Reply { process, kind, id } => match self.take(&self.replies, "asistente", &kind) {
                    Some(answer) => self.emit(&process, AgentEvent::Line(self.reply_line(id, &self.fill(&answer)))),
                    None => continue,
                },
            }
            settle(TURNS).await;
        }
    }

    fn next_pending(&self) -> Option<Pending> { self.inner().pending.pop_front() }

    /// Algo que mirar desde la última vez: si no lo hay, al avanzar el reloj no hace falta esperar tanto.
    pub fn activity(&self) -> usize { let inner = self.inner(); inner.calls.len() + inner.pending.len() }

    fn take(&self, answers: &Value, group: &str, key: &str) -> Option<Value> {
        let list = match &answers[key] { Value::Null => return None, Value::Array(list) => list.clone(), one => vec![one.clone()] };
        let mut inner = self.inner();
        let index = inner.answered.entry(format!("{group}/{key}")).or_default();
        *index += 1;
        list.get(*index - 1).or(list.last()).filter(|answer| !answer.is_null()).cloned()
    }

    /// Apunta la llamada en el momento, como `invoke`, y la contesta aunque nadie espere la respuesta.
    fn run(&self, command: &str, args: Value, events: Option<UnboundedSender<AgentEvent>>) -> BoxFuture<Result<Value, Failure>> {
        self.inner().calls.push((command.into(), args.clone()));
        let answer = self.take(&self.backend, "trex", command).unwrap_or_else(|| json!({ "error": format!("Sin simular: {command}") }));
        let result = if answer["error"].is_null() { Ok(answer["result"].clone()) } else { Err(Failure(answer["error"].clone())) };
        let Some(delay) = answer["delay"].as_u64() else {
            if result.is_ok() { self.observe(command, &args, events); }
            return Box::pin(async move { tokio::task::yield_now().await; result });
        };
        let (this, command, (done, finished)) = (self.this.clone(), command.to_string(), oneshot::channel());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            if let (Some(this), true) = (this.upgrade(), result.is_ok()) { this.observe(&command, &args, events); }
            let _ = done.send(result);
        });
        Box::pin(async move { finished.await.unwrap_or_else(|_| Err("El guion terminó.".into())) })
    }

    fn observe(&self, command: &str, args: &Value, events: Option<UnboundedSender<AgentEvent>>) {
        let id = args["id"].as_str().unwrap_or_default().to_string();
        let mut inner = self.inner();
        match (command, events) {
            ("agent_spawn", Some(events)) => {
                inner.processes.push((id, events));
                let flags = args["flags"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                if let Some(at) = flags.iter().position(|flag| flag == "--session-id") { inner.session = flags.get(at + 1).cloned(); }
            }
            ("agent_kill", _) => inner.pending.push_back(Pending::Exit(id)),
            ("agent_write", _) => {
                let line: Value = args["line"].as_str().and_then(|line| serde_json::from_str(line).ok()).unwrap_or_default();
                let only = |matches: bool, value| if matches { value } else { &Value::Null };
                let message = match self.provider {
                    Provider::Claude => only(line["type"] == "user", &line["uuid"]),
                    Provider::Codex => &line["params"]["clientUserMessageId"],
                    Provider::Antigravity => only(line["method"] == "session/prompt", &line["id"]),
                    Provider::Trex => only(line["method"] == "turn/start", &line["params"]["messageId"]),
                };
                let (kind, request) = if self.provider == Provider::Claude {
                    (only(line["type"] == "control_request", &line["request"]["subtype"]), &line["request_id"])
                } else { (&line["method"], &line["id"]) };
                if !message.is_null() { inner.messages.push(message.clone()); }
                if let (Some(kind), false) = (kind.as_str(), request.is_null()) {
                    inner.requests.insert(kind.into(), request.clone());
                    inner.pending.push_back(Pending::Reply { process: id, kind: kind.into(), id: request.clone() });
                }
            }
            _ => {}
        }
    }
}

pub async fn settle(turns: usize) { for _ in 0..turns { tokio::task::yield_now().await; } }

impl Backend for Assistant {
    fn call(&self, command: &str, args: Value) -> BoxFuture<Result<Value, Failure>> { self.run(command, args, None) }

    fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> {
        let spawned = self.run("agent_spawn", request, Some(events));
        Box::pin(async move { spawned.await.map(|_| ()) })
    }

    fn now(&self) -> u64 { self.start + self.origin.elapsed().as_millis() as u64 }

    fn uuid(&self) -> String { format!("00000000-0000-4000-8000-{:012}", self.uuids.fetch_add(1, Ordering::Relaxed) + 1) }
}
