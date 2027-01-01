//! Las herramientas y el plan de Antigravity, con los nombres y la forma que usa el resto del chat. De `src/antigravityChat.ts`.
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use super::reducer::todos;
use crate::chat::describe::{a11y_result, a11y_tool_name};
use crate::chat::references::capture_preview_artifacts;
use crate::chat::tasks::{parse_task_plan, TASK_TOOL};
use crate::chat::{ChatItem, ToolItem, ToolStatus};
use crate::json::{parse, record, stringify, truthy, Fields, Json};
use crate::launch::browser::browser_result_artifacts;
use crate::text::{head, len16, script_regex};

const OUTPUT_LIMIT: usize = 128_000;

fn known_name(name: &str) -> &str {
    match name {
        "view_file" => "Read",
        "list_dir" => "LS",
        "find_by_name" => "Glob",
        "grep_search" => "Grep",
        "run_command" => "Bash",
        "write_to_file" => "Write",
        "replace_file_content" | "multi_replace_file_content" => "Edit",
        "ask_question" => "AskUserQuestion",
        "" => "Herramienta",
        other => other,
    }
}

/// El nombre y los datos de una herramienta, en los términos del chat.
pub fn acp_tool(call: &Json) -> (String, Json) {
    static TASKS: LazyLock<Regex> = LazyLock::new(|| script_regex("^(?:mcp__trex_inbox__|mcp_trex_inbox_|trex_inbox[/:.])?trex_update_tasks$"));
    let raw = call.field("rawInput");
    let names = [call.field("_meta").field("antigravity").text("toolName"), call.text("toolName"), call.text("title")];
    let supplied = names.into_iter().find(|name| !name.is_empty()).unwrap_or("");
    if let Some(plan) = parse_task_plan(raw).filter(|_| TASKS.is_match(supplied)) { return ("TodoWrite".into(), plan_input(plan)); }
    let mut input = raw.as_object().cloned().unwrap_or_default();
    let mut add = |key: &str, value: &Value| if !value.is_null() { input.insert(key.into(), value.clone()); };
    let (command, path, target, content, old) = (raw.field("CommandLine"), raw.field("AbsolutePath"), raw.field("TargetFile"), raw.field("CodeContent"), raw.field("TargetContent"));
    if truthy(command) { add("command", command); }
    if truthy(path) || truthy(target) { add("file_path", if path.is_null() { target } else { path }); }
    if truthy(content) { add("content", content); }
    if truthy(old) {
        add("old_string", old);
        add("new_string", raw.field("ReplacementContent"));
    }
    (known_name(supplied).into(), input)
}

fn plan_input(plan: &Json) -> Json { todos(plan.list("plan").iter().map(|step| (step.text("step"), step.text("status")))) }

/// Lo que devolvió una herramienta, como texto. Los datos de las imágenes no entran nunca en el chat.
pub fn acp_output_text(raw: &Value) -> Option<String> {
    let output = match raw {
        Value::Null => return None,
        Value::String(text) => text.clone(),
        _ => match raw.field("content").as_array() {
            Some(blocks) => blocks.iter().map(|block| match block.text("type") {
                "text" => block.text("text"),
                "image" => "[Imagen devuelta por la herramienta]",
                _ => "",
            }).filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n"),
            None => stringify(&without_images(raw)),
        },
    };
    Some(if len16(&output) > OUTPUT_LIMIT { format!("{}\n[Salida truncada]", head(&output, OUTPUT_LIMIT)) } else { output })
}

fn without_images(value: &Value) -> Value {
    match value {
        Value::Object(image) if image.text("type") == "image" => {
            let mut note = json!({ "type": "image" });
            if let Some(kind) = image.get("mimeType") { note["mimeType"] = without_images(kind); }
            note
        }
        Value::Object(object) => object.iter().map(|(key, value)| (key.clone(), without_images(value))).collect(),
        Value::Array(list) => list.iter().map(without_images).collect(),
        other => other.clone(),
    }
}

/// Añade una herramienta, o cambia la que ya estaba con lo que trae de nuevo.
pub(super) fn acp_tool_item(items: &mut Vec<ChatItem>, update: &Json, scope: &str) {
    let native = update.text("toolCallId");
    if native.is_empty() { return; }
    let id = format!("acp:{scope}:tool:{native}");
    let at = items.iter().rposition(|item| matches!(item, ChatItem::Tool(tool) if tool.id == id));
    let before = at.and_then(|at| items[at].as_tool());
    let (raw, blocks) = (update.field("rawOutput"), update.field("content").as_array());
    let (parsed, input) = acp_tool(update);
    let failed = raw.flag("isError");
    let status = match update.text("status") {
        _ if failed => ToolStatus::Error,
        "failed" => ToolStatus::Error,
        "completed" => ToolStatus::Done,
        _ => ToolStatus::Running,
    };
    let named = truthy(update.field("title")) || truthy(update.field("toolName"));
    let name = before.filter(|_| !named).map_or_else(|| parsed.clone(), |before| before.name.clone());

    let contents: Value = blocks.map_or(Value::Null, |blocks| blocks.iter().map(|block| block.field("content").clone()).collect());
    let a11y = a11y_result(&name, if raw.is_null() { &contents } else { raw });
    let output = a11y.text.or_else(|| {
        if a11y.events.is_some() && a11y.content.is_array() { return acp_output_text(&json!({ "content": a11y.content })); }
        if !raw.is_null() { return acp_output_text(raw); }
        blocks.map(|_| contents.as_array().into_iter().flatten().map(|content| content.text("text")).filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n"))
    });
    let mut artifacts = if raw.is_object() { browser_result_artifacts(raw) } else { Vec::new() };
    if (parsed.contains("trex_chrome") || a11y_tool_name(&parsed).as_deref() == Some("screenshot")) && status != ToolStatus::Error {
        artifacts.extend(capture_preview_artifacts(raw.field("content")));
    }
    let mut item = ToolItem {
        id, name,
        input: before.filter(|_| !truthy(update.field("rawInput"))).map_or(input, |before| before.input.clone()),
        status: before.filter(|_| !failed && !truthy(update.field("status"))).map_or(status, |before| before.status),
        output: output.or_else(|| before.and_then(|before| before.output.clone())),
        a11y_events: a11y.events.or_else(|| before.and_then(|before| before.a11y_events.clone())),
        // Como en el motor anterior, cada novedad rehace la herramienta y pierde la hora en que apareció.
        patch: None, change_stats: None, artifacts: Some(artifacts), at: None,
    };
    if item.status == ToolStatus::Done { confirm_tasks(&mut item, update, before.map(|before| &before.input)); }
    match at { Some(at) => items[at] = ChatItem::Tool(item), None => items.push(ChatItem::Tool(item)) }
}

/// Un servidor puede cambiar el nombre de la herramienta por un título amable, pero lo que devuelve la de Trex sigue siendo la
/// lista exacta que aceptó. Sin esa confirmación no es la lista del chat, aunque se llame como ella.
fn confirm_tasks(item: &mut ToolItem, update: &Json, before: Option<&Json>) {
    let raw = update.field("rawOutput");
    let accepted = parse_task_plan(raw.field("structuredContent")).cloned().or_else(|| {
        let blocks = raw.list("content").iter().chain(update.list("content").iter().map(|block| block.field("content")));
        blocks.filter(|block| block.text("type") == "text").find_map(|block| parse_task_plan(&parse(block.text("text"))?).cloned())
    });
    let asked = record(update.field("rawInput")).or(before).cloned().map(Value::Object);
    let asked = asked.as_ref().and_then(parse_task_plan);
    match accepted {
        Some(plan) if item.name == "TodoWrite" || asked.is_some_and(|asked| plan_input(asked) == plan_input(&plan)) => {
            (item.name, item.input) = ("TodoWrite".into(), plan_input(&plan));
        }
        _ if item.name == "TodoWrite" => item.name = TASK_TOOL.into(),
        _ => {}
    }
}

/// El plan del propio Antigravity: una sola lista por turno, que se cambia entera.
pub(super) fn acp_plan(items: &mut Vec<ChatItem>, update: &Json, scope: &str) {
    let steps: Vec<(&str, &str)> = update.list("entries").iter().map(|entry| (entry.text("content"), entry.text("status"))).collect();
    let plan: Vec<Value> = steps.iter().map(|(step, status)| json!({ "step": step, "status": status })).collect();
    if parse_task_plan(&json!({ "plan": plan })).is_none() { return; }
    let item = ChatItem::Tool(ToolItem {
        id: format!("acp:{scope}:plan"), name: "TodoWrite".into(), input: todos(steps.into_iter()), status: ToolStatus::Done, output: Some("Plan actualizado".into()),
        patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None,
    });
    match items.iter_mut().find(|known| known.id() == item.id()) { Some(known) => *known = item, None => items.push(item) }
}
