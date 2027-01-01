//! Lo que cuenta Trex CLI, aplicado al estado del chat. De `trexReducer` (`src/trexChat.ts`).
use serde_json::Value;

use super::protocol::{filled, history_item, trex_tool_input, trex_tool_name, window_size, window_source};
use crate::chat::describe::a11y_result;
use crate::chat::models::current_model;
use crate::chat::references::capture_preview_artifacts;
use crate::chat::token_usage::{add_api_usage, read_api_usage, token_count};
use crate::chat::{finalize, BaseAction, ChatItem, ChatState, CompletionStatus, ContextUsage, Decision, ModelInfo, PermissionItem, ProcessState, ProviderRequest, TextItem,
    Tone, ToolItem, ToolStatus, TurnItem};
use crate::json::{stringify, truthy, Fields, Json};
use crate::launch::browser::{browser_artifacts, browser_result_artifacts};

/// Lo que le pasa a un chat de Trex CLI, además de lo común a todos.
#[derive(Debug, Clone, PartialEq)]
pub enum TrexAction<'a> {
    Base(BaseAction),
    /// Respuesta a `session/start` o `session/compact`: la conversación tal como la guarda el CLI.
    Ready { result: &'a Value, models: Vec<ModelInfo> },
    /// Un aviso del turno en curso.
    Event { method: &'a str, params: &'a Value, now: u64 },
    /// Respuesta a `session/usage`.
    Usage(&'a Value),
    /// Un mensaje que no salió bien.
    Failed { id: &'a str, message: &'a str, now: u64 },
}

impl From<BaseAction> for TrexAction<'_> { fn from(action: BaseAction) -> Self { Self::Base(action) } }

/// El texto o, si está vacío, otro.
fn or(value: &str, other: Option<&String>) -> Option<String> { if value.is_empty() { other.cloned() } else { Some(value.to_string()) } }

/// Un gasto conocido del que no se sabe cuánto ocupa en el contexto.
fn unmeasured(window: Option<u64>, total: Option<u64>) -> ContextUsage { ContextUsage { window, total, measured: Some(false), ..ContextUsage::default() } }

impl ChatState {
    /// Aplica lo que pasó y le pone la hora. Lo que se lee de un historial trae la suya.
    pub fn apply_trex_timed(&mut self, action: TrexAction, now: u64) {
        let history = matches!(action, TrexAction::Ready { .. });
        self.with_times(now, history, |state| state.apply_trex(action));
    }

    pub fn apply_trex(&mut self, action: TrexAction) {
        match action {
            TrexAction::Base(BaseAction::Model(model)) => {
                let before = self.selected_model();
                self.apply(BaseAction::Model(model));
                if self.selected_model() == before { return; }
                // Lo medido era de otro modelo.
                let window = self.known_window();
                self.usage = self.usage.take().map(|usage| ContextUsage { measured: Some(false), window, ..usage });
            }
            TrexAction::Base(action) => self.apply(action),
            TrexAction::Ready { result, models } => self.trex_ready(result, models),
            TrexAction::Event { method, params, now } => self.trex_event(method, params, now),
            TrexAction::Usage(result) => {
                if !self.is_session(result.field("sessionId")) { return; }
                let raw = result.field("usage");
                self.api_usage = read_api_usage(raw.field("apiUsage"));
                self.cost_usd = self.api_usage.as_ref().and_then(|usage| usage.cost_usd);
                self.usage = if raw.is_object() { Some(self.read_usage(raw, true, window_size(result.field("contextWindow")))) }
                    else { self.usage.take().map(|usage| ContextUsage { measured: Some(false), ..usage }) };
            }
            TrexAction::Failed { id, message, now } => {
                if self.is_pending(id) { self.finish_trex(id, CompletionStatus::Failed, &format!("failed:{id}"), message, now); }
            }
        }
    }

    fn is_session(&self, id: &Value) -> bool { id.as_str().is_some_and(|id| self.session_id.as_deref() == Some(id)) }

    fn is_pending(&self, id: &str) -> bool { self.pending_message_ids.iter().any(|pending| pending == id) }

    /// El modelo elegido o, si no se eligió ninguno, el que usa el CLI.
    fn selected_model(&self) -> Option<String> { self.model_choice.clone().or_else(|| self.model.clone()) }

    /// La ventana del modelo en uso, según el catálogo.
    fn known_window(&self) -> Option<u64> {
        current_model(&self.models, self.model.as_deref(), self.model_choice.as_deref()).and_then(|model| model.context_window)
    }

    /// La conversación guardada sustituye al hilo. Un mensaje enviado mientras arrancaba el proceso no se pierde.
    fn trex_ready(&mut self, result: &Value, mut models: Vec<ModelInfo>) {
        let model = or(result.text("model"), self.model_choice.as_ref());
        let limit = window_size(result.field("contextWindow"));
        if limit.is_some() {
            for entry in models.iter_mut().filter(|entry| Some(&entry.resolved_model) == model.as_ref()) {
                entry.context_window = limit;
                entry.context_window_source = window_source(result.field("contextWindowSource")).or(entry.context_window_source.take());
            }
        }
        if let Some(choice) = filled(&self.model_choice).filter(|choice| model.as_deref() != Some(choice) && !models.iter().any(|entry| entry.value == *choice)) {
            // Lo elegido durante el reinicio se conserva aunque el catálogo nuevo ya no lo incluya; el modelo anterior no
            // sirve para saber su límite.
            let known = self.models.iter().find(|entry| entry.value == choice).cloned();
            models.insert(0, known.unwrap_or_else(|| ModelInfo { value: choice.into(), resolved_model: choice.into(), display_name: choice.into(),
                description: "Modelo elegido".into(), featured: true, ..ModelInfo::default() }));
        }
        let session = result.text("sessionId").to_string();
        let same_session = self.session_id.as_ref() == Some(&session);
        let mut items: Vec<ChatItem> = result.list("items").iter().filter_map(history_item).collect();
        let (count, reserved) = (items.len(), std::mem::take(&mut self.items));
        let mut waiting = false;
        for item in reserved.into_iter().filter(|item| item.as_user().is_some_and(|user| self.pending_message_ids.contains(&user.id))) {
            waiting = true;
            if !items[..count].iter().any(|known| known.id() == item.id()) { items.push(item); }
        }
        let has_history = items[..count].iter().any(|item| matches!(item, ChatItem::User(_) | ChatItem::Text(_) | ChatItem::Thinking(_) | ChatItem::Tool(_)));
        let previous_total = self.usage.as_ref().and_then(|usage| usage.total).filter(|_| same_session);

        (self.items, self.history_count, self.turn_item_start) = (items, count, waiting.then_some(count));
        (self.session_id, self.process, self.exit_code) = (Some(session), ProcessState::Ready, None);
        self.effort = or(result.text("effort"), self.effort_choice.as_ref());
        self.permission_mode = or(result.text("mode"), self.permission_mode.as_ref());
        (self.model, self.models) = (model, models);
        self.usage = previous_total.map(|total| unmeasured(None, Some(total)));

        let usage = result.field("usage");
        let kept = if same_session && !usage.is_object() { self.api_usage.take() } else { None };
        self.api_usage = read_api_usage(usage.field("apiUsage")).or_else(|| read_api_usage(usage)).or(kept);
        self.cost_usd = self.api_usage.as_ref().and_then(|usage| usage.cost_usd);
        // La respuesta de un arranque puede llegar después de elegir otro modelo: su límite ya no es el de este.
        let selected_limit = limit.filter(|_| filled(&self.model_choice).is_none() || self.model_choice == self.model);
        let known = has_history || previous_total.is_some();
        self.usage = if usage.is_object() { Some(self.read_usage(usage, true, selected_limit)) }
            else if selected_limit.is_some() || known {
                Some(ContextUsage { measured: known.then_some(false), ..unmeasured(selected_limit.or_else(|| self.known_window()), previous_total) })
            } else { None };
    }

    /// Lo que ocupa la conversación. `restored`: lo leído es el total, no lo que gastó un turno.
    fn read_usage(&self, raw: &Value, restored: bool, limit: Option<u64>) -> ContextUsage {
        let (count, before) = (|key: &str| token_count(raw.field(key)), self.usage.as_ref());
        let matches = raw.text("contextModel").is_empty() || raw.field("contextModel").as_str() == self.selected_model().as_deref();
        // Las versiones anteriores solo daban la entrada del turno. Ahora una medición que falta no es un contexto vacío.
        let used = count("contextTokens").or_else(|| if raw.get("contextModel").is_none() { count("inputTokens") } else { None });
        let spent = before.and_then(|usage| usage.total);
        let total = count("totalTokens").or_else(|| if restored { spent } else {
            Some(spent.unwrap_or(0) + count("inputTokens").unwrap_or(0) + count("outputTokens").unwrap_or(0))
        });
        let window = window_size(raw.field("contextWindow")).filter(|_| matches).or(limit).or_else(|| before.and_then(|usage| usage.window).filter(|window| *window > 0));
        ContextUsage { used: used.unwrap_or(0), window: window.or_else(|| self.known_window()), total, measured: (!matches || used.is_none()).then_some(false), ..ContextUsage::default() }
    }

    // --- El turno -----------------------------------------------------------------

    /// Avisos del turno de un mensaje que todavía espera respuesta. Los demás son de otra conversación o llegan tarde.
    fn trex_event(&mut self, method: &str, params: &Value, now: u64) {
        let message = params.text("messageId");
        if !self.is_session(params.field("sessionId")) || !self.is_pending(message) { return; }
        match method {
            "usage/updated" => {
                let raw = params.field("usage");
                let Some(spent) = read_api_usage(params.field("apiUsage")).filter(|_| raw.is_object()) else { return };
                self.usage = Some(ContextUsage { total: spent.total_tokens, ..self.read_usage(raw, true, None) });
                self.cost_usd = spent.cost_usd;
                self.api_usage = Some(spent);
            }
            "turn/started" => {
                self.active_message_ids = vec![message.into()];
                self.turn_id = or(params.text("turnId"), Some(&message.to_string()));
            }
            "message/delta" => self.append_text(message, params),
            "tool/start" => {
                let (id, name) = (params.text("id"), params.text("toolName"));
                if id.is_empty() || self.items.iter().any(|item| item.id() == id) { return; }
                self.items.push(ChatItem::Tool(ToolItem { id: id.into(), name: trex_tool_name(name).into(), input: tool_input(name, params), status: ToolStatus::Running,
                    output: None, patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None }));
            }
            "tool/result" => {
                let id = params.text("id");
                for item in &mut self.items {
                    if let ChatItem::Tool(tool) = item { if tool.id == id { finish_tool(tool, params); } }
                }
            }
            "permission/request" => {
                let (id, name) = (params.text("id"), params.text("toolName"));
                if id.is_empty() || self.items.iter().any(|item| item.id() == id) { return; }
                self.items.push(ChatItem::Permission(PermissionItem { id: id.into(), tool_name: trex_tool_name(name).into(), tool_use_id: or(params.text("toolUseId"), None),
                    input: tool_input(name, params), description: params.text("description").into(), suggestions: Vec::new(), state: Decision::Pending, patch: None,
                    request: Some(ProviderRequest { id: id.into(), method: "permission/respond".into() }) }));
            }
            "turn/completed" => self.complete_trex(message, params, now),
            _ => {}
        }
    }

    /// Un trozo de texto o de razonamiento: sigue al que tenga ese id o empieza otro.
    fn append_text(&mut self, message: &str, params: &Value) {
        let thinking = params.text("kind") == "thinking";
        let id = or(params.text("id"), None).unwrap_or_else(|| format!("{message}:{}", if thinking { "thinking" } else { "text" }));
        let open = self.items.iter_mut().rev().find_map(|item| match item {
            ChatItem::Text(text) if !thinking && text.id == id => Some(text),
            ChatItem::Thinking(text) if thinking && text.id == id => Some(text),
            _ => None,
        });
        if let Some(open) = open { return open.text.push_str(params.text("text")); }
        let text = TextItem { message_id: id.clone(), id, text: params.text("text").into(), done: false };
        self.items.push(if thinking { ChatItem::Thinking(text) } else { ChatItem::Text(text) });
    }

    fn complete_trex(&mut self, message: &str, params: &Value, now: u64) {
        let status = match params.text("status") { "completed" => CompletionStatus::Completed, "interrupted" => CompletionStatus::Interrupted, _ => CompletionStatus::Failed };
        self.finish_trex(message, status, &format!("trex:{message}"), params.text("error"), now);
        let Some(usage) = params.record("usage") else { return };
        let context = self.read_usage(params.field("usage"), false, None);
        if let Some(snapshot) = read_api_usage(params.field("apiUsage")) {
            self.usage = Some(ContextUsage { total: snapshot.total_tokens, ..context });
            self.cost_usd = snapshot.cost_usd;
            self.api_usage = Some(snapshot);
            return;
        }
        // Las versiones anteriores solo dicen lo que gastó este turno: se suma a lo que llevaba la conversación.
        let mut spent = usage.clone();
        let total = token_count(usage.field("inputTokens")).zip(token_count(usage.field("outputTokens"))).map(|(input, output)| input + output);
        spent.insert("totalTokens".into(), total.into());
        self.api_usage = add_api_usage(self.api_usage.as_ref(), read_api_usage(&Value::Object(spent)).as_ref());
        self.usage = Some(context);
        self.cost_usd = self.api_usage.as_ref().and_then(|usage| usage.cost_usd).or(self.cost_usd);
    }

    /// Cierra la respuesta a un mensaje. `completion` la identifica: solo cuenta una vez.
    fn finish_trex(&mut self, message: &str, status: CompletionStatus, completion: &str, error: &str, now: u64) {
        if self.completed_turn_ids.iter().any(|known| known == completion) { return; }
        finalize(&mut self.items);
        for item in &mut self.items {
            match item {
                ChatItem::Permission(permission) if permission.state == Decision::Pending => permission.state = Decision::Denied,
                ChatItem::Tool(tool) if tool.status == ToolStatus::Running => tool.status = ToolStatus::Error,
                _ => {}
            }
        }
        if !error.is_empty() { self.items.push(ChatItem::notice(format!("{completion}:error"), Tone::Error, error)); }
        self.last_completion = self.live_completion(completion, status, &[message.to_string()]);
        if self.last_completion.as_ref().is_some_and(|last| last.status == CompletionStatus::Completed) {
            let duration_ms = now.saturating_sub(self.turn_started_at.unwrap_or(now));
            self.items.push(ChatItem::Turn(TurnItem { id: format!("{completion}:duration"), duration_ms, diff: None, started_at: None, ended_at: None, usage: None }));
        }
        for ids in [&mut self.pending_message_ids, &mut self.interrupted_message_ids] { ids.retain(|id| id != message); }
        self.pending_turns = self.pending_message_ids.len();
        self.active_message_ids.clear();
        self.completed_turn_ids.push(completion.into());
        (self.turn_item_start, self.turn_started_at, self.turn_id) = (None, None, None);
    }
}

fn tool_input(name: &str, params: &Value) -> Json { trex_tool_input(name, params.record("input").cloned().unwrap_or_default()) }

fn finish_tool(tool: &mut ToolItem, params: &Value) {
    let (output, failed) = (params.field("output"), truthy(params.field("isError")));
    let captures = if failed { Vec::new() } else { capture_preview_artifacts(&Value::Array(vec![params.field("windowPreview").clone()])) };
    // De una captura solo queda su huella; si no hay, los archivos que diga el CLI o los que lleve el resultado.
    let artifacts = [captures, browser_artifacts(params.field("artifacts"))].into_iter().find(|found| !found.is_empty());
    tool.artifacts = Some(artifacts.unwrap_or_else(|| if output.is_object() { browser_result_artifacts(output) } else { Vec::new() }));
    tool.status = if failed { ToolStatus::Error } else { ToolStatus::Done };
    let a11y = a11y_result(&tool.name, output);
    tool.output = Some(a11y.text.unwrap_or_else(|| output.as_str().map_or_else(|| stringify(output), str::to_string)));
    if a11y.events.is_some() { tool.a11y_events = a11y.events; }
}
