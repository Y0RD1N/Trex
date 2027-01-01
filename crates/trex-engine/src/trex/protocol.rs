//! Las líneas de Trex CLI (JSON-RPC 2.0) y la lectura de sus modelos, sus herramientas y su historial. De `src/trexChat.ts`.
use std::collections::HashSet;

use serde_json::{json, Value};

use crate::chat::describe::a11y_result;
use crate::chat::token_usage::token_count;
use crate::chat::{normalize_effort_choice, normalize_model_choice, ChatItem, Decision, ModelInfo, NoticeItem, PermissionItem, ProviderRequest, TextItem, Tone,
    ToolItem, ToolStatus, TurnItem, UserItem};
use crate::coordination::without_notes;
use crate::json::{list, parse, record, stringify, text, Fields, Json};
use crate::launch::browser::browser_artifacts;

/// La versión del protocolo que entiende Trex.
pub const PROTOCOL_VERSION: u64 = 1;

/// Un texto que falta y uno vacío cuentan igual.
pub(super) fn filled(value: &Option<String>) -> Option<&str> { value.as_deref().filter(|text| !text.is_empty()) }

// --- Mensajes hacia Trex CLI ------------------------------------------------------

pub fn trex_request(id: &str, method: &str, params: &Value) -> String {
    stringify(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
}

/// El `id` de lo que pregunta el CLI se devuelve como llegó: puede ser un número o un texto.
pub fn trex_result(id: &Value, result: &Value) -> String { stringify(&json!({ "jsonrpc": "2.0", "id": id, "result": result })) }

pub fn trex_error(id: &Value, message: &str) -> String {
    stringify(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } }))
}

// --- Modelos ----------------------------------------------------------------------

/// El tamaño de una ventana de contexto; cero es que no se sabe.
pub(super) fn window_size(value: &Value) -> Option<u64> { token_count(value).filter(|count| *count > 0) }

/// De dónde sale el tamaño de la ventana, si lo dice.
pub(super) fn window_source(value: &Value) -> Option<String> { value.as_str().filter(|source| matches!(*source, "remote" | "documented")).map(str::to_string) }

pub fn parse_trex_models(raw: &Value) -> Vec<ModelInfo> {
    let mut seen = HashSet::new();
    list(raw).iter().enumerate().filter_map(|(index, model)| {
        let id = normalize_model_choice(record(model)?.field("id").as_str()).filter(|id| seen.insert(id.clone()))?;
        let mut efforts: Vec<String> = Vec::new();
        for level in model.list("efforts").iter().filter_map(Value::as_str) {
            if normalize_effort_choice(Some(level)).as_deref() == Some(level) && !efforts.iter().any(|known| known == level) { efforts.push(level.into()); }
        }
        let name = Some(model.text("name")).filter(|name| !name.is_empty()).unwrap_or(&id).to_string();
        Some(ModelInfo {
            value: id.clone(), resolved_model: id, display_name: name, description: model.text("description").into(), efforts, featured: index < 8,
            context_window: window_size(model.field("contextWindow")), context_window_source: window_source(model.field("contextWindowSource")),
            input_modalities: model.field("inputModalities").as_array().map(|kinds| kinds.iter().filter_map(Value::as_str).map(str::to_string).collect()),
            ..ModelInfo::default()
        })
    }).collect()
}

// --- Herramientas -----------------------------------------------------------------

/// El nombre con el que se pinta: los de Claude Code para las herramientas propias del CLI.
pub fn trex_tool_name(name: &str) -> &str {
    match name {
        "read_file" => "Read",
        "list_files" => "LS",
        "search" => "Grep",
        "write_file" => "Write",
        "apply_patch" => "TrexPatch",
        "shell" => "Bash",
        "update_plan" => "TodoWrite",
        other => other,
    }
}

pub fn trex_tool_input(name: &str, mut input: Json) -> Json {
    match trex_tool_name(name) {
        "TodoWrite" if input.field("plan").is_array() => {
            let todo = |step: &Json| json!({ "content": step.text("step"), "status": step.field("status") });
            Json::from_iter([("todos".to_string(), input.list("plan").iter().filter_map(record).map(todo).collect())])
        }
        "Read" | "Write" => {
            let path = [input.field("file_path"), input.field("path")].into_iter().find(|path| !path.is_null()).cloned();
            if let Some(path) = path { input.insert("file_path".into(), path); }
            input
        }
        "TrexPatch" => {
            let Some(patch) = input.field("patch").as_str().and_then(parse) else { return input };
            // Un archivo sin contenido anterior es nuevo; `null` es distinto de que no lo diga.
            let file = |file: &Json| json!({ "file_path": file.text("path"), "old_string": file.text("before"), "new_string": file.text("after"),
                "changeKind": if file.get("before") == Some(&Value::Null) { "add" } else { "edit" } });
            input.insert("files".into(), patch.list("files").iter().filter_map(record).map(file).collect());
            input
        }
        _ => input,
    }
}

// --- Historial --------------------------------------------------------------------

/// Un elemento guardado por el CLI, con los nombres y los datos que usa el chat; nada si no es de un tipo conocido.
pub(super) fn history_item(raw: &Value) -> Option<ChatItem> {
    let item = record(raw)?;
    let id = item.field("id").as_str()?.to_string();
    let some = |key: &str| item.field(key).as_str().map(str::to_string);
    let input = |name: &str| trex_tool_input(name, item.record("input").cloned().unwrap_or_default());
    let at = token_count(item.field("at"));
    Some(match item.text("kind") {
        "user" => {
            let previews: Vec<String> = item.list("previews").iter().filter_map(Value::as_str).map(str::to_string).collect();
            let images = token_count(item.field("images")).map_or(previews.len(), |images| images as usize);
            ChatItem::User(UserItem { id, text: without_notes(item.text("text")), images, previews, provider_turn_id: some("providerTurnId"),
                from_queue: item.field("fromQueue").as_bool(), at })
        }
        kind @ ("text" | "thinking") => {
            let text = TextItem { message_id: some("messageId").unwrap_or_else(|| id.clone()), id, text: item.text("text").into(), done: item.flag("final") };
            if kind == "text" { ChatItem::Text(text) } else { ChatItem::Thinking(text) }
        }
        "tool" => {
            let (name, saved) = (item.text("name"), item.field("output"));
            let output = if saved.is_null() { None } else { Some(saved.as_str().map_or_else(|| stringify(saved), str::to_string)) };
            let a11y = a11y_result(name, saved);
            let status = match item.text("status") { "running" => ToolStatus::Running, "error" => ToolStatus::Error, _ => ToolStatus::Done };
            ChatItem::Tool(ToolItem { id, name: trex_tool_name(name).into(), input: input(name), status, output: a11y.text.or(output),
                patch: None, change_stats: None, artifacts: Some(browser_artifacts(item.field("artifacts"))), a11y_events: a11y.events, at })
        }
        "permission" => {
            let (name, request) = (item.text("toolName"), item.field("request"));
            let state = match item.text("state") { "pending" => Decision::Pending, "allowed" => Decision::Allowed, _ => Decision::Denied };
            let request = request.is_object().then(|| ProviderRequest { id: request.field("id").clone(), method: request.text("method").into() });
            ChatItem::Permission(PermissionItem { id, tool_name: trex_tool_name(name).into(), tool_use_id: some("toolUseId"), input: input(name),
                description: item.text("description").into(), suggestions: item.list("suggestions").to_vec(), state, patch: None, request })
        }
        "notice" => {
            let tone = match item.text("tone") { "error" => Tone::Error, "warn" => Tone::Warn, _ => Tone::Info };
            ChatItem::Notice(NoticeItem { id, tone, text: item.text("text").into() })
        }
        "turn" => {
            let duration_ms = token_count(item.field("durationMs")).unwrap_or(0);
            let (started_at, ended_at) = (token_count(item.field("startedAt")), token_count(item.field("endedAt")));
            ChatItem::Turn(TurnItem { id, duration_ms, diff: some("diff"), started_at, ended_at, usage: serde_json::from_value(item.field("usage").clone()).ok() })
        }
        _ => return None,
    })
}

/// El motivo por el que el CLI rechazó una petición.
pub(super) fn rejection(error: &Value) -> String {
    let reason = text(error.field("message"));
    if reason.is_empty() { "Trex CLI rechazó la petición.".into() } else { reason.into() }
}
