//! Lo que dice el servidor sin que nadie se lo pregunte: el progreso del turno, los permisos y la salida del proceso.
use std::sync::Arc;

use serde_json::{json, Value};

use super::connection::Incoming;
use super::protocol::acp_configs;
use super::reducer::AntigravityAction;
use super::session::{cancelled, AntigravitySession, Approval, Inner};
use crate::chat::{BaseAction, Decision, PermissionItem, ProviderRequest, QuestionChoice, Tone};
use crate::json::{number_text, record, Fields, Json};
use crate::launch::profiles::valid_acp_id;
use crate::session::SessionEvent;
use crate::text::len16;

/// Lo que se guarda si llega antes de saber cómo se llama la conversación, y cuántas cosas como mucho.
const EARLY: [&str; 11] = ["usage_update", "available_commands_update", "current_mode_update", "config_option_update", "subagent_update", "session_message",
    "session_message_chunk", "agent_message_chunk", "tool_call", "tool_call_update", "plan"];
const MAX_EARLY: usize = 128;
/// Lo que se recuerda de los mensajes de un historial.
const MAX_REPLAYED: usize = 4_000_000;

impl AntigravitySession {
    /// Atiende algo que llegó por la conexión que se abrió en `generation`.
    pub(super) fn receive(self: &Arc<Self>, generation: u64, incoming: Incoming) {
        let mut inner = self.lock();
        if !inner.is_current(generation) { return; }
        match incoming {
            Incoming::Notification { method, params } => if method == "session/update" { self.update(&mut inner, params.text("sessionId"), params.field("update")); },
            Incoming::Request { id, method, params } => self.asked(&mut inner, id, method, params),
            Incoming::Stderr(line) => self.dispatch(&mut inner, BaseAction::Stderr(line)),
            Incoming::Exit(code) => {
                self.subagents.disconnected();
                inner.disconnect();
                inner.active = None;
                inner.approvals.clear();
                self.dispatch(&mut inner, BaseAction::Exit(code));
                let _ = self.events.send(SessionEvent::Exited(code));
            }
        }
    }

    pub(super) fn update(&self, inner: &mut Inner, session: &str, update: &Value) {
        let Some(update) = record(update).filter(|_| valid_acp_id(session)) else { return };
        let kind = update.text("sessionUpdate");
        if inner.session.is_none() && inner.early.len() < MAX_EARLY && EARLY.contains(&kind) { return inner.early.push((session.into(), update.clone())); }
        if self.subagents.acp(session, update, inner.replay) { return; }
        if inner.session.as_deref() != Some(session) || inner.reader.observe(session, update) { return; }
        let content = update.field("content");
        if inner.replay && kind == "user_message_chunk" && content.text("type") == "text" && len16(&inner.replayed_text) < MAX_REPLAYED {
            inner.replayed_text.push_str(content.text("text"));
        }
        if kind == "config_option_update" { inner.configs = acp_configs(update.field("configOptions")); }
        let (turn, replay) = (inner.active.as_ref().map(|turn| turn.id.clone()), inner.replay);
        self.dispatch(inner, AntigravityAction::Update { session, update, turn: turn.as_deref(), replay });
    }

    /// Una petición del servidor. Solo se atienden los permisos del turno en curso y los de un subagente vivo.
    fn asked(&self, inner: &mut Inner, id: &Value, method: &str, params: &Json) {
        let Some(connection) = inner.connection.clone() else { return };
        if method != "session/request_permission" { return connection.reject(id); }
        let session = params.text("sessionId");
        let child = !inner.replay && self.subagents.is_acp_live(session);
        let turn = inner.active.as_ref().filter(|turn| !turn.stopped.is_cancelled() && inner.session.as_deref() == Some(session)).map(|turn| turn.id.clone());
        let options: Vec<&Value> = params.list("options").iter().filter(|option| option.field("optionId").is_string() && option.field("name").is_string()).collect();
        if (!child && turn.is_none()) || options.is_empty() { return drop(connection.reply(id, cancelled())); }

        let tool = params.field("toolCall");
        let (title, call) = (tool.text("title"), tool.text("toolCallId"));
        // El 1 y el «1» son peticiones distintas.
        let card = match id.as_str() { Some(id) => format!("acp-permission:string:{id}"), None => format!("acp-permission:number:{}", number_text(id.as_f64().unwrap_or_default())) };
        let or = |otherwise: &str| if title.is_empty() { otherwise.to_string() } else { title.to_string() };
        // Las preguntas llegan como un permiso cuyas opciones son las respuestas.
        let (tool_name, input) = if call.starts_with("interaction_") {
            let answers: Vec<Value> = options.iter().map(|option| json!({ "label": option["name"], "description": "" })).collect();
            let question = json!({ "id": card, "question": or("Elige una respuesta"), "options": answers, "multiSelect": false, "isOther": false });
            (String::from("AskUserQuestion"), Json::from_iter([("questions".to_string(), json!([question]))]))
        } else {
            (or("Acción de Antigravity"), tool.record("rawInput").cloned().unwrap_or_default())
        };
        let approval = Approval { card: card.clone(), id: id.clone(), params: params.clone(), turn: if child { None } else { turn } };
        match inner.approvals.iter_mut().find(|known| known.card == card) { Some(known) => *known = approval, None => inner.approvals.push(approval) }
        self.dispatch(inner, AntigravityAction::Permission(PermissionItem {
            id: card, tool_name, tool_use_id: Some(call).filter(|call| !call.is_empty()).map(str::to_string), input,
            description: if child { format!("Subagente · {title}") } else { title.into() },
            suggestions: Vec::new(), state: Decision::Pending, patch: None, request: Some(ProviderRequest { id: id.clone(), method: method.into() }),
        }));
    }

    /// La respuesta de la persona a un permiso o a una pregunta: siempre es una de las opciones que ofreció el servidor.
    pub(super) fn answer_card(self: &Arc<Self>, inner: &mut Inner, card: &str, allowed: bool, remember: bool, choices: &[QuestionChoice]) {
        let shown = inner.state.items.iter().filter_map(|item| item.as_permission()).find(|item| item.id == card && item.state == Decision::Pending);
        let Some(question) = shown.map(|item| item.tool_name == "AskUserQuestion") else { return };
        let (Some(at), Some(connection)) = (inner.approvals.iter().position(|approval| approval.card == card), inner.connection.clone()) else { return };
        let approval = &inner.approvals[at];
        let waiting = match &approval.turn {
            None => self.subagents.is_acp_live(approval.params.text("sessionId")),
            Some(turn) => inner.active.as_ref().is_some_and(|active| active.id == *turn && !active.stopped.is_cancelled()),
        };
        if !waiting { return; }
        let options = approval.params.list("options");
        let find = |key: &str, value: &str| options.iter().find(|option| option.field(key).as_str() == Some(value));
        let chosen = if question { choices.first().and_then(|choice| choice.selected.first()).and_then(|name| find("name", name)) } else {
            let (always, once) = if allowed { ("allow_always", "allow_once") } else { ("reject_always", "reject_once") };
            find("kind", if remember { always } else { once }).or_else(|| find("kind", once))
        };
        let Some(option) = chosen.and_then(|option| option.field("optionId").as_str()).map(str::to_string) else {
            return self.notify(inner, Tone::Error, "Antigravity no ofreció una opción compatible; no se concedió permiso.");
        };
        let approval = inner.approvals.remove(at);
        let written = connection.reply(&approval.id, json!({ "outcome": { "outcome": "selected", "optionId": option } }));
        let session = self.clone();
        tokio::spawn(async move {
            let written = written.await;
            let mut inner = session.lock();
            match written {
                Ok(()) => session.dispatch(&mut inner, BaseAction::Answer { id: approval.card, allowed }),
                Err(problem) => session.notify(&mut inner, Tone::Error, problem.to_string()),
            }
        });
    }
}
