//! Un Codex simulado que contesta solo, salvo a lo que la prueba le diga que retenga, y una sesión que habla con él.
//! De los arneses de `scripts/queue-send-now.test.mjs` y `scripts/tool-binding-session.test.mjs`.
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::oneshot;

use crate::backend::{AgentEvent, Backend, BoxFuture, Failure};
use crate::chat::{ChatItem, ChatState, CompletionStatus, OutgoingImage, PermissionItem, UserItem};
use crate::codex::CodexSession;
use crate::json::{parse, Fields};
use crate::launch::integrations::{DESKTOP_INPUT_TOOLS, DESKTOP_READ_TOOLS};
use crate::launch::{lock, Launcher};
use crate::queue::{QueueReceipt, QueueSnapshot, QueuedMessage};
use crate::session::{ChatSession, Outgoing, SessionOptions};

pub const CWD: &str = "D:/projects/trex";
type Written = Result<Value, Failure>;

/// Cómo es el chat y qué hace Codex.
pub struct Setup {
    pub options: SessionOptions,
    /// Métodos que no se contestan, comandos que no terminan (`spawn`, `trex_desktop_mcp_config`) y escrituras que no
    /// acaban (`escribir turn/start`), hasta que la prueba lo diga.
    pub hold: &'static [&'static str],
    pub history: Vec<Value>,
    /// Los permisos de la configuración de Codex, para lo que el chat no fija.
    pub native: (&'static str, &'static str),
    /// Cambia lo que contesta Codex al abrir un hilo.
    pub confirm: Option<fn(&Value, Value) -> Value>,
    /// Los servidores que dice tener el hilo; sin él, los que se conectaron, con las herramientas de su modo.
    pub inventory: Option<Value>,
    /// Líneas que no se pueden escribir.
    pub refuse: Option<fn(&Value) -> bool>,
    /// No se pudo averiguar qué aplicaciones hay instaladas: se dan por presentes. Si no, no hay ninguna.
    pub undetected: bool,
}

/// Un chat corriente, que pregunta antes de actuar y no tiene herramientas conectadas.
pub fn chat() -> Setup {
    let options = SessionOptions { session_id: "tab".into(), cwd: CWD.into(), shell: "powershell".into(), mode: Some("ask".into()), ..SessionOptions::default() };
    Setup { options, hold: &[], history: vec![], native: ("workspace-write", "on-request"), confirm: None, inventory: None, refuse: None, undetected: false }
}

/// Un chat que controla el equipo: sus herramientas se conectan con los permisos que tenga.
pub fn desktop(mode: Option<&str>) -> Setup { chat().options(|options| (options.desktop_enabled, options.mode) = (true, mode.map(str::to_string))) }

pub fn saved_history() -> Vec<Value> {
    vec![json!({ "id": "old-turn", "status": "completed", "items": [{ "type": "userMessage", "id": "old-user", "content": [{ "type": "text", "text": "Original request" }] }] })]
}

impl Setup {
    pub fn options(mut self, change: impl FnOnce(&mut SessionOptions)) -> Self { change(&mut self.options); self }
    pub fn args(self, args: &str) -> Self { self.options(|options| options.args = Some(args.into())) }
    pub fn hold(self, hold: &'static [&'static str]) -> Self { Self { hold, ..self } }
    pub fn saved(self, conversation: &str) -> Self { Self { history: saved_history(), ..self }.options(|options| options.conversation_id = Some(conversation.into())) }

    pub fn open(self) -> Harness {
        let codex = Arc::new(FakeCodex { history: self.history, native: self.native, confirm: self.confirm, inventory: self.inventory, undetected: self.undetected, inner: Mutex::default() });
        lock(&codex.inner).held = self.hold.iter().map(|name| name.to_string()).collect();
        lock(&codex.inner).refuse = self.refuse;
        lock(&codex.inner).queue = waiting_queue();
        let session = CodexSession::new(Launcher::new(codex.clone()), self.options, unbounded_channel().0);
        Harness { session, codex }
    }

    /// Abierto y con Codex listo.
    pub async fn ready(self) -> Harness {
        let harness = self.open();
        harness.session.clone().start().await;
        harness.pump().await;
        harness
    }
}

/// Un mensaje que espera y otro ya reservado: nada de lo que hace la persona debe tocarlos.
fn waiting_queue() -> QueueSnapshot {
    let message = QueuedMessage { id: "still-queued".into(), text: "Do not automatically drain this message".into(), created_at: 1, ..QueuedMessage::default() };
    QueueSnapshot { messages: vec![message.clone()], receipt: Some(QueueReceipt { id: "unconsumed-receipt".into(), messages: vec![message] }), ..QueueSnapshot::default() }
}

/// Una línea que el motor escribió a Codex.
#[derive(Debug, Clone)]
pub struct Write { pub process: String, pub message: Value }

impl Write {
    pub fn method(&self) -> &str { self.message.text("method") }
    pub fn params(&self) -> &Value { self.message.field("params") }
    pub fn config(&self, key: &str) -> &Value { self.params().field("config").field(key) }
    /// El mensaje de la persona al que corresponde.
    pub fn user(&self) -> String { self.params().text("clientUserMessageId").into() }
}

/// Algo que no termina hasta que lo diga la prueba. Si es una línea, Codex no la recibe hasta entonces.
struct Gate { name: String, open: oneshot::Sender<Result<(), Failure>>, line: Option<(String, Value)> }

#[derive(Default)]
struct Inner {
    calls: Vec<(String, Value)>,
    writes: Vec<Write>,
    agents: Vec<(String, UnboundedSender<AgentEvent>)>,
    held: HashSet<String>,
    refuse: Option<fn(&Value) -> bool>,
    gates: Vec<Gate>,
    queue: QueueSnapshot,
    threads: usize,
    turns: usize,
    ids: u64,
    turn: String,
    conversation: String,
    now: u64,
}

struct FakeCodex {
    history: Vec<Value>,
    native: (&'static str, &'static str),
    confirm: Option<fn(&Value, Value) -> Value>,
    inventory: Option<Value>,
    undetected: bool,
    inner: Mutex<Inner>,
}

impl FakeCodex {
    fn inner(&self) -> MutexGuard<'_, Inner> { lock(&self.inner) }

    /// Lo que contesta un comando de Trex. Lo que no está aquí falla, y el chat tiene que poder seguir sin ello.
    fn command(&self, name: &str, args: &Value) -> Written {
        Ok(match name {
            "message_queue_mcp_config" => json!({ "mcp_servers.trex_inbox.command": "trex-inbox" }),
            "codex_context_windows" => json!({}),
            "integration_dependencies" if !self.undetected => json!({}),
            "trex_desktop_mcp_config" => json!({ "command": "offline-desktop", "args": ["--trex-desktop-mcp", "--mode", args["mode"]] }),
            "trex_a11y_mcp_config" => json!({ "command": "offline-a11y", "args": ["a11y-mcp", "--mode", args["mode"]] }),
            "agent_kill" => Value::Null,
            name if name.starts_with("message_queue_") => json!(self.inner().queue),
            _ => return Err(format!("Sin simular: {name}").into()),
        })
    }

    /// Recibe una línea del motor y, si no hay que retenerla, la contesta en el acto.
    fn written(&self, process: &str, message: Value) {
        let write = Write { process: process.into(), message };
        let mut inner = self.inner();
        if write.message.get("id").is_none() || inner.held.contains(write.method()) { return; }
        if let Some(result) = self.reply(&mut inner, &write) { inner.say(process, json!({ "id": write.message["id"], "result": result })); }
    }

    fn reply(&self, inner: &mut Inner, write: &Write) -> Option<Value> {
        Some(match write.method() {
            "initialize" | "turn/interrupt" => json!({}),
            "model/list" | "skills/list" | "account/rateLimits/read" => json!({ "data": [] }),
            "thread/turns/list" => json!({ "data": self.history }),
            "mcpServerStatus/list" => self.inventory.clone().unwrap_or_else(|| connected(inner)),
            "thread/start" | "thread/fork" | "thread/resume" => {
                inner.threads += 1;
                inner.conversation = if write.method() == "thread/resume" { write.params().text("threadId").into() } else { format!("thread-{}", inner.threads) };
                let native = self.permissions(inner, write);
                let mut response = self.confirm.map_or(native.clone(), |confirm| confirm(&write.message, native));
                response["thread"] = json!({ "id": inner.conversation });
                response["model"] = json!("offline-model");
                response
            }
            "turn/start" => {
                inner.turns += 1;
                inner.turn = format!("turn-{}", inner.turns);
                json!({ "turn": { "id": inner.turn } })
            }
            "turn/steer" => json!({ "turnId": inner.turn }),
            _ => return None,
        })
    }

    /// Los permisos con los que Codex abre un hilo: los que le piden o, si no, los de su configuración.
    fn permissions(&self, inner: &Inner, write: &Write) -> Value {
        let spawn = inner.calls.iter().filter(|(name, _)| name == "agent_spawn").find(|(_, args)| args.text("id") == write.process);
        let flag = |name: &str| spawn?.1.list("flags").iter().find_map(|flag| flag.as_str()?.strip_prefix(name)?.strip_prefix("=\"")?.strip_suffix('"')).map(str::to_string);
        let chosen = |param: &str, setting: &str, native: &str| {
            let asked = [write.params().text(param), write.config(setting).as_str().unwrap_or("")].into_iter().find(|value| !value.is_empty()).map(str::to_string);
            asked.or_else(|| flag(setting)).unwrap_or_else(|| native.into())
        };
        let sandbox = match chosen("sandbox", "sandbox_mode", self.native.0).as_str() { "read-only" => "readOnly", "danger-full-access" => "dangerFullAccess", _ => "workspaceWrite" };
        json!({ "sandboxPolicy": { "type": sandbox }, "approvalPolicy": chosen("approvalPolicy", "approval_policy", self.native.1) })
    }
}

fn opens_thread(write: &Write) -> bool { matches!(write.method(), "thread/start" | "thread/resume" | "thread/fork") }

pub fn inventory(server: &str, tools: &[&str]) -> Value {
    let tools: serde_json::Map<_, _> = tools.iter().map(|name| (name.to_string(), json!({ "name": name }))).collect();
    json!({ "data": [{ "name": server, "runtimeStatus": "connected", "toolsError": null, "tools": tools }] })
}

/// El control del equipo del último hilo, con las herramientas de su modo.
fn connected(inner: &Inner) -> Value {
    let args = inner.writes.iter().rev().find(|write| opens_thread(write)).map(|write| write.config("mcp_servers.trex_desktop.args"));
    let observes = args.and_then(Value::as_array).and_then(|args| args.last()).is_some_and(|mode| mode == "observe");
    inventory("trex_desktop", &if observes { DESKTOP_READ_TOOLS.to_vec() } else { [&DESKTOP_READ_TOOLS[..], &DESKTOP_INPUT_TOOLS[..]].concat() })
}

impl Inner {
    fn say(&self, process: &str, line: Value) { self.event(process, AgentEvent::Line(line.to_string())); }
    fn event(&self, process: &str, event: AgentEvent) {
        if let Some((_, agent)) = self.agents.iter().find(|(id, _)| id == process) { let _ = agent.send(event); }
    }
    /// Si hay que retener `name`, lo que hay que esperar.
    fn gate(&mut self, name: String, line: Option<(String, Value)>) -> Option<oneshot::Receiver<Result<(), Failure>>> {
        if !self.held.contains(&name) { return None; }
        let (open, gate) = oneshot::channel();
        self.gates.push(Gate { name, open, line });
        Some(gate)
    }
}

/// El `Backend` de la sesión: el Codex simulado y quien lo sigue teniendo para mandarlo.
impl Backend for FakeCodex {
    fn call(&self, command: &str, args: Value) -> BoxFuture<Written> {
        let line = (command == "agent_write").then(|| parse(args.text("line")).expect("una línea JSON"));
        let mut inner = self.inner();
        inner.calls.push((command.into(), args.clone()));
        let Some(message) = line else {
            let gate = inner.gate(command.into(), None);
            drop(inner);
            let answer = self.command(command, &args);
            return Box::pin(async move { if let Some(gate) = gate { gate.await.unwrap_or(Ok(()))?; } answer });
        };
        let process = args.text("id").to_string();
        inner.writes.push(Write { process: process.clone(), message: message.clone() });
        if inner.refuse.is_some_and(|refuse| refuse(&message)) { return Box::pin(std::future::ready(Err("offline pipe failure".into()))); }
        if let Some(gate) = inner.gate(format!("escribir {}", message.text("method")), Some((process.clone(), message.clone()))) {
            return Box::pin(async move { gate.await.unwrap_or(Ok(())).map(|()| Value::Null) });
        }
        drop(inner);
        self.written(&process, message);
        Box::pin(std::future::ready(Ok(Value::Null)))
    }

    fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> {
        let mut inner = self.inner();
        inner.agents.push((request.text("id").into(), events));
        inner.calls.push(("agent_spawn".into(), request));
        let gate = inner.gate("spawn".into(), None);
        Box::pin(async move { match gate { Some(gate) => gate.await.unwrap_or(Ok(())), None => Ok(()) } })
    }

    fn now(&self) -> u64 { self.inner().now }

    fn uuid(&self) -> String {
        let mut inner = self.inner();
        inner.ids += 1;
        format!("uuid-{}", inner.ids)
    }
}

pub struct Harness { pub session: Arc<CodexSession>, codex: Arc<FakeCodex> }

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
        self.codex.inner().now += ms;
        tokio::time::advance(Duration::from_millis(ms)).await;
        settle().await;
    }

    // --- Lo que hace la persona ---

    pub fn send(&self, message: Outgoing) -> Sent { Sent { task: self.session.clone().send_now(message), result: None } }
    pub fn say(&self, text: &str) -> Sent { self.send(outgoing(text)) }
    /// Manda un mensaje y espera a que salga.
    pub async fn sends(&self, text: &str) -> bool { self.session.clone().send_now(outgoing(text)).await }
    pub async fn edit(&self, item: &str, text: &str) -> Result<(), String> {
        let edited = self.session.clone().edit(item.into(), outgoing(text)).await;
        self.pump().await;
        edited
    }
    pub fn mode(&self, mode: &str) { self.session.clone().set_mode(mode); }
    pub fn stop(&self) { self.session.clone().interrupt(); }
    pub fn reset(&self) { self.session.clone().reset(); }
    pub fn restart(&self) { drop(self.session.clone().start()); }
    pub fn answer(&self, card: &str, allowed: bool, remember: bool) { self.session.clone().answer(card, allowed, remember, None); }
    /// Cada forma de abandonar lo que estaba en marcha.
    pub fn leave(&self, how: &str) {
        match how {
            "stop" => self.stop(),
            "restart" => self.restart(),
            "reset" => self.reset(),
            "exit" => self.exit(Some(1)),
            "close" => self.session.clone().close(),
            _ => panic!("{how}"),
        }
    }

    // --- Lo que hace Codex ---

    pub fn hold(&self, name: &str) { self.codex.inner().held.insert(name.into()); }
    pub fn release(&self, name: &str) { self.codex.inner().held.remove(name); }
    /// Termina lo que se retuvo con ese nombre; con un motivo, falla.
    pub fn finish(&self, name: &str, result: Result<(), &str>) {
        let gates = std::mem::take(&mut self.codex.inner().gates);
        let (finished, waiting): (Vec<_>, Vec<_>) = gates.into_iter().partition(|gate| gate.name == name);
        self.codex.inner().gates = waiting;
        for gate in finished {
            if let (Some((process, line)), Ok(())) = (gate.line, result) { self.codex.written(&process, line); }
            let _ = gate.open.send(result.map_err(Failure::from));
        }
    }
    pub fn respond(&self, request: &Write, result: Value) { self.codex.inner().say(&request.process, json!({ "id": request.message["id"], "result": result })); }
    pub fn reject(&self, request: &Write, reason: &str) {
        self.codex.inner().say(&request.process, json!({ "id": request.message["id"], "error": { "code": -32000, "message": reason } }));
    }
    pub fn line(&self, line: Value) {
        let inner = self.codex.inner();
        if let Some((process, _)) = inner.agents.last() { inner.say(process, line); }
    }
    pub fn exit(&self, code: Option<i32>) {
        let inner = self.codex.inner();
        if let Some((process, _)) = inner.agents.last() { inner.event(process, AgentEvent::Exit(code)); }
    }
    pub async fn complete(&self, turn: &str, status: &str) { self.complete_in(&self.conversation(), turn, status).await }
    pub async fn complete_in(&self, thread: &str, turn: &str, status: &str) {
        self.line(json!({ "method": "turn/completed", "params": { "threadId": thread, "turn": { "id": turn, "status": status, "items": [], "error": null } } }));
        self.pump().await;
    }
    pub fn turn(&self) -> String { self.codex.inner().turn.clone() }
    pub fn conversation(&self) -> String { self.codex.inner().conversation.clone() }
    pub fn set_queue(&self, queue: QueueSnapshot) { self.codex.inner().queue = queue; }

    // --- Lo que pidió el motor ---

    pub fn args_of(&self, command: &str) -> Vec<Value> { self.codex.inner().calls.iter().filter(|(name, _)| name == command).map(|(_, args)| args.clone()).collect() }
    pub fn spawns(&self) -> Vec<Value> { self.args_of("agent_spawn") }
    pub fn writes(&self) -> Vec<Write> { self.codex.inner().writes.clone() }
    pub fn requests(&self, method: &str) -> Vec<Write> { self.writes().into_iter().filter(|write| write.method() == method).collect() }
    pub fn last_request(&self, method: &str) -> Write { self.requests(method).pop().unwrap_or_else(|| panic!("nadie pidió {method}")) }
    /// Lo que contestó el motor a una petición de Codex.
    pub fn replies(&self) -> Vec<Value> { self.writes().into_iter().map(|write| write.message).filter(|message| message.get("method").is_none()).collect() }
    pub fn user_writes(&self) -> Vec<Write> { self.writes().into_iter().filter(|write| matches!(write.method(), "turn/start" | "turn/steer")).collect() }
    pub fn threads(&self) -> Vec<Write> { self.writes().into_iter().filter(opens_thread).collect() }
    /// El modo con el que se conectó el control del equipo al último hilo.
    pub fn bound(&self) -> Option<String> {
        self.threads().pop()?.config("mcp_servers.trex_desktop.args").as_array()?.last()?.as_str().map(str::to_string)
    }
    /// Los modos con los que se preparó el control del equipo.
    pub fn prepared(&self) -> Vec<String> { self.args_of("trex_desktop_mcp_config").iter().map(|args| args.text("mode").to_string()).collect() }
    /// Lo que se le pidió a la cola, además de leerla para enseñarla.
    pub fn queue_calls(&self) -> Vec<String> {
        let inner = self.codex.inner();
        inner.calls.iter().filter_map(|(name, _)| name.strip_prefix("message_queue_")).filter(|name| !matches!(*name, "mcp_config" | "list")).map(str::to_string).collect()
    }

    // --- Lo que se ve ---

    pub fn state(&self) -> ChatState { self.session.state() }
    pub fn pending(&self) -> Vec<String> { self.state().pending_message_ids }
    pub fn turn_id(&self) -> Option<String> { self.state().turn_id }
    pub fn thread_id(&self) -> Option<String> { self.state().session_id }
    pub fn user(&self, text: &str) -> UserItem {
        self.state().items.iter().rev().filter_map(ChatItem::as_user).find(|user| user.text == text).unwrap_or_else(|| panic!("no se ve «{text}»")).clone()
    }
    pub fn card(&self) -> PermissionItem { self.state().items.iter().rev().find_map(ChatItem::as_permission).expect("una tarjeta").clone() }
    pub fn notices(&self) -> Vec<String> { self.state().items.iter().filter_map(|item| match item { ChatItem::Notice(notice) => Some(notice.text.clone()), _ => None }).collect() }
    pub fn told(&self, text: &str) -> bool { self.notices().iter().any(|notice| notice.contains(text)) }
    /// Cómo acabó lo último y de qué mensajes era.
    pub fn last(&self) -> (CompletionStatus, Vec<String>) {
        let last = self.state().last_completion.expect("algo terminado");
        (last.status, last.message_ids)
    }
}
