//! Chats que trabajan a la vez en el mismo proyecto. De `src/coordination.ts`.
//!
//! Automático: Trex ve las ediciones de cada chat y las apunta en un registro por proyecto; si dos tocan el
//! mismo archivo, los dos reciben un aviso que llega al modelo con su siguiente mensaje. Con los agentes: las
//! herramientas `trex_peers`, `trex_claim`, `trex_release` y `trex_message`. Un mensaje de otra sesión
//! despierta al chat que está libre ([`PEER_WAKE`]), y tras [`WAKE_LIMIT`] turnos automáticos seguidos la
//! charla se pausa hasta que la persona intervenga. Nada se bloquea ni espera: avisar y dejar editar.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::backend::{Backend, BoxFuture, Failure};
use crate::chat::{ChatItem, ToolStatus};
use crate::json::{Fields, Json};
use crate::launch::api::{call, send};
use crate::launch::lock;
use crate::text::{is_space, trim};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerSession { pub id: String, pub label: String, pub agent: String, pub task: Option<String>, pub working: bool, pub seen: u64 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClaimKind { Path, Resource }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerClaim {
    pub id: String,
    pub session: String,
    pub holder: String,
    pub kind: ClaimKind,
    pub name: String,
    pub reason: String,
    pub at: u64,
    pub expires: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteKind { Conflict, Message }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerNote {
    pub id: String,
    pub to: String,
    pub from: String,
    pub from_label: String,
    pub kind: NoteKind,
    pub path: Option<String>,
    pub text: String,
    pub at: u64,
    #[serde(default)]
    pub can_delegate: bool,
}

/// El registro de un proyecto tal como se leyó.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerBoard { pub sessions: Vec<PeerSession>, pub claims: Vec<PeerClaim>, pub notes: Vec<PeerNote> }

/// Lo que cuenta de sí mismo un chat abierto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presence { pub id: String, pub label: String, pub agent: String, pub task: Option<String>, pub working: bool }

pub const COORDINATION_TOOLS: [&str; 4] = ["trex_peers", "trex_claim", "trex_release", "trex_message"];
pub fn is_coordination_tool(name: &str) -> bool { COORDINATION_TOOLS.contains(&name) }

/// Lo que se añade a las instrucciones del asistente. Una sola línea, sin comillas dobles ni `\`: viaja como
/// argumento del CLI. Breve, porque las de Codex tienen un presupuesto y cada herramienta explica su uso.
pub const PEER_INSTRUCTIONS: &str = "Check trex_peers. Reserve edits with trex_claim and free them with trex_release. On overlap, reread and agree via trex_message. Use trex_open_chat for requested isolation. Never wait for a peer.";

/// El turno con el que Trex despierta a una sesión libre que recibió un mensaje; va detrás de los avisos.
pub const PEER_WAKE: &str = "Trex: another session in this project wrote to you (notes above). Reply with trex_message only if it needs an answer or a decision from you, then continue your work or end your turn. Do not wait or poll for replies: Trex wakes you when one arrives.";

// --- Ediciones ----------------------------------------------------------------

/// Claude, Codex y Antigravity usan estos nombres; Trex CLI agrupa sus cambios en `TrexPatch` y conserva los
/// suyos para editar, renombrar y borrar (con `path` y `destination`).
const EDIT_TOOLS: [&str; 10] = ["Edit", "MultiEdit", "Write", "Delete", "Move", "NotebookEdit", "TrexPatch", "edit_file", "rename_file", "remove_file"];

/// Rutas que cambia una herramienta de edición: `Move`, el origen y el destino; `TrexPatch`, varios archivos.
pub fn edit_paths(name: &str, input: &Json) -> Vec<String> {
    if !EDIT_TOOLS.contains(&name) { return Vec::new(); }
    let edited = ["file_path", "notebook_path", "path"].into_iter().map(|key| trim(input.text(key))).find(|path| !path.is_empty()).unwrap_or("");
    let files = input.list("files").iter().map(|file| trim(file.text("file_path")));
    [edited, trim(input.text("destination"))].into_iter().chain(files).filter(|path| !path.is_empty()).map(str::to_string).collect()
}

/// Ediciones terminadas que aún no se anotaron. `seen` guarda las herramientas ya revisadas; una que sigue en
/// marcha se vuelve a mirar en la siguiente pasada.
pub fn new_edits(items: &[ChatItem], seen: &mut HashSet<String>) -> Vec<String> {
    let mut paths = Vec::new();
    for tool in items.iter().filter_map(ChatItem::as_tool) {
        if tool.status == ToolStatus::Running || seen.contains(&tool.id) { continue; }
        seen.insert(tool.id.clone());
        if tool.status != ToolStatus::Done { continue; }
        for path in edit_paths(&tool.name, &tool.input) { if !paths.contains(&path) { paths.push(path); } }
    }
    paths
}

// --- Avisos -------------------------------------------------------------------

const NOTES_START: &str = "[Trex · otras sesiones de este proyecto]";
const NOTES_END: &str = "[/Trex]";

/// Bloque que precede al mensaje de la persona con los avisos pendientes de la sesión.
pub fn notes_block(notes: &[PeerNote]) -> String {
    if notes.is_empty() { return String::new(); }
    let lines: String = notes.iter().map(|note| format!("- {}\n", note.text)).collect();
    format!("{NOTES_START}\n{lines}{NOTES_END}")
}

/// El mensaje que ve el modelo: avisos pendientes y, detrás, lo que escribió la persona.
pub fn with_notes(notes: &[PeerNote], text: &str) -> String {
    if notes.is_empty() { text.to_string() } else { format!("{}\n\n{text}", notes_block(notes)) }
}

/// Quita el bloque de avisos de un mensaje del historial. Un turno automático ([`PEER_WAKE`]) conserva solo los
/// avisos: se ve como un mensaje de otra sesión, igual que cuando llegó.
pub fn without_notes(text: &str) -> String {
    let Some(end) = text.find(NOTES_END).filter(|_| text.starts_with(NOTES_START)).map(|at| at + NOTES_END.len()) else { return text.to_string() };
    let rest = text[end..].trim_start_matches(is_space);
    if rest == PEER_WAKE { &text[..end] } else { rest }.to_string()
}

/// Los avisos de un turno que trajo mensajes de otras sesiones; nada si es un mensaje de la persona.
pub fn peer_turn_notes(text: &str) -> Option<Vec<String>> {
    static DATED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^- Hace [^·\n]+ · ").unwrap());
    static MESSAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Hace [^·\n]+ · mensaje de «").unwrap());
    let body = trim(text).strip_prefix(NOTES_START)?.strip_suffix(NOTES_END)?;
    let mut notes: Vec<String> = Vec::new();
    for line in trim(body).split('\n') {
        let bullet = line.strip_prefix("- ");
        match notes.last_mut() {
            // Un mensaje puede traer su propia lista de Markdown: los avisos del registro empiezan por su antigüedad.
            Some(last) if bullet.is_none() || (!DATED.is_match(line) && MESSAGE.is_match(last)) => { last.push('\n'); last.push_str(line); }
            _ => notes.push(bullet.unwrap_or(line).to_string()),
        }
    }
    notes.retain(|note| !trim(note).is_empty());
    Some(notes)
}

/// Un aviso separado en quién escribe y qué dice; los choques no tienen remitente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerNoteParts { pub age: String, pub from: Option<String>, pub text: String }

/// Compila una expresión de JavaScript en la que `.` tampoco casa con los otros saltos de línea.
fn script_regex(pattern: &str) -> Regex { Regex::new(&pattern.replace(".+?", r"[^\n\r\x{2028}\x{2029}]+?")).unwrap() }

pub fn peer_note_parts(note: &str) -> PeerNoteParts {
    static MESSAGE: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^(.+?) · mensaje de «(.+?)»: ((?s:.*))$"));
    static CONFLICT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(Hace [^·]+?) · ((?s:.*))$").unwrap());
    if let Some(found) = MESSAGE.captures(note) { return PeerNoteParts { age: found[1].into(), from: Some(found[2].into()), text: found[3].into() }; }
    match CONFLICT.captures(note) {
        Some(found) => PeerNoteParts { age: found[1].into(), from: None, text: found[2].into() },
        None => PeerNoteParts { age: String::new(), from: None, text: note.into() },
    }
}

/// Un aviso listo para verlo con jerarquía en el hilo: un mensaje o un choque de edición. Solo cambia cómo se ve;
/// el texto que recibe el agente es el mismo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum PeerNoticeView {
    Message { age: String, from: String, text: String },
    Conflict {
        age: String,
        path: String,
        /// Sesión con la que se pisan, como la nombra el registro: «Agente · título de la sesión».
        label: String,
        /// Lo editaste tú y la otra sesión llegó antes; si no, lo editó ella.
        you_edited: bool,
        /// Había una reserva; si no, solo una edición reciente de las dos.
        claimed: bool,
        /// «hace 2 min», cuando editaste algo que la otra sesión cambió antes sin reservarlo.
        since: Option<String>,
        /// Para qué reservó el archivo.
        reason: Option<String>,
        /// Qué hacer: la segunda frase del aviso, tal cual.
        advice: String,
    },
}

/// Reconoce las cuatro frases de choque que escribe el registro (`trex-core/src/coordination.rs`); con cualquier
/// otro aviso no devuelve nada y se ve como uno normal.
pub fn peer_notice(note: &str) -> Option<PeerNoticeView> {
    static CONFLICTS: LazyLock<[(Regex, bool, bool); 4]> = LazyLock::new(|| [
        (script_regex(r"^«(?<label>.+?)» editó (?<path>.+?), que tienes reservado(?: \((?<reason>(?s:.+))\))?\. (?<advice>Revisa(?s:.*))$"), false, true),
        (script_regex(r"^Editaste (?<path>.+?), que «(?<label>.+?)» tiene reservado(?: \((?<reason>(?s:.+))\))?\. (?<advice>Comprueba(?s:.*))$"), true, true),
        (script_regex(r"^«(?<label>.+?)» editó (?<path>.+?), que tú también cambiaste hace poco\. (?<advice>Vuelve(?s:.*))$"), false, false),
        (script_regex(r"^Editaste (?<path>.+?), que «(?<label>.+?)» cambió (?<since>hace [^.]+?)\. (?<advice>Comprueba(?s:.*))$"), true, false),
    ]);
    let PeerNoteParts { age, from, text } = peer_note_parts(note);
    if let Some(from) = from { return Some(PeerNoticeView::Message { age, from, text }); }
    if age.is_empty() { return None; }
    CONFLICTS.iter().find_map(|(pattern, you_edited, claimed)| {
        let found = pattern.captures(&text)?;
        let part = |name: &str| found.name(name).map(|part| part.as_str().to_string());
        Some(PeerNoticeView::Conflict { age: age.clone(), path: part("path")?, label: part("label")?, you_edited: *you_edited, claimed: *claimed,
            since: part("since"), reason: part("reason"), advice: part("advice")? })
    })
}

/// Avisos para una sesión, del más antiguo al más reciente.
pub fn notes_for(board: Option<&PeerBoard>, session: &str) -> Vec<PeerNote> {
    let mut notes: Vec<PeerNote> = board.iter().flat_map(|board| &board.notes).filter(|note| note.to == session).cloned().collect();
    notes.sort_by_key(|note| note.at);
    notes
}

/// Las otras sesiones abiertas del proyecto.
pub fn peers_of(board: Option<&PeerBoard>, session: &str) -> Vec<PeerSession> {
    board.iter().flat_map(|board| &board.sessions).filter(|peer| peer.id != session).cloned().collect()
}

/// Las reservas que se hicieron juntas: mismo tipo, motivo y caducidad.
pub fn reservation_groups(claims: &[PeerClaim]) -> Vec<Vec<PeerClaim>> {
    let mut groups: Vec<Vec<PeerClaim>> = Vec::new();
    for claim in claims {
        let same = |group: &&mut Vec<PeerClaim>| (group[0].kind, &group[0].reason, group[0].expires) == (claim.kind, &claim.reason, claim.expires);
        match groups.iter_mut().find(same) { Some(group) => group.push(claim.clone()), None => groups.push(vec![claim.clone()]) }
    }
    groups
}

// --- Registro -----------------------------------------------------------------

pub async fn coordination_record_edits(backend: &dyn Backend, project: &str, session: &str, paths: &[String]) -> Result<Vec<Value>, Failure> {
    call(backend, "coordination_record_edits", json!({ "project": project, "session": session, "paths": paths })).await
}

pub async fn coordination_ack_notes(backend: &dyn Backend, project: &str, session: &str, ids: &[String]) -> Result<(), Failure> {
    call(backend, "coordination_ack_notes", json!({ "project": project, "session": session, "ids": ids })).await
}

/// Reserva un mensaje para contestarlo aparte: mientras dure, nadie más lo recibe. `None` si ya no se puede.
pub async fn coordination_claim_reply(backend: &dyn Backend, project: &str, session: &str, id: &str) -> Result<Option<Value>, Failure> {
    call(backend, "coordination_claim_reply", json!({ "project": project, "session": session, "id": id })).await
}

/// La respuesta vuelve a quien escribió; sin ella, el mensaje queda otra vez para el chat.
pub async fn coordination_finish_reply(backend: &dyn Backend, project: &str, session: &str, id: &str, answer: Option<&str>) -> Result<bool, Failure> {
    call(backend, "coordination_finish_reply", json!({ "project": project, "session": session, "id": id, "answer": answer })).await
}

/// Atiende una herramienta de coordinación, de memoria o de encargos que llamó el asistente.
pub async fn coordination_call(backend: &dyn Backend, project: &str, session: &str, name: &str, args: &Value) -> Result<Json, Failure> {
    let args = if args.is_null() { json!({}) } else { args.clone() };
    call(backend, "coordination_call", json!({ "project": project, "session": session, "name": name, "arguments": args })).await
}

/// Definiciones MCP de las herramientas, las mismas que lista el servidor de Codex.
pub async fn coordination_tools(backend: &dyn Backend) -> Result<Vec<Json>, Failure> { call(backend, "coordination_tools", json!({})).await }

// --- Latido compartido --------------------------------------------------------

/// Cada cuánto se avisa de quién sigue abierto y se lee el registro de un proyecto, en milisegundos.
pub const SYNC_MS: u64 = 5_000;
/// Turnos automáticos seguidos (mensajes entre agentes) antes de pausar y esperar a la persona.
pub const WAKE_LIMIT: u32 = 6;

/// Un chat en el registro. Las dos funciones se llaman sin ningún candado del concentrador puesto.
pub struct Member {
    /// Lo que cuenta de sí mismo ahora; nada si no debe aparecer.
    pub presence: Box<dyn Fn() -> Option<Presence> + Send + Sync>,
    /// Recibe cada registro leído.
    pub listener: Box<dyn Fn(&Arc<PeerBoard>) + Send + Sync>,
}

struct Project {
    /// Distingue este proyecto del que se abra después con el mismo nombre, con una lectura aún en marcha.
    id: u64,
    members: Vec<(String, Arc<Member>)>,
    timer: Option<AbortHandle>,
    /// La lectura en marcha. Quien espera sabe que terminó porque se cierra el canal.
    running: Option<watch::Receiver<()>>,
    /// Alguien pidió otra lectura mientras había una en marcha.
    again: bool,
}

#[derive(Default)]
struct Projects { open: HashMap<String, Project>, wakes: HashMap<String, u32>, last_id: u64 }

/// Un solo latido por proyecto para todos sus chats: una llamada cada [`SYNC_MS`] registra a los que siguen
/// abiertos y entrega a cada uno el registro.
pub struct CoordinationHub { backend: Arc<dyn Backend>, projects: Mutex<Projects> }

/// Estar en el registro de un proyecto. Al soltarla, la sesión sale y sus reservas quedan libres.
pub struct Membership { hub: Arc<CoordinationHub>, project: String, session: String, member: Arc<Member>, handed: bool }

impl Membership {
    pub fn leave(self) {}

    /// Deja de latir aquí sin salir del registro: la misma sesión sigue en él desde otro programa, con sus reservas.
    pub fn hand_over(mut self) { self.handed = true; }
}

impl Drop for Membership {
    fn drop(&mut self) {
        {
            let mut projects = lock(&self.hub.projects);
            let Some(entry) = projects.open.get_mut(&self.project) else { return };
            // Puede haber entrado otra vez la misma sesión: esa sigue dentro.
            let Some(at) = entry.members.iter().position(|(_, member)| Arc::ptr_eq(member, &self.member)) else { return };
            entry.members.remove(at);
            if entry.members.is_empty() {
                if let Some(timer) = entry.timer.take() { timer.abort(); }
                projects.open.remove(&self.project);
            }
        }
        if self.handed { return; }
        send(&*self.hub.backend, "coordination_leave", json!({ "project": self.project, "session": self.session }));
    }
}

impl CoordinationHub {
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Self> { Arc::new(Self { backend, projects: Mutex::default() }) }

    /// Da de alta la sesión y lee el registro.
    pub fn join(self: &Arc<Self>, project: &str, session: &str, member: Member) -> Membership {
        let member = Arc::new(member);
        {
            let mut projects = lock(&self.projects);
            projects.last_id += 1;
            let id = projects.last_id;
            let entry = projects.open.entry(project.to_string())
                .or_insert_with(|| Project { id, members: Vec::new(), timer: None, running: None, again: false });
            match entry.members.iter_mut().find(|(known, _)| known == session) {
                Some(place) => place.1 = member.clone(),
                None => entry.members.push((session.to_string(), member.clone())),
            }
        }
        drop(self.refresh(project));
        Membership { hub: self.clone(), project: project.into(), session: session.into(), member, handed: false }
    }

    /// Late y lee ya, tras una edición o al entrar, sin esperar al temporizador. Empieza al llamarla; el futuro solo
    /// sirve para esperar a que termine la lectura en marcha.
    pub fn refresh(self: &Arc<Self>, project: &str) -> BoxFuture<()> {
        let (finish, running) = watch::channel(());
        let (id, members) = {
            let mut projects = lock(&self.projects);
            let Some(entry) = projects.open.get_mut(project) else { return Box::pin(async {}) };
            if let Some(running) = &entry.running { entry.again = true; return finished(running.clone()); }
            if let Some(timer) = entry.timer.take() { timer.abort(); }
            entry.running = Some(running.clone());
            (entry.id, entry.members())
        };
        let presences: Vec<Presence> = members.iter().filter_map(|member| (member.presence)()).collect();
        let reading = (!presences.is_empty()).then(|| self.backend.call("coordination_sync", json!({ "project": project, "sessions": presences })));
        let (hub, project) = (self.clone(), project.to_string());
        tokio::spawn(async move {
            let board = match reading { Some(reading) => reading.await.ok(), None => None };
            if let Some(board) = board.and_then(|board| serde_json::from_value(board).ok()).map(Arc::new) {
                let members = lock(&hub.projects).open.get(&project).filter(|entry| entry.id == id).map(Project::members).unwrap_or_default();
                for member in members { (member.listener)(&board); }
            }
            hub.settle(&project, id);
            drop(finish);
        });
        finished(running)
    }

    /// Terminó una lectura: empieza la que se pidió entretanto o se deja puesto el temporizador.
    fn settle(self: &Arc<Self>, project: &str, id: u64) {
        {
            let mut projects = lock(&self.projects);
            let Some(entry) = projects.open.get_mut(project).filter(|entry| entry.id == id) else { return };
            entry.running = None;
            if !std::mem::take(&mut entry.again) {
                let (hub, project) = (self.clone(), project.to_string());
                entry.timer = Some(tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(SYNC_MS)).await;
                    drop(hub.refresh(&project));
                }).abort_handle());
                return;
            }
        }
        drop(self.refresh(project));
    }

    /// Gasta un turno automático del proyecto; falso si la conversación entre agentes está en pausa.
    pub fn spend_wake(&self, project: &str) -> bool {
        let mut projects = lock(&self.projects);
        let used = projects.wakes.entry(project.to_string()).or_default();
        if *used >= WAKE_LIMIT { return false; }
        *used += 1;
        true
    }

    /// Los agentes ya se escribieron [`WAKE_LIMIT`] veces seguidas sin que la persona interviniera.
    pub fn paused(&self, project: &str) -> bool { lock(&self.projects).wakes.get(project).is_some_and(|used| *used >= WAKE_LIMIT) }

    /// La persona intervino: la cuenta vuelve a empezar. Al salir de la pausa, cada chat vuelve a mirar sus
    /// mensajes pendientes con el registro nuevo.
    pub fn reset_wakes(self: &Arc<Self>, project: &str) {
        let used = lock(&self.projects).wakes.remove(project);
        if used.is_some_and(|used| used >= WAKE_LIMIT) { drop(self.refresh(project)); }
    }
}

impl Project {
    fn members(&self) -> Vec<Arc<Member>> { self.members.iter().map(|(_, member)| member.clone()).collect() }
}

fn finished(mut running: watch::Receiver<()>) -> BoxFuture<()> { Box::pin(async move { while running.changed().await.is_ok() {} }) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::ToolItem;
    use crate::launch::fake::{ready, settle, FakeBackend, Reply};

    fn tool(id: &str, name: &str, input: Value, status: ToolStatus) -> ChatItem {
        ChatItem::Tool(ToolItem { id: id.into(), name: name.into(), input: input.as_object().unwrap().clone(), status, output: None, patch: None,
            change_stats: None, artifacts: None, a11y_events: None, at: None })
    }
    fn note(id: &str, to: &str, at: u64, kind: NoteKind) -> PeerNote {
        PeerNote { id: id.into(), to: to.into(), from: "other".into(), from_label: "Codex · API".into(), kind, path: Some("src/a.ts".into()),
            text: format!("aviso {id}"), at, can_delegate: false }
    }
    fn paths(name: &str, input: Value) -> Vec<String> { edit_paths(name, input.as_object().unwrap()) }

    #[test]
    fn only_reservations_made_together_share_a_row() {
        let claim = |id: &str, reason: &str, expires| PeerClaim { id: id.into(), session: "s".into(), holder: "Codex · API".into(), kind: ClaimKind::Path,
            name: format!("src/{id}"), reason: reason.into(), at: 1, expires };
        let groups = reservation_groups(&[claim("a", "Fix", 5), claim("b", "Fix", 5), claim("c", "Fix", 6), claim("d", "Docs", 5)]);
        assert_eq!(groups.iter().map(|group| group.iter().map(|claim| claim.id.as_str()).collect::<String>()).collect::<Vec<_>>(), ["ab", "c", "d"]);
    }

    #[test]
    fn only_edit_tools_count_as_edits_and_a_move_changes_both_paths() {
        assert_eq!(paths("Edit", json!({ "file_path": "src/a.ts" })), ["src/a.ts"]);
        assert_eq!(paths("NotebookEdit", json!({ "notebook_path": "notes.ipynb" })), ["notes.ipynb"]);
        assert_eq!(paths("Move", json!({ "path": "old.ts", "destination": "new.ts" })), ["old.ts", "new.ts"]);
        assert!(paths("Read", json!({ "file_path": "src/a.ts" })).is_empty());
        assert!(paths("Bash", json!({ "command": "rm -rf src" })).is_empty());
        assert!(paths("Write", json!({ "file_path": "   " })).is_empty());
        // Trex CLI conserva sus nombres para estas ediciones.
        assert_eq!(paths("edit_file", json!({ "path": "src/a.ts", "oldText": "a", "newText": "b" })), ["src/a.ts"]);
        assert_eq!(paths("rename_file", json!({ "path": "old.ts", "destination": "new.ts" })), ["old.ts", "new.ts"]);
        assert_eq!(paths("remove_file", json!({ "path": "gone.ts" })), ["gone.ts"]);
        assert!(paths("read_file", json!({ "path": "src/a.ts" })).is_empty());
        assert_eq!(paths("TrexPatch", json!({ "patch": "{}", "files": [{ "file_path": "src/a.ts" }, null, { "file_path": "src/b.ts" }] })), ["src/a.ts", "src/b.ts"]);
    }

    #[test]
    fn new_edits_are_recorded_once_after_the_tool_finishes_and_only_when_it_succeeded() {
        let mut seen = HashSet::new();
        assert!(new_edits(&[tool("t1", "Edit", json!({ "file_path": "src/a.ts" }), ToolStatus::Running)], &mut seen).is_empty(), "espera su resultado");
        assert!(!seen.contains("t1"));
        let items = [
            tool("t1", "Edit", json!({ "file_path": "src/a.ts" }), ToolStatus::Done), tool("t2", "Write", json!({ "file_path": "src/a.ts" }), ToolStatus::Done),
            tool("t3", "Edit", json!({ "file_path": "src/b.ts" }), ToolStatus::Error), tool("t4", "Read", json!({ "file_path": "src/c.ts" }), ToolStatus::Done),
            ChatItem::notice("u1", crate::chat::Tone::Info, "hola"),
        ];
        assert_eq!(new_edits(&items, &mut seen), ["src/a.ts"], "sin repetir, y las que fallaron no cuentan");
        assert!(new_edits(&items, &mut seen).is_empty(), "nunca se anotan dos veces");
    }

    #[test]
    fn notes_travel_ahead_of_the_message_and_can_be_stripped_from_history() {
        let notes = [note("n1", "me", 1, NoteKind::Conflict), note("n2", "me", 2, NoteKind::Message)];
        let text = with_notes(&notes, "Arregla el login");
        assert_eq!(text, "[Trex · otras sesiones de este proyecto]\n- aviso n1\n- aviso n2\n[/Trex]\n\nArregla el login");
        assert_eq!(without_notes(&text), "Arregla el login");
        assert_eq!(with_notes(&[], "Arregla el login"), "Arregla el login");
        for plain in ["[Trex · otras sesiones de este proyecto] sin cierre", "texto normal [/Trex]"] { assert_eq!(without_notes(plain), plain); }
    }

    #[test]
    fn a_session_sees_its_own_notes_oldest_first_and_every_peer_but_itself() {
        let session = |id: &str| PeerSession { id: id.into(), label: id.into(), agent: "codex".into(), task: None, working: false, seen: 0 };
        let board = PeerBoard { sessions: ["me", "a", "b"].map(session).into(), claims: Vec::new(),
            notes: [("n2", "me", 20), ("x", "a", 5), ("n1", "me", 10)].map(|(id, to, at)| note(id, to, at, NoteKind::Conflict)).into() };
        assert_eq!(notes_for(Some(&board), "me").iter().map(|note| note.id.as_str()).collect::<Vec<_>>(), ["n1", "n2"]);
        assert_eq!(peers_of(Some(&board), "me").iter().map(|peer| peer.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert!(notes_for(None, "me").is_empty() && peers_of(None, "me").is_empty());
    }

    #[test]
    fn coordination_tools_are_recognized_and_the_instructions_stay_a_single_cli_safe_line() {
        for name in COORDINATION_TOOLS { assert!(is_coordination_tool(name) && PEER_INSTRUCTIONS.contains(name)); }
        assert!(!is_coordination_tool("trex_read_messages") && !is_coordination_tool(""));
        assert!(!PEER_INSTRUCTIONS.contains(['"', '\n', '\r', '\\']));
        assert!(PEER_INSTRUCTIONS.len() < 200, "las instrucciones de Codex tienen un presupuesto en bytes");
    }

    #[test]
    fn an_automatic_turn_is_remembered_as_the_other_sessions_message() {
        let notes = [note("n1", "me", 1, NoteKind::Message), note("c1", "me", 2, NoteKind::Conflict)];
        let wake = with_notes(&notes, PEER_WAKE);
        assert_eq!(without_notes(&wake), notes_block(&notes), "el historial guarda los avisos y no las instrucciones");
        assert_eq!(peer_turn_notes(&without_notes(&wake)).unwrap(), ["aviso n1", "aviso c1"]);
        assert_eq!(peer_turn_notes(&with_notes(&notes, "Arregla el login")), None, "un mensaje de la persona nunca es un turno automático");
        assert_eq!(peer_turn_notes("Hola"), None);
        let long = "Hace 1 min · mensaje de «Codex · API»: Primera línea\n- con su lista\nSegunda línea";
        let several = [PeerNote { text: long.into(), ..note("n3", "me", 3, NoteKind::Message) }, PeerNote { text: "Hace 2 min · otro".into(), ..note("n4", "me", 4, NoteKind::Conflict) }];
        assert_eq!(peer_turn_notes(&notes_block(&several)).unwrap(), [long, "Hace 2 min · otro"]);
        let parts = |age: &str, from: Option<&str>, text: &str| PeerNoteParts { age: age.into(), from: from.map(str::to_string), text: text.into() };
        assert_eq!(peer_note_parts("Hace 1 min · mensaje de «Codex · API (2)»: ¿Puedo?\nGracias"), parts("Hace 1 min", Some("Codex · API (2)"), "¿Puedo?\nGracias"));
        assert_eq!(peer_note_parts("Hace un momento · «Codex» editó src/a.ts"), parts("Hace un momento", None, "«Codex» editó src/a.ts"));
        assert_eq!(peer_note_parts("texto libre"), parts("", None, "texto libre"));
    }

    #[test]
    fn a_peer_notice_is_split_into_what_the_chat_shows() {
        let conflict = |age: &str, path: &str, label: &str, you_edited, claimed, since: Option<&str>, reason: Option<&str>, advice: &str| Some(PeerNoticeView::Conflict {
            age: age.into(), path: path.into(), label: label.into(), you_edited, claimed, since: since.map(str::to_string), reason: reason.map(str::to_string), advice: advice.into() });
        let advice = "Revisa su cambio antes de seguir y, si os vais a pisar, poneos de acuerdo con trex_message.";
        let label = "Claude Code · oye una investigacion que deseo que hagas si actualmente se...";
        let why = "Evaluar optimización de MRT2 Base tras la comparación de calidad del usuario";
        assert_eq!(peer_notice(&format!("Hace un momento · «{label}» editó native/src/generative.rs, que tienes reservado ({why}). {advice}")),
            conflict("Hace un momento", "native/src/generative.rs", label, false, true, None, Some(why), advice));
        let check = "Comprueba que no has deshecho su trabajo y poneos de acuerdo con trex_message.";
        assert_eq!(peer_notice(&format!("Hace 3 min · Editaste src/a.ts, que «Codex · API (2)» tiene reservado (Rediseñar (avisos)). {check}")),
            conflict("Hace 3 min", "src/a.ts", "Codex · API (2)", true, true, None, Some("Rediseñar (avisos)"), check), "un motivo puede llevar paréntesis");
        assert_eq!(peer_notice(&format!("Hace 3 min · Editaste src/a.ts, que «Codex» tiene reservado. {check}")),
            conflict("Hace 3 min", "src/a.ts", "Codex", true, true, None, None, check), "la reserva puede no tener motivo");
        let reread = "Vuelve a leerlo antes de seguir editándolo y, si os vais a pisar, poneos de acuerdo con trex_message.";
        assert_eq!(peer_notice(&format!("Hace un momento · «Codex» editó src/api.ts, que tú también cambiaste hace poco. {reread}")),
            conflict("Hace un momento", "src/api.ts", "Codex", false, false, None, None, reread));
        let last = "Comprueba que no has deshecho su trabajo y poneos de acuerdo con trex_message si hace falta.";
        assert_eq!(peer_notice(&format!("Hace un momento · Editaste C:\\app\\src\\api.ts, que «Codex» cambió hace 2 min. {last}")),
            conflict("Hace un momento", "C:\\app\\src\\api.ts", "Codex", true, false, Some("hace 2 min"), None, last));
        assert_eq!(peer_notice("Hace 2 min · mensaje de «Codex · API (2)»: ¿Puedo tocar src/api.ts?\nGracias"),
            Some(PeerNoticeView::Message { age: "Hace 2 min".into(), from: "Codex · API (2)".into(), text: "¿Puedo tocar src/api.ts?\nGracias".into() }));
        for other in ["texto libre", "Modo cambiado a planificación.", "Hace un momento · otra cosa que no es un choque", ""] { assert_eq!(peer_notice(other), None, "{other}"); }
    }

    #[test]
    fn the_conflict_sentences_are_still_the_ones_the_registry_writes() {
        let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../trex-core/src/coordination.rs")).unwrap();
        for phrase in [
            "editó {path}, que tienes reservado{why}. Revisa su cambio antes de seguir",
            "Editaste {path}, que «{label}» tiene reservado{why}. Comprueba que no has deshecho su trabajo",
            "editó {path}, que tú también cambiaste hace poco. Vuelve a leerlo antes de seguir editándolo",
            "Editaste {path}, que «{label}» cambió {}. Comprueba que no has deshecho su trabajo",
        ] { assert!(source.contains(phrase), "el registro ya no dice «{phrase}»: actualiza `peer_notice`"); }
    }

    /// Responde a `coordination_sync` con quienes se presentaron.
    fn board_of(args: &Value) -> Value {
        let sessions: Vec<Value> = args.list("sessions").iter().map(|session| { let mut session = session.clone(); session["seen"] = json!(1); session }).collect();
        json!({ "sessions": sessions, "claims": [], "notes": [] })
    }
    fn registry() -> Arc<FakeBackend> { FakeBackend::new(|command, args| Ok(if command == "coordination_sync" { board_of(args) } else { Value::Null })) }
    fn synced(backend: &FakeBackend) -> Vec<Vec<String>> {
        backend.calls().iter().filter(|(command, _)| command == "coordination_sync")
            .map(|(_, args)| args.list("sessions").iter().map(|session| session.text("id").to_string()).collect()).collect()
    }
    /// Un chat que apunta en `heard` los registros que recibe.
    fn member(id: &'static str, working: bool, heard: &Arc<Mutex<Vec<Arc<PeerBoard>>>>) -> Member {
        let heard = heard.clone();
        Member {
            presence: Box::new(move || Some(Presence { id: id.into(), label: id.into(), agent: "codex".into(), task: None, working })),
            listener: Box::new(move |board| lock(&heard).push(board.clone())),
        }
    }
    fn ear() -> Arc<Mutex<Vec<Arc<PeerBoard>>>> { Arc::default() }
    async fn beat() { tokio::time::advance(Duration::from_millis(SYNC_MS)).await; settle().await; }

    #[tokio::test(start_paused = true)]
    async fn one_heartbeat_per_project_registers_every_live_session_and_hands_each_the_board() {
        let (backend, a, b) = (registry(), ear(), ear());
        let hub = CoordinationHub::new(backend.clone());
        let _a = hub.join("D:/app", "a", member("a", false, &a));
        settle().await;
        let _b = hub.join("D:/app", "b", member("b", true, &b));
        settle().await;
        assert_eq!(backend.calls().last().unwrap(), &("coordination_sync".to_string(), json!({ "project": "D:/app", "sessions": [
            { "id": "a", "label": "a", "agent": "codex", "task": null, "working": false }, { "id": "b", "label": "b", "agent": "codex", "task": null, "working": true }] })));
        assert_eq!(lock(&a).last().unwrap().sessions.len(), 2, "quien ya estaba se entera del nuevo");
        assert!(lock(&b).last().unwrap().sessions[1].working);
        assert_eq!(synced(&backend).len(), 2);
        tokio::time::advance(Duration::from_millis(SYNC_MS - 1)).await;
        settle().await;
        assert_eq!(synced(&backend).len(), 2, "todavía no toca");
        tokio::time::advance(Duration::from_millis(1)).await;
        settle().await;
        assert_eq!(synced(&backend).len(), 3, "un solo temporizador por proyecto");
        beat().await;
        assert_eq!(synced(&backend).len(), 4, "y sigue latiendo");
    }

    #[tokio::test(start_paused = true)]
    async fn a_refresh_during_a_beat_is_coalesced_into_one_more_beat() {
        let gate = Arc::new(tokio::sync::Notify::new());
        let held = gate.clone();
        let backend = FakeBackend::slow(move |command, args| -> Reply {
            if command != "coordination_sync" { return ready(Ok(Value::Null)); }
            let (held, board) = (held.clone(), board_of(&args));
            Box::pin(async move { held.notified().await; Ok(board) })
        });
        let (hub, heard) = (CoordinationHub::new(backend.clone()), ear());
        let _a = hub.join("D:/app", "a", member("a", false, &heard));
        let (first, second) = (hub.refresh("D:/app"), hub.refresh("D:/app"));
        settle().await;
        assert_eq!(synced(&backend).len(), 1, "la lectura en marcha se comparte");
        gate.notify_one();
        first.await;
        second.await;
        assert_eq!(lock(&heard).len(), 1, "quien esperaba ya tiene el registro");
        settle().await;
        assert_eq!(synced(&backend).len(), 2, "lo editado entretanto se lee justo después");
        gate.notify_one();
        settle().await;
        assert_eq!((synced(&backend).len(), lock(&heard).len()), (2, 2), "y solo una vez");
    }

    #[tokio::test(start_paused = true)]
    async fn leaving_removes_the_session_and_stops_the_timer_with_the_last_one() {
        let backend = registry();
        let hub = CoordinationHub::new(backend.clone());
        let (a, b) = (hub.join("D:/app", "a", member("a", false, &ear())), hub.join("D:/app", "b", member("b", false, &ear())));
        settle().await;
        a.leave();
        settle().await;
        let leaves = || backend.calls().into_iter().filter(|(command, _)| command == "coordination_leave").map(|(_, args)| args).collect::<Vec<_>>();
        assert_eq!(leaves(), [json!({ "project": "D:/app", "session": "a" })]);
        beat().await;
        assert_eq!(synced(&backend).last().unwrap(), &["b"]);
        // Entra otra vez con el mismo nombre: soltar la anterior no la saca.
        let again = hub.join("D:/app", "b", member("b", false, &ear()));
        settle().await;
        drop(b);
        settle().await;
        assert_eq!(leaves().len(), 1);
        drop(again);
        settle().await;
        assert_eq!(leaves().len(), 2);
        let count = synced(&backend).len();
        hub.refresh("D:/app").await;
        beat().await;
        assert_eq!(synced(&backend).len(), count, "un proyecto sin chats no late");
    }

    #[tokio::test(start_paused = true)]
    async fn sessions_without_presence_are_skipped_and_a_failed_beat_retries_on_the_timer() {
        let backend = FakeBackend::new(|command, _| if command == "coordination_sync" { Err("offline".into()) } else { Ok(Value::Null) });
        let (hub, heard) = (CoordinationHub::new(backend.clone()), ear());
        let _ghost = hub.join("D:/app", "ghost", Member { presence: Box::new(|| None), ..member("ghost", false, &heard) });
        settle().await;
        assert!(synced(&backend).is_empty(), "sin nadie a quien registrar no se llama");
        let _a = hub.join("D:/app", "a", member("a", false, &heard));
        settle().await;
        assert_eq!(synced(&backend), [["a"]]);
        assert!(lock(&heard).is_empty());
        beat().await;
        assert_eq!(synced(&backend).len(), 2, "un fallo no detiene el latido");
    }

    #[tokio::test(start_paused = true)]
    async fn the_agents_budget_pauses_after_the_limit_and_a_persons_message_resumes_it() {
        let backend = registry();
        let hub = CoordinationHub::new(backend.clone());
        let _a = hub.join("D:/app", "a", member("a", false, &ear()));
        settle().await;
        for _ in 0..WAKE_LIMIT { assert!(hub.spend_wake("D:/app")); }
        assert!(!hub.spend_wake("D:/app") && hub.paused("D:/app"));
        assert!(!hub.paused("D:/other"), "cada proyecto cuenta su conversación");
        let before = synced(&backend).len();
        hub.reset_wakes("D:/app");
        settle().await;
        assert!(!hub.paused("D:/app"));
        assert_eq!(synced(&backend).len(), before + 1, "al seguir, cada chat recibe al momento el registro nuevo");
        hub.spend_wake("D:/app");
        hub.reset_wakes("D:/app");
        settle().await;
        assert_eq!(synced(&backend).len(), before + 1, "un mensaje normal solo reinicia la cuenta");
    }

    #[tokio::test]
    async fn the_registry_receives_the_names_and_arguments_it_expects() {
        let backend = FakeBackend::new(|command, _| Ok(match command {
            "coordination_record_edits" => json!([{ "path": "src/a.ts" }]),
            "coordination_tools" => json!([{ "name": "trex_peers" }]),
            "coordination_call" => json!({ "isError": false }),
            _ => Value::Null,
        }));
        assert_eq!(coordination_record_edits(&*backend, "/p", "s", &["src/a.ts".into()]).await.unwrap().len(), 1);
        coordination_ack_notes(&*backend, "/p", "s", &["n1".into()]).await.unwrap();
        assert_eq!(coordination_tools(&*backend).await.unwrap()[0].text("name"), "trex_peers");
        coordination_call(&*backend, "/p", "s", "trex_peers", &Value::Null).await.unwrap();
        assert_eq!(backend.calls(), [
            ("coordination_record_edits", json!({ "project": "/p", "session": "s", "paths": ["src/a.ts"] })),
            ("coordination_ack_notes", json!({ "project": "/p", "session": "s", "ids": ["n1"] })),
            ("coordination_tools", json!({})),
            ("coordination_call", json!({ "project": "/p", "session": "s", "name": "trex_peers", "arguments": {} })),
        ].map(|(command, args)| (command.to_string(), args)));
    }
}
