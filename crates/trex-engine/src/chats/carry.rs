//! La entrega a un chat nuevo del contexto de otro (`flows.rs`). Se manda sola una vez; si falla, o si el chat viene de otra
//! sesión y no se sabe si llegó, la persona decide. De `src/hooks/useHandoffDelivery.ts`.
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Chat, Tab};
use crate::chat::ProcessState;
use crate::handoff::{build_handoff_prompt, handoff_already_sent, load_handoff, normalize_handoff_reference, HandoffReference};
use crate::launch::lock;
use crate::session::Outgoing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// El asistente está arrancando.
    Waiting,
    Sending,
    /// Quedó sin entregar en otra sesión.
    Review,
    Failed,
}

/// Lo que se ve de la entrega mientras no termina. `label` es la cuenta de la que viene.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carried { pub label: String, pub stage: Stage, pub error: Option<String> }

const REFUSED: &str = "El asistente no recibió el contexto. Puedes reintentar cuando esté disponible.";

fn pending(tab: &Tab) -> Option<HandoffReference> { tab.rest.get("handoff").and_then(normalize_handoff_reference).filter(|reference| reference.pending) }

/// Uno recién abierto no lo manda solo: quizá ya llegó.
pub(super) fn left(tab: &Tab) -> Option<Carried> { pending(tab).map(|reference| Carried { label: reference.source_label, stage: Stage::Review, error: None }) }

impl Chat {
    /// El contexto que le falta por entregar a su asistente.
    pub fn carried(&self) -> Option<Carried> { lock(&self.carriage).clone() }

    fn stage(&self, stage: Stage, error: Option<String>) {
        if let Some(carried) = lock(&self.carriage).as_mut() { (carried.stage, carried.error) = (stage, error); }
        self.notes.send_modify(|version| *version += 1);
    }

    /// Lo entrega en cuanto el asistente esté listo.
    pub(super) fn carry(&self) { self.stage(Stage::Waiting, None); }

    /// `by_hand`: una ventana antigua lo entrega ella.
    pub(super) fn follow_carriage(self: &Arc<Self>, process: ProcessState, running: bool, by_hand: bool) {
        let (Some(carried), Some(reference)) = (self.carried(), pending(&self.tab())) else { return };
        if carried.stage != Stage::Sending && self.session().read(|state| handoff_already_sent(&state.items, &reference.id)).unwrap_or(false) { return self.carriage_arrived(); }
        if carried.stage != Stage::Waiting || by_hand || running { return; }
        match process {
            ProcessState::Starting => {}
            ProcessState::Ready => self.deliver_carriage(),
            ProcessState::Exited | ProcessState::Failed => self.stage(Stage::Failed, Some(REFUSED.into())),
        }
    }

    /// Lo manda ahora, porque ya se puede o porque lo pide la persona.
    pub(super) fn deliver_carriage(self: &Arc<Self>) {
        let Some(reference) = pending(&self.tab()) else { return };
        // Uno solo a la vez.
        if lock(&self.carriage).as_mut().is_none_or(|carried| std::mem::replace(&mut carried.stage, Stage::Sending) == Stage::Sending) { return; }
        self.stage(Stage::Sending, None);
        let chat = self.clone();
        tokio::spawn(async move {
            match chat.hand_over(&reference).await { Ok(()) => chat.carriage_arrived(), Err(why) => chat.stage(Stage::Failed, Some(why)) }
        });
    }

    async fn hand_over(&self, reference: &HandoffReference) -> Result<(), String> {
        let backend = self.backend().ok_or(REFUSED)?;
        let prepared = load_handoff(&*backend, &reference.id).await.map_err(|error| format!("No se pudo recuperar el contexto: {error}"))?;
        let text = build_handoff_prompt(&prepared, reference.instruction.as_deref().unwrap_or_default())?;
        if self.running() || !self.session().clone().send(Outgoing { text, ..Outgoing::default() }).await { return Err(REFUSED.into()); }
        Ok(())
    }

    fn carriage_arrived(&self) {
        self.update(|tab| if let Some(handoff) = tab.rest.get_mut("handoff") { handoff["pending"] = false.into(); });
        lock(&self.carriage).take();
        self.notes.send_modify(|version| *version += 1);
    }
}
