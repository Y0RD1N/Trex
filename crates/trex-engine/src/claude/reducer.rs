//! Lo que cuenta Claude Code, aplicado al estado del chat. De `chatReducer` (`src/claudeChat.ts`).
use std::collections::HashSet;

use serde_json::Value;

use super::items::{text_item, Timeline};
use super::protocol::{parse_context_usage, parse_models, PERMISSION_MODES};
use crate::chat::commands::{parse_claude_agents, parse_claude_commands, parse_claude_skills};
use crate::chat::format::format_clock;
use crate::chat::plan_usage::{claude_rate_limit_usage, parse_claude_usage};
use crate::chat::times::stamp_items;
use crate::chat::token_usage::{add_api_usage, claude_api_usage, ApiUsage};
use crate::chat::{
    add_notice, finalize, BaseAction, ChatItem, ChatState, CompletionStatus, ContextUsage, Decision, PermissionItem, Stream, TextItem, Tone, ToolStatus, TurnItem,
};
use crate::json::{list, stringify, text, truthy, Fields, Json};
use crate::text::parse_date;

/// Lo que le pasa a un chat de Claude Code, además de lo común a todos.
#[derive(Debug, Clone, PartialEq)]
pub enum ClaudeAction<'a> {
    Base(BaseAction),
    /// Un evento del CLI.
    Line { event: &'a Value, now: u64 },
    /// Las entradas guardadas de la conversación.
    History(&'a [Value]),
    /// Respuesta a `initialize`: lo que ofrece esta sesión.
    Catalog { models: &'a Value, permission_mode: Option<&'a str>, commands: &'a Value, agents: &'a Value, fast_state: &'a Value },
    Skills(&'a Value),
    SendFailed { id: &'a str, message: &'a str },
    /// El modelo y el esfuerzo que usa de verdad.
    Applied { model: &'a str, effort: &'a str },
    /// Respuesta a `get_context_usage`: lo mismo que muestra `/context`.
    Context(&'a Value),
    /// Respuesta a `get_usage`: el uso del plan de la cuenta, como en `/usage`.
    Plan(&'a Value),
    /// El CLI rechazó el modo elegido: se vuelve al anterior.
    ModeRejected { permission_mode: Option<String>, mode_choice: Option<String>, message: &'a str },
}

impl From<BaseAction> for ClaudeAction<'_> { fn from(action: BaseAction) -> Self { Self::Base(action) } }

fn filled(value: &str) -> Option<String> { (!value.is_empty()).then(|| value.to_string()) }

/// Un dato vacío no borra el que había.
fn set(slot: &mut Option<String>, value: &str) { if !value.is_empty() { *slot = Some(value.to_string()); } }
fn set_list<T>(slot: &mut Vec<T>, value: Vec<T>) { if !value.is_empty() { *slot = value; } }

fn ids(value: &Value) -> Vec<String> { list(value).iter().map(text).filter_map(filled).collect() }

fn ids_json(ids: &[String]) -> String { serde_json::to_string(ids).unwrap_or_default() }

impl ChatState {
    /// Aplica lo que pasó y le pone la hora.
    pub fn apply_claude_timed(&mut self, action: ClaudeAction, now: u64) {
        let history = matches!(action, ClaudeAction::History(_));
        self.with_times(now, history, |state| state.apply_claude(action));
    }

    pub fn apply_claude(&mut self, action: ClaudeAction) {
        match action {
            ClaudeAction::Base(action) => self.apply(action),
            ClaudeAction::Line { event, now } => self.claude_event(event, now),
            ClaudeAction::History(entries) => self.load_claude_history(entries),
            ClaudeAction::Catalog { models, permission_mode, commands, agents, fast_state } => {
                set_list(&mut self.models, parse_models(models));
                set_list(&mut self.commands, parse_claude_commands(commands));
                set_list(&mut self.agents, parse_claude_agents(agents));
                if self.permission_mode.is_none() { self.permission_mode = permission_mode.filter(|mode| PERMISSION_MODES.contains(mode)).map(str::to_string); }
                self.fast_state(fast_state, &Value::Null);
            }
            ClaudeAction::Skills(data) => self.skills = parse_claude_skills(data),
            ClaudeAction::SendFailed { id, message } => {
                self.last_completion = self.live_completion(&format!("send:{id}"), CompletionStatus::Failed, &[id.to_string()]);
                for ids in [&mut self.pending_message_ids, &mut self.active_message_ids] { ids.retain(|other| other != id); }
                self.pending_turns = self.pending_message_ids.len();
                if self.pending_turns == 0 { (self.turn_item_start, self.turn_started_at) = (None, None); }
                add_notice(&mut self.items, Tone::Error, message, "e");
            }
            ClaudeAction::Applied { model, effort } => { set(&mut self.model, model); set(&mut self.effort, effort); }
            ClaudeAction::Context(data) => if let Some(usage) = parse_context_usage(data) { self.usage = Some(usage); },
            ClaudeAction::Plan(data) => if let Some(plan) = parse_claude_usage(data) { self.plan = Some(plan); },
            ClaudeAction::ModeRejected { permission_mode, mode_choice, message } => {
                (self.permission_mode, self.mode_choice) = (permission_mode, mode_choice);
                add_notice(&mut self.items, Tone::Warn, message, "p");
            }
        }
    }

    // --- Eventos del CLI ------------------------------------------------------------

    fn claude_event(&mut self, event: &Value, now: u64) {
        // Los subagentes trabajan dentro de su herramienta Task: no se mezclan en el hilo.
        let Some(event) = event.as_object().filter(|event| !event.field("parent_tool_use_id").is_string()) else { return };
        match event.text("type") {
            "stream_event" => { self.consumed(event); self.claude_stream(event.field("event")); }
            "assistant" => { self.consumed(event); Timeline::live(&mut self.items).assistant(event.field("message")); }
            "user" => if Timeline::live(&mut self.items).user(event) {
                let stopped = if self.active_message_ids.is_empty() { self.pending_message_ids.iter().take(1).cloned().collect() } else { self.active_message_ids.clone() };
                self.last_completion = self.live_completion(&format!("claude:interrupted:{}", ids_json(&stopped)), CompletionStatus::Interrupted, &stopped);
            },
            "result" => {
                self.claude_result(event, now);
                self.fast_state(event.field("fast_mode_state"), event.field("fast_mode_disabled_reason"));
            }
            "system" => self.claude_system(event),
            "control_request" => self.claude_permission(event),
            "control_response" => {
                let response = event.field("response").field("response");
                let mode = response.text("mode");
                if response.field("still_queued").is_array() { self.queued_after_interrupt = Some(ids(response.field("still_queued"))); }
                else if PERMISSION_MODES.contains(&mode) { self.permission_mode = Some(mode.to_string()); }
            }
            "rate_limit_event" => {
                let empty = Json::new();
                let info = event.record("rate_limit_info").unwrap_or(&empty);
                self.plan = claude_rate_limit_usage(self.plan.as_ref(), info);
                if matches!(info.field("status").as_str(), None | Some("allowed" | "allowed_warning")) { return; }
                let message = match info.number("resetsAt") {
                    Some(reset) => format!("Alcanzaste el límite de uso. Se restablece a las {}.", format_clock((reset * 1000.0) as u64)),
                    None => "Alcanzaste el límite de uso de tu cuenta.".to_string(),
                };
                add_notice(&mut self.items, Tone::Warn, &message, "r");
            }
            _ => {}
        }
    }

    /// Los envíos que ya está contestando: el CLI dice cuáles juntó en esta respuesta.
    fn consumed(&mut self, event: &Json) {
        for id in ids(event.field("user_message_uuids")).into_iter().chain(filled(event.text("user_message_uuid"))) {
            if self.pending_message_ids.contains(&id) && !self.active_message_ids.contains(&id) { self.active_message_ids.push(id); }
        }
    }

    fn claude_system(&mut self, event: &Json) {
        let mode = event.text("permissionMode");
        match event.text("subtype") {
            "commands_changed" if event.field("commands").is_array() => self.commands = parse_claude_commands(event.field("commands")),
            "init" => {
                set(&mut self.session_id, event.text("session_id"));
                set(&mut self.model, event.text("model"));
                set(&mut self.permission_mode, mode);
                self.fast_state(event.field("fast_mode_state"), event.field("fast_mode_disabled_reason"));
            }
            // El CLI cambia de modo por su cuenta (por ejemplo, al aprobar un plan): lo elegido pasa a ser ese modo.
            "status" if PERMISSION_MODES.contains(&mode) => {
                self.permission_mode = Some(mode.to_string());
                if self.mode_choice.as_ref().is_some_and(|choice| !choice.is_empty()) { self.mode_choice = Some(mode.to_string()); }
            }
            "compact_boundary" => self.items.push(ChatItem::notice(format!("c-{}", self.items.len()), Tone::Info, "Conversación resumida para liberar contexto.")),
            _ => {}
        }
    }

    fn claude_permission(&mut self, event: &Json) {
        let (id, request) = (event.text("request_id"), event.field("request"));
        let known = || self.items.iter().any(|item| item.as_permission().is_some_and(|item| item.id == id));
        if request.text("subtype") != "can_use_tool" || id.is_empty() || known() { return; }
        self.items.push(ChatItem::Permission(PermissionItem { id: id.into(), tool_name: filled(request.text("tool_name")).unwrap_or_else(|| "Herramienta".into()),
            tool_use_id: filled(request.text("tool_use_id")), input: request.record("input").cloned().unwrap_or_default(), description: request.text("description").into(),
            suggestions: request.list("permission_suggestions").to_vec(), state: Decision::Pending, patch: None, request: None }));
    }

    /// Un trozo de la respuesta que se está escribiendo.
    fn claude_stream(&mut self, event: &Value) {
        if event.text("type") == "message_start" {
            let message = event.field("message");
            self.live_usage(message.field("usage"));
            self.stream = Stream { message_id: filled(message.text("id")), ..Stream::default() };
            return;
        }
        let Some(message_id) = self.stream.message_id.clone() else { return };
        let Some(index) = event.number("index").filter(|index| *index >= 0.0).map(|index| index as u32) else { return };
        match (event.text("type"), event.field("content_block"), event.field("delta")) {
            ("content_block_start", block, _) => {
                let kind = block.text("type");
                let id = match (kind, block.as_object()) {
                    ("tool_use", Some(block)) => { Timeline::live(&mut self.items).tool_use(block); block.text("id").to_string() }
                    ("text" | "thinking", _) => {
                        let id = format!("{message_id}:{kind}:{index}");
                        self.items.push(text_item(kind, TextItem { id: id.clone(), message_id, text: block.text(kind).into(), done: false }));
                        id
                    }
                    _ => return,
                };
                self.stream.blocks.insert(index, id);
            }
            ("content_block_delta", _, delta) => {
                let piece = match delta.text("type") { "text_delta" => delta.text("text"), "thinking_delta" => delta.text("thinking"), _ => "" };
                let Some(id) = self.stream.blocks.get(&index).filter(|id| !id.is_empty()) else { return };
                let current = self.items.iter_mut().rev().find(|item| item.id() == id);
                if let Some(ChatItem::Text(text) | ChatItem::Thinking(text)) = current { if !text.done { text.text.push_str(piece); } }
            }
            _ => {}
        }
    }

    /// Contexto de la petición que empieza: todo lo que entra al modelo, venga o no de la caché.
    fn live_usage(&mut self, raw: &Value) {
        let used: f64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().filter_map(|key| raw.number(key)).sum();
        if used != 0.0 { self.usage.get_or_insert_with(ContextUsage::default).used = used as u64; }
    }

    // --- Fin de una respuesta ---------------------------------------------------------

    fn claude_result(&mut self, event: &Json, now: u64) {
        let (uuid, merged) = (event.text("uuid"), !event.list("user_message_uuids").is_empty());
        let referenced: Vec<String> = if merged { ids(event.field("user_message_uuids")) } else { filled(event.text("user_message_uuid")).into_iter().collect() };
        // Los CLI antiguos sin UUID tampoco pueden publicar dos éxitos por el mismo terminal. Sin identidad ni
        // atribución, una repetición idéntica cuenta como duplicada.
        let result_id = if !uuid.is_empty() { format!("claude:{uuid}") }
            else if !referenced.is_empty() { format!("claude:messages:{}", ids_json(&referenced)) }
            else { format!("claude:legacy:{}", stringify(event)) };
        if self.completed_turn_ids.contains(&result_id) { return; }
        let session_id = event.text("session_id");
        if !session_id.is_empty() && self.session_id.as_deref().is_some_and(|current| !current.is_empty() && current != session_id) { return; }

        let subtype = event.text("subtype");
        let interrupted = matches!(subtype, "error_during_execution" | "interrupted" | "cancelled" | "canceled");
        let failed = !interrupted && (subtype != "success" || event.flag("is_error") || !event.list("errors").is_empty() || truthy(event.field("error")));
        let pending = self.still_pending(event, interrupted);
        let consumed: Vec<String> = self.pending_message_ids.iter().filter(|id| !pending.contains(id)).cloned().collect();
        // Un terminal atrasado no cierra la respuesta que se está escribiendo ahora.
        let active = &self.active_message_ids;
        let late = consumed.is_empty() || !active.is_empty() && !consumed.iter().any(|id| active.contains(id));
        if !referenced.is_empty() && late { return; }

        finalize(&mut self.items);
        for item in &mut self.items {
            match item {
                ChatItem::Tool(tool) if tool.status == ToolStatus::Running => tool.status = if interrupted || failed { ToolStatus::Error } else { ToolStatus::Done },
                ChatItem::Permission(permission) if permission.state == Decision::Pending => permission.state = Decision::Denied,
                _ => {}
            }
        }
        // Lo que gastó esta respuesta, también si se detuvo o falló.
        let usage = claude_api_usage(event.field("usage"));
        if failed {
            let message = match event.text("result") { "" => ids(event.field("errors")).join("\n"), result => result.to_string() };
            add_notice(&mut self.items, Tone::Error, if message.is_empty() { "Claude no pudo completar la respuesta." } else { &message }, "e");
        } else if let Some(started_at) = self.turn_started_at.filter(|_| !interrupted && !consumed.is_empty()) {
            let id = if uuid.is_empty() { format!("t-{}", self.items.len()) } else { format!("t-{uuid}") };
            let duration_ms = event.number("duration_ms").map_or_else(|| now.saturating_sub(started_at), |ms| ms as u64);
            self.items.push(ChatItem::Turn(TurnItem { id, duration_ms, diff: None, started_at: Some(started_at), ended_at: Some(now), usage: usage.clone() }));
        }
        let status = if interrupted { CompletionStatus::Interrupted } else if failed { CompletionStatus::Failed } else { CompletionStatus::Completed };
        self.last_completion = self.live_completion(&result_id, status, &consumed);
        self.pending_turns = pending.len();
        self.pending_message_ids = pending;
        self.active_message_ids.clear();
        self.queued_after_interrupt = None;
        self.completed_turn_ids.push(result_id);
        let waiting = self.pending_turns > 0;
        (self.turn_item_start, self.turn_started_at) = (waiting.then_some(self.items.len()), waiting.then_some(now));
        self.stream = Stream::default();
        self.cost_usd = event.number("total_cost_usd").or(self.cost_usd);
        self.api_usage = add_api_usage(self.api_usage.as_ref(), usage.as_ref());
        set(&mut self.session_id, session_id);
    }

    /// Los envíos que siguen esperando tras este resultado.
    fn still_pending(&self, event: &Json, interrupted: bool) -> Vec<String> {
        let pending = &self.pending_message_ids;
        let keep = |keep: &dyn Fn(&String) -> bool| pending.iter().filter(|id| keep(id)).cloned().collect();
        if let Some(queued) = self.queued_after_interrupt.as_ref().filter(|_| interrupted) { return keep(&|id| queued.contains(id)); }
        let merged = event.list("user_message_uuids");
        if !merged.is_empty() { return keep(&|id| !merged.iter().any(|consumed| consumed == id)); }
        let echoed = event.text("user_message_uuid");
        let consumed = if echoed.is_empty() { self.active_message_ids.clone() } else { vec![echoed.to_string()] };
        let after = if !consumed.is_empty() {
            // Los CLI anteriores solo nombran el último mensaje de los que juntaron.
            consumed.iter().filter_map(|id| pending.iter().position(|other| other == id)).max().map_or(0, |last| last + 1)
        } else if let Some(queued) = event.number("queued_turn_count").filter(|count| *count >= 0.0 && count.fract() == 0.0) {
            pending.len().saturating_sub(queued as usize)
        } else {
            pending.len().min(1)
        };
        pending[after..].to_vec()
    }

    // --- Historial ----------------------------------------------------------------------

    /// Reproduce la conversación guardada. Sustituye un historial anterior en vez de repetirlo.
    fn load_claude_history(&mut self, entries: &[Value]) {
        let mut items = Vec::new();
        let mut timeline = Timeline::history(&mut items);
        let mut started_at = None;
        // Un mensaje se guarda una vez por bloque, con el mismo consumo en todas: cada id cuenta una vez.
        let (mut messages, mut seen): (Vec<(String, ApiUsage)>, HashSet<String>) = Default::default();
        let mut api_usage = None;
        for entry in entries.iter().filter_map(Value::as_object) {
            let at = parse_date(entry.text("timestamp"));
            let before = timeline.items().len();
            match entry.text("type") {
                "assistant" => {
                    let message = entry.field("message");
                    timeline.assistant(message);
                    let id = message.text("id");
                    if let Some(usage) = claude_api_usage(message.field("usage")).filter(|_| !id.is_empty()) {
                        match messages.iter_mut().find(|(known, _)| known == id) { Some((_, known)) => *known = usage, None => messages.push((id.to_string(), usage)) }
                    }
                    if message.text("stop_reason") == "end_turn" {
                        let mut turn_usage = None;
                        for (id, usage) in messages.drain(..) {
                            turn_usage = add_api_usage(turn_usage.as_ref(), Some(&usage));
                            if seen.insert(id) { api_usage = add_api_usage(api_usage.as_ref(), Some(&usage)); }
                        }
                        let items = timeline.items();
                        let mark = match entry.text("uuid") { "" => items.len().to_string(), uuid => uuid.to_string() };
                        let duration_ms = at.zip(started_at).map_or(0, |(end, start): (u64, u64)| end.saturating_sub(start));
                        items.push(ChatItem::Turn(TurnItem { id: format!("history-t-{mark}"), duration_ms, diff: None, started_at, ended_at: at, usage: turn_usage }));
                        started_at = None;
                    }
                }
                "user" => {
                    timeline.user(entry);
                    let items = timeline.items();
                    if items.len() > before && matches!(items.last(), Some(ChatItem::User(_))) { started_at = at; }
                }
                _ => {}
            }
            if let Some(at) = at { stamp_items(timeline.items(), before, at); }
        }
        // Una respuesta cortada antes de terminar también gastó.
        for (id, usage) in &messages { if !seen.contains(id) { api_usage = add_api_usage(api_usage.as_ref(), Some(usage)); } }
        // Una herramienta sin resultado quedó cortada al cerrar la sesión anterior.
        finalize(&mut items);
        for item in &mut items { if let ChatItem::Tool(tool) = item { if tool.status == ToolStatus::Running { tool.status = ToolStatus::Done; } } }
        let (count, before) = (items.len(), std::mem::replace(&mut self.history_count, items.len()));
        items.extend(self.items.drain(..).skip(before));
        self.items = items;
        if api_usage.is_some() { self.api_usage = api_usage; }
        self.turn_item_start = self.turn_item_start.map(|start| (start + count).saturating_sub(before));
    }

    // --- Velocidad ------------------------------------------------------------------------

    /// Velocidad que informa el CLI. Si se pidió la rápida y no puede usarse, se explica por qué y se vuelve a la
    /// estándar; sin motivo, es que el modelo en uso no la admite y vuelve sola al elegir uno que sí.
    fn fast_state(&mut self, state: &Value, reason: &Value) {
        let state = text(state);
        if !matches!(state, "on" | "off" | "cooldown") { return; }
        match self.fast_choice {
            None => self.fast = state != "off",
            Some(true) if state == "cooldown" => add_notice(&mut self.items, Tone::Info,
                "Velocidad rápida en pausa por el límite de uso: mientras tanto se responde a la velocidad estándar.", "s"),
            Some(true) if state == "off" => if let Some(reason) = fast_unavailable(text(reason)) {
                (self.fast, self.fast_choice) = (false, Some(false));
                add_notice(&mut self.items, Tone::Warn, reason, "s");
            },
            Some(_) => {}
        }
    }
}

/// Por qué Claude Code no puede usar la velocidad rápida (`fast_mode_disabled_reason`).
fn fast_unavailable(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "free" => "La velocidad rápida requiere una suscripción de pago.",
        "preference" => "Tu organización desactivó la velocidad rápida.",
        "extra_usage_disabled" => "La velocidad rápida se cobra como uso extra: actívalo en la configuración de tu cuenta de Claude.",
        "network_error" => "No se pudo comprobar la velocidad rápida por un problema de conexión.",
        "not_first_party" => "La velocidad rápida solo está disponible con la API de Anthropic.",
        "disabled_by_env" => "La velocidad rápida está desactivada en este equipo.",
        "model_not_allowed" => "Tu organización no permite este modelo con velocidad rápida.",
        "unknown" => "La velocidad rápida no está disponible ahora mismo.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{diff_stats, pending_permissions, DiffKind, QueuedRead};
    use serde_json::json;

    fn chat() -> ChatState { ChatState::new(None, None, None, None) }
    fn kinds(state: &ChatState) -> Vec<&'static str> {
        state.items.iter().map(|item| match item {
            ChatItem::User(_) => "user", ChatItem::Text(_) => "text", ChatItem::Thinking(_) => "thinking", ChatItem::Tool(_) => "tool",
            ChatItem::Permission(_) => "permission", ChatItem::Notice(_) => "notice", ChatItem::Turn(_) => "turn",
        }).collect()
    }
    fn item_ids(state: &ChatState) -> Vec<&str> { state.items.iter().map(ChatItem::id).collect() }
    fn said(item: &ChatItem) -> &str {
        match item { ChatItem::Text(item) | ChatItem::Thinking(item) => &item.text, ChatItem::User(item) => &item.text, ChatItem::Notice(item) => &item.text, _ => "" }
    }
    fn tools(state: &ChatState) -> Vec<&crate::chat::ToolItem> { state.items.iter().filter_map(ChatItem::as_tool).collect() }
    fn notices(state: &ChatState) -> Vec<(Tone, &str)> { state.items.iter().filter_map(|item| if let ChatItem::Notice(notice) = item { Some((notice.tone, notice.text.as_str())) } else { None }).collect() }
    fn turns(state: &ChatState) -> Vec<&TurnItem> { state.items.iter().filter_map(|item| if let ChatItem::Turn(turn) = item { Some(turn) } else { None }).collect() }

    /// Pasos encadenados. Un rasgo, porque las pruebas de Codex dan los suyos al mismo tipo.
    trait Steps {
        fn sent(self, id: &str, now: u64) -> Self;
        fn does(self, action: BaseAction) -> Self;
        fn at(self, now: u64, event: Value) -> Self;
        fn line(self, event: Value) -> Self;
        fn stream(self, event: Value) -> Self;
        fn history(self, entries: Value) -> Self;
        fn catalog(self, models: Value, mode: Option<&str>, fast: Value) -> Self;
        fn applied(self, model: &str, effort: &str) -> Self;
    }
    impl Steps for ChatState {
        fn sent(mut self, id: &str, now: u64) -> Self { self.apply(BaseAction::Send { id: id.into(), text: id.into(), previews: Vec::new(), now }); self }
        fn does(mut self, action: BaseAction) -> Self { self.apply(action); self }
        fn at(mut self, now: u64, event: Value) -> Self { self.apply_claude(ClaudeAction::Line { event: &event, now }); self }
        fn line(self, event: Value) -> Self { self.at(1000, event) }
        fn stream(self, event: Value) -> Self { self.line(json!({ "type": "stream_event", "event": event, "parent_tool_use_id": null })) }
        fn history(mut self, entries: Value) -> Self { self.apply_claude(ClaudeAction::History(list(&entries))); self }
        fn catalog(mut self, models: Value, mode: Option<&str>, fast: Value) -> Self {
            self.apply_claude(ClaudeAction::Catalog { models: &models, permission_mode: mode, commands: &Value::Null, agents: &Value::Null, fast_state: &fast });
            self
        }
        fn applied(mut self, model: &str, effort: &str) -> Self { self.apply_claude(ClaudeAction::Applied { model, effort }); self }
    }

    fn assistant(id: &str, content: Value) -> Value { json!({ "type": "assistant", "message": { "id": id, "content": content } }) }
    fn tool_result(id: &str, content: Value) -> Value { json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": content }] } }) }

    #[test]
    fn streamed_text_grows_in_place_and_the_whole_message_does_not_repeat_it() {
        let state = chat().sent("u1", 0)
            .line(json!({ "type": "system", "subtype": "init", "session_id": "s-1", "model": "claude-opus-5-5", "permissionMode": "default" }))
            .stream(json!({ "type": "message_start", "message": { "id": "m1" } }))
            .stream(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }))
            .stream(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Ho" } }))
            .stream(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "la" } }));
        assert_eq!((kinds(&state), said(&state.items[1])), (vec!["user", "text"], "Hola"));
        assert!(matches!(&state.items[1], ChatItem::Text(text) if !text.done && text.id == "m1:text:0"));
        assert_eq!((state.pending_turns, state.session_id.as_deref()), (1, Some("s-1")));
        let done = state.line(assistant("m1", json!([{ "type": "text", "text": "Hola." }]))).stream(json!({ "type": "message_stop" }))
            .at(2000, json!({ "type": "result", "subtype": "success", "is_error": false, "duration_ms": 1652, "total_cost_usd": 0.002, "session_id": "s-1" }));
        assert_eq!((kinds(&done), said(&done.items[1])), (vec!["user", "text", "turn"], "Hola."));
        assert_eq!((turns(&done)[0].duration_ms, turns(&done)[0].started_at, turns(&done)[0].ended_at), (1652, Some(0), Some(2000)));
        assert_eq!((done.pending_turns, done.cost_usd), (0, Some(0.002)));
    }

    #[test]
    fn split_blocks_of_one_message_keep_their_identity() {
        let blocks = [(0, json!({ "type": "thinking", "thinking": "Razono" })), (1, json!({ "type": "text", "text": "Parte A" })), (3, json!({ "type": "text", "text": "Parte B" }))];
        let mut state = chat().sent("u1", 0).stream(json!({ "type": "message_start", "message": { "id": "m1" } }));
        for (index, block) in &blocks {
            state = state.stream(json!({ "type": "content_block_start", "index": index, "content_block": block })).line(assistant("m1", json!([block])));
        }
        assert_eq!(item_ids(&state), ["u1", "m1:thinking:0", "m1:text:1", "m1:text:3"]);
        assert_eq!(state.items.iter().map(said).collect::<Vec<_>>(), ["u1", "Razono", "Parte A", "Parte B"]);
        // En el historial llegan enteros, uno por entrada: su id lleva además la posición.
        let entry = |at: usize, stop: Value| json!({ "type": "assistant", "uuid": format!("r-{at}"), "message": { "id": "m1", "content": [blocks[at].1], "stop_reason": stop } });
        let saved = chat().history(json!([{ "type": "user", "uuid": "n1", "message": { "content": "Planea" } }, entry(0, Value::Null), entry(1, Value::Null), entry(2, json!("end_turn"))]));
        assert_eq!(item_ids(&saved), ["n1", "m1:thinking:0:1", "m1:text:0:2", "m1:text:0:3", "history-t-r-2"]);
        assert_eq!(saved.history_count, 5);
    }

    #[test]
    fn a_result_closes_every_message_claude_merged_into_the_turn() {
        let state = chat().sent("u1", 0).sent("u2", 100)
            .line(json!({ "type": "assistant", "user_message_uuid": "u2", "user_message_uuids": ["u1", "u2"], "message": { "id": "m", "content": [{ "type": "text", "text": "Listo" }] } }));
        assert_eq!(state.active_message_ids, ["u1", "u2"]);
        let state = state.at(18000, json!({ "type": "result", "uuid": "merged", "subtype": "success", "user_message_uuid": "u2", "user_message_uuids": ["u1", "u2"], "queued_turn_count": 0, "duration_ms": 18000 }));
        assert_eq!((state.pending_turns, state.turn_started_at, state.active_message_ids.len()), (0, None, 0));
        let completion = state.last_completion.unwrap();
        assert_eq!((completion.id.as_str(), completion.status, completion.message_ids.join(" "), completion.item_ids.join(" ")),
            ("claude:merged", CompletionStatus::Completed, "u1 u2".to_string(), "m:text:0:2".to_string()));
    }

    #[test]
    fn a_merged_result_keeps_a_newer_message_waiting_and_ignores_its_repetition() {
        let result = json!({ "type": "result", "uuid": "r1", "subtype": "success", "user_message_uuids": ["u1", "u2"], "queued_turn_count": 0 });
        let queued = chat().sent("u1", 0).sent("u2", 100).sent("u3", 200).at(1000, result.clone()).at(1100, result);
        assert_eq!((queued.pending_turns, queued.pending_message_ids.join(" "), queued.turn_started_at), (1, "u3".to_string(), Some(1000)));
        assert_eq!((turns(&queued).len(), queued.turn_item_start), (1, Some(4)));
        assert_eq!(queued.at(2000, json!({ "type": "result", "uuid": "r2", "subtype": "success", "user_message_uuid": "u3" })).pending_turns, 0);
    }

    #[test]
    fn older_clis_close_merged_messages_with_what_they_report() {
        let messages = || chat().sent("u1", 0).sent("u2", 1);
        let result = |extra: Value| { let mut event = json!({ "type": "result", "subtype": "success" }); for (key, value) in extra.as_object().unwrap() { event[key] = value.clone(); } event };
        let acknowledged = messages().line(json!({ "type": "stream_event", "user_message_uuids": ["u1", "u2"], "event": { "type": "message_start", "message": { "id": "m" } } }));
        assert_eq!(acknowledged.line(result(json!({}))).pending_turns, 0);
        assert_eq!(messages().line(result(json!({ "queued_turn_count": 0 }))).pending_turns, 0);
        assert_eq!(messages().line(result(json!({ "queued_turn_count": 1 }))).pending_message_ids, ["u2"]);
        assert_eq!(messages().line(result(json!({ "user_message_uuid": "u2" }))).pending_turns, 0);
        assert_eq!(messages().line(result(json!({}))).pending_message_ids, ["u2"], "sin más datos, una respuesta por envío");
        // Sin identidad ni atribución, una repetición idéntica no cierra otro envío.
        assert_eq!(messages().line(result(json!({}))).line(result(json!({}))).pending_message_ids, ["u2"]);
    }

    #[test]
    fn a_late_result_does_not_close_the_answer_being_written() {
        let state = chat().sent("old", 0).does(BaseAction::CancelSend { id: "old".into() });
        assert_eq!((state.pending_turns, state.last_completion.as_ref().map(|last| last.status)), (0, Some(CompletionStatus::Interrupted)));
        let late = |id: &str| json!({ "type": "result", "uuid": format!("late-{id}"), "subtype": "success", "user_message_uuid": id });
        let state = state.line(late("old")).sent("new", 3).line(late("other"));
        assert_eq!((state.pending_message_ids.join(" "), turns(&state).len()), ("new".to_string(), 0));
        let state = state.line(json!({ "type": "assistant", "user_message_uuid": "new", "message": { "id": "m", "content": [] } })).sent("next", 4)
            .line(json!({ "type": "result", "uuid": "z", "subtype": "success", "user_message_uuids": ["next"] }));
        assert_eq!(state.pending_message_ids, ["new", "next"], "contesta a otro mensaje que el que se está escribiendo");
        let other = state.line(json!({ "type": "result", "uuid": "x", "subtype": "success", "session_id": "ajena" }));
        assert_eq!(other.session_id.as_deref(), Some("ajena"));
        let other = other.line(json!({ "type": "result", "uuid": "y", "subtype": "success", "session_id": "otra" }));
        assert_eq!(other.pending_message_ids, ["next"], "un resultado de otra conversación no cuenta");
    }

    #[test]
    fn late_interruptions_and_failed_sends_do_not_leave_the_chat_working() {
        let queued = chat().sent("u1", 0).sent("u2", 1)
            .line(json!({ "type": "result", "uuid": "interrupt", "subtype": "error_during_execution", "user_message_uuid": "u1" }))
            .line(json!({ "type": "control_response", "response": { "response": { "still_queued": ["u2"] } } }))
            .line(json!({ "type": "result", "uuid": "done", "subtype": "success", "user_message_uuids": ["u2"] }));
        assert_eq!((queued.pending_turns, queued.queued_after_interrupt), (0, None));
        let mut failed = chat().sent("failed", 0);
        failed.apply_claude(ClaudeAction::SendFailed { id: "failed", message: "No se pudo enviar" });
        assert_eq!((failed.pending_turns, failed.turn_started_at, failed.turn_item_start), (0, None, None));
        assert_eq!(notices(&failed), [(Tone::Error, "No se pudo enviar")]);
        assert_eq!(failed.last_completion.map(|last| (last.id, last.status)), Some(("send:failed".to_string(), CompletionStatus::Failed)));
    }

    #[test]
    fn an_interruption_keeps_the_messages_claude_still_has() {
        let state = chat().sent("u1", 0).sent("u2", 1).does(BaseAction::InterruptSend { id: "u1".into() })
            .line(json!({ "type": "control_response", "response": { "response": { "still_queued": ["u2"] } } }))
            .line(json!({ "type": "result", "uuid": "r", "subtype": "error_during_execution" }));
        assert_eq!((state.pending_message_ids.join(" "), kinds(&state)), ("u2".to_string(), vec!["user", "user"]));
    }

    #[test]
    fn tools_show_their_result_and_edits_keep_their_diff() {
        let mut result = tool_result("t1", json!("updated"));
        result["tool_use_result"] = json!({ "filePath": "/app/notes.txt", "originalFile": "x", "structuredPatch": [{ "lines": [" uno", "-dos", "+2"] }, { "lines": [" fin"] }] });
        let state = chat().sent("u1", 0)
            .line(assistant("m1", json!([{ "type": "tool_use", "id": "t1", "name": "Edit", "input": { "file_path": "/app/notes.txt", "old_string": "dos", "new_string": "2" } }])))
            .line(result);
        let tool = tools(&state)[0];
        assert_eq!((tool.status, tool.output.as_deref()), (ToolStatus::Done, Some("updated")));
        let patch = tool.patch.as_deref().unwrap();
        assert_eq!(patch.iter().map(|line| (line.kind, line.text.as_str())).collect::<Vec<_>>(),
            [(DiffKind::Ctx, "uno"), (DiffKind::Del, "dos"), (DiffKind::Add, "2"), (DiffKind::Gap, "…"), (DiffKind::Ctx, "fin")]);
        assert_eq!((diff_stats(Some(patch)).added, diff_stats(Some(patch)).removed), (1, 1));
        let mut created = tool_result("t2", json!([{ "type": "text", "text": "creado" }]));
        created["tool_use_result"] = json!({ "type": "create" });
        let state = state.line(assistant("m2", json!([{ "type": "tool_use", "id": "t2", "name": "Write", "input": { "content": "a" } }]))).line(created);
        assert_eq!((tools(&state)[1].input.text("changeKind"), tools(&state)[1].output.as_deref()), ("add", Some("creado")));
        assert_eq!(kinds(&state.line(tool_result("desconocida", json!("x")))), ["user", "tool", "tool"], "un resultado sin herramienta no añade nada");
    }

    #[test]
    fn a_tool_is_shown_while_its_input_is_still_being_written() {
        let state = chat().sent("u1", 0).stream(json!({ "type": "message_start", "message": { "id": "m1" } }))
            .stream(json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "tool_use", "id": "t1", "name": "Bash", "input": {} } }))
            .stream(json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": "{" } }));
        assert_eq!((tools(&state)[0].name.as_str(), tools(&state)[0].input.len(), state.stream.blocks.get(&1).map(String::as_str)), ("Bash", 0, Some("t1")));
        let state = state.line(assistant("m1", json!([{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }])));
        assert_eq!((tools(&state).len(), tools(&state)[0].input.text("command")), (1, "ls"));
    }

    #[test]
    fn an_accepted_task_list_looks_like_any_other() {
        const TASKS: &str = "mcp__trex_inbox__trex_update_tasks";
        let plan = json!({ "plan": [{ "step": "Revisar", "status": "in_progress" }, { "step": "Probar", "status": "pending" }] });
        let entries = [assistant("", json!([{ "type": "tool_use", "id": "t", "name": TASKS, "input": plan }])), tool_result("t", json!(plan.to_string()))];
        let pending = chat().line(entries[0].clone());
        assert_eq!(tools(&pending)[0].name, TASKS, "hasta que se acepta no es una lista");
        let mut rejected = tool_result("t", json!("Rejected"));
        rejected["message"]["content"][0]["is_error"] = json!(true);
        assert_eq!((tools(&pending.clone().line(rejected.clone()))[0].name.as_str(), tools(&pending.clone().line(rejected))[0].status), (TASKS, ToolStatus::Error));
        for state in [pending.line(entries[1].clone()), chat().history(json!(entries))] {
            assert_eq!((tools(&state)[0].name.as_str(), &tools(&state)[0].input["todos"][0]), ("TodoWrite", &json!({ "content": "Revisar", "status": "in_progress" })));
        }
    }

    #[test]
    fn captures_of_the_browser_are_attached_without_their_bytes() {
        let content = json!([{ "type": "text", "text": "Captura hecha." }, { "type": "image", "mimeType": "image/png", "data": "QUJDRA==" }]);
        let state = chat().history(json!([assistant("m1", json!([{ "type": "tool_use", "id": "t1", "name": "mcp__trex_chrome__screenshot", "input": { "tabId": 4 } }])), tool_result("t1", content.clone())]));
        let artifacts = tools(&state)[0].artifacts.as_deref().unwrap();
        assert_eq!((artifacts.len(), artifacts[0].text("kind")), (1, "capture"));
        assert!(!serde_json::to_string(&state).unwrap().contains("QUJDRA=="));
        let failed = json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": content, "is_error": true }] } });
        let state = chat().line(assistant("m1", json!([{ "type": "tool_use", "id": "t1", "name": "mcp__trex_chrome__screenshot", "input": {} }]))).line(failed);
        assert_eq!(tools(&state)[0].artifacts, None);
        let desktop = chat().line(assistant("m1", json!([{ "type": "tool_use", "id": "t1", "name": "mcp__trex_desktop__desktop_screenshot", "input": {} }]))).line(tool_result("t1", content));
        assert_eq!(tools(&desktop)[0].artifacts.as_deref(), Some(&[][..]));
        assert!(tools(&desktop)[0].output.as_deref().unwrap().contains("[Imagen de herramienta]"));
    }

    #[test]
    fn a_permission_waits_for_its_answer() {
        let ask = json!({ "type": "control_request", "request_id": "p1", "request": { "subtype": "can_use_tool", "tool_name": "Write", "input": { "file_path": "/app/a.txt", "content": "hola" },
            "description": "a.txt", "permission_suggestions": [{ "type": "setMode", "mode": "acceptEdits" }], "tool_use_id": "t1" } });
        let state = chat().sent("u1", 0).line(ask.clone()).line(ask);
        let waiting: Vec<_> = pending_permissions(&state.items).collect();
        assert_eq!((waiting.len(), waiting[0].tool_name.as_str(), waiting[0].tool_use_id.as_deref(), waiting[0].suggestions.len()), (1, "Write", Some("t1"), 1));
        let answered = state.does(BaseAction::Answer { id: "p1".into(), allowed: false });
        assert!(answered.items[1].as_permission().is_some_and(|permission| permission.state == Decision::Denied));
        let bare = chat().line(json!({ "type": "control_request", "request_id": "p2", "request": { "subtype": "can_use_tool" } }))
            .line(json!({ "type": "control_request", "request_id": "p3", "request": { "subtype": "otra" } })).line(json!({ "type": "control_request", "request": { "subtype": "can_use_tool" } }));
        assert_eq!(bare.items.iter().filter_map(ChatItem::as_permission).map(|item| (item.id.as_str(), item.tool_name.as_str())).collect::<Vec<_>>(), [("p2", "Herramienta")]);
    }

    #[test]
    fn an_interruption_stops_the_turn_without_reporting_an_error() {
        let state = chat().sent("u1", 0)
            .line(assistant("m1", json!([{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "sleep 10" } }])))
            .line(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "r-int", "response": { "still_queued": [] } } }))
            .line(json!({ "type": "user", "uuid": "x", "message": { "role": "user", "content": [{ "type": "text", "text": "[Request interrupted by user]" }] } }));
        assert_eq!(state.last_completion.as_ref().map(|last| (last.id.as_str(), last.item_ids.join(" "))), Some((r#"claude:interrupted:["u1"]"#, "t1".to_string())));
        let state = state.line(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true }));
        assert_eq!((state.pending_turns, tools(&state)[0].status, kinds(&state)), (0, ToolStatus::Error, vec!["user", "tool", "notice"]));
        assert_eq!((state.items[2].id(), notices(&state)), ("n-2-x", vec![(Tone::Info, "Detenido. Puedes seguir escribiendo.")]));
    }

    #[test]
    fn errors_of_the_api_and_usage_limits_are_shown() {
        let state = chat().sent("u1", 0)
            .line(json!({ "type": "result", "subtype": "success", "is_error": true, "result": "Invalid API key · Please run /login" }))
            .line(json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "rejected", "resetsAt": 1791701400 } }))
            .line(json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "allowed" } }));
        let shown = notices(&state);
        assert_eq!((shown.len(), shown[0], shown[1].0), (2, (Tone::Error, "Invalid API key · Please run /login"), Tone::Warn));
        assert!(shown[1].1.starts_with("Alcanzaste el límite de uso. Se restablece a las "));
        let state = chat().sent("u1", 0).line(json!({ "type": "result", "subtype": "error_max_turns", "errors": ["uno", 2, "dos"] })).sent("u2", 0)
            .line(json!({ "type": "result", "subtype": "success", "error": { "code": 1 } })).line(json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "rejected" } }));
        assert_eq!(notices(&state), [(Tone::Error, "uno\ndos"), (Tone::Error, "Claude no pudo completar la respuesta."), (Tone::Warn, "Alcanzaste el límite de uso de tu cuenta.")]);
    }

    #[test]
    fn subagents_stay_inside_their_task_and_the_mode_follows_the_cli() {
        let status = |mode: &str| json!({ "type": "system", "subtype": "status", "status": null, "permissionMode": mode });
        let state = chat().line(json!({ "type": "assistant", "parent_tool_use_id": "task-1", "message": { "id": "sub", "content": [{ "type": "text", "text": "interno" }] } })).line(status("acceptEdits"))
            .line(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "m", "response": { "mode": "plan" } } })).line(status("inventado"));
        assert_eq!((state.items.len(), state.permission_mode.as_deref(), state.mode_choice), (0, Some("plan"), None));
        // Al aprobar un plan el CLI cambia de modo: eso pasa a ser lo elegido para reanudar.
        let approved = chat().does(BaseAction::Mode("plan".into())).line(status("default"));
        assert_eq!((approved.permission_mode.as_deref(), approved.mode_choice.as_deref()), (Some("default"), Some("default")));
        assert_eq!(kinds(&chat().line(json!({ "type": "system", "subtype": "compact_boundary" }))), ["notice"]);
    }

    #[test]
    fn a_rejected_mode_goes_back_to_the_previous_one() {
        let mut state = ChatState::new(Some("acceptEdits"), None, None, None).does(BaseAction::Mode("bypassPermissions".into()));
        state.apply_claude(ClaudeAction::ModeRejected { permission_mode: Some("acceptEdits".into()), mode_choice: Some("acceptEdits".into()), message: "No se pudo cambiar el modo de permisos: no" });
        assert_eq!((state.permission_mode.as_deref(), state.mode_choice.as_deref()), (Some("acceptEdits"), Some("acceptEdits")));
        assert_eq!(notices(&state), [(Tone::Warn, "No se pudo cambiar el modo de permisos: no")]);
    }

    #[test]
    fn history_goes_before_new_messages_and_hides_internal_prompts() {
        let user = |id: &str, text: &str| json!({ "type": "user", "uuid": id, "message": { "role": "user", "content": text } });
        let state = chat().sent("new", 0).history(json!([
            user("u1", "arregla el sidebar"), user("u2", "<task-notification>x</task-notification>"), user("u2b", " Caveat: interno"), null,
            assistant("m1", json!([{ "type": "thinking", "thinking": "" }])), assistant("m1", json!([{ "type": "text", "text": "Hecho." }])),
            assistant("m2", json!([{ "type": "tool_use", "id": "t1", "name": "Read", "input": { "file_path": "/a" } }])), tool_result("t1", json!([{ "type": "text", "text": "1\tuno" }])),
            assistant("m3", json!([{ "type": "tool_use", "id": "t2", "name": "Bash", "input": { "command": "ls" } }])),
        ]));
        assert_eq!((kinds(&state), said(&state.items[0])), (vec!["user", "text", "tool", "tool", "user"], "arregla el sidebar"));
        assert_eq!((tools(&state)[0].output.as_deref(), tools(&state)[1].status), (Some("1\tuno"), ToolStatus::Done), "la que se cortó no queda en marcha");
        assert_eq!((state.items[4].id(), state.pending_turns, state.turn_item_start, state.last_completion.is_none()), ("new", 1, Some(5), true));
        let again = state.history(json!([user("u1", "arregla el sidebar")]));
        assert_eq!((item_ids(&again), again.turn_item_start), (vec!["u1", "new"], Some(2)));
        assert_eq!(chat().history(json!([])).items.len(), 0);
    }

    #[test]
    fn history_brings_back_images_answers_and_notes_as_they_were() {
        let state = chat().history(json!([{ "type": "user", "uuid": "h1", "message": { "role": "user", "content": [{ "type": "image" }, { "type": "text", "text": "mira" }] } }]));
        assert_eq!(serde_json::to_value(&state.items[0]).unwrap(), json!({ "kind": "user", "id": "h1", "text": "mira", "images": 1, "previews": [] }));
        // Las etiquetas de las imágenes son del transporte y no se enseñan.
        let images = [crate::chat::OutgoingImage { media_type: "image/png".into(), data: "AAAA".into() }, crate::chat::OutgoingImage { media_type: "image/jpeg".into(), data: "BBBB".into() }];
        let sent: Value = serde_json::from_str(&crate::claude::protocol::user_message_line("[Imagen 2] compárala con [Imagen 1].", &images, Some("u"))).unwrap();
        let state = chat().history(json!([sent]));
        assert!(matches!(&state.items[0], ChatItem::User(user) if user.text == "[Imagen 2] compárala con [Imagen 1]." && user.images == 2));
        let noted: Value = serde_json::from_str(&crate::claude::protocol::user_message_line("[Trex · otras sesiones de este proyecto]\n- aviso\n[/Trex]\n\nArregla el login", &[], Some("u"))).unwrap();
        assert_eq!(said(&chat().history(json!([noted])).items[0]), "Arregla el login");
    }

    #[test]
    fn history_restores_times_and_tokens_without_counting_a_message_twice() {
        let usage = json!({ "input_tokens": 5, "output_tokens": 50, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 0 });
        let block = |uuid: &str, second: &str, message: &str, text: &str, stop: Value| json!({ "type": "assistant", "uuid": uuid, "timestamp": format!("2026-11-01T10:00:{second}.000Z"),
            "message": { "id": message, "role": "assistant", "content": [{ "type": "text", "text": text }], "usage": usage, "stop_reason": stop } });
        let state = chat().history(json!([{ "type": "user", "uuid": "u", "timestamp": "2026-11-01T10:00:00.000Z", "message": { "role": "user", "content": "hola" } },
            block("a1", "05", "msg1", "Pienso", Value::Null), block("a2", "09", "msg1", "Listo", json!("end_turn")), block("a3", "10", "msg2", "Cortada", Value::Null)]));
        let turn = turns(&state)[0];
        let start = parse_date("2026-11-01T10:00:00.000Z");
        assert_eq!((turn.id.as_str(), turn.duration_ms, turn.started_at, turn.ended_at), ("history-t-a2", 9000, start, start.map(|at| at + 9000)));
        assert_eq!(turn.usage.as_ref().and_then(|usage| usage.total_tokens), Some(155));
        assert_eq!(state.api_usage.and_then(|usage| usage.total_tokens), Some(310), "una respuesta cortada también gastó");
        assert!(matches!(&state.items[0], ChatItem::User(user) if user.at == start));
    }

    #[test]
    fn a_response_records_its_tokens_and_the_total_accumulates() {
        let result = |uuid: &str| json!({ "type": "result", "subtype": "success", "uuid": uuid, "duration_ms": 5000, "session_id": "s",
            "usage": { "input_tokens": 12, "output_tokens": 300, "cache_read_input_tokens": 2000, "cache_creation_input_tokens": 0 } });
        let state = chat().sent("m1", 1_000_000).at(1_005_000, result("r1"));
        assert_eq!((turns(&state)[0].started_at, turns(&state)[0].ended_at), (Some(1_000_000), Some(1_005_000)));
        assert_eq!(turns(&state)[0].usage.as_ref().and_then(|usage| usage.total_tokens), Some(2312));
        let total = |state: &ChatState| state.api_usage.as_ref().and_then(|usage| usage.total_tokens);
        assert_eq!((total(&state), total(&state.clone().sent("m2", 0).at(1, result("r2")))), (Some(2312), Some(4624)));
    }

    #[test]
    fn the_process_closes_what_was_pending_when_it_exits() {
        let state = chat().does(BaseAction::Spawned).sent("u1", 0).line(json!({ "type": "control_request", "request_id": "p1", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": {} } }))
            .does(BaseAction::Stderr("Error: not logged in".into())).does(BaseAction::Exit(Some(1)));
        assert_eq!((state.exit_code, state.stderr.len(), state.pending_turns), (Some(1), 1, 0));
        assert!(pending_permissions(&state.items).next().is_none());
    }

    #[test]
    fn answered_questions_stay_in_the_thread() {
        let input = json!({ "questions": [{ "question": "¿Qué color prefieres?" }, { "question": "¿Qué tests?" }] });
        let mut answered = tool_result("q1", json!("Your questions have been answered"));
        answered["tool_use_result"] = json!({ "questions": input["questions"], "answers": { "¿Qué color prefieres?": "Azul", "¿Qué tests?": "Unitarios" }, "response": " Sin prisa " });
        let state = chat().sent("u1", 0).line(assistant("m1", json!([{ "type": "tool_use", "id": "q1", "name": "AskUserQuestion", "input": input }]))).line(answered);
        let tool = tools(&state)[0];
        assert_eq!(tool.output.as_deref(), Some("¿Qué color prefieres?\n→ Azul\n\n¿Qué tests?\n→ Unitarios"));
        assert_eq!((tool.input["answers"]["¿Qué color prefieres?"].as_str(), tool.input.text("response")), (Some("Azul"), "Sin prisa"));
    }

    #[test]
    fn the_plan_usage_follows_every_request() {
        let mut state = chat();
        let usage = json!({ "subscription_type": "pro", "rate_limits_available": true, "rate_limits": { "five_hour": { "utilization": 33, "resets_at": "2026-10-14T05:29:59.868379+00:00" },
            "seven_day": { "utilization": 71, "resets_at": "2026-10-16T22:59:59.868396+00:00" } } });
        state.apply_claude(ClaudeAction::Plan(&usage));
        let percents = |state: &ChatState| state.plan.iter().flat_map(|plan| &plan.windows).map(|window| (window.percent, window.resets_at)).collect::<Vec<_>>();
        assert_eq!((state.plan.as_ref().and_then(|plan| plan.plan.as_deref()), percents(&state).len()), (Some("Pro"), 2));
        let state = state.line(json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "allowed", "unifiedWindows": {
            "five_hour": { "utilization": 0.38, "resetsAt": 1791955800 }, "seven_day": { "utilization": 0.715, "resetsAt": 1792191600 } } } }));
        assert_eq!(percents(&state), [(38.0, Some(1_791_955_800_000)), (72.0, Some(1_792_191_600_000))]);
        assert_eq!(state.items.len(), 0);
        let mut unknown = state.clone();
        unknown.apply_claude(ClaudeAction::Plan(&json!({ "error": "x" })));
        assert_eq!(unknown.plan, state.plan, "una respuesta sin datos no borra lo que había");
    }

    #[test]
    fn model_and_effort_follow_the_cli_and_what_was_chosen() {
        let models = json!([{ "value": "fable", "resolvedModel": "claude-fable-5-1", "displayName": "Fable 5.1", "supportedEffortLevels": ["low", "max"] }]);
        let state = chat().catalog(models, Some("acceptEdits"), Value::Null).applied("claude-sonnet-5-5", "xhigh");
        assert_eq!((state.models.len(), state.permission_mode.as_deref()), (1, Some("acceptEdits")));
        assert_eq!((state.model.as_deref(), state.effort.as_deref(), &state.model_choice, &state.effort_choice), (Some("claude-sonnet-5-5"), Some("xhigh"), &None, &None));
        let state = state.does(BaseAction::Model("fable".into())).does(BaseAction::Effort("max".into())).applied("", "");
        assert_eq!((state.model.as_deref(), state.effort.as_deref(), state.model_choice.as_deref()), (Some("claude-fable-5-1"), Some("max"), Some("fable")));
        let state = state.catalog(json!([]), Some("inventado"), Value::Null);
        assert_eq!((state.models.len(), state.permission_mode.as_deref()), (1, Some("acceptEdits")), "un catálogo vacío no borra el que había");
        // Lo elegido antes de abrir el chat sobrevive al historial.
        let restored = ChatState::new(Some("plan"), Some("opus"), None, None).history(json!([]));
        assert_eq!((restored.model_choice.as_deref(), restored.mode_choice.as_deref()), (Some("opus"), Some("plan")));
    }

    #[test]
    fn the_catalogs_are_replaced_and_survive_a_new_conversation() {
        let mut state = chat();
        state.apply_claude(ClaudeAction::Skills(&json!([{ "name": "pdf", "description": "PDF" }])));
        let mut state = state.does(BaseAction::Reset);
        assert_eq!(state.skills[0].name, "pdf");
        state.apply_claude(ClaudeAction::Skills(&json!([])));
        assert!(state.skills.is_empty());
        let state = state.line(json!({ "type": "system", "subtype": "commands_changed", "commands": [{ "name": "new-skill", "description": "Nueva" }] }));
        assert_eq!(state.commands[0].name, "new-skill");
    }

    #[test]
    fn each_request_updates_what_the_context_uses() {
        let mut state = chat();
        state.apply_claude(ClaudeAction::Context(&json!({ "categories": [{ "name": "Skills", "tokens": 5289, "kind": "used" }], "totalTokens": 21335, "maxTokens": 1000000 })));
        let start = |usage: Value| json!({ "type": "message_start", "message": { "id": "m1", "usage": usage } });
        let state = state.stream(start(json!({ "input_tokens": 2, "cache_creation_input_tokens": 11891, "cache_read_input_tokens": 10073, "output_tokens": 1 })));
        assert_eq!(state.usage.as_ref().map(|usage| (usage.used, usage.window, usage.parts.len())), Some((21966, Some(1_000_000), 1)));
        let mut unknown = state.clone().stream(start(Value::Null));
        unknown.apply_claude(ClaudeAction::Context(&json!({ "error": "x" })));
        assert_eq!(unknown.usage, state.usage, "una respuesta sin datos no borra la medida");
        assert_eq!((chat().stream(start(Value::Null)).usage, state.does(BaseAction::Reset).usage), (None, None));
    }

    #[test]
    fn fast_mode_follows_what_the_cli_reports() {
        let models = json!([{ "value": "opus", "supportsFastMode": true }, { "value": "sonnet" }]);
        let result = |state: &str, reason: Value| json!({ "type": "result", "subtype": "success", "fast_mode_state": state, "fast_mode_disabled_reason": reason });
        // Antes de elegir nada informa «off» (pide activarlo en la sesión) y no se avisa de nada.
        let state = chat().catalog(models, None, json!("off"));
        assert!(!state.fast && state.models[0].fast.is_some() && state.models[1].fast.is_none());
        assert!(chat().catalog(json!([]), None, json!("cooldown")).fast);
        // Con un modelo sin velocidad rápida la apaga sin motivo: vuelve sola al cambiar de modelo.
        let state = state.does(BaseAction::Fast(true)).line(result("off", Value::Null));
        assert_eq!((state.fast, state.fast_choice, notices(&state).len()), (true, Some(true), 0));
        let state = state.line(result("cooldown", Value::Null));
        assert!(notices(&state)[0].1.contains("en pausa"));
        // Si la cuenta no puede usarla, se explica y se vuelve a la estándar.
        let state = state.line(result("off", json!("extra_usage_disabled")));
        assert_eq!((state.fast, state.fast_choice, notices(&state)[1].0), (false, Some(false), Tone::Warn));
        assert!(notices(&state)[1].1.contains("uso extra"));
    }

    #[test]
    fn messages_read_from_the_queue_do_not_open_a_turn() {
        let state = chat().sent("sent", 100).does(BaseAction::QueuedRead { messages: vec![QueuedRead { id: "queued".into(), text: "otro".into(), previews: Vec::new() }] })
            .at(200, json!({ "type": "result", "subtype": "success", "duration_ms": 100, "is_error": false }));
        assert_eq!((state.pending_turns, state.pending_message_ids.len(), kinds(&state)), (0, 0, vec!["user", "user", "turn"]));
    }
}
