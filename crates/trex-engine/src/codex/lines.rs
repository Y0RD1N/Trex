//! Lo que llega de Codex: respuestas, avisos y preguntas. De `handleLine` (`src/hooks/useCodexChat.ts`).
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

use super::gateways::planning_approval_allowed;
use super::items::is_picture;
use super::protocol::{answer_result, auto_approval, error_line, result_line};
use super::reducer::{id_text, CodexAction};
use super::session::{CodexSession, Inner, Problem, Stop};
use crate::backend::{AgentEvent, Failure};
use crate::chat::{allows_all, BaseAction, QueuedRead, Tone};
use crate::json::{parse, truthy, Fields, Json};
use crate::launch::api;
use crate::process::EventHandler;
use crate::queue::inbox::codex_inbox_receipt_id;
use crate::queue::{codex_inbox_content, QueueReceipt, ReadScope, INBOX_TOOL};
use crate::session::{ChatSession, SessionEvent};
use crate::text::trim;

/// Lo que la persona contesta con una tarjeta.
const ANSWERED_IN_CHAT: [&str; 4] = [
    "item/commandExecution/requestApproval", "item/fileChange/requestApproval", "item/tool/requestUserInput", "item/permissions/requestApproval",
];

/// El número de una petición propia, que Codex devuelve en su respuesta.
fn own_request(id: &Value) -> Option<u64> {
    let id = id.as_f64().or_else(|| trim(id.as_str()?).parse().ok())?;
    (id >= 0.0 && id.fract() == 0.0).then_some(id as u64)
}

impl CodexSession {
    /// Atiende en orden lo que dice un proceso. Tras una respuesta espera a que la reciba quien preguntó: lo que viene
    /// detrás de la que abre un hilo ya es de ese hilo.
    pub(super) fn event_handler(self: &Arc<Self>) -> EventHandler {
        let (sender, mut events) = mpsc::unbounded_channel::<(AgentEvent, String)>();
        let session = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some((event, process)) = events.recv().await {
                let Some(session) = session.upgrade() else { return };
                if !session.process.is_current(&process) { continue; }
                let attended = session.handle(event, &process);
                drop(session);
                if let Some(attended) = attended { let _ = attended.await; }
            }
        });
        Arc::new(move |event, process| { let _ = sender.send((event, process.to_string())); })
    }

    /// Devuelve, si era una respuesta que alguien espera, cuándo la habrá recibido.
    fn handle(self: &Arc<Self>, event: AgentEvent, process: &str) -> Option<oneshot::Receiver<()>> {
        match event {
            AgentEvent::Line(line) => return self.handle_line(&line, process),
            AgentEvent::Stderr(line) => self.dispatch(&mut self.lock(), BaseAction::Stderr(line)),
            AgentEvent::Exit(code) => self.exited(code),
        }
        None
    }

    fn handle_line(self: &Arc<Self>, line: &str, process: &str) -> Option<oneshot::Receiver<()>> {
        // Antes de que hable el servidor puede haber ruido de la consola.
        let mut message = parse(line).filter(Value::is_object)?;
        let mut inner = self.lock();
        if message.text("method").is_empty() {
            let id = own_request(message.field("id"))?;
            let result = if truthy(message.field("error")) {
                let reason = message.field("error").text("message");
                Err(Problem::Rejected(if reason.is_empty() { "Codex rechazó la petición.".into() } else { reason.into() }))
            } else { Ok(message.get_mut("result").map(Value::take).unwrap_or_default()) };
            return inner.settle(id, result);
        }
        let (id, method, params) = (message.field("id"), message.text("method"), message.field("params"));
        if let (Some(thread), Some(message)) = (&inner.active_thread, message.as_object()) {
            self.subagents.bind(thread);
            self.subagents.codex(message, false);
        }
        // Lo de otro hilo (un subagente, la conversación anterior) no es de este chat.
        if params.field("threadId").as_str().is_some_and(|thread| inner.active_thread.as_deref() != Some(thread)) { return None; }
        if id.is_null() {
            self.handle_notification(&mut inner, &message, process);
        } else if method == "item/tool/call" && params.field("tool") == INBOX_TOOL {
            drop(inner);
            self.read_inbox(id, params, process);
        } else {
            self.handle_request(&mut inner, &message, process);
        }
        None
    }

    fn receive(&self, inner: &mut Inner, message: &Value, process: &str) {
        self.dispatch(inner, CodexAction::Rpc { message, scope: process, now: self.backend.now() });
    }

    /// Algo que pregunta Codex. Casi todo lo contesta la persona con una tarjeta; el resto se contesta aquí, porque sin
    /// respuesta se quedaría esperando.
    fn handle_request(self: &Arc<Self>, inner: &mut Inner, message: &Value, process: &str) {
        let (id, method, params) = (message.field("id"), message.text("method"), message.field("params"));
        let card = ANSWERED_IN_CHAT.contains(&method);
        if self.planning_only && card && !planning_approval_allowed(Some(method), params) {
            self.receive(inner, message, process);
            self.dispatch(inner, BaseAction::Answer { id: format!("{process}:{}", id_text(id)), allowed: false });
            return self.write_or_report(result_line(id, &answer_result(method, params, false, false, &[])));
        }
        // Con «Permitir todo», un permiso que llegue (por ejemplo, de un turno que empezó antes) se acepta sin tarjeta.
        if !self.planning_only && allows_all(inner.choices.mode.as_deref().or(inner.state.permission_mode.as_deref())) {
            if let Some(result) = auto_approval(method, params) { return self.write_or_report(result_line(id, &result)); }
        }
        if card { return self.receive(inner, message, process); }
        if method != "mcpServer/elicitation/request" { return self.write_or_report(error_line(id, "trex no admite esta petición.")); }
        self.write_or_report(result_line(id, &json!({ "action": "decline", "content": null, "_meta": null })));
        self.notify(inner, Tone::Info, "Un servidor MCP pidió datos que el chat todavía no admite; se rechazó la petición.");
    }

    fn handle_notification(self: &Arc<Self>, inner: &mut Inner, message: &Value, process: &str) {
        let (method, params) = (message.text("method"), message.field("params"));
        let turn = Some(params.field("turn").text("id")).filter(|turn| !turn.is_empty());
        match (method, turn) {
            ("turn/started", Some(turn)) => self.turn_known(inner, turn),
            ("turn/completed", turn) => {
                if let Some(turn) = turn { inner.complete_turn(turn); }
                if turn.is_none() || turn == inner.turn_id.as_deref() { inner.turn_id = None; }
                if turn.is_some() && turn == inner.stop.turn.as_deref() { inner.stop = Stop::default(); }
            }
            ("item/completed", _) if is_picture(params.field("item")) => self.keep_picture(params.field("item")),
            ("item/completed", _) => if let Some(receipt) = codex_inbox_receipt_id(params.field("item")) { self.confirm_receipt(receipt, process); },
            _ => {}
        }
        self.receive(inner, message, process);
        if method != "skills/changed" { return; }
        let params = Self::skills_params(&inner.options.cwd, false);
        let reply = self.request(inner, "skills/list", params, None);
        tokio::spawn(self.clone().show_skills(reply));
    }

    /// Lleva una imagen a la biblioteca del proyecto. Con las imágenes apagadas en este chat, el servidor no la guarda.
    pub(super) fn keep_picture(&self, item: &Value) { api::send(&*self.backend, "images_import", json!({ "session": self.session_id, "item": item })); }

    /// El proceso terminó: lo que se esperaba de él ya no llegará.
    fn exited(self: &Arc<Self>, code: Option<i32>) {
        self.subagents.disconnected();
        let mut inner = self.lock();
        inner.startup_epoch += 1;
        inner.thread_generation += 1;
        inner.delivery_epoch += 1;
        (inner.ready_process, inner.process_ready, inner.gateway, inner.gateway_thread) = (None, None, None, None);
        inner.cancel_deferred();
        inner.reject_pending("Codex se cerró.");
        (inner.thread, inner.active_thread, inner.turn_id, inner.stop) = (None, None, None, Stop::default());
        self.dispatch(&mut inner, BaseAction::Exit(code));
        let _ = self.events.send(SessionEvent::Exited(code));
    }
}

// --- La cola durante un turno ------------------------------------------------------

impl CodexSession {
    /// Codex lee la cola con la herramienta de Trex. Los mensajes cuentan como leídos cuando la respuesta ya está escrita.
    fn read_inbox(self: &Arc<Self>, id: &Value, params: &Value, process: &str) {
        let reading = if params.record("arguments").is_some_and(Json::is_empty) {
            self.inbox_requests.read(&json!([process, id]).to_string(), || self.queue.read(Some(ReadScope::Early)))
        } else { Box::pin(async { Err(Failure::from("La herramienta de cola no acepta argumentos.")) }) };
        let (session, id, process) = (self.clone(), id.clone(), process.to_string());
        tokio::spawn(async move {
            let snapshot = reading.await;
            if !session.process.is_current(&process) { return; }
            let receipt = match snapshot {
                Ok(snapshot) => snapshot.receipt,
                Err(failure) => {
                    let text = format!("No se pudo leer la cola: {failure}");
                    return session.write_or_report(result_line(&id, &json!({ "contentItems": [{ "type": "inputText", "text": text }], "success": false })));
                }
            };
            let answer = result_line(&id, &json!({ "contentItems": codex_inbox_content(receipt.as_ref()), "success": true }));
            let outcome = match (session.process.write_latest(answer).await, &receipt) {
                (Ok(()), Some(receipt)) if session.process.is_current(&process) => session.acknowledge(receipt, process).await,
                (written, _) => written,
            };
            if let Err(failure) = outcome { session.notice(Tone::Error, &format!("La entrega de la cola quedó pendiente: {failure}")); }
        });
    }

    /// Codex leyó la cola por otro camino (MCP) y su resultado lleva el recibo: si es el guardado, ya está entregado.
    fn confirm_receipt(self: &Arc<Self>, receipt_id: String, process: &str) {
        let (session, process, loading) = (self.clone(), process.to_string(), self.queue.load());
        tokio::spawn(async move {
            let outcome = match loading.await {
                Ok(snapshot) => match snapshot.receipt.filter(|receipt| receipt.id == receipt_id && session.process.is_current(&process)) {
                    Some(receipt) => session.acknowledge(&receipt, process).await,
                    None => Ok(()),
                },
                Err(failure) => Err(failure),
            };
            if let Err(failure) = outcome { session.notice(Tone::Error, &format!("La confirmación de la cola quedó pendiente: {failure}")); }
        });
    }

    /// Pone en el hilo los mensajes de un recibo y lo confirma.
    async fn acknowledge(self: &Arc<Self>, receipt: &QueueReceipt, process: String) -> Result<(), Failure> {
        self.dispatch(&mut self.lock(), BaseAction::QueuedRead { messages: receipt.messages.iter().map(QueuedRead::from).collect() });
        let session = self.clone();
        self.queue.ack(&receipt.id, move || session.process.is_current(&process)).await.map(|_| ())
    }
}
