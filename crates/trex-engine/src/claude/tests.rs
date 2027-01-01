//! La sesión entera con un Claude simulado: cancelar, cambiar de permisos, editar y arrancar de nuevo en cualquier momento.
//! De `scripts/workflow-cancellation.test.mjs`, `tool-binding-session`, `queue-send-now`, `workflow-permissions` y `chat-tasks-session`.
//! Lo que hace en una conversación normal lo comprueban los casos grabados (`tests/claude.rs`).
use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::task::Poll;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::sync::oneshot;

use super::ClaudeSession;
use crate::backend::{AgentEvent, BoxFuture, Failure};
use crate::chat::{ChatItem, ChatState, CompletionStatus, Decision, OutgoingImage, PermissionItem};
use crate::json::{parse, Fields};
use crate::launch::fake::{ready, FakeBackend, Reply};
use crate::launch::integrations::{DESKTOP_INPUT_TOOLS, DESKTOP_READ_TOOLS};
use crate::launch::{lock, Launcher};
use crate::queue::INBOX_WAKE;
use crate::session::{ApplicationIntegrations, ChatSession, Delivery, Outgoing, SessionEvent, SessionOptions};

/// Lo que contestan Trex y Claude. Un comando o una petición retenidos no contestan hasta que lo diga la prueba.
#[derive(Default)]
struct Script {
    backend: OnceLock<Weak<FakeBackend>>,
    held: Mutex<HashSet<&'static str>>,
    waiting: Mutex<Vec<(String, oneshot::Sender<Result<Value, Failure>>)>>,
    answers: Mutex<HashMap<&'static str, Result<Value, Failure>>>,
    /// El modo con el que se lanzó el último proceso y el de su control de escritorio.
    launched: Mutex<(String, String)>,
}

impl Script {
    fn answer(&self, command: &str, args: Value) -> Reply {
        let line = parse(args.text("line")).unwrap_or_default();
        let kind = if line.text("type") == "user" { "user" } else { command };
        if command == "agent_spawn" {
            let flags = args.list("flags");
            let mode = flags.iter().position(|flag| flag == "--permission-mode").and_then(|at| flags[at + 1].as_str()).unwrap_or("default");
            lock(&self.launched).0 = mode.into();
        }
        let request = line.field("request").text("subtype");
        if line.text("type") == "control_request" && !lock(&self.held).contains(request) { self.reply(line.text("request_id"), request, None); }
        if lock(&self.held).contains(kind) {
            let (sender, answer) = oneshot::channel();
            lock(&self.waiting).push((kind.into(), sender));
            return Box::pin(async move { answer.await.unwrap_or(Ok(Value::Null)) });
        }
        let known = lock(&self.answers).get(kind).cloned();
        ready(known.unwrap_or_else(|| Ok(match kind {
            "trex_desktop_mcp_config" => {
                lock(&self.launched).1 = args.text("mode").into();
                json!({ "command": "trex-agent", "args": ["desktop-mcp", "--mode", args["mode"]] })
            }
            "claude_rewind_point" => json!("punto"),
            "read_conversation" => json!([]),
            "integration_dependencies" | "memory_session" | "message_queue_list" | "message_queue_read" | "message_queue_ack" => json!({}),
            _ => Value::Null,
        })))
    }

    /// Lo que contesta Claude a una petición propia.
    fn reply(&self, id: &str, kind: &str, error: Option<&str>) {
        let (mode, desktop) = lock(&self.launched).clone();
        let known = lock(&self.answers).get(kind).cloned().and_then(Result::ok);
        let result = known.unwrap_or_else(|| match kind {
            "initialize" => json!({ "current_permission_mode": mode }),
            "mcp_status" => {
                let input: &[&str] = if desktop == "observe" { &[] } else { &DESKTOP_INPUT_TOOLS };
                desktop_status("trex-agent", &desktop, &[&DESKTOP_READ_TOOLS, input].concat())
            }
            _ => json!({}),
        });
        let subtype = if error.is_some() { "error" } else { "success" };
        self.line(json!({ "type": "control_response", "response": { "subtype": subtype, "request_id": id, "response": result, "error": error } }));
    }

    fn emit(&self, event: AgentEvent) { if let Some(backend) = self.backend.get().and_then(Weak::upgrade) { backend.emit(event); } }
    fn line(&self, event: Value) { self.emit(AgentEvent::Line(event.to_string())); }
}

fn desktop_status(command: &str, mode: &str, tools: &[&str]) -> Value {
    let tools: Vec<Value> = tools.iter().map(|name| json!({ "name": name })).collect();
    json!({ "mcpServers": [{ "name": "trex_desktop", "status": "connected", "serverInfo": { "name": "trex-desktop" },
        "config": { "command": command, "args": ["desktop-mcp", "--mode", mode] }, "tools": tools }] })
}

struct Claude { session: Arc<ClaudeSession>, backend: Arc<FakeBackend>, script: Arc<Script>, launcher: Arc<Launcher>, events: UnboundedReceiver<SessionEvent> }

fn options() -> SessionOptions {
    SessionOptions { session_id: "chat".into(), cwd: "/repo".into(), shell: "bash".into(),
        integrations: Some(ApplicationIntegrations { github: false, blender: false, hyperframes: false }), ..SessionOptions::default() }
}
fn planner() -> SessionOptions { SessionOptions { planning_only: true, ..options() } }
/// Con el control de escritorio conectado, cuyos permisos se fijan al arrancar.
fn desktop(mode: Option<&str>) -> SessionOptions { SessionOptions { desktop_enabled: true, mode: mode.map(str::to_string), ..options() } }

async fn settle() { for _ in 0..200 { tokio::task::yield_now().await; } }

/// El resultado, si ya lo hay.
async fn outcome<T>(work: &mut BoxFuture<T>) -> Option<T> {
    settle().await;
    poll_fn(|context| Poll::Ready(match work.as_mut().poll(context) { Poll::Ready(value) => Some(value), Poll::Pending => None })).await
}

impl Claude {
    fn new(options: SessionOptions, held: &[&'static str]) -> Self {
        let script = Arc::new(Script { held: Mutex::new(held.iter().copied().collect()), ..Script::default() });
        let answers = script.clone();
        let backend = FakeBackend::slow(move |command, args| answers.answer(command, args));
        let _ = script.backend.set(Arc::downgrade(&backend));
        let (launcher, (sender, events)) = (Launcher::new(backend.clone()), unbounded_channel());
        Self { session: ClaudeSession::new(launcher.clone(), options, sender), backend, script, launcher, events }
    }

    /// Ya se abrió y contestó a lo que se le preguntó al arrancar.
    async fn open(options: SessionOptions, held: &[&'static str]) -> Self {
        let claude = Self::new(options, held);
        claude.session.clone().show();
        settle().await;
        claude
    }

    fn send(&self, text: &str) -> BoxFuture<bool> { self.session.clone().send(Outgoing { text: text.into(), ..Outgoing::default() }) }
    async fn sent(&self, text: &str) -> bool { outcome(&mut self.send(text)).await.expect("el envío no terminó") }
    fn edit(&self, id: &str, text: &str) -> BoxFuture<Result<(), String>> { self.session.clone().edit(id.into(), Outgoing { text: text.into(), ..Outgoing::default() }) }

    fn hold(&self, kind: &'static str) { lock(&self.script.held).insert(kind); }
    fn release(&self, kind: &'static str) { lock(&self.script.held).remove(kind); }
    fn answers(&self, kind: &'static str, answer: Result<Value, &str>) { lock(&self.script.answers).insert(kind, answer.map_err(Failure::from)); }
    /// Contesta al comando retenido más antiguo de ese tipo.
    async fn resolve(&self, kind: &str, result: Result<Value, &str>) {
        let (_, sender) = { let mut waiting = lock(&self.script.waiting); let at = waiting.iter().position(|(name, _)| name == kind).expect("nadie espera eso"); waiting.remove(at) };
        let _ = sender.send(result.map_err(Failure::from));
        settle().await;
    }
    /// Contesta a la última petición de ese tipo que recibió Claude.
    async fn reply(&self, kind: &str, error: Option<&str>) {
        let id = self.requests(kind).pop().expect("no se le preguntó").1;
        self.script.reply(&id, kind, error);
        settle().await;
    }
    async fn line(&self, event: Value) { self.script.line(event); settle().await; }
    async fn exit(&self, code: i32) { self.script.emit(AgentEvent::Exit(Some(code))); settle().await; }
    async fn result(&self, ids: &[String]) {
        self.line(json!({ "type": "result", "uuid": format!("fin-{}", ids.join("-")), "subtype": "success", "user_message_uuids": ids })).await;
    }

    fn state(&self) -> ChatState { self.session.state() }
    fn notices(&self) -> String {
        self.state().items.iter().filter_map(|item| match item { ChatItem::Notice(notice) => Some(notice.text.clone()), _ => None }).collect::<Vec<_>>().join("\n")
    }
    /// Lo escrito a cada proceso.
    fn writes(&self) -> Vec<(String, Value)> { self.backend.args("agent_write").iter().map(|args| (args.text("id").into(), parse(args.text("line")).unwrap())).collect() }
    /// Los mensajes: a qué proceso, con qué id y con qué contenido.
    fn users(&self) -> Vec<(String, String, Value)> {
        self.writes().into_iter().filter(|(_, line)| line.text("type") == "user").map(|(process, line)| (process, line.text("uuid").into(), line["message"]["content"].clone())).collect()
    }
    fn requests(&self, kind: &str) -> Vec<(String, String)> {
        self.writes().into_iter().filter(|(_, line)| line.field("request").text("subtype") == kind).map(|(process, line)| (process, line.text("request_id").into())).collect()
    }
    fn answered(&self, id: &str) -> Vec<Value> {
        self.writes().into_iter().filter(|(_, line)| line.text("type") == "control_response" && line["response"]["request_id"] == id).map(|(_, line)| line["response"]["response"].clone()).collect()
    }
    fn spawns(&self) -> Vec<Value> { self.backend.args("agent_spawn") }
    fn kills(&self) -> Vec<String> { self.backend.args("agent_kill").iter().map(|args| args.text("id").to_string()).collect() }
    /// Con qué se lanzó el proceso `index`: su valor de una opción.
    fn flag(&self, index: usize, name: &str) -> Option<String> {
        let spawns = self.spawns();
        let flags = spawns[index].list("flags");
        flags.iter().position(|flag| flag == name).map(|at| flags.get(at + 1).map_or("", |value| value.as_str().unwrap_or("")).to_string())
    }
    /// El último proceso tiene un escritorio con ese alcance.
    fn assert_bound(&self, mode: &str) {
        let last = self.spawns().len() - 1;
        let servers = parse(&self.flag(last, "--mcp-config").expect("sin servidores")).unwrap();
        assert_eq!(servers["mcpServers"]["trex_desktop"]["args"], json!(["desktop-mcp", "--mode", mode]));
    }

    /// Una conversación con un mensaje ya respondido, listo para editar.
    async fn answered_message(options: SessionOptions, held: &[&'static str]) -> (Self, String) {
        let claude = Self::open(options, held).await;
        assert!(claude.sent("original").await);
        let id = claude.users()[0].1.clone();
        claude.line(json!({ "type": "system", "subtype": "init", "session_id": "guardada" })).await;
        claude.result(std::slice::from_ref(&id)).await;
        assert_eq!(claude.state().pending_turns, 0);
        (claude, id)
    }

    async fn ask(&self, tool: Value) -> PermissionItem {
        let suggestions = json!([{ "type": "setMode", "mode": "bypassPermissions", "destination": "session" }]);
        self.line(json!({ "type": "control_request", "request_id": "permiso", "request": { "subtype": "can_use_tool", "tool_name": tool, "input": { "file_path": "a" },
            "permission_suggestions": suggestions } })).await;
        self.card().expect("sin tarjeta")
    }
    fn card(&self) -> Option<PermissionItem> { self.state().items.iter().rev().find_map(ChatItem::as_permission).cloned() }
    async fn decide(&self, allowed: bool, remember: bool) { self.session.clone().answer("permiso", allowed, remember, None); settle().await; }
}

fn completion(state: &ChatState) -> CompletionStatus { state.last_completion.as_ref().expect("sin terminar").status }

// --- Cancelar ----------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn stopping_before_claude_confirms_plan_mode_drops_the_message() {
    for late in [None, Some("rechazo tardío")] {
        let claude = Claude::open(planner(), &["initialize"]).await;
        let mut pending = claude.send("planifica");
        claude.session.clone().interrupt();
        assert_eq!(outcome(&mut pending).await, Some(false));
        let stopped = claude.state().last_completion;
        assert_eq!((completion(&claude.state()), claude.state().pending_turns), (CompletionStatus::Interrupted, 0));
        assert_eq!(claude.requests("interrupt").len(), 1);
        claude.reply("initialize", late).await;
        assert!(claude.users().is_empty() && claude.state().last_completion == stopped && !claude.notices().contains("No se pudo enviar"));
        assert_eq!(claude.notices().is_empty(), late.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn stopping_before_the_process_exists_drops_the_message_too() {
    let claude = Claude::open(planner(), &["agent_spawn"]).await;
    let mut pending = claude.send("planifica");
    claude.session.clone().interrupt();
    assert_eq!(outcome(&mut pending).await, Some(false));
    claude.resolve("agent_spawn", Ok(Value::Null)).await;
    assert!(claude.users().is_empty() && claude.notices().is_empty());
    assert_eq!(completion(&claude.state()), CompletionStatus::Interrupted);
}

#[tokio::test(start_paused = true)]
async fn a_message_waiting_for_the_start_never_outlives_it() {
    for change in ["stop", "start", "reset", "exit", "close"] {
        for late in [None, Some("rechazo tardío")] {
            let claude = Claude::open(planner(), &["initialize"]).await;
            let old = claude.requests("initialize").pop().unwrap().1;
            let mut pending = claude.send("viejo");
            match change {
                "stop" => claude.session.clone().interrupt(),
                "start" => drop(claude.session.clone().start()),
                "reset" => claude.session.clone().reset(),
                "exit" => claude.exit(1).await,
                _ => claude.session.clone().close(),
            }
            assert_eq!(outcome(&mut pending).await, Some(false), "{change}");
            claude.script.reply(&old, "initialize", late);
            settle().await;
            // Detener no abandona el arranque: si luego falla, se avisa de ese fallo, no del mensaje.
            let forbidden = if change == "stop" { "No se pudo enviar" } else { "No se pudo" };
            assert!(claude.users().is_empty() && !claude.notices().contains(forbidden), "{change}: {}", claude.notices());
            if change == "close" {
                assert_eq!(outcome(&mut claude.send("tarde")).await, Some(false));
                continue;
            }
            claude.release("initialize");
            let same_process = change == "stop" && late.is_none();
            if ["start", "reset"].contains(&change) { claude.reply("initialize", None).await; }
            assert!(claude.sent("nuevo").await, "{change}: {}", claude.notices());
            assert_eq!(claude.users().iter().map(|user| user.0.as_str()).collect::<Vec<_>>(), [if same_process { "chat-c1" } else { "chat-c2" }], "{change}");
            assert_eq!(claude.state().pending_turns, 1);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_obsolete_spawn_failure_does_not_touch_the_new_process() {
    let claude = Claude::open(planner(), &["agent_spawn"]).await;
    let mut pending = claude.send("viejo");
    drop(claude.session.clone().start());
    assert_eq!(outcome(&mut pending).await, Some(false));
    claude.resolve("agent_spawn", Err("falló el viejo")).await;
    claude.resolve("agent_spawn", Ok(Value::Null)).await;
    assert!(claude.sent("nuevo").await && claude.notices().is_empty());
    assert_eq!(claude.users().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_late_history_does_not_bring_back_the_old_conversation() {
    for change in ["start", "reset", "close"] {
        let claude = Claude::open(SessionOptions { conversation_id: Some("vieja".into()), ..options() }, &["read_conversation"]).await;
        match change { "start" => drop(claude.session.clone().start()), "reset" => claude.session.clone().reset(), _ => claude.session.clone().close() }
        claude.resolve("read_conversation", Ok(json!([{ "type": "user", "uuid": "u1", "message": { "content": "historial viejo" } }]))).await;
        assert!(claude.state().items.is_empty(), "{change}");
    }
}

#[tokio::test(start_paused = true)]
async fn after_an_exit_the_next_message_opens_another_process() {
    for (code, status) in [(0, CompletionStatus::Interrupted), (1, CompletionStatus::Failed)] {
        let mut claude = Claude::open(planner(), &["initialize"]).await;
        let mut pending = claude.send("viejo");
        claude.exit(code).await;
        assert_eq!((outcome(&mut pending).await, completion(&claude.state())), (Some(false), status));
        claude.release("initialize");
        assert!(claude.sent("nuevo").await);
        assert_eq!(claude.users().iter().map(|user| user.0.as_str()).collect::<Vec<_>>(), ["chat-c2"]);
        let events: Vec<_> = std::iter::from_fn(|| claude.events.try_recv().ok()).collect();
        assert_eq!(events, [SessionEvent::Running, SessionEvent::Exited(Some(code)), SessionEvent::Running]);
    }
}

#[tokio::test(start_paused = true)]
async fn stopping_during_a_write_is_neither_a_success_nor_a_failure() {
    let claude = Claude::open(options(), &["user"]).await;
    let mut pending = claude.send("ya escrito");
    settle().await;
    assert_eq!(claude.users().len(), 1);
    claude.session.clone().interrupt();
    assert_eq!(outcome(&mut pending).await, Some(false));
    claude.resolve("user", Err("fallo tardío")).await;
    assert_eq!(completion(&claude.state()), CompletionStatus::Interrupted);
    assert!(claude.notices().is_empty());
}

#[tokio::test(start_paused = true)]
async fn after_a_stop_the_next_message_waits_for_claude_to_finish_the_old_one() {
    for held in [true, false] {
        let claude = Claude::open(planner(), if held { &["user"] } else { &[] }).await;
        let mut old = claude.send("viejo");
        assert_eq!(outcome(&mut old).await, if held { None } else { Some(true) });
        let old_id = claude.users()[0].1.clone();
        claude.session.clone().interrupt();
        if held { assert_eq!(outcome(&mut old).await, Some(false)); }
        let (mut next, mut last) = (claude.send("nuevo"), claude.send("otro"));
        assert_eq!((outcome(&mut next).await, outcome(&mut last).await), (None, None));
        assert_eq!((claude.users().len(), claude.state().pending_message_ids), (1, vec![old_id.clone()]), "el viejo sigue siendo suyo");
        // Un CLI antiguo: ni el resultado ni el mensaje dicen a quién contestan.
        claude.release("user");
        claude.line(json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "text", "text": "<trex_plan>viejo</trex_plan>" }] } })).await;
        claude.line(json!({ "type": "result", "subtype": "success" })).await;
        assert_eq!((outcome(&mut next).await, outcome(&mut last).await), (Some(true), Some(true)));
        let (state, sent) = (claude.state(), claude.users());
        assert_eq!((completion(&state), state.last_completion.unwrap().message_ids), (CompletionStatus::Interrupted, vec![old_id]), "un plan detenido no autoriza nada");
        assert_eq!(sent[1..].iter().map(|user| &user.2).collect::<Vec<_>>(), ["nuevo", "otro"]);
        claude.result(&[sent[1].1.clone(), sent[2].1.clone()]).await;
        assert_eq!((completion(&claude.state()), claude.state().pending_turns), (CompletionStatus::Completed, 0));
        assert!(claude.notices().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn messages_sent_while_it_starts_share_the_process_and_keep_their_order() {
    for start in [planner(), options()] {
        let claude = Claude::open(start, &["agent_spawn"]).await;
        let mut stopped = claude.send("detenido");
        claude.session.clone().interrupt();
        assert_eq!(outcome(&mut stopped).await, Some(false));
        let (mut first, mut second) = (claude.send("uno"), claude.send("dos"));
        claude.resolve("agent_spawn", Ok(Value::Null)).await;
        assert_eq!((outcome(&mut first).await, outcome(&mut second).await), (Some(true), Some(true)));
        assert_eq!(claude.users().iter().map(|user| (user.0.as_str(), user.2.as_str().unwrap())).collect::<Vec<_>>(), [("chat-c1", "uno"), ("chat-c1", "dos")]);
        assert_eq!(claude.spawns().len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_order_holds_with_several_threads() {
    for _ in 0..20 {
        let claude = Claude::new(options(), &[]);
        let sent: Vec<_> = (0..30).map(|index| claude.send(&index.to_string())).collect();
        for sent in sent { assert!(sent.await); }
        let order = |texts: Vec<String>| assert_eq!(texts, (0..30).map(|index| index.to_string()).collect::<Vec<_>>());
        order(claude.users().iter().map(|user| user.2.as_str().unwrap().to_string()).collect());
        order(claude.state().items.iter().filter_map(ChatItem::as_user).map(|user| user.text.clone()).collect());
        claude.session.clone().close();
    }
}

// --- Editar -------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_message_after_cancelling_an_edit_uses_the_process_that_was_there() {
    let (claude, id) = Claude::answered_message(options(), &["claude_rewind_point"]).await;
    let mut editing = claude.edit(&id, "cancelada");
    assert_eq!(claude.edit(&id, "otra").await, Err("Espera a que termine la respuesta para editar el mensaje.".into()));
    claude.session.clone().interrupt();
    assert!(claude.sent("sigue").await);
    assert_eq!(outcome(&mut editing).await, Some(Ok(())));
    assert_eq!((claude.spawns().len(), claude.users().len(), claude.users()[1].0.as_str()), (1, 2, "chat-c1"));
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_edit_changes_nothing_at_any_point() {
    for phase in ["claude_rewind_point", "agent_spawn", "initialize"] {
        let (claude, id) = Claude::answered_message(planner(), &[]).await;
        claude.hold(phase);
        let mut editing = claude.edit(&id, "cancelada");
        assert_eq!(outcome(&mut editing).await, None);
        claude.session.clone().interrupt();
        assert_eq!(outcome(&mut editing).await, Some(Ok(())), "{phase}");
        if phase == "initialize" { claude.reply(phase, None).await; } else { claude.resolve(phase, Ok(json!("punto"))).await; }
        let state = claude.state();
        assert_eq!((claude.users().len(), state.session_id.as_deref()), (1, Some("guardada")), "{phase}");
        assert!(state.items.iter().filter_map(ChatItem::as_user).any(|user| user.id == id) && claude.notices().is_empty(), "{phase}");
        claude.release(phase);
        assert!(claude.sent("sigue").await, "{phase}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_edit_says_why_and_leaves_the_thread_alone() {
    let (claude, id) = Claude::answered_message(options(), &[]).await;
    claude.hold("initialize");
    let mut editing = claude.edit(&id, "nueva");
    settle().await;
    claude.reply("initialize", Some("No conversation found")).await;
    assert_eq!(outcome(&mut editing).await, Some(Err("No conversation found".into())));
    assert_eq!(claude.state().session_id.as_deref(), Some("guardada"));
    assert_eq!(claude.edit("otro", "nueva").await, Err("No se encontró el mensaje en esta conversación.".into()));
}

#[tokio::test(start_paused = true)]
async fn an_edit_gets_its_own_tools_with_the_permissions_of_now() {
    for (options, mode, permission) in [(desktop(Some("default")), "qa", "default"), (SessionOptions { desktop_enabled: true, ..planner() }, "observe", "plan")] {
        let (claude, id) = Claude::answered_message(options, &[]).await;
        assert_eq!(claude.edit(&id, "nueva").await, Ok(()));
        claude.assert_bound(mode);
        assert_eq!((claude.flag(1, "--permission-mode").as_deref(), claude.flag(1, "--resume-session-at").as_deref()), (Some(permission), Some("punto")));
        assert!(claude.flag(1, "--fork-session").is_some() && claude.flag(1, "--dangerously-skip-permissions").is_none());
        assert_eq!((claude.backend.count("trex_desktop_mcp_config"), claude.users()[1].0.as_str()), (2, "chat-c2"));
    }
    let args = "--permission-mode bypassPermissions --append-system-prompt \"Conserva esto\"";
    let (claude, id) = Claude::answered_message(SessionOptions { args: Some(args.into()), ..desktop(None) }, &[]).await;
    claude.session.clone().set_mode("plan");
    assert_eq!(claude.edit(&id, "nueva").await, Ok(()));
    assert_eq!((claude.spawns()[1].text("profileArgs"), claude.flag(1, "--permission-mode").as_deref()), ("--append-system-prompt \"Conserva esto\"", Some("plan")));
    claude.assert_bound("observe");
}

// --- Con qué arranca -----------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn an_automatic_reply_opens_a_new_read_only_conversation() {
    let args = "--continue --mcp-config \"otro mcp.json\" --permission-mode bypassPermissions";
    let claude = Claude::open(SessionOptions { peer_reply: true, args: Some(args.into()), ..planner() }, &[]).await;
    assert!(claude.sent("hola").await);
    assert!(claude.spawns()[0]["profileArgs"].is_null() && claude.flag(0, "--strict-mcp-config").is_some() && claude.flag(0, "--no-session-persistence").is_some());
    assert_eq!(claude.spawns()[0].list("flags").last().unwrap(), "plan");
    assert_eq!(claude.backend.count("memory_session"), 0);
}

#[tokio::test(start_paused = true)]
async fn turning_memory_off_reopens_the_conversation_before_the_next_message() {
    let claude = Claude::new(SessionOptions { conversation_id: Some("guardada".into()), ..options() }, &[]);
    claude.answers("memory_session", Ok(json!({ "projectDir": "/memoria", "brief": "", "globalBrief": "", "guidance": "", "projectGuidance": "" })));
    claude.session.clone().show();
    settle().await;
    assert!(claude.flag(0, "--settings").is_some());
    claude.answers("memory_session", Ok(json!({ "projectDir": "", "brief": "", "globalBrief": "", "guidance": "", "projectGuidance": "" })));
    claude.launcher.reset_session_context();
    assert!(claude.sent("hola").await);
    assert_eq!((claude.flag(1, "--resume").as_deref(), claude.flag(1, "--settings")), (Some("guardada"), None));
    assert_eq!((claude.spawns()[1]["env"].text("CLAUDE_CODE_DISABLE_AUTO_MEMORY"), claude.users()[0].0.as_str()), ("1", "chat-c2"));
    // Con un turno en curso no se corta.
    claude.launcher.reset_session_context();
    assert!(claude.sent("durante el turno").await);
    assert_eq!(claude.spawns().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_desktop_starts_with_the_scope_of_the_mode() {
    let profile = |args: &str| SessionOptions { args: Some(args.into()), ..desktop(None) };
    for (options, scope, permission) in [
        (desktop(None), "qa", None),
        (desktop(Some("acceptEdits")), "qa", Some("acceptEdits")),
        (SessionOptions { desktop_enabled: true, conversation_id: Some("guardada".into()), ..planner() }, "observe", Some("plan")),
        (profile("--permission-mode plan"), "observe", Some("plan")),
        (profile("--permission-mode \"plan\""), "observe", Some("plan")),
        (profile("--permission-mode=bypassPermissions --dangerously-skip-permissions"), "full", Some("bypassPermissions")),
        (profile("--append-system-prompt \"Literal --permission-mode bypassPermissions\" --permission-mode plan"), "observe", Some("plan")),
        (profile("--append-system-prompt \"Literal --permission-mode plan\""), "qa", None),
        (SessionOptions { mode: Some("bypassPermissions".into()), ..profile("--permission-mode plan") }, "full", Some("bypassPermissions")),
    ] {
        let (claude, args) = (Claude::open(options.clone(), &[]).await, options.args.unwrap_or_default());
        claude.assert_bound(scope);
        assert_eq!(claude.flag(0, "--permission-mode").as_deref(), permission, "{args}");
        assert_eq!(claude.flag(0, "--resume"), options.conversation_id, "{args}");
        assert!(claude.sent("hola").await, "{args}: {}", claude.notices());
    }
}

#[tokio::test(start_paused = true)]
async fn without_connected_tools_the_profile_goes_as_it_is() {
    let args = "--permission-mode bypassPermissions --append-system-prompt \"Conserva esto\"";
    let claude = Claude::open(SessionOptions { args: Some(args.into()), ..options() }, &["initialize"]).await;
    assert!(claude.sent("no espera a la confirmación").await);
    claude.session.clone().set_mode("plan");
    settle().await;
    assert_eq!((claude.spawns().len(), claude.spawns()[0].text("profileArgs"), claude.flag(0, "--mcp-config")), (1, args, None));
    assert_eq!((claude.requests("set_permission_mode").len(), claude.backend.count("trex_desktop_mcp_config")), (1, 0));
    // El modo que diga Claude es el del próximo arranque.
    claude.line(json!({ "type": "system", "subtype": "status", "permissionMode": "acceptEdits" })).await;
    claude.exit(0).await;
    assert!(claude.sent("otra vez").await);
    assert_eq!(claude.state().mode_choice.as_deref(), Some("acceptEdits"));
}

#[tokio::test(start_paused = true)]
async fn a_tool_that_cannot_be_prepared_stops_the_start_only_if_it_is_required() {
    let claude = Claude::new(desktop(None), &[]);
    claude.answers("trex_desktop_mcp_config", Err("sin escritorio"));
    assert!(!claude.sent("hola").await && claude.users().is_empty());
    assert!(claude.notices().contains("No se pudo iniciar Claude Code: sin escritorio"));

    let claude = Claude::new(SessionOptions { a11y_enabled: true, images: true, ..options() }, &[]);
    claude.answers("trex_a11y_mcp_config", Err("sin permiso"));
    claude.answers("images_mcp", Err("sin cuenta"));
    assert!(claude.sent("hola").await && claude.flag(0, "--mcp-config").is_none());
    assert_eq!(claude.notices(), "El control por accesibilidad (experimental) no se activó en este chat: sin permiso\nNo se conectaron las imágenes. sin cuenta");
}

#[tokio::test(start_paused = true)]
async fn the_desktop_must_be_the_one_trex_gave_and_nothing_more() {
    let tools = [&DESKTOP_READ_TOOLS[..], &DESKTOP_INPUT_TOOLS].concat();
    for (options, status) in [
        (SessionOptions { desktop_enabled: true, ..planner() }, desktop_status("trex-agent", "observe", &tools)),
        (desktop(None), desktop_status("otro-programa", "qa", &tools)),
        (desktop(None), desktop_status("trex-agent", "full", &tools)),
        (desktop(None), desktop_status("trex-agent", "qa", &DESKTOP_READ_TOOLS)),
        (desktop(None), json!({ "mcpServers": [] })),
    ] {
        let claude = Claude::new(options, &[]);
        claude.answers("mcp_status", Ok(status));
        assert!(!claude.sent("hola").await && claude.users().is_empty());
        assert_eq!(claude.kills(), ["chat-c1"]);
        assert!(claude.notices().contains("Claude no confirmó las herramientas y permisos del control de computadora."));
    }
}

#[tokio::test(start_paused = true)]
async fn the_desktop_check_repeats_until_its_deadline() {
    let claude = Claude::open(desktop(None), &["mcp_status"]).await;
    let mut pending = claude.send("hola");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!((outcome(&mut pending).await, claude.requests("mcp_status").len()), (None, 2));
    claude.answers("mcp_status", Ok(json!({ "mcpServers": [{ "name": "trex_desktop", "status": "pending" }] })));
    claude.reply("mcp_status", None).await;
    lock(&claude.script.answers).remove("mcp_status");
    claude.release("mcp_status");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(outcome(&mut pending).await, Some(true));

    let claude = Claude::open(desktop(None), &["mcp_status"]).await;
    let mut pending = claude.send("hola");
    tokio::time::sleep(Duration::from_secs(22)).await;
    assert_eq!((outcome(&mut pending).await, claude.kills()), (Some(false), vec!["chat-c1".to_string()]));
    assert!(claude.notices().contains("Claude no respondió al comprobar el escritorio."));
}

#[tokio::test(start_paused = true)]
async fn silence_ends_in_a_reason() {
    let claude = Claude::open(planner(), &["initialize", "reload_skills"]).await;
    let (mut pending, mut skills) = (claude.send("hola"), claude.session.clone().refresh_skills());
    assert_eq!((outcome(&mut pending).await, outcome(&mut skills).await), (None, None));
    assert_eq!(claude.requests("reload_skills").len(), 1, "la que ya estaba en marcha vale para todos");
    tokio::time::sleep(Duration::from_secs(16)).await;
    assert_eq!((outcome(&mut pending).await, outcome(&mut skills).await), (Some(false), Some(Err("Claude no respondió al cargar las skills.".into()))));
    assert!(claude.notices().contains("Claude no confirmó la inicialización de la conversación."));
    claude.release("reload_skills");
    assert_eq!(outcome(&mut claude.session.clone().refresh_skills()).await, Some(Ok(())));
}

// --- Cambiar de permisos ----------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn another_scope_opens_another_process_and_the_same_one_does_not() {
    for (from, to, scope, spawns) in [("default", "plan", "observe", 2), ("plan", "bypassPermissions", "full", 2), ("default", "acceptEdits", "qa", 1)] {
        let claude = Claude::open(desktop(Some(from)), &[]).await;
        claude.session.clone().set_mode(to);
        assert!(claude.sent("hola").await);
        claude.assert_bound(scope);
        assert_eq!((claude.spawns().len(), claude.requests("set_permission_mode").len()), (spawns, 2 - spawns), "{from} → {to}");
        assert_eq!(claude.users()[0].0, format!("chat-c{spawns}"));
        if spawns == 2 { assert_eq!(claude.flag(1, "--permission-mode").as_deref(), Some(to)); }
    }
}

#[tokio::test(start_paused = true)]
async fn changing_the_scope_while_it_starts_discards_that_start() {
    let claude = Claude::open(desktop(Some("default")), &["trex_desktop_mcp_config"]).await;
    claude.session.clone().set_mode("plan");
    let mut pending = claude.send("hola");
    settle().await;
    lock(&claude.script.launched).1 = "observe".into();
    for mode in ["qa", "observe"] {
        assert_eq!(claude.spawns().len(), 0);
        claude.resolve("trex_desktop_mcp_config", Ok(json!({ "command": "trex-agent", "args": ["desktop-mcp", "--mode", mode] }))).await;
    }
    assert_eq!((outcome(&mut pending).await, claude.spawns().len()), (Some(true), 1), "el arranque anterior no llega a lanzar nada");
    assert_eq!(claude.backend.args("trex_desktop_mcp_config").iter().map(|args| args.text("mode").to_string()).collect::<Vec<_>>(), ["qa", "observe"]);
    claude.assert_bound("observe");

    let claude = Claude::open(desktop(Some("default")), &["agent_spawn"]).await;
    claude.session.clone().set_mode("plan");
    let mut pending = claude.send("hola");
    settle().await;
    claude.resolve("agent_spawn", Ok(Value::Null)).await;
    assert!(claude.users().is_empty() && claude.requests("initialize").is_empty(), "el proceso anterior no recibe trabajo");
    claude.resolve("agent_spawn", Ok(Value::Null)).await;
    assert_eq!((outcome(&mut pending).await, claude.users()[0].0.as_str()), (Some(true), "chat-c2"));
    claude.assert_bound("observe");
}

#[tokio::test(start_paused = true)]
async fn the_scope_does_not_change_while_claude_works() {
    for written in [false, true] {
        let claude = Claude::open(desktop(Some("default")), if written { &[] } else { &["user"] }).await;
        let mut pending = claude.send("hola");
        settle().await;
        claude.session.clone().set_mode("plan");
        if !written { claude.resolve("user", Ok(Value::Null)).await; }
        assert_eq!(outcome(&mut pending).await, Some(true));
        assert_eq!((claude.state().mode_choice.as_deref(), claude.spawns().len()), (Some("default"), 1));
        assert_eq!(claude.notices(), "Detén la respuesta antes de cambiar los permisos de las herramientas conectadas.");
    }
}

#[tokio::test(start_paused = true)]
async fn a_change_that_claude_reports_retires_the_process_with_the_old_scope() {
    for (from, to, scope) in [("bypassPermissions", "plan", "observe"), ("plan", "bypassPermissions", "full")] {
        for subtype in ["init", "status"] {
            let claude = Claude::open(desktop(Some(from)), &["user"]).await;
            let mut pending = claude.send("viejo");
            settle().await;
            claude.line(json!({ "type": "system", "subtype": subtype, "session_id": "guardada", "permissionMode": to })).await;
            assert_eq!((claude.kills(), outcome(&mut pending).await), (vec!["chat-c1".to_string()], Some(false)));
            claude.release("user");
            assert!(claude.sent("nuevo").await);
            claude.assert_bound(scope);
            assert_eq!((claude.flag(1, "--permission-mode").as_deref(), claude.users()[1].0.as_str(), claude.state().pending_turns), (Some(to), "chat-c2", 1));
            claude.resolve("user", Ok(Value::Null)).await;
            assert_eq!(claude.state().pending_message_ids, [claude.users()[1].1.clone()]);
        }
    }
    for (options, reported) in [(desktop(Some("default")), "acceptEdits"), (desktop(Some("default")), "modo-desconocido"), (options(), "plan")] {
        let claude = Claude::open(options, &[]).await;
        claude.line(json!({ "type": "system", "subtype": "status", "permissionMode": reported })).await;
        assert!(claude.sent("hola").await && claude.kills().is_empty() && claude.spawns().len() == 1, "{reported}");
    }
}

#[tokio::test(start_paused = true)]
async fn connected_tools_wait_until_claude_confirms_its_permissions() {
    let claude = Claude::open(desktop(Some("bypassPermissions")), &["initialize"]).await;
    let mut pending = claude.send("hola");
    assert_eq!((outcome(&mut pending).await, claude.users().len()), (None, 0));
    claude.reply("initialize", None).await;
    assert_eq!((outcome(&mut pending).await, claude.kills().len()), (Some(true), 0));

    let claude = Claude::open(desktop(Some("bypassPermissions")), &["initialize"]).await;
    let mut pending = claude.send("hola");
    claude.reply("initialize", Some("sin conexión")).await;
    assert_eq!((outcome(&mut pending).await, claude.users().len()), (Some(false), 0));
    assert!(claude.notices().contains("No se pudo iniciar Claude Code: sin conexión"));

    for mode in [json!({}), json!({ "current_permission_mode": null }), json!({ "current_permission_mode": "modo-desconocido" })] {
        let claude = Claude::new(desktop(Some("bypassPermissions")), &[]);
        claude.answers("initialize", Ok(mode));
        assert!(!claude.sent("hola").await && claude.users().is_empty());
        assert_eq!(claude.notices(), "Claude no confirmó sus permisos para las herramientas conectadas. Actualiza Claude Code o desactiva esas integraciones en Ajustes.");
    }
}

#[tokio::test(start_paused = true)]
async fn the_permissions_that_claude_confirms_are_the_ones_of_the_next_start() {
    // El perfil le impide el modo elegido: se cierra y el siguiente intento ya pide el que tiene.
    let claude = Claude::new(SessionOptions { args: Some("--restricted".into()), ..desktop(Some("bypassPermissions")) }, &[]);
    claude.answers("initialize", Ok(json!({ "current_permission_mode": "default" })));
    assert!(!claude.sent("hola").await && claude.users().is_empty());
    assert_eq!(claude.kills(), ["chat-c1"]);
    claude.assert_bound("full");
    assert!(claude.sent("hola").await);
    claude.assert_bound("qa");
    assert_eq!((claude.flag(1, "--permission-mode").as_deref(), claude.users()[0].0.as_str()), (Some("default"), "chat-c2"));

    let claude = Claude::new(desktop(Some("default")), &[]);
    claude.answers("initialize", Ok(json!({ "current_permission_mode": "acceptEdits" })));
    for _ in 0..2 { outcome(&mut claude.session.clone().start()).await.expect("no arrancó"); }
    assert_eq!((claude.flag(1, "--permission-mode").as_deref(), claude.kills()), (Some("acceptEdits"), vec!["chat-c1".to_string()]), "solo lo cierra el segundo arranque");
}

#[tokio::test(start_paused = true)]
async fn an_answer_to_an_older_question_does_not_undo_a_newer_choice() {
    // La confirmación del arranque anterior llega después de elegir otro modo.
    let claude = Claude::open(desktop(Some("bypassPermissions")), &["initialize"]).await;
    claude.session.clone().set_mode("plan");
    claude.reply("initialize", None).await;
    assert!(claude.kills().is_empty());
    claude.release("initialize");
    assert!(claude.sent("hola").await);
    claude.assert_bound("observe");
    assert_eq!((claude.flag(1, "--permission-mode").as_deref(), claude.users()[0].0.as_str()), (Some("plan"), "chat-c2"));

    let claude = Claude::open(desktop(Some("acceptEdits")), &["initialize"]).await;
    claude.session.clone().set_mode("default");
    claude.line(json!({ "type": "system", "subtype": "status", "permissionMode": "default" })).await;
    claude.reply("initialize", None).await;
    assert_eq!((claude.state().mode_choice.as_deref(), claude.state().permission_mode.as_deref()), (Some("default"), Some("default")));

    // Un cambio rechazado vuelve al modo de antes, salvo que ya se eligiera otro.
    for newer in [None, Some("plan")] {
        let claude = Claude::open(desktop(Some("default")), &["set_permission_mode"]).await;
        claude.session.clone().set_mode("acceptEdits");
        settle().await;
        if let Some(newer) = newer { claude.session.clone().set_mode(newer); }
        claude.reply("set_permission_mode", Some("no se admite")).await;
        let expected = newer.unwrap_or("default");
        assert_eq!((claude.state().mode_choice.as_deref(), claude.state().permission_mode.as_deref()), (Some(expected), Some(expected)));
        assert_eq!(claude.notices().contains("No se pudo cambiar el modo de permisos: no se admite"), newer.is_none());
        outcome(&mut claude.session.clone().start()).await.expect("no arrancó");
        assert_eq!(claude.flag(1, "--permission-mode").as_deref(), Some(expected));
    }
}

// --- Permisos de cada herramienta ------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_planner_only_approves_what_reads() {
    let chrome = |tool: &str| json!(format!("mcp__trex_chrome__{tool}"));
    for tool in ["Write", "Edit", "MultiEdit", "NotebookEdit", "Bash", "Task", "mcp__otro__write", "Desconocida", "", "ExitPlanMode", "mcp__trex_team__trex_delegate_task"].map(Value::from)
        .into_iter().chain(["navigate", "click", "type", "handle_dialog", "lab_open", "lab_act", "lab_run", "lab_close"].map(chrome)).chain([json!(["Read"]), json!({ "toString": "Read" })]) {
        for remember in [false, true] {
            let claude = Claude::open(planner(), &[]).await;
            assert_eq!(claude.ask(tool.clone()).await.state, Decision::Denied, "{tool}");
            // Un intento de aprobarla que ya venía de camino.
            claude.decide(true, remember).await;
            let answers = claude.answered("permiso");
            assert!(answers.len() == 2 && answers.iter().all(|answer| answer["behavior"] == "deny" && answer.get("updatedPermissions").is_none()), "{tool}");
            assert_eq!(claude.card().unwrap().state, Decision::Denied);
        }
    }
    for tool in ["Read", "Glob", "Grep", "LS", "NotebookRead", "WebSearch", "WebFetch", "TaskCreate", "TaskList", "mcp__trex_apps__github_prs", "mcp__trex_a11y__a11y_screenshot",
        "mcp__trex_desktop__desktop_screenshot"].map(Value::from).into_iter().chain(["tabs_list", "read_page", "screenshot", "lab_read", "lab_check"].map(chrome)) {
        let claude = Claude::open(planner(), &[]).await;
        assert_eq!((claude.ask(tool.clone()).await.state, claude.answered("permiso").len()), (Decision::Pending, 0), "{tool}");
        claude.decide(true, true).await;
        assert_eq!(claude.answered("permiso"), [json!({ "behavior": "allow", "updatedInput": { "file_path": "a" } })], "{tool}");
    }
    let claude = Claude::open(planner(), &[]).await;
    claude.ask(json!("Read")).await;
    claude.decide(false, true).await;
    assert_eq!((claude.card().unwrap().state, claude.answered("permiso")[0].text("behavior")), (Decision::Denied, "deny"));
}

#[tokio::test(start_paused = true)]
async fn a_planner_cannot_be_unlocked() {
    let claude = Claude::open(SessionOptions { mode: Some("bypassPermissions".into()), desktop_enabled: true, ..planner() }, &[]).await;
    claude.session.configure(&mut |options| (options.planning_only, options.mode) = (false, Some("bypassPermissions".into())));
    claude.session.clone().set_mode("bypassPermissions");
    assert_eq!(claude.ask(json!("Write")).await.state, Decision::Denied);
    assert_eq!((claude.state().permission_mode.as_deref(), claude.state().mode_choice.as_deref()), (Some("plan"), Some("plan")));
    claude.assert_bound("observe");
    assert!(claude.sent("hola").await);
    // Si Claude deja el modo plan por su cuenta, no se le manda nada más.
    claude.line(json!({ "type": "system", "subtype": "status", "permissionMode": "default" })).await;
    assert_eq!(claude.requests("interrupt").len(), 1);
    assert!(!claude.sent("otra cosa").await);
    assert!(claude.notices().contains("Claude abandonó el modo plan") && claude.notices().contains("Claude no confirmó el modo plan."));
}

#[tokio::test(start_paused = true)]
async fn a_team_opens_its_own_tools_to_its_planner() {
    let team = Some(crate::session::TeamBinding { id: "equipo".into(), epoch: "1".into() });
    let claude = Claude::new(SessionOptions { team, ..planner() }, &[]);
    claude.answers("agent_team_mcp_config", Ok(json!({ "command": "trex", "args": ["team"] })));
    claude.session.clone().show();
    settle().await;
    assert_eq!(claude.ask(json!("mcp__trex_team__trex_delegate_task")).await.state, Decision::Pending);
    assert_eq!(claude.spawns()[0]["env"].text("CLAUDE_AUTO_BACKGROUND_TASKS"), "0");
}

#[tokio::test(start_paused = true)]
async fn an_ordinary_chat_remembers_permissions_and_accepts_everything_when_told() {
    let claude = Claude::open(options(), &[]).await;
    let card = claude.ask(json!("Write")).await;
    claude.decide(true, true).await;
    assert_eq!(claude.answered("permiso")[0]["updatedPermissions"], json!(card.suggestions));

    for (mode, tool, asks) in [("bypassPermissions", "Bash", false), ("bypassPermissions", "ExitPlanMode", true), ("default", "mcp__trex_inbox__trex_update_tasks", false),
        ("default", "mcp__trex_inbox__trex_claim", false), ("default", "mcp__trex_inbox__otra", true)] {
        let claude = Claude::open(SessionOptions { mode: Some(mode.into()), ..options() }, &[]).await;
        claude.line(json!({ "type": "control_request", "request_id": "permiso", "request": { "subtype": "can_use_tool", "tool_name": tool, "input": {} } })).await;
        assert_eq!((claude.card().is_some(), claude.answered("permiso").len()), (asks, usize::from(!asks)), "{tool}");
    }
}

// --- Durante un turno y la cola --------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn input_during_a_turn_travels_with_its_images_and_shares_the_result() {
    let correction = || Outgoing { text: "mejor en azul".into(), images: vec![OutgoingImage { media_type: "image/png".into(), data: "AAAA".into() }], ..Outgoing::default() };
    let claude = Claude::open(options(), &[]).await;
    assert_eq!(outcome(&mut claude.session.clone().steer(correction())).await, Some(Delivery::Defer), "sin turno no hay a qué sumarse");
    assert!(claude.sent("píntalo").await);
    assert_eq!(outcome(&mut claude.session.clone().steer(correction())).await, Some(Delivery::Accepted));
    let users = claude.users();
    assert_eq!((users.len(), users[1].2[1]["source"].text("data"), users[1].2[2].text("text")), (2, "AAAA", "mejor en azul"));
    claude.result(&[users[0].1.clone(), users[1].1.clone()]).await;
    assert_eq!((claude.state().pending_turns, claude.requests("interrupt").len()), (0, 0));
    assert_eq!(outcome(&mut claude.session.clone().steer(correction())).await, Some(Delivery::Defer));
}

#[tokio::test(start_paused = true)]
async fn the_queue_goes_as_a_turn_and_is_only_confirmed_when_claude_takes_it() {
    let receipt = json!({ "messages": [], "receipt": { "id": "r1", "messages": [{ "id": "q1", "text": "en cola", "previews": ["vista"] }] } });
    for (answer, write, delivered, acks) in [(&receipt, Ok(Value::Null), true, 1), (&receipt, Err("tubería rota"), false, 0), (&json!({}), Ok(Value::Null), true, 0)] {
        let claude = Claude::open(options(), &[]).await;
        claude.answers("message_queue_read", Ok(answer.clone()));
        claude.answers("user", write);
        assert_eq!(claude.sent(INBOX_WAKE).await, delivered);
        assert_eq!((claude.backend.count("message_queue_ack"), claude.users().len()), (acks, usize::from(answer["receipt"].is_object())));
        if acks == 0 { continue; }
        let content = claude.users()[0].2.to_string();
        assert!(content.contains("Recibo: r1. Procesa este recibo una sola vez.") && content.contains("en cola") && !content.contains("vista"));
        let state = claude.state();
        let shown = state.items.iter().find_map(ChatItem::as_user).unwrap();
        assert_eq!((shown.text.as_str(), shown.previews.as_slice()), ("en cola", ["vista".to_string()].as_slice()));
    }
}
