//! Lo que llega de Trex CLI: respuestas, avisos del turno y sus lecturas de la cola. De `src/hooks/useTrexChat.ts`.
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

use super::protocol::{rejection, trex_error, trex_result};
use super::reducer::TrexAction;
use super::session::{Delivered, Inner, Outcome, TrexSession, RECOVERY_NOTICE};
use crate::backend::AgentEvent;
use crate::chat::{BaseAction, QueuedRead, Tone};
use crate::json::{number_text, parse, truthy, Fields};
use crate::process::EventHandler;
use crate::queue::{QueueAnswer, ReadScope};
use crate::session::{ChatSession, SessionEvent};

impl TrexSession {
    /// Atiende en orden lo que dice un proceso. Tras una respuesta espera a que la reciba quien preguntó: lo que viene
    /// detrás de la que abre la conversación ya es de esa conversación.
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
        let mut message = parse(line).filter(Value::is_object)?;
        let identified = message.field("id").is_string() || message.field("id").is_number();
        let mut inner = self.lock();
        if identified && !message.field("method").is_string() {
            let id = message.text("id").to_string();
            if !inner.asked(&id, process) { return None; }
            let result = if truthy(message.field("error")) { Err(rejection(message.field("error"))) } else {
                Ok(message.get_mut("result").map(Value::take).filter(Value::is_object).unwrap_or_else(|| json!({})))
            };
            return inner.settle(&id, result);
        }
        let (method, params) = (message.text("method"), message.field("params"));
        match method {
            "inbox/read" if identified => {
                drop(inner);
                self.read_inbox(message.field("id"), params, process);
            }
            "inbox/consumed" => self.confirm_inbox(&inner, params, process),
            _ => self.handle_notification(&mut inner, method, params, process),
        }
        None
    }

    fn handle_notification(&self, inner: &mut Inner, method: &str, params: &Value, process: &str) {
        let turn = inner.turn.clone().filter(|turn| params.field("messageId") == &turn.id);
        if turn.is_some() && inner.is_conversation(params.field("sessionId")) {
            if method == "inbox/deferred" {
                return self.notify(inner, Tone::Warn, "No se pudo leer la indicación. La tarea continúa y el mensaje sigue en la cola.");
            }
            if method == "provider/retry" {
                let seconds = (params.number("delayMs").unwrap_or(0.0) / 1000.0).ceil();
                self.notify(inner, Tone::Info, format!("La API está temporalmente ocupada. Próximo intento en {} s.", number_text(seconds)));
            }
        }
        // El aviso final tiene que ser del turno en curso, en su proceso y en su conversación.
        let ended = turn.filter(|turn| method == "turn/completed" && turn.process == process && params.field("sessionId") == &turn.session);
        let uncertain = ended.is_some() && params.flag("recoveryRequired");
        let discovered = uncertain && !inner.recovery;
        inner.recovery |= uncertain;
        self.dispatch(inner, TrexAction::Event { method, params, now: self.backend.now() });
        // Dicho al momento: si no, solo se descubre al escribir y fallar el envío.
        if discovered { self.notify(inner, Tone::Warn, RECOVERY_NOTICE); }
        if let Some(turn) = ended {
            inner.turn = None;
            turn.settled.cancel();
        }
    }

    /// El proceso terminó: lo que se esperaba de él ya no llegará.
    fn exited(&self, code: Option<i32>) {
        let mut inner = self.lock();
        inner.cancel_sending();
        (inner.turn, inner.process) = (None, None);
        inner.restart_later();
        inner.reject_pending("Trex CLI se cerró antes de responder.");
        self.dispatch(&mut inner, BaseAction::Exit(code));
        let _ = self.events.send(SessionEvent::Exited(code));
    }
}

// --- La cola durante un turno ------------------------------------------------------

impl TrexSession {
    /// El CLI lee la cola: él solo entre dos pasos (`automatic`) o porque el modelo lo pidió. Solo puede hacerlo un turno
    /// en marcha, y repetir la petición devuelve los mismos mensajes.
    fn read_inbox(self: &Arc<Self>, id: &Value, params: &Value, process: &str) {
        let message = params.text("messageId").to_string();
        let (active, wake) = {
            let inner = self.lock();
            let active = inner.is_conversation(params.field("sessionId")) && inner.state.pending_message_ids.contains(&message);
            (active, inner.turn.as_ref().is_some_and(|turn| turn.id == message && turn.inbox_wake))
        };
        let reading = active.then(|| {
            let scope = if wake { None } else if params.flag("automatic") { Some(ReadScope::Native) } else { Some(ReadScope::Early) };
            self.inbox_requests.read(&json!([process, id]).to_string(), || self.queue.read(scope))
        });
        let (session, id, process) = (self.clone(), id.clone(), process.to_string());
        tokio::spawn(async move {
            let Err(reason) = session.answer_inbox(reading, &id, message, wake, &process).await else { return };
            if session.process.is_current(&process) { let _ = session.process.write(&process, trex_error(&id, &reason)).await; }
        });
    }

    async fn answer_inbox(&self, reading: Option<QueueAnswer>, id: &Value, message: String, wake: bool, process: &str) -> Outcome {
        let reading = reading.ok_or("La petición pertenece a un turno que ya no está activo.")?;
        let receipt = reading.await.map_err(|failure| failure.to_string())?.receipt;
        {
            let mut inner = self.lock();
            // Lo que se añada después de esa primera lectura ya se rige por cómo se guardó.
            if let Some(turn) = inner.turn.as_mut().filter(|turn| wake && turn.id == message) { turn.inbox_wake = false; }
            if !self.process.is_current(process) { return Ok(()); }
            if let Some(receipt) = &receipt { inner.receipts.insert(receipt.id.clone(), Delivered { process: process.into(), message, receipt: receipt.clone() }); }
        }
        let (receipt_id, messages) = receipt.map(|receipt| (receipt.id, receipt.messages)).unzip();
        let answer = trex_result(id, &json!({ "receiptId": receipt_id, "messages": messages.unwrap_or_default() }));
        self.process.write(process, answer).await.map_err(|failure| failure.to_string())
    }

    /// El modelo ya tiene esos mensajes: salen de la cola y aparecen en el hilo.
    fn confirm_inbox(self: &Arc<Self>, inner: &Inner, params: &Value, process: &str) {
        let receipt = params.text("receiptId");
        let known = inner.receipts.get(receipt).is_some_and(|delivered| delivered.process == process && params.field("messageId") == &delivered.message);
        if !known || !inner.is_conversation(params.field("sessionId")) { return; }
        let (session, name) = (self.clone(), process.to_string());
        let confirming = self.queue.ack(receipt, move || session.process.is_current(&name));
        let (session, receipt, process) = (self.clone(), receipt.to_string(), process.to_string());
        tokio::spawn(async move {
            if let Err(failure) = confirming.await { return session.notice(Tone::Error, &format!("La confirmación de la cola sigue pendiente: {failure}")); }
            if !session.process.is_current(&process) { return; }
            let mut inner = session.lock();
            let Some(delivered) = inner.receipts.remove(&receipt) else { return };
            session.dispatch(&mut inner, BaseAction::QueuedRead { messages: delivered.receipt.messages.iter().map(QueuedRead::from).collect() });
        });
    }
}
