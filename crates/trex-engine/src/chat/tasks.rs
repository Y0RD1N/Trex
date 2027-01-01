//! La lista de tareas del chat. De `src/chatTasks.ts` y `src/taskTools.ts`.
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::content::{todo_items, TodoStatus};
use super::state::{ChatItem, Decision, ToolItem, ToolStatus};
use crate::json::{record, stringify, Fields, Json};
use crate::session::Provider;
use crate::text::{head, one_line, trim};

// --- La herramienta de Trex -----------------------------------------------------

/// Publica la lista del chat sin depender de las herramientas de planificación de cada asistente.
pub const TASK_TOOL: &str = "trex_update_tasks";
pub const MCP_TASK_TOOL: &str = "mcp__trex_inbox__trex_update_tasks";

pub fn task_tool() -> Value {
    json!({
        "name": TASK_TOOL,
        "description": "Publish or replace this chat's visible task list, in ordinary chats or planning mode. Mark the current step in_progress, verified work completed and unfinished work pending. At most one step can be in progress. plan:[] clears the list. This only tracks tasks: it never executes work, edits workspace files or changes permissions. Maximum 64 steps and 32 KiB of JSON arguments.",
        "inputSchema": { "type": "object", "properties": { "plan": { "type": "array", "maxItems": 64, "items": {
            "type": "object", "properties": { "step": { "type": "string", "minLength": 1, "maxLength": 2000 }, "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] } },
            "required": ["step", "status"], "additionalProperties": false,
        } } }, "required": ["plan"], "additionalProperties": false },
        "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
    })
}

/// Los argumentos de la herramienta, tal como llegaron, si son una lista válida entera (`{ plan: [{ step, status }] }`).
pub fn parse_task_plan(value: &Value) -> Option<&Json> { record(value).filter(|input| valid_plan(input)) }

fn valid_plan(input: &Json) -> bool {
    let Some(plan) = input.field("plan").as_array() else { return false };
    let valid_step = |step: &Value| {
        let text = step.text("step");
        step.as_object().is_some_and(|step| step.keys().all(|key| key == "step" || key == "status"))
            && !trim(text).is_empty() && text.chars().count() <= 2000 && matches!(step.text("status"), "pending" | "in_progress" | "completed")
    };
    input.len() == 1 && plan.len() <= 64 && plan.iter().all(valid_step)
        && plan.iter().filter(|step| step.text("status") == "in_progress").count() <= 1
        && stringify(input).len() <= 32 * 1024
}

/// Una lista aceptada por nuestro propio servidor, con la forma de `TodoWrite` que usa el resto del chat.
pub fn task_tool_input(name: &str, input: &Json) -> Option<Json> {
    if name != MCP_TASK_TOOL || !valid_plan(input) { return None; }
    let todos: Vec<Value> = input.list("plan").iter().map(|step| json!({ "content": step.text("step"), "status": step.text("status") })).collect();
    Some(Json::from_iter([("todos".to_string(), Value::Array(todos))]))
}

/// Seguir las tareas no depende de los permisos del chat ni de su modo de planificación.
pub fn task_instructions(provider: Provider) -> String {
    // Trex CLI ya pide la lista de tareas con update_plan y no marcar lo no verificado (su prompt de sistema).
    if provider == Provider::Trex {
        return "Skip task lists for simple questions or single actions and follow the user's tracking preferences; team workflows use their team-plan tools.".into();
    }
    let native = if provider == Provider::Claude { "TodoWrite or TaskCreate/TaskUpdate" } else { "update_plan" };
    format!("For multi-step work, in ordinary chats too, publish a short task list before starting with {MCP_TASK_TOOL} (plan:[{{step,status}}]; preferred over native {native}, available even without it) and keep it updated: in progress when you start a task, completed only after verifying its result, unfinished work pending. Skip lists for simple questions or single actions; follow the user's tracking preferences. Tracking needs no mode change, subagent or planning workflow; respect permissions and any team workflow (its team-plan tools for delegated work). If task tools are unavailable, say so; never claim a list was published.")
}

// --- Las tareas ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState { Pending, InProgress, Completed, Failed, Cancelled, Uncertain }

impl TaskState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pendiente",
            Self::InProgress => "En curso",
            Self::Completed => "Completada",
            Self::Failed => "Falló",
            Self::Cancelled => "Cancelada",
            Self::Uncertain => "Requiere revisión",
        }
    }
}

impl From<TodoStatus> for TaskState {
    fn from(status: TodoStatus) -> Self {
        match status { TodoStatus::Pending => Self::Pending, TodoStatus::InProgress => Self::InProgress, TodoStatus::Completed => Self::Completed }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTask {
    pub id: String,
    pub title: String,
    pub status: TaskState,
    pub owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// Cuándo empezó y terminó (ms desde epoch), si se sabe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
    /// El asistente la completó sin marcarla antes en curso: su inicio es la actualización anterior del plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approximate: Option<bool>,
}

/// Cuántas tareas se siguen y cuánto puede ocupar un título.
const MAX_TASKS: usize = 128;
const MAX_TITLE: usize = 4000;

#[derive(Debug, Clone, Copy, Default)]
struct Timing { started_at: Option<u64>, completed_at: Option<u64>, approximate: Option<bool> }

impl Timing {
    /// Sigue el estado de una tarea entre actualizaciones del plan para saber cuándo se trabajó en ella.
    fn track(mut self, status: TaskState, at: Option<u64>, previous_at: Option<u64>) -> Self {
        let Some(at) = at else { return self };
        match status {
            TaskState::InProgress => {
                if self.started_at.is_none() || self.completed_at.is_some() { (self.started_at, self.approximate) = (Some(at), Some(false)); }
                self.completed_at = None;
            }
            TaskState::Completed if self.completed_at.is_none() => {
                if self.started_at.is_none() { (self.started_at, self.approximate) = (previous_at.or(Some(at)), Some(true)); }
                self.completed_at = Some(at);
            }
            TaskState::Pending => {
                self.completed_at = None;
                if self.approximate == Some(true) { self.started_at = None; }
            }
            _ => {}
        }
        self
    }

    fn apply(self, task: &mut ChatTask) { (task.started_at, task.completed_at, task.approximate) = (self.started_at, self.completed_at, self.approximate); }
}

/// Solo un resultado aceptado cambia el plan visible: una actualización fallida o a medias no termina ninguna tarea.
pub fn chat_tasks(items: &[ChatItem], owner: &str) -> Vec<ChatTask> { tasks_of(items.iter(), owner) }

/// Lo mismo con una parte del hilo, como lo de uno solo de los agentes de un grupo.
pub fn tasks_of<'a>(items: impl Iterator<Item = &'a ChatItem>, owner: &str) -> Vec<ChatTask> {
    let mut tasks: Vec<ChatTask> = Vec::new();
    let (mut timings, mut previous_at) = (HashMap::<String, Timing>::new(), None);
    let new = |id: String, title: &str, status, source: &ToolItem| ChatTask { id, title: title.to_string(), status, owner: owner.to_string(), member_id: None,
        source_id: Some(source.id.clone()), report: None, started_at: None, completed_at: None, approximate: None };
    for item in items.filter_map(ChatItem::as_tool).filter(|item| item.status == ToolStatus::Done) {
        let input = &item.input;
        match item.name.as_str() {
            // Trae la lista entera cada vez: sus tareas se siguen por el título. Una lista vacía borra el plan; una mal formada, no.
            "TodoWrite" => {
                let valid = input.field("todos").as_array().is_some_and(|todos| todos.iter().all(|todo| todo.field("content").is_string()));
                if !valid { continue; }
                tasks = todo_items(input).into_iter().take(MAX_TASKS).enumerate().map(|(index, todo)| {
                    let mut task = new(format!("{}:{index}", item.id), &todo.content, todo.status.into(), item);
                    let timing = timings.entry(format!("todo:{}", one_line(&todo.content).to_lowercase())).or_default();
                    *timing = timing.track(task.status, item.at, previous_at);
                    timing.apply(&mut task);
                    task
                }).collect();
            }
            "TaskCreate" if input.field("subject").is_string() => {
                let id = format!("task:{}", native_task_id(item));
                if tasks.len() < MAX_TASKS && !tasks.iter().any(|task| task.id == id) {
                    timings.insert(id.clone(), Timing::default());
                    tasks.push(new(id, head(input.text("subject"), MAX_TITLE), TaskState::Pending, item));
                }
            }
            "TaskUpdate" if input.field("taskId").is_string() => {
                let id = format!("task:{}", input.text("taskId"));
                if input.text("status") == "deleted" { tasks.retain(|task| task.id != id); }
                if let Some(task) = tasks.iter_mut().find(|task| task.id == id) {
                    task.status = match input.text("status") {
                        "pending" => TaskState::Pending,
                        "in_progress" => TaskState::InProgress,
                        "completed" => TaskState::Completed,
                        _ => task.status,
                    };
                    if let Some(subject) = input.field("subject").as_str() { task.title = head(subject, MAX_TITLE).to_string(); }
                    let timing = timings.entry(id).or_default();
                    *timing = timing.track(task.status, item.at, previous_at);
                    timing.apply(task);
                }
            }
            _ => continue,
        }
        previous_at = item.at.or(previous_at);
    }
    tasks
}

/// El número que Claude Code dio a la tarea: en JSON o en su texto («Task #7 created»).
fn native_task_id(item: &ToolItem) -> String {
    static CREATED: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i-u:Task #([0-9]+) created)").expect("expresión fija"));
    let output = item.output.as_deref().unwrap_or("");
    let parsed = crate::json::parse(output).unwrap_or_default();
    let known = [parsed.field("task").field("id"), parsed.field("taskId"), parsed.field("id")].into_iter().find(|id| !id.is_null());
    match known {
        Some(Value::String(id)) => id.clone(),
        Some(id @ Value::Number(_)) => stringify(id),
        Some(_) => item.id.clone(),
        None => CREATED.captures(output).map_or_else(|| item.id.clone(), |parts| parts[1].to_string()),
    }
}

/// Las tareas de una sala: cada participante numera las suyas en su propia sesión, así que mandan las del último que publicó.
pub fn room_tasks(items: &[ChatItem], planner: &str, executor: &str) -> Vec<ChatTask> {
    let publishes = |item: &ChatItem| item.as_tool().is_some_and(|tool| tool.status == ToolStatus::Done && matches!(tool.name.as_str(), "TodoWrite" | "TaskCreate" | "TaskUpdate"));
    let (mut plans, mut executes, mut latest) = (Vec::new(), Vec::new(), None);
    for item in items {
        let plan = item.id().starts_with("planner::");
        if !plan && !item.id().starts_with("executor::") { continue; }
        // Pedir algo al planificador después de ejecutar empieza otro ciclo; las aclaraciones de un mismo plan siguen juntas.
        if plan && item.as_user().is_some() && executes.iter().any(|entry: &&ChatItem| entry.as_user().is_some() || publishes(entry)) {
            plans.clear();
            executes.clear();
            latest = None;
        }
        if plan { plans.push(item) } else { executes.push(item) }
        if publishes(item) { latest = Some(plan); }
    }
    match latest {
        Some(true) => tasks_of(plans.into_iter(), planner),
        Some(false) => tasks_of(executes.into_iter(), executor),
        None => Vec::new(),
    }
}

/// Las tareas de un equipo: primero los pasos del plan, con su encargo si ya se envió, y después los encargos sueltos.
/// `snapshot` y `members` son los del equipo tal como los da el backend.
pub fn team_tasks(snapshot: &Value, members: &[Value]) -> Vec<ChatTask> {
    let owner = |id: &str| members.iter().find(|member| member.text("id") == id).map_or("Subagente", |member| member.text("name")).to_string();
    let time = |value: &Value| value.as_f64().filter(|time| *time > 0.0).map(|time| if time < 1e12 { time * 1000.0 } else { time } as u64);
    let task = |id: &str, title: &str, member: &str, status| ChatTask { id: id.to_string(), title: title.to_string(), status, owner: owner(member), member_id: Some(member.to_string()),
        source_id: None, report: None, started_at: None, completed_at: None, approximate: None };
    let issued = |order: &Value| {
        let status = match order.text("status") {
            "queued" => TaskState::Pending,
            "running" | "claimed" => TaskState::InProgress,
            "completed" => TaskState::Completed,
            "failed" => TaskState::Failed,
            "cancelled" => TaskState::Cancelled,
            _ => TaskState::Uncertain,
        };
        ChatTask {
            report: order.field("report").as_str().map(str::to_string),
            started_at: time(order.field("createdAt")).filter(|_| status != TaskState::Pending),
            completed_at: time(order.field("updatedAt")).filter(|_| !matches!(status, TaskState::Pending | TaskState::InProgress)),
            ..task(order.text("key"), order.text("instruction"), order.text("memberId"), status)
        }
    };
    let (plan, orders) = (snapshot.list("plan"), snapshot.list("tasks"));
    let planned = plan.iter().map(|step| match orders.iter().find(|order| order.field("key") == step.field("taskKey")) {
        Some(order) => issued(order),
        None => task(step.text("taskKey"), step.text("task"), step.text("memberId"), TaskState::Pending),
    });
    let loose = orders.iter().filter(|order| !plan.iter().any(|step| step.field("taskKey") == order.field("key"))).map(issued);
    planned.chain(loose).collect()
}

// --- Agrupar la conversación ------------------------------------------------------

/// Quién hizo cada cosa cuando en un chat trabajan varios.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAttribution {
    pub provider: Provider,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default)]
    pub worker: bool,
    #[serde(default)]
    pub busy: bool,
}

/// Elementos seguidos (`start..end`) que se enseñan juntos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityGroup<'a> { pub start: usize, pub end: usize, pub author: Option<&'a ChatAttribution> }

/// Junta lo que hizo seguido cada subagente; los permisos pendientes quedan siempre a la vista.
pub fn activity_groups<'a>(items: &[ChatItem], labels: &'a HashMap<String, ChatAttribution>) -> Vec<ActivityGroup<'a>> {
    fn member(author: Option<&ChatAttribution>) -> Option<&str> { author?.member_id.as_deref().filter(|member| !member.is_empty()) }
    let mut groups: Vec<ActivityGroup> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let waiting = item.as_permission().is_some_and(|permission| permission.state == Decision::Pending);
        let author = labels.get(item.id()).filter(|label| label.worker && !waiting);
        match groups.last_mut() {
            Some(last) if member(author).is_some() && member(last.author) == member(author) => last.end = index + 1,
            _ => groups.push(ActivityGroup { start: index, end: index + 1, author }),
        }
    }
    groups
}

/// Un comando que terminó bien y no tiene nada que enseñar.
fn foldable(item: &ChatItem) -> bool {
    item.as_tool().is_some_and(|tool| tool.name == "Bash" && tool.status == ToolStatus::Done && tool.patch.as_ref().is_none_or(Vec::is_empty)
        && tool.change_stats.is_none() && tool.artifacts.as_ref().is_none_or(Vec::is_empty) && tool.a11y_events.as_ref().is_none_or(Vec::is_empty))
}

/// Además pliega los comandos seguidos en una sola fila. Los fallos, las ediciones y lo que se busca (`target`) siguen sueltos,
/// y nunca se mezcla lo de dos agentes.
pub fn chat_display_groups<'a>(items: &[ChatItem], labels: &'a HashMap<String, ChatAttribution>, target: Option<&str>) -> Vec<ActivityGroup<'a>> {
    let mut groups: Vec<ActivityGroup> = Vec::new();
    let mut commands = false;
    for group in activity_groups(items, labels) {
        let item = &items[group.start];
        let fold = group.author.is_none() && !labels.contains_key(item.id()) && Some(item.id()) != target && foldable(item);
        match groups.last_mut() {
            Some(last) if commands && fold => last.end = group.end,
            _ => groups.push(group),
        }
        commands = fold;
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::state::{ChangeStats, DiffKind, DiffLine};

    /// Un elemento del chat a partir de lo mínimo que hace falta decir de él.
    fn item(value: Value) -> ChatItem {
        let mut full = match value.text("kind") {
            "user" => json!({ "text": "", "images": 0, "previews": [] }),
            "text" => json!({ "messageId": "m", "text": "", "final": true }),
            "permission" => json!({ "toolName": "Bash", "input": {}, "description": "", "suggestions": [], "state": "pending" }),
            _ => json!({ "kind": "tool", "name": "Bash", "input": {}, "status": "done" }),
        };
        for (key, field) in value.as_object().unwrap() { full[key] = field.clone(); }
        serde_json::from_value(full).unwrap()
    }
    fn tool(id: &str, name: &str, status: &str, input: Value) -> ChatItem { item(json!({ "id": id, "name": name, "status": status, "input": input })) }
    fn at(item: ChatItem, at: u64) -> ChatItem { if let ChatItem::Tool(tool) = item { ChatItem::Tool(ToolItem { at: Some(at), ..tool }) } else { item } }
    fn todo(id: &str, status: &str, todos: Value) -> ChatItem { tool(id, "TodoWrite", status, json!({ "todos": todos })) }
    fn states(tasks: &[ChatTask]) -> Vec<TaskState> { tasks.iter().map(|task| task.status).collect() }
    fn times(task: &ChatTask) -> (Option<u64>, Option<u64>, Option<bool>) { (task.started_at, task.completed_at, task.approximate) }

    use TaskState::{Cancelled, Completed, Failed, InProgress, Pending, Uncertain};

    #[test]
    fn only_confirmed_plan_updates_alter_the_list() {
        let accepted = todo("a", "done", json!([{ "content": "Read", "status": "completed" }, { "content": "Build", "status": "in_progress" }]));
        let with = |next: ChatItem| chat_tasks(&[accepted.clone(), next], "Codex");
        assert_eq!(states(&with(todo("b", "running", json!([{ "content": "Build", "status": "completed" }])))), [Completed, InProgress]);
        assert_eq!(with(todo("b", "error", json!([]))).len(), 2);
        assert_eq!(with(todo("b", "done", json!([]))), []);
        let tasks = chat_tasks(&[accepted], "Codex");
        assert_eq!((tasks[0].source_id.as_deref(), tasks[1].id.as_str(), tasks[0].owner.as_str()), (Some("a"), "a:1", "Codex"));
    }

    #[test]
    fn planned_steps_stay_pending_and_never_imply_success() {
        let snapshot = json!({ "plan": [{ "taskKey": "read", "memberId": "review", "task": "Review code" }, { "taskKey": "write", "memberId": "impl", "task": "Implement" }],
            "tasks": [{ "key": "read", "memberId": "review", "instruction": "Review code", "status": "completed", "report": "checked", "createdAt": 1_700_000_000, "updatedAt": 1_700_000_060_000u64 },
                { "key": "extra", "memberId": "impl", "instruction": "Investigate uncertainty", "status": "uncertain", "report": "Review before resuming" }] });
        let tasks = team_tasks(&snapshot, &[json!({ "id": "review", "name": "Reviewer" }), json!({ "id": "impl", "name": "Executor" })]);
        assert_eq!(states(&tasks), [Completed, Pending, Uncertain]);
        assert_eq!((tasks[1].owner.as_str(), tasks[2].report.as_deref()), ("Executor", Some("Review before resuming")));
        assert_eq!(times(&tasks[0]), (Some(1_700_000_000_000), Some(1_700_000_060_000), None), "el backend da segundos o milisegundos");
        for (status, expected) in [("queued", Pending), ("claimed", InProgress), ("running", InProgress), ("failed", Failed), ("cancelled", Cancelled)] {
            let task = &team_tasks(&json!({ "tasks": [{ "key": "a", "memberId": "impl", "instruction": "A", "status": status }] }), &[])[0];
            assert_eq!((task.status, task.owner.as_str()), (expected, "Subagente"));
        }
        assert_eq!(team_tasks(&Value::Null, &[]), []);
        assert_eq!([Pending, InProgress, Completed, Failed, Cancelled, Uncertain].map(TaskState::label), ["Pendiente", "En curso", "Completada", "Falló", "Cancelada", "Requiere revisión"]);
    }

    #[test]
    fn incremental_claude_tasks_keep_their_ids() {
        let create = item(json!({ "id": "create", "name": "TaskCreate", "input": { "subject": "Inspect code" }, "output": "Task #7 created successfully: Inspect code" }));
        let update = |status: &str, input: Value| chat_tasks(&[create.clone(), tool("update", "TaskUpdate", status, input)], "Claude");
        assert_eq!(states(&update("error", json!({ "taskId": "7", "status": "completed" }))), [Pending]);
        assert_eq!(states(&update("done", json!({ "taskId": "7", "status": "completed" }))), [Completed]);
        assert_eq!(update("done", json!({ "taskId": "7", "status": "deleted" })), []);
        let renamed = update("done", json!({ "taskId": "7", "status": "otra cosa", "subject": "Otro título" }));
        assert_eq!((renamed[0].title.as_str(), renamed[0].status), ("Otro título", Pending));
        let kept = chat_tasks(&[todo("old", "done", json!([{ "content": "Preserve", "status": "pending" }])), todo("broken", "done", json!([null]))], "Claude");
        assert_eq!(kept[0].title, "Preserve");
    }

    #[test]
    fn the_native_id_comes_from_json_or_from_the_text() {
        let id = |output: Value| chat_tasks(&[item(json!({ "id": "x", "name": "TaskCreate", "input": { "subject": "A" }, "output": output }))], "")[0].id.clone();
        assert_eq!(id(json!("{\"task\":{\"id\":12}}")), "task:12");
        assert_eq!(id(json!("{\"taskId\":\"b\",\"id\":\"c\"}")), "task:b");
        assert_eq!(id(json!("{\"id\":true} Task #3 created")), "task:3");
        assert_eq!(id(json!("{\"id\":true}")), "task:x");
        assert_eq!((id(json!("task #9 CREATED")), id(Value::Null)), ("task:9".into(), "task:x".into()));
        let twice = [1, 2].map(|call| item(json!({ "id": format!("c{call}"), "name": "TaskCreate", "input": { "subject": "A" }, "output": "Task #1 created" })));
        assert_eq!(chat_tasks(&twice, "").len(), 1);
    }

    #[test]
    fn times_follow_each_task_between_plan_updates() {
        let list = |id: &str, when: u64, a: &str, b: &str| at(todo(id, "done", json!([{ "content": "Uno", "status": a }, { "content": " dos  ", "status": b }])), when);
        let mut items = vec![list("1", 100, "in_progress", "pending")];
        assert_eq!(chat_tasks(&items, "").iter().map(times).collect::<Vec<_>>(), [(Some(100), None, Some(false)), (None, None, None)]);
        items.push(list("2", 200, "completed", "completed"));
        let tasks = chat_tasks(&items, "");
        assert_eq!(times(&tasks[0]), (Some(100), Some(200), Some(false)));
        assert_eq!(times(&tasks[1]), (Some(100), Some(200), Some(true)), "sin marcarla en curso, empezó con la actualización anterior");
        // Reabrir una tarea terminada vuelve a contar desde ese momento; volverla a dejar pendiente olvida un inicio supuesto.
        items.push(list("3", 300, "in_progress", "pending"));
        assert_eq!(chat_tasks(&items, "").iter().map(times).collect::<Vec<_>>(), [(Some(300), None, Some(false)), (None, None, Some(true))]);
        let update = |id: &str, when: u64, status: &str| at(tool(id, "TaskUpdate", "done", json!({ "taskId": "1", "status": status })), when);
        let native = [at(item(json!({ "id": "c", "name": "TaskCreate", "input": { "subject": "A" }, "output": "Task #1 created" })), 10), update("u", 20, "in_progress"), update("v", 30, "completed")];
        assert_eq!(times(&chat_tasks(&native, "")[0]), (Some(20), Some(30), Some(false)));
    }

    #[test]
    fn room_tasks_stay_isolated_when_agents_reuse_native_ids() {
        let create = |role: &str, title: &str| item(json!({ "id": format!("{role}::create"), "name": "TaskCreate", "input": { "subject": title }, "output": "Task #7 created successfully" }));
        let update = |role: &str, status: &str| tool(&format!("{role}::update"), "TaskUpdate", "done", json!({ "taskId": "7", "status": status }));
        let user = |id: &str| item(json!({ "kind": "user", "id": id }));
        let tasks = |items: &[ChatItem]| room_tasks(items, "Planificador", "Ejecutor").into_iter().map(|task| (task.title, task.status, task.owner)).collect::<Vec<_>>();
        let plan = [create("planner", "Implementar"), update("planner", "pending")];
        assert_eq!(tasks(&plan), [("Implementar".into(), Pending, "Planificador".into())]);
        let execution = [&plan[..], &[create("executor", "Implementar"), update("executor", "in_progress")]].concat();
        let and = |more: &[ChatItem]| tasks(&[&execution[..], more].concat());
        assert_eq!(and(&[]), [("Implementar".into(), InProgress, "Ejecutor".into())]);
        assert_eq!(and(&[tool("executor::update", "TaskUpdate", "error", json!({ "taskId": "7", "status": "completed" }))])[0].1, InProgress);
        assert_eq!(and(&[update("executor", "completed")])[0].1, Completed);
        assert_eq!(and(&[todo("executor::clear", "done", json!([]))]), []);
        assert_eq!(and(&[user("planner::new-request")]), [], "otra petición empieza de cero");
        assert_eq!(and(&[user("planner::new-request"), create("planner", "New feature")])[0].0, "New feature");
        assert_eq!(tasks(&[&plan[..], &[user("executor::handoff"), user("planner::next")]].concat()), []);
    }

    #[test]
    fn worker_activity_keeps_the_order_and_pending_approvals_stay_visible() {
        let items = [("m", "text"), ("u", "user"), ("t", "tool"), ("p", "permission"), ("r", "text"), ("end", "text")].map(|(id, kind)| item(json!({ "id": id, "kind": kind })));
        let worker = ChatAttribution { provider: Provider::Trex, label: "Worker".into(), profile: None, member_id: Some("worker".into()), role: None, model: None, effort: None, worker: true, busy: false };
        let labels = ["u", "t", "p", "r"].map(|id| (id.to_string(), worker.clone())).into();
        let groups: Vec<_> = activity_groups(&items, &labels).iter().map(|group| (group.start, group.end, group.author.is_some())).collect();
        assert_eq!(groups, [(0, 1, false), (1, 3, true), (3, 4, false), (4, 5, true), (5, 6, false)]);
    }

    #[test]
    fn completed_commands_fold_only_across_consecutive_ordinary_calls() {
        let command = |id: &str| ToolItem { id: id.into(), name: "Bash".into(), input: Json::new(), status: ToolStatus::Done, output: None, patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None };
        let items = ["a", "b", "c", "d", "e"].map(|id| ChatItem::Tool(command(id)));
        let none = HashMap::new();
        let ranges = |items: &[ChatItem], target| chat_display_groups(items, &none, target).iter().map(|group| (group.start, group.end)).collect::<Vec<_>>();
        assert_eq!(ranges(&items, None), [(0, 5)]);
        assert_eq!(ranges(&items, Some("c")), [(0, 2), (2, 3), (3, 5)]);
        let event = json!({ "windowId": "", "title": "", "app": "", "tool": "", "reference": "", "control": "", "outcome": "done", "area": "" });
        for changed in [
            ToolItem { status: ToolStatus::Running, ..command("c") }, ToolItem { status: ToolStatus::Error, ..command("c") }, ToolItem { name: "Edit".into(), ..command("c") },
            ToolItem { patch: Some(vec![DiffLine::new(DiffKind::Add, "")]), ..command("c") }, ToolItem { change_stats: Some(ChangeStats { added: 2, removed: 0 }), ..command("c") },
            ToolItem { artifacts: Some(vec![json!({})]), ..command("c") }, ToolItem { a11y_events: Some(vec![serde_json::from_value(event).unwrap()]), ..command("c") },
        ] {
            let mut items = items.clone();
            items[2] = ChatItem::Tool(changed);
            assert_eq!(ranges(&items, None), [(0, 2), (2, 3), (3, 5)]);
        }
        let worker = ChatAttribution { provider: Provider::Trex, label: String::new(), profile: None, member_id: Some("review".into()), role: None, model: None, effort: None, worker: true, busy: false };
        let labels = ["b", "c"].map(|id| (id.to_string(), worker.clone())).into();
        let groups: Vec<_> = chat_display_groups(&items, &labels, None).iter().map(|group| (group.start, group.end, group.author.is_some())).collect();
        assert_eq!(groups, [(0, 1, false), (1, 3, true), (3, 5, false)]);
    }

    #[test]
    fn the_task_tool_only_accepts_a_whole_valid_list() {
        let plan = json!({ "plan": [{ "step": "Revisar los archivos", "status": "in_progress" }, { "status": "pending", "step": "Probar los cambios" }] });
        assert_eq!(parse_task_plan(&plan).map(stringify), Some(stringify(&plan)), "se devuelve tal como llegó");
        assert_eq!(parse_task_plan(&json!({ "plan": [] })).map(Json::len), Some(1));
        let step = |step: &str, status: &str| json!({ "step": step, "status": status });
        let long = |length: usize| step(&"x".repeat(length), "pending");
        for wrong in [Value::Null, json!([]), json!({}), json!({ "plan": [], "cwd": "elsewhere" }), json!({ "plan": [step("A", "pending"), null] }),
            json!({ "plan": [step("A", "in_progress"), step("B", "in_progress")] }), json!({ "plan": [step(" ", "pending")] }), json!({ "plan": [step("A", "deleted")] }),
            json!({ "plan": [{ "step": "A", "status": "pending", "command": "run" }] }), json!({ "plan": [long(2001)] }), json!({ "plan": vec![step("A", "pending"); 65] }),
            json!({ "plan": vec![long(1999); 20] })] {
            assert_eq!(parse_task_plan(&wrong), None, "{wrong}");
        }
        assert!(parse_task_plan(&json!({ "plan": [step(&"😀".repeat(2000), "pending")] })).is_some(), "el límite cuenta letras, no unidades UTF-16");
        let todos = task_tool_input(MCP_TASK_TOOL, plan.as_object().unwrap()).unwrap();
        assert_eq!(Value::Object(todos.clone()), json!({ "todos": [{ "content": "Revisar los archivos", "status": "in_progress" }, { "content": "Probar los cambios", "status": "pending" }] }));
        assert_eq!(states(&chat_tasks(&[tool("t", "TodoWrite", "done", Value::Object(todos))], "")), [InProgress, Pending]);
        assert_eq!(task_tool_input("mcp__foreign__trex_update_tasks", plan.as_object().unwrap()), None);
        assert_eq!(format!("mcp__trex_inbox__{TASK_TOOL}"), MCP_TASK_TOOL);
        assert_eq!(task_tool().text("name"), TASK_TOOL);
    }

    #[test]
    fn instructions_name_the_native_tool_of_each_assistant() {
        assert!(task_instructions(Provider::Claude).contains("with mcp__trex_inbox__trex_update_tasks (plan:[{step,status}]; preferred over native TodoWrite or TaskCreate/TaskUpdate, available"));
        assert!(task_instructions(Provider::Codex).contains("preferred over native update_plan, available"));
        assert!(task_instructions(Provider::Trex).starts_with("Skip task lists"));
    }
}
