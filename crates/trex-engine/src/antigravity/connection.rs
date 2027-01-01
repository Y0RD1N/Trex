//! La conexión con el servidor ACP: su proceso y JSON-RPC 2.0 por líneas. De `src/antigravityConnection.ts` y de la clase
//! `AcpConnection` de `src/acpProtocol.ts`. La usan los chats y las consultas sin chat; nunca empieza un turno por su cuenta.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::protocol::{notification_line, rejection_line, reply_line, request_line};
use crate::backend::{AgentEvent, Backend, BoxFuture, Failure};
use crate::json::{parse, stringify, Fields, Json};
use crate::launch::{api, lock};
use crate::process::run_now;

const LIMIT: Duration = Duration::from_secs(60);
const INVALID_PARAMS: i64 = -32602;
/// El código con el que el servidor pide iniciar sesión.
pub(super) const AUTH_REQUIRED: i64 = -32000;
/// Lo que dice JavaScript cuando algo se cancela antes de empezar.
const ABORTED: &str = "This operation was aborted";

/// Por qué no salió algo. Se escribe como el texto que ve la persona.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// El servidor contestó que no.
    Rejected { message: String, code: i64 },
    /// La línea no llegó a escribirse.
    Unwritten(String),
    Failed(String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Rejected { message, .. } | Self::Unwritten(message) | Self::Failed(message)) = self;
        f.write_str(message)
    }
}

impl Problem { pub fn needs_login(&self) -> bool { matches!(self, Self::Rejected { code: AUTH_REQUIRED, .. }) } }

impl From<Failure> for Problem { fn from(failure: Failure) -> Self { Self::Failed(failure.to_string()) } }
impl From<String> for Problem { fn from(text: String) -> Self { Self::Failed(text) } }
impl From<&str> for Problem { fn from(text: &str) -> Self { Self::Failed(text.into()) } }

/// Lo que llega del servidor sin que nadie lo haya preguntado.
pub enum Incoming<'a> {
    Notification { method: &'a str, params: &'a Json },
    /// Hay que contestarla con `reply` o `reject`.
    Request { id: &'a Value, method: &'a str, params: &'a Json },
    Stderr(String),
    Exit(Option<i32>),
}

pub type Handler = Box<dyn Fn(Incoming) + Send + Sync>;

/// La respuesta a una petición.
pub struct Answer {
    pub result: Result<Json, Problem>,
    /// La línea siguiente no se lee hasta que se suelta: así lo que se haga con la respuesta va siempre delante.
    pub attended: Option<oneshot::Sender<()>>,
}

/// Una petición ya hecha. El plazo cuenta desde entonces.
pub struct Reply { connection: Arc<Connection>, id: u64, method: String, answer: oneshot::Receiver<Answer>, deadline: Option<Instant> }

impl Reply {
    pub async fn wait(self) -> Answer {
        let failed = |problem: Problem| Answer { result: Err(problem), attended: None };
        let answer = match self.deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, self.answer).await,
            None => Ok(self.answer.await),
        };
        match answer {
            Ok(answer) => answer.unwrap_or_else(|_| failed(CLOSED.into())),
            Err(_) => {
                self.connection.link().pending.remove(&self.id);
                failed(format!("Antigravity no respondió a {}.", self.method).into())
            }
        }
    }
}

const CLOSED: &str = "La sesión de Antigravity se cerró.";

pub struct Connection {
    backend: Arc<dyn Backend>,
    link: Mutex<Link>,
    /// Lo que contestó el servidor al presentarse.
    init: OnceLock<Json>,
}

#[derive(Default)]
struct Link {
    closed: bool,
    /// El proceso, desde que se pide lanzarlo.
    process: Option<String>,
    sequence: u64,
    pending: BTreeMap<u64, oneshot::Sender<Answer>>,
}

impl Connection {
    /// Todavía sin proceso: lo lanza `open`. Cerrarla antes cancela ese arranque.
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Self> { Arc::new(Self { backend, link: Mutex::default(), init: OnceLock::new() }) }

    fn link(&self) -> MutexGuard<'_, Link> { lock(&self.link) }

    pub fn capabilities(&self) -> &Value { self.init.get().map_or(&Value::Null, |init| init.field("agentCapabilities")) }
    pub fn auth_methods(&self) -> &[Value] { self.init.get().map_or(&[], |init| init.list("authMethods")) }

    /// Lanza el servidor y se presenta. Si falla o se cierra a medias, no queda ningún proceso vivo.
    pub async fn open(self: &Arc<Self>, command: &str, config_dir: &str, cwd: &str, subagents: bool, handler: Handler) -> Result<(), Problem> {
        let opened = self.launch(command, config_dir, cwd, subagents, handler).await;
        if opened.is_err() { self.close().await; }
        opened
    }

    async fn launch(self: &Arc<Self>, command: &str, config_dir: &str, cwd: &str, subagents: bool, handler: Handler) -> Result<(), Problem> {
        if self.link().closed { return Err(ABORTED.into()); }
        let runtime: Value = api::call(&*self.backend, "antigravity_runtime", json!({ "command": command, "configDir": config_dir })).await?;
        let id = {
            let mut link = self.link();
            if link.closed { return Err(ABORTED.into()); }
            if !runtime.flag("installed") || runtime.text("command").is_empty() {
                return Err("Antigravity necesita su componente ACP oficial. Instálalo desde Ajustes > Asistentes > Antigravity.".into());
            }
            link.process.insert(format!("trex-acp-{}", self.backend.uuid())).clone()
        };
        let request = json!({
            "id": id, "cwd": cwd, "command": runtime["command"], "profileArgs": null, "flags": runtime["flags"], "shell": "", "env": runtime["env"],
        });
        let (sender, events) = unbounded_channel();
        tokio::spawn(self.clone().listen(events, handler));
        // Sigue aunque quien lo pidió deje de esperar: si no, un proceso a medio lanzar quedaría sin dueño.
        let connection = self.clone();
        run_now(async move {
            connection.backend.spawn_agent(request, sender).await?;
            if !connection.link().closed { return Ok(()); }
            // Se cerró cuando el proceso aún no existía: aquel cierre no lo encontró.
            connection.kill(id).await;
            Err(Problem::from("Se canceló el arranque de Antigravity."))
        }).await?;
        self.introduce(subagents).await
    }

    async fn introduce(self: &Arc<Self>, subagents: bool) -> Result<(), Problem> {
        let ask = |subagents: bool| {
            let mut capabilities = json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false });
            if subagents { capabilities["subagents"] = json!({}); }
            let client = json!({ "name": "trex", "title": "Trex", "version": "0.1.0" });
            self.call("initialize", json!({ "protocolVersion": 1, "clientCapabilities": capabilities, "clientInfo": client }))
        };
        let init = match ask(subagents).await {
            // Los servidores anteriores no conocen los subagentes y rechazan la petición entera.
            Err(Problem::Rejected { code: INVALID_PARAMS, .. }) if subagents => ask(false).await?,
            answer => answer?,
        };
        if init.number("protocolVersion") != Some(1.0) || init.field("agentInfo").text("name") != "antigravity-acp" {
            return Err("El componente no se identificó como el servidor ACP oficial de Antigravity.".into());
        }
        self.init.get_or_init(|| init);
        Ok(())
    }

    async fn listen(self: Arc<Self>, mut events: UnboundedReceiver<AgentEvent>, handler: Handler) {
        while let Some(event) = events.recv().await {
            if self.link().closed { return; }
            match event {
                AgentEvent::Line(line) => if let Some(attended) = self.accept(&line, &handler) { let _ = attended.await; },
                AgentEvent::Stderr(line) => handler(Incoming::Stderr(line)),
                AgentEvent::Exit(code) => {
                    drop(self.close());
                    return handler(Incoming::Exit(code));
                }
            }
        }
    }

    /// Lee una línea. Si es la respuesta que alguien espera, devuelve cuándo la habrá atendido.
    fn accept(&self, line: &str, handler: &Handler) -> Option<oneshot::Receiver<()>> {
        let message = parse(line)?;
        if message.text("jsonrpc") != "2.0" { return None; }
        let id = message.field("id");
        if let Some(method) = message.field("method").as_str() {
            let empty = Json::new();
            let params = message.record("params").unwrap_or(&empty);
            handler(if id.is_number() || id.is_string() { Incoming::Request { id, method, params } } else { Incoming::Notification { method, params } });
            return None;
        }
        if message.get("result").is_none() && message.get("error").is_none() { return None; }
        let asked = id.as_f64().filter(|id| *id >= 0.0 && id.fract() == 0.0)? as u64;
        let waiting = self.link().pending.remove(&asked)?;
        let result = match message.record("error") {
            Some(error) => Err(Problem::Rejected {
                message: Some(error.text("message")).filter(|text| !text.is_empty()).unwrap_or("Antigravity rechazó la petición.").into(),
                code: error.number("code").map_or(-32603, |code| code as i64),
            }),
            None => Ok(message.record("result").cloned().unwrap_or_default()),
        };
        let (attended, attending) = oneshot::channel();
        waiting.send(Answer { result, attended: Some(attended) }).ok()?;
        Some(attending)
    }

    /// Pregunta algo. Devuelve la respuesta que llegará y si la línea se pudo escribir. Sin `limit` espera lo que haga falta.
    pub fn issue(self: &Arc<Self>, method: &str, params: Value, limit: Option<Duration>) -> (Reply, BoxFuture<Result<(), Problem>>) {
        let (sender, answer) = oneshot::channel();
        let mut link = self.link();
        link.sequence += 1;
        let id = link.sequence;
        let reply = Reply { connection: self.clone(), id, method: method.into(), answer, deadline: limit.map(|limit| Instant::now() + limit) };
        if link.closed {
            let problem = Problem::Unwritten("La conexión con Antigravity está cerrada.".into());
            let _ = sender.send(Answer { result: Err(problem.clone()), attended: None });
            return (reply, Box::pin(std::future::ready(Err(problem))));
        }
        link.pending.insert(id, sender);
        drop(link);
        let (connection, line) = (self.clone(), request_line(id, method, params));
        let written = run_now(async move {
            let problem = match connection.write(line).await { Ok(()) => return Ok(()), Err(failure) => Problem::Unwritten(failure.to_string()) };
            let waiting = connection.link().pending.remove(&id);
            if let Some(waiting) = waiting { let _ = waiting.send(Answer { result: Err(problem.clone()), attended: None }); }
            Err(problem)
        });
        (reply, written)
    }

    /// Pregunta algo que no toca el estado de nadie y espera la respuesta.
    pub async fn call(self: &Arc<Self>, method: &str, params: Value) -> Result<Json, Problem> { self.ask(method, params).wait().await.result }

    /// Como `call`, para quien tiene que atender la respuesta con su propio candado.
    pub fn ask(self: &Arc<Self>, method: &str, params: Value) -> Reply { self.issue(method, params, Some(LIMIT)).0 }

    pub fn notify(&self, method: &str, params: Value) -> BoxFuture<Result<(), Problem>> { self.send(notification_line(method, params)) }
    pub fn reply(&self, id: &Value, result: Value) -> BoxFuture<Result<(), Problem>> { self.send(reply_line(id, result)) }
    /// Contesta que eso no lo sabe hacer.
    pub fn reject(&self, id: &Value) { drop(self.send(rejection_line(id))); }

    fn send(&self, line: Value) -> BoxFuture<Result<(), Problem>> {
        if self.link().closed { return Box::pin(std::future::ready(Err("La conexión está cerrada.".into()))); }
        let written = self.write(line);
        run_now(async move { written.await.map_err(Problem::from) })
    }

    fn write(&self, line: Value) -> BoxFuture<Result<(), Failure>> {
        let id = self.link().process.clone().unwrap_or_default();
        let call = self.backend.call("agent_write", json!({ "id": id, "line": stringify(&line) }));
        Box::pin(async move { call.await.map(|_| ()) })
    }

    fn kill(&self, id: String) -> BoxFuture<()> {
        let call = self.backend.call("agent_kill", json!({ "id": id }));
        run_now(async move { let _ = call.await; })
    }

    /// Cierra el proceso y falla lo que se estuviera esperando. Empieza ya, aunque nadie espere a que termine.
    pub fn close(&self) -> BoxFuture<()> {
        let (process, pending) = {
            let mut link = self.link();
            if std::mem::replace(&mut link.closed, true) { return Box::pin(std::future::ready(())); }
            (link.process.clone(), std::mem::take(&mut link.pending))
        };
        for waiting in pending.into_values() { let _ = waiting.send(Answer { result: Err(CLOSED.into()), attended: None }); }
        match process { Some(id) => self.kill(id), None => Box::pin(std::future::ready(())) }
    }
}
