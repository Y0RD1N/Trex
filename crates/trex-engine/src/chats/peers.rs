//! Un chat entre los demás que trabajan en su misma carpeta. De `src/hooks/useCoordination.ts` y del
//! turno automático de `ChatView`.
//!
//! Mientras su asistente está listo, el chat aparece en el registro del proyecto: qué hace y qué
//! archivos toca. Los avisos de choques se ven en su hilo; un mensaje de otra sesión lo despierta para
//! que lo lea. Los avisos siguen pendientes hasta que llegan al modelo.
//!
//! De una sala o de un equipo no aparece el chat, sino cada uno de sus agentes ([`MemberPeers`]).
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::backend::Backend;
use crate::chat::tasks::{chat_tasks, TaskState};
use crate::chat::{ChatItem, ProcessState, Tone};
use crate::coordination::{
    coordination_ack_notes, coordination_record_edits, new_edits, notes_block, notes_for, with_notes, CoordinationHub, Member, Membership, NoteKind, PeerBoard,
    PeerClaim, PeerNote, Presence, PEER_WAKE, WAKE_LIMIT,
};
use crate::group::Member as Participant;
use crate::session::{ChatSession, Outgoing};

pub(super) struct Peers { inner: Arc<Inner> }

struct Inner {
    hub: Arc<CoordinationHub>,
    backend: Arc<dyn Backend>,
    session: Arc<dyn ChatSession>,
    id: String,
    /// Carpeta donde trabaja: los chats de un worktree solo se coordinan entre ellos.
    project: String,
    /// Un mensaje de otra sesión se le entrega en un turno propio. Al agente de un grupo no: solo se ve en su hilo.
    answers: bool,
    data: Mutex<Data>,
    /// Sube al llegar un registro nuevo o al terminar un turno automático.
    changes: watch::Sender<u64>,
}

#[derive(Default)]
struct Data {
    closed: bool,
    label: String,
    /// Está en el registro o entrando en él: la primera lectura puede llegar antes que `membership`.
    present: bool,
    /// Lo mantiene en el registro mientras se conserva.
    membership: Option<Membership>,
    board: Option<Arc<PeerBoard>>,
    /// Herramientas ya revisadas: lo que había al entrar no cuenta como una edición nueva.
    seen: HashSet<String>,
    /// Avisos que ya se ven en el hilo.
    shown: HashSet<String>,
    sending: bool,
    attempted: String,
    /// Mensajes que está contestando un asistente aparte (`replies.rs`): el chat no los lee todavía.
    hidden: HashSet<String>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Data> { self.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    fn notes(&self) -> Vec<PeerNote> {
        let data = self.lock();
        notes_for(data.board.as_deref(), &self.id).into_iter().filter(|note| !data.hidden.contains(&note.id)).collect()
    }

    fn presence(&self) -> Presence {
        let label = self.lock().label.clone();
        let (task, working) = self.session.read(|state| {
            let task = chat_tasks(live_items(&state.items, state.history_count), &label).into_iter().find(|task| task.status == TaskState::InProgress);
            (task.map(|task| task.title), state.pending_turns > 0)
        });
        Presence { id: self.id.clone(), label, agent: self.session.provider().name().into(), task, working }
    }

    /// Llegó el registro del proyecto: los choques se ven al momento; los mensajes, en su turno.
    fn received(&self, board: &Arc<PeerBoard>) {
        let fresh: Vec<PeerNote> = {
            let mut data = self.lock();
            if data.closed || !data.present { return; }
            data.board = Some(board.clone());
            let notes = notes_for(Some(board), &self.id);
            data.shown.retain(|id| notes.iter().any(|note| note.id == *id));
            notes.into_iter().filter(|note| (!self.answers || note.kind != NoteKind::Message) && data.shown.insert(note.id.clone())).collect()
        };
        for note in fresh { self.session.notice(if note.kind == NoteKind::Message { Tone::Info } else { Tone::Warn }, &note.text); }
        self.touch();
    }

    fn touch(&self) { self.changes.send_modify(|version| *version += 1); }

    async fn delivered(&self, ids: Vec<String>) {
        if ids.is_empty() { return; }
        if coordination_ack_notes(&*self.backend, &self.project, &self.id, &ids).await.is_ok() { self.hub.refresh(&self.project).await; }
    }
}

/// Lo que ha pasado desde que se abrió el chat, sin el historial que se cargó.
fn live_items(items: &[ChatItem], history: usize) -> &[ChatItem] { items.get(history..).unwrap_or_default() }

impl Peers {
    pub(super) fn new(hub: Arc<CoordinationHub>, backend: Arc<dyn Backend>, session: &Arc<dyn ChatSession>, id: String, project: String, answers: bool) -> Self {
        let (changes, _) = watch::channel(0);
        Self { inner: Arc::new(Inner { hub, backend, session: session.clone(), id, project, answers, data: Mutex::default(), changes }) }
    }

    pub(super) fn changes(&self) -> watch::Receiver<u64> { self.inner.changes.subscribe() }
    pub(super) fn project(&self) -> &str { &self.inner.project }
    pub(super) fn notes(&self) -> Vec<PeerNote> { self.inner.notes() }
    pub(super) fn claims(&self) -> Vec<PeerClaim> { self.inner.lock().board.as_ref().map(|board| board.claims.clone()).unwrap_or_default() }
    /// Se le está entregando un aviso en un turno automático.
    pub(super) fn sending(&self) -> bool { self.inner.lock().sending }

    pub(super) fn hide(&self, note: &str, hidden: bool) {
        let known = &mut self.inner.lock().hidden;
        if hidden { known.insert(note.into()); } else { known.remove(note); }
    }

    /// Tras cada cambio del chat: entra o sale del registro y anota lo que acaba de editar.
    pub(super) fn observe(&self, label: &str) {
        let inner = &self.inner;
        let ready = !inner.project.is_empty() && inner.session.read(|state| state.process == ProcessState::Ready);
        let joined = {
            let mut data = inner.lock();
            if data.closed { return; }
            if data.label != label { data.label = label.into(); }
            data.present
        };
        if !ready { if joined { self.forget(); } return; }
        if !joined {
            let mut seen = HashSet::new();
            inner.session.read(|state| new_edits(&state.items, &mut seen));
            let (presence, listener): (Weak<Inner>, Weak<Inner>) = (Arc::downgrade(inner), Arc::downgrade(inner));
            { let mut data = inner.lock(); (data.seen, data.present) = (seen, true); }
            let membership = inner.hub.join(&inner.project, &inner.id, Member {
                presence: Box::new(move || presence.upgrade().map(|inner| inner.presence())),
                listener: Box::new(move |board| if let Some(inner) = listener.upgrade() { inner.received(board) }),
            });
            let mut data = inner.lock();
            // Si se cerró mientras tanto, `membership` se suelta aquí y la saca del registro.
            if !data.closed { data.membership = Some(membership); }
            return;
        }
        let mut seen = std::mem::take(&mut inner.lock().seen);
        let paths = inner.session.read(|state| new_edits(live_items(&state.items, state.history_count), &mut seen));
        inner.lock().seen = seen;
        if paths.is_empty() { return; }
        let inner = inner.clone();
        tokio::spawn(async move {
            if coordination_record_edits(&*inner.backend, &inner.project, &inner.id, &paths).await.is_ok() { inner.hub.refresh(&inner.project).await; }
        });
    }

    fn forget(&self) {
        let left = { let mut data = self.inner.lock(); (data.board, data.present) = (None, false); data.membership.take() };
        drop(left);
    }

    /// La ventana se ocupa ahora de este chat: ella lo mantiene en el registro, y sus reservas siguen siendo suyas.
    pub(super) fn hand_over(&self) {
        let left = { let mut data = self.inner.lock(); (data.board, data.present) = (None, false); data.membership.take() };
        if let Some(membership) = left { membership.hand_over(); }
    }

    /// El chat se cierra: suelta sus reservas y no vuelve a entrar.
    pub(super) fn leave(&self) {
        self.inner.lock().closed = true;
        self.forget();
    }

    /// Un mensaje de otra sesión despierta al chat si está libre. Tras `WAKE_LIMIT` turnos automáticos
    /// seguidos la conversación entre agentes se pausa, y si la persona lo detuvo o falló, el mensaje
    /// espera a que ella vuelva a escribir.
    pub(super) fn wake_if_free(&self, free: bool, stopped: bool) {
        let inner = &self.inner;
        let notes = inner.notes();
        if !free || !notes.iter().any(|note| note.kind == NoteKind::Message) { return; }
        let ids: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
        let key = ids.join(",");
        {
            let mut data = inner.lock();
            if data.closed || data.sending || data.attempted == key { return; }
            if stopped || !inner.hub.spend_wake(&inner.project) {
                let why = if stopped { "Lo leerá con tu próximo mensaje.".to_string() } else {
                    format!("Los agentes se han escrito {WAKE_LIMIT} veces seguidas: la conversación está en pausa. Escribe aquí para que siga.")
                };
                let waiting: Vec<PeerNote> = notes.into_iter().filter(|note| note.kind == NoteKind::Message && data.shown.insert(note.id.clone())).collect();
                drop(data);
                for note in waiting { inner.session.notice(Tone::Info, &format!("{}\n{why}", note.text)); }
                return;
            }
            data.sending = true;
            data.attempted = key;
        }
        let inner = inner.clone();
        tokio::spawn(async move {
            let message = Outgoing { text: with_notes(&notes, PEER_WAKE), display: Some(notes_block(&notes)), ..Outgoing::default() };
            if inner.session.clone().send(message).await { inner.delivered(ids).await; }
            inner.lock().sending = false;
            inner.touch();
        });
    }

    /// Los avisos que debe llevar el próximo mensaje, leídos al momento.
    pub(super) async fn pending(&self) -> Vec<PeerNote> {
        if self.inner.lock().board.is_none() { return Vec::new(); }
        self.inner.hub.refresh(&self.inner.project).await;
        self.inner.notes()
    }

    /// Avisos que ya llegaron al modelo: se borran del registro.
    pub(super) fn delivered(&self, ids: Vec<String>) {
        if ids.is_empty() { return; }
        let inner = self.inner.clone();
        tokio::spawn(async move { inner.delivered(ids).await; });
    }

    /// La persona escribió: la cuenta de turnos automáticos vuelve a empezar.
    pub(super) fn person_spoke(&self) { self.inner.hub.reset_wakes(&self.inner.project); }
}

/// Mientras llega texto se mira cada agente por tandas.
const BATCH: Duration = Duration::from_millis(50);

/// Los agentes de una sala o de un equipo, cada uno con su sitio en el registro del proyecto.
pub(super) struct MemberPeers {
    hub: Arc<CoordinationHub>,
    backend: Arc<dyn Backend>,
    project: String,
    known: Mutex<Vec<Known>>,
}

struct Known { participant: Participant, peers: Arc<Peers>, stop: CancellationToken }

impl Known {
    fn leave(&self) { self.stop.cancel(); self.peers.leave(); }
}

impl MemberPeers {
    pub(super) fn new(hub: Arc<CoordinationHub>, backend: Arc<dyn Backend>, project: String) -> Self {
        Self { hub, backend, project, known: Mutex::default() }
    }

    /// Quiénes son ahora. Al que ya estaba no le pasa nada; quien se fue suelta sus reservas.
    pub(super) fn follow(&self, participants: Vec<Participant>) {
        let mut known = self.known.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let same = |a: &Participant, b: &Participant| a.peer == b.peer && a.label == b.label && Arc::ptr_eq(&a.session, &b.session);
        if known.len() == participants.len() && known.iter().zip(&participants).all(|(known, participant)| same(&known.participant, participant)) { return; }
        let mut before = std::mem::take(&mut *known);
        for participant in participants {
            if let Some(at) = before.iter().position(|known| same(&known.participant, &participant)) { known.push(before.swap_remove(at)); continue; }
            let peers = Arc::new(Peers::new(self.hub.clone(), self.backend.clone(), &participant.session, participant.peer.clone(), self.project.clone(), false));
            // Su asistente se volvió a arrancar: lo que ya se le enseñó no se repite.
            if let Some(old) = before.iter().find(|known| known.participant.peer == participant.peer) {
                let shown = old.peers.inner.lock().shown.clone();
                peers.inner.lock().shown = shown;
            }
            let stop = CancellationToken::new();
            tokio::spawn(accompany(peers.clone(), participant.session.clone(), participant.label.clone(), stop.clone()));
            known.push(Known { participant, peers, stop });
        }
        for gone in before { gone.leave(); }
    }

    pub(super) fn leave(&self) {
        for known in self.known.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).drain(..) { known.leave(); }
    }
}

/// Mantiene a un agente en el registro de su proyecto hasta que se diga.
pub(super) async fn accompany(peers: Arc<Peers>, session: Arc<dyn ChatSession>, label: String, stop: CancellationToken) {
    let mut changes = session.changes();
    loop {
        changes.mark_unchanged();
        peers.observe(&label);
        tokio::select! {
            () = stop.cancelled() => return,
            changed = changes.changed() => if changed.is_err() { return },
        }
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(BATCH) => {}
        }
    }
}
