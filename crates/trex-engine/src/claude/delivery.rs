//! Lo que se manda a Claude: mensajes, la cola, ediciones e interrupciones. De `src/hooks/useClaudeChat.ts`.
use std::sync::Arc;

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::protocol::{control_line, inbox_delivery_line, user_message_line};
use super::reducer::ClaudeAction;
use super::session::{expect_confirmation, still_wanted, while_current, ClaudeSession, Confirmation, Control, Inner, Place, Problem, Ready, Request, Rollback};
use super::startup::{config_dir, Branch, Launch};
use crate::backend::BoxFuture;
use crate::chat::commands::claude_skill_text;
use crate::chat::{BaseAction, ChatItem, OutgoingImage, SkillInfo, Tone};
use crate::launch::api::claude_rewind_point;
use crate::launch::safety::assert_claude_planning_mode;
use crate::process::run_now;
use crate::queue::inbox::claude_inbox_initialize;
use crate::queue::{deliver_inbox, InboxDelivery, InboxPart, INBOX_WAKE};
use crate::session::{ChatSession, Delivery, Outgoing};

const NOT_ACTIVE: &str = "La sesión de Claude no está activa.";

/// Lo que lleva un turno: un mensaje de la persona o lo que esperaba en la cola.
enum Content { Message { text: String, images: Vec<OutgoingImage> }, Queued(Vec<InboxPart>) }

impl Content {
    fn line(&self, skills: &[SkillInfo], id: &str) -> String {
        match self {
            Self::Message { text, images } => user_message_line(&claude_skill_text(text, skills), images, Some(id)),
            Self::Queued(parts) => inbox_delivery_line(parts, Some(id)),
        }
    }
}

/// Una edición en curso.
struct Edit {
    launch: Launch,
    /// La conversación y el mensaje que se reemplaza.
    conversation: String,
    replaced: String,
    message: Outgoing,
    /// Las skills que había al pedirla.
    skills: Vec<SkillInfo>,
    /// El mensaje nuevo, desde que se ve en el hilo.
    sent: Option<String>,
    confirmation: Option<Confirmation>,
}

// --- Cancelar ----------------------------------------------------------------------

impl ClaudeSession {
    /// Claude ya tiene ese mensaje: lo que se mande después espera a que confirme que lo dejó.
    fn interrupt_issued(&self, inner: &mut Inner, id: &str) {
        inner.cancellation.get_or_insert_default().add(id);
        self.dispatch(inner, BaseAction::InterruptSend { id: id.into() });
    }

    /// Retira lo que todavía no terminó de salir, menos `except`.
    pub(super) fn cancel_requests(&self, inner: &mut Inner, except: Option<&CancellationToken>) {
        let (kept, cancelled) = std::mem::take(&mut inner.requests).into_iter().partition(|request| Some(&request.token) == except);
        inner.requests = kept;
        let cancelled: Vec<Request> = cancelled;
        for request in cancelled {
            match request.id {
                Some(id) if inner.issued.contains(&id) => self.interrupt_issued(inner, &id),
                Some(id) => self.dispatch(inner, BaseAction::CancelSend { id }),
                None => {}
            }
            if let Some(edit) = request.edit { inner.roll_back(edit); }
            request.token.cancel();
        }
    }

    /// Al sustituir el proceso, lo que contestara a esos mensajes ya no puede llegar a esta conversación.
    pub(super) fn invalidate_issued(&self, inner: &mut Inner) {
        for id in std::mem::take(&mut inner.issued) { self.dispatch(inner, BaseAction::CancelSend { id }); }
        if let Some(cancellation) = inner.cancellation.take() { let _ = cancellation.released.set(()); }
    }

    /// Un mensaje que se canceló mientras salía.
    fn withdraw(&self, inner: &mut Inner, id: String) {
        let action = if inner.issued.contains(&id) { BaseAction::InterruptSend { id } } else { BaseAction::CancelSend { id } };
        self.dispatch(inner, action);
    }

    pub(super) fn stop_turns(self: &Arc<Self>) {
        let mut inner = self.lock();
        let busy = inner.busy();
        for id in inner.issued.clone() { self.interrupt_issued(&mut inner, &id); }
        self.cancel_requests(&mut inner, None);
        let Some(process) = inner.ready_process.clone().filter(|process| busy && self.process.is_current(process)) else { return };
        let written = self.write(&process, control_line(&self.local_id(), &json!({ "subtype": "interrupt" })));
        self.report(&inner, written);
    }
}

// --- Enviar --------------------------------------------------------------------------

impl ClaudeSession {
    pub(super) fn send_message(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> {
        if message.text == INBOX_WAKE { return self.deliver_queue(); }
        let Outgoing { text, images, previews, display } = message;
        self.issue(display.unwrap_or_else(|| text.clone()), previews, Content::Message { text, images })
    }

    /// Lo que esperaba en la cola va como el siguiente turno: una sola petición, sin pedir a Claude que la lea.
    pub(super) fn deliver_queue(self: Arc<Self>) -> BoxFuture<bool> {
        run_now(async move {
            if !self.lock().mounted { return false; }
            let session = self.clone();
            let send = |delivery: InboxDelivery| {
                let sent = self.clone().issue(delivery.display, delivery.previews, Content::Queued(delivery.parts));
                async move { Ok(sent.await) }
            };
            let delivered = deliver_inbox(&self.queue, send, move || session.lock().mounted, |warning| self.notice(Tone::Warn, &warning)).await;
            delivered.unwrap_or_else(|failure| {
                self.notice(Tone::Error, &format!("No se pudo leer la cola: {failure}"));
                false
            })
        })
    }

    /// Claude recoge solo, entre un paso y el siguiente, lo que se le escribe durante un turno. Puede juntar varios mensajes
    /// en un mismo resultado, así que se sigue como cualquier otro envío.
    pub(super) fn steer_turn(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> {
        run_now(async move {
            { let inner = self.lock(); if !inner.mounted || inner.issued.is_empty() || inner.cancellation.is_some() { return Delivery::Defer; } }
            if self.send_message(message).await { Delivery::Accepted } else { Delivery::Uncertain }
        })
    }

    /// Enseña un mensaje en el hilo y se lo escribe a Claude en cuanto esté listo. Es `false` si no llegó a salir.
    fn issue(self: Arc<Self>, display: String, previews: Vec<String>, content: Content) -> BoxFuture<bool> {
        run_now(async move {
            let (id, token) = (self.backend.uuid(), CancellationToken::new());
            let Some(outcome) = self.deliver(&id, &token, (display, previews), content).await.transpose() else { return false };
            let mut inner = self.lock();
            inner.take_request(&token);
            match outcome {
                Ok(()) => return true,
                Err(_) if token.is_cancelled() => self.withdraw(&mut inner, id),
                Err(problem) => self.dispatch(&mut inner, ClaudeAction::SendFailed { id: &id, message: &format!("No se pudo enviar el mensaje: {problem}") }),
            }
            false
        })
    }

    /// `shown` es lo que se ve en el hilo. `None` si el chat ya estaba cerrado.
    async fn deliver(self: &Arc<Self>, id: &str, token: &CancellationToken, shown: (String, Vec<String>), content: Content) -> Result<Option<()>, Problem> {
        let (released, mut announcement, mut turn, direct) = {
            let mut inner = self.lock();
            if !inner.mounted { return Ok(None); }
            inner.requests.push(Request { token: token.clone(), id: Some(id.into()), edit: None });
            let (mut announcement, turn) = (Place::last_in(&mut inner.announcing), Place::last_in(&mut inner.writing));
            let released = inner.cancellation.as_ref().map(|cancellation| cancellation.released.clone());
            let direct = (released.is_none() && announcement.is_first()).then(|| self.announce(&mut inner, id, token, &shown));
            (released, announcement, turn, direct)
        };
        let ready = match direct {
            Some(ready) => ready,
            None => {
                // La persona detuvo la respuesta: hay que esperar a que Claude confirme que la dejó.
                if let Some(released) = released { while_current(token, released.wait()).await?; }
                while_current(token, announcement.reached()).await?;
                let mut inner = self.lock();
                still_wanted(token)?;
                self.announce(&mut inner, id, token, &shown)
            }
        };
        drop(announcement);

        let mut process = while_current(token, ready.wait()).await?.clone();
        while_current(token, turn.reached()).await?;
        // La memoria o las skills se activaron o se apagaron: se reanuda con los nuevos ajustes, sin cortar un turno en curso.
        let restarted = {
            let mut inner = self.lock();
            still_wanted(token)?;
            let outdated = process.is_some() && inner.memory_revision != Some(self.launcher.memory_setting_revision());
            (outdated && inner.issued.is_empty() && !inner.options.peer_reply).then(|| self.begin(&mut inner, false, Some(token)))
        };
        if let Some(ready) = restarted { process = while_current(token, ready.wait()).await?.clone(); }
        let planner = self.lock().planner_ready.clone().filter(|_| self.planning_only);
        if let Some(planner) = planner {
            while_current(token, planner.wait()).await?.clone()?;
            assert_claude_planning_mode(self.lock().planner_mode.as_deref())?;
        }
        let written = {
            let mut inner = self.lock();
            still_wanted(token)?;
            let process = process.filter(|process| inner.mounted && self.process.is_current(process)).ok_or(NOT_ACTIVE)?;
            inner.issued.push(id.into());
            self.write(&process, content.line(&inner.state.skills, id))
        };
        drop(turn);
        while_current(token, written).await??;
        Ok(Some(()))
    }

    /// El mensaje ya se ve en el hilo. Si no hay proceso, lo arranca.
    fn announce(self: &Arc<Self>, inner: &mut Inner, id: &str, token: &CancellationToken, (text, previews): &(String, Vec<String>)) -> Ready {
        self.dispatch(inner, BaseAction::Send { id: id.into(), text: text.clone(), previews: previews.clone(), now: self.backend.now() });
        match &inner.process_ready { Some(ready) => ready.clone(), None => self.begin(inner, false, Some(token)) }
    }
}

// --- Editar --------------------------------------------------------------------------

impl ClaudeSession {
    /// Reemplaza un mensaje: Claude vuelve al punto anterior en una rama nueva de la conversación y sigue desde ahí.
    pub(super) fn edit_message(self: Arc<Self>, replaced: String, message: Outgoing) -> BoxFuture<Result<(), String>> {
        run_now(async move {
            let Some(mut edit) = self.start_edit(replaced, message)? else { return Ok(()) };
            let outcome = self.resend(&mut edit).await;
            let mut inner = self.lock();
            inner.editing = false;
            let request = inner.take_request(&edit.launch.token);
            let Err(problem) = outcome else { return Ok(()) };
            if let Some(confirmation) = &edit.confirmation { let _ = confirmation.set(Err(problem.to_string())); }
            if let Some(rollback) = request.and_then(|request| request.edit) { inner.roll_back(rollback); }
            if edit.launch.token.is_cancelled() {
                if let Some(id) = edit.sent { self.withdraw(&mut inner, id); }
                return Ok(());
            }
            if let Some(id) = &edit.sent { self.dispatch(&mut inner, ClaudeAction::SendFailed { id, message: &format!("No se pudo enviar la edición: {problem}") }); }
            Err(problem.to_string())
        })
    }

    /// `None` si el chat ya estaba cerrado.
    fn start_edit(&self, replaced: String, message: Outgoing) -> Result<Option<Edit>, String> {
        let mut inner = self.lock();
        if inner.state.pending_turns > 0 || inner.editing { return Err("Espera a que termine la respuesta para editar el mensaje.".into()); }
        let known = inner.state.items.iter().filter_map(ChatItem::as_user).any(|user| user.id == replaced);
        let conversation = inner.state.session_id.clone().filter(|id| known && !id.is_empty()).ok_or("No se encontró el mensaje en esta conversación.")?;
        if !inner.mounted { return Ok(None); }
        self.cancel_requests(&mut inner, None);
        inner.editing = true;
        let (token, ready) = (CancellationToken::new(), Ready::default());
        let previous = inner.process_ready.replace(ready.clone());
        inner.requests.push(Request { token: token.clone(), id: None, edit: Some(Rollback { ready, previous, replacing: false }) });
        Ok(Some(Edit { launch: Launch::new(&inner, token), conversation, replaced, message, skills: inner.state.skills.clone(), sent: None, confirmation: None }))
    }

    async fn resend(self: &Arc<Self>, edit: &mut Edit) -> Result<(), Problem> {
        let token = edit.launch.token.clone();
        let config_dir = config_dir(&edit.launch.options);
        let point = while_current(&token, claude_rewind_point(&*self.backend, &config_dir, &edit.conversation, &edit.replaced)).await??;
        let branch = self.backend.uuid();
        edit.launch.resume = point.is_some().then(|| edit.conversation.clone());
        edit.launch.branch = Some(Branch { point, session: branch.clone() });
        let prepared = self.prepare(&edit.launch).await?;
        {
            let mut inner = self.lock();
            still_wanted(&token)?;
            inner.reject_controls("La sesión de Claude se está reiniciando.", "La sesión de Claude se está reiniciando.");
            if self.planning_only { edit.confirmation = Some(Self::expect_plan(&mut inner)); }
            for request in inner.requests.iter_mut().filter(|request| request.token == token) { if let Some(rollback) = &mut request.edit { rollback.replacing = true; } }
            self.invalidate_issued(&mut inner);
            inner.cancel_startup();
            inner.startup = Some(token.clone());
            inner.ready_process = None;
        }
        let process = while_current(&token, self.process.spawn(prepared.request.clone(), self.event_handler())).await??
            .ok_or("La sesión se cerró mientras se preparaba la edición.")?;

        // El hilo solo cambia cuando el CLI confirma que aceptó la reanudación.
        let confirmation = edit.confirmation.get_or_insert_with(expect_confirmation).clone();
        let request = self.local_id();
        {
            let mut inner = self.lock();
            still_wanted(&token)?;
            (inner.ready_process, inner.memory_revision) = (Some(process.clone()), Some(prepared.memory_revision));
            if !self.process.is_current(&process) { return Err(NOT_ACTIVE.into()); }
            let initialize = Control::Initialize { ready: Some(confirmation.clone()), mode_revision: inner.mode_revision };
            inner.controls.insert(request.clone(), initialize);
            let (written, failed) = (self.write(&process, control_line(&request, &claude_inbox_initialize())), confirmation.clone());
            tokio::spawn(async move { if let Err(failure) = written.await { let _ = failed.set(Err(failure.to_string())); } });
        }
        let confirmed = while_current(&token, confirmation.wait()).await;
        self.lock().controls.remove(&request);
        confirmed?.clone()?;
        if self.planning_only { assert_claude_planning_mode(self.lock().planner_mode.as_deref())?; }
        self.confirm_tools(&process, &prepared, &token).await?;

        let written = {
            let mut inner = self.lock();
            still_wanted(&token)?;
            let id = self.backend.uuid();
            for request in inner.requests.iter_mut().filter(|request| request.token == token) {
                if let Some(rollback) = &request.edit { let _ = rollback.ready.set(Some(process.clone())); }
                request.id = Some(id.clone());
            }
            (inner.conversation_override, inner.fresh) = (true, true);
            self.dispatch(&mut inner, BaseAction::Rewind { id: edit.replaced.clone(), session_id: branch });
            self.running(&mut inner);
            let Outgoing { text, images, previews, .. } = &edit.message;
            self.dispatch(&mut inner, BaseAction::Send { id: id.clone(), text: text.clone(), previews: previews.clone(), now: self.backend.now() });
            edit.sent = Some(id.clone());
            if !self.process.is_current(&process) { return Err(NOT_ACTIVE.into()); }
            inner.issued.push(id.clone());
            let written = self.write(&process, user_message_line(&claude_skill_text(text, &edit.skills), images, Some(&id)));
            if let Some(fast) = edit.launch.fast { self.apply_settings(&mut inner, json!({ "fastMode": fast })); }
            self.refresh_settings(&mut inner);
            self.refresh_usage(&mut inner, true);
            written
        };
        while_current(&token, written).await??;
        Ok(())
    }
}
