//! Las terminales en segundo plano de cada asistente. De `src/agentTerminals.ts`.
//!
//! Una terminal es del proceso que la abrió, nunca del historial: con otro proceso se empieza de cero. Solo se
//! usan los identificadores que da el asistente; el `processId` de Codex no es un PID del sistema.
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};
use tokio::task::AbortHandle;

use crate::backend::{Backend, BoxFuture};
use crate::json::{list, parse, record, text, Fields, Json};
use crate::process::run_now;
use crate::session::Provider;
use crate::text::len16;

/// Cuánta salida se guarda de cada terminal: el final.
const OUTPUT_BYTES: usize = 65_536;
const INPUT_BYTES: usize = 32_768;
/// Codex y Trex CLI no avisan cuando cambia la lista: se les pregunta cada poco.
const POLL_EVERY: Duration = Duration::from_millis(2500);
const ANSWER_LIMIT: Duration = Duration::from_secs(7);
const STOP_LIMIT: Duration = Duration::from_secs(12);
const MAX_TOOLS: usize = 200;
const MAX_ENDED: usize = 20;
const MAX_SCOPES: usize = 64;
const MAX_PAGES: usize = 10;

/// Respuestas de una versión que no sabe listar terminales.
static UNSUPPORTED: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)method not found|unknown method|not supported|experimental.*not enabled").expect("expresión fija"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalState { Running, Stopping, Completed, Failed, Stopped, Unknown }

impl TerminalState {
    pub fn is_live(self) -> bool { matches!(self, Self::Running | Self::Stopping) }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTerminal {
    pub id: String,
    pub command: String,
    pub cwd: String,
    pub started_at: Option<u64>,
    pub state: TerminalState,
    /// Los últimos 64 KiB.
    pub output: String,
    pub truncated: bool,
    #[serde(default)]
    pub exit_code: Option<i64>,
    pub can_stop: bool,
    #[serde(default)]
    pub can_write: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalStatus { #[default] Disconnected, Loading, Ready, Unsupported, Error }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TerminalSnapshot { pub status: TerminalStatus, pub entries: Vec<AgentTerminal>, pub error: Option<String> }

/// Una terminal y lo que hace falta para hablar de ella con el asistente.
struct Entry { shown: AgentTerminal, native_id: String, thread: String, item_id: String }

/// Un comando del asistente y lo que escribió. Se guarda aunque todavía no se sepa si sigue en segundo plano.
#[derive(Default)]
struct Tool { thread: String, item: String, command: String, output: String, truncated: bool }

#[derive(Default)]
struct Inner {
    snapshot: TerminalSnapshot,
    changes: watch::Sender<u64>,
    process: Option<String>,
    cwd: String,
    /// La conversación principal; `scopes` son ella y las de sus subagentes.
    root: String,
    scopes: Vec<String>,
    entries: Vec<Entry>,
    /// Tareas ya terminadas: un aviso tardío de que empezaron no las revive.
    ended: HashSet<String>,
    tools: Vec<Tool>,
    waiting: HashMap<String, oneshot::Sender<Result<Json, String>>>,
    /// La consulta en curso. Se cierra al terminar: quien pregunte a la vez espera a la misma.
    polling: Option<watch::Receiver<()>>,
    timer: Option<AbortHandle>,
    /// Cambia con el proceso: lo que quedó esperando de uno anterior ya no toca nada.
    epoch: u64,
    sequence: u64,
}

pub struct AgentTerminals {
    backend: Arc<dyn Backend>,
    provider: Option<Provider>,
    /// Con qué empiezan los ids de nuestras preguntas.
    prefix: String,
    inner: Mutex<Inner>,
}

impl AgentTerminals {
    pub fn new(backend: Arc<dyn Backend>, provider: Option<Provider>) -> Arc<Self> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let prefix = format!("trex-terminals-{}-", SERIAL.fetch_add(1, Ordering::Relaxed) + 1);
        Arc::new(Self { backend, provider, prefix, inner: Mutex::default() })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    pub fn snapshot(&self) -> TerminalSnapshot { self.lock().snapshot.clone() }

    /// Cambia cada vez que lo hace la instantánea.
    pub fn changes(&self) -> watch::Receiver<u64> { self.lock().changes.subscribe() }

    /// Empieza a seguir un proceso recién lanzado y olvida lo del anterior.
    pub fn attach(&self, process: &str, cwd: &str) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        inner.detach();
        (inner.process, inner.cwd) = (Some(process.into()), cwd.into());
        (inner.root, inner.scopes, inner.entries, inner.ended, inner.tools) = Default::default();
        inner.publish(if self.provider == Some(Provider::Antigravity) { TerminalStatus::Unsupported } else { TerminalStatus::Loading }, None);
    }

    /// El proceso se cerró: de lo que seguía abierto ya no se sabe nada.
    pub fn detach(&self) { self.lock().detach(); }

    /// La conversación que lleva el proceso. Hasta saberla no se puede preguntar.
    pub fn bind(self: &Arc<Self>, id: &str) {
        {
            let mut inner = self.lock();
            if !inner.set_root(id) { return; }
            if self.provider == Some(Provider::Claude) { inner.publish(TerminalStatus::Ready, None); return; }
        }
        drop(self.refresh());
    }

    /// Vuelve a preguntar por las terminales. A Claude no hace falta: las cuenta él.
    pub fn refresh(self: &Arc<Self>) -> BoxFuture<()> {
        let (epoch, scopes, working) = {
            let mut inner = self.lock();
            if let Some(mut polling) = inner.polling.clone() { return Box::pin(async move { while polling.changed().await.is_ok() {} }); }
            let asks = matches!(self.provider, Some(Provider::Codex | Provider::Trex));
            if !asks || inner.process.is_none() || inner.root.is_empty() { return Box::pin(async {}); }
            let (working, polling) = watch::channel(());
            inner.polling = Some(polling);
            (inner.epoch, inner.scopes.clone(), working)
        };
        let this = self.clone();
        run_now(async move {
            let outcome = this.poll(epoch, scopes).await;
            let mut inner = this.lock();
            if inner.epoch == epoch {
                match outcome {
                    Ok(live) => inner.reconcile(&live),
                    Err(message) => inner.publish(if UNSUPPORTED.is_match(&message) { TerminalStatus::Unsupported } else { TerminalStatus::Error }, Some(message)),
                }
                inner.polling = None;
                this.schedule(&mut inner);
            }
            drop(working);
        })
    }

    fn schedule(self: &Arc<Self>, inner: &mut Inner) {
        if let Some(timer) = inner.timer.take() { timer.abort(); }
        if inner.snapshot.status == TerminalStatus::Unsupported { return; }
        let this = Arc::downgrade(self);
        inner.timer = Some(tokio::spawn(async move {
            tokio::time::sleep(POLL_EVERY).await;
            if let Some(this) = this.upgrade() { drop(this.refresh()); }
        }).abort_handle());
    }

    /// Lista las terminales de cada conversación, página a página, y devuelve las que siguen ahí.
    async fn poll(self: &Arc<Self>, epoch: u64, scopes: Vec<String>) -> Result<HashSet<String>, String> {
        let codex = self.provider == Some(Provider::Codex);
        let mut live = HashSet::new();
        for thread in scopes {
            let (mut cursor, mut seen) = (None, HashSet::new());
            loop {
                let answer = if codex { self.request(epoch, "thread/backgroundTerminals/list", json!({ "threadId": thread, "cursor": cursor, "limit": 100 })).await? }
                    else { self.request(epoch, "process/list", json!({ "sessionId": thread })).await? };
                let mut inner = self.lock();
                if inner.epoch != epoch { return Ok(live); }
                let Some(rows) = answer.field(if codex { "data" } else { "processes" }).as_array() else { return Err("El proveedor devolvió una lista de terminales no válida.".into()) };
                for row in rows { live.insert(inner.listed(&thread, row, self.provider)?); }
                let next = answer.text("nextCursor");
                if next.is_empty() { break; }
                if !seen.insert(next.to_string()) || seen.len() >= MAX_PAGES { return Err("La lista de terminales excede el límite de consulta.".into()); }
                cursor = Some(next.to_string());
            }
        }
        Ok(live)
    }

    /// Pregunta algo al asistente. La línea sale en cuanto se llama; la respuesta la recoge [`observe`](Self::observe).
    async fn request(self: &Arc<Self>, epoch: u64, method: &str, params: Value) -> Result<Json, String> {
        let limit = if method.contains("terminate") || method.contains("stop") { STOP_LIMIT } else { ANSWER_LIMIT };
        let (id, process, answer) = {
            let mut inner = self.lock();
            let Some(process) = inner.process.clone().filter(|_| inner.epoch == epoch) else { return Err("La sesión ya no está conectada.".into()) };
            inner.sequence += 1;
            let id = format!("{}{}", self.prefix, inner.sequence);
            let (sender, answer) = oneshot::channel();
            inner.waiting.insert(id.clone(), sender);
            (id, process, answer)
        };
        let line = if self.provider == Some(Provider::Claude) { json!({ "type": "control_request", "request_id": id, "request": params }) }
            else { json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }) };
        let written = self.backend.call("agent_write", json!({ "id": process, "line": line.to_string() }));
        let (this, name) = (self.clone(), id.clone());
        tokio::spawn(async move {
            if let Err(error) = written.await { this.lock().settle(&name, Err(error.to_string())); }
        });
        match tokio::time::timeout(limit, answer).await {
            Ok(answer) => answer.unwrap_or_else(|_| Err("La sesión de la terminal se cerró.".into())),
            Err(_) => { self.lock().waiting.remove(&id); Err("El proveedor no respondió a la consulta de terminales.".into()) }
        }
    }

    /// Pide la salida de una terminal. La de Codex ya llega sola.
    pub fn read(self: &Arc<Self>, id: &str) -> BoxFuture<Result<(), String>> {
        let (this, id) = (self.clone(), id.to_string());
        run_now(async move {
            let (epoch, process, thread, native_id) = {
                let mut inner = this.lock();
                let (epoch, Some(process)) = (inner.epoch, inner.process.clone()) else { return Ok(()) };
                let Some(entry) = inner.entry(&id) else { return Ok(()) };
                (epoch, process, entry.thread.clone(), entry.native_id.clone())
            };
            let data = match this.provider {
                Some(Provider::Codex) => return Ok(()),
                Some(Provider::Trex) => Value::Object(this.request(epoch, "process/read", json!({ "sessionId": thread, "processId": native_id })).await?),
                _ => this.backend.call("agent_terminal_output", json!({ "id": process, "taskId": native_id })).await.map_err(|error| error.to_string())?,
            };
            let mut inner = this.lock();
            if !data.is_object() || data.field("available") == &Value::Bool(false) || inner.epoch != epoch { return Ok(()); }
            let Some(entry) = inner.entry(&id) else { return Ok(()) };
            entry.shown.output = tail(data.text("text")).to_string();
            entry.shown.truncated = data.flag("truncated");
            inner.touch();
            Ok(())
        })
    }

    /// Escribe en una terminal interactiva; solo las tiene Trex CLI.
    pub fn write(self: &Arc<Self>, id: &str, input: &str) -> BoxFuture<Result<(), String>> {
        let (this, id, input) = (self.clone(), id.to_string(), input.to_string());
        run_now(async move {
            let (epoch, params) = {
                let mut inner = this.lock();
                let (epoch, attached) = (inner.epoch, inner.process.is_some() && this.provider == Some(Provider::Trex));
                let Some(entry) = inner.entry(&id).filter(|entry| attached && entry.shown.can_write && entry.shown.state == TerminalState::Running) else {
                    return Err("Esta terminal no admite entrada interactiva.".into());
                };
                if input.is_empty() || input.len() > INPUT_BYTES || input.contains('\0') { return Err("La entrada debe tener entre 1 byte y 32 KiB y no contener caracteres nulos.".into()); }
                (epoch, json!({ "sessionId": entry.thread, "processId": entry.native_id, "text": input }))
            };
            if this.request(epoch, "process/write", params).await?.flag("accepted") { Ok(()) } else { Err("El proveedor no confirmó la entrada.".into()) }
        })
    }

    /// Para una terminal, y solo esa. Si no se puede, vuelve a figurar como abierta.
    pub fn stop(self: &Arc<Self>, id: &str) -> BoxFuture<Result<(), String>> {
        let (this, id) = (self.clone(), id.to_string());
        run_now(async move {
            let (epoch, thread, native_id) = {
                let mut inner = this.lock();
                let (epoch, attached) = (inner.epoch, inner.process.is_some());
                let Some(entry) = inner.entry(&id).filter(|entry| attached && entry.shown.can_stop && entry.shown.state == TerminalState::Running) else { return Ok(()) };
                entry.shown.state = TerminalState::Stopping;
                let target = (epoch, entry.thread.clone(), entry.native_id.clone());
                inner.touch();
                target
            };
            let outcome = this.request_stop(epoch, &id, thread, native_id).await;
            if let Err(message) = &outcome { this.lock().still_running(epoch, &id, message); }
            outcome
        })
    }

    async fn request_stop(self: &Arc<Self>, epoch: u64, id: &str, thread: String, native_id: String) -> Result<(), String> {
        let answer = match self.provider {
            Some(Provider::Claude) => self.request(epoch, "stop_task", json!({ "subtype": "stop_task", "task_id": native_id })),
            Some(Provider::Codex) => self.request(epoch, "thread/backgroundTerminals/terminate", json!({ "threadId": thread, "processId": native_id })),
            _ => self.request(epoch, "process/stop", json!({ "sessionId": thread, "processId": native_id })),
        }.await?;
        if self.lock().epoch != epoch { return Ok(()); }
        if self.provider != Some(Provider::Claude) {
            if !answer.field("terminated").is_boolean() { return Err("El proveedor no confirmó el cierre de la terminal.".into()); }
            self.refresh().await;
            return Ok(());
        }
        // Claude confirma el cierre con un aviso aparte. Si no llega, la terminal sigue abierta.
        let (this, id) = (Arc::downgrade(self), id.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(ANSWER_LIMIT).await;
            let Some(this) = this.upgrade() else { return };
            let mut inner = this.lock();
            if inner.entry(&id).is_some_and(|entry| entry.shown.state == TerminalState::Stopping) {
                inner.still_running(epoch, &id, "Claude aún no confirmó el cierre. Puedes volver a consultar la terminal.");
            }
        });
        Ok(())
    }

    /// Mira una línea antes de que la lea la sesión. Es `true` solo si responde a una pregunta de aquí, que a la sesión
    /// no le interesa; las demás también son para ella.
    pub fn observe(self: &Arc<Self>, line: &str, process: &str) -> bool {
        let Some(Value::Object(event)) = parse(line) else { return false };
        let mut inner = self.lock();
        if inner.process.as_deref() != Some(process) { return false; }
        let response = event.record("response");
        let id = text(either(event.field("id"), response.map_or(&Value::Null, |response| response.field("request_id"))));
        if id.starts_with(&self.prefix) { inner.settle(id, answer_of(&event)); return true; }
        match self.provider {
            Some(Provider::Claude) => inner.observe_claude(&event, self.backend.now()),
            Some(Provider::Codex) => inner.observe_codex(&event),
            _ => {}
        }
        false
    }
}

impl Inner {
    /// Sin cambios no se avisa: la consulta periódica casi siempre devuelve lo mismo.
    fn publish(&mut self, status: TerminalStatus, error: Option<String>) {
        let seen = &self.snapshot;
        if seen.status == status && seen.error == error && seen.entries.iter().eq(self.entries.iter().map(|entry| &entry.shown)) { return; }
        self.snapshot = TerminalSnapshot { status, error, entries: self.entries.iter().map(|entry| entry.shown.clone()).collect() };
        self.changes.send_modify(|version| *version += 1);
    }

    /// Publica las terminales sin cambiar de estado.
    fn touch(&mut self) { self.publish(self.snapshot.status, None); }

    fn entry(&mut self, id: &str) -> Option<&mut Entry> { self.entries.iter_mut().find(|entry| entry.shown.id == id) }

    /// La cambia en su sitio, o la añade al final.
    fn put(&mut self, entry: Entry) {
        match self.entry(&entry.shown.id) { Some(old) => *old = entry, None => self.entries.push(entry) }
    }

    fn tool(&self, thread: &str, item: &str) -> Option<&Tool> { self.tools.iter().find(|tool| tool.item == item && tool.thread == thread) }

    /// El comando, nuevo si no se conocía. Al llegar al tope se olvida el más antiguo.
    fn tool_mut(&mut self, thread: &str, item: &str) -> &mut Tool {
        let index = self.tools.iter().position(|tool| tool.item == item && tool.thread == thread).unwrap_or_else(|| {
            if self.tools.len() >= MAX_TOOLS { self.tools.remove(0); }
            self.tools.push(Tool { thread: thread.into(), item: item.into(), ..Tool::default() });
            self.tools.len() - 1
        });
        &mut self.tools[index]
    }

    fn settle(&mut self, id: &str, answer: Result<Json, String>) {
        if let Some(waiter) = self.waiting.remove(id) { let _ = waiter.send(answer); }
    }

    fn detach(&mut self) {
        self.epoch += 1;
        if let Some(timer) = self.timer.take() { timer.abort(); }
        (self.polling, self.process) = (None, None);
        for (_, waiter) in self.waiting.drain() { let _ = waiter.send(Err("La sesión de la terminal se cerró.".into())); }
        for Entry { shown, .. } in &mut self.entries {
            if shown.state.is_live() { (shown.state, shown.can_stop, shown.can_write) = (TerminalState::Unknown, false, false); }
        }
        self.publish(TerminalStatus::Disconnected, None);
    }

    /// Devuelve si cambió.
    fn set_root(&mut self, id: &str) -> bool {
        if self.process.is_none() || id.is_empty() || self.root == id { return false; }
        self.root = id.into();
        if !self.scopes.iter().any(|scope| scope == id) { self.scopes.push(id.into()); }
        true
    }

    fn still_running(&mut self, epoch: u64, id: &str, message: &str) {
        if self.epoch != epoch { return; }
        if let Some(entry) = self.entry(id).filter(|entry| entry.shown.state == TerminalState::Stopping) { entry.shown.state = TerminalState::Running; }
        self.publish(TerminalStatus::Error, Some(message.into()));
    }

    /// Las que ya no están en la lista se cerraron.
    fn reconcile(&mut self, live: &HashSet<String>) {
        for Entry { shown, .. } in &mut self.entries {
            if shown.state.is_live() && !live.contains(&shown.id) {
                shown.state = if shown.state == TerminalState::Stopping { TerminalState::Stopped } else { TerminalState::Completed };
                (shown.can_stop, shown.can_write) = (false, false);
            }
        }
        self.prune();
        self.publish(TerminalStatus::Ready, None);
    }

    /// Conserva las abiertas y las últimas que terminaron.
    fn prune(&mut self) {
        let ended = |entry: &Entry| !entry.shown.state.is_live() && entry.shown.state != TerminalState::Unknown;
        let mut extra = self.entries.iter().filter(|entry| ended(entry)).count().saturating_sub(MAX_ENDED);
        self.entries.retain(|entry| {
            let drop = extra > 0 && ended(entry);
            if drop { extra -= 1; }
            !drop
        });
    }

    /// Apunta una terminal de la lista del asistente y devuelve su id.
    fn listed(&mut self, thread: &str, row: &Value, provider: Option<Provider>) -> Result<String, String> {
        let native_id = text(either(row.field("processId"), row.field("id")));
        let (Some(command), Some(cwd)) = (row.field("command").as_str(), row.field("cwd").as_str()) else { return Err("El proveedor devolvió una terminal no válida.".into()) };
        if native_id.is_empty() || len16(native_id) > 256 { return Err("El proveedor devolvió una terminal no válida.".into()); }
        let item_id = row.text("itemId");
        // Con el comando dentro: si el asistente reutiliza el número, es otra terminal.
        let id = json!([self.process, thread, native_id, item_id]).to_string();
        let previous = self.entries.iter().find(|entry| entry.shown.id == id).map(|entry| &entry.shown);
        let tool = self.tool(thread, item_id);
        let state = match row.text("status") {
            "stopped" => TerminalState::Stopped,
            "failed" => TerminalState::Failed,
            "completed" | "killed" | "exited" => TerminalState::Completed,
            "stopping" => TerminalState::Stopping,
            _ if previous.is_some_and(|entry| entry.state == TerminalState::Stopping) => TerminalState::Stopping,
            _ => TerminalState::Running,
        };
        let shown = AgentTerminal {
            id: id.clone(),
            command: if command.is_empty() { "Terminal".into() } else { command.into() },
            cwd: if cwd.is_empty() { self.cwd.clone() } else { cwd.into() },
            started_at: row.number("startedAt").map(|at| at as u64).or(previous.and_then(|entry| entry.started_at)),
            state,
            output: previous.map(|entry| &entry.output).filter(|output| !output.is_empty()).or(tool.map(|tool| &tool.output)).cloned().unwrap_or_default(),
            truncated: previous.is_some_and(|entry| entry.truncated) || tool.is_some_and(|tool| tool.truncated),
            exit_code: row.number("exitCode").map(|code| code as i64),
            can_stop: state.is_live(),
            can_write: provider == Some(Provider::Trex) && row.flag("interactive") && state == TerminalState::Running,
        };
        self.put(Entry { shown, native_id: native_id.into(), thread: thread.into(), item_id: item_id.into() });
        Ok(id)
    }

    // --- Codex: la salida de cada comando llega en sus avisos ---

    fn observe_codex(&mut self, event: &Json) {
        let Some(params) = event.record("params") else { return };
        let (thread, item) = (params.text("threadId"), params.record("item"));
        if !self.scopes.iter().any(|scope| scope == thread) { return; }
        let kind = item.map_or("", |item| item.text("type"));
        if let Some(item) = item.filter(|_| kind == "collabAgentToolCall") {
            for id in item.list("receiverThreadIds").iter().filter_map(Value::as_str) {
                if self.scopes.len() < MAX_SCOPES && !self.scopes.iter().any(|scope| scope == id) { self.scopes.push(id.into()); }
            }
        }
        let item_id = text(either(item.map_or(&Value::Null, |item| item.field("id")), params.field("itemId")));
        if item_id.is_empty() { return; }
        let tool = match item {
            Some(item) if kind == "commandExecution" => {
                let tool = self.tool_mut(thread, item_id);
                tool.command = item.text("command").into();
                if let Some(output) = item.field("aggregatedOutput").as_str() {
                    tool.output = tail(output).into();
                    tool.truncated |= output.len() > OUTPUT_BYTES;
                }
                tool
            }
            _ if event.text("method") == "item/commandExecution/outputDelta" => {
                let tool = self.tool_mut(thread, item_id);
                tool.output.push_str(params.text("delta"));
                let extra = tool.output.len() - tail(&tool.output).len();
                tool.output.drain(..extra);
                tool.truncated |= extra > 0;
                tool
            }
            _ => return,
        };
        let (output, truncated) = (tool.output.clone(), tool.truncated);
        for Entry { shown, .. } in self.entries.iter_mut().filter(|entry| entry.thread == thread && entry.item_id == item_id) {
            shown.output.clone_from(&output);
            shown.truncated |= truncated;
        }
        self.touch();
    }

    // --- Claude: cuenta sus tareas en avisos del sistema ---

    fn observe_claude(&mut self, event: &Json, now: u64) {
        let system = event.text("type") == "system";
        if system && event.text("subtype") == "init" && self.set_root(event.text("session_id")) { self.publish(TerminalStatus::Ready, None); }
        let session = event.field("session_id");
        if self.root.is_empty() || !(session.is_null() || session == "" || session == self.root.as_str()) { return; }
        for block in event.record("message").map_or(&[][..], |message| message.list("content")) { self.claude_block(block); }
        if !system { return; }
        let subtype = event.text("subtype");
        if let Some(tasks) = event.field("tasks").as_array().filter(|_| subtype == "background_tasks_changed") { self.claude_tasks(tasks, now); return; }
        let native_id = event.text("task_id");
        if native_id.is_empty() { return; }
        let status = text(either(event.field("patch").field("status"), event.field("status")));
        let end = ended(status).filter(|_| matches!(subtype, "task_notification" | "task_updated"));
        if end.is_some() { self.ended.insert(native_id.into()); }
        if subtype == "task_started" { self.claude_task(event, native_id, now); }
        let Some(Entry { shown, .. }) = self.entries.iter_mut().find(|entry| entry.native_id == native_id) else { return };
        if let Some(state) = end { (shown.state, shown.can_stop) = (state, false); }
        if shown.output.is_empty() { shown.output = tail(event.text("summary")).into(); }
        self.prune();
        self.publish(TerminalStatus::Ready, None);
    }

    /// El comando y la salida de cada `Bash`, que luego puede seguir en segundo plano.
    fn claude_block(&mut self, block: &Value) {
        match block.text("type") {
            "tool_use" if block.text("name") == "Bash" => {
                let tool = self.tool_mut("", block.text("id"));
                (tool.output, tool.truncated) = Default::default();
                tool.command = block.field("input").text("command").into();
            }
            "tool_result" => {
                let item_id = block.text("tool_use_id");
                if self.tool("", item_id).is_none() { return; }
                let content = block.field("content");
                let output = content.as_str().map(str::to_string).unwrap_or_else(|| list(content).iter().map(|part| part.text("text")).collect::<Vec<_>>().join("\n"));
                let (kept, truncated) = (tail(&output), output.len() > OUTPUT_BYTES);
                let tool = self.tool_mut("", item_id);
                (tool.output, tool.truncated) = (kept.into(), truncated);
                for Entry { shown, .. } in self.entries.iter_mut().filter(|entry| entry.item_id == item_id) { (shown.output, shown.truncated) = (kept.into(), truncated); }
                self.touch();
            }
            _ => {}
        }
    }

    /// La lista completa de tareas vivas: las que no están, terminaron.
    fn claude_tasks(&mut self, tasks: &[Value], now: u64) {
        let mut live = HashSet::new();
        for task in tasks.iter().filter_map(record) {
            let native_id = text(either(task.field("task_id"), either(task.field("taskId"), task.field("id"))));
            live.insert(native_id);
            self.claude_task(task, native_id, now);
        }
        for Entry { shown, native_id, .. } in &mut self.entries {
            if live.contains(native_id.as_str()) || !shown.state.is_live() { continue; }
            self.ended.insert(native_id.clone());
            shown.state = if shown.state == TerminalState::Stopping { TerminalState::Stopped } else { TerminalState::Completed };
            shown.can_stop = false;
        }
        self.prune();
        self.publish(TerminalStatus::Ready, None);
    }

    /// Apunta una tarea si es una terminal: los subagentes también son tareas para Claude.
    fn claude_task(&mut self, data: &Json, native_id: &str, now: u64) {
        let item_id = text(either(data.field("tool_use_id"), data.field("toolUseId")));
        let own_type = data.field("type");
        let kind = text(either(data.field("task_type"), either(data.field("taskType"), if own_type == "system" { &Value::Null } else { own_type })));
        let tool = self.tool("", item_id);
        let terminal = if kind.is_empty() { tool.is_some() } else { kind == "local_bash" };
        if native_id.is_empty() || len16(native_id) > 256 || self.ended.contains(native_id) || !terminal { return; }
        let id = json!([self.process, self.root, native_id]).to_string();
        let previous = self.entries.iter().find(|entry| entry.shown.id == id);
        let first = |options: [Option<&str>; 3], fallback: &str| options.into_iter().flatten().find(|value| !value.is_empty()).unwrap_or(fallback).to_string();
        let stopping = previous.is_some_and(|entry| entry.shown.state == TerminalState::Stopping);
        let shown = AgentTerminal {
            id,
            command: first([tool.map(|tool| tool.command.as_str()), previous.map(|entry| entry.shown.command.as_str()), Some(data.text("description"))], "Terminal de Claude"),
            cwd: self.cwd.clone(),
            started_at: previous.and_then(|entry| entry.shown.started_at).or(Some(now)),
            state: if stopping { TerminalState::Stopping } else { TerminalState::Running },
            output: first([previous.map(|entry| entry.shown.output.as_str()), tool.map(|tool| tool.output.as_str()), None], ""),
            truncated: previous.is_some_and(|entry| entry.shown.truncated) || tool.is_some_and(|tool| tool.truncated),
            exit_code: None,
            can_stop: true,
            can_write: false,
        };
        let item_id = first([Some(item_id), previous.map(|entry| entry.item_id.as_str()), None], "");
        self.put(Entry { shown, native_id: native_id.into(), thread: self.root.clone(), item_id });
    }
}

/// El primero que no sea `null`: `a ?? b`.
fn either<'a>(first: &'a Value, second: &'a Value) -> &'a Value { if first.is_null() { second } else { first } }

/// Cómo acabó una tarea de Claude, si acabó.
fn ended(status: &str) -> Option<TerminalState> {
    match status {
        "stopped" | "killed" => Some(TerminalState::Stopped),
        "failed" => Some(TerminalState::Failed),
        "completed" | "exited" => Some(TerminalState::Completed),
        _ => None,
    }
}

/// Lo que contesta el asistente, sea JSON-RPC (Codex, Trex CLI) o una respuesta de control (Claude).
fn answer_of(event: &Json) -> Result<Json, String> {
    let (response, error) = (event.field("response"), event.field("error"));
    if !error.is_object() && response.text("subtype") != "error" {
        return Ok(record(either(event.field("result"), response.field("response"))).cloned().unwrap_or_default());
    }
    let message = text(either(error.field("message"), response.field("error")));
    let missing = if error.number("code") == Some(-32601.0) { "method not found: " } else { "" };
    Err(format!("{missing}{}", if message.is_empty() { "No se pudo gestionar la terminal." } else { message }))
}

/// El final de una salida larga, sin partir ninguna letra.
fn tail(value: &str) -> &str {
    let mut start = value.len().saturating_sub(OUTPUT_BYTES);
    while !value.is_char_boundary(start) { start += 1; }
    &value[start..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{AgentEvent, Failure};
    use std::sync::{OnceLock, Weak};
    use tokio::sync::mpsc::UnboundedSender;

    /// Un asistente simulado: apunta lo que se le pide y contesta en la siguiente vuelta, salvo con `hold`.
    struct Fake { provider: Provider, terminals: OnceLock<Weak<AgentTerminals>>, script: Mutex<Script> }

    #[derive(Default)]
    struct Script { jobs: Vec<Value>, hold: bool, silent_error: Option<&'static str>, list: Option<Value>, requests: Vec<(String, Value)>, logs: Vec<(String, String)> }

    impl Fake {
        fn script(&self) -> MutexGuard<'_, Script> { self.script.lock().unwrap() }

        fn answer(&self, request: &Value) -> Value {
            let mut script = self.script();
            let (id, method) = (request.field("id"), request.text("method"));
            if let Some(message) = script.silent_error { return json!({ "id": id, "error": { "code": -32601, "message": message } }); }
            if self.provider == Provider::Claude { return json!({ "type": "control_response", "response": { "request_id": request["request_id"], "subtype": "success", "response": {} } }); }
            let result = match method {
                "process/write" => json!({ "accepted": true }),
                "process/read" => json!({ "text": "tail of output", "truncated": true }),
                "process/stop" | "thread/backgroundTerminals/terminate" => {
                    script.jobs.retain(|job| job["processId"] != request["params"]["processId"]);
                    json!({ "terminated": true })
                }
                _ => script.list.clone().unwrap_or_else(|| if self.provider == Provider::Trex { json!({ "processes": script.jobs.iter().map(running).collect::<Vec<_>>() }) }
                    else { json!({ "data": script.jobs, "nextCursor": null }) }),
            };
            json!({ "id": id, "result": result })
        }
    }

    /// Como lista Trex CLI un trabajo.
    fn running(job: &Value) -> Value {
        let mut job = job.clone();
        job["id"] = job["processId"].take();
        job["status"] = json!("running");
        job
    }

    impl Backend for Fake {
        fn call(&self, command: &str, args: Value) -> BoxFuture<Result<Value, Failure>> {
            let runtime = args.text("id").to_string();
            if command == "agent_terminal_output" {
                self.script().logs.push((runtime, args.text("taskId").into()));
                return Box::pin(async { Ok(json!({ "text": "provider log", "truncated": false, "available": true })) });
            }
            let request = parse(args.text("line")).unwrap();
            let hold = { let mut script = self.script(); script.requests.push((runtime.clone(), request.clone())); script.hold };
            if !hold {
                let (terminals, answer) = (self.terminals.get().unwrap().clone(), self.answer(&request).to_string());
                tokio::spawn(async move { if let Some(terminals) = terminals.upgrade() { terminals.observe(&answer, &runtime); } });
            }
            Box::pin(async { Ok(Value::Null) })
        }
        fn spawn_agent(&self, _: Value, _: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> { Box::pin(async { Ok(()) }) }
        fn now(&self) -> u64 { 1_000 }
        fn uuid(&self) -> String { "u".into() }
    }

    struct Harness { fake: Arc<Fake>, terminals: Arc<AgentTerminals> }

    fn harness(provider: Provider) -> Harness {
        let jobs = vec![json!({ "processId": "42", "itemId": "item-a", "command": "npm run dev", "cwd": "D:/project" }),
            json!({ "processId": "43", "itemId": "item-b", "command": "npm test -- --watch", "cwd": "D:/project" })];
        let fake = Arc::new(Fake { provider, terminals: OnceLock::new(), script: Mutex::new(Script { jobs, ..Script::default() }) });
        let terminals = AgentTerminals::new(fake.clone(), Some(provider));
        fake.terminals.set(Arc::downgrade(&terminals)).unwrap();
        terminals.attach("runtime-1", "D:/project");
        Harness { fake, terminals }
    }

    impl Harness {
        async fn ready(&self) { self.terminals.bind("thread-1"); self.terminals.refresh().await; }
        fn line(&self, event: Value) -> bool { self.terminals.observe(&event.to_string(), "runtime-1") }
        fn entries(&self) -> Vec<AgentTerminal> { self.terminals.snapshot().entries }
        fn state(&self, id: &str) -> TerminalState { self.entries().iter().find(|entry| entry.id == id).unwrap().state }
        fn status(&self) -> TerminalStatus { self.terminals.snapshot().status }
        fn asked(&self, method: &str) -> Vec<Value> {
            self.fake.script().requests.iter().filter(|(_, request)| request.text("method").contains(method)).map(|(_, request)| request.clone()).collect()
        }
        fn reply(&self, request: &Value, result: Value) { self.line(json!({ "id": request["id"], "result": result })); }
    }

    async fn tick() { for _ in 0..12 { tokio::task::yield_now().await; } }

    #[tokio::test]
    async fn codex_uses_its_own_process_ids_keeps_the_peers_and_does_not_clear_at_the_end_of_a_turn() {
        let h = harness(Provider::Codex);
        h.ready().await;
        assert_eq!(h.entries().len(), 2);
        h.line(json!({ "method": "turn/completed", "params": { "threadId": "thread-1" } }));
        assert!(h.entries().iter().all(|entry| entry.state == TerminalState::Running));
        let id = h.entries()[0].id.clone();
        h.terminals.stop(&id).await.unwrap();
        assert_eq!(h.asked("terminate")[0]["params"], json!({ "threadId": "thread-1", "processId": "42" }));
        assert_eq!((h.state(&id), h.entries()[1].state), (TerminalState::Stopped, TerminalState::Running));
        h.terminals.stop("an-arbitrary-os-pid").await.unwrap();
        assert_eq!(h.asked("terminate").len(), 1);
    }

    #[tokio::test]
    async fn trex_input_uses_the_owned_session_and_refuses_finished_foreign_and_plain_terminals() {
        let h = harness(Provider::Trex);
        h.fake.script().jobs = vec![json!({ "processId": "pty-1", "itemId": "input", "command": "interactive command", "cwd": "D:/project", "interactive": true })];
        h.ready().await;
        let entry = h.entries().remove(0);
        assert!(entry.can_write);
        h.terminals.write(&entry.id, "áé 中文 🦖\n").await.unwrap();
        assert_eq!(h.asked("process/write")[0]["params"], json!({ "sessionId": "thread-1", "processId": "pty-1", "text": "áé 中文 🦖\n" }));
        assert_eq!(h.terminals.write("foreign", "no\n").await, Err("Esta terminal no admite entrada interactiva.".into()));
        assert_eq!(h.terminals.write(&entry.id, "bad\0").await, Err("La entrada debe tener entre 1 byte y 32 KiB y no contener caracteres nulos.".into()));
        h.fake.script().jobs.clear();
        h.terminals.refresh().await;
        assert!(!h.entries()[0].can_write);
        assert!(h.terminals.write(&entry.id, "after exit\n").await.is_err());
        assert_eq!(h.asked("process/write").len(), 1);
    }

    #[tokio::test]
    async fn codex_output_is_bounded_and_joined_by_thread_and_item() {
        let h = harness(Provider::Codex);
        h.ready().await;
        let delta = |thread: &str, text: String| json!({ "method": "item/commandExecution/outputDelta", "params": { "threadId": thread, "itemId": "item-a", "delta": text } });
        h.line(delta("thread-1", "x".repeat(100_000) + "TAIL"));
        let entry = h.entries().remove(0);
        assert_eq!((entry.output.len(), entry.output.ends_with("TAIL"), entry.truncated), (65_536, true, true));
        h.line(delta("thread-1", "🔭".repeat(40_000) + "TAIL"));
        let output = h.entries().remove(0).output;
        assert!(output.len() <= 65_536 && output.starts_with('🔭') && output.ends_with("TAIL"));
        h.line(delta("another-thread", "FOREIGN".into()));
        assert_eq!(h.entries()[0].output, output);
    }

    #[tokio::test]
    async fn a_reused_process_id_with_another_command_is_another_terminal() {
        let h = harness(Provider::Codex);
        h.ready().await;
        let old = h.entries().remove(0);
        h.fake.script().jobs = vec![json!({ "processId": "42", "itemId": "new-command", "command": "different server", "cwd": "D:/project" })];
        h.terminals.refresh().await;
        let replacement = h.entries().into_iter().find(|entry| entry.command == "different server").unwrap();
        assert_ne!(replacement.id, old.id);
        assert_eq!(h.state(&old.id), TerminalState::Completed);
        h.terminals.stop(&old.id).await.unwrap();
        assert!(h.asked("terminate").is_empty());
    }

    #[tokio::test]
    async fn answers_and_output_of_an_old_process_do_not_reach_the_new_one() {
        let h = harness(Provider::Codex);
        h.fake.script().hold = true;
        h.terminals.bind("thread-1");
        let old = h.terminals.refresh();
        let held = h.asked("/list").remove(0);
        h.terminals.attach("runtime-2", "D:/project");
        let answer = json!({ "id": held["id"], "result": { "data": [{ "processId": "bad", "command": "old", "cwd": "old" }] } });
        assert!(!h.terminals.observe(&answer.to_string(), "runtime-1"));
        old.await;
        assert!(h.entries().is_empty());
        h.fake.script().hold = false;
        h.ready().await;
        assert_eq!(h.entries().len(), 2);
        h.line(json!({ "method": "item/commandExecution/outputDelta", "params": { "threadId": "thread-1", "itemId": "item-a", "delta": "OLD" } }));
        assert_eq!(h.entries()[0].output, "");
    }

    #[tokio::test]
    async fn a_missing_method_or_a_broken_list_is_not_an_empty_list() {
        let h = harness(Provider::Codex);
        h.fake.script().silent_error = Some("method not found");
        h.ready().await;
        assert_eq!(h.status(), TerminalStatus::Unsupported);
        h.fake.script().silent_error = None;
        h.terminals.refresh().await;
        assert_eq!((h.status(), h.entries().len()), (TerminalStatus::Ready, 2));
        h.fake.script().list = Some(json!({ "data": [null] }));
        h.terminals.refresh().await;
        assert_eq!((h.status(), h.entries().len()), (TerminalStatus::Error, 2));
        assert_eq!(h.terminals.snapshot().error.as_deref(), Some("El proveedor devolvió una terminal no válida."));
    }

    #[tokio::test]
    async fn a_repeated_page_ends_with_an_error() {
        let h = harness(Provider::Codex);
        h.fake.script().list = Some(json!({ "data": [], "nextCursor": "same" }));
        h.ready().await;
        assert_eq!((h.status(), h.asked("/list").len()), (TerminalStatus::Error, 2));
        assert_eq!(h.asked("/list").iter().map(|request| request["params"]["cursor"].clone()).collect::<Vec<_>>(), [Value::Null, json!("same")]);
    }

    #[tokio::test]
    async fn a_poll_during_a_rejected_stop_does_not_leave_it_stopping() {
        let h = harness(Provider::Codex);
        h.ready().await;
        let id = h.entries()[0].id.clone();
        h.fake.script().hold = true;
        let stopping = h.terminals.stop(&id);
        assert_eq!(h.state(&id), TerminalState::Stopping);
        let refresh = h.terminals.refresh();
        h.reply(h.asked("/list").last().unwrap(), json!({ "data": [{ "processId": "42", "itemId": "item-a", "command": "npm run dev", "cwd": "D:/project" }] }));
        refresh.await;
        h.line(json!({ "id": h.asked("/terminate")[0]["id"], "error": { "message": "denied" } }));
        assert_eq!(stopping.await, Err("denied".into()));
        assert_eq!((h.state(&id), h.status()), (TerminalState::Running, TerminalStatus::Error));
    }

    #[tokio::test]
    async fn a_read_that_crosses_a_poll_updates_the_new_row() {
        let h = harness(Provider::Trex);
        h.ready().await;
        let id = h.entries()[0].id.clone();
        h.fake.script().hold = true;
        let read = h.terminals.read(&id);
        let refresh = h.terminals.refresh();
        h.reply(h.asked("process/list").last().unwrap(), json!({ "processes": [{ "id": "42", "itemId": "item-a", "command": "npm run dev", "cwd": "D:/project", "status": "running" }] }));
        refresh.await;
        h.reply(&h.asked("process/read")[0], json!({ "text": "new live output", "truncated": false }));
        read.await.unwrap();
        assert_eq!(h.entries().iter().find(|entry| entry.id == id).unwrap().output, "new live output");
    }

    #[tokio::test]
    async fn the_terminals_of_codex_subagents_count_once_they_are_delegated() {
        let h = harness(Provider::Codex);
        h.ready().await;
        h.line(json!({ "method": "item/started", "params": { "threadId": "thread-1", "item": { "id": "delegation", "type": "collabAgentToolCall", "receiverThreadIds": ["child"] } } }));
        h.terminals.refresh().await;
        assert!(h.asked("/list").iter().any(|request| request["params"]["threadId"] == "child"));
    }

    #[tokio::test]
    async fn claude_counts_bash_tasks_and_a_stop_waits_for_its_notice() {
        let h = harness(Provider::Claude);
        h.ready().await;
        let system = |subtype: &str, id: &str, extra: Value| {
            let mut event = json!({ "type": "system", "subtype": subtype, "session_id": "thread-1", "task_id": id });
            event.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            event
        };
        h.line(system("task_started", "subagent", json!({ "task_type": "local_agent" })));
        h.line(system("task_started", "shell", json!({ "task_type": "local_bash", "description": "npm run dev" })));
        assert_eq!(h.entries().len(), 1);
        let entry = h.entries().remove(0);
        assert_eq!((entry.command.as_str(), entry.started_at), ("npm run dev", Some(1_000)));
        h.terminals.stop(&entry.id).await.unwrap();
        assert_eq!(h.fake.script().requests[0].1["request"], json!({ "subtype": "stop_task", "task_id": "shell" }));
        assert_eq!(h.state(&entry.id), TerminalState::Stopping);
        h.line(system("task_updated", "shell", json!({ "patch": { "status": "killed" } })));
        assert_eq!(h.state(&entry.id), TerminalState::Stopped);
        h.line(system("task_started", "shell", json!({ "task_type": "local_bash" })));
        assert_eq!(h.state(&entry.id), TerminalState::Stopped);
    }

    #[tokio::test]
    async fn a_finished_claude_task_does_not_come_back_and_a_full_list_settles_the_rest() {
        let h = harness(Provider::Claude);
        h.ready().await;
        h.line(json!({ "type": "system", "subtype": "task_notification", "task_id": "old", "status": "completed" }));
        h.line(json!({ "type": "system", "subtype": "task_started", "task_id": "old", "task_type": "local_bash" }));
        assert!(h.entries().is_empty());
        h.line(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [
            { "taskId": "live", "taskType": "local_bash", "description": "watch" }, { "taskId": "agent", "taskType": "local_agent" }] }));
        assert_eq!(h.entries().len(), 1);
        h.line(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] }));
        assert_eq!(h.entries()[0].state, TerminalState::Completed);
    }

    #[tokio::test]
    async fn claude_joins_each_command_with_its_output_and_reads_only_its_own_log() {
        let h = harness(Provider::Claude);
        h.ready().await;
        h.line(json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "bash", "name": "Bash", "input": { "command": "npm run dev" } }] } }));
        h.line(json!({ "type": "system", "subtype": "task_started", "task_id": "task", "tool_use_id": "bash" }));
        h.line(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "bash", "content": "Local server ready" }] } }));
        let entry = h.entries().remove(0);
        assert_eq!((entry.command.as_str(), entry.output.as_str()), ("npm run dev", "Local server ready"));
        h.line(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [{ "task_id": "task", "task_type": "local_bash", "description": "Short provider label" }] }));
        assert_eq!(h.entries()[0].command, "npm run dev");
        h.terminals.read(&entry.id).await.unwrap();
        assert_eq!(h.fake.script().logs, [("runtime-1".to_string(), "task".to_string())]);
        assert_eq!(h.entries()[0].output, "provider log");
    }

    #[tokio::test]
    async fn trex_keeps_the_output_it_reads_and_stops_with_the_owned_id() {
        let h = harness(Provider::Trex);
        h.ready().await;
        let id = h.entries()[0].id.clone();
        h.terminals.read(&id).await.unwrap();
        assert_eq!((h.entries()[0].output.as_str(), h.entries()[0].truncated), ("tail of output", true));
        h.terminals.stop(&id).await.unwrap();
        assert_eq!(h.asked("process/stop")[0]["params"], json!({ "sessionId": "thread-1", "processId": "42" }));
    }

    #[tokio::test]
    async fn past_commands_and_finished_ones_are_not_terminals() {
        let h = harness(Provider::Codex);
        h.fake.script().jobs.clear();
        h.ready().await;
        h.line(json!({ "id": "history", "result": { "data": [{ "type": "commandExecution", "id": "past", "command": "npm run dev", "status": "inProgress" }] } }));
        h.line(json!({ "method": "item/completed", "params": { "threadId": "thread-1", "item": { "type": "commandExecution", "id": "past", "command": "npm run dev", "status": "completed" } } }));
        assert!(h.entries().is_empty());
    }

    // --- Lo que en la ventana dependía de sus temporizadores ---

    #[tokio::test(start_paused = true)]
    async fn it_asks_again_every_so_often_until_the_process_closes_and_only_tells_when_something_changed() {
        let h = harness(Provider::Codex);
        h.ready().await;
        let (mut changes, seen) = (h.terminals.changes(), h.asked("/list").len());
        changes.mark_unchanged();
        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!((h.asked("/list").len() - seen, changes.has_changed().unwrap()), (2, false));
        h.fake.script().jobs.pop();
        tokio::time::sleep(Duration::from_millis(2_500)).await;
        assert!(changes.has_changed().unwrap());
        h.terminals.detach();
        let asked = h.asked("/list").len();
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(h.asked("/list").len(), asked);
        assert_eq!(h.entries().iter().map(|entry| (entry.state, entry.can_stop)).collect::<Vec<_>>(), [(TerminalState::Unknown, false), (TerminalState::Completed, false)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_question_without_answer_and_a_stop_without_notice_give_up() {
        let codex = harness(Provider::Codex);
        codex.fake.script().hold = true;
        codex.ready().await;
        assert_eq!(codex.terminals.snapshot().error.as_deref(), Some("El proveedor no respondió a la consulta de terminales."));

        let claude = harness(Provider::Claude);
        claude.ready().await;
        claude.line(json!({ "type": "system", "subtype": "task_started", "task_id": "shell", "task_type": "local_bash" }));
        let id = claude.entries()[0].id.clone();
        claude.terminals.stop(&id).await.unwrap();
        tokio::time::sleep(Duration::from_millis(7_100)).await;
        assert_eq!((claude.state(&id), claude.status()), (TerminalState::Running, TerminalStatus::Error));
        assert_eq!(claude.terminals.snapshot().error.as_deref(), Some("Claude aún no confirmó el cierre. Puedes volver a consultar la terminal."));
    }

    #[tokio::test]
    async fn a_question_that_cannot_be_written_fails_with_the_reason() {
        struct Broken;
        impl Backend for Broken {
            fn call(&self, _: &str, _: Value) -> BoxFuture<Result<Value, Failure>> { Box::pin(async { Err("La sesión s ya no está activa.".into()) }) }
            fn spawn_agent(&self, _: Value, _: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> { Box::pin(async { Ok(()) }) }
            fn now(&self) -> u64 { 0 }
            fn uuid(&self) -> String { String::new() }
        }
        let terminals = AgentTerminals::new(Arc::new(Broken), Some(Provider::Codex));
        terminals.attach("s", "");
        terminals.bind("thread");
        tick().await;
        assert_eq!(terminals.snapshot(), TerminalSnapshot { status: TerminalStatus::Error, entries: Vec::new(), error: Some("La sesión s ya no está activa.".into()) });
    }

    #[tokio::test]
    async fn the_snapshot_keeps_the_names_the_window_reads() {
        let h = harness(Provider::Codex);
        h.fake.script().jobs.pop();
        h.ready().await;
        assert_eq!(serde_json::to_value(h.terminals.snapshot()).unwrap(), json!({ "status": "ready", "error": null, "entries": [{
            "id": "[\"runtime-1\",\"thread-1\",\"42\",\"item-a\"]", "command": "npm run dev", "cwd": "D:/project", "startedAt": null, "state": "running",
            "output": "", "truncated": false, "exitCode": null, "canStop": true, "canWrite": false }] }));
    }
}
