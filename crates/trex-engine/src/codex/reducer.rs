//! Lo que cuenta Codex, aplicado al estado del chat. De `codexReducer` (`src/codexChat.ts`).
use std::collections::{BTreeMap, HashSet};

use serde_json::{json, Value};

use super::items::{append_delta, command_of, join, plan_todos, Grows, Phase, Timeline};
use super::protocol::{filled, is_fast_tier, mode_of, parse_codex_models, remember_option, visible_warning};
use crate::chat::commands::parse_codex_skills;
use crate::chat::format::format_clock;
use crate::chat::plan_usage::parse_codex_usage;
use crate::chat::token_usage::codex_api_usage;
use crate::chat::{
    add_notice, choice_answers, finalize, questions_of, BaseAction, ChatCompletion, ChatItem, ChatState, CompletionStatus, ContextUsage, Decision, DiffKind,
    DiffLine, PermissionItem, ProviderRequest, QuestionChoice, Tone, ToolItem, ToolStatus, TurnItem,
};
use crate::json::{text, truthy, Fields, Json};
use crate::text::trim;

/// Lo que le pasa a un chat de Codex, además de lo común a todos.
#[derive(Debug, Clone, PartialEq)]
pub enum CodexAction<'a> {
    Base(BaseAction),
    /// Un mensaje de la persona. Con `deferred` es una reserva local: todavía no participa en ningún turno.
    Send { id: String, text: String, previews: Vec<String>, now: u64, deferred: bool },
    /// Se va a escribir a Codex; `turn_id` es el turno en curso al que se suma, si lo hay.
    SendIssued { id: &'a str, turn_id: Option<&'a str>, now: u64 },
    SendFailed { id: &'a str, message: &'a str },
    InterruptIssued,
    /// Notificación o petición del servidor. `scope` distingue procesos sucesivos.
    Rpc { message: &'a Value, scope: &'a str, now: u64 },
    /// Respuesta a `thread/start`, `thread/resume` o `thread/fork`.
    Thread(&'a Value),
    History(&'a [Value]),
    Models { data: &'a Value, windows: &'a BTreeMap<String, u64> },
    Skills(&'a Value),
    TurnStarted(&'a str),
    /// Respuesta a `account/rateLimits/read`: el uso del plan de la cuenta.
    Plan(&'a Value),
    /// Preguntas respondidas: quedan en el hilo como en Claude Code.
    Answered { id: &'a str, choices: &'a [QuestionChoice] },
}

impl From<BaseAction> for CodexAction<'_> { fn from(action: BaseAction) -> Self { Self::Base(action) } }

/// El identificador de una petición, que puede ser un número o un texto.
pub(super) fn id_text(id: &Value) -> String { id.as_str().map_or_else(|| id.to_string(), str::to_string) }

fn codex_turn(turn_id: &str) -> String { format!("codex:{turn_id}") }

/// Inicio y fin de un turno. Codex los da en segundos.
fn turn_times(turn: &Value) -> (Option<u64>, Option<u64>) {
    let ms = |key: &str| turn.number(key).filter(|seconds| *seconds > 0.0).map(|seconds| (seconds * 1000.0) as u64);
    (ms("startedAt"), ms("completedAt"))
}

fn or(value: &str, other: &Option<String>) -> Option<String> { if value.is_empty() { other.clone() } else { Some(value.to_string()) } }

impl ChatState {
    /// Aplica lo que pasó y le pone la hora. Lo que se lee de un historial trae la suya.
    pub fn apply_codex_timed(&mut self, action: CodexAction, now: u64) {
        let history = matches!(action, CodexAction::History(_));
        self.with_times(now, history, |state| state.apply_codex(action));
    }

    pub fn apply_codex(&mut self, action: CodexAction) {
        match action {
            CodexAction::Base(action) => self.apply(action),
            CodexAction::Send { id, text, previews, now, deferred } => {
                let active = deferred || self.active_message_ids.contains(&id);
                self.apply(BaseAction::Send { id: id.clone(), text, previews, now });
                // Un mensaje durante un turno se suma a ese turno: no abre otro.
                self.pending_turns = 1;
                if !active { self.active_message_ids.push(id); }
            }
            CodexAction::SendIssued { id, turn_id, now } => self.send_issued(id, turn_id, now),
            CodexAction::SendFailed { id, message } => self.send_failed(id, message),
            CodexAction::InterruptIssued => for id in self.active_message_ids.clone() { self.apply(BaseAction::InterruptSend { id }); },
            CodexAction::Rpc { message, scope, now } => self.codex_message(message, scope, now),
            CodexAction::Thread(response) => self.thread_opened(response),
            CodexAction::History(turns) => self.load_history(turns),
            CodexAction::Models { data, windows } => {
                let models = parse_codex_models(data, windows);
                if !models.is_empty() { self.models = models; }
            }
            CodexAction::Skills(data) => self.skills = parse_codex_skills(data),
            CodexAction::TurnStarted(turn_id) => {
                let known = self.completed_turn_ids.contains(&codex_turn(turn_id));
                if self.pending_turns > 0 && !known && filled(&self.turn_id).is_none_or(|current| current == turn_id) { self.turn_id = Some(turn_id.to_string()); }
            }
            CodexAction::Plan(data) => self.plan = parse_codex_usage(data, self.plan.as_ref()),
            CodexAction::Answered { id, choices } => self.answered(id, choices),
        }
    }

    // --- Envíos -------------------------------------------------------------------

    fn send_issued(&mut self, id: &str, turn_id: Option<&str>, now: u64) {
        if !self.pending_message_ids.iter().any(|pending| pending == id) { return; }
        if let Some(turn_id) = turn_id.filter(|turn_id| !turn_id.is_empty()) { self.apply(BaseAction::BindTurn { id: id.into(), turn_id: turn_id.into() }); }
        if !self.active_message_ids.iter().any(|active| active == id) { self.active_message_ids.push(id.into()); }
        self.turn_started_at.get_or_insert(now);
        self.turn_item_start.get_or_insert(self.items.len());
    }

    fn send_failed(&mut self, id: &str, message: &str) {
        for item in &mut self.items {
            if let ChatItem::User(user) = item { if user.id == id { user.provider_turn_id = None; } }
        }
        add_notice(&mut self.items, Tone::Error, message, "e");
        let failed = format!("codex:send-failed:{id}");
        if !self.pending_message_ids.iter().any(|pending| pending == id) {
            // Un terminal puede llegar antes del rechazo de un steer ya emitido. Corrige solo esa entrega; el
            // turno nativo y las reservas nuevas siguen liquidados.
            let last = self.last_completion.as_ref();
            if last.is_some_and(|last| last.status == CompletionStatus::Completed && last.message_ids.iter().any(|known| known == id)) {
                self.last_completion = Some(ChatCompletion { id: failed, status: CompletionStatus::Failed, message_ids: vec![id.into()], item_ids: Vec::new() });
            }
            return;
        }
        self.last_completion = self.live_completion(&failed, CompletionStatus::Failed, &[id.to_string()]);
        for ids in [&mut self.pending_message_ids, &mut self.active_message_ids, &mut self.interrupted_message_ids] { ids.retain(|other| other != id); }
        let working = !self.pending_message_ids.is_empty() || filled(&self.turn_id).is_some();
        self.pending_turns = usize::from(working);
        if !working { (self.turn_started_at, self.turn_item_start) = (None, None); }
    }

    fn answered(&mut self, id: &str, choices: &[QuestionChoice]) {
        let Some(at) = self.items.iter().position(|item| item.as_permission().is_some_and(|item| item.id == id)) else { return };
        let ChatItem::Permission(question) = &mut self.items[at] else { return };
        question.state = Decision::Allowed;
        // Las respuestas secretas no se guardan en el hilo.
        let secret: HashSet<String> = questions_of(&question.input).into_iter().filter(|entry| entry.secret).map(|entry| entry.question).collect();
        let answers: Json = choices.iter().map(|choice| (choice, choice_answers(choice).join(", "))).filter(|(_, value)| !value.is_empty())
            .map(|(choice, value)| (choice.question.clone(), json!(if secret.contains(&choice.question) { "••••••" } else { &value }))).collect();
        let output: Vec<String> = answers.iter().map(|(asked, answer)| format!("{asked}\n→ {}", text(answer))).collect();
        let mut input = question.input.clone();
        input.insert("answers".into(), Value::Object(answers));
        self.items.insert(at + 1, ChatItem::Tool(ToolItem { id: format!("{id}:answer"), name: "AskUserQuestion".into(), input, status: ToolStatus::Done,
            output: Some(output.join("\n\n")), patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None }));
    }

    // --- El hilo ------------------------------------------------------------------

    /// Lo elegido en el chat manda: se aplica en el siguiente turno aunque el hilo nuevo traiga otro valor.
    fn thread_opened(&mut self, response: &Value) {
        self.session_id = or(response.field("thread").text("id"), &self.session_id);
        if filled(&self.model_choice).is_none() { self.model = or(response.text("model"), &self.model); }
        self.effort = self.effort_choice.clone().or_else(|| or(response.text("reasoningEffort"), &self.effort));
        self.fast = self.fast_choice.unwrap_or_else(|| is_fast_tier(response.field("serviceTier")));
        self.permission_mode = self.mode_choice.clone().or_else(|| mode_of(response).map(str::to_string)).or_else(|| self.permission_mode.take());
    }

    /// Turnos guardados. Sustituye un historial anterior en vez de repetirlo.
    fn load_history(&mut self, turns: &[Value]) {
        let mut items = Vec::new();
        let mut timeline = Timeline::history(&mut items);
        let mut completed: HashSet<String> = self.completed_turn_ids.iter().cloned().collect();
        for turn in turns.iter().filter(|turn| turn.is_object()) {
            let (turn_id, status) = (turn.text("id"), turn.text("status"));
            if !turn_id.is_empty() && matches!(status, "completed" | "interrupted" | "failed" | "cancelled" | "canceled") && completed.insert(codex_turn(turn_id)) {
                self.completed_turn_ids.push(codex_turn(turn_id));
            }
            let start = timeline.items().len();
            for item in turn.list("items") { timeline.apply(item, Phase::History); }
            // Codex no guarda la hora de cada elemento: llevan la del principio de su turno.
            let (started_at, ended_at) = turn_times(turn);
            for item in timeline.items().iter_mut().skip(start) {
                match item {
                    ChatItem::User(user) => { user.provider_turn_id = Some(turn_id.to_string()); user.at = started_at.or(user.at); }
                    ChatItem::Tool(tool) => tool.at = tool.at.or(started_at),
                    _ => {}
                }
            }
            let items = timeline.items();
            if status == "completed" {
                let measured = turn.number("durationMs").map(|ms| ms as u64);
                let duration_ms = measured.unwrap_or_else(|| ended_at.zip(started_at).map_or(0, |(end, start)| end.saturating_sub(start)));
                items.push(ChatItem::Turn(TurnItem { id: turn_mark(turn_id, items.len()), duration_ms, diff: None, started_at, ended_at, usage: None }));
            }
            if status == "interrupted" { add_notice(items, Tone::Info, "Detenido.", "i"); }
        }
        finalize(&mut items);
        let (count, before) = (items.len(), std::mem::replace(&mut self.history_count, items.len()));
        items.extend(self.items.drain(..).skip(before));
        self.items = items;
        self.turn_item_start = self.turn_item_start.map(|start| (start + count).saturating_sub(before));
    }

    /// Un terminal solo consume mensajes emitidos para ese turno, nunca reservas locales.
    fn issued_messages(&self, turn_id: &str) -> Vec<String> {
        let users: Vec<_> = self.items.iter().filter_map(ChatItem::as_user).filter(|user| self.pending_message_ids.contains(&user.id)).collect();
        self.pending_message_ids.iter().filter(|id| users.iter().find(|user| user.id == **id).is_some_and(|user| match filled(&user.provider_turn_id) {
            Some(bound) => bound == turn_id,
            None => self.active_message_ids.contains(id),
        })).cloned().collect()
    }

    fn complete_turn(&mut self, turn: &Value, now: u64) {
        let turn_id = turn.text("id");
        // Sin identidad no se puede distinguir un terminal atrasado del turno en curso.
        if turn_id.is_empty() || self.completed_turn_ids.contains(&codex_turn(turn_id)) { return; }
        let current = filled(&self.turn_id);
        if current.is_some_and(|current| current != turn_id) { return; }
        let mut bound = self.items.iter().filter_map(ChatItem::as_user).filter(|user| self.pending_message_ids.contains(&user.id))
            .filter_map(|user| filled(&user.provider_turn_id)).peekable();
        if bound.peek().is_some() && !bound.any(|bound| bound == turn_id) { return; }
        let consumed = self.issued_messages(turn_id);
        if consumed.is_empty() && current.is_none() { return; }

        let status = turn.text("status");
        let interrupted = matches!(status, "interrupted" | "cancelled" | "canceled") || consumed.iter().any(|id| self.interrupted_message_ids.contains(id));
        let failed = !interrupted && (status != "completed" || truthy(turn.field("error")));
        finalize(&mut self.items);
        for item in &mut self.items {
            match item {
                ChatItem::Tool(tool) if tool.status == ToolStatus::Running => tool.status = if interrupted || failed { ToolStatus::Error } else { ToolStatus::Done },
                ChatItem::Permission(permission) if permission.state == Decision::Pending => permission.state = Decision::Denied,
                _ => {}
            }
        }
        let measured = turn.number("durationMs").map(|ms| ms as u64);
        if interrupted {
            add_notice(&mut self.items, Tone::Info, "Detenido. Puedes seguir escribiendo.", "i");
        } else if failed {
            let error = turn.field("error");
            let message = join([error.text("message"), error.text("additionalDetails")], "\n");
            add_notice(&mut self.items, Tone::Error, if message.is_empty() { "Codex no pudo completar la respuesta." } else { &message }, "e");
        } else if (!consumed.is_empty() || self.pending_message_ids.is_empty()) && (self.turn_started_at.is_some() || measured.is_some()) {
            let duration_ms = measured.unwrap_or_else(|| now.saturating_sub(self.turn_started_at.unwrap_or(now)));
            let (started_at, ended_at) = turn_times(turn);
            let id = turn_mark(turn_id, self.items.len());
            self.items.push(ChatItem::Turn(TurnItem { id, duration_ms, diff: self.turn_diff.clone(),
                started_at: started_at.or(self.turn_started_at).or(Some(now.saturating_sub(duration_ms))), ended_at: ended_at.or(Some(now)), usage: None }));
        }
        let outcome = if interrupted { CompletionStatus::Interrupted } else if failed { CompletionStatus::Failed } else { CompletionStatus::Completed };
        self.last_completion = self.live_completion(&codex_turn(turn_id), outcome, &consumed);
        for ids in [&mut self.pending_message_ids, &mut self.active_message_ids, &mut self.interrupted_message_ids] { ids.retain(|id| !consumed.contains(id)); }
        self.pending_turns = usize::from(!self.pending_message_ids.is_empty());
        self.completed_turn_ids.push(codex_turn(turn_id));
        (self.turn_started_at, self.turn_id, self.turn_diff, self.turn_item_start) = (None, None, None, None);
    }

    // --- Mensajes de Codex ----------------------------------------------------------

    fn codex_message(&mut self, message: &Value, scope: &str, now: u64) {
        let Some(method) = message.field("method").as_str() else { return };
        let params = message.field("params");
        let (thread_id, current) = (params.text("threadId"), filled(&self.session_id));
        // Un turno de otra conversación no toca esta.
        if matches!(method, "turn/completed" | "turn/started") && !thread_id.is_empty() && current.is_some_and(|current| current != thread_id) { return; }
        match message.field("id") {
            Value::Null => self.codex_notification(method, params, now),
            id => self.codex_request(id, method, params, scope),
        }
    }

    /// Petición del servidor que necesita respuesta de la persona.
    fn codex_request(&mut self, rpc_id: &Value, method: &str, params: &Value, scope: &str) {
        let id = format!("{scope}:{}", id_text(rpc_id));
        if self.items.iter().any(|item| item.as_permission().is_some_and(|item| item.id == id)) { return; }
        let item_id = Some(params.text("itemId")).filter(|item| !item.is_empty());
        let mut patch = None;
        let (tool_name, input) = match method {
            "item/commandExecution/requestApproval" => {
                let decisions = match params.field("availableDecisions") { Value::Null => json!([]), decisions => decisions.clone() };
                ("Bash", json!({ "command": command_of(params), "availableDecisions": decisions }))
            }
            "item/fileChange/requestApproval" => {
                let edits: Vec<&ToolItem> = self.items.iter().filter_map(ChatItem::as_tool)
                    .filter(|tool| item_id.is_some_and(|id| tool.id.strip_prefix(id).is_some_and(|rest| rest.is_empty() || rest.starts_with('#')))).collect();
                let file = |tool: &ToolItem| tool.input.text("file_path").to_string();
                let mut lines = Vec::new();
                for edit in &edits {
                    if edits.len() > 1 { lines.push(DiffLine::new(DiffKind::Gap, file(edit))); }
                    lines.extend(edit.patch.iter().flatten().cloned());
                }
                patch = Some(lines).filter(|lines| !lines.is_empty());
                let shown = match edits.as_slice() { [] => params.text("grantRoot").to_string(), [edit] => file(edit), many => format!("{} archivos", many.len()) };
                let created = matches!(edits.as_slice(), [edit] if edit.name == "Write");
                (if created { "Write" } else { "Edit" }, json!({ "file_path": shown }))
            }
            "item/tool/requestUserInput" => {
                let questions: Vec<Value> = params.list("questions").iter().filter(|question| question.is_object()).map(asked).collect();
                ("AskUserQuestion", json!({ "questions": questions }))
            }
            "item/permissions/requestApproval" => {
                let permissions = match params.field("permissions") { Value::Null => json!({}), permissions => permissions.clone() };
                ("Permissions", json!({ "permissions": permissions, "cwd": params.text("cwd") }))
            }
            _ => return,
        };
        let Value::Object(input) = input else { return };
        self.items.push(ChatItem::Permission(PermissionItem { id, tool_name: tool_name.into(), tool_use_id: item_id.map(str::to_string), input,
            description: params.text("reason").into(), suggestions: remember_option(method, params), state: Decision::Pending, patch,
            request: Some(ProviderRequest { id: rpc_id.clone(), method: method.into() }) }));
    }

    /// Avisos de Codex: cada elemento del turno, límites de uso, cambios de modelo y advertencias.
    fn codex_notification(&mut self, method: &str, params: &Value, now: u64) {
        let item_id = params.text("itemId");
        let delta = params.text("delta");
        match method {
            "turn/started" => {
                let turn_id = params.field("turn").text("id");
                if self.completed_turn_ids.contains(&codex_turn(turn_id)) { return; }
                if !turn_id.is_empty() && filled(&self.turn_id).is_some_and(|current| current != turn_id) { return; }
                self.turn_id = or(turn_id, &self.turn_id);
                self.pending_turns = self.pending_turns.max(1);
                self.turn_started_at.get_or_insert(now);
            }
            "turn/completed" => self.complete_turn(params.field("turn"), now),
            "turn/diff/updated" => if let Some(diff) = params.field("diff").as_str() { self.turn_diff = Some(diff.to_string()); },
            "item/started" => Timeline::live(&mut self.items).apply(params.field("item"), Phase::Started),
            "item/completed" => Timeline::live(&mut self.items).apply(params.field("item"), Phase::Completed),
            "item/agentMessage/delta" => append_delta(&mut self.items, item_id, Grows::Text, delta),
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => append_delta(&mut self.items, item_id, Grows::Thinking, delta),
            "item/reasoning/summaryPartAdded" => {
                // Cada parte del resumen es un párrafo nuevo.
                let begun = self.items.iter().any(|item| matches!(item, ChatItem::Thinking(text) if text.id == item_id && !trim(&text.text).is_empty()));
                if begun { append_delta(&mut self.items, item_id, Grows::Thinking, "\n\n"); }
            }
            "item/plan/delta" => append_delta(&mut self.items, item_id, Grows::Plan, delta),
            "item/commandExecution/outputDelta" => append_delta(&mut self.items, item_id, Grows::Output, delta),
            "turn/plan/updated" => plan_todos(&mut self.items, params),
            // Respondida o retirada por Codex (por ejemplo, al detener el turno).
            "serverRequest/resolved" => {
                let resolved = id_text(params.field("requestId"));
                for item in &mut self.items {
                    let ChatItem::Permission(permission) = item else { continue };
                    let same = permission.request.as_ref().is_some_and(|request| id_text(&request.id) == resolved);
                    if same && permission.state == Decision::Pending { permission.state = Decision::Denied; }
                }
            }
            "thread/settings/updated" => self.settings_updated(params.field("threadSettings")),
            "thread/tokenUsage/updated" => self.usage_updated(params.field("tokenUsage")),
            "thread/compacted" => add_notice(&mut self.items, Tone::Info, "Conversación resumida para liberar contexto.", "c"),
            "model/rerouted" => {
                let (from, to) = (params.text("fromModel"), params.text("toModel"));
                self.model = or(to, &self.model);
                add_notice(&mut self.items, Tone::Info, &format!("Codex cambió de {from} a {to} para esta respuesta."), "m");
            }
            "error" => {
                // Mientras Codex lo reintenta no hay nada que contar.
                if params.flag("willRetry") { return; }
                let turn_id = or(params.text("turnId"), &self.turn_id).filter(|turn_id| !turn_id.is_empty());
                if let Some(turn_id) = turn_id.filter(|turn_id| params.field("willRetry") == &Value::Bool(false) && self.turn_id.as_ref() == Some(turn_id)) {
                    self.last_completion = self.live_completion(&codex_turn(&turn_id), CompletionStatus::Failed, &self.issued_messages(&turn_id));
                }
                let message = params.field("error").text("message");
                add_notice(&mut self.items, Tone::Error, if message.is_empty() { "Codex informó de un error." } else { message }, "e");
            }
            "warning" => if let Some(message) = visible_warning(params.text("message")).filter(|message| !message.is_empty()) {
                add_notice(&mut self.items, Tone::Warn, &message, "w");
            },
            "configWarning" => add_notice(&mut self.items, Tone::Warn, &join([params.text("summary"), params.text("details")], "\n"), "w"),
            "account/rateLimits/updated" => {
                self.plan = parse_codex_usage(params, self.plan.as_ref());
                let limits = params.field("rateLimits");
                if !truthy(limits.field("rateLimitReachedType")) { return; }
                let message = match limits.field("primary").number("resetsAt") {
                    Some(reset) => format!("Alcanzaste el límite de uso de Codex. Se restablece a las {}.", format_clock((reset * 1000.0) as u64)),
                    None => "Alcanzaste el límite de uso de Codex.".to_string(),
                };
                add_notice(&mut self.items, Tone::Warn, &message, "r");
            }
            _ => {}
        }
    }

    /// Lo elegido en el chat se aplica en el siguiente turno: hasta entonces el hilo puede traer el modo anterior.
    fn settings_updated(&mut self, settings: &Value) {
        self.model = or(settings.text("model"), &self.model);
        self.effort = or(settings.text("effort"), &self.effort);
        self.fast = self.fast_choice.unwrap_or_else(|| settings.get("serviceTier").map_or(self.fast, is_fast_tier));
        self.permission_mode = self.mode_choice.clone().or_else(|| mode_of(settings).map(str::to_string)).or_else(|| self.permission_mode.take());
    }

    fn usage_updated(&mut self, usage: &Value) {
        let tokens = |breakdown: &Value| breakdown.number("totalTokens")
            .or_else(|| breakdown.number("inputTokens").map(|input| input + breakdown.number("outputTokens").unwrap_or(0.0))).map(|tokens| tokens as u64);
        // Lo que lleva gastado la conversación entera.
        if let Some(total) = codex_api_usage(usage.field("total")) { self.api_usage = Some(total); }
        // La última petición al modelo es lo que ocupa ahora la conversación en la ventana.
        let Some(used) = tokens(usage.field("last")) else { return };
        let window = usage.number("modelContextWindow").filter(|window| *window > 0.0).map(|window| window as u64)
            .or_else(|| self.usage.as_ref().and_then(|usage| usage.window));
        self.usage = Some(ContextUsage { used, window, total: tokens(usage.field("total")), ..ContextUsage::default() });
    }
}

fn turn_mark(turn_id: &str, position: usize) -> String { if turn_id.is_empty() { format!("t-{position}") } else { format!("t-{turn_id}") } }

/// Una pregunta de Codex. Sin opciones es abierta; `isOther` dice si admite otra respuesta y `isSecret`, si no debe verse.
fn asked(question: &Value) -> Value {
    let options: Vec<Value> = question.list("options").iter().filter(|option| option.is_object())
        .map(|option| json!({ "label": option.text("label"), "description": option.text("description") })).collect();
    json!({ "id": question.text("id"), "header": question.text("header"), "question": question.text("question"), "multiSelect": false, "options": options,
        "isOther": question.field("isOther") != &Value::Bool(false), "isSecret": question.flag("isSecret") })
}
