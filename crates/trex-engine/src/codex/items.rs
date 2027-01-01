//! Los elementos de un hilo de Codex (mensajes, comandos, ediciones…) como elementos del chat. De
//! `src/codexChat.ts`.
use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::protocol::shell_command;
use crate::chat::describe::a11y_result;
use crate::chat::references::{capture_result, without_image_labels};
use crate::chat::tasks::task_tool_input;
use crate::chat::{add_notice, diff_stats, unified_diff_lines, unified_diff_lines_up_to, ChatItem, DiffKind, TextItem, Tone, ToolItem, ToolStatus, UserItem};
use crate::coordination::without_notes;
use crate::json::{list, record, truthy, Fields, Json};
use crate::launch::accessibility::{A11Y_SCREENSHOT_TOOL, A11Y_SERVER};
use crate::launch::browser::{browser_result_artifacts, browser_tool_result_text};
use crate::text::{clip, head, trim, OUTPUT_LIMIT};

fn or<'a>(value: &'a str, other: &'a str) -> &'a str { if value.is_empty() { other } else { value } }

/// Los textos que no están vacíos, unidos.
pub(super) fn join<'a>(parts: impl IntoIterator<Item = &'a str>, separator: &str) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(separator)
}

/// Lo que se va a ejecutar, según lo que Codex dice de cada paso o, si no lo dice, sin el shell que lo envuelve.
pub(super) fn command_of(item: &Value) -> String {
    let listed = join(item.list("commandActions").iter().map(|action| action.text("command")), " && ");
    if listed.is_empty() { shell_command(item.text("command")) } else { listed }
}

// --- Herramientas ---------------------------------------------------------------

fn tool(id: impl Into<String>, name: impl Into<String>, input: Value, status: ToolStatus, output: Option<String>) -> ToolItem {
    let input = if let Value::Object(input) = input { input } else { Json::new() };
    ToolItem { id: id.into(), name: name.into(), input, status, output, patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None }
}

fn tool_status(item: &Value) -> Option<ToolStatus> {
    match item.text("status") {
        "inProgress" => Some(ToolStatus::Running),
        "completed" => Some(ToolStatus::Done),
        "failed" | "declined" => Some(ToolStatus::Error),
        _ => None,
    }
}

fn declined(item: &Value) -> Option<String> { (item.text("status") == "declined").then(|| "Denegado.".to_string()) }

/// Comando como herramienta: lecturas y búsquedas se muestran como tales.
fn command_tool(item: &Value) -> ToolItem {
    let command = command_of(item);
    let actions: Vec<&Value> = item.list("commandActions").iter().filter(|action| action.is_object()).collect();
    let every = |kind: &str| !actions.is_empty() && actions.iter().all(|action| action.text("type") == kind);
    let (name, input) = if every("read") {
        let paths: Vec<&str> = actions.iter().map(|action| or(action.text("path"), action.text("name"))).collect();
        ("Read", json!({ "file_path": paths.join(", "), "command": command }))
    } else if every("search") {
        ("Grep", json!({ "pattern": or(actions[0].text("query"), &command), "path": actions[0].text("path"), "command": command }))
    } else if every("listFiles") {
        ("LS", json!({ "path": or(actions[0].text("path"), "."), "command": command }))
    } else {
        ("Bash", json!({ "command": command }))
    };
    let mut status = tool_status(item).unwrap_or(ToolStatus::Running);
    if status == ToolStatus::Done && item.number("exitCode").is_some_and(|code| code != 0.0) { status = ToolStatus::Error; }
    let output = item.field("aggregatedOutput").as_str().map(|output| clip(output, OUTPUT_LIMIT)).or_else(|| declined(item));
    tool(item.text("id"), name, input, status, output)
}

/// Una fila por archivo editado.
fn file_tools(item: &Value) -> Vec<ToolItem> {
    let changes: Vec<&Value> = item.list("changes").iter().filter(|change| change.is_object()).collect();
    let status = tool_status(item).unwrap_or(ToolStatus::Running);
    changes.iter().enumerate().map(|(index, change)| {
        let kind = change.field("kind");
        let (action, destination, diff) = (kind.text("type"), kind.text("move_path"), change.text("diff"));
        let name = match action { "add" => "Write", "delete" => "Delete", _ if !destination.is_empty() => "Move", _ => "Edit" };
        let whole = if action == "delete" { DiffKind::Del } else { DiffKind::Add };
        let id = if changes.len() == 1 { item.text("id").to_string() } else { format!("{}#{index}", item.text("id")) };
        let mut input = json!({ "file_path": change.text("path"), "changeKind": action });
        if !destination.is_empty() { input["destination"] = json!(destination); }
        ToolItem {
            patch: unified_diff_lines(diff, whole),
            // Se cuentan todas las líneas, también las que el parche ya no enseña.
            change_stats: Some(diff_stats(unified_diff_lines_up_to(diff, whole, usize::MAX).as_deref())),
            ..tool(id, name, input, status, declined(item))
        }
    }).collect()
}

fn mcp_output(item: &Value, blocks: &Value) -> Option<String> {
    let error = item.field("error").text("message");
    if !error.is_empty() { return Some(error.to_string()); }
    let blocks = if blocks.is_array() { blocks } else { item.field("result").field("content") };
    let parts: Vec<String> = list(blocks).iter().map(|block| match block.text("type") {
        "" => String::new(),
        "text" => block.text("text").to_string(),
        other => format!("[{other}]"),
    }).collect();
    Some(join(parts.iter().map(String::as_str), "\n")).filter(|content| !content.is_empty()).map(|content| clip(&content, OUTPUT_LIMIT))
}

fn mcp_tool(item: &Value) -> ToolItem {
    let (server, result) = (item.text("server"), item.field("result"));
    let name = format!("mcp__{server}__{}", item.text("tool"));
    let failed = truthy(item.field("error")) || result.flag("isError");
    let status = if failed { ToolStatus::Error } else { tool_status(item).unwrap_or(ToolStatus::Done) };
    let input = item.record("arguments").cloned().unwrap_or_default();
    // Una lista de tareas aceptada se enseña como la de cualquier otro asistente.
    let tasks = if status == ToolStatus::Done && result.is_object() { task_tool_input(&name, &input) } else { None };
    let a11y = a11y_result(&name, result);
    let desktop = server == "trex_desktop";
    let output = if desktop && !truthy(item.field("error")) {
        let content = result.field("content");
        Some(browser_tool_result_text(if content.is_null() { result } else { content }))
    } else {
        mcp_output(item, &a11y.content)
    };
    let captures = !failed && (server == "trex_chrome" || server == A11Y_SERVER && item.text("tool") == A11Y_SCREENSHOT_TOOL);
    ToolItem {
        a11y_events: a11y.events,
        artifacts: if desktop { Some(browser_result_artifacts(result)) } else if captures { capture_result(result.field("content")) } else { None },
        ..tool(item.text("id"), if tasks.is_some() { "TodoWrite" } else { &name }, Value::Object(tasks.unwrap_or(input)), status, output)
    }
}

/// Elemento del hilo como herramienta del chat, si lo es. Las ediciones van aparte: son una por archivo.
fn item_tool(item: &Value) -> Option<ToolItem> {
    let id = item.text("id");
    let status = tool_status(item).unwrap_or(ToolStatus::Done);
    Some(match item.text("type") {
        "commandExecution" => command_tool(item),
        "mcpToolCall" => mcp_tool(item),
        "dynamicToolCall" => {
            let output = join(item.list("contentItems").iter().map(|entry| entry.text("text")), "\n");
            let status = if item.field("success") == &Value::Bool(false) { ToolStatus::Error } else { status };
            let input = item.record("arguments").cloned().unwrap_or_default();
            tool(id, or(item.text("tool"), "Herramienta"), Value::Object(input), status, Some(output).filter(|output| !output.is_empty()))
        }
        "webSearch" => {
            let action = item.field("action");
            if matches!(action.text("type"), "openPage" | "findInPage") {
                tool(id, "WebFetch", json!({ "url": action.text("url") }), ToolStatus::Done, None)
            } else {
                let status = if truthy(item.field("query")) { ToolStatus::Done } else { ToolStatus::Running };
                tool(id, "WebSearch", json!({ "query": or(item.text("query"), action.text("query")) }), status, None)
            }
        }
        // Los datos de la imagen no entran en el estado: pesaría demasiado.
        "imageGeneration" => {
            let failed = item.text("status") == "failed" || truthy(item.field("failure"));
            let status = if failed { ToolStatus::Error } else if item.text("status") == "completed" { ToolStatus::Done } else { ToolStatus::Running };
            let reason = if item.field("failure").text("type") == "usageLimitExceeded" { "Se alcanzó el límite de imágenes de Codex." } else { "Codex no pudo generar la imagen." };
            tool(id, "GenerateImage", json!({ "prompt": item.text("revisedPrompt") }), status, failed.then(|| reason.to_string()))
        }
        "imageView" => tool(id, "ViewImage", json!({ "file_path": item.text("path") }), ToolStatus::Done, None),
        "collabAgentToolCall" => {
            let prompt = item.text("prompt");
            let title = head(prompt.split('\n').next().unwrap_or(""), 120);
            tool(id, "Task", json!({ "description": or(title, item.text("tool")), "prompt": prompt }), status, None)
        }
        "plan" => tool(id, "ExitPlanMode", json!({ "plan": item.text("text") }), ToolStatus::Done, None),
        _ => return None,
    })
}

/// Una imagen ya hecha. Sus datos se guardan en la biblioteca del proyecto, no en el hilo.
pub(super) fn is_picture(item: &Value) -> bool { item.text("type") == "imageGeneration" && item.text("status") == "completed" && !truthy(item.field("failure")) }

// --- Conversación ---------------------------------------------------------------

/// Cuándo llega un elemento: al empezar, al terminar o guardado en el historial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase { Started, Completed, History }

/// Los elementos que Codex actualiza en su sitio; se distinguen por su clase y su id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind { Text, Thinking, Tool }

fn kind_of(item: &ChatItem) -> Option<Kind> {
    match item {
        ChatItem::Text(_) => Some(Kind::Text),
        ChatItem::Thinking(_) => Some(Kind::Thinking),
        ChatItem::Tool(_) => Some(Kind::Tool),
        _ => None,
    }
}

/// La última posición de un elemento.
fn position(items: &[ChatItem], kind: Kind, id: &str) -> Option<usize> { items.iter().rposition(|item| kind_of(item) == Some(kind) && item.id() == id) }

/// Marca de los textos que cierran una revisión (`/review`).
const REVIEW: &str = "review";

/// Dónde está cada elemento y qué textos de revisión hay ya. Sin él, cada elemento de un historial
/// recorría el hilo entero, y uno de decenas de miles tardaba muchos segundos en abrirse.
#[derive(Default)]
struct Index { at: [HashMap<String, usize>; 3], reviews: HashSet<String> }

/// La conversación a la que se le aplican elementos.
pub(super) struct Timeline<'a> { items: &'a mut Vec<ChatItem>, index: Option<Index> }

impl<'a> Timeline<'a> {
    pub(super) fn live(items: &'a mut Vec<ChatItem>) -> Self { Self { items, index: None } }

    /// Para reconstruir un historial desde cero: `items` empieza vacío.
    pub(super) fn history(items: &'a mut Vec<ChatItem>) -> Self { Self { items, index: Some(Index::default()) } }

    pub(super) fn items(&mut self) -> &mut Vec<ChatItem> { self.items }

    /// Elemento empezado, terminado o guardado en el historial. Los mensajes de la persona en directo ya
    /// están en el hilo: los añade el chat al enviarlos.
    pub(super) fn apply(&mut self, item: &Value, phase: Phase) {
        let id = item.text("id");
        match item.text("type") {
            "userMessage" => if phase == Phase::History { self.items.extend(user_item(item).map(ChatItem::User)); },
            "agentMessage" => {
                let value = item.text("text");
                // El resultado de una revisión llega dos veces (fin de la revisión y mensaje): se queda el primero.
                if phase != Phase::Started && self.reviewed(trim(value)) { self.remove_text(id) } else { self.write(Kind::Text, id, value, phase) }
            }
            "reasoning" => self.write(Kind::Thinking, id, &reasoning_text(item), phase),
            "contextCompaction" => if phase != Phase::Started { add_notice(self.items, Tone::Info, "Conversación resumida para liberar contexto.", "c"); },
            "enteredReviewMode" => if phase != Phase::Started { add_notice(self.items, Tone::Info, "Codex empezó a revisar los cambios.", "rv"); },
            "exitedReviewMode" => {
                let review = trim(item.text("review"));
                let shown = || self.items.iter().any(|entry| matches!(entry, ChatItem::Text(text) if text.id != id && trim(&text.text) == review));
                if phase == Phase::Started || review.is_empty() || shown() { return; }
                let at = self.find(Kind::Text, id);
                self.put(at, ChatItem::Text(TextItem { id: id.into(), message_id: REVIEW.into(), text: review.into(), done: true }));
            }
            "fileChange" => for tool in file_tools(item) { self.put_tool(tool, phase); },
            _ => if let Some(tool) = item_tool(item) { self.put_tool(tool, phase); },
        }
    }

    fn find(&self, kind: Kind, id: &str) -> Option<usize> {
        match &self.index { Some(index) => index.at[kind as usize].get(id).copied(), None => position(self.items, kind, id) }
    }

    /// Pone un elemento donde estaba, o al final si es nuevo.
    fn put(&mut self, at: Option<usize>, item: ChatItem) {
        if let Some(index) = &mut self.index {
            if let (None, Some(kind)) = (at, kind_of(&item)) { index.at[kind as usize].insert(item.id().to_string(), self.items.len()); }
            if let ChatItem::Text(text) = &item { if text.message_id == REVIEW { index.reviews.insert(trim(&text.text).to_string()); } }
        }
        match at { Some(at) => self.items[at] = item, None => self.items.push(item) }
    }

    fn reviewed(&self, value: &str) -> bool {
        !value.is_empty() && match &self.index {
            Some(index) => index.reviews.contains(value),
            None => self.items.iter().any(|entry| matches!(entry, ChatItem::Text(text) if text.message_id == REVIEW && trim(&text.text) == value)),
        }
    }

    fn remove_text(&mut self, id: &str) {
        let Some(removed) = self.find(Kind::Text, id) else { return };
        self.items.remove(removed);
        if let Some(index) = &mut self.index {
            index.at[Kind::Text as usize].remove(id);
            for at in index.at.iter_mut().flat_map(HashMap::values_mut) { if *at > removed { *at -= 1; } }
        }
    }

    /// Texto o razonamiento. Sin contenido propio se queda el que ya había llegado por partes.
    fn write(&mut self, kind: Kind, id: &str, value: &str, phase: Phase) {
        let at = self.find(kind, id);
        if phase == Phase::Started && value.is_empty() && at.is_some() { return; }
        let current = match at.map(|at| &self.items[at]) { Some(ChatItem::Text(text) | ChatItem::Thinking(text)) => text.text.as_str(), _ => "" };
        let text = TextItem { id: id.into(), message_id: id.into(), text: or(value, current).to_string(), done: phase != Phase::Started };
        self.put(at, if kind == Kind::Thinking { ChatItem::Thinking(text) } else { ChatItem::Text(text) });
    }

    fn put_tool(&mut self, mut tool: ToolItem, phase: Phase) {
        let at = self.find(Kind::Tool, &tool.id);
        if let Some(current) = at.and_then(|at| self.items[at].as_tool()) {
            // La salida en directo se conserva hasta que llega la definitiva.
            if tool.output.is_none() { tool.output = current.output.clone(); }
            if tool.a11y_events.is_none() { tool.a11y_events = current.a11y_events.clone(); }
        }
        // Una herramienta cortada en el historial no queda en marcha.
        if phase == Phase::History && tool.status == ToolStatus::Running { tool.status = ToolStatus::Done; }
        self.put(at, ChatItem::Tool(tool));
    }
}

fn reasoning_text(item: &Value) -> String {
    let parts = |key: &str| join(item.list(key).iter().map(crate::json::text), "\n\n");
    let summary = parts("summary");
    trim(&if summary.is_empty() { parts("content") } else { summary }).to_string()
}

/// Contenido de un mensaje de la persona guardado en el hilo.
fn user_item(item: &Value) -> Option<UserItem> {
    let content = without_image_labels(item.list("content").iter().filter_map(record).collect());
    let typed: Vec<&str> = content.iter().filter(|part| part.text("type") == "text").map(|part| part.text("text")).collect();
    let typed = without_notes(trim(&typed.join("\n\n")));
    let images: Vec<&&Json> = content.iter().filter(|part| matches!(part.text("type"), "image" | "localImage")).collect();
    if typed.is_empty() && images.is_empty() { return None; }
    let previews = images.iter().map(|part| part.text("url")).filter(|url| url.starts_with("data:image/")).map(str::to_string).collect();
    Some(UserItem { id: item.text("id").into(), text: typed, images: images.len(), previews, provider_turn_id: None, from_queue: None, at: None })
}

/// Qué crece con un trozo de texto en directo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Grows { Text, Thinking, Output, Plan }

/// Añade texto en directo a un elemento que crece por partes.
pub(super) fn append_delta(items: &mut Vec<ChatItem>, id: &str, part: Grows, delta: &str) {
    if delta.is_empty() { return; }
    let kind = match part { Grows::Text => Kind::Text, Grows::Thinking => Kind::Thinking, Grows::Output | Grows::Plan => Kind::Tool };
    let Some(at) = position(items, kind, id) else {
        let text = || TextItem { id: id.into(), message_id: id.into(), text: delta.into(), done: false };
        match part {
            Grows::Text => items.push(ChatItem::Text(text())),
            Grows::Thinking => items.push(ChatItem::Thinking(text())),
            Grows::Plan => items.push(ChatItem::Tool(tool(id, "ExitPlanMode", json!({ "plan": delta }), ToolStatus::Running, None))),
            Grows::Output => {}
        }
        return;
    };
    match &mut items[at] {
        ChatItem::Text(text) | ChatItem::Thinking(text) => if !text.done { text.text.push_str(delta); },
        ChatItem::Tool(tool) if part == Grows::Plan => {
            let plan = format!("{}{delta}", tool.input.text("plan"));
            tool.input = Json::from_iter([("plan".to_string(), json!(plan))]);
        }
        ChatItem::Tool(tool) if tool.status == ToolStatus::Running => {
            let output = tool.output.take().unwrap_or_default() + delta;
            tool.output = Some(clip(&output, OUTPUT_LIMIT));
        }
        _ => {}
    }
}

/// Lista de tareas del turno (herramienta update_plan), como la de Claude.
pub(super) fn plan_todos(items: &mut Vec<ChatItem>, params: &Value) {
    let todos: Vec<Value> = params.list("plan").iter().filter(|step| step.field("step").is_string()).map(|step| {
        let status = match step.text("status") { "completed" => "completed", "inProgress" => "in_progress", _ => "pending" };
        json!({ "content": step.text("step"), "status": status })
    }).collect();
    if todos.is_empty() { return; }
    let id = format!("todos-{}", params.text("turnId"));
    let at = position(items, Kind::Tool, &id);
    let list = ChatItem::Tool(tool(id, "TodoWrite", json!({ "todos": todos }), ToolStatus::Done, None));
    match at { Some(at) => items[at] = list, None => items.push(list) }
}
