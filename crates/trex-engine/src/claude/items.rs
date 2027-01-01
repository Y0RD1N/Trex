//! Los mensajes de Claude Code (textos, herramientas y sus resultados) como elementos del chat. De
//! `src/claudeChat.ts`.
use std::collections::HashMap;

use serde_json::{json, Value};

use super::protocol::patch_lines;
use crate::chat::describe::a11y_result;
use crate::chat::references::{capture_result, without_image_labels};
use crate::chat::tasks::task_tool_input;
use crate::chat::{result_text, ChatItem, TextItem, Tone, ToolItem, ToolStatus, UserItem};
use crate::coordination::without_notes;
use crate::json::{list, record, text, Fields, Json};
use crate::launch::accessibility::{A11Y_SCREENSHOT_TOOL, A11Y_SERVER};
use crate::launch::browser::{browser_result_artifacts, browser_tool_result_text};
use crate::text::trim;

/// El hilo al que se le aplican los mensajes.
pub(super) struct Timeline<'a> {
    items: &'a mut Vec<ChatItem>,
    /// Dónde está cada herramienta, solo al leer un historial. En directo se busca desde el final, que es donde
    /// está; en un historial cada herramienta nueva recorrería el hilo entero, y uno largo tardaría en abrirse.
    tools: Option<HashMap<String, usize>>,
}

impl<'a> Timeline<'a> {
    pub(super) fn live(items: &'a mut Vec<ChatItem>) -> Self { Self { items, tools: None } }

    /// Para reconstruir un historial desde cero: `items` empieza vacío.
    pub(super) fn history(items: &'a mut Vec<ChatItem>) -> Self { Self { items, tools: Some(HashMap::new()) } }

    pub(super) fn items(&mut self) -> &mut Vec<ChatItem> { self.items }

    fn is_history(&self) -> bool { self.tools.is_some() }

    fn tool(&mut self, id: &str) -> Option<&mut ToolItem> {
        let at = match &self.tools {
            Some(tools) => tools.get(id).copied(),
            None => self.items.iter().rposition(|item| item.as_tool().is_some_and(|tool| tool.id == id)),
        }?;
        match &mut self.items[at] { ChatItem::Tool(tool) => Some(tool), _ => None }
    }

    /// Una herramienta que empieza a escribirse o que ya está entera: se completa la que había o va al final.
    pub(super) fn tool_use(&mut self, block: &Json) {
        let (id, name) = (block.text("id"), block.text("name"));
        let input = block.record("input").cloned().unwrap_or_default();
        if let Some(tool) = self.tool(id) {
            if !name.is_empty() { tool.name = name.into(); }
            if !input.is_empty() { tool.input = input; }
            return;
        }
        if let Some(tools) = &mut self.tools { tools.insert(id.into(), self.items.len()); }
        self.items.push(ChatItem::Tool(ToolItem { id: id.into(), name: if name.is_empty() { "Herramienta" } else { name }.into(), input, status: ToolStatus::Running,
            output: None, patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None }));
    }

    /// Un mensaje entero del asistente. Completa los textos que llegaron por partes y añade los demás.
    pub(super) fn assistant(&mut self, message: &Value) {
        let message_id = match message.text("id") { "" => format!("m-{}", self.items.len()), id => id.to_string() };
        for (index, block) in message.list("content").iter().enumerate() {
            let kind = block.text("type");
            if let ("tool_use", Some(block)) = (kind, record(block)) { self.tool_use(block); }
            if !matches!(kind, "text" | "thinking") { continue; }
            let value = block.text(kind);
            if let Some(text) = self.unfinished(kind, &message_id) {
                if !value.is_empty() { text.text = value.into(); }
                text.done = true;
            } else if !trim(value).is_empty() {
                let id = format!("{message_id}:{kind}:{index}:{}", self.items.len());
                self.items.push(text_item(kind, TextItem { id, message_id: message_id.clone(), text: value.into(), done: true }));
            }
        }
    }

    /// El último texto de ese mensaje que sigue llegando por partes. En un historial no hay ninguno.
    fn unfinished(&mut self, kind: &str, message_id: &str) -> Option<&mut TextItem> {
        if self.is_history() { return None; }
        self.items.iter_mut().rev().find_map(|item| match item {
            ChatItem::Text(text) if kind == "text" => Some(text),
            ChatItem::Thinking(text) if kind == "thinking" => Some(text),
            _ => None,
        }.filter(|text| !text.done && text.message_id == message_id))
    }

    /// Resultados de herramientas y mensajes de la persona. Es `true` si dice que la respuesta se detuvo.
    ///
    /// Lo que escribió la persona solo se añade desde un historial: en directo ya lo puso el chat al enviarlo.
    pub(super) fn user(&mut self, event: &Json) -> bool {
        let content = event.field("message").field("content");
        let whole = content.as_str().map(|text| json!([{ "type": "text", "text": text }]));
        let blocks: Vec<&Json> = list(whole.as_ref().unwrap_or(content)).iter().filter_map(record).collect();
        let result = event.record("tool_use_result").or_else(|| event.record("toolUseResult"));
        let (mut typed, mut images, mut interrupted) = (Vec::new(), 0, false);
        for block in without_image_labels(blocks) {
            let value = block.text("text");
            match block.text("type") {
                "tool_result" => self.tool_result(block, result),
                "text" if trim(value).starts_with("[Request interrupted by user") => {
                    interrupted = true;
                    let id = format!("n-{}-{}", self.items.len(), event.text("uuid"));
                    self.items.push(ChatItem::notice(id, Tone::Info, "Detenido. Puedes seguir escribiendo."));
                }
                "text" if self.is_history() && !hidden(value) => typed.push(without_notes(value)),
                "image" if self.is_history() => images += 1,
                _ => {}
            }
        }
        if !typed.is_empty() || images > 0 {
            let id = match event.text("uuid") { "" => format!("u-{}", self.items.len()), uuid => uuid.to_string() };
            self.items.push(ChatItem::User(UserItem { id, text: typed.join("\n\n"), images, previews: Vec::new(), provider_turn_id: None, from_queue: None, at: None }));
        }
        interrupted
    }

    /// `result` son los datos que el CLI manda aparte del texto: el parche de una edición, las respuestas…
    fn tool_result(&mut self, block: &Json, result: Option<&Json>) {
        let Some(tool) = self.tool(block.text("tool_use_id")) else { return };
        let (content, failed) = (block.field("content"), block.flag("is_error"));
        let answers = result.and_then(|result| result.record("answers"));
        let desktop = tool.name.starts_with("mcp__trex_desktop__");
        let captures = tool.name.starts_with("mcp__trex_chrome__") || tool.name == format!("mcp__{A11Y_SERVER}__{A11Y_SCREENSHOT_TOOL}");
        let a11y = a11y_result(&tool.name, content);
        tool.status = if failed { ToolStatus::Error } else { ToolStatus::Done };
        tool.output = Some(match answers {
            Some(answers) => answer_text(answers),
            None if desktop => browser_tool_result_text(content),
            None => result_text(&a11y.content),
        });
        if a11y.events.is_some() { tool.a11y_events = a11y.events; }
        let artifacts = if desktop { Some(browser_result_artifacts(&json!({ "content": content }))) } else if captures && !failed { capture_result(content) } else { None };
        if artifacts.is_some() { tool.artifacts = artifacts; }
        if let Some(patch) = result.and_then(|result| patch_lines(result.field("structuredPatch"))) { tool.patch = Some(patch); }
        if let Some(tasks) = task_tool_input(&tool.name, &tool.input).filter(|_| !failed) {
            (tool.name, tool.input) = ("TodoWrite".into(), tasks);
        } else if let Some(answers) = answers {
            // Las respuestas quedan junto a las preguntas para enseñarlas en el hilo.
            tool.input.insert("answers".into(), Value::Object(answers.clone()));
            let response = trim(result.map_or("", |result| result.text("response")));
            if !response.is_empty() { tool.input.insert("response".into(), json!(response)); }
        } else if result.is_some_and(|result| result.text("type") == "create") {
            tool.input.insert("changeKind".into(), json!("add"));
        }
    }
}

pub(super) fn text_item(kind: &str, text: TextItem) -> ChatItem { if kind == "thinking" { ChatItem::Thinking(text) } else { ChatItem::Text(text) } }

fn answer_text(answers: &Json) -> String {
    answers.iter().map(|(question, answer)| format!("{question}\n→ {}", text(answer))).collect::<Vec<_>>().join("\n\n")
}

/// Mensajes internos del CLI que no escribió la persona (etiquetas, avisos).
fn hidden(value: &str) -> bool {
    let value = trim(value);
    value.is_empty() || value.starts_with('<') || value.starts_with("Caveat:")
}
