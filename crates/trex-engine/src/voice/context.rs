//! Lo que la voz puede saber de un chat. De `src/voiceContext.ts`.
//!
//! Se decide en el servidor, donde está el chat: nunca salen el razonamiento, lo que contestan las herramientas, los permisos
//! ni las rutas, y el texto va recortado y sin secretos.
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::brain::{match_project, Target};
use super::{excerpt, Desk, Project, Refs, Session, World};
use crate::chat::describe::{describe_tool, ToolIcon};
use crate::chat::references::{base_name, split_attached_files};
use crate::chat::tasks::{ChatTask, TaskState};
use crate::chat::{ChatCompletion, ChatItem, ChatState, CompletionStatus, ProcessState, ToolStatus};
use crate::handoff::sanitize_handoff_text;
use crate::requests::{change_turn, ProjectRequest, ProjectRequestKind, ProjectRequestStatus};
use crate::session::Provider;
use crate::text::{byte_at, head, len16, trim};

/// Lo último del hilo que se mira.
const TURN_ITEMS: usize = 80;
/// Los chats de un proyecto que se cuentan con detalle.
const PROJECT_CHATS: usize = 6;
const PAGE: usize = 4_000;
/// Los mensajes de la persona que hacen falta para reconocer un encargo.
const MOST_SAID: usize = 24;

// --- Cómo va un encargo --------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Said { pub id: String, pub text: String, #[serde(default)] pub from_queue: bool }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamWorker { pub agent: Provider, pub role: String }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamView { pub phase: String, pub master: Provider, pub workers: Vec<TeamWorker> }

/// Lo justo de un chat para saber qué fue de un mensaje.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Ya puede recibir mensajes.
    pub ready: bool,
    pub process: ProcessState,
    /// Qué espera de la persona.
    pub pending: Option<String>,
    pub team: Option<TeamView>,
    /// Lo que se le escribió en esta sesión, lo último al final.
    pub said: Vec<Said>,
    pub active: Vec<String>,
    pub waiting: Vec<String>,
    pub last: Option<(CompletionStatus, Vec<String>)>,
}

impl Snapshot {
    pub fn of(state: &ChatState, ready: bool, pending: Option<String>, team: Option<TeamView>) -> Self {
        let mut said: Vec<Said> = state.items.iter().skip(state.history_count).rev().filter_map(ChatItem::as_user).take(MOST_SAID)
            .map(|item| Said { id: item.id.clone(), text: item.text.clone(), from_queue: item.from_queue == Some(true) }).collect();
        said.reverse();
        Self {
            ready, process: state.process, pending, team, said, active: state.active_message_ids.clone(), waiting: state.pending_message_ids.clone(),
            last: state.last_completion.as_ref().map(|ChatCompletion { status, message_ids, .. }| (*status, message_ids.clone())),
        }
    }
}

/// El equipo que guarda un chat (`GroupSession::saved`); nada si es otra cosa.
pub fn team(field: &str, saved: &Value) -> Option<TeamView> {
    if field != "agentTeam" { return None; }
    let agent = |member: &Value| serde_json::from_value(member["agent"]["provider"].clone()).ok();
    Some(TeamView {
        phase: saved["phase"].as_str()?.into(),
        master: agent(&saved["master"])?,
        workers: saved["workers"].as_array()?.iter().filter_map(|worker| Some(TeamWorker { agent: agent(worker)?, role: worker["role"].as_str()?.into() })).collect(),
    })
}

// --- Qué pasa en un chat ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskLine { pub title: String, pub status: TaskState, pub owner: String }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolLine { pub action: String, pub file: Option<String>, pub status: ToolStatus }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delegated { pub title: String, pub instruction: String, pub status: ProjectRequestStatus, pub report: Option<String>, pub deliveries: Vec<String> }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Detail {
    pub instruction: Option<String>,
    pub outcome: Option<CompletionStatus>,
    pub agent_report: Option<String>,
    pub partial_report: Option<String>,
    pub tasks: Vec<TaskLine>,
    pub tasks_completed: usize,
    pub tasks_total: usize,
    pub tools: Vec<ToolLine>,
    pub observed_files_last_completed_turn: Vec<String>,
    pub deliveries: Vec<String>,
    pub delegated: Vec<Delegated>,
}

fn file_labels<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for label in paths.into_iter().map(|path| excerpt(base_name(path), 100)).filter(|label| !label.is_empty()) {
        if labels.len() < 8 && !labels.contains(&label) { labels.push(label); }
    }
    labels
}

/// `observed`: lo que Git vio cambiar en la última respuesta. `requests`: lo que este chat pidió a otros proyectos.
pub fn detail(state: &ChatState, cwd: &str, tasks: &[ChatTask], observed: &[String], requests: &[ProjectRequest]) -> Detail {
    // Las pruebas y las compilaciones de siempre se reconocen sin contarle la orden al modelo.
    static CHECKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:(?:npm|pnpm|yarn)\s+(?:run\s+)?test\b|cargo\s+(?:\+\S+\s+)?test\b|(?:node|bun)\s+--test\b|pytest\b|(?:go|dotnet)\s+test\b)").expect("expresión fija"));
    static BUILD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:(?:npm|pnpm|yarn)\s+(?:run\s+)?build\b|cargo\s+(?:\+\S+\s+)?build\b|(?:go|dotnet)\s+build\b)").expect("expresión fija"));
    let items = &state.items;
    let running = state.pending_turns > 0;
    let from = if running { state.turn_item_start.unwrap_or(items.len()).min(items.len()) } else { items.len() };
    // Con la respuesta en curso, el mensaje que la pidió es el último de antes.
    let asked = items[..from].iter().rposition(|item| item.as_user().is_some());
    let instruction = asked.and_then(|at| items[at].as_user())
        .map(|item| excerpt(&change_turn(&item.text).map_or_else(|| split_attached_files(&item.text).0, |change| change.task), 700)).filter(|text| !text.is_empty());
    let turn = &items[asked.map_or(0, |at| at + 1).max(items.len().saturating_sub(TURN_ITEMS))..];
    let newest = |done: bool| turn.iter().rev().find_map(|item| if let ChatItem::Text(text) = item { (text.done == done && !trim(&text.text).is_empty()).then_some(text) } else { None });
    let result = newest(true);
    let tools: Vec<ToolLine> = turn.iter().filter_map(ChatItem::as_tool).filter_map(|tool| {
        let told = describe_tool(&tool.name, &tool.input, cwd, tool.status == ToolStatus::Running);
        if matches!(told.icon, ToolIcon::Todo | ToolIcon::Question | ToolIcon::Plan) { return None; }
        let run = told.icon == ToolIcon::Run;
        let action = if run && CHECKS.is_match(trim(&told.target)) { "Pruebas".into() } else if run && BUILD.is_match(trim(&told.target)) { "Compilación".into() } else { excerpt(&told.verb, 60) };
        let file = matches!(told.icon, ToolIcon::Read | ToolIcon::Edit).then(|| file_labels([&*told.target]).join(", ")).filter(|file| !file.is_empty());
        Some(ToolLine { action, file, status: tool.status })
    }).collect();
    let last = |running: bool, most: usize| { let some: Vec<&ToolLine> = tools.iter().filter(|tool| (tool.status == ToolStatus::Running) == running).collect(); some[some.len().saturating_sub(most)..].iter().map(|tool| (*tool).clone()).collect::<Vec<_>>() };
    let (done, open): (Vec<&ChatTask>, Vec<&ChatTask>) = tasks.iter().partition(|task| task.status == TaskState::Completed);
    let line = |task: &&ChatTask| TaskLine { title: excerpt(&task.title, 120), status: task.status, owner: excerpt(&task.owner, 65) };
    let mut changes: Vec<&ProjectRequest> = requests.iter().filter(|request| request.kind == ProjectRequestKind::Change).collect();
    changes.sort_by_key(|request| std::cmp::Reverse(request.updated_at));
    let delivered = result.map(|result| crate::chats::delivered(&result.text, cwd)).unwrap_or_default();
    Detail {
        instruction,
        outcome: if running { None } else { state.last_completion.as_ref().map(|last| last.status) },
        agent_report: result.map(|result| excerpt(&result.text, 1_000)),
        partial_report: if running { newest(false).map(|partial| excerpt(&partial.text, 400)) } else { None },
        tasks: open.iter().take(8).chain(&done[done.len().saturating_sub(4)..]).map(line).collect(),
        tasks_completed: done.len(),
        tasks_total: tasks.len(),
        tools: [last(true, 3), last(false, 4)].concat(),
        observed_files_last_completed_turn: file_labels(observed.iter().map(String::as_str)),
        deliveries: file_labels(delivered.iter().filter_map(|file| file["path"].as_str())),
        delegated: changes.into_iter().take(3).map(|request| Delegated {
            title: excerpt(request.chat_title.as_deref().filter(|title| !title.is_empty()).unwrap_or(&request.to_name), 100),
            instruction: excerpt(&request.question, 200),
            status: request.status,
            report: request.report.as_deref().filter(|report| !report.is_empty()).map(|report| excerpt(report, 350)),
            deliveries: file_labels(request.report_file.as_deref()),
        }).collect(),
    }
}

// --- Leer un chat por partes -------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View { Report, History }

/// Un trozo del informe o de la conversación, de lo más nuevo a lo más antiguo. `cursor` es lo que ya se leyó.
pub fn page(items: &[ChatItem], view: View, cursor: usize) -> Value {
    let (mut offset, mut text) = (cursor, String::new());
    for item in items.iter().rev() {
        let visible = match item {
            ChatItem::Text(item) if item.done && !trim(&item.text).is_empty() => {
                let said = sanitize_handoff_text(&item.text);
                if view == View::History { format!("Agente · {said}\n\n") } else { said }
            }
            ChatItem::User(item) if view == View::History => format!("Persona · {}\n\n", sanitize_handoff_text(&split_attached_files(&item.text).0)),
            _ => continue,
        };
        let length = len16(&visible);
        if offset >= length { offset -= length; } else {
            text.push_str(head(&visible[byte_at(&visible, offset)..], PAGE + 1 - len16(&text)));
            offset = 0;
        }
        if view == View::Report || len16(&text) > PAGE { break; }
    }
    if text.is_empty() { return json!({ "error": "No hay más texto disponible en el chat." }); }
    let shown = head(&text, PAGE);
    json!({ "datos": shown, "cursor": (shown.len() < text.len()).then(|| cursor + len16(shown)) })
}

// --- Consultar un chat o un proyecto -------------------------------------------------------------

/// De qué se está hablando.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Focus { Chat(String), Project(String) }

/// A qué se refiere la pregunta: lo que se nombró, lo último de lo que se habló o lo que se está mirando.
pub fn aim(target: &Target, world: &World, refs: &Refs, before: Option<&Focus>) -> Result<Focus, String> {
    if let Some(session) = &target.session { return refs.id(session).map(|id| Focus::Chat(id.into())).ok_or_else(|| "No encontré ese chat.".into()); }
    if let Some(project) = &target.project { return match_project(project, &world.projects).map(|project| Focus::Project(project.id.clone())).ok_or_else(|| "No encontré ese proyecto.".into()); }
    if let Some(focus) = before { return Ok(focus.clone()); }
    world.chat_in_sight().map(|id| Focus::Chat(id.into())).or_else(|| world.project.clone().map(Focus::Project)).ok_or_else(|| "Indícame qué chat o proyecto quieres consultar.".into())
}

/// Los chats a los que se refiere, empezando por los que esperan algo.
fn aimed<'a>(focus: &Focus, world: &'a World) -> Result<Vec<&'a Session>, String> {
    match focus {
        Focus::Chat(id) => world.session(id).map(|chat| vec![chat]).ok_or_else(|| "Ese chat ya no está abierto. Indícame cuál quieres consultar.".into()),
        Focus::Project(id) => {
            if !world.projects.iter().any(|project| project.id == *id) { return Err("Ese proyecto ya no está disponible.".into()); }
            let mut chats: Vec<&Session> = world.sessions.iter().filter(|session| session.project.id == *id).collect();
            chats.sort_by_key(|session| (session.status, std::cmp::Reverse(session.updated_at)));
            Ok(chats)
        }
    }
}

/// Mira el chat o el proyecto elegidos, de nuevo en cada pregunta.
pub async fn inspect(target: &Target, world: &World, refs: &Refs, before: Option<&Focus>, desk: &impl Desk) -> Result<(Focus, Value), String> {
    let focus = aim(target, world, refs, before)?;
    let chats = aimed(&focus, world)?;
    let ids: Vec<String> = chats.iter().take(PROJECT_CHATS).map(|chat| chat.id.clone()).collect();
    let details = desk.details(&ids).await;
    let told = inspected(&focus, world, &chats, &details);
    Ok((focus, told))
}

/// Lo que se le cuenta al modelo.
fn inspected(focus: &Focus, world: &World, chats: &[&Session], details: &HashMap<String, Detail>) -> Value {
    let told: Vec<Value> = chats.iter().take(PROJECT_CHATS).map(|session| json!({
        "project": excerpt(&session.project.name, 100),
        "title": excerpt(&session.title, 100),
        "provider": session.provider,
        "agent": excerpt(&session.agent, 100),
        "status": session.status,
        // Lo que se pide permiso para hacer solo se ve en pantalla.
        "need": session.need.as_ref().map(|need| json!({ "kind": need.kind, "label": (need.kind != "permission").then(|| excerpt(&need.label, 150)) })),
        "updatedAt": Some(session.updated_at).filter(|at| *at > 0),
        "detail": details.get(&session.id),
    })).collect();
    match focus {
        Focus::Chat(_) => json!({ "scope": "chat", "chats": told }),
        Focus::Project(id) => json!({ "scope": "project", "project": world.projects.iter().find(|project| project.id == *id).map(|project| excerpt(&project.name, 100)), "openChats": chats.len(), "chats": told }),
    }
}

// --- Buscar en chats anteriores ------------------------------------------------------------------

/// Un mensaje encontrado. Con los nombres de `FindText`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Match { pub location: MatchedIn, pub role: String, pub snippet: String }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchedIn { pub project_id: String, #[serde(default)] pub title: String }

/// Qué proyecto y qué texto; nada si no se dijo bien.
pub fn sought<'a>(input: &Value, projects: &'a [Project]) -> Option<(&'a Project, String)> {
    let query = trim(input["query"].as_str()?);
    let mut named = projects.iter().filter(|project| input["project"].as_str() == Some(&project.name));
    let project = named.next().filter(|_| named.next().is_none())?;
    (2..=100).contains(&len16(query)).then(|| (project, query.to_string()))
}

/// Como mucho seis fragmentos distintos, solo de ese proyecto y de lo que se dijo.
pub fn matches(project: &str, found: &[Match]) -> Value {
    let mut told: Vec<Value> = Vec::new();
    for one in found.iter().filter(|one| one.location.project_id == project && ["user", "text", "assistant"].contains(&&*one.role)) {
        let snippet = excerpt(&one.snippet, 240);
        if snippet.is_empty() || told.iter().any(|known| known["fragmento"] == snippet) { continue; }
        told.push(json!({ "chat": excerpt(&one.location.title, 100), "autor": if one.role == "user" { "persona" } else { "agente" }, "fragmento": snippet }));
        if told.len() == 6 { break; }
    }
    json!({ "coincidencias": told })
}
