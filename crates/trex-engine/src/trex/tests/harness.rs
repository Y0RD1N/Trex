//! Un Trex CLI simulado que contesta solo, salvo a lo que la prueba le diga que retenga, y una sesión que habla con él.
//! De los arneses de `scripts/trex-session.test.mjs` y `scripts/queue-send-now.test.mjs`.
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::oneshot;

use crate::backend::{AgentEvent, Backend, BoxFuture, Failure};
use crate::chat::{ChatItem, ChatState, CompletionStatus, OutgoingImage, UserItem};
use crate::json::{parse, Fields};
use crate::launch::{lock, Launcher};
use crate::queue::{QueueReceipt, QueueSnapshot, QueuedMessage};
use crate::session::{ChatSession, Outgoing, SessionOptions};
use crate::trex::TrexSession;

pub const CWD: &str = "D:/project";
type Written = Result<Value, Failure>;

/// Cómo es el chat y qué hace el CLI.
pub struct Setup {
    pub options: SessionOptions,
    hold: &'static [&'static str],
    /// Lo que cambia en la respuesta a `session/start`.
    opened: Value,
    /// Lo que contestan los comandos de Trex, además de lo habitual.
    commands: BTreeMap<&'static str, Result<Value, &'static str>>,
    chrome: bool,
}

pub fn chat() -> Setup {
    let options = SessionOptions {
        session_id: "tab".into(), cwd: CWD.into(), command: Some("trex-agent".into()), args: Some("--profile TREX1".into()), shell: "powershell".into(),
        mode: Some("ask".into()), model: Some("deepseek".into()), effort: Some("high".into()), ..SessionOptions::default()
    };
    Setup { options, hold: &[], opened: json!({}), commands: BTreeMap::new(), chrome: false }
}

impl Setup {
    pub fn options(mut self, change: impl FnOnce(&mut SessionOptions)) -> Self { change(&mut self.options); self }
    /// Peticiones que no se contestan, y `spawn`, hasta que la prueba lo diga.
    pub fn hold(self, hold: &'static [&'static str]) -> Self { Self { hold, ..self } }
    pub fn opened(self, opened: Value) -> Self { Self { opened, ..self } }
    pub fn command(mut self, name: &'static str, answer: Result<Value, &'static str>) -> Self { self.commands.insert(name, answer); self }
    /// La extensión del navegador está en marcha.
    pub fn chrome(self) -> Self { Self { chrome: true, ..self } }

    pub fn open(self) -> Harness {
        let held = self.hold.iter().map(|name| name.to_string()).collect();
        let cli = Arc::new(FakeTrex { commands: self.commands, inner: Mutex::new(Inner { held, opened: self.opened, queue: waiting_queue(), ..Inner::default() }) });
        let launcher = Launcher::new(cli.clone());
        launcher.set_chrome_available(self.chrome, false);
        Harness { session: TrexSession::new(launcher, self.options, unbounded_channel().0), cli }
    }

    /// Abierto y con la conversación lista, si el CLI la abre.
    pub async fn ready(self) -> Harness {
        let harness = self.open();
        harness.session.clone().start().await;
        harness.pump().await;
        harness
    }
}

/// Un mensaje que espera y otro ya reservado: nada de lo que hace la persona debe tocarlos.
fn waiting_queue() -> QueueSnapshot {
    let message = |id: &str, text: &str| QueuedMessage { id: id.into(), text: text.into(), created_at: 1, ..QueuedMessage::default() };
    let receipt = QueueReceipt { id: "receipt-1".into(), messages: vec![message("queued-1", "Preserva los archivos")] };
    QueueSnapshot { messages: vec![message("queued-2", "Después")], receipt: Some(receipt), ..QueueSnapshot::default() }
}

/// Una línea que el motor escribió al CLI.
#[derive(Debug, Clone)]
pub struct Write { pub process: String, pub message: Value }

impl Write {
    pub fn method(&self) -> &str { self.message.text("method") }
    pub fn params(&self) -> &Value { self.message.field("params") }
    /// El mensaje de la persona al que corresponde.
    pub fn user(&self) -> String { self.params().text("messageId").into() }
}

#[derive(Default)]
struct Inner {
    calls: Vec<(String, Value)>,
    writes: Vec<Write>,
    agents: Vec<(String, UnboundedSender<AgentEvent>)>,
    held: HashSet<String>,
    spawning: Vec<oneshot::Sender<Result<(), Failure>>>,
    opened: Value,
    queue: QueueSnapshot,
    ids: u64,
    now: u64,
}

struct FakeTrex { commands: BTreeMap<&'static str, Result<Value, &'static str>>, inner: Mutex<Inner> }

impl Inner {
    fn say(&self, process: &str, line: Value) { self.event(process, AgentEvent::Line(line.to_string())); }
    fn event(&self, process: &str, event: AgentEvent) {
        if let Some((_, agent)) = self.agents.iter().find(|(id, _)| id == process) { let _ = agent.send(event); }
    }

    fn reply(&self, write: &Write) -> Option<Value> {
        let params = write.params();
        Some(match write.method() {
            "initialize" => json!({ "protocolVersion": 1 }),
            "models/list" => json!({ "models": [
                { "id": "deepseek", "name": "DeepSeek", "efforts": ["high", "max"], "contextWindow": 1_000_000 }, { "id": "mini", "efforts": ["low"], "contextWindow": 32_000 },
            ] }),
            "session/start" => {
                let mut opened = json!({ "sessionId": "session", "mode": params["mode"], "model": params["model"], "effort": params["effort"], "items": [],
                    "instructionsApplied": true, "coordinationEnabled": true, "accessibilityEnabled": true, "accessibilityWindowScope": true, "imagesEnabled": true,
                    "applicationIntegrations": { "github": false, "blender": false, "hyperframes": false } });
                for (key, value) in self.opened.as_object().into_iter().flatten() { opened[key] = value.clone(); }
                opened
            }
            "turn/start" => json!({ "accepted": true }),
            "inbox/available" => json!({ "notified": true }),
            "process/list" => json!({ "processes": [] }),
            "turn/interrupt" | "permission/respond" | "session/recover" => json!({}),
            _ => return None,
        })
    }
}

impl FakeTrex {
    fn inner(&self) -> MutexGuard<'_, Inner> { lock(&self.inner) }

    /// Lo que contesta un comando de Trex. Lo que no está aquí falla, y el chat tiene que poder seguir sin ello.
    fn command(&self, name: &str, args: &Value) -> Written {
        if let Some(answer) = self.commands.get(name) { return answer.clone().map_err(Failure::from); }
        Ok(match name {
            "message_queue_mcp_config" => {
                let peer = args.field("peer");
                let scope = if args["peersOnly"] == true { "--peers-only" } else { "--all" };
                json!({ "mcp_servers.trex_inbox.command": "C:/Trex/trex.exe", "mcp_servers.trex_inbox.args":
                    ["--trex-inbox-mcp", "C:/Trex/data", args["queueId"], scope, "--peer", peer["session"], peer["project"]] })
            }
            "agent_kill" => Value::Null,
            name if name.starts_with("message_queue_") => json!(self.inner().queue),
            _ => return Err(format!("Sin simular: {name}").into()),
        })
    }
}

impl Backend for FakeTrex {
    fn call(&self, command: &str, args: Value) -> BoxFuture<Written> {
        self.inner().calls.push((command.into(), args.clone()));
        if command != "agent_write" { return Box::pin(std::future::ready(self.command(command, &args))); }
        let mut inner = self.inner();
        let write = Write { process: args.text("id").into(), message: parse(args.text("line")).expect("una línea JSON") };
        inner.writes.push(write.clone());
        if !inner.held.contains(write.method()) {
            if let Some(result) = inner.reply(&write) { inner.say(&write.process, json!({ "jsonrpc": "2.0", "id": write.message["id"], "result": result })); }
        }
        Box::pin(std::future::ready(Ok(Value::Null)))
    }

    fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> {
        let mut inner = self.inner();
        inner.agents.push((request.text("id").into(), events));
        inner.calls.push(("agent_spawn".into(), request));
        if !inner.held.contains("spawn") { return Box::pin(std::future::ready(Ok(()))); }
        let (open, gate) = oneshot::channel();
        inner.spawning.push(open);
        Box::pin(async move { gate.await.unwrap_or(Ok(())) })
    }

    fn now(&self) -> u64 { self.inner().now }

    fn uuid(&self) -> String {
        let mut inner = self.inner();
        inner.ids += 1;
        format!("uuid-{}", inner.ids)
    }
}

pub struct Harness { pub session: Arc<TrexSession>, cli: Arc<FakeTrex> }

/// Un envío en marcha.
pub struct Sent { task: BoxFuture<bool>, result: Option<bool> }

impl Sent {
    /// Cómo acabó; `None` si todavía espera.
    pub async fn outcome(&mut self) -> Option<bool> {
        settle().await;
        if self.result.is_none() {
            if let Poll::Ready(result) = self.task.as_mut().poll(&mut Context::from_waker(Waker::noop())) { self.result = Some(result); }
        }
        self.result
    }
}

async fn settle() { for _ in 0..200 { tokio::task::yield_now().await; } }

pub fn outgoing(text: &str) -> Outgoing { Outgoing { text: text.into(), ..Outgoing::default() } }

/// Un mensaje con todo lo que puede llevar.
pub fn full_message() -> Outgoing {
    let images = [("image/png", "aW1nLTE="), ("image/webp", "aW1nLTI=")].map(|(media, data)| OutgoingImage { media_type: media.into(), data: data.into() }).to_vec();
    Outgoing { text: "Complete request\n\nD:/informes/informe final ñ.csv".into(), images, previews: vec!["preview-one".into(), "preview-two".into()], display: Some("Complete request".into()) }
}

impl Harness {
    pub async fn pump(&self) { settle().await; }

    pub async fn advance(&self, ms: u64) {
        self.cli.inner().now += ms;
        tokio::time::advance(Duration::from_millis(ms)).await;
        settle().await;
    }

    // --- Lo que hace la persona ---

    pub fn send(&self, text: &str) -> Sent { Sent { task: self.session.clone().send(outgoing(text)), result: None } }
    pub fn send_now(&self, message: Outgoing) -> Sent { Sent { task: self.session.clone().send_now(message), result: None } }
    /// Manda un mensaje y espera a que salga.
    pub async fn sends(&self, text: &str) -> bool { self.session.clone().send(outgoing(text)).await }
    /// Un turno en marcha y su mensaje.
    pub async fn working(&self) -> String {
        assert!(self.sends("old request").await);
        self.user_writes().pop().expect("un turno").user()
    }
    pub fn stop(&self) { self.session.clone().interrupt(); }
    pub fn restart(&self) { drop(self.session.clone().start()); }
    pub fn run(&self, command: &str) -> bool { self.session.clone().run_command(command, "") }
    /// Cada forma de abandonar lo que estaba en marcha.
    pub fn leave(&self, how: &str) {
        match how {
            "restart" => self.restart(),
            "exit" => self.exit(Some(1)),
            "close" => self.session.clone().close(),
            _ => panic!("{how}"),
        }
    }

    // --- Lo que hace el CLI ---

    pub fn hold(&self, name: &str) { self.cli.inner().held.insert(name.into()); }
    pub fn release(&self, name: &str) { self.cli.inner().held.remove(name); }
    /// Termina de lanzar los procesos retenidos; con un motivo, falla.
    pub fn spawned(&self, result: Result<(), &str>) {
        for gate in std::mem::take(&mut self.cli.inner().spawning) { let _ = gate.send(result.map_err(Failure::from)); }
    }
    pub fn respond(&self, request: &Write, result: Value) { self.cli.inner().say(&request.process, json!({ "jsonrpc": "2.0", "id": request.message["id"], "result": result })); }
    pub fn reject(&self, request: &Write, reason: &str) {
        self.cli.inner().say(&request.process, json!({ "jsonrpc": "2.0", "id": request.message["id"], "error": { "code": -32000, "message": reason } }));
    }
    pub async fn line(&self, line: Value) {
        {
            let inner = self.cli.inner();
            if let Some((process, _)) = inner.agents.last() { inner.say(process, line); }
        }
        self.pump().await;
    }
    /// Un aviso de la conversación; `params` puede cambiar de qué conversación o de qué mensaje es.
    pub async fn event(&self, method: &str, message: &str, params: Value) {
        let mut all = json!({ "sessionId": "session", "messageId": message });
        for (key, value) in params.as_object().into_iter().flatten() { all[key] = value.clone(); }
        self.line(json!({ "jsonrpc": "2.0", "method": method, "params": all })).await;
    }
    pub async fn complete(&self, message: &str, status: &str) { self.event("turn/completed", message, json!({ "status": status })).await }
    pub fn exit(&self, code: Option<i32>) {
        let inner = self.cli.inner();
        if let Some((process, _)) = inner.agents.last() { inner.event(process, AgentEvent::Exit(code)); }
    }

    // --- Lo que pidió el motor ---

    pub fn args_of(&self, command: &str) -> Vec<Value> { self.cli.inner().calls.iter().filter(|(name, _)| name == command).map(|(_, args)| args.clone()).collect() }
    pub fn spawns(&self) -> Vec<Value> { self.args_of("agent_spawn") }
    /// Todo lo escrito menos las consultas de terminales, que van por su cuenta.
    pub fn writes(&self) -> Vec<Write> { self.cli.inner().writes.iter().filter(|write| write.method() != "process/list").cloned().collect() }
    pub fn requests(&self, method: &str) -> Vec<Write> { self.writes().into_iter().filter(|write| write.method() == method).collect() }
    pub fn last_request(&self, method: &str) -> Write { self.requests(method).pop().unwrap_or_else(|| panic!("nadie pidió {method}")) }
    pub fn user_writes(&self) -> Vec<Write> { self.requests("turn/start") }
    /// Lo que se le ofreció a la última conversación.
    pub fn conversation(&self) -> Value { self.last_request("session/start").params().clone() }
    /// Lo que se le pidió a la cola, además de leerla para enseñarla.
    pub fn queue_calls(&self) -> Vec<String> {
        let inner = self.cli.inner();
        inner.calls.iter().filter_map(|(name, _)| name.strip_prefix("message_queue_")).filter(|name| !matches!(*name, "mcp_config" | "list")).map(str::to_string).collect()
    }

    // --- Lo que se ve ---

    pub fn state(&self) -> ChatState { self.session.state() }
    pub fn user(&self, text: &str) -> UserItem {
        self.state().items.iter().rev().filter_map(ChatItem::as_user).find(|user| user.text == text).unwrap_or_else(|| panic!("no se ve «{text}»")).clone()
    }
    pub fn notices(&self) -> Vec<String> { self.state().items.iter().filter_map(|item| match item { ChatItem::Notice(notice) => Some(notice.text.clone()), _ => None }).collect() }
    pub fn told(&self, text: &str) -> bool { self.notices().iter().any(|notice| notice.contains(text)) }
    /// Cómo acabó lo último.
    pub fn last(&self) -> CompletionStatus { self.state().last_completion.expect("algo terminado").status }
}
