//! Lo que la persona manda a Trex CLI: mensajes, la cola, y detener el turno. De `src/hooks/useTrexChat.ts`.
//!
//! El CLI lleva un turno cada vez. Un envío normal no sale si hay otro en marcha; uno inmediato interrumpe el turno,
//! espera a que el CLI confirme que terminó y entonces se manda.
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::reducer::TrexAction;
use super::session::{opened, ActiveTurn, Attempt, Inner, Outcome, Ready, TrexSession, CANCELLED, RECOVERY_BLOCKED};
use crate::backend::{BoxFuture, Failure};
use crate::chat::{BaseAction, Tone};
use crate::json::{truthy, Fields};
use crate::process::run_now;
use crate::queue::{deliver_inbox, InboxDelivery, INBOX_WAKE};
use crate::session::{ChatSession, Outgoing};

/// Cuánto se espera a que termine el turno interrumpido.
const SETTLE_LIMIT: Duration = Duration::from_secs(30);
/// Lo que admite el CLI en un mensaje. Si la cola trae más, la lee él por partes.
const MAX_IMAGES: usize = 16;
const MAX_IMAGE_DATA: usize = 24 * 1024 * 1024;

/// Deja de esperar si la persona detiene el envío.
async fn until_cancelled<T>(signal: &CancellationToken, work: impl Future<Output = T>) -> Outcome<T> {
    tokio::select! {
        biased;
        () = signal.cancelled() => Err(CANCELLED.into()),
        value = work => Ok(value),
    }
}

impl Inner {
    /// Apunta cómo va un envío, si no lo sustituyó otro.
    fn track(&mut self, attempt: &Attempt) {
        if let Some(sending) = self.sending.as_mut().filter(|sending| sending.id == attempt.id) { *sending = attempt.clone(); }
    }
}

impl TrexSession {
    /// Es `false` si no salió. Un envío inmediato puede quedar incierto: ya escrito y sin confirmar.
    pub(super) fn submit(self: Arc<Self>, message: Outgoing, immediate: bool) -> BoxFuture<bool> {
        run_now(async move {
            let (mut attempt, previous, ready, generation) = {
                let mut inner = self.lock();
                let blocked = inner.sending.as_ref().is_some_and(|sending| !immediate || !sending.issued) || (!immediate && inner.turn.is_some());
                if !inner.mounted || blocked { return false; }
                // El anterior ya se escribió: dejar de esperarlo no lo retira, y su turno sigue apuntado hasta que termine.
                inner.cancel_sending();
                let previous = inner.turn.clone();
                let mut attempt = Attempt { id: self.backend.uuid(), signal: CancellationToken::new(), issued: false, displayed: false };
                inner.sending = Some(attempt.clone());
                match &previous {
                    Some(turn) => self.dispatch(&mut inner, BaseAction::InterruptSend { id: turn.id.clone() }),
                    None => self.show_message(&mut inner, &mut attempt, &message),
                }
                let ready = self.begin(&mut inner);
                (attempt, previous, ready, inner.generation)
            };
            let outcome = self.carry_out(&mut attempt, previous, ready, generation, &message).await;
            let mut inner = self.lock();
            let cancelled = attempt.signal.is_cancelled();
            attempt.signal.cancel();
            if inner.sending.as_ref().is_some_and(|sending| sending.id == attempt.id) { inner.sending = None; }
            let Err(reason) = outcome else { return true };
            match (cancelled, attempt.displayed) {
                (true, true) if !attempt.issued => self.dispatch(&mut inner, BaseAction::CancelSend { id: attempt.id }),
                (true, _) => {}
                (false, true) => {
                    let now = self.backend.now();
                    self.dispatch(&mut inner, TrexAction::Failed { id: &attempt.id, message: &reason, now });
                }
                (false, false) => self.notify(&mut inner, Tone::Error, reason),
            }
            false
        })
    }

    fn show_message(&self, inner: &mut Inner, attempt: &mut Attempt, message: &Outgoing) {
        attempt.displayed = true;
        inner.track(attempt);
        let text = message.display.as_ref().unwrap_or(&message.text).clone();
        self.dispatch(inner, BaseAction::Send { id: attempt.id.clone(), text, previews: message.previews.clone(), now: self.backend.now() });
    }

    fn check_attempt(&self, inner: &Inner, attempt: &Attempt, generation: u64, process: &str) -> Outcome {
        if attempt.signal.is_cancelled() { return Err(CANCELLED.into()); }
        let current = inner.mounted && inner.generation == generation && inner.process.as_deref() == Some(process) && self.process.is_current(process);
        if !current { return Err("La sesión de Trex CLI se sustituyó durante el envío.".into()); }
        if inner.recovery { Err(RECOVERY_BLOCKED.into()) } else { Ok(()) }
    }

    async fn carry_out(self: &Arc<Self>, attempt: &mut Attempt, previous: Option<ActiveTurn>, ready: Ready, generation: u64, message: &Outgoing) -> Outcome {
        until_cancelled(&attempt.signal, opened(ready)).await??;
        let (process, stopping) = {
            let mut inner = self.lock();
            let process = inner.process.clone().unwrap_or_default();
            self.check_attempt(&inner, attempt, generation, &process)?;
            let mut stopping = None;
            if let Some(turn) = &previous {
                if turn.process != process || inner.conversation.as_ref() != Some(&turn.session) { return Err("El turno anterior pertenece a otra sesión de Trex CLI.".into()); }
                if inner.turn.as_ref().is_some_and(|active| active.id == turn.id) {
                    let params = json!({ "sessionId": turn.session, "messageId": turn.id });
                    stopping = Some((turn.settled.clone(), self.request(&mut inner, &process, "turn/interrupt", params)));
                }
            }
            (process, stopping)
        };
        if let Some((settled, reply)) = stopping {
            let unsettled = "Trex CLI no confirmó el fin del turno anterior. Revisa la sesión antes de reintentar el envío.";
            let settling = async { tokio::time::timeout(SETTLE_LIMIT, settled.cancelled()).await.map_err(|_| unsettled.to_string()) };
            let accepted = async { self.answered(reply).await.1.map(|_| ()) };
            until_cancelled(&attempt.signal, async { tokio::try_join!(settling, accepted) }).await??;
        }
        let reply = {
            let mut inner = self.lock();
            self.check_attempt(&inner, attempt, generation, &process)?;
            if previous.is_some() { self.show_message(&mut inner, attempt, message); }
            attempt.issued = true;
            inner.track(attempt);
            let session = inner.conversation.clone().unwrap_or_default();
            let Outgoing { text, images, display, .. } = message;
            let params = json!({ "sessionId": session, "messageId": attempt.id, "text": text, "display": display.as_ref().unwrap_or(text), "images": images,
                "model": inner.choices.model, "effort": inner.choices.effort });
            inner.turn = Some(ActiveTurn { id: attempt.id.clone(), process: process.clone(), session, settled: CancellationToken::new(), inbox_wake: text == INBOX_WAKE });
            self.request(&mut inner, &process, "turn/start", params)
        };
        let (inner, answer) = until_cancelled(&attempt.signal, self.answered(reply)).await?;
        let answer = answer?;
        self.check_attempt(&inner, attempt, generation, &process)?;
        if answer.flag("accepted") { Ok(()) } else { Err("Trex CLI no confirmó la aceptación del mensaje. Revisa la sesión antes de reintentar.".into()) }
    }

    pub(super) fn stop_turn(self: &Arc<Self>) {
        let mut inner = self.lock();
        let mut stopped = inner.state.pending_message_ids.clone();
        if let Some(attempt) = inner.sending.clone() {
            attempt.signal.cancel();
            if attempt.displayed && !attempt.issued { self.dispatch(&mut inner, BaseAction::CancelSend { id: attempt.id }); }
            else if attempt.issued { stopped.insert(0, attempt.id); }
        }
        stopped.extend(inner.turn.as_ref().map(|turn| turn.id.clone()));
        for id in stopped { self.dispatch(&mut inner, BaseAction::InterruptSend { id }); }
        let Some((process, session)) = inner.connection() else { return };
        let mut params = json!({ "sessionId": session });
        if let Some(turn) = &inner.turn { params["messageId"] = json!(turn.id); }
        self.ask_and_report(&mut inner, &process, "turn/interrupt", params, |_, _, _| {});
    }

    // --- La cola --------------------------------------------------------------------

    /// La cola viaja como el siguiente turno: una sola petición, sin que el modelo tenga que leerla. Si trae más imágenes
    /// de las que caben en un mensaje, se le pide que la lea.
    pub(super) fn deliver_queue(self: Arc<Self>) -> BoxFuture<bool> {
        run_now(async move {
            if !self.lock().mounted { return false; }
            let failed = |failure: Failure| {
                self.notice(Tone::Error, &format!("No se pudo leer la cola: {failure}"));
                false
            };
            let (reserved, too_big) = self.queue.inspect(|queue| {
                let images = || queue.receipt.as_ref().map_or(&queue.messages, |receipt| &receipt.messages).iter().flat_map(|message| &message.images);
                (queue.receipt.is_some(), images().count() > MAX_IMAGES || images().map(|image| image.data.len()).sum::<usize>() > MAX_IMAGE_DATA)
            });
            if too_big {
                // La tanda se cierra antes de despertar al CLI: un mensaje nuevo ya no se suma a ella.
                if !reserved { if let Err(failure) = self.queue.read(None).await { return failed(failure); } }
                let wake = Outgoing { text: INBOX_WAKE.into(), display: Some("Leer los mensajes en cola".into()), ..Outgoing::default() };
                return self.submit(wake, false).await;
            }
            let send = |delivery: InboxDelivery| {
                let message = Outgoing { text: delivery.text, images: delivery.images, previews: delivery.previews, display: Some(delivery.display) };
                let sent = self.clone().submit(message, false);
                async move { Ok(sent.await) }
            };
            let session = self.clone();
            let delivered = deliver_inbox(&self.queue, send, move || session.lock().mounted, |warning| self.notice(Tone::Warn, &warning)).await;
            delivered.unwrap_or_else(failed)
        })
    }

    /// Avisa al turno en curso de que hay mensajes en la cola: los lee él entre dos pasos.
    pub(super) fn announce_inbox(self: Arc<Self>) -> BoxFuture<Outcome> {
        run_now(async move {
            let reply = {
                let mut inner = self.lock();
                let turn = inner.turn.clone().filter(|turn| inner.mounted && !inner.recovery && inner.process.as_ref() == Some(&turn.process));
                let turn = turn.ok_or("Sin turno activo.")?;
                self.request(&mut inner, &turn.process, "inbox/available", json!({ "sessionId": turn.session, "messageId": turn.id }))
            };
            let answer = self.answered(reply).await.1?;
            if truthy(answer.field("notified")) { Ok(()) } else { Err("El turno ya terminó.".into()) }
        })
    }
}
