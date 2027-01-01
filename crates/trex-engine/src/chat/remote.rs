//! Lo que ve el móvil de cada chat. De `src/remoteProtocol.ts`.
//!
//! El estado de un chat se traduce a un resumen pequeño (la lista de sesiones) y a un detalle acotado (la sesión que
//! alguien mira en el móvil). Nada de esto se guarda: se recalcula y se publica mientras haya un móvil conectado.
//!
//! El JSON lo leen la app de iPhone (`ios/Sources`) y la página del móvil (`trex-web`), que no se actualizan a la vez que
//! el servidor: los nombres, y que lo que falta salga como `null`, son parte del trato.
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::describe::describe_tool;
use super::references::split_attached_files;
use super::tasks::{ChatTask, TaskState};
use super::{
    diff_stats, pending_permissions, questions_of, questions_title, ChatItem, ChatState, PermissionItem, ProcessState, Question, QuestionChoice, QuestionOption, ToolStatus, Tone,
};
use crate::json::{stringify, text, truthy, Fields, Json};
use crate::session::Provider;
use crate::text::{one_line, shorten, trim};

/// Cuántos elementos del final se mandan al móvil y cuánto texto por elemento.
pub const DETAIL_ITEMS: usize = 60;
const MAX_TEXT: usize = 6000;
/// Los colores de la ventana que se dicen al móvil, para que se vea como ella, y la variable que los lleva en su página.
pub const THEME_COLORS: [(&str, &str); 14] = [
    ("app", "--bg-app"), ("sidebar", "--bg-sidebar"), ("surface", "--bg-surface"), ("elevated", "--bg-elevated"), ("inset", "--bg-inset"),
    ("selected", "--session-selected"), ("border", "--border"), ("borderStrong", "--border-strong"), ("text", "--text"), ("muted", "--text-muted"),
    ("dim", "--text-dim"), ("accent", "--accent"), ("accentText", "--accent-strong"), ("accentInk", "--accent-contrast"),
];
const MAX_LINE: usize = 160;
const MAX_FILES: usize = 20;

/// Herramientas que no son trabajo visible: las listas de tareas y las preguntas tienen su propio sitio.
const QUIET_TOOLS: [&str; 5] = ["TodoWrite", "TaskCreate", "TaskUpdate", "AskUserQuestion", "ExitPlanMode"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteStatus { Needs, Working, Idle, Exited }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NeedKind { Permission, Question, Plan }

/// Lo que una sesión espera de la persona, en una línea.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteNeed { pub kind: NeedKind, pub item: String, pub label: String }

/// `path` sirve para encontrar su icono; `order` es su lugar en la barra lateral.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteProject { pub id: String, pub name: String, pub path: String, pub order: u64 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSession {
    pub id: String,
    pub title: String,
    pub project: RemoteProject,
    pub provider: Provider,
    /// Perfil y modelo, para reconocer la sesión («Claude Code · Opus»).
    pub agent: String,
    pub model: Option<String>,
    pub status: RemoteStatus,
    pub need: Option<RemoteNeed>,
    /// Qué hace ahora mismo («Editando remote.rs»).
    pub activity: Option<String>,
    /// Último cambio visible (ms desde epoch), para ordenar y para «hace 3 min».
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum RemoteItem {
    User { id: String, text: String, images: usize, files: Vec<String> },
    Text { id: String, text: String, #[serde(rename = "final")] done: bool },
    Tool { id: String, verb: String, target: String, status: ToolStatus, added: usize, removed: usize },
    Notice { id: String, tone: Tone, text: String },
    Turn { id: String, duration_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteOption { pub label: String, pub title: String, pub description: String, pub recommended: bool }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteQuestion {
    pub question: String,
    pub header: String,
    pub multi_select: bool,
    pub other: bool,
    pub secret: bool,
    pub options: Vec<RemoteOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RemotePending {
    Permission {
        item: String,
        tool: String,
        verb: String,
        target: String,
        command: Option<String>,
        cwd: String,
        description: String,
        added: usize,
        removed: usize,
        /// Texto del botón «permitir siempre» que propone el propio asistente, si lo ofrece.
        remember: Option<String>,
        /// Lo que pide, cuando no es un comando (rutas, URL, permisos extra).
        detail: Option<String>,
    },
    Question { item: String, title: String, questions: Vec<RemoteQuestion> },
    Plan { item: String, plan: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteTasks { pub done: usize, pub total: usize, pub current: Option<String> }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDetail {
    pub id: String,
    #[serde(deserialize_with = "known")]
    pub items: Vec<RemoteItem>,
    /// Elementos más antiguos que no se mandan: el móvil solo ve el final.
    pub hidden: usize,
    pub tasks: RemoteTasks,
    pub pending: Option<RemotePending>,
    pub running: bool,
    pub turn_started_at: Option<u64>,
    /// Lo que se escriba ahora irá a la cola: el asistente está trabajando.
    pub queues: bool,
    pub queued: usize,
    /// Nadie ha abierto la sesión: aún no hay historial cargado.
    pub dormant: bool,
    /// Por qué no se puede escribir, si no se puede.
    pub locked: Option<String>,
}

/// Los elementos que esta versión conoce. Una página abierta desde antes de actualizar el equipo no se queda sin chat por
/// uno nuevo.
fn known<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<RemoteItem>, D::Error> {
    Ok(Vec::<Value>::deserialize(from)?.into_iter().filter_map(|item| serde_json::from_value(item).ok()).collect())
}

/// Una sola línea que cabe en la lista del móvil.
fn line(value: &str) -> String { shorten(&one_line(value), MAX_LINE) }

/// Último componente de una ruta de Windows o de Unix.
fn path_name(path: &str) -> &str { path.rsplit(['\\', '/']).find(|part| !part.is_empty()).unwrap_or(path) }

pub fn pending_item(items: &[ChatItem]) -> Option<&PermissionItem> { pending_permissions(items).next() }

/// Qué hace una herramienta en una frase; vacía si no se sabe.
fn doing(name: &str, input: &Json, cwd: &str) -> String {
    let tool = describe_tool(name, input, cwd, true);
    trim(&format!("{} {}", tool.verb, tool.target)).to_string()
}

pub fn remote_need(item: Option<&PermissionItem>, cwd: &str) -> Option<RemoteNeed> {
    let item = item?;
    let (kind, label) = match item.tool_name.as_str() {
        "AskUserQuestion" => {
            let questions = questions_of(&item.input);
            let first = questions.first().map_or("Te hace una pregunta", |question| &question.question);
            (NeedKind::Question, if questions.len() > 1 { format!("{first} (+{})", questions.len() - 1) } else { first.into() })
        }
        "ExitPlanMode" => (NeedKind::Plan, "Propone un plan".into()),
        name => (NeedKind::Permission, Some(doing(name, &item.input, cwd)).filter(|label| !label.is_empty()).unwrap_or_else(|| name.into())),
    };
    Some(RemoteNeed { kind, item: item.id.clone(), label: line(&label) })
}

/// La herramienta en curso más reciente del turno actual, en una frase.
pub fn current_activity(items: &[ChatItem], cwd: &str) -> Option<String> {
    items.iter().rev().take_while(|item| item.as_user().is_none()).filter_map(ChatItem::as_tool)
        .find(|tool| tool.status == ToolStatus::Running && !QUIET_TOOLS.contains(&tool.name.as_str()))
        .map(|tool| line(&doing(&tool.name, &tool.input, cwd)))
}

pub fn remote_status(state: &ChatState) -> RemoteStatus {
    if pending_item(&state.items).is_some() { return RemoteStatus::Needs; }
    if state.pending_turns > 0 { return RemoteStatus::Working; }
    if matches!(state.process, ProcessState::Exited | ProcessState::Failed) { RemoteStatus::Exited } else { RemoteStatus::Idle }
}

/// Lo que el móvil sabe pintar. Se omiten el pensamiento, los permisos y las herramientas con sitio propio.
fn visible(item: &ChatItem) -> bool {
    match item {
        ChatItem::User(_) | ChatItem::Notice(_) | ChatItem::Turn(_) => true,
        ChatItem::Text(item) => !trim(&item.text).is_empty(),
        ChatItem::Tool(item) => !QUIET_TOOLS.contains(&item.name.as_str()),
        ChatItem::Thinking(_) | ChatItem::Permission(_) => false,
    }
}

fn remote_item(item: &ChatItem, cwd: &str) -> Option<RemoteItem> {
    if !visible(item) { return None; }
    let id = item.id().to_string();
    Some(match item {
        ChatItem::User(item) => {
            // Los archivos viajan como rutas al final del mensaje: el móvil enseña solo sus nombres.
            let (text, files) = split_attached_files(&item.text);
            RemoteItem::User { id, text: shorten(trim(&text), MAX_TEXT), images: item.images, files: files.iter().take(MAX_FILES).map(|path| path_name(path).into()).collect() }
        }
        ChatItem::Text(item) => RemoteItem::Text { id, text: shorten(&item.text, MAX_TEXT), done: item.done },
        ChatItem::Tool(item) => {
            let tool = describe_tool(&item.name, &item.input, cwd, item.status == ToolStatus::Running);
            let stats = item.change_stats.unwrap_or_else(|| diff_stats(item.patch.as_deref()));
            RemoteItem::Tool { id, verb: tool.verb, target: line(&tool.target), status: item.status, added: stats.added, removed: stats.removed }
        }
        ChatItem::Notice(item) => RemoteItem::Notice { id, tone: item.tone, text: shorten(&item.text, 600) },
        ChatItem::Turn(item) => RemoteItem::Turn { id, duration_ms: item.duration_ms },
        ChatItem::Thinking(_) | ChatItem::Permission(_) => return None,
    })
}

pub fn remote_pending(item: Option<&PermissionItem>, cwd: &str) -> Option<RemotePending> {
    let item = item?;
    Some(match item.tool_name.as_str() {
        "AskUserQuestion" => RemotePending::Question { item: item.id.clone(), title: questions_title(&item.input).into(), questions: questions_of(&item.input).into_iter().map(remote_question).collect() },
        "ExitPlanMode" => RemotePending::Plan { item: item.id.clone(), plan: shorten(item.input.text("plan"), 12_000) },
        _ => remote_permission(item, cwd),
    })
}

fn remote_question(question: Question) -> RemoteQuestion {
    let option = |option: QuestionOption| RemoteOption { label: option.label, title: option.title, description: option.description, recommended: option.recommended };
    RemoteQuestion { question: question.question, header: question.header, multi_select: question.multi_select, other: question.other, secret: question.secret,
        options: question.options.into_iter().map(option).collect() }
}

fn remote_permission(item: &PermissionItem, cwd: &str) -> RemotePending {
    let (name, input) = (&item.tool_name, &item.input);
    let (tool, stats) = (describe_tool(name, input, cwd, true), diff_stats(item.patch.as_deref()));
    let command = match input.field("command") {
        Value::Array(parts) => parts.iter().map(|part| part.as_str().map_or_else(|| stringify(part), str::to_string)).collect::<Vec<_>>().join(" "),
        command => text(command).into(),
    };
    let first = |options: [&str; 2]| options.into_iter().find(|text| !text.is_empty()).unwrap_or("").to_string();
    RemotePending::Permission {
        item: item.id.clone(),
        tool: name.clone(),
        command: (!command.is_empty()).then(|| shorten(&command, 4000)),
        cwd: first([input.text("cwd"), cwd]),
        description: shorten(&first([&item.description, input.text("description")]), 600),
        added: stats.added,
        removed: stats.removed,
        remember: remember_label(&item.suggestions),
        detail: command.is_empty().then(|| shorten(&permission_detail(name, input, &tool.target), 1500)),
        verb: tool.verb,
        target: tool.target,
    }
}

/// Lo que dice el botón «permitir siempre», igual que en la tarjeta del escritorio.
pub fn remember_label(suggestions: &[Value]) -> Option<String> {
    let first = suggestions.first()?;
    let edits = first.text("type") == "setMode" && first.text("mode") == "acceptEdits";
    Some(first.field("label").as_str().unwrap_or(if edits { "Aceptar ediciones en esta sesión" } else { "Permitir siempre" }).into())
}

/// Los permisos de más que pide Codex (la red o carpetas), en frases cortas.
pub fn requested_permissions(input: &Json) -> Vec<String> {
    let permissions = input.field("permissions");
    let paths = |access: &str, label: &str| permissions.field("fileSystem").list(access).iter().map(|path| format!("{label} {}", text(path))).collect::<Vec<_>>();
    let network = truthy(permissions.field("network").field("enabled")).then(|| "Acceso a la red".to_string());
    let lines: Vec<String> = network.into_iter().chain(paths("write", "Escribir en")).chain(paths("read", "Leer")).collect();
    if lines.is_empty() { vec!["Permisos adicionales".into()] } else { lines }
}

fn permission_detail(tool: &str, input: &Json, target: &str) -> String {
    if tool == "Permissions" { return requested_permissions(input).join("\n"); }
    if !target.is_empty() || input.is_empty() { return target.into(); }
    // Ida y vuelta: así los números salen como los escribe JavaScript (`3`, no `3.0`).
    serde_json::from_str::<Value>(&stringify(input)).and_then(|input| serde_json::to_string_pretty(&input)).unwrap_or_default()
}

pub fn remote_tasks(tasks: &[ChatTask]) -> RemoteTasks {
    let current = tasks.iter().find(|task| task.status == TaskState::InProgress).map(|task| task.title.as_str());
    RemoteTasks {
        done: tasks.iter().filter(|task| task.status == TaskState::Completed).count(),
        total: tasks.len(),
        current: current.filter(|title| !title.is_empty()).map(line),
    }
}

/// Momento del último cambio visible: el final de una respuesta, un mensaje o una herramienta.
pub fn last_activity_at(state: &ChatState, fallback: u64) -> u64 {
    state.items.iter().rev().find_map(|item| match item {
        ChatItem::Turn(item) => item.ended_at,
        ChatItem::User(item) => item.at,
        ChatItem::Tool(item) => item.at,
        _ => None,
    }.filter(|at| *at > 0)).or(state.turn_started_at).unwrap_or(fallback)
}

pub struct DetailInput<'a> {
    pub id: &'a str,
    pub state: &'a ChatState,
    pub cwd: &'a str,
    pub tasks: &'a [ChatTask],
    pub queues: bool,
    pub queued: usize,
    pub dormant: bool,
    pub locked: Option<String>,
}

pub fn remote_detail(input: DetailInput) -> RemoteDetail {
    let state = input.state;
    // Solo se traduce lo que viaja: un chat largo tiene miles de elementos y esto corre cada vez que cambia.
    let mut items: Vec<RemoteItem> = state.items.iter().rev().filter_map(|item| remote_item(item, input.cwd)).take(DETAIL_ITEMS).collect();
    items.reverse();
    RemoteDetail {
        id: input.id.into(),
        hidden: state.items.iter().filter(|item| visible(item)).count() - items.len(),
        items,
        tasks: remote_tasks(input.tasks),
        pending: remote_pending(pending_item(&state.items), input.cwd),
        running: state.pending_turns > 0,
        turn_started_at: state.turn_started_at,
        queues: input.queues,
        queued: input.queued,
        dormant: input.dormant,
        locked: input.locked,
    }
}

// --- Órdenes que llegan del móvil ---------------------------------------------------

/// Un adjunto ya subido a este equipo: `remote.rs` cambia el id que manda el móvil por su ruta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile { pub path: String, pub name: String, pub image: bool }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteAction {
    Send { text: String, files: Vec<RemoteFile> },
    Answer { item: String, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>> },
    Interrupt,
}

/// `command` identifica la orden: se devuelve con el resultado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCommand { pub command: u64, pub session: String, pub action: RemoteAction }

/// Una orden para una sesión. `remote.rs` ya la filtró, pero no se confía en la forma.
pub fn parse_remote_command(value: &Value) -> Option<RemoteCommand> {
    let (command, session, action) = (value.field("command").as_u64()?, value.field("session").as_str()?, value.record("action")?);
    let action = match action.text("kind") {
        "send" => {
            let text = action.field("text").as_str()?;
            let files: Vec<RemoteFile> = action.list("files").iter().take(MAX_FILES).filter_map(|file| {
                let path = Some(file.text("path")).filter(|path| !path.is_empty())?;
                Some(RemoteFile { path: path.into(), name: file.field("name").as_str().unwrap_or(path_name(path)).into(), image: file.flag("image") })
            }).collect();
            if trim(text).is_empty() && files.is_empty() { return None; }
            RemoteAction::Send { text: text.into(), files }
        }
        "answer" => RemoteAction::Answer {
            item: action.field("item").as_str()?.into(),
            allowed: action.flag("allowed"),
            remember: action.flag("remember"),
            choices: action.field("choices").as_array().map(|choices| choices.iter().map(|choice| QuestionChoice {
                question: choice.text("question").into(),
                selected: choice.list("selected").iter().filter_map(Value::as_str).map(str::to_string).collect(),
                other: choice.text("other").into(),
            }).collect()),
        },
        "interrupt" => RemoteAction::Interrupt,
        _ => return None,
    };
    Some(RemoteCommand { command, session: session.into(), action })
}

// --- Catálogo y peticiones sin sesión (abrir y cerrar chats, favoritos…) ---------------

/// Todos los proyectos, no solo los que tienen chats, y los perfiles con los que se abre uno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoteCatalog { pub projects: Vec<CatalogProject>, pub profiles: Vec<CatalogProfile> }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogProject { pub id: String, pub name: String, pub path: String, pub favorite: bool, pub order: u64 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProfile {
    pub id: String,
    pub name: String,
    pub provider: Provider,
    pub is_default: bool,
    /// Modos de permisos del asistente y el que heredaría un chat nuevo ahora mismo.
    pub modes: Vec<CatalogMode>,
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogMode { pub value: String, pub label: String, pub description: String }

/// Una conversación guardada que se retoma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteConversation { pub id: String, pub title: String }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteRequestAction {
    Open {
        project: String,
        profile: String,
        model: Option<String>,
        effort: Option<String>,
        fast: Option<bool>,
        mode: Option<String>,
        conversation: Option<RemoteConversation>,
        /// El primer mensaje; puede ir vacío.
        text: String,
    },
    Close { session: String },
    Favorite { project: String, favorite: bool },
    Conversations { project: String, profile: String },
    Models { project: String, profile: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRequest { pub command: u64, pub action: RemoteRequestAction }

fn filled(from: &impl Fields, key: &str) -> Option<String> { Some(from.text(key)).filter(|text| !text.is_empty()).map(str::to_string) }

/// Una petición que no es para una sesión abierta. Tampoco aquí se confía en la forma.
pub fn parse_remote_request(value: &Value) -> Option<RemoteRequest> {
    let (command, action) = (value.field("command").as_u64()?, value.record("action")?);
    let own = |key: &str| filled(action, key);
    let conversation = action.field("conversation");
    let action = match action.text("kind") {
        "open" => RemoteRequestAction::Open {
            project: own("project")?,
            profile: own("profile")?,
            model: own("model"),
            effort: own("effort"),
            fast: action.field("fast").as_bool(),
            mode: own("mode"),
            conversation: filled(conversation, "id").map(|id| RemoteConversation { id, title: conversation.text("title").into() }),
            text: action.text("text").into(),
        },
        "close" => RemoteRequestAction::Close { session: own("session")? },
        "favorite" => RemoteRequestAction::Favorite { project: own("project")?, favorite: action.field("favorite").as_bool()? },
        "conversations" => RemoteRequestAction::Conversations { project: own("project")?, profile: own("profile")? },
        "models" => RemoteRequestAction::Models { project: own("project")?, profile: own("profile")? },
        _ => return None,
    };
    Some(RemoteRequest { command, action })
}

/// «ahora», «3 min», «2 h», «ayer», «5 d»: corto, para listas.
pub fn time_ago(at: u64, now: u64) -> String {
    if at == 0 { return String::new(); }
    let round = |value: u64, unit: u64| (value + unit / 2) / unit;
    let seconds = round(now.saturating_sub(at), 1000);
    let minutes = round(seconds, 60);
    let hours = round(minutes, 60);
    let days = round(hours, 24);
    if seconds < 45 { "ahora".into() }
    else if minutes < 60 { format!("{minutes} min") }
    else if hours < 24 { format!("{hours} h") }
    else if days == 1 { "ayer".into() }
    else { format!("{days} d") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{ChangeStats, Decision, DiffKind, DiffLine, TextItem, ToolItem, TurnItem, UserItem};
    use crate::json::record;
    use serde_json::json;

    fn permission(id: &str, name: &str, input: Value) -> PermissionItem {
        PermissionItem { id: id.into(), tool_name: name.into(), tool_use_id: None, input: record(&input).cloned().unwrap(), description: String::new(), suggestions: Vec::new(),
            state: Decision::Pending, patch: None, request: None }
    }
    fn tool(id: &str, name: &str, input: Value, status: ToolStatus) -> ToolItem {
        ToolItem { id: id.into(), name: name.into(), input: record(&input).cloned().unwrap(), status, output: None, patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None }
    }
    fn user(id: &str, text: &str, images: usize) -> ChatItem {
        ChatItem::User(UserItem { id: id.into(), text: text.into(), images, previews: Vec::new(), provider_turn_id: None, from_queue: None, at: None })
    }
    fn text_item(id: &str, text: &str, done: bool) -> TextItem { TextItem { id: id.into(), message_id: "m".into(), text: text.into(), done } }
    fn turn(id: &str, duration_ms: u64, ended_at: Option<u64>) -> ChatItem { ChatItem::Turn(TurnItem { id: id.into(), duration_ms, diff: None, started_at: None, ended_at, usage: None }) }
    fn state(items: Vec<ChatItem>, pending_turns: usize) -> ChatState { ChatState { items, pending_turns, process: ProcessState::Ready, ..ChatState::new(None, None, None, None) } }
    fn task(title: &str, status: TaskState) -> ChatTask {
        ChatTask { id: title.into(), title: title.into(), status, owner: "x".into(), member_id: None, source_id: None, report: None, started_at: None, completed_at: None, approximate: None }
    }
    fn detail(state: &ChatState, tasks: &[ChatTask]) -> RemoteDetail {
        remote_detail(DetailInput { id: "s", state, cwd: "/p", tasks, queues: true, queued: 2, dormant: false, locked: None })
    }

    #[test]
    fn a_session_that_waits_for_a_person_goes_before_one_that_works() {
        let card = |decision| ChatItem::Permission(PermissionItem { state: decision, ..permission("p", "Bash", json!({ "command": "ls" })) });
        assert_eq!(remote_status(&state(vec![card(Decision::Pending)], 1)), RemoteStatus::Needs);
        assert_eq!(remote_status(&state(vec![], 1)), RemoteStatus::Working);
        assert_eq!(remote_status(&state(vec![], 0)), RemoteStatus::Idle);
        for process in [ProcessState::Exited, ProcessState::Failed] {
            assert_eq!(remote_status(&ChatState { process, ..state(vec![], 0) }), RemoteStatus::Exited);
        }
        assert_eq!(remote_status(&state(vec![card(Decision::Allowed)], 0)), RemoteStatus::Idle, "un permiso ya respondido no la deja esperando");
    }

    #[test]
    fn what_a_session_waits_for_tells_permissions_questions_and_plans_apart() {
        let questions = json!({ "questions": [{ "question": "¿Dónde guardo el carrito?", "options": [{ "label": "A" }] }, { "question": "¿Correo?", "options": [] }] });
        let need = |item: PermissionItem| remote_need(Some(&item), "/p").unwrap();
        assert_eq!(need(permission("q", "AskUserQuestion", questions)), RemoteNeed { kind: NeedKind::Question, item: "q".into(), label: "¿Dónde guardo el carrito? (+1)".into() });
        assert_eq!(need(permission("q", "AskUserQuestion", json!({}))).label, "Te hace una pregunta");
        assert_eq!(need(permission("x", "ExitPlanMode", json!({ "plan": "..." }))).kind, NeedKind::Plan);
        let bash = need(permission("b", "Bash", json!({ "command": "cargo test" })));
        assert_eq!((bash.kind, bash.label.as_str()), (NeedKind::Permission, "Ejecutando cargo test"));
        assert_eq!(remote_need(None, "/p"), None);
    }

    #[test]
    fn the_phone_gets_the_whole_command_its_folder_and_the_assistants_own_always_allow() {
        let long = format!("cargo test --lib remote::pairing && echo {}", "x".repeat(300));
        let mut item = permission("b", "Bash", json!({ "command": long, "description": "Pruebas" }));
        item.suggestions = vec![json!({ "label": "Permitir cargo test en este proyecto" })];
        let Some(RemotePending::Permission { command, cwd, remember, description, detail, .. }) = remote_pending(Some(&item), "D:/trex") else { panic!("es un permiso") };
        assert_eq!((command, cwd.as_str(), description.as_str(), detail), (Some(long), "D:/trex", "Pruebas", None));
        assert_eq!(remember.as_deref(), Some("Permitir cargo test en este proyecto"));
        assert_eq!(remember_label(&[]), None);
        assert_eq!(remember_label(&[json!({ "type": "setMode", "mode": "acceptEdits" })]).as_deref(), Some("Aceptar ediciones en esta sesión"));
        assert_eq!(remember_label(&[json!({ "type": "addRules" })]).as_deref(), Some("Permitir siempre"));
        let question = permission("q", "AskUserQuestion", json!({ "questions": [{ "question": "¿Sí?", "options": [{ "label": "Sí (Recommended)", "description": "d" }, { "label": "No" }] }] }));
        let Some(RemotePending::Question { questions, .. }) = remote_pending(Some(&question), "/p") else { panic!("es una pregunta") };
        assert_eq!(questions[0].options[0], RemoteOption { label: "Sí (Recommended)".into(), title: "Sí".into(), description: "d".into(), recommended: true });
    }

    #[test]
    fn a_permission_that_is_not_a_command_says_what_it_asks_for() {
        let detail = |name: &str, input: Value| match remote_pending(Some(&permission("p", name, input)), "/p") { Some(RemotePending::Permission { detail, .. }) => detail.unwrap(), _ => panic!("es un permiso") };
        assert_eq!(detail("Permissions", json!({ "permissions": { "network": { "enabled": true }, "fileSystem": { "read": ["/a"], "write": ["/b", "/c"] } } })), "Acceso a la red\nEscribir en /b\nEscribir en /c\nLeer /a");
        assert_eq!(detail("Permissions", json!({ "permissions": { "network": null, "fileSystem": { "read": null } } })), "Permisos adicionales");
        assert_eq!(detail("Read", json!({ "file_path": "/p/src/a.rs" })), "src/a.rs");
        assert_eq!(detail("WebSearch", json!({ "z": 3.0, "a": [], "b": { "c": 0.5 } })), "{\n  \"z\": 3,\n  \"a\": [],\n  \"b\": {\n    \"c\": 0.5\n  }\n}");
        assert_eq!(detail("WebSearch", json!({})), "");
        let Some(RemotePending::Permission { command, detail, .. }) = remote_pending(Some(&permission("p", "Bash", json!({ "command": ["git", "log", 5] }))), "/p") else { panic!("es un permiso") };
        assert_eq!((command.as_deref(), detail), (Some("git log 5"), None));
    }

    #[test]
    fn the_thread_omits_thinking_and_task_lists_and_counts_the_changes_of_each_tool() {
        let edit = ToolItem { change_stats: Some(ChangeStats { added: 4, removed: 1 }), ..tool("e", "Edit", json!({ "file_path": "/p/src/a.ts" }), ToolStatus::Done) };
        let patched = ToolItem { patch: Some(vec![DiffLine::new(DiffKind::Add, "a"), DiffLine::new(DiffKind::Ctx, "b")]), ..tool("f", "Edit", json!({ "file_path": "/p/b.ts" }), ToolStatus::Running) };
        let detail = detail(&state(vec![
            user("u", "hola", 1),
            ChatItem::Thinking(text_item("th", "secreto", true)),
            ChatItem::Text(text_item("t", "  ", true)),
            ChatItem::Tool(tool("todo", "TodoWrite", json!({ "todos": [] }), ToolStatus::Done)),
            ChatItem::Tool(edit),
            ChatItem::Tool(patched),
            turn("turn", 1200, None),
        ], 0), &[]);
        assert_eq!((detail.items.len(), detail.hidden), (4, 0), "lo que no se enseña tampoco cuenta como oculto");
        assert_eq!(detail.items[1], RemoteItem::Tool { id: "e".into(), verb: "Editó".into(), target: "src/a.ts".into(), status: ToolStatus::Done, added: 4, removed: 1 });
        assert_eq!(detail.items[2], RemoteItem::Tool { id: "f".into(), verb: "Editando".into(), target: "b.ts".into(), status: ToolStatus::Running, added: 1, removed: 0 });
    }

    #[test]
    fn the_detail_sends_only_the_end_of_the_thread_and_says_how_much_is_left() {
        let many = (0..DETAIL_ITEMS + 15).map(|index| user(&format!("u{index}"), &index.to_string(), 0)).collect();
        let detail = detail(&state(many, 0), &[task("Leer", TaskState::Completed), task("Probar", TaskState::InProgress)]);
        assert_eq!((detail.items.len(), detail.hidden, detail.queues), (DETAIL_ITEMS, 15, true));
        assert_eq!(detail.items.last(), Some(&RemoteItem::User { id: "u74".into(), text: "74".into(), images: 0, files: vec![] }));
        assert_eq!(detail.tasks, RemoteTasks { done: 1, total: 2, current: Some("Probar".into()) });
    }

    #[test]
    fn the_activity_is_the_running_tool_of_the_current_turn() {
        let running = |id: &str, name: &str, input: Value| ChatItem::Tool(tool(id, name, input, ToolStatus::Running));
        let read = ChatItem::Tool(tool("r", "Read", json!({ "file_path": "/p/a.rs" }), ToolStatus::Done));
        assert_eq!(current_activity(&[read, running("b", "Bash", json!({ "command": "npm test" }))], "/p").as_deref(), Some("Ejecutando npm test"));
        assert_eq!(current_activity(&[running("b", "Bash", json!({ "command": "npm test" })), user("u", "x", 0)], "/p"), None);
        assert_eq!(current_activity(&[running("t", "TodoWrite", json!({ "todos": [] }))], "/p"), None);
    }

    #[test]
    fn the_last_change_is_the_newest_time_known() {
        let at = |at| ChatItem::Tool(ToolItem { at, ..tool("b", "Bash", json!({}), ToolStatus::Done) });
        assert_eq!(last_activity_at(&state(vec![turn("a", 1, Some(5)), at(Some(9)), turn("b", 1, None), at(Some(0))], 0), 1), 9);
        assert_eq!(last_activity_at(&ChatState { turn_started_at: Some(3), ..state(vec![at(None)], 1) }, 1), 3);
        assert_eq!(last_activity_at(&state(vec![], 0), 1), 1);
    }

    #[test]
    fn only_known_orders_with_the_expected_shape_are_accepted() {
        let action = |value: Value| parse_remote_command(&value).map(|command| command.action);
        assert_eq!(parse_remote_command(&json!({ "command": 3, "device": "d", "session": "s", "action": { "kind": "send", "text": "hola" } })),
            Some(RemoteCommand { command: 3, session: "s".into(), action: RemoteAction::Send { text: "hola".into(), files: vec![] } }));
        assert_eq!(action(json!({ "command": 3, "session": "s", "action": { "kind": "send", "text": "  " } })), None);
        assert_eq!(action(json!({ "command": "3", "session": "s", "action": { "kind": "interrupt" } })), None);
        assert_eq!(action(json!({ "command": 3, "session": "s", "action": { "kind": "interrupt" } })), Some(RemoteAction::Interrupt));
        assert_eq!(action(json!({ "command": 3, "session": "s", "action": { "kind": "shell" } })), None);
        let choices = json!([{ "question": "q", "selected": ["A", 2], "other": 5 }]);
        assert_eq!(action(json!({ "command": 1, "session": "s", "action": { "kind": "answer", "item": "p", "allowed": "yes", "choices": choices } })), Some(RemoteAction::Answer {
            item: "p".into(), allowed: false, remember: false, choices: Some(vec![QuestionChoice { question: "q".into(), selected: vec!["A".into()], other: String::new() }]) }));
    }

    #[test]
    fn a_phone_message_can_be_only_files_and_the_thread_shows_their_names() {
        let send = |text: &str, files: Value| parse_remote_command(&json!({ "command": 2, "session": "s", "action": { "kind": "send", "text": text, "files": files } })).map(|command| command.action);
        let file = |path: &str, name: &str, image| RemoteFile { path: path.into(), name: name.into(), image };
        assert_eq!(send("", json!([{ "path": "C:/datos/attachments/1/foto.png", "name": "foto.png", "image": true }, { "path": 7 }, { "path": "C:/x/informe.pdf", "image": "sí" }])),
            Some(RemoteAction::Send { text: String::new(), files: vec![file("C:/datos/attachments/1/foto.png", "foto.png", true), file("C:/x/informe.pdf", "informe.pdf", false)] }));
        assert_eq!(send(" ", json!([])), None);
        let message = "Revisa esto\n\nArchivos adjuntos:\n[Archivo 1]: C:\\datos\\informe.pdf\n[Archivo 2]: /tmp/notas.md";
        assert_eq!(detail(&state(vec![user("u", message, 2)], 0), &[]).items,
            [RemoteItem::User { id: "u".into(), text: "Revisa esto".into(), images: 2, files: vec!["informe.pdf".into(), "notas.md".into()] }]);
    }

    #[test]
    fn relative_dates_are_short() {
        let now = 10 * 86_400_000;
        for (ago, expected) in [(10_000, "ahora"), (44_499, "ahora"), (44_500, "1 min"), (5 * 60_000, "5 min"), (3 * 3_600_000, "3 h"), (26 * 3_600_000, "ayer"), (5 * 86_400_000, "5 d")] {
            assert_eq!(time_ago(now - ago, now), expected, "{ago}");
        }
        assert_eq!((time_ago(now + 5_000, now).as_str(), time_ago(0, now).as_str()), ("ahora", ""));
    }

    #[test]
    fn requests_without_a_session_only_pass_with_their_shape() {
        let action = |action: Value| parse_remote_request(&json!({ "command": 7, "device": "d", "action": action })).map(|request| request.action);
        let open = |model: Option<&str>, effort: Option<&str>, fast, mode: Option<&str>, conversation, text: &str| Some(RemoteRequestAction::Open { project: "p".into(), profile: "c".into(),
            model: model.map(Into::into), effort: effort.map(Into::into), fast, mode: mode.map(Into::into), conversation, text: text.into() });
        assert_eq!(action(json!({ "kind": "open", "project": "p", "profile": "c", "model": "opus", "text": "hola", "conversation": null })), open(Some("opus"), None, None, None, None, "hola"));
        assert_eq!(action(json!({ "kind": "open", "project": "p", "profile": "c", "mode": "acceptEdits" })), open(None, None, None, Some("acceptEdits"), None, ""));
        assert_eq!(action(json!({ "kind": "open", "project": "p", "profile": "c", "effort": "high", "fast": true })), open(None, Some("high"), Some(true), None, None, ""));
        assert_eq!(action(json!({ "kind": "open", "project": "p", "profile": "c", "fast": "sí" })), open(None, None, None, None, None, ""));
        assert_eq!(action(json!({ "kind": "open", "project": "p", "profile": "c", "conversation": { "id": "abc", "title": 5 } })),
            open(None, None, None, None, Some(RemoteConversation { id: "abc".into(), title: String::new() }), ""));
        assert_eq!(action(json!({ "kind": "open", "project": "p" })), None);
        assert_eq!(parse_remote_request(&json!({ "command": "7", "action": { "kind": "close", "session": "s" } })), None);
        assert_eq!(action(json!({ "kind": "close", "session": "s" })), Some(RemoteRequestAction::Close { session: "s".into() }));
        assert_eq!(action(json!({ "kind": "favorite", "project": "p", "favorite": "sí" })), None);
        assert_eq!(action(json!({ "kind": "favorite", "project": "p", "favorite": false })), Some(RemoteRequestAction::Favorite { project: "p".into(), favorite: false }));
        assert_eq!(action(json!({ "kind": "models", "project": "p", "profile": "c" })), Some(RemoteRequestAction::Models { project: "p".into(), profile: "c".into() }));
        assert_eq!(action(json!({ "kind": "conversations", "project": "p" })), None);
        assert_eq!(action(json!({ "kind": "shell", "command": "rm -rf" })), None);
    }

    /// Los nombres y los `null` que leen `ios/Sources/TrexRemoteCore` y `src/remote`.
    #[test]
    fn the_json_is_the_one_the_phones_read() {
        let session = RemoteSession {
            id: "t-1".into(), title: "Menú".into(), project: RemoteProject { id: "p".into(), name: "web".into(), path: "/p".into(), order: 2 }, provider: Provider::Claude, agent: "Claude Code".into(),
            model: None, status: RemoteStatus::Needs, need: Some(RemoteNeed { kind: NeedKind::Permission, item: "b".into(), label: "Ejecutando ls".into() }), activity: None, updated_at: 5,
        };
        assert_eq!(serde_json::to_string(&session).unwrap(), concat!(r#"{"id":"t-1","title":"Menú","project":{"id":"p","name":"web","path":"/p","order":2},"provider":"claude","agent":"Claude Code","model":null,"#,
            r#""status":"needs","need":{"kind":"permission","item":"b","label":"Ejecutando ls"},"activity":null,"updatedAt":5}"#));
        let mut waiting = permission("b", "Bash", json!({ "command": "ls" }));
        waiting.description = "Mirar".into();
        let items = vec![user("u", "hola", 0), ChatItem::Text(text_item("t", "Voy", false)), ChatItem::Tool(tool("r", "Read", json!({ "file_path": "/p/a.rs" }), ToolStatus::Error)),
            ChatItem::notice("n", Tone::Warn, "Cuidado"), turn("f", 1200, None), ChatItem::Permission(waiting)];
        let detail = remote_detail(DetailInput { id: "t-1", state: &state(items, 1), cwd: "/p", tasks: &[], queues: true, queued: 0, dormant: false, locked: Some("Ocupado".into()) });
        assert_eq!(serde_json::to_string(&detail).unwrap(), concat!(r#"{"id":"t-1","items":[{"kind":"user","id":"u","text":"hola","images":0,"files":[]},{"kind":"text","id":"t","text":"Voy","final":false},"#,
            r#"{"kind":"tool","id":"r","verb":"Leyó","target":"a.rs","status":"error","added":0,"removed":0},{"kind":"notice","id":"n","tone":"warn","text":"Cuidado"},{"kind":"turn","id":"f","durationMs":1200}],"#,
            r#""hidden":0,"tasks":{"done":0,"total":0,"current":null},"pending":{"kind":"permission","item":"b","tool":"Bash","verb":"Ejecutando","target":"ls","command":"ls","cwd":"/p","description":"Mirar","#,
            r#""added":0,"removed":0,"remember":null,"detail":null},"running":true,"turnStartedAt":null,"queues":true,"queued":0,"dormant":false,"locked":"Ocupado"}"#));
        let question = remote_pending(Some(&permission("q", "AskUserQuestion", json!({ "title": "Antes", "questions": [{ "question": "¿Sí?", "multiSelect": true, "options": [{ "label": "A" }] }] }))), "/p");
        assert_eq!(serde_json::to_string(&question).unwrap(), concat!(r#"{"kind":"question","item":"q","title":"Antes","questions":[{"question":"¿Sí?","header":"","multiSelect":true,"other":true,"secret":false,"#,
            r#""options":[{"label":"A","title":"A","description":"","recommended":false}]}]}"#));
        assert_eq!(serde_json::to_string(&remote_pending(Some(&permission("x", "ExitPlanMode", json!({ "plan": "Uno" }))), "/p")).unwrap(), r#"{"kind":"plan","item":"x","plan":"Uno"}"#);
        let catalog = RemoteCatalog {
            projects: vec![CatalogProject { id: "p".into(), name: "web".into(), path: "/p".into(), favorite: true, order: 0 }],
            profiles: vec![CatalogProfile { id: "c".into(), name: "Claude".into(), provider: Provider::Claude, is_default: true,
                modes: vec![CatalogMode { value: "plan".into(), label: "Planificar".into(), description: "Lee".into() }], mode: None }],
        };
        assert_eq!(serde_json::to_string(&catalog).unwrap(), concat!(r#"{"projects":[{"id":"p","name":"web","path":"/p","favorite":true,"order":0}],"#,
            r#""profiles":[{"id":"c","name":"Claude","provider":"claude","isDefault":true,"modes":[{"value":"plan","label":"Planificar","description":"Lee"}],"mode":null}]}"#));
    }
}
