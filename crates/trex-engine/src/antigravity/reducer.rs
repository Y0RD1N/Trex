//! Lo que cuenta Antigravity, aplicado al estado del chat. De `antigravityReducer` (`src/antigravityChat.ts`).
//!
//! Solo entra lo de la conversación abierta y lo del turno en curso. Lo que se lee del historial llega igual que lo que pasa
//! ahora, marcado con `replay`.
use serde_json::{json, Value};

use super::items::{acp_plan, acp_tool_item};
use super::protocol::{acp_configs, acp_models, antigravity_tier, effort_config, model_config, valid_image};
use super::usage::{acp_context, UsageReport};
use crate::chat::plan_usage::PlanUsage;
use crate::chat::token_usage::{add_api_usage, read_api_usage, ApiUsage};
use crate::chat::{finalize, BaseAction, ChatItem, ChatState, CommandInfo, CompletionStatus, ContextUsage, Decision, PermissionItem, ProcessState, TextItem, Tone,
    ToolStatus, TurnItem, UserItem};
use crate::coordination::without_notes;
use crate::json::{Fields, Json};
use crate::queue::QueuedMessage;

/// Lo que le pasa a un chat de Antigravity, además de lo común a todos.
#[derive(Debug, Clone, PartialEq)]
pub enum AntigravityAction<'a> {
    Base(BaseAction),
    /// Respuesta a `session/new` o `session/load`. Con `history`, lo que hay hasta aquí es el historial.
    Ready { session: &'a str, result: &'a Json, history: bool },
    /// Una notificación `session/update`. `turn` es el mensaje en curso.
    Update { session: &'a str, update: &'a Json, turn: Option<&'a str>, replay: bool },
    Permission(PermissionItem),
    /// Se va a leer el historial desde el principio.
    HistoryStart { session: &'a str },
    UsageSnapshot { session: &'a str, report: UsageReport },
    /// El asistente terminó con una tanda de la cola: ocupa el sitio del mensaje que la llevó.
    Receipt { id: &'a str, messages: &'a [QueuedMessage] },
    /// Terminó un turno. Las peticiones de `retained` siguen esperando respuesta: son de subagentes.
    Finished { id: &'a str, outcome: Result<&'a Json, &'a str>, now: u64, retained: Vec<String> },
}

impl From<BaseAction> for AntigravityAction<'_> { fn from(action: BaseAction) -> Self { Self::Base(action) } }

/// Lo que vale aunque no haya ningún turno.
const METADATA: [&str; 4] = ["usage_update", "config_option_update", "current_mode_update", "available_commands_update"];
const MAX_PREVIEWS: usize = 64;

fn filled(value: &str) -> Option<String> { Some(value).filter(|value| !value.is_empty()).map(str::to_string) }

/// La ventana de otro modelo no se conoce hasta que él informe.
fn unmeasured(usage: &mut ContextUsage) { (usage.measured, usage.window) = (Some(false), None); }

impl ChatState {
    /// Aplica lo que pasó y le pone la hora. Lo que se lee de un historial no lleva la de ahora.
    pub fn apply_antigravity_timed(&mut self, action: AntigravityAction, now: u64) {
        let history = matches!(action, AntigravityAction::HistoryStart { .. } | AntigravityAction::Ready { history: true, .. } | AntigravityAction::Update { replay: true, .. });
        self.with_times(now, history, |state| state.apply_antigravity(action));
    }

    pub fn apply_antigravity(&mut self, action: AntigravityAction) {
        match action {
            AntigravityAction::Base(BaseAction::Model(model)) => {
                let changed = self.model_choice.as_ref().or(self.model.as_ref()) != Some(&model);
                self.apply(BaseAction::Model(model));
                if let Some(usage) = self.usage.as_mut().filter(|_| changed) { unmeasured(usage); }
            }
            AntigravityAction::Base(action) => self.apply(action),
            AntigravityAction::HistoryStart { session } => {
                self.session_id = Some(session.into());
                self.items.clear();
                self.history_count = 0;
                self.last_completion = None;
                self.forget_usage();
            }
            AntigravityAction::Ready { session, result, history } => self.acp_ready(session, result, history),
            AntigravityAction::Update { session, update, turn, replay } => self.acp_update(session, update, turn, replay),
            AntigravityAction::Permission(card) => if !self.items.iter().any(|item| item.id() == card.id) { self.items.push(ChatItem::Permission(card)); },
            AntigravityAction::UsageSnapshot { session, report } => if self.session_id.as_deref() == Some(session) { self.usage_snapshot(report); },
            AntigravityAction::Receipt { id, messages } => self.receipt_read(id, messages),
            AntigravityAction::Finished { id, outcome, now, retained } => self.acp_finished(id, outcome, now, &retained),
        }
    }

    fn forget_usage(&mut self) { (self.usage, self.api_usage, self.cost_usd) = (None, None, None); }

    fn acp_ready(&mut self, session: &str, result: &Json, history: bool) {
        let (configs, legacy) = (acp_configs(result.field("configOptions")), result.field("models"));
        (self.process, self.exit_code) = (ProcessState::Ready, None);
        self.stderr.clear();
        if self.session_id.as_deref() != Some(session) { self.forget_usage(); }
        self.session_id = Some(session.into());
        if let Some(tier) = antigravity_tier(result) {
            let windows = self.plan.take().map(|plan| plan.windows).unwrap_or_default();
            self.plan = Some(PlanUsage { plan: Some(tier), windows, extra: None, reset_credits: 0.0 });
        }
        let model = model_config(&configs).and_then(|config| filled(&config.current)).or_else(|| filled(legacy.text("currentModelId")));
        self.model = model.or(self.model.take());
        self.models = acp_models(&configs, legacy);
        if let Some(effort) = effort_config(&configs) { self.effort = Some(effort.current.clone()); }
        if let Some(mode) = filled(result.field("modes").text("currentModeId")) { self.permission_mode = Some(mode); }
        if history {
            self.history_count = self.items.len();
            finalize(&mut self.items);
        }
    }

    /// Un informe trae el total de la conversación, no lo que se añade. No dice nada de la caché ni del coste: si el total
    /// es el que ya había, se conserva lo que se sabía de ellos.
    fn usage_snapshot(&mut self, report: UsageReport) {
        if report.plan.is_some() { self.plan = report.plan; }
        let Some(mut read) = report.api_usage else { return };
        if let Some(known) = self.api_usage.as_ref().filter(|known| known.total_tokens == read.total_tokens) {
            read = ApiUsage {
                cached_read_tokens: read.cached_read_tokens.or(known.cached_read_tokens), cached_write_tokens: read.cached_write_tokens.or(known.cached_write_tokens),
                cost_usd: read.cost_usd.or(known.cost_usd), ..read
            };
        }
        if let (Some(usage), Some(total)) = (&mut self.usage, read.total_tokens) { usage.total = Some(total); }
        self.api_usage = Some(read);
    }

    fn receipt_read(&mut self, id: &str, messages: &[QueuedMessage]) {
        let Some(at) = self.items.iter().position(|item| item.as_user().is_some_and(|user| user.id == id)) else { return };
        self.items.splice(at..=at, messages.iter().map(|message| ChatItem::User(UserItem {
            id: message.id.clone(), text: message.text.clone(), images: message.previews.len(), previews: message.previews.clone(), provider_turn_id: None,
            from_queue: Some(true), at: None,
        })));
        if let Some(start) = &mut self.turn_item_start { *start = (*start + messages.len()).saturating_sub(1); }
    }

    fn acp_finished(&mut self, id: &str, outcome: Result<&Json, &str>, now: u64, retained: &[String]) {
        if !self.pending_message_ids.iter().any(|pending| pending == id) { return; }
        let status = match outcome {
            Err(_) => CompletionStatus::Failed,
            Ok(result) if result.text("stopReason") == "cancelled" => CompletionStatus::Interrupted,
            Ok(_) => CompletionStatus::Completed,
        };
        let turn = format!("acp:{id}");
        finalize(&mut self.items);
        for item in &mut self.items {
            match item {
                ChatItem::Permission(card) if card.state == Decision::Pending && !retained.contains(&card.id) => card.state = Decision::Denied,
                ChatItem::Tool(tool) if tool.status == ToolStatus::Running => tool.status = ToolStatus::Error,
                _ => {}
            }
        }
        if let Err(problem) = outcome { self.items.push(ChatItem::notice(format!("{turn}:error"), Tone::Error, problem)); }
        self.last_completion = self.live_completion(&turn, status, &[id.to_string()]);
        if self.last_completion.as_ref().is_some_and(|last| last.status == CompletionStatus::Completed) {
            let duration_ms = now.saturating_sub(self.turn_started_at.unwrap_or(now));
            self.items.push(ChatItem::Turn(TurnItem { id: format!("{turn}:duration"), duration_ms, diff: None, started_at: None, ended_at: None, usage: None }));
        }
        let spent = outcome.ok().and_then(|result| read_api_usage(result.field("usage")));
        self.api_usage = add_api_usage(self.api_usage.as_ref(), spent.as_ref());
        if let (Some(usage), Some(total)) = (&mut self.usage, self.api_usage.as_ref().and_then(|usage| usage.total_tokens)) { usage.total = Some(total); }
        self.pending_message_ids.retain(|pending| pending != id);
        self.interrupted_message_ids.retain(|interrupted| interrupted != id);
        self.pending_turns = self.pending_message_ids.len();
        self.active_message_ids.clear();
        (self.turn_id, self.turn_item_start, self.turn_started_at) = (None, None, None);
        let extra = self.completed_turn_ids.len().saturating_sub(255);
        self.completed_turn_ids.drain(..extra);
        self.completed_turn_ids.push(turn);
    }

    // --- Lo que va contando -------------------------------------------------------

    fn acp_update(&mut self, session: &str, update: &Json, turn: Option<&str>, replay: bool) {
        let kind = update.text("sessionUpdate");
        let current = replay || turn.is_some_and(|turn| self.pending_message_ids.iter().any(|pending| pending == turn));
        if self.session_id.as_deref() != Some(session) || !current && !METADATA.contains(&kind) { return; }
        let scope = if replay { "history" } else { turn.unwrap_or_default() };
        if replay && kind != "user_message_chunk" { self.settle_notes(); }
        match kind {
            "usage_update" => self.context_measured(update),
            "agent_message_chunk" | "agent_thought_chunk" | "user_message_chunk" => self.acp_chunk(kind, update, scope, replay),
            "tool_call" | "tool_call_update" => acp_tool_item(&mut self.items, update, scope),
            "plan" => acp_plan(&mut self.items, update, scope),
            "available_commands_update" => self.commands = update.list("availableCommands").iter().filter_map(|command| Some(CommandInfo {
                name: command.field("name").as_str()?.into(), description: command.text("description").into(), hint: command.field("input").text("hint").into(),
            })).collect(),
            "current_mode_update" => if let Some(mode) = filled(update.text("currentModeId")) { self.permission_mode = Some(mode); },
            "config_option_update" => {
                let configs = acp_configs(update.field("configOptions"));
                self.models = acp_models(&configs, &Value::Null);
                if let Some(effort) = effort_config(&configs) { self.effort = Some(effort.current.clone()); }
                let Some(model) = model_config(&configs).map(|config| config.current.clone()).filter(|model| self.model.as_ref() != Some(model)) else { return };
                self.model = Some(model);
                if let Some(usage) = &mut self.usage { unmeasured(usage); }
            }
            _ => {}
        }
    }

    fn context_measured(&mut self, update: &Json) {
        let Some(usage) = acp_context(update) else { return };
        let total = self.api_usage.as_ref().and_then(|usage| usage.total_tokens).or_else(|| self.usage.as_ref().and_then(|usage| usage.total));
        self.usage = Some(ContextUsage { total, ..usage });
        let cost = update.field("cost");
        if let Some(amount) = cost.number("amount").filter(|amount| *amount >= 0.0 && cost.text("currency") == "USD") { self.cost_usd = Some(amount); }
    }

    /// El historial repite cada mensaje en trozos: los avisos de otras sesiones se quitan cuando el mensaje ya está completo
    /// (llega lo siguiente), no a medias.
    fn settle_notes(&mut self) { if let Some(ChatItem::User(user)) = self.items.last_mut() { user.text = without_notes(&user.text); } }

    /// Un trozo de texto, de razonamiento o de un mensaje de la persona. Los que no traen id siguen al anterior si es de lo mismo.
    fn acp_chunk(&mut self, kind: &str, update: &Json, scope: &str, replay: bool) {
        let (content, user, thinking) = (update.field("content"), kind == "user_message_chunk", kind == "agent_thought_chunk");
        // En directo, el mensaje de la persona ya está: el servidor solo lo repite.
        if user && !replay { return; }
        let same = |item: &ChatItem| match item { ChatItem::User(_) => user, ChatItem::Thinking(_) => thinking, ChatItem::Text(_) => !user && !thinking, _ => false };
        let prefix = format!("acp:{scope}:");
        let id = filled(update.text("messageId")).map(|explicit| format!("{prefix}{explicit}"))
            .or_else(|| self.items.last().filter(|last| same(last) && last.id().starts_with(&prefix)).map(|last| last.id().to_string()))
            .unwrap_or_else(|| format!("{prefix}{}", self.items.len()));
        let known = self.items.iter().rposition(|item| same(item) && item.id() == id);

        let (mime, data) = (content.text("mimeType"), content.text("data"));
        if user && content.text("type") == "image" {
            if !valid_image(mime, data) { return; }
            let preview = format!("data:{mime};base64,{data}");
            match known.map(|at| &mut self.items[at]) {
                Some(ChatItem::User(item)) => if item.previews.len() < MAX_PREVIEWS {
                    item.images += 1;
                    item.previews.push(preview);
                },
                _ => self.items.push(replayed(id, String::new(), vec![preview])),
            }
            return;
        }
        let Some(text) = content.field("text").as_str().filter(|_| content.text("type") == "text") else { return };
        match known.map(|at| &mut self.items[at]) {
            Some(ChatItem::User(UserItem { text: said, .. }) | ChatItem::Text(TextItem { text: said, .. }) | ChatItem::Thinking(TextItem { text: said, .. })) => said.push_str(text),
            _ if user => self.items.push(replayed(id, text.into(), Vec::new())),
            _ => {
                let item = TextItem { id: id.clone(), message_id: id, text: text.into(), done: replay };
                self.items.push(if thinking { ChatItem::Thinking(item) } else { ChatItem::Text(item) });
            }
        }
    }
}

fn replayed(id: String, text: String, previews: Vec<String>) -> ChatItem {
    ChatItem::User(UserItem { id, text, images: previews.len(), previews, provider_turn_id: None, from_queue: None, at: None })
}

/// La lista de tareas con la forma de `TodoWrite`, la que usa el resto del chat.
pub(super) fn todos<'a>(steps: impl Iterator<Item = (&'a str, &'a str)>) -> Json {
    let steps: Vec<Value> = steps.map(|(content, status)| json!({ "content": content, "status": status })).collect();
    Json::from_iter([("todos".to_string(), Value::Array(steps))])
}
