//! Lo que escribe la persona: va al principal, con el contexto del equipo si es lo primero que se le pide.
use std::sync::Arc;

use serde_json::json;
use tokio::sync::oneshot;

use super::model::{team_planning_context, TeamPhase, TeamSetup};
use super::session::{Inner, TeamSession};
use crate::backend::Failure;
use crate::handoff::{build_handoff_prompt, load_handoff, prepare_handoff, without_git_snapshot, GitSnapshot};
use crate::queue::INBOX_WAKE;
use crate::session::{Outgoing, TeamBinding};
use crate::text::trim;

/// Un mensaje que se está enviando.
struct Sending {
    reservation: u64,
    token: u64,
    binding: TeamBinding,
    /// Se empezó a escribir al principal: si algo falla, no se sabe si llegó.
    dispatched: bool,
}

impl Sending {
    fn is_valid(&self, inner: &Inner) -> bool { inner.mounted && self.token == inner.generation && inner.team.epoch == self.binding.epoch && !inner.team.phase.stopped() }
}

impl TeamSession {
    /// `true` cuando el principal lo recibió o, si un subagente está trabajando y el principal también escribe, cuando quedó en
    /// su cola.
    pub(super) async fn send_message(self: Arc<Self>, message: Outgoing) -> bool {
        let (mut sending, round) = {
            let mut inner = self.enter();
            if inner.locked() || inner.reservation.is_some() { return false; }
            let reservation = inner.next_serial();
            inner.reservation = Some(reservation);
            // La vuelta en curso puede estar a punto de dar el proyecto a un subagente.
            let round = (inner.team.master.can_write && inner.ticking).then(|| {
                let (done, wait) = oneshot::channel();
                inner.waiters.push(done);
                wait
            });
            (Sending { reservation, token: inner.generation, binding: inner.binding(), dispatched: false }, round)
        };
        if let Some(round) = round { let _ = round.await; }
        let sent = self.send_to_principal(&mut sending, message).await;
        let mut inner = self.enter();
        let accepted = sent.unwrap_or_else(|error| {
            if sending.is_valid(&inner) {
                if sending.dispatched { self.stop(&mut inner, "La entrega del mensaje no se pudo confirmar. Revisa el historial antes de reanudar."); } else { inner.say(error); }
            }
            false
        });
        if inner.reservation == Some(sending.reservation) { inner.reservation = None; inner.set_preparing(false); }
        accepted
    }

    async fn send_to_principal(&self, sending: &mut Sending, message: Outgoing) -> Result<bool, String> {
        let wake = message.text == INBOX_WAKE;
        let news = {
            let inner = self.enter();
            if !sending.is_valid(&inner) { return Ok(false); }
            self.ask("agent_team_poll", json!(sending.binding))
        };
        let value = news.await.map_err(text)?;
        let queued = {
            let inner = self.enter();
            if !sending.is_valid(&inner) || value.phase != TeamPhase::Running { return Ok(false); }
            // Mientras un subagente trabaja, un principal que también escribe espera su turno.
            let waits = inner.team.master.can_write && value.tasks.iter().any(|task| task.status.is_issued());
            if waits && wake { return Ok(false); }
            waits.then(|| inner.principal().session.queue())
        };
        if let Some(queue) = queued {
            let message = queue.message(message.text, message.images, message.previews, None);
            return queue.enqueue(message).await.map(|_| true).map_err(text);
        }

        let setup = self.enter().team.setup.clone();
        let mut outgoing = match &setup {
            Some(setup) => match self.first_prompt(sending, setup, &message).await? { Some(prompt) => prompt, None => return Ok(false) },
            None => message.text.clone(),
        };
        let accepted = {
            let mut inner = self.enter();
            if !sending.is_valid(&inner) { return Ok(false); }
            if !inner.notes.is_empty() && !wake {
                let notes: Vec<String> = inner.notes.iter().map(|note| format!("- {note}")).collect();
                outgoing = format!("Cambio de permisos del equipo (vigente desde ahora; trex_team_members muestra el estado actual):\n{}\n\n{outgoing}", notes.join("\n"));
            }
            inner.change(|team| (team.phase, team.error) = (TeamPhase::Running, None));
            inner.epoch.waiting_reports = false;
            sending.dispatched = true;
            let principal = inner.principal().session.clone();
            if outgoing == INBOX_WAKE { principal.deliver_queued() }
                else { principal.send(Outgoing { text: outgoing, images: message.images, previews: message.previews, display: message.display.or(Some(message.text)) }) }
        };
        let accepted = accepted.await;

        let mut inner = self.enter();
        if !sending.is_valid(&inner) { return Ok(false); }
        if accepted { inner.notes.clear(); }
        if setup.is_some() {
            if accepted { inner.change(|team| team.setup = None); }
            else { self.stop(&mut inner, "No se pudo confirmar el primer mensaje. Revisa el historial antes de reanudar; no se reenviará automáticamente."); }
        }
        Ok(accepted)
    }

    /// La primera idea, con quiénes son los del equipo, el contexto que hereda el chat y cómo está el proyecto. `None` si ya no
    /// hay que enviarla.
    async fn first_prompt(&self, sending: &Sending, setup: &TeamSetup, message: &Outgoing) -> Result<Option<String>, String> {
        self.enter().set_preparing(true);
        let prior = match &setup.context { Some(context) => Some(load_handoff(&*self.backend, &context.id).await.map_err(text)?), None => None };
        let context = {
            let inner = self.enter();
            if !sending.is_valid(&inner) { return Ok(None); }
            let idea = if trim(&message.text).is_empty() && !message.images.is_empty() { "Analiza las imágenes adjuntas y ayúdame a planificar la idea. Pregunta si necesitas más contexto." } else { &message.text };
            // Abajo se adjunta el estado de Git de ahora: sobra el que se guardó con el contexto heredado.
            let prior = prior.as_ref().map(|prior| without_git_snapshot(&prior.content));
            team_planning_context(&inner.team, idea, &self.source(&inner, "Planificación del equipo".into()), prior, self.backend.now())?
        };
        // El principal planifica con la rama y el estado; quien revisa recibe los cambios cuando le toca.
        let prepared = prepare_handoff(&*self.backend, &context, GitSnapshot::Status).await.map_err(text)?;
        let inner = self.enter();
        if !sending.is_valid(&inner) { return Ok(None); }
        let access = if inner.team.master.can_write { "Puedes editar respetando tus permisos y ceder el proyecto al terminar tu turno." } else { "No implementes directamente." };
        build_handoff_prompt(&prepared, &format!("Atiende la idea del usuario. Planifica, delega según el equipo configurado y revisa los resultados. {access}")).map(Some)
    }
}

fn text(error: Failure) -> String { error.to_string() }
