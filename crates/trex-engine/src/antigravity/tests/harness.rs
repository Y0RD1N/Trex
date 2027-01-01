//! Un servidor ACP simulado que contesta solo, salvo a lo que la prueba le diga que retenga, y un chat que habla con él. Del
//! arnés de `scripts/antigravity-session.test.mjs`.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::sync::mpsc::unbounded_channel;

use crate::antigravity::AntigravitySession;
use crate::backend::AgentEvent;
use crate::chat::{ChatItem, ChatState, CompletionStatus, OutgoingImage, PermissionItem, UserItem};
use crate::json::{parse, Fields};
use crate::launch::fake::{settle, FakeBackend};
use crate::launch::{lock, Launcher};
use crate::queue::{QueueReceipt, QueueSnapshot, QueuedMessage};
use crate::session::{ApplicationIntegrations, ChatSession, Outgoing, SessionOptions};

pub const SESSION: &str = "opaque-session";
pub const CWD: &str = "C:/project";

/// Cómo se comporta el servidor. La prueba puede cambiarlo a medias.
#[derive(Default, Clone)]
pub struct Server {
    /// Métodos que no se contestan.
    pub hold: Vec<&'static str>,
    /// Pide iniciar sesión antes de contestar a esto (`session/new`, `session/prompt`).
    pub login_for: Option<&'static str>,
    pub without_images: bool,
    /// El informe de `/usage`. Con él, el servidor anuncia el comando.
    pub usage: Option<&'static str>,
    /// El comando se anuncia después de abrir la conversación, no antes.
    pub late_commands: bool,
    /// Lo que repite de la persona al recuperar la conversación.
    pub replay: Option<String>,
    /// Al pedirle que pare, termina el turno.
    pub stops: bool,
    /// Los mensajes no se pueden escribir.
    pub broken: bool,
}

pub struct Harness {
    pub session: Arc<AntigravitySession>,
    pub backend: Arc<FakeBackend>,
    pub server: Arc<Mutex<Server>>,
    /// Las líneas que el servidor ya leyó.
    read: AtomicUsize,
}

/// Las tres aplicaciones están instaladas en este equipo; el chat, si la prueba no dice otra cosa, no las usa.
pub fn options() -> SessionOptions {
    let integrations = Some(ApplicationIntegrations { github: false, blender: false, hyperframes: false });
    SessionOptions { session_id: "tab-one".into(), cwd: CWD.into(), command: Some("antigravity-acp".into()), integrations, ..SessionOptions::default() }
}
pub fn message(text: &str) -> Outgoing { Outgoing { text: text.into(), ..Outgoing::default() } }
pub fn image(data: &str) -> OutgoingImage { OutgoingImage { media_type: "image/png".into(), data: data.into() } }
pub fn queued(id: &str, text: &str, images: &[&str]) -> QueuedMessage {
    QueuedMessage { id: id.into(), text: text.into(), images: images.iter().map(|data| image(data)).collect(), previews: images.iter().map(|data| format!("preview-{data}")).collect(), ..QueuedMessage::default() }
}

/// Lo que contesta el servidor a «inicia sesión» y a las opciones de la conversación.
fn models(current: &str) -> Value {
    json!([{ "id": "model", "type": "select", "category": "model", "currentValue": current,
        "options": [{ "value": "account-model", "name": "Account model" }, { "value": "other-model", "name": "Other model" }] }])
}

pub fn open(options: SessionOptions, server: Server) -> Harness { open_with(options, server, None, false) }

pub fn open_with(options: SessionOptions, server: Server, receipt: Option<QueueReceipt>, chrome: bool) -> Harness {
    let (server, waiting) = (Arc::new(Mutex::new(server)), Mutex::new(receipt));
    let behaviour = server.clone();
    let backend = FakeBackend::new(move |command, args| Ok(match command {
        "antigravity_runtime" => json!({ "installed": true, "command": "agy-acp", "flags": [], "env": {} }),
        "integration_dependencies" => json!({ "githubCli": true, "blender": true, "hyperframes": true }),
        "message_queue_mcp_config" => json!({ "mcp_servers.trex_inbox.command": "C:/Trex/trex.exe", "mcp_servers.trex_inbox.args": ["--trex-inbox-mcp", "data", args["queueId"], "--tasks-only"] }),
        "trex_desktop_mcp_config" => json!({ "command": "desktop", "args": ["mcp"] }),
        "trex_apps_mcp_config" => json!({ "command": "apps", "args": ["apps-mcp", "--mode", args["mode"], "--cwd", args["cwd"], "--apps", args["apps"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join(",")] }),
        "images_mcp" => json!({ "command": "C:/Trex/trex.exe", "args": ["--trex-images-mcp", "15555"], "token": "test-only" }),
        "browser_bridge_mcp_stdio" => json!({ "command": "C:/Trex/trex.exe", "args": ["--trex-chrome-mcp", args["session"]], "token": format!("token-{}", args.text("session")), "mode": "full" }),
        "message_queue_list" | "message_queue_read" => json!(QueueSnapshot { receipt: lock(&waiting).clone(), ..QueueSnapshot::default() }),
        "message_queue_ack" => { *lock(&waiting) = None; json!(QueueSnapshot::default()) }
        "agent_write" if lock(&behaviour).broken && args.text("line").contains("session/prompt") => return Err("native pipe failed".into()),
        "agent_spawn" | "agent_write" | "agent_kill" => Value::Null,
        other => return Err(format!("Sin simular: {other}").into()),
    }));
    // Los avisos de arranque y de salida los comparan los casos grabados.
    let (sender, _) = unbounded_channel();
    let launcher = Launcher::new(backend.clone());
    if chrome { launcher.set_chrome_available(true, false); }
    Harness { session: AntigravitySession::new(launcher, options, sender), backend, server, read: AtomicUsize::new(0) }
}

/// Un chat ya conectado.
pub async fn started(options: SessionOptions, server: Server) -> Harness {
    let harness = open(options, server);
    harness.start().await;
    harness
}

impl Harness {
    pub async fn start(&self) {
        drop(self.session.clone().start());
        self.pump().await;
    }

    /// El servidor lee lo que se le escribió y contesta, hasta que nadie tenga más que hacer.
    pub async fn pump(&self) {
        loop {
            settle().await;
            let writes = self.writes();
            let Some(line) = writes.get(self.read.load(Ordering::Relaxed)) else { return };
            self.read.fetch_add(1, Ordering::Relaxed);
            self.answer(line);
        }
    }

    fn answer(&self, line: &Value) {
        let (server, method) = (lock(&self.server).clone(), line.text("method"));
        if server.hold.contains(&method) { return; }
        if server.login_for == Some(method) { return self.refuse(line, -32000, "Authentication required"); }
        let command = line["params"]["prompt"][0]["text"] == "/usage";
        match method {
            "initialize" => self.reply(line, json!({ "protocolVersion": 1, "agentInfo": { "name": "antigravity-acp" }, "authMethods": [{ "id": "oauth-personal", "name": "Google" }],
                "agentCapabilities": { "loadSession": true, "promptCapabilities": { "image": !server.without_images } } })),
            "session/new" | "session/load" => {
                if let (Some(text), "session/load") = (&server.replay, method) { self.update(json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": text } })); }
                let commands = json!({ "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "usage" }] });
                if server.usage.is_some() { self.update(json!({ "sessionUpdate": "usage_update", "used": 0, "size": 1048576 })); }
                if server.usage.is_some() && !server.late_commands { self.update(commands.clone()); }
                self.reply(line, json!({ "sessionId": SESSION, "configOptions": models("account-model"),
                    "modes": { "currentModeId": "ask", "availableModes": [{ "id": "ask", "name": "Ask" }, { "id": "plan", "name": "Plan" }] } }));
                if server.usage.is_some() && server.late_commands { self.update(commands); }
            }
            "authenticate" => {
                lock(&self.server).login_for = None;
                self.reply(line, json!({}));
            }
            "session/set_config_option" => self.reply(line, json!({ "configOptions": models(line["params"].text("value")) })),
            "session/set_mode" => self.reply(line, json!({})),
            "session/prompt" if command => if let Some(report) = server.usage {
                self.says(report);
                self.reply(line, json!({ "stopReason": "end_turn" }));
            },
            "session/cancel" if server.stops => self.reply(self.prompts().last().unwrap(), json!({ "stopReason": "cancelled" })),
            _ => {}
        }
    }

    fn say(&self, line: Value) { self.backend.emit(AgentEvent::Line(line.to_string())); }
    pub fn reply(&self, line: &Value, result: Value) { self.say(json!({ "jsonrpc": "2.0", "id": line["id"], "result": result })); }
    pub fn refuse(&self, line: &Value, code: i64, message: &str) { self.say(json!({ "jsonrpc": "2.0", "id": line["id"], "error": { "code": code, "message": message } })); }
    pub fn update(&self, update: Value) { self.update_of(SESSION, update); }
    pub fn update_of(&self, session: &str, update: Value) { self.say(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": session, "update": update } })); }
    pub fn says(&self, text: &str) { self.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } })); }
    pub fn asks(&self, id: Value, session: &str, call: Value, options: Value) {
        self.say(json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": { "sessionId": session, "toolCall": call, "options": options } }));
    }

    /// Contesta al último mensaje escrito: es como termina un turno.
    pub async fn complete(&self, result: Value) {
        self.reply(self.prompts().last().unwrap(), result);
        self.pump().await;
    }
    pub async fn end(&self) { self.complete(json!({ "stopReason": "end_turn" })).await; }

    pub async fn send(&self, text: &str) -> bool { self.send_all(message(text)).await }
    pub async fn send_all(&self, message: Outgoing) -> bool {
        let sent = self.session.clone().send(message).await;
        self.pump().await;
        sent
    }
    pub async fn deliver(&self) -> bool {
        let sent = self.session.clone().deliver_queued().await;
        self.pump().await;
        sent
    }

    /// Todas las líneas que se le escribieron, y las de un método.
    pub fn writes(&self) -> Vec<Value> { self.backend.args("agent_write").iter().filter_map(|args| parse(args.text("line"))).collect() }
    pub fn asked(&self, method: &str) -> Vec<Value> { self.writes().into_iter().filter(|line| line.text("method") == method).collect() }
    pub fn prompts(&self) -> Vec<Value> { self.asked("session/prompt") }
    /// Lo que se contestó a una petición suya.
    pub fn answer_to(&self, id: Value) -> Option<Value> { self.writes().into_iter().find(|line| line["id"] == id && line.get("result").is_some()).map(|line| line["result"]["outcome"].clone()) }
    /// Los servidores de herramientas de la última conversación.
    pub fn servers(&self) -> Vec<Value> { self.asked("session/new").last().unwrap()["params"]["mcpServers"].as_array().unwrap().clone() }

    pub fn state(&self) -> ChatState { ChatSession::state(&*self.session) }
    pub fn users(&self) -> Vec<UserItem> { self.state().items.iter().filter_map(ChatItem::as_user).cloned().collect() }
    pub fn card(&self) -> PermissionItem { self.state().items.iter().rev().find_map(ChatItem::as_permission).cloned().expect("una tarjeta") }
    pub fn outcome(&self) -> Option<CompletionStatus> { self.state().last_completion.map(|last| last.status) }
    pub fn notices(&self) -> Vec<String> { self.state().items.iter().filter_map(|item| match item { ChatItem::Notice(notice) => Some(notice.text.clone()), _ => None }).collect() }
}
