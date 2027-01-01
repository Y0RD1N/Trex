//! Los subagentes que lanza cada asistente. De `src/nativeSubagents.ts`.
//!
//! Cada sesión tiene su árbol y lo alimenta con los mensajes que lee del asistente. Los de un historial se marcan con
//! `historical`: cuentan qué hubo, pero no si algo sigue en marcha.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

use crate::backend::{Backend, BoxFuture};
use crate::json::{list, record, text, truthy, Fields, Json};
use crate::text::{head, len16, parse_date, trim};

const MAX_CHILDREN: usize = 64;
const MAX_ENTRIES: usize = 100;
const MAX_TEXT: usize = 4000;
/// Avisos de Codex que pueden llegar antes que el del propio subagente, y cuántos se guardan.
const EARLY_THREADS: usize = 16;
const EARLY_EVENTS: usize = 20;
const UNNAMED: &str = "Subagente";

static AGENT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?-u:\b)agentId:\s*([a-z0-9_-]{1,128})(?-u:\b)").expect("expresión fija"));
/// Claude contesta esto al lanzar un subagente en segundo plano: no es su resultado.
static LAUNCHED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u:\b)async_launched(?-u:\b)").expect("expresión fija"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NativeStatus { Starting, Running, Waiting, Idle, Completed, Failed, Interrupted, Unknown }

impl NativeStatus {
    pub fn is_final(self) -> bool { matches!(self, Self::Completed | Self::Failed | Self::Interrupted) }

    /// Lo que se puede asegurar cuando ya nadie informa: solo que terminó, si terminó.
    fn settled(self) -> Self { if self.is_final() { self } else { Self::Unknown } }

    /// Lo que se apunta en la actividad al llegar a este estado.
    fn event(self) -> Option<&'static str> {
        match self {
            Self::Running => Some("Trabajo iniciado"),
            Self::Waiting => Some("Espera una respuesta"),
            Self::Idle => Some("Trabajo en reposo"),
            Self::Completed => Some("Trabajo completado"),
            Self::Failed => Some("El proveedor informó un fallo"),
            Self::Interrupted => Some("Trabajo interrumpido"),
            Self::Starting | Self::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NativeEntryKind { Assistant, Message, Activity }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeEntry {
    pub id: String,
    pub kind: NativeEntryKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeChild {
    pub id: String,
    /// Otro subagente o la conversación principal.
    pub parent: String,
    pub title: String,
    pub prompt: String,
    pub status: NativeStatus,
    pub historical: bool,
    pub entries: Vec<NativeEntry>,
    /// Con qué id se pide su transcripción.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
}

/// Un subagente en la lista de chats: lo justo para dibujar su fila debajo del suyo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub id: String,
    /// Otro subagente de la lista. Con cualquier otra cosa cuelga del chat.
    #[serde(default)]
    pub parent: String,
    pub title: String,
    pub status: NativeStatus,
    /// Es de un equipo de Trex: no lo lanzó el asistente por su cuenta.
    #[serde(default)]
    pub team: bool,
}

impl From<&NativeChild> for Branch {
    fn from(child: &NativeChild) -> Self { Self { id: child.id.clone(), parent: child.parent.clone(), title: child.title.clone(), status: child.status, team: false } }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeHistoryPage {
    pub entries: Vec<NativeEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Lee la transcripción de un subagente, por páginas. La pone la sesión, que es quien habla con el asistente.
pub type Reader = Arc<dyn Fn(NativeChild, Option<String>) -> BoxFuture<Result<NativeHistoryPage, String>> + Send + Sync>;

/// Lo que se conserva entre dos arranques: el árbol, sin encargos ni actividad.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSubagents { root: String, children: Vec<NativeChild>, links: Vec<(String, String)> }

pub struct NativeSubagents {
    backend: Arc<dyn Backend>,
    tree: Mutex<Tree>,
    reader: Mutex<Option<Reader>>,
    changes: watch::Sender<u64>,
}

impl NativeSubagents {
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Self> {
        Arc::new(Self { backend, tree: Mutex::default(), reader: Mutex::default(), changes: watch::Sender::default() })
    }

    fn lock(&self) -> MutexGuard<'_, Tree> { self.tree.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    /// Cambia el árbol y avisa una vez, si cambió algo.
    fn change<T>(&self, work: impl FnOnce(&mut Tree) -> T) -> T {
        let mut tree = self.lock();
        tree.now = self.backend.now();
        let result = work(&mut tree);
        if std::mem::take(&mut tree.changed) { self.changes.send_modify(|version| *version += 1); }
        result
    }

    /// Mira los subagentes sin copiarlos, en el orden en que aparecieron.
    pub fn inspect<T>(&self, look: impl FnOnce(&[NativeChild]) -> T) -> T { look(&self.lock().children) }

    pub fn snapshot(&self) -> Vec<NativeChild> { self.inspect(<[_]>::to_vec) }

    /// Cambia cada vez que lo hace el árbol.
    pub fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }

    /// La conversación principal, o vacío si aún no se sabe.
    pub fn root_id(&self) -> String { self.lock().root.clone() }

    pub fn has(&self, id: &str) -> bool { self.lock().child(id).is_some() }

    /// El id que acabó teniendo: al principio puede conocerse solo la llamada que lo pidió.
    pub fn resolve(&self, id: &str) -> String { self.lock().resolve(id) }

    /// Informa en directo de este subagente (Antigravity).
    pub fn is_acp_live(&self, id: &str) -> bool { self.lock().acp_live.contains(id) }

    /// `reader` no debe retener la sesión: que guarde un `Weak`.
    pub fn set_reader(&self, reader: Option<Reader>) { *self.reader.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = reader; }

    fn reader(&self) -> Option<Reader> { self.reader.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() }

    pub fn can_read(&self, id: &str) -> bool { self.reader().is_some() && self.readable(id).is_some() }

    fn readable(&self, id: &str) -> Option<NativeChild> {
        let tree = self.lock();
        tree.child(&tree.resolve(id)).filter(|child| child.transcript_id.is_some()).cloned()
    }

    /// La transcripción de un subagente; `cursor` pide la página anterior a la última leída.
    pub fn read(&self, id: &str, cursor: Option<&str>) -> BoxFuture<Result<NativeHistoryPage, String>> {
        match (self.reader(), self.readable(id)) {
            (Some(reader), Some(child)) => reader(child, cursor.map(str::to_string)),
            _ => Box::pin(async { Ok(NativeHistoryPage::default()) }),
        }
    }

    /// Dice de qué conversación son. Con otra se empieza de cero.
    pub fn bind(&self, root: &str) { self.change(|tree| tree.bind(root)); }

    /// El asistente se cerró: lo que no había terminado queda sin confirmar.
    pub fn disconnected(&self) { self.change(Tree::disconnected); }

    /// Conversación nueva.
    pub fn reset(&self) { self.change(|tree| { tree.clear(); tree.root.clear(); tree.restored = None; }); }

    pub fn saved(&self) -> Option<SavedSubagents> { self.lock().saved() }

    /// Lo guardado en otro arranque. Se usa en `bind`, si es de esa conversación.
    pub fn restore(&self, saved: SavedSubagents) { self.lock().restored = Some(saved); }

    pub fn codex(&self, message: &Json, historical: bool) { self.change(|tree| tree.codex(message, historical)); }

    pub fn codex_thread(&self, thread: &Value, historical: bool) { self.change(|tree| tree.codex_thread(thread, historical)); }

    /// Los turnos guardados de la conversación principal, o de `thread`.
    pub fn codex_history(&self, turns: &[Value], thread: Option<&str>) {
        self.change(|tree| { let thread = thread.map_or_else(|| tree.root.clone(), str::to_string); tree.codex_history(turns, &thread); });
    }

    pub fn claude(&self, event: &Json, historical: bool) { self.change(|tree| tree.claude(event, historical)); }

    /// Una novedad de Antigravity. Es `true` si trata de un subagente y no de la conversación principal.
    pub fn acp(&self, session: &str, update: &Json, historical: bool) -> bool { self.change(|tree| tree.acp(session, update, historical)) }
}

/// Lo que cambia de un subagente; lo que falta se queda como estaba.
#[derive(Default)]
struct Patch {
    /// Si es nuevo, de quién hereda lo demás: la llamada que lo pidió.
    from: Option<NativeChild>,
    parent: Option<String>,
    title: Option<String>,
    prompt: Option<String>,
    status: Option<NativeStatus>,
    transcript_id: Option<String>,
    run: Option<String>,
    turn: Option<String>,
}

impl Patch { fn status(status: NativeStatus) -> Self { Self { status: Some(status), ..Self::default() } } }

#[derive(Default)]
struct Tree {
    root: String,
    children: Vec<NativeChild>,
    /// Ids provisionales y el definitivo de cada uno.
    links: Vec<(String, String)>,
    /// Lo que llegó de subagentes que todavía no se conocen.
    pending_claude: HashMap<String, Json>,
    early_codex: HashMap<String, Vec<Json>>,
    acp_live: HashSet<String>,
    acp_chunks: HashSet<(String, String, String)>,
    restored: Option<SavedSubagents>,
    sequence: u64,
    now: u64,
    changed: bool,
}

impl Tree {
    fn child(&self, id: &str) -> Option<&NativeChild> { self.children.iter().find(|child| child.id == id) }
    fn child_mut(&mut self, id: &str) -> Option<&mut NativeChild> { self.children.iter_mut().find(|child| child.id == id) }
    fn has(&self, id: &str) -> bool { self.child(id).is_some() }

    fn remove(&mut self, id: &str) -> Option<NativeChild> {
        let index = self.children.iter().position(|child| child.id == id)?;
        self.changed = true;
        Some(self.children.remove(index))
    }

    fn resolve(&self, id: &str) -> String { self.links.iter().find(|(from, _)| from == id).map_or(id, |(_, to)| to).to_string() }

    fn link(&mut self, from: &str, to: &str) {
        match self.links.iter_mut().find(|(known, _)| known == from) {
            Some((_, target)) => *target = to.into(),
            None => self.links.push((from.into(), to.into())),
        }
    }

    fn clear(&mut self) {
        self.children.clear();
        self.links.clear();
        self.pending_claude.clear();
        self.early_codex.clear();
        self.acp_live.clear();
        self.acp_chunks.clear();
        self.changed = true;
    }

    fn bind(&mut self, root: &str) {
        if root.is_empty() || root == self.root { return; }
        self.clear();
        self.root = root.into();
        let Some(SavedSubagents { mut children, links, .. }) = self.restored.take().filter(|saved| saved.root == root) else { return };
        children.drain(..children.len().saturating_sub(MAX_CHILDREN));
        for child in &mut children { (child.historical, child.status) = (true, child.status.settled()); }
        self.children = children;
        self.links = links.into_iter().filter(|(_, to)| self.has(to)).collect();
    }

    fn disconnected(&mut self) {
        self.acp_live.clear();
        self.acp_chunks.clear();
        self.early_codex.clear();
        self.pending_claude.clear();
        for child in &mut self.children { (child.historical, child.status) = (true, child.status.settled()); }
        self.changed = true;
    }

    fn saved(&self) -> Option<SavedSubagents> {
        if self.root.is_empty() || self.children.is_empty() { return None; }
        let children = self.children.iter().map(|child| NativeChild { id: child.id.clone(), parent: child.parent.clone(), title: child.title.clone(), prompt: String::new(),
            status: child.status.settled(), historical: true, entries: Vec::new(), transcript_id: child.transcript_id.clone(), run: child.run.clone(), turn: child.turn.clone() }).collect();
        Some(SavedSubagents { root: self.root.clone(), children, links: self.links[self.links.len().saturating_sub(MAX_CHILDREN)..].to_vec() })
    }

    /// Cambia un subagente, o lo añade si no se conocía. Un historial no pisa lo que ya se vio en directo.
    fn patch(&mut self, id: &str, patch: Patch, historical: bool) {
        if id.is_empty() || len16(id) > 256 || id == self.root { return; }
        let known = self.child(id).map(|child| (child.status, child.historical));
        if let Some((_, false)) = known.filter(|_| historical) {
            if let Some(child) = self.child_mut(id) { child.transcript_id = child.transcript_id.take().or(patch.transcript_id); }
            self.changed = true;
            return;
        }
        let from = patch.from.filter(|_| known.is_none());
        let status = patch.status.or(from.as_ref().map(|from| from.status));
        if known.is_none() {
            if self.children.len() >= MAX_CHILDREN { return; }
            self.children.push(match from {
                Some(from) => NativeChild { id: id.into(), ..from },
                None => NativeChild { id: id.into(), parent: self.root.clone(), title: UNNAMED.into(), prompt: String::new(), status: NativeStatus::Unknown, historical,
                    entries: Vec::new(), transcript_id: None, run: None, turn: None },
            });
        }
        let Some(child) = self.child_mut(id) else { return };
        child.historical = historical;
        if let Some(parent) = patch.parent { child.parent = parent; }
        if let Some(title) = patch.title { child.title = title; }
        if let Some(prompt) = patch.prompt { child.prompt = prompt; }
        if let Some(status) = patch.status { child.status = status; }
        child.transcript_id = patch.transcript_id.or(child.transcript_id.take());
        child.run = patch.run.or(child.run.take());
        child.turn = patch.turn.or(child.turn.take());
        self.changed = true;
        if let Some(event) = status.filter(|status| known.map(|(before, _)| before) != Some(*status)).and_then(NativeStatus::event) {
            self.sequence += 1;
            let entry = format!("state:{}:{}", self.now, self.sequence);
            self.entry(id, NativeEntryKind::Activity, &entry, event, false);
        }
    }

    /// Apunta algo que dijo o hizo. Con el mismo id lo sustituye, o lo continúa con `append`.
    fn entry(&mut self, id: &str, kind: NativeEntryKind, entry: &str, content: &str, append: bool) {
        let now = self.now;
        let Some(child) = self.child_mut(id).filter(|_| !content.is_empty()) else { return };
        let at = (!child.historical).then_some(now);
        match child.entries.iter_mut().find(|old| old.id == entry && old.kind == kind) {
            Some(old) => {
                let start = if append { std::mem::take(&mut old.text) } else { String::new() };
                old.text = clip(start + content);
                old.at = old.at.or(at);
            }
            None => child.entries.push(NativeEntry { id: entry.into(), kind, text: head(content, MAX_TEXT).into(), at }),
        }
        let extra = child.entries.len().saturating_sub(MAX_ENTRIES);
        child.entries.drain(..extra);
        self.changed = true;
    }

    // --- Codex: cada subagente es otro hilo del mismo proceso ---

    fn codex(&mut self, message: &Json, historical: bool) {
        let (method, Some(params)) = (message.text("method"), message.record("params")) else { return };
        if method == "thread/started" { self.codex_thread(params.field("thread"), historical); return; }
        let thread = params.text("threadId");
        if thread.is_empty() || self.root.is_empty() { return; }
        if thread != self.root && !self.has(thread) {
            let early = matches!(method, "turn/started" | "turn/completed" | "item/started" | "item/completed" | "item/agentMessage/delta");
            if early && !historical && (self.early_codex.contains_key(thread) || self.early_codex.len() < EARLY_THREADS) {
                let pending = self.early_codex.entry(thread.into()).or_default();
                if pending.len() < EARLY_EVENTS { pending.push(message.clone()); }
            }
            return;
        }
        self.codex_event(method, thread, params.record("item"), params.record("turn"), params, historical);
    }

    fn codex_event(&mut self, method: &str, thread: &str, item: Option<&Json>, turn: Option<&Json>, params: &Json, historical: bool) {
        if let Some(item) = item {
            match item.text("type") {
                "subAgentActivity" => self.codex_activity(thread, item, historical),
                "collabAgentToolCall" if matches!(method, "item/started" | "item/completed") => self.codex_collab(method, thread, item, historical),
                _ => {}
            }
        }
        if thread == self.root { return; }
        let Some(child) = self.child(thread) else { return };
        let (current, over) = (child.turn.clone().unwrap_or_default(), child.status.is_final());
        let turn_id = text(either(turn.map_or(&Value::Null, |turn| turn.field("id")), params.field("turnId")));
        let in_turn = |status| Patch { turn: Some(turn_id.into()), ..Patch::status(status) };
        match (method, item) {
            ("turn/started", _) if !historical && (turn_id.is_empty() || current != turn_id) => self.patch(thread, in_turn(NativeStatus::Running), false),
            ("turn/completed", _) if historical || current.is_empty() || turn_id.is_empty() || current == turn_id => {
                if let Some(status) = turn.and_then(|turn| ended(turn.field("status"))) { self.patch(thread, in_turn(status), historical); }
            }
            ("thread/status/changed", _) if !historical => {
                let status = params.field("status");
                let waits = |flag: &Value| matches!(text(flag), "waitingOnApproval" | "waitingOnUserInput");
                let next = match status.text("type") {
                    "active" if status.list("activeFlags").iter().any(waits) => NativeStatus::Waiting,
                    "active" => NativeStatus::Running,
                    "idle" if !over => NativeStatus::Idle,
                    "notLoaded" if !over => NativeStatus::Unknown,
                    "systemError" => NativeStatus::Failed,
                    _ => return,
                };
                self.patch(thread, Patch::status(next), false);
            }
            ("item/agentMessage/delta", _) => self.entry(thread, NativeEntryKind::Assistant, params.text("itemId"), params.text("delta"), true),
            ("item/completed", Some(item)) if item.text("type") == "agentMessage" => self.entry(thread, NativeEntryKind::Assistant, item.text("id"), item.text("text"), false),
            ("item/started", Some(item)) => self.entry(thread, NativeEntryKind::Activity, item.text("id"), &codex_activity(item), false),
            ("turn/plan/updated", _) => self.entry(thread, NativeEntryKind::Activity, &format!("plan:{turn_id}"), &steps(params.field("plan"), "step"), false),
            _ => {}
        }
    }

    fn codex_activity(&mut self, thread: &str, item: &Json, historical: bool) {
        let (receiver, started) = (item.text("agentThreadId"), item.text("kind") == "started");
        let known = self.has(receiver);
        if receiver == thread || !(started || known) { return; }
        let path = item.text("agentPath");
        self.patch(receiver, Patch {
            parent: Some(self.child(receiver).map_or(thread, |child| &child.parent).into()),
            title: (!known && !path.is_empty()).then(|| title(path, "Subagente Codex")),
            status: ended(item.field("kind")).or((started && !historical).then_some(NativeStatus::Running)),
            transcript_id: Some(receiver.into()),
            ..Patch::default()
        }, historical);
        self.flush_codex(receiver);
    }

    /// Codex delega con una herramienta: primero se ve la llamada y luego a qué hilos llegó.
    fn codex_collab(&mut self, method: &str, thread: &str, item: &Json, historical: bool) {
        let (id, spawn) = (item.text("id"), matches!(item.text("tool"), "spawnAgent" | "spawn_agent"));
        let prompt = head(item.text("prompt"), MAX_TEXT);
        let named = (!prompt.is_empty()).then(|| title(prompt, "Subagente Codex"));
        let receivers: Vec<&str> = item.list("receiverThreadIds").iter().map(text).filter(|receiver| !receiver.is_empty()).collect();
        let placeholder = format!("codex-call:{id}");
        if spawn && receivers.is_empty() && !id.is_empty() && !self.links.iter().any(|(from, _)| *from == placeholder) {
            let status = match ended(item.field("status")) {
                Some(outcome @ (NativeStatus::Failed | NativeStatus::Interrupted)) => outcome,
                _ if historical || method == "item/completed" => NativeStatus::Unknown,
                _ => NativeStatus::Starting,
            };
            self.patch(&placeholder, Patch { parent: Some(thread.into()), prompt: Some(prompt.into()), title: Some(title(prompt, "Subagente Codex")), ..Patch::status(status) }, historical);
        }
        for receiver in receivers {
            if receiver == thread || receiver == self.root { continue; }
            if spawn {
                if !id.is_empty() { self.link(&placeholder, receiver); }
                self.remove(&placeholder);
                let nickname = blocks(item.field("receiverAgents")).find(|agent| agent.text("threadId") == receiver).map_or("", |agent| agent.text("agentNickname"));
                self.patch(receiver, Patch {
                    parent: Some(self.child(receiver).map_or(thread, |child| &child.parent).into()),
                    title: named.clone().or((!nickname.is_empty()).then(|| nickname.into())),
                    prompt: (!prompt.is_empty()).then(|| prompt.into()),
                    transcript_id: Some(receiver.into()),
                    ..Patch::default()
                }, historical);
            }
            let state = item.field("agentsStates").field(receiver);
            let status = ended(state.field("status")).or(match state.text("status") {
                "running" if !historical => Some(NativeStatus::Running),
                "pendingInit" if !historical => Some(NativeStatus::Starting),
                _ => None,
            });
            if let Some(status) = status.filter(|_| self.has(receiver)) { self.patch(receiver, Patch::status(status), historical); }
            self.entry(receiver, NativeEntryKind::Assistant, id, state.text("message"), false);
            self.flush_codex(receiver);
        }
    }

    /// Ya se sabe quién es: se lee lo que había llegado antes.
    fn flush_codex(&mut self, id: &str) {
        for event in self.early_codex.remove(id).unwrap_or_default() { self.codex(&event, false); }
    }

    fn codex_thread(&mut self, thread: &Value, historical: bool) {
        let source = thread.field("source").field("subAgent").field("thread_spawn");
        let (id, parent) = (thread.text("id"), text(either(thread.field("parentThreadId"), source.field("parent_thread_id"))));
        if id.is_empty() || parent.is_empty() || id == parent || id == self.root || !(parent == self.root || self.has(parent)) { return; }
        let previous = self.child(id);
        if previous.is_some_and(|child| child.parent != parent) { return; }
        let prompt = thread.text("preview");
        let label = [thread.text("name"), thread.text("agentNickname"), source.text("agent_nickname"), prompt].into_iter().find(|label| !label.is_empty()).unwrap_or("");
        let patch = Patch {
            parent: Some(parent.into()),
            title: previous.is_none_or(|child| child.title == UNNAMED).then(|| title(label, "Subagente Codex")),
            prompt: (!prompt.is_empty() && previous.is_none_or(|child| child.prompt.is_empty())).then(|| head(prompt, MAX_TEXT).into()),
            status: (!historical && thread.field("status").text("type") == "active").then_some(NativeStatus::Running),
            transcript_id: Some(id.into()),
            ..Patch::default()
        };
        self.patch(id, patch, historical);
        self.flush_codex(id);
    }

    fn codex_history(&mut self, turns: &[Value], thread: &str) {
        if self.root.is_empty() || (thread != self.root && !self.has(thread)) { return; }
        let none = Json::new();
        for turn in turns.iter().filter_map(record) {
            for item in blocks(turn.field("items")) { self.codex_event("item/completed", thread, Some(item), None, &none, true); }
            if thread != self.root { self.codex_event("turn/completed", thread, None, Some(turn), &none, true); }
        }
    }

    // --- Claude: cada subagente es una tarea, y sus mensajes dicen qué llamada los pidió ---

    fn claude(&mut self, event: &Json, historical: bool) {
        let session = event.text("session_id");
        if self.root.is_empty() || !(session.is_empty() || session == self.root) { return; }
        let kind = event.text("type");
        if kind == "system" && event.text("subtype") == "background_tasks_changed" && !historical {
            for task in blocks(event.field("tasks")).filter(|task| task.text("task_type") == "local_agent" && !truthy(task.field("ambient"))) {
                let mut task = task.clone();
                task.insert("type".into(), "system".into());
                task.insert("subtype".into(), "task_started".into());
                self.claude(&task, false);
            }
            return;
        }
        if kind == "system" && !event.text("task_id").is_empty() { self.claude_task(event, historical); return; }
        let call = event.text("parent_tool_use_id");
        let child = Some(self.resolve(call)).filter(|id| !id.is_empty()).unwrap_or_else(|| event.text("agent_id").into());
        // Que hable es la prueba de que está en marcha.
        let status = self.child(&child).map(|child| child.status);
        if !historical && kind == "assistant" && matches!(status, Some(NativeStatus::Starting | NativeStatus::Unknown)) {
            self.patch(&child, Patch::status(NativeStatus::Running), false);
        }
        let child = status.map(|_| child.as_str());
        match (kind, child) {
            ("stream_event", Some(child)) => self.claude_stream(child, event),
            // Lo de un subagente que no se conoce no se le puede atribuir a nadie.
            ("assistant" | "user", _) => self.claude_message(event, child, call.is_empty() || child.is_some(), historical),
            _ => {}
        }
    }

    fn claude_task(&mut self, event: &Json, historical: bool) {
        let (id, call, subtype, task_type) = (event.text("task_id"), event.text("tool_use_id"), event.text("subtype"), event.text("task_type"));
        let linked = Some(self.resolve(call)).filter(|linked| !linked.is_empty())
            .or_else(|| self.children.iter().find(|child| child.transcript_id.as_deref() == Some(id)).map(|child| child.id.clone())).unwrap_or_default();
        if truthy(event.field("ambient")) || !matches!(task_type, "" | "local_agent") { return; }
        let known = self.has(id) || self.has(&linked);
        if subtype != "task_started" && !known {
            if self.pending_claude.len() < MAX_CHILDREN { self.pending_claude.insert(id.into(), event.clone()); }
            return;
        }
        if !known && task_type != "local_agent" { return; }
        // Un aviso rezagado de una ejecución anterior no cierra la actual.
        let run = event.text("run_id");
        let last = self.child(id).or_else(|| self.child(&linked)).and_then(|child| child.run.clone()).unwrap_or_default();
        if !run.is_empty() && !last.is_empty() && run < last.as_str() { return; }
        let mut from = None;
        if !linked.is_empty() && linked != id {
            if !call.is_empty() { self.link(call, id); }
            self.link(&linked, id);
            for (_, to) in self.links.iter_mut().filter(|(_, to)| *to == linked) { *to = id.into(); }
            from = self.remove(&linked);
        }
        let previous = self.child(id).or(from.as_ref());
        let parent = [self.resolve(event.text("parent_task_id")), previous.map(|child| child.parent.clone()).unwrap_or_default()].into_iter().find(|parent| !parent.is_empty());
        let description = Some(event.text("description")).filter(|description| !description.is_empty() && previous.is_none_or(|child| child.prompt.is_empty()));
        let again = !run.is_empty() && run != last;
        let started = subtype == "task_started" && (again || previous.is_none_or(|child| !child.status.is_final()));
        self.patch(id, Patch {
            parent: Some(parent.unwrap_or_else(|| self.root.clone())),
            title: description.map(|description| title(description, "Subagente Claude")),
            prompt: description.map(|description| head(description, MAX_TEXT).into()),
            status: ended(either(event.field("patch").field("status"), event.field("status"))).or(started.then_some(NativeStatus::Running)),
            transcript_id: Some(id.into()),
            run: (!run.is_empty()).then(|| run.into()),
            from,
            ..Patch::default()
        }, historical);
        let uses = event.field("usage").number("tool_uses").map(|uses| format!("{uses} usos de herramientas")).unwrap_or_default();
        let summary = [event.text("summary"), event.text("last_tool_name"), &uses].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let kind = if subtype == "task_notification" { NativeEntryKind::Assistant } else { NativeEntryKind::Activity };
        let uuid = event.text("uuid");
        self.entry(id, kind, &if uuid.is_empty() { format!("{subtype}:{summary}") } else { uuid.into() }, &summary, false);
        if let Some(pending) = self.pending_claude.remove(id) { self.claude(&pending, historical); }
    }

    fn claude_stream(&mut self, child: &str, event: &Json) {
        let (stream, turn) = (event.field("event"), self.child(child).and_then(|child| child.turn.clone()).unwrap_or_default());
        match stream.text("type") {
            "message_start" => {
                let turn = [stream.field("message").text("id"), event.text("uuid"), &turn].into_iter().find(|turn| !turn.is_empty()).map(str::to_string);
                self.patch(child, Patch { turn, ..Patch::status(NativeStatus::Running) }, false);
            }
            "content_block_delta" if !turn.is_empty() && stream.field("delta").text("type") == "text_delta" => {
                self.entry(child, NativeEntryKind::Assistant, &format!("{turn}:{}", stream.field("index")), stream.field("delta").text("text"), true);
            }
            _ => {}
        }
    }

    fn claude_message(&mut self, event: &Json, child: Option<&str>, owned: bool, historical: bool) {
        let message = event.field("message");
        for (index, block) in blocks(message.field("content")).enumerate() {
            let id = block.text("id");
            match (block.text("type"), child) {
                ("tool_use", _) if matches!(block.text("name"), "Task" | "Agent") && !id.is_empty() && owned => {
                    let (description, prompt) = (block.field("input").text("description"), block.field("input").text("prompt"));
                    let (call, first) = (self.resolve(id), if prompt.is_empty() { description } else { prompt });
                    let fresh = !historical && !self.has(&call);
                    self.patch(&call, Patch {
                        parent: Some(child.unwrap_or(&self.root).into()),
                        title: Some(title(if description.is_empty() { head(prompt, MAX_TEXT) } else { description }, "Subagente Claude")),
                        prompt: Some(head(first, MAX_TEXT).into()),
                        status: fresh.then_some(NativeStatus::Starting),
                        ..Patch::default()
                    }, historical);
                }
                ("tool_result", _) => self.claude_result(event, block, historical),
                ("tool_use", Some(child)) => self.entry(child, NativeEntryKind::Activity, id, block.text("name"), false),
                ("text", Some(child)) if event.text("type") == "assistant" => {
                    let message_id = Some(text(either(message.field("id"), event.field("uuid")))).filter(|id| !id.is_empty()).unwrap_or("message");
                    self.entry(child, NativeEntryKind::Assistant, &format!("{message_id}:{index}"), block.text("text"), false);
                }
                _ => {}
            }
        }
    }

    /// La respuesta a la llamada que lo pidió: trae su resultado y, a veces, su id.
    fn claude_result(&mut self, event: &Json, block: &Json, historical: bool) {
        let call = block.text("tool_use_id");
        let linked = self.resolve(call);
        let Some(child) = self.child(&linked) else { return };
        let (content, extra) = (block.field("content"), event.field("toolUseResult"));
        let result = body(content);
        let native = Some(text(either(event.field("agentId"), extra.field("agentId")))).filter(|id| !id.is_empty())
            .or_else(|| AGENT_ID.captures(&result).and_then(|found| found.get(1)).map(|id| id.as_str())).or(child.transcript_id.as_deref()).map(str::to_string);
        if let Some(native) = native.as_deref().filter(|native| *native != linked && self.has(native)) {
            self.link(call, native);
            self.remove(&linked);
        }
        let key = self.resolve(call);
        let status = if block.flag("is_error") { Some(NativeStatus::Failed) }
            else { ended(either(event.field("agentStatus"), either(extra.field("status"), content.field("status")))) };
        self.patch(&key, Patch { transcript_id: native, status, ..Patch::default() }, historical);
        if !LAUNCHED.is_match(&result) { self.entry(&key, NativeEntryKind::Assistant, &format!("result:{call}"), &result, false); }
    }

    // --- Antigravity: cada subagente es otra sesión del protocolo ---

    fn acp(&mut self, session: &str, update: &Json, historical: bool) -> bool {
        let kind = update.text("sessionUpdate");
        if self.root.is_empty() { return false; }
        if kind == "subagent_update" { self.acp_child(session, update, historical); return true; }
        let tool = matches!(kind, "tool_call" | "tool_call_update");
        if session == self.root && tool { self.acp_call(update, historical); }
        if session == self.root || !self.has(session) { return false; }
        match kind {
            "agent_message_chunk" | "session_message" | "session_message_chunk" => {
                let (content, id) = (update.field("content"), Some(update.text("messageId")).filter(|id| !id.is_empty()).unwrap_or("acp-message"));
                let (key, chunk) = ((session.to_string(), id.to_string(), kind.to_string()), kind.ends_with("_chunk"));
                let append = chunk && (!historical || self.acp_chunks.contains(&key));
                if historical && chunk && self.acp_chunks.len() < MAX_CHILDREN * MAX_ENTRIES { self.acp_chunks.insert(key); }
                let said = Some(body(content)).filter(|said| !said.is_empty()).unwrap_or_else(|| content.text("text").into());
                self.entry(session, if kind == "agent_message_chunk" { NativeEntryKind::Assistant } else { NativeEntryKind::Message }, id, &said, append);
            }
            "plan" => self.entry(session, NativeEntryKind::Activity, "plan", &steps(update.field("entries"), "content"), false),
            _ if tool => {
                let label = [update.text("title"), update.text("kind"), "Herramienta"].into_iter().find(|label| !label.is_empty()).unwrap_or_default();
                let status = update.text("status");
                self.entry(session, NativeEntryKind::Activity, update.text("toolCallId"), &if status.is_empty() { label.into() } else { format!("{label} · {status}") }, false);
            }
            _ => {}
        }
        true
    }

    fn acp_child(&mut self, session: &str, update: &Json, historical: bool) {
        let id = update.text("sessionId");
        if (session != self.root && !self.has(session)) || id.is_empty() || id == session || self.child(id).is_some_and(|child| child.parent != session) { return; }
        let state = update.field("state");
        let status = match state.text("state") {
            "running" => Some(NativeStatus::Running),
            "requires_action" => Some(NativeStatus::Waiting),
            "idle" => Some(ended(state.field("stopReason")).unwrap_or(if state.text("stopReason") == "end_turn" { NativeStatus::Completed } else { NativeStatus::Idle })),
            "unknown" => Some(NativeStatus::Unknown),
            _ => update.get("state").filter(|state| state.is_null()).map(|_| NativeStatus::Unknown),
        };
        self.patch(id, Patch {
            parent: Some(session.into()),
            title: update.field("title").as_str().map(|name| title(name, "Subagente Antigravity")),
            prompt: update.field("description").as_str().map(|description| head(description, MAX_TEXT).into()),
            status: status.map(|status| if historical { status.settled() } else { status }),
            ..Patch::default()
        }, historical);
        if !historical && self.has(id) { self.acp_live.insert(id.into()); }
    }

    /// La llamada con la que la conversación principal pide un subagente. A veces es lo único que se sabe de él.
    fn acp_call(&mut self, update: &Json, historical: bool) {
        let id = format!("acp-call:{}", update.text("toolCallId"));
        let receiver = blocks(update.field("content")).find(|part| part.text("type") == "session").map_or("", |part| part.text("sessionId"));
        if self.has(receiver) { self.link(&id, receiver); self.remove(&id); }
        let own = update.field("_meta").field("antigravity");
        let name = [own.field("toolName"), own.field("name"), update.field("toolName"), update.field("name"), update.field("title")].into_iter().find(|name| !name.is_null()).map_or("", text);
        if self.links.iter().any(|(from, _)| *from == id) || !(name == "invoke_subagent" || self.has(&id)) { return; }
        let input = update.field("rawInput");
        let prompt = Some(text(either(input.field("prompt"), input.field("task")))).filter(|prompt| !prompt.is_empty());
        self.patch(&id, Patch {
            title: prompt.map(|prompt| title(prompt, "Subagente Antigravity")),
            prompt: prompt.map(|prompt| head(prompt, MAX_TEXT).into()),
            status: (update.text("status") == "failed").then_some(NativeStatus::Failed),
            ..Patch::default()
        }, historical);
        self.entry(&id, NativeEntryKind::Activity, &id, "Invocación observada en el chat principal", false);
    }
}

/// Lo que hace Codex en cada paso, en pocas palabras.
pub fn codex_activity(item: &Json) -> String {
    let named = |name: &str, fallback: &str| if name.is_empty() { fallback.to_string() } else { name.to_string() };
    match item.text("type") {
        "commandExecution" => named(item.text("command"), "Comando"),
        "fileChange" => "Cambios en archivos".into(),
        "mcpToolCall" | "dynamicToolCall" => named(item.text("tool"), "Herramienta"),
        "webSearch" => "Búsqueda web".into(),
        _ => String::new(),
    }
}

/// Los turnos de un hilo de Codex, como los lee la persona: sin el razonamiento.
pub fn codex_transcript(turns: &[Value]) -> Vec<NativeEntry> {
    last(turns.iter().flat_map(|turn| blocks(turn.field("items"))).filter_map(|item| {
        let (kind, said) = match item.text("type") {
            "agentMessage" => (NativeEntryKind::Assistant, item.text("text").to_string()),
            "userMessage" => (NativeEntryKind::Message, body(item.field("content"))),
            _ => (NativeEntryKind::Activity, codex_activity(item)),
        };
        (!said.is_empty()).then(|| NativeEntry { id: item.text("id").into(), kind, text: clip(said), at: None })
    }).collect())
}

/// Las líneas guardadas de un subagente de Claude.
pub fn claude_transcript(entries: &[Value]) -> Vec<NativeEntry> {
    last(entries.iter().filter_map(record).flat_map(|event| {
        let at = parse_date(event.text("timestamp")).filter(|at| *at > 0);
        blocks(event.field("message").field("content")).enumerate().filter_map(move |(index, block)| {
            let (kind, said) = match block.text("type") {
                "text" if event.text("type") == "assistant" => (NativeEntryKind::Assistant, block.text("text")),
                "text" => (NativeEntryKind::Message, block.text("text")),
                "tool_use" => return Some(NativeEntry { id: claude_id(event, block, index), kind: NativeEntryKind::Activity, text: block.text("name").into(), at }),
                _ => return None,
            };
            (!said.is_empty()).then(|| NativeEntry { id: claude_id(event, block, index), kind, text: head(said, MAX_TEXT).into(), at })
        })
    }).collect())
}

fn claude_id(event: &Json, block: &Json, index: usize) -> String {
    let id = block.text("id");
    if id.is_empty() { format!("{}:{index}", event.text("uuid")) } else { id.into() }
}

fn last(mut entries: Vec<NativeEntry>) -> Vec<NativeEntry> {
    entries.drain(..entries.len().saturating_sub(MAX_ENTRIES));
    entries
}

fn clip(mut value: String) -> String {
    value.truncate(head(&value, MAX_TEXT).len());
    value
}

/// La primera línea del encargo.
fn title(prompt: &str, fallback: &str) -> String {
    let line = head(trim(prompt).split('\n').next().unwrap_or(""), 100);
    if line.is_empty() { fallback.into() } else { line.into() }
}

/// Cómo acabó, si acabó. Cada asistente lo dice con sus palabras.
fn ended(status: &Value) -> Option<NativeStatus> {
    match text(status) {
        "completed" => Some(NativeStatus::Completed),
        "failed" | "errored" | "error" => Some(NativeStatus::Failed),
        "interrupted" | "cancelled" | "canceled" | "killed" | "stopped" | "shutdown" => Some(NativeStatus::Interrupted),
        _ => None,
    }
}

/// El primero que no sea `null`: `a ?? b`.
fn either<'a>(first: &'a Value, second: &'a Value) -> &'a Value { if first.is_null() { second } else { first } }

fn blocks(value: &Value) -> impl Iterator<Item = &Json> { list(value).iter().filter_map(record) }

/// El texto de un mensaje, venga suelto o en bloques.
fn body(value: &Value) -> String {
    match text(value) {
        "" => blocks(value).filter(|block| block.text("type") == "text").map(|block| block.text("text")).collect::<Vec<_>>().join("\n"),
        said => said.into(),
    }
}

/// Los pasos de un plan con su estado, uno por línea.
fn steps(plan: &Value, name: &str) -> String {
    blocks(plan).map(|step| format!("{} · {}", step.text(name), step.text("status"))).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{AgentEvent, Failure};
    use serde_json::json;
    use tokio::sync::mpsc::UnboundedSender;

    /// De todo el sistema, aquí solo hace falta la hora.
    struct Clock;

    impl Backend for Clock {
        fn call(&self, _: &str, _: Value) -> BoxFuture<Result<Value, Failure>> { unreachable!("no se llama a nada") }
        fn spawn_agent(&self, _: Value, _: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> { unreachable!("no se lanza nada") }
        fn now(&self) -> u64 { 1_000 }
        fn uuid(&self) -> String { unreachable!("no se pide ningún id") }
    }

    fn bound() -> Arc<NativeSubagents> {
        let subagents = NativeSubagents::new(Arc::new(Clock));
        subagents.bind("parent");
        subagents
    }

    fn object(value: Value) -> Json { record(&value).cloned().unwrap() }

    fn rpc(method: &str, thread: &str, params: Value) -> Json {
        let mut params = object(params);
        params.insert("threadId".into(), thread.into());
        object(json!({ "method": method, "params": params }))
    }

    fn item(method: &str, thread: &str, value: Value) -> Json { rpc(method, thread, json!({ "item": value })) }

    fn spawn(id: &str, receivers: &[&str], extra: Value) -> Value {
        let mut call = object(json!({ "id": id, "type": "collabAgentToolCall", "tool": "spawnAgent", "receiverThreadIds": receivers }));
        call.extend(object(extra));
        call.into()
    }

    fn states(subagents: &NativeSubagents) -> Vec<(String, NativeStatus)> { subagents.inspect(|children| children.iter().map(|child| (child.id.clone(), child.status)).collect()) }
    fn is(id: &str, status: NativeStatus) -> (String, NativeStatus) { (id.into(), status) }
    fn first(subagents: &NativeSubagents) -> NativeChild { subagents.snapshot().remove(0) }
    fn said(child: &NativeChild) -> Vec<&str> { child.entries.iter().map(|entry| entry.text.as_str()).collect() }

    #[test]
    fn codex_links_a_pending_spawn_to_the_child_and_isolates_its_lifecycle() {
        let subagents = bound();
        subagents.codex(&item("item/started", "parent", spawn("s", &[], json!({ "prompt": "Review settings" }))), false);
        assert_eq!(first(&subagents).status, NativeStatus::Starting);
        subagents.codex(&rpc("turn/started", "worker", json!({ "turn": { "id": "turn-one" } })), false);
        subagents.codex(&item("item/started", "worker", json!({ "id": "tool", "type": "commandExecution", "command": "git status" })), false);
        subagents.codex(&item("item/completed", "parent", spawn("s", &["worker"], json!({ "status": "completed" }))), false);
        assert_eq!(subagents.resolve("codex-call:s"), "worker");
        assert_eq!(states(&subagents), [is("worker", NativeStatus::Running)]);
        subagents.codex(&rpc("turn/completed", "parent", json!({ "turn": { "id": "parent-turn", "status": "completed" } })), false);
        assert_eq!(first(&subagents).status, NativeStatus::Running);
        subagents.codex(&rpc("turn/completed", "worker", json!({ "turn": { "id": "turn-one", "status": "failed" } })), false);
        assert_eq!(first(&subagents).status, NativeStatus::Failed);
        assert_eq!(said(&first(&subagents)), ["Trabajo iniciado", "git status", "El proveedor informó un fallo"]);
        subagents.codex(&rpc("turn/started", "worker", json!({ "turn": { "id": "turn-two" } })), false);
        subagents.codex(&rpc("turn/completed", "worker", json!({ "turn": { "id": "turn-one", "status": "failed" } })), false);
        assert_eq!(first(&subagents).status, NativeStatus::Running);
        subagents.disconnected();
        assert_eq!(first(&subagents).status, NativeStatus::Unknown);
    }

    #[test]
    fn codex_recovers_past_subagents_without_claiming_they_are_active() {
        let subagents = bound();
        subagents.codex_history(&[json!({ "id": "one", "items": [
            spawn("s", &["worker"], json!({ "agentsStates": { "worker": { "status": "running" } } })),
            { "type": "subAgentActivity", "agentThreadId": "v2", "agentPath": "/reviewer", "id": "v2s", "kind": "started" },
            { "type": "subAgentActivity", "agentThreadId": "v2", "agentPath": "/reviewer", "id": "v2c", "kind": "completed" },
        ] })], None);
        subagents.codex_thread(&json!({ "id": "unrelated", "parentThreadId": "another-root" }), true);
        subagents.codex_thread(&json!({ "id": "nested", "parentThreadId": "worker", "agentNickname": "Nested" }), true);
        assert_eq!(states(&subagents), [is("worker", NativeStatus::Unknown), is("v2", NativeStatus::Completed), is("nested", NativeStatus::Unknown)]);
        assert_eq!(subagents.snapshot()[2].parent, "worker");
        let transcript = codex_transcript(&[json!({ "items": [{ "id": "msg", "type": "agentMessage", "text": "Visible" }, { "id": "private", "type": "reasoning", "text": "Private" }] })]);
        assert_eq!(transcript.iter().map(|entry| entry.text.as_str()).collect::<Vec<_>>(), ["Visible"]);
    }

    #[test]
    fn codex_waits_for_a_person_and_plans_inside_the_child() {
        let subagents = bound();
        subagents.codex_thread(&json!({ "id": "worker", "source": { "subAgent": { "thread_spawn": { "parent_thread_id": "parent", "agent_nickname": "Lince" } } }, "status": { "type": "active" } }), false);
        let status = |status: Value| subagents.codex(&rpc("thread/status/changed", "worker", json!({ "status": status })), false);
        status(json!({ "type": "active", "activeFlags": ["waitingOnApproval"] }));
        assert_eq!((first(&subagents).title.as_str(), first(&subagents).status), ("Lince", NativeStatus::Waiting));
        subagents.codex(&rpc("turn/plan/updated", "worker", json!({ "turnId": "t", "plan": [{ "step": "Leer", "status": "completed" }, { "step": "Probar", "status": "pending" }] })), false);
        subagents.codex(&rpc("item/agentMessage/delta", "worker", json!({ "itemId": "m", "delta": "Ho" })), false);
        subagents.codex(&rpc("item/agentMessage/delta", "worker", json!({ "itemId": "m", "delta": "la" })), false);
        assert_eq!(said(&first(&subagents)), ["Trabajo iniciado", "Espera una respuesta", "Leer · completed\nProbar · pending", "Hola"]);
        status(json!({ "type": "systemError" }));
        status(json!({ "type": "idle" }));
        assert_eq!(first(&subagents).status, NativeStatus::Failed, "quedarse en reposo no borra cómo acabó");
    }

    #[test]
    fn claude_pairs_starts_and_deltas_with_the_inner_agent_and_rejects_the_end_of_an_old_run() {
        let subagents = bound();
        let claude = |event: Value| subagents.claude(&object(event), false);
        claude(json!({ "type": "system", "subtype": "task_started", "task_type": "local_bash", "task_id": "bash" }));
        claude(json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Agent", "id": "call", "input": { "description": "Inspect project" } }] } }));
        claude(json!({ "type": "system", "subtype": "task_started", "task_id": "worker", "tool_use_id": "call", "task_type": "local_agent", "run_id": "01" }));
        let stream = |event: Value| claude(json!({ "type": "stream_event", "parent_tool_use_id": "call", "event": event }));
        stream(json!({ "type": "message_start", "message": { "id": "msg" } }));
        stream(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Reviewing" } }));
        claude(json!({ "type": "system", "subtype": "task_progress", "task_id": "worker", "run_id": "01", "last_tool_name": "Read" }));
        claude(json!({ "type": "assistant", "parent_tool_use_id": "call", "message": { "id": "msg", "content": [{ "type": "text", "text": "Reviewing files" }] } }));
        claude(json!({ "type": "system", "subtype": "task_notification", "status": "completed", "task_id": "worker", "run_id": "01" }));
        claude(json!({ "type": "system", "subtype": "task_started", "task_id": "worker", "tool_use_id": "call", "task_type": "local_agent", "run_id": "02" }));
        claude(json!({ "type": "system", "subtype": "task_notification", "status": "failed", "task_id": "worker", "run_id": "01" }));
        assert_eq!(states(&subagents), [is("worker", NativeStatus::Running)]);
        let child = first(&subagents);
        assert_eq!(child.title, "Inspect project");
        assert_eq!(said(&child), ["Trabajo iniciado", "Reviewing files", "Read", "Trabajo completado", "Trabajo iniciado"]);
        let transcript = claude_transcript(&[json!({ "type": "assistant", "uuid": "u", "message": { "content": [{ "type": "text", "text": "Report" }] } })]);
        assert_eq!(transcript, [NativeEntry { id: "u:0".into(), kind: NativeEntryKind::Assistant, text: "Report".into(), at: None }]);
    }

    #[test]
    fn claude_keeps_the_answer_of_the_call_and_not_the_notice_that_it_was_launched() {
        let subagents = bound();
        let claude = |event: Value, historical| subagents.claude(&object(event), historical);
        let call = |id: &str| json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Task", "id": id, "input": { "prompt": "Mira los\nregistros" } }] } });
        claude(call("a"), false);
        claude(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "a", "content": "async_launched agentId: abc-1 (para seguir)" }] } }), false);
        assert_eq!((first(&subagents).transcript_id.as_deref(), said(&first(&subagents)).len()), (Some("abc-1"), 0));
        // La tarea llega con el id que dio la respuesta: es el mismo subagente.
        claude(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [{ "task_id": "abc-1", "task_type": "local_agent" }, { "task_id": "otra", "task_type": "local_agent", "ambient": true }] }), false);
        assert_eq!(states(&subagents), [is("abc-1", NativeStatus::Running)]);
        assert_eq!((first(&subagents).title.as_str(), subagents.resolve("a").as_str()), ("Mira los", "abc-1"));
        claude(call("b"), true);
        claude(json!({ "type": "user", "toolUseResult": { "status": "completed", "agentId": "abc-2" },
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "b", "content": [{ "type": "text", "text": "Todo en orden" }] }] } }), true);
        let past = subagents.snapshot().remove(1);
        assert_eq!((past.id.as_str(), past.status, past.historical), ("b", NativeStatus::Completed, true));
        assert_eq!(said(&past), ["Trabajo completado", "Todo en orden"]);
        assert!(past.entries.iter().all(|entry| entry.at.is_none()), "de un historial no se sabe la hora");
    }

    #[test]
    fn claude_news_about_an_unknown_task_wait_for_its_start() {
        let subagents = bound();
        let claude = |event: Value| subagents.claude(&object(event), false);
        claude(json!({ "type": "system", "subtype": "task_notification", "task_id": "w", "status": "stopped", "summary": "Parado", "usage": { "tool_uses": 3 } }));
        assert!(subagents.snapshot().is_empty());
        claude(json!({ "type": "system", "subtype": "task_started", "task_id": "w", "task_type": "local_agent", "description": "Buscar" }));
        assert_eq!(said(&first(&subagents)), ["Trabajo iniciado", "Trabajo interrumpido", "Parado · 3 usos de herramientas"]);
        claude(json!({ "type": "assistant", "session_id": "otra", "agent_id": "w", "message": { "content": [{ "type": "text", "text": "De otra conversación" }] } }));
        assert_eq!(first(&subagents).entries.len(), 3);
    }

    #[test]
    fn antigravity_tells_past_announcements_fresh_state_and_tool_only_evidence_apart() {
        let subagents = bound();
        let announce = |state: Value, historical| subagents.acp("parent", &object(json!({ "sessionUpdate": "subagent_update", "sessionId": "child", "state": state })), historical);
        announce(json!({ "state": "running" }), true);
        assert_eq!(first(&subagents).status, NativeStatus::Unknown);
        assert!(!subagents.is_acp_live("child"));
        assert!(subagents.acp("outsider", &object(json!({ "sessionUpdate": "subagent_update", "sessionId": "foreign" })), false));
        announce(json!({ "state": "running" }), false);
        subagents.acp("child", &object(json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m", "content": { "type": "text", "text": "Working" } })), false);
        subagents.acp("parent", &object(json!({ "sessionUpdate": "tool_call", "title": "invoke_subagent", "toolCallId": "legacy", "status": "completed" })), true);
        announce(json!({ "state": "idle", "stopReason": "cancelled" }), false);
        assert_eq!(states(&subagents), [is("child", NativeStatus::Interrupted), is("acp-call:legacy", NativeStatus::Unknown)]);
        assert!(said(&first(&subagents)).contains(&"Working"));
        assert!(subagents.is_acp_live("child"));
        subagents.disconnected();
        assert!(!subagents.is_acp_live("child"));
    }

    #[test]
    fn the_tree_is_bounded() {
        let subagents = bound();
        for index in 0..MAX_CHILDREN + 5 { subagents.codex_thread(&json!({ "id": format!("w{index}"), "parentThreadId": "parent" }), false); }
        assert_eq!(subagents.snapshot().len(), MAX_CHILDREN);
        for index in 0..MAX_ENTRIES + 5 {
            subagents.codex(&item("item/completed", "w0", json!({ "id": format!("m{index}"), "type": "agentMessage", "text": "ñ".repeat(MAX_TEXT + 1) })), false);
        }
        let child = first(&subagents);
        assert_eq!((child.entries.len(), child.entries[0].id.as_str(), len16(&child.entries[0].text)), (MAX_ENTRIES, "m5", MAX_TEXT));
        subagents.codex(&rpc("item/agentMessage/delta", "w0", json!({ "itemId": "m104", "delta": "más" })), false);
        assert_eq!(len16(&first(&subagents).entries[MAX_ENTRIES - 1].text), MAX_TEXT);
    }

    #[test]
    fn changes_are_told_once_and_only_when_there_are_any() {
        let subagents = bound();
        let mut changes = subagents.changes();
        let mut told = |event: Json| { let before = *changes.borrow_and_update(); subagents.codex(&event, false); *changes.borrow_and_update() - before };
        assert_eq!(told(item("item/completed", "parent", spawn("s", &["a", "b"], json!({ "prompt": "Mirar" })))), 1);
        assert_eq!(told(rpc("turn/completed", "parent", json!({ "turn": { "id": "t", "status": "completed" } }))), 0);
        assert_eq!(told(rpc("turn/started", "desconocido", json!({}))), 0);
    }

    #[test]
    fn what_was_saved_comes_back_only_for_its_conversation() {
        let subagents = bound();
        subagents.codex(&item("item/completed", "parent", spawn("s", &["worker"], json!({ "prompt": "Mirar", "agentsStates": { "worker": { "status": "running", "message": "Voy" } } }))), false);
        let saved = subagents.saved().unwrap();
        assert_eq!(serde_json::to_value(&saved).unwrap(), json!({ "root": "parent", "links": [["codex-call:s", "worker"]],
            "children": [{ "id": "worker", "parent": "parent", "title": "Mirar", "prompt": "", "status": "unknown", "historical": true, "entries": [], "transcriptId": "worker" }] }));
        let again = NativeSubagents::new(Arc::new(Clock));
        again.restore(saved.clone());
        again.bind("parent");
        assert_eq!((states(&again), again.resolve("codex-call:s")), (vec![is("worker", NativeStatus::Unknown)], "worker".to_string()));
        again.restore(saved);
        again.bind("otra");
        assert!(again.snapshot().is_empty());
        again.bind("parent");
        assert!(again.snapshot().is_empty(), "lo guardado de otra conversación se descarta");
        again.reset();
        assert_eq!((again.root_id().as_str(), again.saved()), ("", None));
    }

    #[tokio::test]
    async fn a_transcript_is_read_with_the_id_the_assistant_gave() {
        let subagents = bound();
        subagents.codex(&item("item/started", "parent", spawn("s", &[], json!({}))), false);
        let reader: Reader = Arc::new(|child, cursor| Box::pin(async move {
            let text = format!("{} {cursor:?}", child.transcript_id.unwrap());
            Ok(NativeHistoryPage { entries: vec![NativeEntry { id: "1".into(), kind: NativeEntryKind::Message, text, at: Some(5) }], next_cursor: Some("más".into()) })
        }));
        assert_eq!(subagents.read("codex-call:s", None).await, Ok(NativeHistoryPage::default()));
        subagents.set_reader(Some(reader));
        assert!(!subagents.can_read("codex-call:s"), "todavía no se sabe qué hilo es");
        subagents.codex(&item("item/completed", "parent", spawn("s", &["worker"], json!({}))), false);
        assert!(subagents.can_read("codex-call:s"), "el id provisional lleva al definitivo");
        let page = subagents.read("codex-call:s", Some("c")).await.unwrap();
        assert_eq!(serde_json::to_value(&page).unwrap(), json!({ "entries": [{ "id": "1", "kind": "message", "text": "worker Some(\"c\")", "at": 5 }], "nextCursor": "más" }));
    }
}
