//! Los chats con un Trex y un asistente de mentira: qué se guarda, qué vuelve tras un reinicio, cuándo se
//! entrega la cola y qué se le contesta al móvil.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::watch;

use super::*;
use crate::chat::{ChatCompletion, ChatItem, ChatState, CompletionStatus, Decision, PermissionItem, ProcessState, QuestionChoice, Tone, TurnItem, UserItem};
use crate::chat::subagents::{NativeStatus, NativeSubagents};
use crate::coordination::PEER_WAKE;
use crate::group::{BeforeSend, GroupSession, Member as Participant, Saved};
use crate::launch::fake::{ready, FakeBackend};
use crate::launch::lock;
use crate::queue::{ChatQueue, QueueDispatch, QueueReceipt, QueueSnapshot, QueuedMessage};
use crate::session::{Delivery, Outgoing};

const CONVERSATION: &str = "11111111-2222-4333-8444-555555555555";

// --- Un asistente que hace lo que diga la prueba ---------------------------------------------------

struct FakeSession {
    options: Mutex<SessionOptions>,
    state: Mutex<ChatState>,
    changes: watch::Sender<u64>,
    queue: Arc<ChatQueue>,
    asked: Mutex<Vec<String>>,
    children: Arc<NativeSubagents>,
    /// Qué pasa con lo que se le manda durante una respuesta.
    steering: Mutex<Delivery>,
}

impl FakeSession {
    fn new(launcher: &Arc<Launcher>, options: SessionOptions) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ChatState::new(options.mode.as_deref(), options.model.as_deref(), options.effort.as_deref(), options.fast)),
            queue: ChatQueue::new(launcher.backend(), options.session_id.clone()),
            options: Mutex::new(options),
            changes: watch::channel(0).0,
            asked: Mutex::default(),
            children: NativeSubagents::new(launcher.backend()),
            steering: Mutex::new(Delivery::Accepted),
        })
    }

    fn set(&self, change: impl FnOnce(&mut ChatState)) {
        change(&mut lock(&self.state));
        self.changes.send_modify(|version| *version += 1);
    }

    fn ask(&self, what: impl Into<String>) { lock(&self.asked).push(what.into()); }
    fn asked(&self) -> Vec<String> { lock(&self.asked).clone() }

    fn begin(&self, text: &str, from_queue: Option<bool>) {
        self.set(|state| {
            let id = format!("u{}", state.items.len());
            state.items.push(ChatItem::User(UserItem { id: id.clone(), text: text.into(), images: 0, previews: Vec::new(), provider_turn_id: None, from_queue, at: None }));
            state.session_id = Some(CONVERSATION.into());
            state.pending_turns = 1;
            state.pending_message_ids = vec![id];
        });
    }

    /// Termina la respuesta en curso.
    fn finish(&self, status: CompletionStatus) {
        self.set(|state| {
            let id = format!("turn{}", state.items.len());
            state.pending_turns = 0;
            state.pending_message_ids.clear();
            state.last_completion = Some(ChatCompletion { id: id.clone(), status, message_ids: Vec::new(), item_ids: Vec::new() });
            match status {
                CompletionStatus::Failed => state.items.push(ChatItem::notice(id, Tone::Error, "Falló")),
                _ => state.items.push(ChatItem::Turn(TurnItem { id, duration_ms: 5_000, diff: None, started_at: None, ended_at: None, usage: None })),
            }
        });
    }

    /// Termina bien la respuesta en curso, con lo que escribió y los archivos que tocó.
    fn complete(&self, text: &str, files: &[&str]) {
        self.set(|state| {
            let mut made = Vec::new();
            for file in files {
                made.push(format!("tool{}", state.items.len()));
                let tool = json!({ "kind": "tool", "id": made.last(), "name": "Edit", "input": { "file_path": file }, "status": "done", "output": null, "patch": null });
                state.items.push(serde_json::from_value(tool).unwrap());
            }
            made.push(format!("text{}", state.items.len()));
            state.items.push(serde_json::from_value(json!({ "kind": "text", "id": made.last(), "messageId": "m", "text": text, "final": true })).unwrap());
            let id = format!("turn{}", state.items.len());
            state.pending_turns = 0;
            state.last_completion = Some(ChatCompletion { id: id.clone(), status: CompletionStatus::Completed, message_ids: std::mem::take(&mut state.pending_message_ids), item_ids: made });
            state.items.push(ChatItem::Turn(TurnItem { id, duration_ms: 5_000, diff: None, started_at: None, ended_at: None, usage: None }));
        });
    }

    fn inspect_running(&self) -> bool { lock(&self.state).pending_turns > 0 }

    fn notices(&self) -> Vec<String> {
        lock(&self.state).items.iter().filter_map(|item| if let ChatItem::Notice(notice) = item { Some(notice.text.clone()) } else { None }).collect()
    }
}

impl ChatSession for FakeSession {
    fn provider(&self) -> Provider { Provider::Claude }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(&lock(&self.state)) }
    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }
    fn subagents(&self) -> Option<Arc<NativeSubagents>> { Some(self.children.clone()) }
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) { change(&mut lock(&self.options)) }
    fn show(self: Arc<Self>) {
        self.ask("show");
        self.set(|state| state.process = ProcessState::Ready);
        drop(self.queue.load());
    }
    fn start(self: Arc<Self>) -> crate::backend::BoxFuture<()> { Box::pin(async {}) }
    fn send(self: Arc<Self>, message: Outgoing) -> crate::backend::BoxFuture<bool> {
        self.ask(format!("send:{}", message.text));
        self.begin(message.display.as_deref().unwrap_or(&message.text), None);
        Box::pin(async { true })
    }
    fn send_now(self: Arc<Self>, message: Outgoing) -> crate::backend::BoxFuture<bool> {
        self.ask(format!("now:{}", message.text));
        Box::pin(async { true })
    }

    fn steer(self: Arc<Self>, message: Outgoing) -> crate::backend::BoxFuture<Delivery> {
        self.ask(format!("steer:{}", message.text));
        let result = *lock(&self.steering);
        Box::pin(async move { result })
    }
    fn edit(self: Arc<Self>, _: String, _: Outgoing) -> crate::backend::BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
    fn deliver_queued(self: Arc<Self>) -> crate::backend::BoxFuture<bool> {
        Box::pin(async move {
            let Some(receipt) = self.queue.read(None).await.unwrap().receipt else { return false };
            let text = receipt.messages.iter().map(|message| message.text.as_str()).collect::<Vec<_>>().join("+");
            self.ask(format!("queue:{text}"));
            self.begin(&text, Some(true));
            self.queue.ack(&receipt.id, || true).await.unwrap();
            true
        })
    }
    fn reset(self: Arc<Self>) {}
    fn refresh_skills(self: Arc<Self>) -> crate::backend::BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
    fn notice(&self, tone: Tone, text: &str) { self.set(|state| { let id = format!("n{}", state.items.len()); state.items.push(ChatItem::notice(id, tone, text)); }) }
    fn interrupt(self: Arc<Self>) { self.ask("interrupt"); self.finish(CompletionStatus::Interrupted); }
    fn answer(self: Arc<Self>, item: &str, allowed: bool, _: bool, _: Option<Vec<QuestionChoice>>) {
        self.ask(format!("answer:{item}:{allowed}"));
        std::thread::sleep(Duration::from_millis(5));
        self.set(|state| for entry in &mut state.items {
            if let ChatItem::Permission(card) = entry { if card.id == item { card.state = if allowed { Decision::Allowed } else { Decision::Denied }; } }
        });
    }
    fn set_mode(self: Arc<Self>, mode: &str) { self.set(|state| state.mode_choice = Some(mode.into())) }
    fn set_model(self: Arc<Self>, model: &str) { self.set(|state| state.model_choice = Some(model.into())) }
    fn set_effort(self: Arc<Self>, _: &str) {}
    fn set_fast(self: Arc<Self>, _: bool) {}
    fn close(self: Arc<Self>) { self.ask("close") }
}

// --- Una sala de dos agentes que solo apunta lo que se le pide --------------------------------------

struct FakeGroup {
    own: Arc<FakeSession>,
    field: &'static str,
    saved: Mutex<Value>,
    members: Mutex<Vec<Participant>>,
    locked: Mutex<Option<String>>,
}

impl FakeGroup {
    fn new(context: GroupContext, field: &'static str, saved: &Value) -> Arc<Self> {
        let member = |id: &str| {
            let session = FakeSession::new(&context.launcher, SessionOptions { session_id: format!("r1-{id}"), ..context.options.clone() });
            Participant { id: id.into(), label: format!("{id} · Claude"), peer: format!("t-r1-{id}"), session }
        };
        Arc::new(Self {
            members: Mutex::new(vec![member("planner"), member("executor")]),
            own: FakeSession::new(&context.launcher, context.options.clone()),
            field,
            saved: Mutex::new(saved.clone()),
            locked: Mutex::default(),
        })
    }

    /// Cambia lo guardado, como hace el grupo cuando avanza.
    fn save(&self, change: impl FnOnce(&mut Value)) { change(&mut lock(&self.saved)); self.own.changes.send_modify(|version| *version += 1); }
}

impl ChatSession for FakeGroup {
    fn provider(&self) -> Provider { Provider::Codex }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { self.own.inspect(look) }
    fn changes(&self) -> watch::Receiver<u64> { self.own.changes() }
    fn queue(&self) -> Arc<ChatQueue> { self.own.queue() }
    fn group(self: Arc<Self>) -> Option<Arc<dyn GroupSession>> { Some(self) }
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) { self.own.configure(change) }
    fn show(self: Arc<Self>) { self.own.clone().show() }
    fn start(self: Arc<Self>) -> crate::backend::BoxFuture<()> { self.own.clone().start() }
    fn send(self: Arc<Self>, message: Outgoing) -> crate::backend::BoxFuture<bool> { self.own.clone().send(message) }
    fn steer(self: Arc<Self>, message: Outgoing) -> crate::backend::BoxFuture<Delivery> { self.own.clone().steer(message) }
    fn edit(self: Arc<Self>, id: String, message: Outgoing) -> crate::backend::BoxFuture<Result<(), String>> { self.own.clone().edit(id, message) }
    fn deliver_queued(self: Arc<Self>) -> crate::backend::BoxFuture<bool> { self.own.clone().deliver_queued() }
    fn reset(self: Arc<Self>) {}
    fn refresh_skills(self: Arc<Self>) -> crate::backend::BoxFuture<Result<(), String>> { self.own.clone().refresh_skills() }
    fn notice(&self, tone: Tone, text: &str) { self.own.notice(tone, text) }
    fn interrupt(self: Arc<Self>) { self.own.clone().interrupt() }
    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) { self.own.clone().answer(item, allowed, remember, choices) }
    fn set_mode(self: Arc<Self>, _: &str) {}
    fn set_model(self: Arc<Self>, _: &str) {}
    fn set_effort(self: Arc<Self>, _: &str) {}
    fn set_fast(self: Arc<Self>, _: bool) {}
    fn close(self: Arc<Self>) { self.own.clone().close() }
}

impl GroupSession for FakeGroup {
    fn members(&self) -> Vec<Participant> { lock(&self.members).clone() }
    fn saved(&self) -> Saved { Saved { field: self.field, value: lock(&self.saved).clone() } }
    fn view(&self) -> Value { json!({ "busy": self.own.inspect_running() }) }
    fn locked(&self) -> Option<String> { lock(&self.locked).clone() }
    fn agent(&self) -> String { "Ejecutor de pruebas".into() }
    fn send_reason(&self, message: &str) -> Option<String> { message.starts_with("planner::").then(|| "Este mensaje pertenece al otro agente.".into()) }
    fn before_send(self: Arc<Self>, message: Outgoing) -> crate::backend::BoxFuture<BeforeSend> {
        self.own.ask(format!("before:{}", message.text));
        let running = self.own.inspect_running();
        Box::pin(async move { match &*message.text { "/plan" => BeforeSend::Blocked("Añade la tarea.".into()), _ if running => BeforeSend::Continue, _ => BeforeSend::Accepted } })
    }
    fn request(self: Arc<Self>, action: Value) -> crate::backend::BoxFuture<Result<Value, String>> { self.own.ask(format!("request:{action}")); Box::pin(async { Ok(json!("hecho")) }) }
    fn rename(&self, title: &str) { self.own.ask(format!("rename:{title}")) }
}

// --- Un Trex con lo que hay en disco ---------------------------------------------------------------

#[derive(Default)]
struct Disk {
    config: Option<Value>,
    backup: Option<Value>,
    queues: HashMap<String, QueueSnapshot>,
    /// Mensajes que otras sesiones del proyecto dejaron a cada chat.
    notes: Vec<Value>,
    receipts: usize,
    /// El diario de lo que se piden los proyectos.
    requests: Vec<Value>,
    /// Los trabajos de `images_jobs`.
    images: Vec<Value>,
    /// Lo que dice Git de la carpeta.
    folder: Value,
}

impl Disk {
    fn answer(&mut self, command: &str, args: &Value) -> Result<Value, Failure> {
        match command {
            "load_config" => self.config.clone().ok_or_else(|| Failure(json!({ "kind": "corrupt", "message": "No se entiende config.json" }))),
            "restore_config_backup" => self.backup.clone().ok_or_else(|| "No hay copia".into()),
            "general_folder" => Ok(json!("/srv/general")),
            "coordination_sync" => {
                let sessions: Vec<Value> = args["sessions"].as_array().unwrap().iter()
                    .map(|peer| json!({ "id": peer["id"], "label": peer["label"], "agent": peer["agent"], "task": peer["task"], "working": peer["working"], "seen": 0 })).collect();
                Ok(json!({ "sessions": sessions, "claims": [], "notes": self.notes }))
            }
            "coordination_ack_notes" => {
                self.notes.retain(|note| !args["ids"].as_array().unwrap().contains(&note["id"]));
                Ok(Value::Null)
            }
            "coordination_claim_reply" => Ok(json!({ "note": self.notes.iter().find(|note| note["id"] == args["id"]), "recentEdits": ["src/menu.ts"] })),
            "coordination_finish_reply" => { if !args["answer"].is_null() { self.notes.retain(|note| note["id"] != args["id"]); } Ok(json!(true)) }
            "git_branch" => Ok(json!("main")),
            "git_turn_state" => Ok(self.folder.clone()),
            "git_turn_committed" => Ok(json!([format!("{}-{}.css", args["before"].as_str().unwrap(), args["after"].as_str().unwrap())])),
            "prepare_handoff" => Ok(json!({ "id": "h1", "createdAt": 1, "sourceLabel": args["sourceLabel"], "sourceProvider": args["sourceProvider"], "sourceSessionId": args["sourceSessionId"],
                "cwd": args["cwd"], "content": format!("{}\n[git {}]", args["content"].as_str().unwrap(), args["git"].as_str().unwrap()), "truncated": false })),
            "load_handoff" if args["id"] == "h1" => Ok(json!({ "id": "h1", "createdAt": 1, "sourceLabel": "Claude Code", "sourceProvider": "claude", "sourceSessionId": "t", "cwd": "/srv/web", "content": "Lo hablado", "truncated": false })),
            "load_handoff" => Err("Ese contexto ya no existe.".into()),
            "images_jobs" => Ok(json!(self.images)),
            "images_decide" => { for job in &mut self.images { if job["id"] == args["id"] { job["status"] = json!(if args["approve"] == true { "queued" } else { "cancelled" }); } } Ok(Value::Null) }
            "project_requests_snapshot" => Ok(json!(self.requests)),
            "project_requests_recover" => Ok(Value::Null),
            "project_requests_delivered" => { for request in &mut self.requests { if args["ids"].as_array().unwrap().contains(&request["id"]) { request["delivered"] = json!(true); } } Ok(Value::Null) }
            "project_request_prepare_project" => Ok(json!(self.config.as_ref().unwrap()["projects"].as_array().unwrap().iter().any(|project| project["id"] == "p9"))),
            "save_config" => { self.config = Some(args["config"].clone()); Ok(Value::Null) }
            _ if command.starts_with("project_request_") => {
                let Some(request) = self.requests.iter_mut().find(|request| request["id"] == args["id"]) else { return Ok(Value::Null) };
                match command {
                    "project_request_claim" => { request["status"] = json!("running"); request["answerSession"] = args["answerSession"].clone(); }
                    "project_request_begin" => request["status"] = json!("running"),
                    "project_request_assign" => request["toSession"] = args["session"].clone(),
                    "project_request_sent" => request["status"] = json!("sent"),
                    "project_request_retry" => { request["status"] = json!("queued"); request["attempts"] = json!(1); }
                    "project_request_finish" => for field in ["status", "report", "conversation"] { request[field] = args[field].clone(); },
                    _ => {}
                }
                Ok(request.clone())
            }
            _ => match command.strip_prefix("message_queue_") {
                Some(operation) => Ok(self.queue(operation, args)),
                None => Ok(Value::Null),
            },
        }
    }

    fn queue(&mut self, operation: &str, args: &Value) -> Value {
        let queue = self.queues.entry(args["queueId"].as_str().unwrap().into()).or_default();
        match operation {
            "enqueue" => queue.messages.push(serde_json::from_value(args["message"].clone()).unwrap()),
            "read" => if queue.receipt.is_none() && !queue.messages.is_empty() {
                self.receipts += 1;
                queue.receipt = Some(QueueReceipt { id: format!("r{}", self.receipts), messages: std::mem::take(&mut queue.messages) });
            },
            "ack" => queue.receipt = None,
            "claim_direct" => {
                let at = queue.messages.iter().position(|message| message.id == args["messageId"]).unwrap();
                let message = queue.messages.remove(at);
                queue.outbox.push(QueueDispatch { id: format!("d-{}", message.id), message, predecessors: Vec::new() });
            }
            "ack_direct" => queue.outbox.retain(|entry| entry.id != args["dispatchId"]),
            _ => {}
        }
        json!(queue)
    }
}

struct World {
    backend: Arc<FakeBackend>,
    disk: Arc<Mutex<Disk>>,
    chats: Arc<Chats>,
    sessions: Arc<Mutex<Vec<Arc<FakeSession>>>>,
    groups: Arc<Mutex<Vec<Arc<FakeGroup>>>>,
    warnings: Vec<String>,
}

fn config(tabs: Value) -> Value {
    json!({
        "version": 1,
        "projects": [{ "id": "p1", "name": "web", "path": "/srv/web" }],
        "settings": { "accent": "#e8834a", "profiles": [{ "id": "claude-default", "name": "Claude Code", "provider": "claude", "command": "claude" }] },
        "ui": { "lastTabs": tabs, "sidebarWidth": 240 },
    })
}

fn saved_tab() -> Value {
    json!({ "id": "t-1-abcd", "projectId": "p1", "kind": "claude", "subtitle": "Revisar la copia", "conversationId": CONVERSATION,
        "launch": { "profileId": "claude-default", "profileName": "Claude Code", "command": "claude", "shell": "default" } })
}

async fn world(disk: Disk) -> World {
    let disk = Arc::new(Mutex::new(disk));
    let saved = disk.clone();
    let backend = FakeBackend::slow(move |command, args| ready(lock(&saved).answer(command, &args)));
    let sessions: Arc<Mutex<Vec<Arc<FakeSession>>>> = Arc::default();
    let opened = sessions.clone();
    let open: OpenSession = Arc::new(move |launcher, _, options, _| {
        let session = FakeSession::new(launcher, options);
        lock(&opened).push(session.clone());
        Some(session)
    });
    let made: Arc<Mutex<Vec<Arc<FakeGroup>>>> = Arc::default();
    let opened = made.clone();
    let groups: OpenGroup = Arc::new(move |context, field, saved| {
        let group = FakeGroup::new(context, field, saved);
        lock(&opened).push(group.clone());
        Some(group)
    });
    let (chats, warnings) = Chats::load(Launcher::new(backend.clone()), CoordinationHub::new(backend.clone()), Assistants { providers: vec![Provider::Claude], session: open, group: groups }).await.unwrap();
    World { backend, disk, chats, sessions, groups: made, warnings }
}

impl World {
    fn session(&self, at: usize) -> Arc<FakeSession> { lock(&self.sessions)[at].clone() }

    fn open(&self) -> (Arc<Chat>, Arc<FakeSession>) {
        let chat = self.chats.open(NewChat { project: "p1".into(), profile: "claude-default".into(), ..NewChat::default() }).unwrap();
        (chat, lock(&self.sessions).last().unwrap().clone())
    }

    /// Lo último que se guardó.
    fn saved(&self) -> Value { self.backend.calls().into_iter().rfind(|(command, _)| command == "save_config").expect("se guardó").1["config"].clone() }

    /// Lo que se contestó al móvil.
    fn answers(&self) -> Vec<Value> { self.backend.calls().into_iter().filter(|(command, _)| command == "remote_command_result").map(|(_, args)| args).collect() }
}

/// Deja pasar el tiempo de la prueba, que no es el del reloj.
async fn wait(ms: u64) { tokio::time::sleep(Duration::from_millis(ms)).await; }

// --- Pruebas ---------------------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_first_message_names_the_chat_and_everything_is_saved_in_batches() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    assert_eq!(chat.tab().title, "Claude Code");
    wait(100).await;
    assert_eq!(chat.send("  Arregla el menú  ", Vec::new()).await, Ok(Sent::Accepted));
    assert_eq!(session.asked(), ["show", "send:Arregla el menú"]);
    assert_eq!(chat.tab().title, "Arregla el menú");
    assert_eq!(lock(&session.options).chat_label.as_deref(), Some("Claude Code · Arregla el menú"), "las otras sesiones lo ven con su nombre");

    // Con cambios seguidos se guarda igualmente, pero no una vez por cambio.
    let before = world.backend.count("save_config");
    for _ in 0..30 { session.set(|state| state.model_choice = Some(format!("m{}", state.items.len()))); wait(100).await; }
    let saves = world.backend.count("save_config") - before;
    assert!((1..=3).contains(&saves), "{saves} guardados en tres segundos");

    let saved = world.saved();
    assert_eq!(saved["settings"]["accent"], "#e8834a", "lo que es de la ventana sigue igual");
    assert_eq!(saved["ui"]["sidebarWidth"], 240);
    assert_eq!(saved["projects"].as_array().unwrap().len(), 1, "General no se guarda como proyecto");
    let tab = &saved["ui"]["lastTabs"][0];
    assert_eq!((&tab["subtitle"], &tab["conversationId"], &tab["working"]), (&json!("Arregla el menú"), &json!(CONVERSATION), &json!(true)));

    session.finish(CompletionStatus::Completed);
    wait(3_000).await;
    assert_eq!(world.saved()["ui"]["lastTabs"][0].get("working"), None);
}

#[tokio::test(start_paused = true)]
async fn chats_come_back_after_a_restart_and_start_when_someone_looks() {
    let world = world(Disk { config: Some(config(json!([saved_tab(), { "projectId": "borrado", "kind": "claude" }, { "projectId": "p1", "kind": "shell" }]))), ..Disk::default() }).await;
    assert_eq!(world.chats.all().iter().map(|chat| chat.id().to_string()).collect::<Vec<_>>(), ["t-1-abcd"]);
    wait(5_000).await;
    let session = world.session(0);
    assert!(session.asked().is_empty(), "nadie lo mira todavía");
    assert_eq!(lock(&session.options).conversation_id.as_deref(), Some(CONVERSATION));
    world.chats.event("remote://watch", json!({ "ids": ["t-1-abcd"] }));
    world.chats.event("remote://watch", json!({ "ids": ["t-1-abcd"] }));
    assert_eq!(session.asked(), ["show"]);
    wait(1_000).await;
    assert!(session.notices().is_empty(), "no trabajaba al cerrarse");
}

#[tokio::test(start_paused = true)]
async fn terminals_share_the_list_with_the_chats_and_nobody_else_sees_them() {
    let shell = json!({ "id": "t-0-term", "projectId": "p1", "kind": "shell", "subtitle": "compilar", "launch": { "shell": "cmd", "command": "claude" }, "workspace": "relativa" });
    let world = world(Disk { config: Some(config(json!([shell, saved_tab()]))), ..Disk::default() }).await;
    let chats = &world.chats;
    let order = || chats.entries().iter().map(|entry| entry.id().to_string()).collect::<Vec<_>>();
    assert_eq!((order(), chats.all().len(), chats.review().0.len()), (vec!["t-0-term".into(), "t-1-abcd".into()], 1, 1));
    let back = chats.terminal("t-0-term").unwrap();
    let launch = back.launch.unwrap();
    assert_eq!((back.subtitle.as_str(), launch.shell.as_str(), launch.command, back.workspace), ("compilar", "cmd", None, None), "un shell limpio, con lo que se podía creer de lo guardado");
    assert!(chats.terminal("t-1-abcd").is_none() && chats.get("t-0-term").is_none());

    assert!(chats.open_terminal("borrado").is_err());
    let id = chats.open_terminal("p1").unwrap();
    assert_eq!(chats.terminal(&id).unwrap().subtitle, "shell 2");
    chats.move_chat(&id, "t-1-abcd", false).unwrap();
    assert_eq!(order(), ["t-0-term", &*id, "t-1-abcd"]);
    chats.rename_terminal(&id, " pruebas ").unwrap();
    assert!(chats.rename_terminal(&id, " ").is_err() && chats.rename_terminal("t-1-abcd", "x").is_err());
    wait(3_000).await;
    let saved = world.saved()["ui"]["lastTabs"].clone();
    assert_eq!((saved[1]["kind"].clone(), saved[1]["subtitle"].clone(), saved[2]["id"].clone()), (json!("shell"), json!("pruebas"), json!("t-1-abcd")));

    chats.close("t-0-term").await.unwrap();
    assert!(chats.review().1.closed.is_empty(), "la ventana no conoce estas terminales");
    chats.remove_project("p1").await.unwrap();
    assert!(order().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_answer_cut_by_a_power_failure_is_told_once_and_never_resumed_alone() {
    let mut tab = saved_tab();
    tab["working"] = json!(true);
    let world = world(Disk { config: Some(config(json!([tab]))), ..Disk::default() }).await;
    let session = world.session(0);
    session.clone().show();
    wait(3_000).await;
    assert_eq!(session.notices().len(), 1);
    assert!(session.notices()[0].contains("quedó a medias"));
    assert_eq!(session.asked(), ["show"], "nadie manda nada por su cuenta");
    assert_eq!(world.saved()["ui"]["lastTabs"][0].get("working"), None, "no se repite en el próximo arranque");
}

#[tokio::test(start_paused = true)]
async fn a_damaged_configuration_never_stops_the_server() {
    let restored = world(Disk { backup: Some(config(json!([saved_tab()]))), ..Disk::default() }).await;
    assert_eq!((restored.chats.all().len(), restored.warnings.len()), (1, 1));
    assert!(restored.warnings[0].contains("la copia del último arranque correcto"));
    let empty = world(Disk::default()).await;
    assert!(empty.chats.all().is_empty() && empty.warnings[0].contains("se empieza sin proyectos"));
    assert_eq!(empty.chats.profiles().len(), 1, "Claude Code sigue disponible");
}

#[tokio::test(start_paused = true)]
async fn what_is_written_while_it_works_waits_and_goes_when_the_answer_ends_well() {
    let mut stored = config(json!([]));
    stored["settings"]["autoDeliverMessages"] = json!(false);
    let world = world(Disk { config: Some(stored), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    chat.send("Uno", Vec::new()).await.unwrap();
    wait(100).await;
    assert_eq!(chat.send("Dos", Vec::new()).await, Ok(Sent::Queued));
    assert_eq!(chat.send("Tres", Vec::new()).await, Ok(Sent::Queued));
    wait(1_000).await;
    assert_eq!(session.asked(), ["show", "send:Uno"]);
    session.finish(CompletionStatus::Completed);
    wait(1_000).await;
    assert_eq!(session.asked()[2..], ["queue:Dos+Tres"], "en un solo turno y en orden");

    // Si la persona lo detiene, lo que esperaba sigue esperando hasta que vuelva a escribir.
    chat.send("Cuatro", Vec::new()).await.unwrap();
    wait(100).await;
    chat.stop();
    wait(1_000).await;
    assert_eq!(session.asked()[3..], ["interrupt"]);
    chat.send("Cinco", Vec::new()).await.unwrap();
    wait(1_000).await;
    assert_eq!(session.asked()[4..], ["queue:Cuatro+Cinco"]);
}

#[tokio::test(start_paused = true)]
async fn with_automatic_delivery_it_enters_the_answer_in_progress() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    chat.send("Uno", Vec::new()).await.unwrap();
    wait(100).await;
    chat.send("Mejor en azul", Vec::new()).await.unwrap();
    wait(1_000).await;
    assert_eq!(session.asked(), ["show", "send:Uno", "steer:Mejor en azul"]);
}

#[tokio::test(start_paused = true)]
async fn the_person_chooses_when_a_message_enters() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    let written = |text: &str, when| Written { text: text.into(), when, ..Written::default() };
    assert_eq!(chat.write(written("/status", When::Usual)).await, Ok(Sent::Accepted));
    assert_eq!(chat.tab().title, "Claude Code", "un comando no da nombre al chat");
    session.finish(CompletionStatus::Completed);
    wait(500).await;
    assert_eq!(chat.write(written("Uno", When::Now)).await, Ok(Sent::Accepted), "sin nada en marcha es un mensaje normal");
    assert_eq!(chat.tab().title, "Uno");
    wait(500).await;
    assert_eq!(chat.write(written("Para luego", When::After)).await, Ok(Sent::Queued));
    wait(500).await;
    assert_eq!(chat.write(written("Para ya", When::Now)).await, Ok(Sent::Accepted));
    assert_eq!(session.asked(), ["show", "send:/status", "send:Uno", "now:Para ya"], "lo de luego espera aunque la entrega sea automática");
    assert!(chat.write(written("  ", When::Usual)).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn a_window_changes_only_the_settings_it_names() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let change = |value: Value| world.chats.change_settings(value.as_object().unwrap().clone());
    change(json!({ "autoDeliverMessages": false, "accent": "#111111" })).unwrap();
    wait(3_000).await;
    let saved = world.saved();
    assert_eq!((&saved["settings"]["autoDeliverMessages"], &saved["settings"]["accent"]), (&json!(false), &json!("#111111")));
    assert_eq!(saved["ui"]["sidebarWidth"], 240);
    assert!(change(json!({ "autoDeliverMessages": "quizá" })).is_err());
    assert_eq!(world.chats.settings().auto_deliver_messages, false);
    world.chats.attend(config(json!([]))).unwrap();
    assert!(change(json!({ "accent": "#222222" })).is_err(), "con una ventana a cargo, los ajustes son los suyos");
}

#[tokio::test(start_paused = true)]
async fn a_message_nobody_confirmed_is_shown_and_does_not_block_the_chat() {
    let world = world(Disk { config: Some(config(json!([saved_tab()]))), ..Disk::default() }).await;
    let message = QueuedMessage { id: "m1".into(), text: "Borra la carpeta".into(), ..QueuedMessage::default() };
    lock(&world.disk).queues.insert("t-1-abcd".into(), QueueSnapshot { outbox: vec![QueueDispatch { id: "d1".into(), message, predecessors: Vec::new() }], ..QueueSnapshot::default() });
    let (chat, session) = (world.chats.get("t-1-abcd").unwrap(), world.session(0));
    session.clone().show();
    wait(500).await;
    let told = || session.notices().iter().filter(|notice| notice.contains("No se pudo confirmar") && notice.contains("Borra la carpeta")).count();
    assert_eq!(told(), 1, "se ve sin tener que escribir otra cosa");
    assert_eq!(chat.send("Sigue", Vec::new()).await, Ok(Sent::Accepted));
    wait(1_000).await;
    assert_eq!((session.asked(), told()), (vec!["show".to_string(), "send:Sigue".into()], 1), "lo dudoso no se repite solo");
}

#[tokio::test(start_paused = true)]
async fn a_message_lost_during_an_answer_is_shown_when_it_ends_and_the_rest_goes_on() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    chat.send("Compila", Vec::new()).await.unwrap();
    *lock(&session.steering) = Delivery::Uncertain;
    assert_eq!(chat.send("Y prueba", Vec::new()).await, Ok(Sent::Queued));
    wait(500).await;
    assert_eq!(session.notices(), [""; 0], "mientras trabaja todavía puede contestar");
    session.finish(CompletionStatus::Completed);
    wait(500).await;
    assert!(session.notices().len() == 1 && session.notices()[0].contains("Y prueba"), "{:?}", session.notices());
    assert_eq!(session.asked().iter().filter(|asked| asked.contains("Y prueba")).count(), 1, "no se manda otra vez");
    assert_eq!(chat.send("Sigue", Vec::new()).await, Ok(Sent::Accepted));
}

#[tokio::test(start_paused = true)]
async fn it_says_when_a_chat_needs_someone_and_when_it_ends() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let mut said = world.chats.announcements();
    let (chat, session) = world.open();
    wait(100).await;
    chat.send("Compila", Vec::new()).await.unwrap();
    wait(100).await;
    let card = PermissionItem { id: "k1".into(), tool_name: "Bash".into(), tool_use_id: None, input: Default::default(), description: String::new(), suggestions: Vec::new(),
        state: Decision::Pending, patch: None, request: None };
    session.set(|state| state.items.push(ChatItem::Permission(card)));
    wait(100).await;
    assert_eq!(world.chats.working(), 1);
    let first = said.try_recv().unwrap();
    assert_eq!((first.notice, first.title.as_str(), first.project.as_str()), (ChatNotice::Attention, "Compila", "web"));
    session.clone().answer("k1", true, false, None);
    session.finish(CompletionStatus::Completed);
    wait(100).await;
    assert_eq!(said.try_recv().unwrap().notice, ChatNotice::Ready);
    assert_eq!(world.chats.working(), 0);
    chat.send("Otra vez", Vec::new()).await.unwrap();
    wait(100).await;
    session.finish(CompletionStatus::Failed);
    wait(100).await;
    assert_eq!(said.try_recv().unwrap().notice, ChatNotice::Error);
    assert!(said.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn when_two_phones_answer_at_once_only_the_first_counts() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    let card = PermissionItem { id: "k1".into(), tool_name: "Bash".into(), tool_use_id: None, input: Default::default(), description: String::new(), suggestions: Vec::new(),
        state: Decision::Pending, patch: None, request: None };
    session.set(|state| state.items.push(ChatItem::Permission(card)));
    let start = std::sync::Barrier::new(2);
    let answers = std::thread::scope(|scope| [true, false].map(|allowed| {
        let (chat, start) = (&chat, &start);
        scope.spawn(move || { start.wait(); chat.answer("k1", allowed, false, None) })
    }).map(|phone| phone.join().unwrap()));
    assert_eq!(answers.iter().filter(|answer| answer.is_ok()).count(), 1, "{answers:?}");
    assert_eq!(session.asked().iter().filter(|asked| asked.starts_with("answer:")).count(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_message_from_another_session_wakes_a_free_chat() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    lock(&world.disk).notes.push(json!({ "id": "n1", "to": chat.id(), "from": "t-otra", "fromLabel": "Codex · API", "kind": "message", "path": null, "text": "Ya terminé la API", "at": 1 }));
    wait(6_000).await;
    let asked = session.asked();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[1].contains("Ya terminé la API") && asked[1].ends_with(PEER_WAKE));
    assert!(lock(&world.disk).notes.is_empty(), "ya la leyó");
    session.finish(CompletionStatus::Completed);
    wait(20_000).await;
    assert_eq!(session.asked().len(), 2, "no se repite");
}

#[tokio::test(start_paused = true)]
async fn a_phone_opens_a_chat_writes_answers_and_closes_it() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    world.chats.event("remote://active", json!({ "active": true }));
    world.chats.event("remote://request", json!({ "command": 1, "device": "d1", "action": { "kind": "open", "project": "p1", "profile": "claude-default", "text": "Hola", "mode": "acceptEdits" } }));
    wait(1_000).await;
    let opened = world.answers().remove(0);
    assert_eq!((&opened["command"], &opened["ok"], &opened["data"]["warning"]), (&json!(1), &json!(true), &Value::Null), "{opened}");
    let id = opened["data"]["session"].as_str().unwrap().to_string();
    let session = world.session(0);
    assert_eq!(session.asked(), ["show", "send:Hola"]);
    assert_eq!(lock(&session.options).mode.as_deref(), Some("acceptEdits"));

    let published = |command: &str| world.backend.calls().into_iter().rfind(|(name, _)| name == command).map(|(_, args)| args);
    assert_eq!(published("remote_publish").unwrap()["sessions"][0]["title"], "Hola");
    let catalog = published("remote_publish_catalog").unwrap()["catalog"].clone();
    assert_eq!(catalog["projects"].as_array().unwrap().iter().map(|project| project["name"].clone()).collect::<Vec<_>>(), ["General", "web"]);
    assert_eq!(catalog["profiles"][0]["isDefault"], true);
    assert!(published("remote_publish_detail").is_none(), "nadie lo mira");
    world.chats.event("remote://watch", json!({ "ids": [id] }));
    wait(1_000).await;
    assert_eq!(published("remote_publish_detail").unwrap()["id"], json!(id));

    world.chats.event("remote://command", json!({ "command": 2, "device": "d1", "session": id, "action": { "kind": "answer", "item": "no-existe", "allowed": true } }));
    world.chats.event("remote://command", json!({ "command": 3, "device": "d1", "session": id, "action": { "kind": "interrupt" } }));
    wait(1_000).await;
    world.chats.event("remote://request", json!({ "command": 4, "device": "d1", "action": { "kind": "close", "session": id } }));
    world.chats.event("remote://request", json!({ "command": 5, "device": "d1", "action": { "kind": "open", "project": "p1", "profile": "claude-default", "mode": "inventado" } }));
    wait(1_000).await;
    let answers: Vec<(u64, bool)> = world.answers().iter().map(|answer| (answer["command"].as_u64().unwrap(), answer["ok"].as_bool().unwrap())).collect();
    assert_eq!(answers, [(1, true), (2, false), (3, true), (4, true), (5, false)]);
    assert!(world.chats.all().is_empty());
    assert_eq!(session.asked().last().unwrap(), "close");
    assert_eq!(world.backend.count("browser_bridge_end_session"), 1);
}

/// Con Trex cerrado nadie ve la tarjeta de la ventana: la imagen se autoriza desde el móvil, como cualquier permiso.
#[tokio::test(start_paused = true)]
async fn an_image_that_needs_permission_is_answered_from_the_phone() {
    let world = world(Disk { config: Some(config(json!([saved_tab()]))), ..Disk::default() }).await;
    let mut told = world.chats.announcements();
    let session = world.session(0);
    session.clone().show();
    world.chats.event("remote://active", json!({ "active": true }));
    world.chats.event("remote://watch", json!({ "ids": ["t-1-abcd"] }));
    lock(&world.disk).images = vec![json!({ "id": "j1", "prompt": "Un gato", "count": 1, "status": "approval" })];
    world.chats.event("images-changed", json!("t-1-abcd"));
    wait(1_000).await;
    let last = |command: &str| world.backend.calls().into_iter().rfind(|(name, _)| name == command).map(|(_, args)| args).unwrap();
    let shown = last("remote_publish")["sessions"][0].clone();
    assert_eq!((&shown["status"], &shown["need"]["item"], &shown["need"]["kind"]), (&json!("needs"), &json!("image:j1"), &json!("permission")), "{shown}");
    let pending = last("remote_publish_detail")["detail"]["pending"].clone();
    assert_eq!((&pending["item"], &pending["target"]), (&json!("image:j1"), &json!("Codex · crear una imagen")), "{pending}");
    assert_eq!(told.try_recv().unwrap().notice, ChatNotice::Attention);

    let answer = |command: u64| world.chats.event("remote://command", json!({ "command": command, "device": "d1", "session": "t-1-abcd", "action": { "kind": "answer", "item": "image:j1", "allowed": true } }));
    answer(1);
    wait(50).await;
    world.chats.event("images-changed", json!("t-1-abcd"));
    wait(1_000).await;
    answer(2);
    wait(50).await;
    assert_eq!(world.backend.args("images_decide"), [json!({ "session": "t-1-abcd", "id": "j1", "approve": true })]);
    let answers: Vec<_> = world.answers().iter().map(|answer| answer["ok"].clone()).collect();
    assert_eq!(answers, [true, false], "la segunda vez ya estaba contestada");
    assert_eq!(last("remote_publish_detail")["detail"]["pending"], Value::Null);
    assert!(!session.asked().iter().any(|asked| asked.starts_with("answer")), "no es una petición del asistente");
}

#[tokio::test(start_paused = true)]
async fn a_conversation_is_never_open_twice() {
    let world = world(Disk { config: Some(config(json!([saved_tab()]))), ..Disk::default() }).await;
    let again = NewChat { project: "p1".into(), profile: "claude-default".into(), conversation: Some((CONVERSATION.into(), "Revisar".into())), ..NewChat::default() };
    assert_eq!(world.chats.open(again).unwrap().id(), "t-1-abcd");
    let (second, _) = world.open();
    assert_eq!(second.tab().title, "Claude Code 2");
    assert_eq!(world.chats.all().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn projects_are_added_once_and_a_working_one_is_not_removed() {
    let folder = std::env::temp_dir().join(format!("trex-chats-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("api")).unwrap();
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let path = folder.join("api").to_string_lossy().into_owned();
    let project = world.chats.add_project(&path, None).unwrap();
    assert_eq!(project.name, "api");
    assert_eq!(world.chats.add_project(&format!("{path}{}", std::path::MAIN_SEPARATOR), Some("otra")).unwrap().id, project.id, "la misma carpeta");
    assert!(world.chats.add_project(&folder.join("no-existe").to_string_lossy(), None).is_err());
    assert!(world.chats.remove_project(GENERAL_ID).await.is_err());

    let (chat, session) = world.open();
    wait(100).await;
    chat.send("Trabaja", Vec::new()).await.unwrap();
    assert!(world.chats.remove_project("p1").await.unwrap_err().contains("trabajando"));
    session.finish(CompletionStatus::Completed);
    world.chats.remove_project("p1").await.unwrap();
    assert!(world.chats.all().is_empty() && world.chats.project("p1").is_none());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[tokio::test(start_paused = true)]
async fn projects_and_chats_are_ordered_among_their_own() {
    let mut saved = config(json!([]));
    saved["projects"] = json!(["p1", "p2", "p3", "p4"].map(|id| json!({ "id": id, "name": id, "path": format!("C:/{id}"), "createdAt": 1, "favorite": id == "p2" })));
    let world = world(Disk { config: Some(saved), ..Disk::default() }).await;
    let order = || world.chats.projects().into_iter().filter(|project| !is_general(&project.id)).map(|project| project.id).collect::<Vec<_>>();
    world.chats.move_project("p4", "p1", false).unwrap();
    assert_eq!(order(), ["p4", "p2", "p1", "p3"], "el favorito no se mueve de su sitio");
    world.chats.move_project("p4", "p3", true).unwrap();
    assert_eq!(order(), ["p1", "p2", "p3", "p4"]);
    assert!(world.chats.move_project("p1", "p2", true).is_err() && world.chats.move_project("p1", "nadie", true).is_err());

    world.chats.rename_project("p1", "  Tienda  ").unwrap();
    assert_eq!(world.chats.project("p1").unwrap().name, "Tienda");
    assert!(world.chats.rename_project("p1", " ").is_err() && world.chats.rename_project(GENERAL_ID, "Otro").is_err());

    let chats = [world.open().0, world.open().0, world.open().0].map(|chat| chat.id().to_string());
    world.chats.move_chat(&chats[2], &chats[0], false).unwrap();
    assert_eq!(world.chats.all().iter().map(|chat| chat.id().to_string()).collect::<Vec<_>>(), [2, 0, 1].map(|at: usize| chats[at].clone()));
}

#[tokio::test(start_paused = true)]
async fn the_list_tells_which_subagents_a_chat_has_but_not_what_they_write() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    assert!(chat.branches().is_empty());
    let mut changes = world.chats.changes();
    session.children.bind(CONVERSATION);
    let says = |event: Value| session.children.claude(event.as_object().unwrap(), false);
    says(json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "call", "name": "Task", "input": { "description": "Revisar el riego", "prompt": "Mira si riega." } }] } }));
    wait(200).await;
    let rows = || chat.branches().into_iter().map(|branch| (branch.title, branch.status, branch.team)).collect::<Vec<_>>();
    assert_eq!(rows(), [("Revisar el riego".to_string(), NativeStatus::Starting, false)]);
    assert!(changes.has_changed().unwrap(), "la lista se entera");

    says(json!({ "type": "assistant", "parent_tool_use_id": "call", "message": { "id": "m2", "content": [{ "type": "text", "text": "Empiezo." }] } }));
    wait(200).await;
    assert_eq!(rows()[0].1, NativeStatus::Running);
    changes.mark_unchanged();
    says(json!({ "type": "assistant", "parent_tool_use_id": "call", "message": { "id": "m3", "content": [{ "type": "text", "text": "Sigo." }] } }));
    wait(200).await;
    assert!(!changes.has_changed().unwrap(), "lo que escribe solo lo ve quien lo mira");
    says(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "call", "content": "Riega bien." }] }, "toolUseResult": { "status": "completed" } }));
    wait(200).await;
    assert_eq!((rows()[0].1, changes.has_changed().unwrap()), (NativeStatus::Completed, true));
}

// --- Con la ventana de Trex ------------------------------------------------------------------------

/// Lo que ve quien aplica los cambios uno a uno, como hace `src/engine.ts`.
fn apply(seen: &mut Value, patch: &Value) {
    if let Some(gone) = patch["gone"].as_array() { for name in gone { seen["state"].as_object_mut().unwrap().remove(name.as_str().unwrap()); } }
    if let Some(state) = patch["state"].as_object() { for (name, value) in state { seen["state"][name] = value.clone(); } }
    if patch["items"].is_object() {
        let mut items = seen["state"]["items"].as_array().cloned().unwrap_or_default();
        items.resize(patch["items"]["length"].as_u64().unwrap() as usize, Value::Null);
        for entry in patch["items"]["set"].as_array().into_iter().flatten() { items[entry[0].as_u64().unwrap() as usize] = entry[1].clone(); }
        for entry in patch["items"]["grow"].as_array().into_iter().flatten() {
            let item = &mut items[entry[0].as_u64().unwrap() as usize];
            item["text"] = json!(format!("{}{}", item["text"].as_str().unwrap(), entry[1].as_str().unwrap()));
        }
        seen["state"]["items"] = json!(items);
    }
    for name in ["queue", "terminals", "autoCompactAt"] { if let Some(value) = patch.get(name) { seen[name] = value.clone(); } }
}

#[tokio::test(start_paused = true)]
async fn whoever_follows_a_chat_sees_the_same_as_the_chat() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    let mut mirror = Mirror::new(chat.clone());
    let mut seen = json!({ "state": { "items": [] } });
    let first = mirror.next().unwrap();
    assert_eq!((&first["seen"], &first["state"]["process"]), (&json!(1), &json!("ready")));
    assert!(first["queue"]["ready"].is_boolean() && first.get("items").is_none(), "{first}");
    apply(&mut seen, &first);
    assert_eq!(mirror.next(), None, "sin cambios no hay nada que contar");

    let mut patches = vec![first];
    let mut look = |mirror: &mut Mirror| { let patch = mirror.next().unwrap(); apply(&mut seen, &patch); patches.push(patch.clone()); assert_eq!(seen["state"], json!(session.state())); patch };
    chat.act(None, ChatAction::Send { message: Outgoing { text: "Hola".into(), ..Outgoing::default() } }).await.unwrap();
    assert_eq!(look(&mut mirror)["state"]["pendingTurns"], 1);
    let answer = |text: &str, done: bool| ChatItem::Text(crate::chat::TextItem { id: "a".into(), message_id: "m".into(), text: text.into(), done });
    session.set(|state| state.items.push(answer("Bue", false)));
    look(&mut mirror);
    session.set(|state| state.items[1] = answer("Buenas", false));
    assert_eq!(look(&mut mirror), json!({ "items": { "length": 2, "grow": [[1, "nas"]] }, "seen": 4 }), "solo viaja lo nuevo");
    session.set(|state| { state.items[1] = answer("Buenas", true); state.turn_usage_base = Some(Default::default()); });
    look(&mut mirror);
    session.set(|state| state.turn_usage_base = None);
    assert_eq!(look(&mut mirror)["gone"], json!(["turnUsageBase"]));
    session.finish(CompletionStatus::Completed);
    look(&mut mirror);
    chat.act(None, serde_json::from_value(json!({ "do": "enqueue", "message": { "id": "q1", "text": "Luego", "images": [], "previews": [], "createdAt": 5 } })).unwrap()).await.unwrap();
    assert_eq!(look(&mut mirror)["queue"]["snapshot"]["messages"][0]["text"], "Luego");
    session.set(|state| state.items.truncate(1));
    look(&mut mirror);

    // La ventana lee estos mismos envíos en `src/engine.test.ts`.
    let story = serde_json::to_string_pretty(&json!({ "patches": patches, "state": session.state(), "queue": seen["queue"] })).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference/mirror.json");
    if std::env::var_os("TREX_UPDATE_REFERENCE").is_some() { std::fs::write(path, &story).unwrap(); }
    assert!(std::fs::read_to_string(path).unwrap_or_default().replace('\r', "") == story, "{path} ya no es lo que se manda: si el cambio es a propósito, repite con TREX_UPDATE_REFERENCE=1");
}

fn room_tab(phase: &str) -> Value {
    let mut tab = saved_tab();
    tab["agentRoom"] = json!({ "id": "r1", "phase": phase, "order": ["planner::a"] });
    tab
}

/// Lo que cambia la consola no lo cuenta el asistente: sale de comparar la carpeta de antes con la de después.
#[tokio::test(start_paused = true)]
async fn what_git_saw_change_in_each_answer_is_told() {
    let folder = |head: &str, files: Value| json!({ "head": head, "files": files });
    let world = world(Disk { config: Some(config(json!([]))), folder: folder("a", json!({ "viejo.txt": "M1", "igual.txt": "M1" })), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    let mut mirror = Mirror::new(chat.clone());
    mirror.next();
    let round = async |after: Option<Value>, status: CompletionStatus| {
        session.begin("Genera los estilos", None);
        wait(200).await;
        if let Some(after) = after { lock(&world.disk).folder = after; }
        session.finish(status);
        wait(200).await;
    };

    round(Some(folder("a", json!({ "igual.txt": "M1", "nuevo.txt": "??" }))), CompletionStatus::Completed).await;
    let told = mirror.next().unwrap();
    assert_eq!(told["observed"], json!({ "turn1": ["nuevo.txt", "viejo.txt"] }));
    // Lo que se confirmó por el camino también cuenta, y solo viaja la respuesta nueva.
    round(Some(folder("b", json!({ "igual.txt": "M1", "nuevo.txt": "??" }))), CompletionStatus::Completed).await;
    assert_eq!(mirror.next().unwrap()["observed"], json!({ "turn3": ["a-b.css"] }));
    // Sin cambios, sin repositorio o si no terminó bien, no se dice nada.
    round(None, CompletionStatus::Completed).await;
    round(Some(folder("b", json!({}))), CompletionStatus::Interrupted).await;
    round(Some(Value::Null), CompletionStatus::Completed).await;
    assert!(mirror.next().unwrap().get("observed").is_none() && chat.observed().len() == 2);
    assert_eq!(Mirror::new(chat.clone()).next().unwrap()["observed"].as_object().unwrap().len(), 2, "quien llega después lo ve entero");
}

#[tokio::test(start_paused = true)]
async fn whoever_follows_a_room_sees_what_it_saves_and_each_of_its_agents() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    world.chats.attend(config(json!([]))).unwrap();
    let chat = world.chats.open_tab(&serde_json::from_value(room_tab("idle")).unwrap(), None, None).unwrap();
    let group = lock(&world.groups)[0].clone();
    assert!(!lock(&group.own.options).project_requests, "a un grupo no se le encargan cosas de otros proyectos");
    let mut mirror = Mirror::new(chat.clone());
    let first = mirror.next().unwrap();
    assert_eq!(first["group"], json!({ "field": "agentRoom", "saved": { "set": { "id": "r1", "phase": "idle", "order": ["planner::a"] } }, "view": { "set": { "busy": false } } }));
    assert_eq!(first["members"]["order"], json!(["planner", "executor"]));
    let planner = &first["members"]["set"][0];
    assert_eq!((&planner["id"], &planner["fresh"], &planner["label"], &planner["provider"]), (&json!("planner"), &json!(true), &json!("planner · Claude"), &json!("claude")));
    assert!(planner["state"].get("items").is_none() && planner["queue"].is_object());
    assert_eq!(mirror.next(), None);

    // Lo de un agente llega aunque el chat no cambie, y solo lo suyo.
    let mut patches = vec![first];
    let executor = lock(&group.members)[1].session.clone();
    let mut changes = mirror.changes();
    executor.clone().set_model("opus");
    tokio::time::timeout(Duration::from_secs(1), Mirror::changed(&mut changes)).await.expect("también se espera a los agentes");
    patches.push(mirror.next().unwrap());
    assert_eq!(patches[1], json!({ "seen": 2, "members": { "order": ["planner", "executor"], "set": [{ "id": "executor", "state": { "modelChoice": "opus" } }] } }));
    group.save(|saved| { saved["phase"] = json!("planning"); saved["order"].as_array_mut().unwrap().push(json!("planner::b")); });
    patches.push(mirror.next().unwrap());
    assert_eq!(patches[2], json!({ "seen": 3, "group": { "field": "agentRoom", "saved": { "set": { "phase": "planning" }, "more": { "order": ["planner::b"] } } } }));
    // El planificador se vuelve a arrancar: es otra conversación.
    let again = FakeSession::new(world.chats.launcher(), SessionOptions::default());
    lock(&group.members)[0].session = again.clone();
    group.own.set(|_| ());
    patches.push(mirror.next().unwrap());
    assert_eq!(patches[3]["members"]["set"].as_array().unwrap().iter().map(|member| (&member["id"], &member["fresh"])).collect::<Vec<_>>(), [(&json!("planner"), &json!(true))]);
    let mut changes = mirror.changes();
    again.set(|state| state.pending_turns = 1);
    tokio::time::timeout(Duration::from_secs(1), Mirror::changed(&mut changes)).await.expect("se vigila al nuevo");
    patches.push(mirror.next().unwrap());

    // Una sala toma el nombre de su primera tarea, y la ventana tiene que enterarse.
    let mut changes = mirror.changes();
    chat.act(None, ChatAction::Title { value: "Haz un menú".into() }).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), Mirror::changed(&mut changes)).await.expect("también se espera al nombre");
    patches.push(mirror.next().unwrap());
    assert_eq!(patches.last().unwrap(), &json!({ "seen": 6, "title": "Haz un menú" }));

    let members: Vec<Value> = lock(&group.members).iter().map(|member| json!({ "id": member.id, "label": member.label, "state": member.session.state() })).collect();
    let story = serde_json::to_string_pretty(&json!({ "patches": patches, "saved": *lock(&group.saved), "members": members })).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference/mirror-group.json");
    if std::env::var_os("TREX_UPDATE_REFERENCE").is_some() { std::fs::write(path, &story).unwrap(); }
    assert!(std::fs::read_to_string(path).unwrap_or_default().replace('\r', "") == story, "{path} ya no es lo que se manda: si el cambio es a propósito, repite con TREX_UPDATE_REFERENCE=1");
}

#[tokio::test(start_paused = true)]
async fn a_message_for_a_room_goes_first_through_the_room() {
    let world = world(Disk { config: Some(config(json!([room_tab("idle")]))), ..Disk::default() }).await;
    let chat = world.chats.get("t-1-abcd").unwrap();
    let group = lock(&world.groups)[0].clone();
    chat.session().clone().show();
    wait(100).await;
    assert_eq!(chat.send("/plan", Vec::new()).await, Err("Añade la tarea.".into()));
    assert_eq!(chat.send("Haz un menú", Vec::new()).await, Ok(Sent::Accepted));
    assert_eq!(group.own.asked(), ["show", "before:/plan", "before:Haz un menú"], "la sala se ocupa: no se manda dos veces");
    group.own.begin("Haz un menú", None);
    assert_eq!(chat.send("Y un pie", Vec::new()).await, Ok(Sent::Queued));
    wait(500).await;
    assert!(!group.own.asked().iter().any(|asked| asked.starts_with("steer")), "un grupo reparte él sus mensajes");
    *lock(&group.locked) = Some("Un flujo de trabajo controla esta sesión ahora mismo.".into());
    assert!(chat.send("Otra", Vec::new()).await.unwrap_err().starts_with("Un flujo"));
    assert_eq!(chat.detail().locked.as_deref(), Some("Un flujo de trabajo controla esta sesión ahora mismo."));
    assert_eq!((chat.summary().provider, chat.summary().agent.as_str()), (Provider::Codex, "Ejecutor de pruebas"));

    // Lo que se le pide a uno de sus agentes va a ese agente.
    chat.act(Some("executor"), ChatAction::Model { value: "opus".into() }).await.unwrap();
    assert_eq!(lock(&group.members)[1].session.state().model_choice.as_deref(), Some("opus"));
    assert!(chat.act(Some("nadie"), ChatAction::Interrupt).await.is_err());
    assert_eq!(chat.act(None, ChatAction::Request { action: json!({ "do": "resume" }) }).await.unwrap(), "hecho");
    chat.act(None, ChatAction::Title { value: "Menú".into() }).await.unwrap();
    assert_eq!(group.own.asked().last().unwrap(), "rename:Menú");
}

#[tokio::test(start_paused = true)]
async fn a_waiting_message_jumps_ahead_only_when_the_room_allows_it() {
    let world = world(Disk { config: Some(config(json!([room_tab("idle")]))), ..Disk::default() }).await;
    let chat = world.chats.get("t-1-abcd").unwrap();
    let group = lock(&world.groups)[0].clone();
    chat.session().clone().show();
    wait(100).await;
    group.own.begin("Haz un menú", None);
    for id in ["planner::a", "executor::b"] {
        let message = serde_json::from_value(json!({ "id": id, "text": id, "images": [], "previews": [], "createdAt": 1 })).unwrap();
        chat.act(None, ChatAction::Enqueue { message }).await.unwrap();
    }
    assert_eq!(chat.act(None, ChatAction::DeliverNow { id: "planner::a".into() }).await, Err("Este mensaje pertenece al otro agente.".into()));
    chat.act(None, ChatAction::DeliverNow { id: "executor::b".into() }).await.unwrap();
    assert_eq!(chat.session().queue().snapshot().messages.iter().map(|message| message.id.as_str()).collect::<Vec<_>>(), ["planner::a"]);
}

#[tokio::test(start_paused = true)]
async fn what_a_room_saves_comes_back_and_its_agents_are_in_the_registry() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    world.chats.attend(config(json!([]))).unwrap();
    let chat = world.chats.open_tab(&serde_json::from_value(room_tab("idle")).unwrap(), None, None).unwrap();
    let group = lock(&world.groups)[0].clone();
    for member in lock(&group.members).clone() { member.session.show(); }
    chat.session().clone().show();
    group.save(|saved| saved["phase"] = json!("planning"));
    wait(3_000).await;
    let present: Vec<String> = world.backend.calls().into_iter().filter(|(command, _)| command == "coordination_sync").flat_map(|(_, args)| args["sessions"].as_array().cloned().unwrap_or_default()).filter_map(|session| session["id"].as_str().map(String::from)).collect();
    assert!(present.contains(&"t-r1-planner".to_string()) && present.contains(&"t-r1-executor".to_string()), "{present:?}");
    assert!(!present.contains(&"t-1-abcd".to_string()), "el chat no es una sesión más: lo son sus agentes");
    let saved = world.saved()["ui"]["lastTabs"][0].clone();
    assert_eq!((&saved["agentRoom"]["phase"], &saved["conversationId"]), (&json!("planning"), &json!(CONVERSATION)));

    // A medias no se le corta aunque ahora mismo nadie trabaje; en reposo, sí.
    world.chats.release();
    wait(100).await;
    assert!(!group.own.asked().contains(&"close".to_string()));
    world.chats.attend(config(json!([]))).unwrap();
    group.save(|saved| saved["phase"] = json!("completed"));
    wait(200).await;
    world.chats.release();
    assert!(group.own.asked().contains(&"close".to_string()));
    assert_eq!(lock(&world.groups).len(), 2, "vuelve a arrancar cuando alguien lo mire");
}

#[tokio::test(start_paused = true)]
async fn a_chat_that_becomes_a_room_keeps_its_place() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    world.chats.attend(config(json!([]))).unwrap();
    let before = world.chats.open_tab(&serde_json::from_value(saved_tab()).unwrap(), None, None).unwrap();
    let room: crate::config::PersistedTab = serde_json::from_value(room_tab("idle")).unwrap();
    let after = world.chats.open_tab(&room, None, None).unwrap();
    assert!(!Arc::ptr_eq(&before, &after) && after.group().is_some());
    assert_eq!((world.session(0).asked().last().map(String::as_str), world.chats.all().len()), (Some("close"), 1));
    assert!(Arc::ptr_eq(&after, &world.chats.open_tab(&room, None, None).unwrap()), "la misma sala no se vuelve a abrir");
}

#[tokio::test(start_paused = true)]
async fn with_a_window_in_charge_nothing_is_delivered_twice_and_without_it_the_work_goes_on() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    world.chats.attend(config(json!([]))).unwrap();
    let saved: crate::config::PersistedTab = serde_json::from_value(saved_tab()).unwrap();
    let chat = world.chats.open_tab(&saved, None, None).unwrap();
    assert!(Arc::ptr_eq(&chat, &world.chats.open_tab(&saved, None, None).unwrap()), "la segunda vez es el mismo");
    let session = world.session(0);
    assert!(session.asked().is_empty(), "abrirlo no lo arranca");
    assert!(lock(&session.options).project_requests);
    chat.act(None, ChatAction::Show).await.unwrap();
    wait(6_000).await;
    assert_eq!(world.backend.count("coordination_sync"), 0, "en el registro la mantiene la ventana");

    let enqueue = |id: &str| serde_json::from_value::<ChatAction>(json!({ "do": "enqueue", "message": { "id": id, "text": id, "images": [], "previews": [], "createdAt": 1 } })).unwrap();
    session.begin("Compila", None);
    chat.act(None, enqueue("uno")).await.unwrap();
    wait(200).await;
    session.finish(CompletionStatus::Completed);
    wait(1_000).await;
    assert_eq!(session.asked(), ["show"], "la cola la entrega la ventana");
    chat.act(None, ChatAction::DeliverQueued).await.unwrap();
    assert_eq!(session.asked(), ["show", "queue:uno"]);

    // Uno de los que esperan, sin esperar más.
    chat.act(None, enqueue("ya")).await.unwrap();
    chat.act(None, ChatAction::DeliverNow { id: "ya".into() }).await.unwrap();
    assert_eq!(session.asked().last().unwrap(), "now:ya");
    assert!(session.queue.inspect(|snapshot| snapshot.messages.is_empty() && snapshot.outbox.is_empty()));
    assert!(chat.act(None, ChatAction::DeliverNow { id: "ya".into() }).await.unwrap_err().contains("ya no está en la cola"));
    lock(&session.asked).pop();

    // Se cierra a mitad de una respuesta, con algo en la cola.
    chat.act(None, enqueue("dos")).await.unwrap();
    wait(200).await;
    world.chats.release();
    wait(1_000).await;
    assert_eq!(session.asked().len(), 2, "trabaja: no se le corta");
    session.finish(CompletionStatus::Completed);
    wait(6_000).await;
    assert_eq!(session.asked()[2..], ["queue:dos"]);
    assert!(world.backend.count("coordination_sync") > 0, "ahora lo mantiene el servidor");

    // La ventana vuelve: el chat sigue siendo el mismo y sus reservas no se sueltan.
    world.chats.attend(config(json!([]))).unwrap();
    wait(200).await;
    assert!(Arc::ptr_eq(&chat, &world.chats.open_tab(&saved, None, None).unwrap()));
    assert_eq!(world.backend.count("coordination_leave"), 0);
}

#[tokio::test(start_paused = true)]
async fn when_the_window_closes_what_rests_lets_go_of_its_assistant() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    world.chats.attend(config(json!([]))).unwrap();
    let mut tabs = ["t-1-uno", "t-1-dos", "t-1-tres"].map(|id| { let mut tab = saved_tab(); tab["id"] = json!(id); tab["conversationId"] = Value::Null; serde_json::from_value::<crate::config::PersistedTab>(tab).unwrap() });
    tabs[0].rest.insert("handoff".into(), json!({ "id": "h1" }));
    for tab in &tabs { world.chats.open_tab(tab, None, None).unwrap(); }
    let (idle, working, never) = (world.session(0), world.session(1), world.session(2));
    idle.clone().show();
    working.clone().show();
    working.begin("Compila", None);
    wait(200).await;
    world.chats.release();
    assert_eq!((idle.asked().last().unwrap().as_str(), working.asked().len(), never.asked().len()), ("close", 1, 0));
    assert_eq!(world.chats.all().iter().map(|chat| chat.id().to_string()).collect::<Vec<_>>(), ["t-1-uno", "t-1-dos", "t-1-tres"], "en su sitio");
    assert_eq!(world.chats.get("t-1-uno").unwrap().tab().rest["handoff"]["id"], "h1");
    assert!(lock(&world.session(3).options).project_requests, "los encargos siguen sin ventana");

    // Sin ventana, el móvil cierra uno, abre otro, marca un proyecto y da nombre a un chat.
    world.chats.close("t-1-tres").await.unwrap();
    world.chats.set_favorite("p1", true).unwrap();
    let (opened, _) = world.open();
    wait(100).await;
    opened.send("Revisa el inicio", Vec::new()).await.unwrap();
    wait(3_000).await;
    assert_eq!(world.saved()["ui"]["away"], json!({ "closed": ["t-1-tres"], "favorites": { "p1": true }, "projects": [] }), "sobrevive a un reinicio del servidor");
    world.chats.attend(config(json!([]))).unwrap();
    let (tabs, away) = world.chats.review();
    assert_eq!(tabs.iter().map(|tab| tab.subtitle.as_str()).collect::<Vec<_>>(), ["Revisar la copia", "Revisar la copia", "Revisa el inicio"]);
    assert!(tabs.iter().all(|tab| !tab.rest.contains_key("working")));
    assert_eq!((away.closed, away.favorites.get("p1")), (vec!["t-1-tres".to_string()], Some(&true)));
    assert_eq!(world.chats.review().1, Away::default(), "se cuenta una vez");
}

#[tokio::test(start_paused = true)]
async fn the_window_brings_its_projects_and_its_settings() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let mut newer = config(json!([saved_tab()]));
    newer["projects"] = json!([{ "id": "p2", "name": "api", "path": "/srv/api" }]);
    newer["settings"]["autoDeliverMessages"] = json!(false);
    world.chats.attend(newer).unwrap();
    assert_eq!(world.chats.projects().iter().map(|project| project.name.clone()).collect::<Vec<_>>(), ["General", "api"]);
    assert!(world.chats.all().is_empty(), "sus chats los abre ella");
    // Un proyecto recién añadido puede llegar con su primer chat, antes que la configuración.
    let project = serde_json::from_value(json!({ "id": "p1", "name": "web", "path": "/srv/web" })).unwrap();
    let saved: crate::config::PersistedTab = serde_json::from_value(saved_tab()).unwrap();
    assert!(world.chats.open_tab(&saved, None, None).is_err());
    world.chats.open_tab(&saved, Some(project), None).unwrap();
    assert_eq!(lock(&world.session(0).options).cwd, "/srv/web");
    assert!(world.chats.attend(json!({ "projects": 3 })).is_ok(), "lo que no se entiende se ignora");
}

#[tokio::test(start_paused = true)]
async fn closing_the_server_saves_first_and_the_chats_stay_for_the_next_start() {
    let world = world(Disk { config: Some(config(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    wait(100).await;
    chat.send("Trabaja", Vec::new()).await.unwrap();
    wait(100).await;
    world.chats.shutdown().await.unwrap();
    assert_eq!(world.saved()["ui"]["lastTabs"][0]["working"], true);
    assert_eq!(session.asked().last().unwrap(), "close");
    wait(5_000).await;
    assert_eq!(world.saved()["ui"]["lastTabs"].as_array().unwrap().len(), 1, "nada se guarda después con la lista vacía");
}

// --- Lo que se piden los proyectos ------------------------------------------------------------------

fn request(kind: &str, status: &str, more: Value) -> Value {
    let mut request = json!({ "id": format!("q-{kind}"), "key": "k", "fromProject": "/srv/api", "fromName": "api", "fromSession": "t-otro", "toProjectId": "p1", "toProject": "/srv/web",
        "toName": "web", "kind": kind, "question": "¿Cómo se compila?", "status": status, "attempts": 0, "delivered": false, "createdAt": 1, "updatedAt": 1 });
    for (name, value) in more.as_object().unwrap() { request[name.as_str()] = value.clone(); }
    request
}

async fn world_with(tabs: Value, requests: Vec<Value>) -> World { world(Disk { config: Some(config(tabs)), requests, ..Disk::default() }).await }

impl World {
    fn journal(&self, id: &str) -> Value { lock(&self.disk).requests.iter().find(|request| request["id"] == id).cloned().unwrap() }
    fn sessions(&self) -> usize { lock(&self.sessions).len() }
}

#[tokio::test(start_paused = true)]
async fn a_question_is_answered_apart_reading_only_with_the_window_or_without_it() {
    for attended in [false, true] {
        let world = world_with(json!([]), vec![request("ask", "queued", json!({}))]).await;
        if attended { world.chats.attend(config(json!([]))).unwrap(); }
        wait(1_700).await;
        let guest = world.session(0);
        {
            let options = lock(&guest.options);
            assert_eq!((options.cwd.as_str(), options.session_id.as_str(), options.mode.as_deref(), options.planning_only), ("/srv/web", "t-pr-q-ask-1", Some("plan"), true));
        }
        assert!(guest.asked()[1].contains("¿Cómo se compila?"), "{:?}", guest.asked());
        assert!(world.chats.all().is_empty(), "no es un chat de la lista");
        guest.set(|state| state.items.push(serde_json::from_value(json!({ "kind": "permission", "id": "p", "requestId": "p", "toolName": "Bash", "input": {}, "description": "", "suggestions": [], "state": "pending" })).unwrap()));
        wait(50).await;
        assert_eq!(guest.asked()[2], "answer:p:false", "nadie lo ve: se le niega");
        guest.complete("Con cargo build.", &[]);
        wait(50).await;
        let done = world.journal("q-ask");
        assert_eq!((done["status"].as_str(), done["report"].as_str(), done["conversation"].as_str()), (Some("answered"), Some("Con cargo build."), Some(CONVERSATION)));
        assert_eq!(guest.asked().last().unwrap(), "close");
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_cut_halfway_is_repeated_and_a_cancelled_question_stops() {
    let world = world_with(json!([]), vec![request("ask", "queued", json!({}))]).await;
    wait(1_700).await;
    world.session(0).finish(CompletionStatus::Interrupted);
    world.session(0).set(|state| state.process = ProcessState::Exited);
    wait(1_700).await;
    assert_eq!(lock(&world.session(1).options).session_id, "t-pr-q-ask-2");
    lock(&world.disk).requests[0]["status"] = json!("cancelled");
    wait(1_700).await;
    assert_eq!(world.session(1).asked().last().unwrap(), "close");
    assert_eq!(world.journal("q-ask")["status"], "cancelled");
}

#[tokio::test(start_paused = true)]
async fn a_change_is_done_by_a_free_chat_and_its_report_goes_back() {
    let world = world_with(json!([saved_tab()]), vec![request("change", "approved", json!({}))]).await;
    wait(3_500).await;
    let session = world.session(0);
    assert_eq!(world.journal("q-change")["toSession"], "t-1-abcd");
    assert_eq!(session.asked()[0], "show", "nadie lo había mirado: el encargo lo arranca");
    assert!(session.asked()[1].contains("Es un encargo del agente del proyecto «api»"), "{:?}", session.asked());
    assert_eq!(world.journal("q-change")["status"], "running");
    session.complete("Hecho: usa build().", &["src/build.ts", "src/build.ts"]);
    wait(100).await;
    let finished = world.backend.args("project_request_finish");
    assert_eq!((finished.len(), &finished[0]["status"], &finished[0]["report"], &finished[0]["files"]), (1, &json!("answered"), &json!("Hecho: usa build()."), &json!(["src/build.ts"])));
    wait(5_000).await;
    assert_eq!(session.asked().len(), 2, "no se repite");
}

#[tokio::test(start_paused = true)]
async fn the_window_places_changes_and_the_server_takes_over_one_in_progress() {
    let world = world_with(json!([]), vec![request("change", "approved", json!({}))]).await;
    world.chats.attend(config(json!([]))).unwrap();
    let saved: crate::config::PersistedTab = serde_json::from_value(saved_tab()).unwrap();
    world.chats.open_tab(&saved, None, None).unwrap();
    wait(5_000).await;
    assert_eq!((world.journal("q-change")["toSession"].clone(), world.session(0).asked().len()), (Value::Null, 0));
    // Lo empezó la ventana, que se cierra antes de que acabe.
    let session = world.session(0);
    session.clone().show();
    let entry: crate::requests::ProjectRequest = serde_json::from_value(world.journal("q-change")).unwrap();
    session.begin(&crate::requests::change_display(&entry), None);
    { let mut disk = lock(&world.disk); (disk.requests[0]["status"], disk.requests[0]["toSession"]) = (json!("running"), json!("t-1-abcd")); }
    wait(2_000).await;
    world.chats.release();
    wait(2_000).await;
    session.complete("Hecho.", &[]);
    wait(100).await;
    assert_eq!(world.journal("q-change")["report"], "Hecho.");
}

#[tokio::test(start_paused = true)]
async fn a_change_cut_by_a_restart_or_by_closing_its_chat_is_told_to_who_asked() {
    let mut cut = saved_tab();
    cut["working"] = json!(true);
    let world = world_with(json!([cut]), vec![request("change", "running", json!({ "toSession": "t-1-abcd" })), request("ask", "answered", json!({})), request("message", "approved", json!({}))]).await;
    wait(1_700).await;
    assert!(world.journal("q-change")["report"].as_str().unwrap().starts_with("Trex se cerró mientras «web»"));
    { let mut disk = lock(&world.disk); disk.requests[0] = request("change", "approved", json!({ "toSession": "t-ya-no" })); disk.requests[0]["id"] = json!("q-otro"); }
    wait(1_700).await;
    assert_eq!(world.journal("q-otro")["status"], "approved", "se le da una vuelta");
    wait(1_700).await;
    assert!(world.journal("q-otro")["report"].as_str().unwrap().contains("se cerró antes de empezar"));
}

#[tokio::test(start_paused = true)]
async fn answers_and_messages_arrive_in_their_own_turn_and_wait_if_the_person_stopped_the_chat() {
    let mine = json!({ "fromSession": "t-1-abcd", "fromName": "web", "toName": "api", "toSession": null, "report": "Se compila así." });
    let world = world_with(json!([saved_tab()]), vec![request("ask", "answered", mine), request("message", "approved", json!({}))]).await;
    wait(3_500).await;
    let session = world.session(0);
    assert!(session.asked()[1].contains("Se compila así."), "{:?}", session.asked());
    assert_eq!((world.journal("q-ask")["delivered"].clone(), session.asked().len()), (json!(true), 2), "de una en una");
    session.complete("Gracias.", &[]);
    wait(100).await;
    assert!(session.asked()[2].contains("[Trex · mensaje q-message del proyecto «api»]"), "{:?}", session.asked());
    session.finish(CompletionStatus::Interrupted);
    wait(3_500).await;
    assert_eq!((world.journal("q-message")["status"].as_str(), session.asked().len()), (Some("sent"), 3));

    let mut said = world.chats.announcements();
    lock(&world.disk).requests.push({ let mut other = request("message", "approved", json!({})); other["id"] = json!("q-2"); other });
    wait(3_500).await;
    assert_eq!(session.asked().len(), 3, "la persona lo detuvo: espera");
    assert_eq!(session.notices(), ["Llegó un mensaje de «api». Trex se lo pasará al agente cuando termine tu próximo mensaje."]);
    assert_eq!(said.try_recv().unwrap().notice, ChatNotice::Waiting);
}

#[tokio::test(start_paused = true)]
async fn a_new_project_is_added_and_its_chat_opens_with_the_work() {
    let created = json!({ "toProjectId": "p9", "toProject": "/srv/nuevo", "toName": "nuevo", "createProject": true });
    let world = world_with(json!([]), vec![request("change", "approved", created)]).await;
    world.chats.expect_window();
    wait(8_000).await;
    assert_eq!(world.chats.project("p9").unwrap().path, "/srv/nuevo");
    let chat = world.chats.get("t-q-change").expect("se abrió su chat");
    assert_eq!((chat.title().as_str(), world.journal("q-change")["status"].as_str()), ("nuevo", Some("running")));
    // La ventana todavía no lo conoce: su chat no se queda sin proyecto y ella lo añade a los suyos.
    world.chats.attend(config(json!([]))).unwrap();
    assert!(world.chats.project("p9").is_some());
    assert_eq!(world.chats.review().1.projects.iter().map(|project| project.id.as_str()).collect::<Vec<_>>(), ["p9"]);
}

#[tokio::test(start_paused = true)]
async fn a_delegated_chat_opens_like_the_one_that_asked_but_never_from_an_automatic_turn() {
    let mut tab = saved_tab();
    (tab["chatMode"], tab["chatModel"], tab["handoff"]) = (json!("acceptEdits"), json!("opus"), json!({ "id": "h" }));
    let delegated = json!({ "fromSession": "t-1-abcd", "chatTitle": "Revisar pruebas", "isolated": false });
    let world = world_with(json!([tab]), vec![request("change", "approved", delegated.clone())]).await;
    wait(1_700).await;
    let opened = world.chats.get("t-q-change").unwrap().tab();
    assert_eq!((opened.title.as_str(), opened.mode.as_deref(), opened.model.as_deref(), opened.conversation_id.is_none(), opened.rest.is_empty()), ("Revisar pruebas", Some("acceptEdits"), Some("opus"), true, true));

    let world = world_with(json!([saved_tab()]), Vec::new()).await;
    world.session(0).begin("[Trex · mensaje q-1 del proyecto «api»]\nHola\n[/Trex q-1]", None);
    lock(&world.disk).requests.push(request("change", "approved", delegated));
    wait(1_700).await;
    assert!(world.journal("q-change")["report"].as_str().unwrap().starts_with("Abre chats nuevos desde un encargo"));
    assert_eq!(world.sessions(), 1);
}

#[tokio::test(start_paused = true)]
async fn while_it_works_someone_else_answers_the_other_sessions() {
    let world = world(Disk { config: Some(config(json!([saved_tab()]))), ..Disk::default() }).await;
    let session = world.session(0);
    session.clone().show();
    session.begin("Compila", None);
    lock(&world.disk).notes.push(json!({ "id": "n1", "to": "t-1-abcd", "from": "t-2", "fromLabel": "Codex", "kind": "message", "path": null, "text": "¿Tocas el menú?", "at": 1, "canDelegate": true }));
    wait(6_000).await;
    let guest = world.session(1);
    {
        let options = lock(&guest.options);
        assert_eq!((options.session_id.as_str(), options.peer_reply, options.planning_only, options.mode.as_deref()), ("t-peer-n1", true, true, Some("plan")));
    }
    assert!(guest.asked()[1].contains("¿Tocas el menú?") && guest.asked()[1].contains("src/menu.ts"), "{:?}", guest.asked());
    guest.complete("Sí, src/menu.ts.", &[]);
    wait(500).await;
    assert_eq!(world.backend.args("coordination_finish_reply")[0]["answer"], "Sí, src/menu.ts.");
    assert_eq!((guest.asked().last().unwrap().as_str(), session.asked().len()), ("close", 1), "al chat no se le interrumpe");
}

// --- Chats que salen de otro (`flows.rs` y `carry.rs`) ---------------------------------------------

/// Con dos cuentas de Claude: la de siempre y otra.
fn two_accounts(tabs: Value) -> Value {
    let mut config = config(tabs);
    config["settings"]["profiles"].as_array_mut().unwrap().push(json!({ "id": "otra", "name": "Claude B", "provider": "claude", "command": "claude", "args": "--permission-mode acceptEdits --verbose" }));
    config
}

fn seat(profile: &str) -> Seat { Seat { profile: profile.into(), model: None, effort: None, fast: None, mode: None } }

fn helper(id: &str, role: &str, profile: &str) -> TeamSeat {
    serde_json::from_value(json!({ "id": id, "name": id, "role": role, "instructions": "Haz lo tuyo.", "profile": profile, "model": null, "effort": null, "fast": null, "mode": null })).unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_room_and_a_team_open_with_what_was_chosen() {
    let world = world(Disk { config: Some(two_accounts(json!([]))), ..Disk::default() }).await;
    let room = world.chats.plan("p1", None, Plan::Room { planner: Seat { model: Some("opus".into()), ..seat("claude-default") }, executor: seat("otra") }).await.unwrap().tab();
    let saved = &room.rest["agentRoom"];
    assert_eq!((room.title.as_str(), room.model.as_deref(), room.launch.profile_id.as_deref()), ("Chat de equipo", Some("opus"), Some("claude-default")));
    assert_eq!((&saved["planner"]["mode"], &saved["executor"]["mode"], &saved["phase"], &saved["setupContext"]), (&json!("plan"), &json!("default"), &json!("idle"), &Value::Null));
    assert_eq!(saved["executor"]["agent"]["launch"]["args"], "--verbose", "el modo lo pone la sala, no el perfil");

    let team = Plan::Team { master: helper("principal", "coordinator", "claude-default"), workers: vec![helper("w1", "implementation", "otra"), helper("w2", "review", "otra")], budget: json!({ "teamTokens": 5000, "memberTokens": null }) };
    let team = world.chats.plan("p1", None, team).await.unwrap().tab();
    let saved = &team.rest["agentTeam"];
    assert_eq!((team.title.as_str(), team.mode.as_deref(), &saved["budget"]["teamTokens"]), ("Equipo delegado", Some("plan"), &json!(5000)));
    let writes = |member: &Value| (member["canWrite"].clone(), member["mode"].clone());
    assert_eq!([&saved["master"], &saved["workers"][0], &saved["workers"][1]].map(writes), [(json!(false), json!("plan")), (json!(true), json!("default")), (json!(false), json!("plan"))]);

    assert!(world.chats.plan(GENERAL_ID, None, Plan::Room { planner: seat("otra"), executor: seat("otra") }).await.is_err(), "en General no hay proyecto");
    let unknown = world.chats.plan("p1", None, Plan::Room { planner: seat("borrada"), executor: seat("otra") }).await;
    assert_eq!(unknown.err().as_deref(), Some("El perfil elegido ya no está disponible."));
    assert_eq!(world.chats.all().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_chat_becomes_a_room_in_its_place_and_keeps_its_conversation() {
    let world = world(Disk { config: Some(two_accounts(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    world.open();
    let plan = || Plan::Room { planner: seat("otra"), executor: seat("claude-default") };
    let why = |answer: Result<Arc<Chat>, String>| answer.err().unwrap();
    wait(100).await;
    assert_eq!(why(world.chats.plan("p1", Some(chat.id()), plan()).await), "Envía un mensaje para poder continuar este trabajo con otro asistente.");
    session.begin("Haz el menú", None);
    assert!(why(world.chats.plan("p1", Some(chat.id()), plan()).await).starts_with("Espera a que termine la respuesta"));
    session.finish(CompletionStatus::Completed);
    wait(100).await;
    assert!(why(world.chats.plan("p1", Some(chat.id()), Plan::Room { planner: seat("otra"), executor: seat("otra") }).await).starts_with("Para conservar esta conversación"));

    let room = world.chats.plan("p1", Some(chat.id()), plan()).await.unwrap();
    assert_eq!((room.id(), world.chats.all()[0].id(), session.asked().last().unwrap().as_str()), (chat.id(), chat.id(), "close"));
    let saved = room.tab().rest["agentRoom"].clone();
    assert_eq!((&saved["executor"]["conversationId"], &saved["planner"]["conversationId"]), (&json!(CONVERSATION), &Value::Null));
    assert_eq!((&saved["setupRole"], &saved["setupContext"]["id"]), (&json!("planner"), &json!("h1")));
    assert_eq!(saved["order"][0], "executor::u0");
    assert_eq!(room.title(), "Claude Code", "conserva su nombre");
    assert!(why(world.chats.plan("p1", Some(chat.id()), plan()).await).contains("varios agentes"));
}

#[tokio::test(start_paused = true)]
async fn another_account_goes_on_with_what_was_said() {
    let world = world(Disk { config: Some(two_accounts(json!([]))), ..Disk::default() }).await;
    let (chat, session) = world.open();
    session.begin("Haz el menú", None);
    session.finish(CompletionStatus::Completed);
    wait(100).await;
    let packed = world.chats.pack(chat.id()).await.unwrap();
    assert!(packed.message_count == 1 && packed.content.contains("Haz el menú") && packed.content.ends_with("[git full]"), "{packed:?}");
    let hand_off = |profile: &str| world.chats.hand_off(HandOff { chat: chat.id().into(), package: packed.id.clone(), profile: profile.into(), model: Some("sonnet".into()), instruction: "Sigue por el pie".into() });
    assert_eq!(hand_off("claude-default").err().as_deref(), Some("Es el perfil de esta conversación."));

    let next = hand_off("otra").unwrap();
    assert_eq!((next.title().as_str(), next.tab().model.as_deref()), ("Claude B · continuación de Claude Code", Some("sonnet")));
    wait(200).await;
    let sent = lock(&world.sessions).last().unwrap().asked();
    assert!(sent.len() == 2 && sent[1].contains("trex-handoff:h1") && sent[1].contains("Lo hablado") && sent[1].contains("Sigue por el pie"), "{sent:?}");
    assert_eq!((next.carried(), &next.tab().rest["handoff"]["pending"]), (None, &json!(false)));
}

#[tokio::test(start_paused = true)]
async fn a_context_that_may_have_arrived_is_never_sent_again_alone() {
    let left = |id: &str, package: &str| { let mut tab = saved_tab(); tab["id"] = json!(id); tab["conversationId"] = Value::Null; tab["handoff"] = json!({ "id": package, "sourceLabel": "Codex", "pending": true }); tab };
    let world = world(Disk { config: Some(config(json!([left("t-1-abcd", "h1"), left("t-2-abcd", "perdido")]))), ..Disk::default() }).await;
    let [first, second] = [0, 1].map(|at| world.chats.all()[at].clone());
    for chat in [&first, &second] { chat.session().clone().show(); }
    wait(500).await;
    assert_eq!((first.carried().unwrap().stage, world.session(0).asked()), (Stage::Review, vec!["show".to_string()]));
    assert!(first.write(Written { text: "Hola".into(), ..Written::default() }).await.is_err(), "antes va el contexto");
    for chat in [&first, &second] { chat.act(None, ChatAction::Carry).await.unwrap(); }
    wait(500).await;
    assert_eq!((first.carried(), world.session(0).asked().len()), (None, 2));
    let lost = second.carried().unwrap();
    assert!(lost.stage == Stage::Failed && lost.error.unwrap().contains("Ese contexto ya no existe."));
}
