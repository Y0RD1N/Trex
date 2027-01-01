//! Repite con Rust los guiones de un grupo (una sala o un equipo): `tests/reference/room`, `tests/reference/team`.
//!
//! El grupo es el de verdad y sus conversaciones son [`FakeMember`], sesiones simuladas que hacen lo mismo que las de
//! `scripts/motor/miembro.mjs`; los comandos de Trex los contesta [`Trex`], como en `scripts/motor/grupo.mjs`. Para
//! usarlo basta con `support::group::run_all("room", |context, saved| …)`. `CASO` y `TRAZA`, como en los demás.
use std::cell::Cell;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tokio::time::Instant;
use trex_engine::backend::BoxFuture;
use trex_engine::chat::{ChatItem, ChatState, Decision, ProcessState, QuestionChoice, Tone};
use trex_engine::group::{GroupContext, GroupSession};
use trex_engine::launch::Launcher;
use trex_engine::process::run_now;
use trex_engine::queue::{deliver_inbox, dispatch_queued_message, message_queue_id, ChatQueue, INBOX_WAKE};
use trex_engine::session::{Delivery, Outgoing, Setup, SessionExtras, UsageReading};
use trex_engine::{AgentEvent, Backend, ChatSession, Failure, Provider, SessionEvent, SessionOptions};

use super::assistant::settle;
use super::compare::{Call, Comparison, Difference};
use super::team::Journal;
use super::{apply_changes, calls, folder, outgoing, read, received, Results};

/// Vueltas que se dan a las tareas para que el grupo se quede quieto.
const TURNS: usize = 200;
/// Los ajustes que una sesión abierta sigue mientras vive.
const LIVE: [&str; 3] = ["worktreeRoot", "integrations", "autoCompact"];

fn text(value: &Value) -> String { value.as_str().unwrap_or_default().to_string() }
fn parsed<T: DeserializeOwned>(value: Value, what: &str) -> T { serde_json::from_value(value).unwrap_or_else(|error| panic!("{what}: {error}")) }

/// Un caso cambia solo lo que nombra; las listas, enteras.
fn merged(base: &Value, change: &Value) -> Value {
    let (Value::Object(base), Value::Object(change)) = (base, change) else { return change.clone() };
    let mut all = base.clone();
    for (key, value) in change { all.insert(key.clone(), base.get(key).map_or_else(|| value.clone(), |old| merged(old, value))); }
    Value::Object(all)
}

/// La respuesta número `turn` de una lista; la última se repite.
fn nth(answers: &Value, turn: usize) -> Value {
    match answers { Value::Array(list) => list.get(turn).or(list.last()).cloned().unwrap_or_default(), one => one.clone() }
}

// --- Trex ------------------------------------------------------------------------------------------------

/// Los comandos de Trex. Las colas, las entregas y el reparto de un equipo funcionan solos; lo que diga el guion tiene preferencia.
pub struct Trex { this: Weak<Self>, start: u64, origin: Instant, uuids: AtomicU64, inner: Mutex<Store> }

#[derive(Default)]
struct Store {
    calls: Vec<Call>,
    /// Lo que pidió el grupo a cada miembro: `[miembro, método, argumentos]`.
    members: Vec<Value>,
    answers: Value,
    answered: HashMap<String, usize>,
    queues: HashMap<String, Value>,
    handoffs: HashMap<String, Value>,
    journal: Journal,
    receipts: usize,
    dispatches: usize,
    prepared: usize,
}

fn list(value: &mut Value) -> &mut Vec<Value> {
    if !value.is_array() { *value = json!([]); }
    value.as_array_mut().expect("acaba de serlo")
}

fn position(messages: &Value, id: &Value) -> Option<usize> { messages.as_array()?.iter().position(|message| message["id"] == *id) }

impl Store {
    fn queue(&mut self, command: &str, args: &Value) -> Result<Value, Failure> {
        let Self { queues, receipts, dispatches, .. } = self;
        let queue = queues.entry(text(&args["queueId"])).or_insert_with(|| json!({ "receipt": null }));
        for key in ["messages", "outbox"] { list(&mut queue[key]); }
        match command {
            "enqueue" => if position(&queue["messages"], &args["message"]["id"]).is_none() { list(&mut queue["messages"]).push(args["message"].clone()); },
            "remove" => list(&mut queue["messages"]).retain(|message| message["id"] != args["messageId"]),
            "read" => if queue["receipt"].is_null() && !list(&mut queue["messages"]).is_empty() {
                *receipts += 1;
                queue["receipt"] = json!({ "id": format!("receipt-{receipts}"), "messages": queue["messages"].take() });
            },
            "ack" => if queue["receipt"]["id"] == args["receiptId"] { queue["receipt"] = Value::Null; },
            "update" => {
                let at = position(&queue["messages"], &args["messageId"]).filter(|at| queue["messages"][at]["text"] == args["expectedText"]).ok_or("El mensaje ha cambiado.")?;
                queue["messages"][at]["text"] = args["text"].clone();
            }
            "claim_direct" => {
                let at = position(&queue["messages"], &args["messageId"]).filter(|_| queue["outbox"] == json!([])).ok_or("El mensaje ya no está disponible.")?;
                let message = list(&mut queue["messages"]).remove(at);
                let predecessors: Vec<Value> = list(&mut queue["messages"])[..at].iter().map(|message| message["id"].clone()).collect();
                *dispatches += 1;
                list(&mut queue["outbox"]).push(json!({ "id": format!("direct-{dispatches}"), "message": message, "predecessors": predecessors }));
            }
            "ack_direct" => list(&mut queue["outbox"]).retain(|entry| entry["id"] != args["dispatchId"]),
            "restore_direct" => if let Some(at) = position(&queue["outbox"], &args["dispatchId"]) {
                let entry = list(&mut queue["outbox"]).remove(at);
                let before = |message: &Value| entry["predecessors"].as_array().is_some_and(|ids| ids.contains(&message["id"]));
                let messages = list(&mut queue["messages"]);
                let after = messages.iter().rposition(before).map_or(0, |at| at + 1);
                messages.insert(after, entry["message"].clone());
            },
            _ => {}
        }
        if queue["messages"].is_null() { queue["messages"] = json!([]); }
        Ok(queue.clone())
    }

    fn handoff(&self, id: &str, now: u64) -> Result<Value, Failure> {
        let source = self.handoffs.get(id).ok_or("No se encontró la entrega.")?;
        let base = json!({ "id": id, "createdAt": now, "sourceLabel": "Claude 1", "sourceProvider": "claude", "sourceSessionId": "t-0", "cwd": "/srv/tienda" });
        let mut handoff = merged(&base, source);
        if let Some(git) = source["git"].as_str().filter(|git| *git != "none") {
            handoff["content"] = json!(format!("{}\n\n---\n## Estado del proyecto capturado por TREX\n\nEstado de Git ({git})", text(&source["content"])));
        }
        if let Some(fields) = handoff.as_object_mut() { fields.remove("git"); }
        handoff["truncated"] = json!(false);
        Ok(handoff)
    }

    fn run(&mut self, command: &str, args: &Value, now: u64) -> Result<Value, Failure> {
        match command {
            "prepare_handoff" => {
                self.prepared += 1;
                let id = format!("handoff-{}", self.prepared);
                self.handoffs.insert(id.clone(), args.clone());
                self.handoff(&id, now)
            }
            "load_handoff" => self.handoff(&text(&args["id"]), now),
            team if team.starts_with("agent_team_") => self.journal.run(&team[11..], args, now).map_err(Failure::from),
            _ => match command.strip_prefix("message_queue_") { Some(command) => self.queue(command, args), None => Err(format!("Sin simular: {command}").into()) },
        }
    }
}

impl Trex {
    fn new(spec: &Value) -> Arc<Self> {
        let map = |value: &Value| value.as_object().into_iter().flatten().map(|(key, value)| (key.clone(), value.clone())).collect();
        let start = spec["clock"]["start"].as_u64().unwrap_or_default();
        let store = Store { answers: spec["backend"].clone(), queues: map(&spec["queues"]), handoffs: map(&spec["handoffs"]), journal: Journal::new(&spec["journal"], start), ..Store::default() };
        Arc::new_cyclic(|this| Self { this: this.clone(), start, origin: Instant::now(), uuids: AtomicU64::new(0), inner: Mutex::new(store) })
    }

    fn inner(&self) -> MutexGuard<'_, Store> { self.inner.lock().unwrap() }

    /// Algo que mirar desde la última vez.
    fn activity(&self) -> usize { let inner = self.inner(); inner.calls.len() + inner.members.len() }

    fn log(&self, member: &str, method: &str, args: Option<Value>) {
        self.inner().members.push(Value::Array([json!(member), json!(method)].into_iter().chain(args).collect()));
    }

    /// Desde ahora, estos comandos contestan otra cosa.
    fn answer(&self, changes: &Value) {
        let mut inner = self.inner();
        inner.answers = merged(&if inner.answers.is_null() { json!({}) } else { inner.answers.take() }, changes);
        for command in changes.as_object().into_iter().flatten().map(|(command, _)| command) {
            inner.answers[command] = changes[command].clone();
            inner.answered.remove(command);
        }
    }

    fn finish(&self, answer: &Value, command: &str, args: &Value) -> Result<Value, Failure> {
        if let Some(error) = answer.get("error") { return Err(Failure(error.clone())); }
        match answer.get("result") { Some(result) => Ok(result.clone()), None => self.inner().run(command, args, self.now()) }
    }
}

impl Backend for Trex {
    fn call(&self, command: &str, args: Value) -> BoxFuture<Result<Value, Failure>> {
        // Las sesiones son simuladas: un proceso solo puede ser el que lee la cuota de una cuenta (`spawn_agent`).
        if ["agent_write", "agent_kill"].contains(&command) { return Box::pin(async { Ok(Value::Null) }); }
        let answer = {
            let mut inner = self.inner();
            inner.calls.push((command.into(), args.clone()));
            let turn = inner.answered.entry(command.into()).or_default();
            *turn += 1;
            let turn = *turn - 1;
            nth(&inner.answers[command], turn)
        };
        let Some(delay) = answer["delay"].as_u64() else {
            let result = self.finish(&answer, command, &args);
            return Box::pin(async move { tokio::task::yield_now().await; result });
        };
        let (this, command) = (self.this.upgrade().expect("sigue abierto"), command.to_string());
        let answered = tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(delay)).await; this.finish(&answer, &command, &args) });
        Box::pin(async move { answered.await.unwrap_or_else(|_| Err("El guion terminó.".into())) })
    }

    /// Dice las líneas de `agent_spawn` en `backend`; sin ellas, no arranca. Solo sirve a quien lee la cuota de una cuenta.
    fn spawn_agent(&self, _request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> {
        let said = self.inner().answers["agent_spawn"].as_array().map(|lines| lines.iter().for_each(|line| { let _ = events.send(AgentEvent::Line(line.to_string())); }));
        Box::pin(async move { said.ok_or_else(|| "Un grupo no arranca procesos.".into()) })
    }

    fn now(&self) -> u64 { self.start + self.origin.elapsed().as_millis() as u64 }
    fn uuid(&self) -> String { format!("00000000-0000-4000-8000-{:012}", self.uuids.fetch_add(1, Ordering::Relaxed) + 1) }
}

// --- Las sesiones -----------------------------------------------------------------------------------------

/// Una conversación simulada: arranca al enseñarla, apunta en su hilo lo que le mandan y ocupa el turno.
pub struct FakeMember {
    this: Weak<Self>,
    name: String,
    provider: Provider,
    trex: Arc<Trex>,
    /// Qué contesta a cada método, y cuántas veces ha contestado ya cada miembro, aunque se abra otra vez.
    script: Value,
    answered: Arc<Mutex<HashMap<String, usize>>>,
    options: Mutex<SessionOptions>,
    state: Mutex<ChatState>,
    changes: watch::Sender<u64>,
    queue: Arc<ChatQueue>,
    events: UnboundedSender<SessionEvent>,
    shown: AtomicBool,
    completions: AtomicUsize,
}

/// Lo que contesta un método: el valor, si no falla, y cuándo.
struct Answer { value: Option<Value>, done: BoxFuture<Result<Value, String>> }

/// Con qué se abre una sesión, sin lo que está apagado.
fn opened(options: &SessionOptions) -> Value {
    json!(options).as_object().into_iter().flatten().filter(|(_, value)| !value.is_null() && **value != json!(false)).map(|(key, value)| (key.clone(), value.clone())).collect()
}

impl FakeMember {
    fn change(&self, change: impl FnOnce(&mut ChatState)) {
        change(&mut self.state.lock().unwrap());
        self.changes.send_modify(|version| *version += 1);
    }

    fn log(&self, method: &str, args: Value) { self.trex.log(&self.name, method, Some(args)); }
    fn mark(&self, method: &str) { self.trex.log(&self.name, method, None); }

    /// La próxima respuesta de `method`. En el guion, `true` es lo mismo que `{ "ok": true }`.
    fn take(&self, method: &str) -> Value {
        let mut answered = self.answered.lock().unwrap();
        let turn = answered.entry(format!("{}.{method}", self.name)).or_default();
        *turn += 1;
        match nth(&self.script["answers"][method], *turn - 1) { answer @ (Value::Null | Value::Object(_)) => answer, value => json!({ "ok": value }) }
    }

    fn answer_to(&self, method: &str, fallback: Value) -> Answer {
        let answer = self.take(method);
        let result = match answer.get("error") { Some(error) => Err(text(error)), None => Ok(answer.get("ok").cloned().unwrap_or(fallback)) };
        let (value, delay) = (result.clone().ok(), answer["delay"].as_u64());
        let Some(delay) = delay else { return Answer { value, done: Box::pin(async move { result }) } };
        let waited = tokio::spawn(tokio::time::sleep(Duration::from_millis(delay)));
        Answer { value, done: Box::pin(async move { let _ = waited.await; result }) }
    }

    fn issue(&self, text: &str, images: usize, previews: &[String]) {
        let id = self.trex.uuid();
        let item = parsed(json!({ "kind": "user", "id": id, "text": text, "images": images, "previews": previews }), "mensaje");
        self.change(|state| { state.items.push(item); state.pending_turns += 1; state.pending_message_ids.push(id); });
    }

    fn launch(&self) {
        self.change(|state| { state.process = ProcessState::Ready; state.exit_code = None; });
        let _ = self.events.send(SessionEvent::Running);
    }

    fn deliver(&self, method: &str) -> BoxFuture<bool> {
        self.mark("deliverQueued");
        let (Answer { value, done }, this) = (self.answer_to(method, json!(true)), self.this.upgrade().expect("sigue abierta"));
        run_now(async move {
            let sent = deliver_inbox(&this.queue.clone(), |delivery| {
                if value == Some(json!(true)) { this.issue(&delivery.display, delivery.images.len(), &delivery.previews); }
                async move { done.await.map(|value| value == true).map_err(Failure::from) }
            }, || true, |_| ()).await;
            sent.unwrap_or(false)
        })
    }

    fn deliver_message(&self, method: &str, message: Outgoing) -> BoxFuture<bool> {
        if message.text == INBOX_WAKE { return self.deliver(method); }
        let Outgoing { text, images, previews, display } = &message;
        self.log(method, json!({ "text": text, "images": images, "previews": previews, "display": display }));
        let Answer { value, done } = self.answer_to(method, json!(true));
        if value == Some(json!(true)) { self.issue(display.as_ref().unwrap_or(text), images.len(), previews); }
        Box::pin(async move { done.await.is_ok_and(|value| value == true) })
    }

    fn done(&self, method: &str) -> BoxFuture<Result<(), String>> {
        let done = self.answer_to(method, Value::Null).done;
        Box::pin(async move { done.await.map(|_| ()) })
    }

    /// Lo que hace el asistente: un cambio de estado, un turno que termina, el proceso que se cae.
    fn perform(&self, step: &Value) {
        let has = |key: &str| step.get(key).is_some();
        if ["state", "items", "end", "exit"].into_iter().any(has) {
            self.change(|state| {
                if has("state") { *state = parsed(merged(&json!(state), &step["state"]), "estado del miembro"); }
                for item in step["items"].as_array().into_iter().flatten() {
                    let item: ChatItem = parsed(item.clone(), "elemento");
                    match state.items.iter_mut().find(|known| known.id() == item.id()) { Some(known) => *known = item, None => state.items.push(item) }
                }
                if has("end") {
                    let pending = std::mem::take(&mut state.pending_message_ids);
                    let from = state.items.iter().position(|item| pending.iter().any(|id| id == item.id())).unwrap_or(state.items.len());
                    let output = |item: &&ChatItem| ["text", "thinking", "tool", "permission"].iter().any(|kind| json!(item)["kind"] == *kind);
                    let items: Vec<&str> = state.items[from..].iter().filter(output).map(|item| item.id()).collect();
                    let turn = self.completions.fetch_add(1, Ordering::Relaxed) + 1;
                    let completion = json!({ "id": format!("turn-{turn}"), "status": step["end"], "messageIds": pending, "itemIds": items });
                    (state.last_completion, state.pending_turns) = (Some(parsed(completion, "final del turno")), 0);
                }
                if has("exit") { (state.process, state.exit_code) = (ProcessState::Exited, step["exit"].as_i64().map(|code| code as i32)); }
            });
        }
        if has("exit") { let _ = self.events.send(SessionEvent::Exited(step["exit"].as_i64().map(|code| code as i32))); }
        if step["running"] == true { self.launch(); }
        if has("queue") { drop(self.queue.load()); }
    }
}

impl ChatSession for FakeMember {
    fn provider(&self) -> Provider { self.provider }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(&self.state.lock().unwrap()); }
    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }

    fn extras(&self) -> SessionExtras {
        let extras = &self.script["extras"];
        let (setup, usage) = (&extras["setup"], &extras["usageControls"]);
        SessionExtras {
            modes: parsed(extras["modes"].clone(), "modos"),
            setup: setup.is_object().then(|| Setup {
                busy: setup["busy"] == true, description: text(&setup["description"]),
                actions: setup["actions"].as_array().into_iter().flatten().map(|action| text(&action["label"])).collect(),
            }),
            usage: usage.is_object().then(|| UsageReading { loading: usage["loading"] == true, error: usage["error"].as_str().map(str::to_string) }),
            supports_compact: extras["supportsCompact"].as_bool(),
        }
    }

    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) {
        let mut options = self.options.lock().unwrap();
        let before = json!(*options);
        change(&mut options);
        let after = json!(*options);
        let changed: Value = LIVE.into_iter().filter(|key| before[key] != after[key]).map(|key| (key.to_string(), after[key].clone())).collect();
        if changed != json!({}) { self.log("configure", changed); }
    }

    fn show(self: Arc<Self>) {
        if self.shown.swap(true, Ordering::Relaxed) { return; }
        self.mark("show");
        if self.script["start"] != false { self.launch(); }
    }

    fn start(self: Arc<Self>) -> BoxFuture<()> {
        self.mark("start");
        let Answer { value, done } = self.answer_to("start", Value::Null);
        if value.is_some() { self.launch(); }
        Box::pin(async move { let _ = done.await; })
    }

    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.deliver_message("send", message) }
    fn send_now(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.deliver_message("sendNow", message) }
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { self.deliver("send") }

    fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> {
        self.log("steer", json!({ "text": message.text, "images": message.images, "previews": message.previews }));
        let done = self.answer_to("steer", json!("accepted")).done;
        Box::pin(async move { parsed(done.await.unwrap_or_else(|_| json!("uncertain")), "entrega") })
    }

    fn edit(self: Arc<Self>, id: String, message: Outgoing) -> BoxFuture<Result<(), String>> {
        self.log("edit", json!({ "item": id, "text": message.text, "images": message.images, "previews": message.previews }));
        self.done("edit")
    }

    fn reset(self: Arc<Self>) { self.mark("reset"); }

    fn run_command(self: Arc<Self>, name: &str, args: &str) -> bool {
        self.log("runCommand", json!({ "name": name, "args": args }));
        self.take("runCommand")["ok"] != false
    }

    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.mark("refreshSkills"); self.done("refreshSkills") }
    fn recover(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.mark("recover"); self.done("recover") }
    fn notice(&self, tone: Tone, text: &str) { self.log("notice", json!({ "tone": tone, "text": text })); }
    fn interrupt(self: Arc<Self>) { self.mark("interrupt"); }

    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) {
        self.log("answer", json!({ "item": item, "allowed": allowed, "remember": remember, "choices": choices }));
        self.change(|state| for known in &mut state.items {
            if let ChatItem::Permission(card) = known { if card.id == item { card.state = if allowed { Decision::Allowed } else { Decision::Denied }; } }
        });
    }

    fn set_mode(self: Arc<Self>, mode: &str) {
        self.log("setMode", json!({ "mode": mode }));
        if self.options.lock().unwrap().planning_only { return; }
        self.change(|state| (state.mode_choice, state.permission_mode) = (Some(mode.into()), Some(mode.into())));
    }

    fn set_model(self: Arc<Self>, model: &str) {
        self.log("setModel", json!({ "model": model }));
        self.change(|state| state.model_choice = Some(model.into()));
    }

    fn set_effort(self: Arc<Self>, effort: &str) {
        self.log("setEffort", json!({ "effort": effort }));
        self.change(|state| (state.effort, state.effort_choice) = (Some(effort.into()), Some(effort.into())));
    }

    fn set_fast(self: Arc<Self>, fast: bool) {
        self.log("setFast", json!({ "fast": fast }));
        self.change(|state| (state.fast, state.fast_choice) = (fast, Some(fast)));
    }

    fn close(self: Arc<Self>) { self.mark("close"); }
}

/// Los miembros que se abrieron, en orden: el que vale es el último de cada nombre.
#[derive(Clone)]
struct Members { spec: Value, group: String, trex: Arc<Trex>, opened: Arc<Mutex<Vec<Arc<FakeMember>>>>, answered: Arc<Mutex<HashMap<String, usize>>> }

impl Members {
    /// El miembro al que pertenece una sesión: su id es el del grupo y el suyo.
    fn name_of(&self, session: &str) -> String {
        let own = session.strip_prefix(&format!("{}-", self.group)).unwrap_or(session);
        let names = self.spec.as_object().into_iter().flatten().map(|(name, _)| name.as_str());
        names.filter(|name| own == *name || own.starts_with(&format!("{name}-"))).max_by_key(|name| name.len()).unwrap_or(own).to_string()
    }

    fn open(&self, options: SessionOptions, events: UnboundedSender<SessionEvent>) -> Arc<FakeMember> {
        let name = self.name_of(&options.session_id);
        let (script, again) = (self.spec[&name].clone(), self.find(&name).is_some());
        self.trex.log(&name, "open", Some(opened(&options)));
        let start = json!(ChatState::new(options.mode.as_deref(), options.model.as_deref(), options.effort.as_deref(), options.fast));
        let own = &script[if again { "reopened" } else { "state" }];
        let state = Mutex::new(parsed(if own.is_null() { start } else { merged(&start, own) }, "estado del miembro"));
        let queue = ChatQueue::new(self.trex.clone(), message_queue_id(options.queue_id.as_deref().unwrap_or(&options.session_id)));
        drop(queue.load());
        let member = Arc::new_cyclic(|this| FakeMember {
            this: this.clone(), name, trex: self.trex.clone(), answered: self.answered.clone(), queue, events,
            provider: if script["provider"].is_null() { Provider::Claude } else { parsed(script["provider"].clone(), "proveedor") },
            script, state, options: Mutex::new(options), changes: watch::Sender::default(), shown: AtomicBool::new(false), completions: AtomicUsize::new(0),
        });
        self.opened.lock().unwrap().push(member.clone());
        member
    }

    fn find(&self, name: &str) -> Option<Arc<FakeMember>> { self.opened.lock().unwrap().iter().rfind(|member| member.name == name).cloned() }
}

// --- El guion ---------------------------------------------------------------------------------------------

/// Ejecuta todos los casos de `kind` (`room`, `team`) y falla con la primera diferencia de cada uno.
pub fn run_all<T: GroupSession + 'static>(kind: &str, create: impl Fn(GroupContext, &Value) -> Option<Arc<T>>) {
    let filter = std::env::var("CASO").unwrap_or_default();
    let mut files: Vec<_> = std::fs::read_dir(folder().join(kind)).expect("faltan los casos de referencia").map(|file| file.unwrap().path()).collect();
    files.sort();
    let defaults = read(folder().join(kind).join("defaults.json"));
    let cases: Vec<Value> = files.into_iter().filter(|path| path.extension().is_some_and(|kind| kind == "json") && !path.ends_with("defaults.json"))
        .map(|path| merged(&defaults, &read(path))).filter(|case| format!("{kind}/{}", text(&case["name"])).contains(&filter)).collect();
    assert!(!cases.is_empty(), "Ningún caso de {kind} contiene «{filter}».");
    let failures: Vec<String> = cases.iter().filter_map(|case| run_case(kind, case, &create).err()).collect();
    assert!(failures.is_empty(), "\n{} de {} casos no hacen lo mismo:\n\n{}\n", failures.len(), cases.len(), failures.join("\n\n"));
}

fn run_case<T: GroupSession + 'static>(kind: &str, case: &Value, create: &dyn Fn(GroupContext, &Value) -> Option<Arc<T>>) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().expect("tokio");
    let at = Cell::new(0);
    let difference = match catch_unwind(AssertUnwindSafe(|| runtime.block_on(play(kind, case, create, &at)))) {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(difference)) => difference.to_string(),
        Err(panic) => format!("  se interrumpió: {}", panic.downcast_ref::<String>().cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string())).unwrap_or_else(|| "sin mensaje".into())),
    };
    let steps = case["steps"].as_array().map_or(0, Vec::len);
    let action: String = case["steps"][at.get()].to_string().chars().take(160).collect();
    Err(format!("{kind}/{}, paso {} de {steps}: {action}\n{difference}", text(&case["name"]), at.get() + 1))
}

/// Un caso guardado, con lo común a los de su tipo.
pub fn case(kind: &str, name: &str) -> Value { merged(&read(folder().join(kind).join("defaults.json")), &read(folder().join(kind).join(format!("{name}.json")))) }

/// Abre el grupo de un caso, con sus sesiones simuladas, y devuelve quien lo maneja y sus avisos.
pub fn open<T: GroupSession + 'static>(case: &Value, create: impl Fn(GroupContext, &Value) -> Option<Arc<T>>) -> (Player<T>, UnboundedReceiver<SessionEvent>) {
    let (trex, chat, saved) = (Trex::new(case), &case["chat"], &case["saved"]);
    let members = Members { spec: case["members"].clone(), group: text(&saved["id"]), trex: trex.clone(), opened: Arc::default(), answered: Arc::default() };
    let (sender, events) = unbounded_channel();
    let opening = members.clone();
    let context = GroupContext {
        launcher: Launcher::new(trex.clone()),
        open_session: Arc::new(move |_, _, options, events| Some(opening.open(options, events) as Arc<dyn ChatSession>)),
        options: parsed(merged(&json!({ "sessionId": chat["sessionId"], "cwd": chat["cwd"] }), &chat["settings"]), "opciones"),
        project_id: text(&chat["projectId"]), project_name: text(&chat["projectName"]), title: text(&chat["title"]), events: sender,
    };
    let session = create(context, saved).expect("el grupo no se pudo abrir");
    (Player { session, members, trex, results: Results::default() }, events)
}

async fn play<T: GroupSession + 'static>(kind: &str, case: &Value, create: &dyn Fn(GroupContext, &Value) -> Option<Arc<T>>, at: &Cell<usize>) -> Result<(), Difference> {
    let (player, mut events) = open(case, create);
    settle(TURNS).await;
    let (steps, trace) = (case["steps"].as_array().expect("pasos"), std::env::var("TRAZA").is_ok());
    let expected = case["expected"].as_array().filter(|list| list.len() == steps.len()).expect("el caso está sin grabar: node scripts/motor/grabar.mjs");
    let (mut comparison, mut parts, mut said) = (Comparison::default(), json!({ "saved": {}, "state": {}, "queue": {}, "view": {}, "extras": {} }), 0);
    let (changes, queue_changes) = (player.session.changes(), player.session.queue().changes());
    let (mut before, mut versions) = (player.shown(), (*changes.borrow(), *queue_changes.borrow()));
    for (index, (step, expected)) in steps.iter().zip(expected).enumerate() {
        at.set(index);
        player.advance(case["clock"]["step"].as_u64().unwrap_or_default()).await;
        player.perform(step).await;
        settle(TURNS).await;
        let (made, asked) = { let mut inner = player.trex.inner(); (std::mem::take(&mut inner.calls), Value::Array(std::mem::take(&mut inner.members))) };
        let results = Value::Array(std::mem::take(&mut *player.results.lock().unwrap()));
        let now = player.shown();
        let heard = &now["said"];
        let message = if heard["id"].as_u64().unwrap_or_default() > said { json!([heard["text"]]) } else { json!([]) };
        said = heard["id"].as_u64().unwrap_or(said);
        if trace { eprintln!("--- {kind}/{} · paso {}: {step}\n  llamadas: {made:#?}\n  miembros: {asked:#}\n  resultados: {results}\n  mensajes: {message}\n  ahora: {now:#}", text(&case["name"]), index + 1); }
        let nothing = json!([]);
        let wanted = |key: &str| expected.get(key).unwrap_or(&nothing);
        comparison.values("miembros", wanted("members"), &asked, true)?;
        comparison.calls(&calls(wanted("calls")), &made)?;
        comparison.values("resultado", wanted("results"), &results, false)?;
        // Un chat cerrado ya no se ve: da igual cómo quede por dentro.
        if steps[..=index].iter().any(|step| step["do"] == "close") { continue; }
        // Un mensaje nuevo sustituye al anterior si nadie ha mirado entre medias.
        comparison.values("mensajes", &json!(wanted("said").as_array().and_then(|all| all.last()).into_iter().collect::<Vec<_>>()), &message, false)?;
        comparison.values("avisos", wanted("events"), &received(&mut events), false)?;
        for part in ["saved", "state", "queue", "view", "extras"] {
            apply_changes(&mut parts[part], &expected[part]);
            comparison.values(part, &parts[part], &now[part], false)?;
            // Quien sigue al grupo solo vuelve a mirar si se le avisa.
            let silent = if part == "queue" { versions.1 == *queue_changes.borrow() } else { versions.0 == *changes.borrow() };
            if silent { Comparison::default().values(&format!("{part}: cambió sin avisar"), &before[part], &now[part], false)?; }
        }
        (before, versions) = (now, (*changes.borrow(), *queue_changes.borrow()));
    }
    player.session.close();
    Ok(())
}

/// Un grupo en marcha y quien lo maneja.
pub struct Player<T> { pub session: Arc<T>, members: Members, trex: Arc<Trex>, results: Results }

impl<T: GroupSession + 'static> Player<T> {
    /// Lo que se ve del grupo, por partes.
    fn shown(&self) -> Value {
        let (queue, mut view) = (self.session.queue(), self.session.view());
        let said = view.as_object_mut().and_then(|view| view.remove("said"));
        let mut waiting = json!(queue.snapshot());
        (waiting["outbox"], waiting["ready"], waiting["error"]) = (json!(queue.snapshot().outbox), json!(queue.ready()), json!(queue.error()));
        json!({ "saved": self.session.saved().value, "state": self.session.state(), "queue": waiting, "view": view, "extras": self.session.extras(), "said": said })
    }

    /// Avanza el reloj de milisegundo en milisegundo para que cada temporizador venza a su hora.
    async fn advance(&self, ms: u64) {
        let changes = self.session.changes();
        for _ in 0..ms {
            let before = (self.trex.activity(), *changes.borrow());
            tokio::time::advance(Duration::from_millis(1)).await;
            settle(8).await;
            if before != (self.trex.activity(), *changes.borrow()) { settle(TURNS).await; }
        }
    }

    /// Un paso del guion, hasta que no queda nada por hacer.
    pub async fn step(&self, step: Value) { self.perform(&step).await; settle(TURNS).await; }

    async fn perform(&self, step: &Value) {
        if step["show"] == true { self.session.clone().show(); }
        else if step["settings"].is_object() { self.session.configure(&mut |options| *options = parsed(merged(&json!(options), &step["settings"]), "ajustes")); }
        else if let Some(title) = step["rename"].as_str() { self.session.rename(title); }
        else if step["backend"].is_object() { self.trex.answer(&step["backend"]); }
        else if step["journal"].is_object() { self.trex.inner().journal.change(&step["journal"], self.trex.now()); }
        else if let Some(name) = step["member"].as_str() {
            if let Some(queue) = step.get("queue") {
                let id = step["queueId"].as_str().map_or_else(|| format!("t-{}-{name}", self.members.group), str::to_string);
                self.trex.inner().queues.insert(id, queue.clone());
            }
            self.members.find(name).unwrap_or_else(|| panic!("no se abrió {name}")).perform(step);
        }
        else if let Some(ms) = step["advance"].as_u64() { self.advance(ms).await; }
        else { self.act(step["do"].as_str().unwrap_or_else(|| panic!("paso desconocido: {step}")), step); }
    }

    /// Las acciones de la persona. Las que acaban en algo lo apuntan al terminar.
    fn act(&self, action: &str, step: &Value) {
        let (session, queue) = (self.session.clone(), self.session.queue());
        let (own, flag) = (|key: &str| text(&step[key]), |key: &str| step[key] == true);
        match action {
            "beforeSend" => { let sent = session.before_send(outgoing(step)); self.report(action, async move { Ok(json!(sent.await)) }); }
            "send" => { let sent = session.send(outgoing(step)); self.report(action, async move { Ok(json!(sent.await)) }); }
            "sendNow" => { let sent = session.send_now(outgoing(step)); self.report(action, async move { Ok(json!(sent.await)) }); }
            "deliverQueued" => { let sent = session.deliver_queued(); self.report(action, async move { Ok(json!(sent.await)) }); }
            "steer" => { let sent = session.steer(outgoing(step)); self.report(action, async move { Ok(json!(sent.await)) }); }
            "start" => { let started = session.start(); self.report(action, async move { started.await; Ok(Value::Null) }); }
            "recover" => self.report(action, plain(session.recover())),
            "refreshSkills" => self.report(action, plain(session.refresh_skills())),
            "edit" => self.report(action, plain(session.edit(own("item"), outgoing(step)))),
            "enqueue" => { let Outgoing { text, images, previews, .. } = outgoing(step); self.report(action, plain(queue.enqueue(queue.message(text, images, previews, None)))); }
            "remove" => self.report(action, plain(queue.remove(&own("id")))),
            "update" => self.report(action, plain(queue.update(&own("id"), &own("text"), &own("expectedText")))),
            "restoreDirect" => self.report(action, plain(queue.restore_direct(&own("id")))),
            "ackDirect" => self.report(action, plain(queue.ack_direct(&own("id")))),
            "reload" => self.report(action, plain(queue.load())),
            "sendQueued" => {
                // En un equipo no se puede nunca, y lo dice lo que se ve de él.
                if let Some(reason) = session.view()["sendReason"].as_str().map(str::to_string) { return self.report(action, async { Err(reason) }); }
                let message = queue.snapshot().messages.into_iter().find(|message| message.id == own("id")).expect("mensaje en cola");
                self.report(action, async move {
                    let send = |message: trex_engine::queue::QueuedMessage| {
                        let sending = session.send_now(Outgoing { text: message.text, images: message.images, previews: message.previews, display: None });
                        async move { Ok(sending.await) }
                    };
                    dispatch_queued_message(&queue, &message, send, || true).await.map(|()| Value::Null).map_err(|failure| failure.to_string())
                });
            }
            "runCommand" => {
                let known = session.run_command(&own("name"), &own("args"));
                self.results.lock().unwrap().push(json!([action, { "ok": known }]));
            }
            "request" => {
                let (asked, results) = (session.request(step["action"].clone()), self.results.clone());
                tokio::spawn(async move { if let Err(error) = asked.await { results.lock().unwrap().push(json!(["request", { "error": error }])); } });
            }
            "answer" => session.answer(&own("item"), flag("allowed"), flag("remember"), parsed(step["choices"].clone(), "opciones")),
            "notice" => session.notice(parsed(step["tone"].clone(), "tono"), &own("text")),
            "reset" => session.reset(),
            "interrupt" => session.interrupt(),
            "close" => session.close(),
            "setMode" => session.set_mode(&own("mode")),
            "setModel" => session.set_model(&own("model")),
            "setEffort" => session.set_effort(&own("effort")),
            "setFast" => session.set_fast(flag("fast")),
            other => panic!("acción desconocida: {other}"),
        }
    }

    fn report(&self, action: &str, work: impl std::future::Future<Output = Result<Value, String>> + Send + 'static) {
        let (results, action) = (self.results.clone(), action.to_string());
        tokio::spawn(async move {
            let outcome = work.await.map_or_else(|error| json!({ "error": error }), |value| json!({ "ok": value }));
            results.lock().unwrap().push(json!([action, outcome]));
        });
    }
}

/// Lo que solo puede salir bien o mal.
async fn plain<T, E: ToString>(work: BoxFuture<Result<T, E>>) -> Result<Value, String> { work.await.map(|_| Value::Null).map_err(|error| error.to_string()) }
