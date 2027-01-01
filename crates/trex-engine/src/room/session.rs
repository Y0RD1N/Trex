//! Una sala en marcha: quién tiene el turno, qué se entrega a cada agente y cuándo. De `src/hooks/useAgentRoom.ts`.
//!
//! Las dos conversaciones son sesiones independientes; la sala las abre, les pasa el trabajo de una a otra y por fuera
//! parece un chat más, con el hilo de las dos. Un ciclo va así: la persona pide algo, se prepara una entrega con el
//! contexto que le falta a ese agente ([`begin`](RoomSession::begin)) y queda pendiente en lo guardado; se envía cuando
//! los dos están libres; el plan definitivo del planificador se entrega al ejecutor y, cuando este acaba, termina.
//!
//! Todo lo que cambia está en [`Inner`], detrás de un candado, y cada tramo acaba en [`commit`](RoomSession::commit):
//! ahí se mira si con lo que hay ahora toca hacer algo, que es lo que en la ventana hacían los efectos de React. Lo
//! mismo pasa cuando cambia algo de un agente ([`follow`](RoomSession::follow)). El orden de los candados es siempre
//! la sala y luego sus sesiones: ninguna sesión llama a la sala.
//!
//! Mientras se espera, la persona puede detener la sala o empezar otra cosa. `generation` sube cada vez que eso pasa y
//! quien vuelve de esperar comprueba que sigue siendo la suya. Nada se envía dos veces: una entrega que no se sabe si
//! llegó se queda pendiente y la sala, en pausa.
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::model::{is_bare_prefix, normalize_agent_room, room_delivery, room_queue_snapshot, room_request_text, route_room_message, AgentRoom, PendingDelivery, RoomDelivery,
    RoomPhase, RoomRole, Route};
use super::thread::Thread;
use super::workflow::{completed_workflow_plan, workflow_clarifications, workflow_plan_context, workflow_planning_instruction, IMPLEMENTATION_INSTRUCTION, IMPLEMENTATION_REMINDER, PLANNING_REMINDER};
use crate::backend::{Backend, BoxFuture};
use crate::chat::commands::local_command;
use crate::chat::describe::conversation_title;
use crate::chat::permissions::default_agent_permission;
use crate::chat::tasks::{chat_tasks, room_tasks, ChatTask};
use crate::chat::terminals::AgentTerminals;
use crate::chat::{AgentInfo, ChatItem, ChatState, CommandInfo, CompletionStatus, Decision, OutgoingImage, ProcessState, QuestionChoice, Tone};
use crate::group::{BeforeSend, GroupContext, GroupSession, Member, Said, Saved};
use crate::handoff::{build_handoff_prompt, clip_handoff_text, create_handoff_context_up_to, handoff_already_sent, load_handoff, prepare_handoff, room_updates, sanitize_handoff_text,
    without_git_snapshot, GitSnapshot, HandoffContext, HandoffReference, HandoffSource, UpdateLabels};
use crate::json::Fields;
use crate::launch::lock;
use crate::launch::team::TEAM_READER_POLICY;
use crate::process::run_now;
use crate::queue::{message_queue_id, ChatQueue, QueueAnswer, QueueParts, QueueReceipt, QueueSnapshot, QueuedMessage, INBOX_WAKE};
use crate::session::{ChatSession, Delivery, Outgoing, Provider, SessionEvent, SessionExtras, SessionOptions};

/// El contenido de una entrega cabe en los 64 KiB que admite `trex-core`, con sitio para los títulos.
const CONTENT_BUDGET: i64 = 62 * 1024;
/// Novedades del otro agente: ganan las más recientes (unos 6000 tokens).
const DELTA_BUDGET: i64 = 24 * 1024;

const LOCKED: &str = "Un flujo de trabajo controla esta sesión ahora mismo.";

/// Lo que se le puede pedir a una sala además de lo que admite cualquier chat. Lo que no se puede hacer ahora se dice
/// en `said`, como todo lo que una sala le dice a la persona.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum RoomRequest {
    /// Los mensajes van desde ahora a ese agente.
    Select { role: RoomRole },
    /// El próximo mensaje empieza un ciclo: el planificador hace un plan y el ejecutor lo lleva a cabo.
    NewPlanning,
    /// Se arrepiente de lo anterior.
    CancelPlanning,
    /// Sigue con una sala en pausa, después de revisar las dos conversaciones.
    Resume,
    /// Entrega lo que espera en la cola de ese agente.
    ContinueQueue { role: RoomRole },
    /// Quita un mensaje de la cola de ese agente. `id` es el suyo, sin el papel delante.
    CancelMessage { role: RoomRole, id: String },
    SetModel { role: RoomRole, model: String },
    SetEffort { role: RoomRole, effort: String },
    /// Vuelve a arrancar el asistente de ese agente.
    Retry { role: RoomRole },
}

/// Lo que se ve de una sala y no está en lo guardado ni en sus sesiones.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomView {
    /// Prepara o entrega algo.
    pub working: bool,
    /// El próximo mensaje empieza un ciclo.
    pub plan_intent: bool,
    /// No se puede escribir: hay una entrega a medias.
    pub locked: bool,
    /// Alguno de los dos responde.
    pub busy: bool,
    /// Hay algo en alguna de las colas. Con esto, `busy` o `locked` no se puede cambiar de agente.
    pub queued: bool,
    /// Por qué no se puede enviar ahora un mensaje de la cola de cada uno.
    pub send_reasons: HashMap<RoomRole, String>,
    /// Por qué no se puede ejecutar ahora un comando. Los de elegir modelo, permisos y consultar valen siempre.
    pub command_reason: Option<&'static str>,
    pub said: Option<Said>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SendKind { Plan, Execute, Message }

/// Un turno que pidió la sala: solo el final de uno de estos hace avanzar el ciclo.
struct Issued {
    serial: u64,
    cycle: u64,
    kind: SendKind,
    /// El último turno que había terminado y los mensajes que ya estaban.
    previous: Option<String>,
    users: HashSet<String>,
    accepted: bool,
}

/// La petición de este ciclo: el ejecutor recibe esto y no el historial que ya leyó el planificador.
struct Original { cycle: u64, task: String, start: usize }

/// Lo que acompaña a un mensaje mientras se prepara su entrega.
struct Attachment { images: Vec<OutgoingImage>, previews: Vec<String>, display: String }

/// Una de las dos conversaciones, abierta.
struct Seat {
    key: String,
    session: Arc<dyn ChatSession>,
    /// Lo que ya está en el estado conjunto y en la cola conjunta.
    merged: watch::Receiver<u64>,
    queue_shown: watch::Receiver<u64>,
    /// Lo que ya tuvo en cuenta [`RoomSession::follow`], de su estado y de su cola.
    states: watch::Receiver<u64>,
    queues: watch::Receiver<u64>,
    glance: Option<Glance>,
    /// Se cancela al cerrarla.
    open: CancellationToken,
}

/// Lo que puede hacer que la sala dé un paso. El texto que va llegando no: solo se enseña.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Glance { process: ProcessState, turns: usize, completion: Option<String>, mode: Option<String> }

impl Glance {
    fn of(state: &ChatState) -> Self {
        Self { process: state.process, turns: state.pending_turns, completion: state.last_completion.as_ref().map(|last| last.id.clone()), mode: state.mode_choice.clone() }
    }
}

/// Lo que hay que entregar a un agente.
struct Order { role: RoomRole, text: String, kind: SendKind, new_cycle: bool, images: Vec<OutgoingImage>, previews: Vec<String>, resume: bool }

/// Una entrega que se empezó a preparar.
struct Started {
    order: Order,
    token: u64,
    cycle: u64,
    delivery: RoomDelivery,
    /// El hilo no tenía ningún mensaje de la persona.
    first: bool,
    /// Quién era el agente activo: el contexto sale en su nombre.
    from: RoomRole,
    peer: String,
    planner_writes: bool,
    recovered: Option<String>,
    inherited: Option<String>,
    consumes_setup: bool,
}

struct Inner {
    room: AgentRoom,
    options: SessionOptions,
    title: String,
    seats: [Seat; 2],
    /// El estado que se ve: el del agente activo con el hilo de los dos.
    state: ChatState,
    thread: Thread,
    /// Hay que rehacer `state` aunque no cambie ninguna sesión.
    stale: bool,
    /// Algo cambió y todavía no se avisó.
    dirty: bool,

    mounted: bool,
    shown: bool,
    working: bool,
    plan_intent: bool,
    generation: u64,
    operation: Option<u64>,
    /// La última fase que se miró en [`RoomSession::commit`].
    phase: Option<RoomPhase>,
    /// Entregas que ya se intentaron y turnos que ya se tuvieron en cuenta.
    attempted: HashSet<String>,
    consumed: HashSet<(RoomRole, String)>,
    serial: u64,
    issued: [Option<Issued>; 2],
    /// Operaciones de la cola que pidió la persona y no han terminado.
    queue_writes: usize,
    kinds: HashMap<String, SendKind>,
    attachments: HashMap<String, Attachment>,
    original: Option<Original>,
    said: Option<Said>,
}

impl Inner {
    fn session(&self, role: RoomRole) -> &Arc<dyn ChatSession> { &self.seats[role as usize].session }
    fn active(&self) -> &Arc<dyn ChatSession> { self.session(self.room.active) }

    fn turns(&self, role: RoomRole) -> usize { self.session(role).read(|state| state.pending_turns) }
    fn any_busy(&self) -> bool { RoomRole::BOTH.into_iter().any(|role| self.turns(role) > 0) }
    fn queued(&self, role: RoomRole) -> bool {
        self.session(role).queue().inspect(|queue| !queue.messages.is_empty() || queue.receipt.is_some() || !queue.outbox.is_empty())
    }
    fn any_queued(&self) -> bool { self.queue_writes > 0 || RoomRole::BOTH.into_iter().any(|role| self.queued(role)) }
    fn all_ready(&self) -> bool {
        RoomRole::BOTH.into_iter().all(|role| self.session(role).queue().ready() && self.session(role).read(|state| state.process == ProcessState::Ready))
    }

    /// Esa operación sigue valiendo: nadie la detuvo ni empezó otra.
    fn current(&self, token: u64, cycle: u64) -> bool {
        self.mounted && self.generation == token && self.room.cycle == cycle && !matches!(self.room.phase, RoomPhase::Paused | RoomPhase::Failed | RoomPhase::Completed)
    }

    fn next_generation(&mut self) -> u64 { self.generation += 1; self.generation }

    /// Empieza una operación. Mientras dura no se puede enviar ni cambiar nada más.
    fn operate(&mut self) -> u64 {
        let token = self.next_generation();
        self.operation = Some(token);
        self.set_working(true);
        token
    }

    fn finish(&mut self, token: u64) {
        if self.operation == Some(token) { self.operation = None; self.set_working(false); }
    }

    fn set_working(&mut self, working: bool) { if self.mounted && self.working != working { self.working = working; self.dirty = true; } }
    fn set_plan_intent(&mut self, intent: bool) { if self.plan_intent != intent { self.plan_intent = intent; self.dirty = true; } }

    /// Cambia lo guardado. Con la sala cerrada ya no cambia nada.
    fn change(&mut self, change: impl FnOnce(&mut AgentRoom)) {
        if !self.mounted { return; }
        change(&mut self.room);
        (self.stale, self.dirty) = (true, true);
    }

    fn stop_at(&mut self, phase: RoomPhase, error: impl Into<String>) { let error = Some(error.into()); self.change(|room| (room.phase, room.error) = (phase, error)); }

    fn say(&mut self, text: impl Into<String>) {
        self.said = Some(Said { id: self.said.as_ref().map_or(0, |said| said.id) + 1, text: text.into() });
        self.dirty = true;
    }

    /// Lo que hay que saber de un turno al pedirlo, para reconocer después su final. `pending`: también los mensajes que
    /// la sesión no ha consumido.
    fn issue(&mut self, role: RoomRole, kind: SendKind, pending: bool) -> u64 {
        self.serial += 1;
        let (previous, users) = self.session(role).read(|state| {
            let waiting = state.pending_message_ids.iter().filter(|_| pending);
            (state.last_completion.as_ref().map(|last| last.id.clone()), state.items.iter().filter_map(ChatItem::as_user).map(|user| &user.id).chain(waiting).cloned().collect())
        });
        self.issued[role as usize] = Some(Issued { serial: self.serial, cycle: self.room.cycle, kind, previous, users, accepted: false });
        self.serial
    }

    fn accept(&mut self, role: RoomRole, serial: u64) {
        if let Some(issued) = self.issued[role as usize].as_mut().filter(|issued| issued.serial == serial) { issued.accepted = true; }
    }

    // --- Por qué no se puede ---------------------------------------------------------------------

    fn send_reason(&self, role: RoomRole) -> Option<&'static str> {
        if self.operation.is_some() || self.room.pending.is_some() || matches!(self.room.phase, RoomPhase::Paused | RoomPhase::Failed | RoomPhase::Transferring) {
            return Some("Revisa y reanuda la sala antes de enviar un mensaje directamente.");
        }
        if role != self.room.active { return Some("Este mensaje pertenece al otro agente. Resuelve su cola desde la revisión de la sala."); }
        if !self.all_ready() { return Some("Espera a que las dos conversaciones estén listas."); }
        (self.turns(role.peer()) > 0).then_some("Espera a que termine el otro agente antes de enviar este mensaje.")
    }

    fn command_reason(&self) -> Option<&'static str> {
        (self.operation.is_some() || self.room.pending.is_some() || self.any_busy() || self.any_queued()
            || matches!(self.room.phase, RoomPhase::Paused | RoomPhase::Failed | RoomPhase::Transferring))
            .then_some("Revisa y resuelve los turnos y mensajes pendientes antes de ejecutar este comando en la sala.")
    }

    fn locked(&self) -> bool { self.working || self.room.pending.is_some() || self.room.phase == RoomPhase::Transferring }

    fn view(&self) -> RoomView {
        RoomView {
            working: self.working, plan_intent: self.plan_intent, locked: self.locked(), busy: self.any_busy(), queued: self.any_queued(),
            send_reasons: RoomRole::BOTH.into_iter().filter_map(|role| Some((role, self.send_reason(role)?.to_string()))).collect(),
            command_reason: self.command_reason(), said: self.said.clone(),
        }
    }

    // --- El estado conjunto ------------------------------------------------------------------------

    /// Pone al día el hilo, el estado que se ve y lo que se guarda de cada agente.
    fn refresh(&mut self) {
        let fresh = self.seats.each_ref().map(|seat| seat.merged.has_changed().unwrap_or(false));
        if !self.stale && fresh == [false; 2] { return; }
        // Antes de mirar: lo que cambie mientras tanto se verá la próxima vez.
        for seat in &mut self.seats { seat.merged.mark_unchanged(); }
        self.stale = false;
        let Self { room, seats, state, thread, .. } = self;
        let [planner, executor] = seats;
        planner.session.inspect(&mut |planner| executor.session.inspect(&mut |executor| {
            for (role, own) in [(RoomRole::Planner, planner), (RoomRole::Executor, executor)] { remember(room, role, own); }
            thread.update(&[Some(planner), Some(executor)], fresh, &mut room.order, &mut state.items);
            compose(state, room, [planner, executor]);
        }));
    }
}

/// Lo que se eligió en una conversación queda guardado con la sala.
fn remember(room: &mut AgentRoom, role: RoomRole, state: &ChatState) {
    let participant = room.participant_mut(role);
    if state.session_id.is_some() && state.items.iter().any(|item| matches!(item, ChatItem::User(_))) { participant.conversation_id.clone_from(&state.session_id); }
    if state.mode_choice.is_some() { participant.mode.clone_from(&state.mode_choice); }
    participant.agent.model.clone_from(&state.model_choice);
    participant.agent.effort.clone_from(&state.effort_choice);
    participant.agent.fast = state.fast_choice;
}

/// Lo demás del estado conjunto: el del agente activo, con los turnos de los dos.
fn compose(state: &mut ChatState, room: &AgentRoom, both: [&ChatState; 2]) {
    fn set<T: Clone + PartialEq>(target: &mut T, value: &T) { if target != value { target.clone_from(value); } }
    // Campo a campo a propósito: uno nuevo en `ChatState` no compila hasta que alguien decide aquí qué hace una sala con él.
    let ChatState {
        items: _, pending_turns: _, pending_message_ids, interrupted_message_ids, active_message_ids, completed_turn_ids, last_completion: _, turn_item_start, turn_started_at: _,
        session_id, turn_id, turn_diff, model, models, model_choice, effort, effort_choice, fast, fast_choice, permission_mode, mode_choice, commands, agents, skills, usage, plan,
        cost_usd, api_usage, turn_usage_base, stream, queued_after_interrupt, history_count: _, process, exit_code, stderr,
    } = both[room.active as usize];
    set(&mut state.pending_message_ids, pending_message_ids);
    set(&mut state.interrupted_message_ids, interrupted_message_ids);
    set(&mut state.active_message_ids, active_message_ids);
    set(&mut state.completed_turn_ids, completed_turn_ids);
    set(&mut state.turn_item_start, turn_item_start);
    set(&mut state.session_id, session_id);
    set(&mut state.turn_id, turn_id);
    set(&mut state.turn_diff, turn_diff);
    set(&mut state.model, model);
    set(&mut state.models, models);
    set(&mut state.model_choice, model_choice);
    set(&mut state.effort, effort);
    set(&mut state.effort_choice, effort_choice);
    (state.fast, state.fast_choice) = (*fast, *fast_choice);
    set(&mut state.permission_mode, permission_mode);
    set(&mut state.mode_choice, mode_choice);
    set(&mut state.skills, skills);
    set(&mut state.usage, usage);
    set(&mut state.plan, plan);
    set(&mut state.cost_usd, cost_usd);
    set(&mut state.api_usage, api_usage);
    set(&mut state.turn_usage_base, turn_usage_base);
    set(&mut state.stream, stream);
    set(&mut state.queued_after_interrupt, queued_after_interrupt);
    (state.process, state.exit_code) = (*process, *exit_code);
    set(&mut state.stderr, stderr);

    let command = |name: &str, description: &str| CommandInfo { name: name.into(), description: description.into(), hint: "[tarea]".into() };
    let own = [command("plan", "Planear y ejecutar con los dos agentes"), command("planificar", "Inicia una nueva planificación compartida")];
    state.commands = commands.iter().filter(|entry| !own.iter().any(|own| own.name == entry.name)).chain(&own).cloned().collect();
    let own = RoomRole::BOTH.map(|role| AgentInfo { name: role.name().into(), description: format!("{} · {}", role.label(), room.participant(role).agent.profile_name) });
    state.agents = agents.iter().filter(|entry| !own.iter().any(|own| own.name == entry.name)).chain(&own).cloned().collect();
    state.last_completion = None;
    state.pending_turns = both.iter().map(|state| state.pending_turns).sum();
    state.history_count = both.iter().map(|state| state.history_count).sum();
    state.turn_started_at = both.iter().filter_map(|state| state.turn_started_at).min();
}

/// Las opciones con las que se abre la conversación de un papel. El control del escritorio y de la accesibilidad son los
/// de los ajustes que había al abrir la sala.
fn member_options(options: &SessionOptions, room: &AgentRoom, role: RoomRole) -> SessionOptions {
    let participant = room.participant(role);
    let (agent, launch, session_id) = (&participant.agent, &participant.agent.launch, format!("{}-{}", room.id, role.name()));
    SessionOptions {
        queue_id: Some(message_queue_id(&session_id)),
        session_id,
        chat_label: Some(format!("{} · {}", role.label(), agent.profile_name)),
        general: false, project_requests: false, images: false, team: None, peer_reply: false,
        command: launch.command.clone(), args: launch.args.clone(), shell: launch.shell.clone(), env: launch.env.clone(),
        conversation_id: participant.conversation_id.clone(), mode: permission(room, role), model: agent.model.clone(), effort: agent.effort.clone(), fast: agent.fast,
        planning_only: permission(room, role).as_deref() == Some("plan"),
        planning_instruction: (role == RoomRole::Executor && participant.mode.as_deref() == Some("plan")).then(|| TEAM_READER_POLICY.into()),
        ..options.clone()
    }
}

/// El modo de permisos de un papel, elegido o el de siempre.
fn permission(room: &AgentRoom, role: RoomRole) -> Option<String> {
    let participant = room.participant(role);
    participant.mode.clone().or_else(|| if role == RoomRole::Planner { Some("plan".into()) } else { default_agent_permission(participant.agent.provider).map(str::to_string) })
}

/// Lo que obliga a abrir otra sesión: la cuenta, o que pase de solo lectura a poder escribir.
fn seat_key(room: &AgentRoom, role: RoomRole) -> String {
    format!("{}-{}", room.participant(role).agent.profile_id, if permission(room, role).as_deref() == Some("plan") { "read" } else { "write" })
}

/// Quien hace las operaciones de la cola conjunta.
struct Queues(Weak<RoomSession>);

impl QueueParts for Queues {
    fn run(&self, command: &'static str, args: Value) -> QueueAnswer {
        match self.0.upgrade() { Some(room) => room.queue_operation(command, args), None => Box::pin(async { Err("La sala ya no está abierta.".into()) }) }
    }
}

type Events = mpsc::UnboundedReceiver<SessionEvent>;

fn open_seat(context: &GroupContext, options: &SessionOptions, room: &AgentRoom, role: RoomRole) -> Option<(Seat, Events)> {
    let (sender, events) = mpsc::unbounded_channel();
    let session = (context.open_session)(&context.launcher, room.participant(role).agent.provider, member_options(options, room, role), sender)?;
    let unseen = |mut changes: watch::Receiver<u64>| { changes.mark_changed(); changes };
    let (states, queues) = (unseen(session.changes()), unseen(session.queue().changes()));
    Some((Seat { key: seat_key(room, role), merged: states.clone(), queue_shown: queues.clone(), states, queues, glance: None, open: CancellationToken::new(), session }, events))
}

pub struct RoomSession {
    this: Weak<Self>,
    backend: Arc<dyn Backend>,
    context: GroupContext,
    queue: Arc<ChatQueue>,
    changes: watch::Sender<u64>,
    closed: CancellationToken,
    inner: Mutex<Inner>,
}

impl RoomSession {
    /// Abre una sala tal como está guardada; `None` si no se puede. Tras cerrar Trex hay que pasar antes lo guardado por
    /// [`restore_agent_room`](super::restore_agent_room), que no deja nada a medias sin revisar.
    pub fn new(context: GroupContext, room: &Value) -> Option<Arc<Self>> {
        let room = normalize_agent_room(room)?;
        let ((planner, planner_events), (executor, executor_events)) =
            (open_seat(&context, &context.options, &room, RoomRole::Planner)?, open_seat(&context, &context.options, &room, RoomRole::Executor)?);
        let backend = context.launcher.backend();
        let session = Arc::new_cyclic(|this: &Weak<Self>| Self {
            this: this.clone(),
            queue: ChatQueue::joined(backend.clone(), message_queue_id(&room.id), Arc::new(Queues(this.clone()))),
            backend,
            changes: watch::Sender::default(),
            closed: CancellationToken::new(),
            inner: Mutex::new(Inner {
                options: context.options.clone(), title: context.title.clone(), room, seats: [planner, executor], state: ChatState::new(None, None, None, None), thread: Thread::default(),
                stale: true, dirty: false, mounted: true, shown: false, working: false, plan_intent: false, generation: 0, operation: None, phase: None, attempted: HashSet::new(),
                consumed: HashSet::new(), serial: 0, issued: [None, None], queue_writes: 0, kinds: HashMap::new(), attachments: HashMap::new(), original: None, said: None,
            }),
            context,
        });
        {
            let mut inner = session.lock();
            session.listen(&inner, RoomRole::Planner, planner_events);
            session.listen(&inner, RoomRole::Executor, executor_events);
            session.commit(&mut inner);
        }
        tokio::spawn(Self::follow(session.this.clone(), session.closed.clone(), session.changes()));
        Some(session)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> { lock(&self.inner) }

    /// Pasa los avisos de una sesión. El chat solo termina cuando terminan las dos.
    fn listen(&self, inner: &Inner, role: RoomRole, mut events: Events) {
        let (room, out, open) = (self.this.clone(), self.context.events.clone(), inner.seats[role as usize].open.clone());
        tokio::spawn(async move {
            while let Some(Some(event)) = open.run_until_cancelled(events.recv()).await {
                let heard = match event {
                    SessionEvent::Running => true,
                    SessionEvent::Exited(_) => room.upgrade().is_some_and(|room| room.lock().session(role.peer()).read(|state| matches!(state.process, ProcessState::Failed | ProcessState::Exited))),
                    SessionEvent::Titled(_) => false,
                };
                if heard { let _ = out.send(event); }
            }
        });
    }

    /// Mira a los dos agentes mientras la sala está abierta, haya ventana o no.
    async fn follow(room: Weak<Self>, closed: CancellationToken, mut own: watch::Receiver<u64>) {
        loop {
            own.mark_unchanged();
            let Some([(mut planner, mut planned), (mut executor, mut executed)]) = room.upgrade().map(|room| room.lock().seats.each_ref().map(|seat| (seat.states.clone(), seat.queues.clone()))) else { return };
            tokio::select! {
                _ = closed.cancelled() => return,
                // Puede haberse abierto otra sesión.
                _ = own.changed() => continue,
                _ = planner.changed() => {}
                _ = planned.changed() => {}
                _ = executor.changed() => {}
                _ = executed.changed() => {}
            }
            let Some(room) = room.upgrade() else { return };
            room.member_changed();
        }
    }

    fn member_changed(&self) {
        let mut inner = self.lock();
        let mut step = false;
        for seat in &mut inner.seats {
            step |= seat.queues.has_changed().unwrap_or(false);
            seat.queues.mark_unchanged();
            if !seat.states.has_changed().unwrap_or(false) { continue; }
            seat.states.mark_unchanged();
            let glance = Some(seat.session.read(Glance::of));
            step |= seat.glance != glance;
            seat.glance = glance;
        }
        inner.dirty = true;
        if step { self.commit(&mut inner) } else { self.announce(&mut inner) }
    }

    fn announce(&self, inner: &mut Inner) { if std::mem::take(&mut inner.dirty) { self.changes.send_modify(|version| *version += 1); } }

    /// Cierra un tramo: pone todo al día, da los pasos que tocan ahora y avisa si algo cambió.
    fn commit(&self, inner: &mut Inner) {
        while inner.mounted {
            inner.refresh();
            if !(self.reopen(inner) || self.phase_changed(inner) || self.deliver_pending(inner) || self.turn_ended(inner)) { break; }
        }
        self.show_queue(inner);
        self.announce(inner);
    }

    /// Un agente que pasa de solo leer a escribir, o al revés, necesita otra sesión: ese límite es de toda su vida.
    fn reopen(&self, inner: &mut Inner) -> bool {
        let Some(role) = RoomRole::BOTH.into_iter().find(|role| inner.seats[*role as usize].key != seat_key(&inner.room, *role)) else { return false };
        let seat = &inner.seats[role as usize];
        seat.open.cancel();
        seat.session.clone().close();
        let Some((seat, events)) = open_seat(&self.context, &inner.options, &inner.room, role) else {
            inner.seats[role as usize].key = seat_key(&inner.room, role);
            return true;
        };
        inner.seats[role as usize] = seat;
        self.listen(inner, role, events);
        if inner.shown { inner.session(role).clone().show(); }
        (inner.stale, inner.dirty) = (true, true);
        true
    }

    fn show_queue(&self, inner: &mut Inner) {
        if !inner.seats.iter().any(|seat| seat.queue_shown.has_changed().unwrap_or(false)) { return; }
        for seat in &mut inner.seats { seat.queue_shown.mark_unchanged(); }
        let queues = RoomRole::BOTH.map(|role| inner.session(role).queue());
        let (mut all, mut receipts) = (QueueSnapshot::default(), Vec::new());
        for (role, queue) in RoomRole::BOTH.into_iter().zip(&queues) {
            let own = queue.inspect(|snapshot| room_queue_snapshot(role, snapshot));
            all.messages.extend(own.messages);
            all.outbox.extend(own.outbox);
            receipts.extend(own.receipt.into_iter().flat_map(|receipt| receipt.messages));
        }
        if !receipts.is_empty() { all.receipt = Some(QueueReceipt { id: "room-receipt".into(), messages: receipts }); }
        self.queue.show(all, queues.iter().all(|queue| queue.ready()), queues.iter().find_map(|queue| queue.error()));
    }

    // --- Los pasos que da la sala sola -----------------------------------------------------------------

    /// Una pausa también deja sin efecto lo que estaba entre preparar una entrega y enviarla.
    fn phase_changed(&self, inner: &mut Inner) -> bool {
        if inner.phase.replace(inner.room.phase) == Some(inner.room.phase) || !matches!(inner.room.phase, RoomPhase::Paused | RoomPhase::Failed) { return false; }
        inner.next_generation();
        (inner.operation, inner.issued) = (None, [None, None]);
        inner.set_working(false);
        for role in RoomRole::BOTH { if inner.turns(role) > 0 { inner.session(role).clone().interrupt(); } }
        true
    }

    /// Una entrega se guarda como pendiente antes de poder enviarla, y solo se intenta una vez.
    fn deliver_pending(&self, inner: &mut Inner) -> bool {
        let Some(pending) = inner.room.pending.as_ref().filter(|pending| !inner.attempted.contains(&pending.id)) else { return false };
        if !matches!(inner.room.phase, RoomPhase::Planning | RoomPhase::Executing) || inner.operation.is_some() || !inner.all_ready() || inner.any_busy() || inner.any_queued() { return false; }
        let (Some(room), pending) = (self.this.upgrade(), pending.clone()) else { return false };
        let (token, cycle) = (inner.operate(), inner.room.cycle);
        inner.attempted.insert(pending.id.clone());
        tokio::spawn(async move {
            let delivered = room.deliver(token, cycle, &pending).await;
            let mut inner = room.lock();
            if let Err(error) = delivered { if inner.current(token, cycle) { inner.stop_at(RoomPhase::Paused, error); } }
            inner.finish(token);
            room.commit(&mut inner);
        });
        true
    }

    async fn deliver(&self, token: u64, cycle: u64, pending: &PendingDelivery) -> Result<(), String> {
        let (role, reference) = (pending.role, &pending.reference);
        let waits = |inner: &Inner| inner.current(token, cycle) && inner.room.pending.as_ref().is_some_and(|now| now.id == pending.id);
        let prepared = load_handoff(&*self.backend, &reference.id).await.map_err(|failure| failure.to_string())?;
        let (sending, serial) = {
            let mut inner = self.lock();
            if !waits(&inner) { return Ok(()); }
            if !inner.all_ready() || inner.any_busy() || inner.any_queued() { return Err("La sala cambió mientras se preparaba la entrega. Revisa y reanuda.".into()); }
            let session = inner.session(role).clone();
            if session.read(|state| handoff_already_sent(&state.items, &reference.id))? {
                inner.change(|room| {
                    (room.phase, room.pending) = (RoomPhase::Paused, None);
                    delivered_to(room, pending);
                    room.error = Some("La entrega ya aparece en el historial. Revisa el resultado antes de continuar.".into());
                });
                return Ok(());
            }
            let kind = inner.kinds.get(&reference.id).copied().unwrap_or(if role == RoomRole::Planner { SendKind::Plan } else { SendKind::Execute });
            let task = room_request_text(&prepared.content);
            if role == RoomRole::Planner && inner.original.as_ref().is_none_or(|original| original.cycle != cycle) {
                inner.original = Some(Original { cycle, task: task.clone().unwrap_or_default(), start: session.read(|state| state.items.len()) });
            }
            let serial = inner.issue(role, kind, true);
            let outgoing = inner.attachments.remove(&reference.id);
            let default = if role == RoomRole::Planner { workflow_planning_instruction(planner_writes(&inner.room)) } else { IMPLEMENTATION_INSTRUCTION };
            let text = build_handoff_prompt(&prepared, reference.instruction.as_deref().unwrap_or(default))?;
            let (images, previews, display) = match outgoing {
                Some(outgoing) => (outgoing.images, outgoing.previews, outgoing.display),
                None => (Vec::new(), Vec::new(), match kind {
                    SendKind::Execute => format!("Implementa el plan definitivo de {}.", inner.room.planner.agent.profile_name),
                    _ => task.unwrap_or_else(|| "Continúa la planificación con el contexto de esta conversación.".into()),
                }),
            };
            (session.send(Outgoing { text, images, previews, display: Some(display) }), serial)
        };
        let accepted = sending.await;
        let mut inner = self.lock();
        if !waits(&inner) { return Ok(()); }
        if !accepted { return Err("El agente no confirmó la recepción. Revisa el historial antes de reanudar.".into()); }
        inner.accept(role, serial);
        inner.change(|room| {
            (room.pending, room.error) = (None, None);
            delivered_to(room, pending);
            if let Some(plan) = room.plan.as_mut().filter(|plan| plan.id == reference.id) { plan.pending = false; }
        });
        Ok(())
    }

    /// El final de un turno que pidió esta sala hace avanzar el ciclo: el plan pasa al ejecutor o el trabajo termina.
    fn turn_ended(&self, inner: &mut Inner) -> bool {
        if inner.operation.is_some() || inner.room.pending.is_some() || !matches!(inner.room.phase, RoomPhase::Planning | RoomPhase::Waiting | RoomPhase::Executing) { return false; }
        for role in RoomRole::BOTH {
            let Some(issued) = inner.issued[role as usize].as_ref().filter(|issued| issued.accepted && issued.cycle == inner.room.cycle) else { continue };
            let session = inner.session(role).clone();
            let ended = session.read(|state| state.last_completion.clone()).filter(|completion| Some(&completion.id) != issued.previous.as_ref()
                && !inner.consumed.contains(&(role, completion.id.clone())) && completion.message_ids.iter().any(|id| !issued.users.contains(id)));
            let (Some(completion), kind) = (ended, issued.kind) else { continue };
            let key = (role, completion.id.clone());
            if completion.status != CompletionStatus::Completed {
                inner.consumed.insert(key);
                if completion.status == CompletionStatus::Interrupted { inner.stop_at(RoomPhase::Paused, "El turno fue detenido. Revisa el historial antes de reanudar."); }
                else { inner.stop_at(RoomPhase::Failed, "El agente no terminó correctamente. Revisa el error antes de continuar."); }
                return true;
            }
            if inner.any_busy() || inner.any_queued() || !inner.all_ready() { return false; }
            inner.consumed.insert(key);
            if role == RoomRole::Executor || kind == SendKind::Message {
                inner.change(|room| (room.phase, room.error) = (RoomPhase::Completed, None));
                return true;
            }
            match session.read(|state| completed_workflow_plan(&state.items, &completion)) {
                Some(plan) => self.hand_plan(inner, plan),
                None => inner.change(|room| {
                    (room.phase, room.active) = (RoomPhase::Waiting, RoomRole::Planner);
                    room.error = Some("El planificador espera tu respuesta o todavía no ha entregado un plan definitivo.".into());
                }),
            }
            return true;
        }
        false
    }

    /// Prepara la entrega del plan. El ejecutor recibe la petición, el plan y las tareas, no el historial del planificador:
    /// podría no caber.
    fn hand_plan(&self, inner: &mut Inner, plan: String) {
        let Some(room) = self.this.upgrade() else { return };
        let (token, cycle) = (inner.operate(), inner.room.cycle);
        inner.change(|room| (room.phase, room.error) = (RoomPhase::Transferring, None));
        let context = inner.original.as_ref().filter(|original| original.cycle == cycle).ok_or_else(|| "Falta la solicitud de este ciclo. Revisa el contexto antes de reanudar.".to_string())
            .and_then(|request| inner.session(RoomRole::Planner).read(|state| {
                let items = state.items.get(request.start..).unwrap_or(&[]);
                let task = |item: &ChatItem| item.as_user().is_some_and(|user| sanitize_handoff_text(&user.text) == request.task);
                let clarifications = workflow_clarifications(items.iter().filter(|item| !task(item)));
                let original = format!("{}\n\n## Aclaraciones del usuario\n{}",
                    if request.task.is_empty() { "La solicitud original está en la conversación del planificador; sigue el plan." } else { &request.task },
                    if clarifications.is_empty() { "Sin aclaraciones adicionales." } else { &clarifications });
                let tasks = chat_tasks(items, &inner.room.planner.agent.profile_name);
                workflow_plan_context(&plan, &original, &self.source(inner, RoomRole::Planner), &tasks, self.backend.now())
            }));
        tokio::spawn(async move {
            // Con la rama y el estado basta: el ejecutor mira él los cambios que necesite.
            let prepared = match context {
                Ok(context) => prepare_handoff(&*room.backend, &context, GitSnapshot::Status).await.map_err(|failure| failure.to_string()),
                Err(error) => Err(error),
            };
            let mut inner = room.lock();
            if inner.current(token, cycle) {
                match prepared {
                    Err(error) => inner.stop_at(RoomPhase::Failed, error),
                    Ok(_) if inner.room.phase != RoomPhase::Transferring => {}
                    Ok(_) if inner.any_queued() => inner.change(|room| {
                        (room.phase, room.active) = (RoomPhase::Waiting, RoomRole::Planner);
                        room.error = Some("El planificador debe leer las aclaraciones en cola antes de entregar el plan.".into());
                    }),
                    Ok(prepared) => {
                        inner.refresh();
                        let reference = HandoffReference { id: prepared.id, source_label: prepared.source_label, pending: true, instruction: Some(IMPLEMENTATION_INSTRUCTION.into()) };
                        inner.kinds.insert(reference.id.clone(), SendKind::Execute);
                        inner.change(|room| {
                            (room.phase, room.active, room.error) = (RoomPhase::Executing, RoomRole::Executor, None);
                            // El plan sustituye a lo que investigó el planificador: el ejecutor solo recibirá lo posterior. También
                            // hace las veces de un chat heredado que fuera para él.
                            room.pending = Some(PendingDelivery { id: reference.id.clone(), role: RoomRole::Executor, reference: reference.clone(), cursor: Some(room.order.last().cloned()) });
                            room.plan = Some(reference);
                            if room.setup_role == Some(RoomRole::Executor) { (room.setup_context, room.setup_role) = (None, None); }
                        });
                    }
                }
            }
            inner.finish(token);
            room.commit(&mut inner);
        });
    }

    fn source(&self, inner: &Inner, role: RoomRole) -> HandoffSource {
        let agent = &inner.room.participant(role).agent;
        HandoffSource {
            session_id: format!("{}-{}", inner.room.id, role.name()), provider: agent.provider, profile_id: Some(agent.profile_id.clone()), profile_name: agent.profile_name.clone(),
            title: if inner.title.is_empty() { "Sala de agentes".into() } else { inner.title.clone() },
            project_id: self.context.project_id.clone(), project_name: self.context.project_name.clone(), cwd: inner.options.cwd.clone(),
        }
    }

    // --- Preparar una entrega ---------------------------------------------------------------------------

    /// Reserva la sala para preparar una entrega y mira qué le falta a ese agente. `None` si ahora no se puede.
    fn begin(&self, inner: &mut Inner, order: Order) -> Option<Started> {
        inner.refresh();
        if inner.operation.is_some() || inner.any_busy() || inner.any_queued() || !inner.all_ready() { return None; }
        let (role, cycle) = (order.role, inner.room.cycle + u64::from(order.new_cycle));
        let token = inner.operate();
        let own_history = inner.session(role).read(|state| state.items.iter().any(|item| matches!(item, ChatItem::User(_))));
        let delivery = room_delivery(&inner.room, &inner.state.items, role, own_history);
        let room = &inner.room;
        // El chat heredado es para quien no reanuda esa conversación; en las salas antiguas, para el primero que envíe.
        let setup = room.setup_context.as_ref().filter(|_| room.setup_role.is_none_or(|owner| owner == role));
        let started = Started {
            token, cycle, first: !inner.state.items.iter().any(|item| matches!(item, ChatItem::User(_))), from: room.active,
            peer: format!("{} · {}", role.peer().label(), room.participant(role.peer()).agent.profile_name), planner_writes: planner_writes(room),
            recovered: room.pending.as_ref().filter(|_| order.resume).map(|pending| pending.reference.id.clone()),
            inherited: setup.filter(|_| delivery.full).map(|setup| setup.id.clone()), consumes_setup: setup.is_some(), delivery, order,
        };
        inner.change(|room| {
            (room.active, room.cycle, room.phase, room.error) = (role, cycle, RoomPhase::Transferring, None);
            if started.order.new_cycle { room.plan = None; }
        });
        Some(started)
    }

    /// Prepara la entrega y la deja pendiente. Es `false` si falló o si alguien la detuvo por el camino.
    async fn prepare(self: Arc<Self>, started: Started) -> bool {
        let (token, cycle) = (started.token, started.cycle);
        let prepared = self.package(&started).await;
        let mut inner = self.lock();
        let current = inner.current(token, cycle);
        let ready = current && match prepared {
            Ok(Some(pending)) => { self.leave_pending(&mut inner, started, pending); true }
            Ok(None) => false,
            Err(error) => { inner.stop_at(RoomPhase::Failed, error); false }
        };
        inner.finish(token);
        self.commit(&mut inner);
        ready
    }

    /// Junta la petición con el contexto que le falta al agente y lo guarda. `None` si ya no hace falta.
    async fn package(&self, started: &Started) -> Result<Option<Package>, String> {
        let Started { order, token, cycle, delivery, .. } = started;
        let load = |id: Option<&String>| {
            let work = id.map(|id| (self.backend.clone(), id.clone()));
            async move { match work { Some((backend, id)) => load_handoff(&*backend, &id).await.map(|prepared| Some(prepared.content)).map_err(|failure| failure.to_string()), None => Ok(None) } }
        };
        let (recovered, inherited) = (load(started.recovered.as_ref()).await?, load(started.inherited.as_ref()).await?);
        let source = { let inner = self.lock(); if !inner.current(*token, *cycle) { return Ok(None); } self.source(&inner, started.from) };
        let task = sanitize_handoff_text(&order.text);
        // La petición va siempre entera; el contexto se queda con el sitio que deje.
        let mut content = format!("# Solicitud actual del usuario\n\n{task}");
        let space = |content: &str, heading: i64| CONTENT_BUDGET - content.len() as i64 - heading;
        let limit = |space: i64| space.max(0) as usize;
        // La foto del proyecto que llevan esos paquetes es vieja: esta entrega lleva la suya.
        if let Some(recovered) = &recovered {
            content += &format!("\n\n## Contexto de la entrega pendiente que se revisa\n\n{}", clip_handoff_text(without_git_snapshot(recovered), limit(space(&content, 64)) / 2));
        }
        if let Some(inherited) = &inherited {
            content += &format!("\n\n## Contexto anterior del chat\n\n{}", clip_handoff_text(without_git_snapshot(inherited), limit(space(&content, 64))));
        } else if delivery.full && !delivery.items.is_empty() {
            let context = create_handoff_context_up_to(&delivery.items, &source, self.backend.now(), limit(space(&content, 16)));
            content += &format!("\n\n{}", context.content);
        } else if !delivery.items.is_empty() {
            let (name, budget) = (&started.peer, limit(space(&content, 160).min(DELTA_BUDGET)));
            let updates = room_updates(&delivery.items, &UpdateLabels { user: &format!("Usuario → {name}"), agent: name }, budget);
            content += &format!("\n\n## Novedades de {name} desde tu última entrega\n\n{}", updates.text);
        }
        // Los cambios enteros solo cuando empieza (o retoma) sin conocerlos; después basta el estado si trabajó el otro agente.
        let git = if order.resume || delivery.full { GitSnapshot::Full } else if delivery.peer_work { GitSnapshot::Status } else { GitSnapshot::None };
        let context = HandoffContext { source, content, created_at: self.backend.now(), message_count: delivery.items.len(), truncated: false, images_omitted: 0 };
        let prepared = prepare_handoff(&*self.backend, &context, git).await.map_err(|failure| failure.to_string())?;
        Ok(Some(Package { id: prepared.id, label: prepared.source_label, request: recovered.as_deref().and_then(room_request_text), task }))
    }

    fn leave_pending(&self, inner: &mut Inner, started: Started, package: Package) {
        let Started { order: Order { role, kind, new_cycle, images, previews, resume, .. }, cycle, delivery, .. } = started;
        let Package { id, label, request, task } = package;
        if role == RoomRole::Planner && (new_cycle || inner.original.as_ref().is_none_or(|original| original.cycle != cycle)) {
            let start = inner.session(RoomRole::Planner).read(|state| state.items.len());
            inner.original = Some(Original { cycle, task: request.unwrap_or_else(|| task.clone()), start });
        }
        // Dentro de un ciclo, la instrucción completa ya está en esa conversación.
        let again = !delivery.full && !new_cycle && !resume;
        let instruction = format!("Atiende la solicitud actual del usuario indicada al principio del contexto transferido. {}", match kind {
            SendKind::Plan if again => PLANNING_REMINDER,
            SendKind::Plan => workflow_planning_instruction(started.planner_writes),
            SendKind::Execute if again => IMPLEMENTATION_REMINDER,
            SendKind::Execute => IMPLEMENTATION_INSTRUCTION,
            SendKind::Message => "Comprueba el estado actual del proyecto antes de actuar y respeta los permisos elegidos.",
        });
        if started.first { let _ = self.context.events.send(SessionEvent::Titled(conversation_title(&task))); }
        inner.kinds.insert(id.clone(), kind);
        inner.attachments.insert(id.clone(), Attachment { images, previews, display: task });
        inner.change(|room| {
            (room.active, room.phase, room.error) = (role, if role == RoomRole::Planner { RoomPhase::Planning } else { RoomPhase::Executing }, None);
            let reference = HandoffReference { id: id.clone(), source_label: label, pending: true, instruction: Some(instruction) };
            room.pending = Some(PendingDelivery { id, role, reference, cursor: Some(delivery.cursor) });
            if started.consumes_setup { (room.setup_context, room.setup_role) = (None, None); }
        });
        inner.set_plan_intent(false);
    }

    // --- Lo que pide la persona --------------------------------------------------------------------------

    /// Qué hacer con un mensaje: entregarlo la sala, dejarlo seguir (`None`) o decir por qué no se puede.
    fn receive(&self, inner: &Inner, message: Outgoing) -> Result<Option<Order>, &'static str> {
        let Outgoing { text, images, previews, .. } = message;
        if is_bare_prefix(&text) { return Err("Añade la tarea al mensaje. Tu borrador se conserva."); }
        let (room, busy) = (&inner.room, inner.any_busy() || inner.any_queued());
        let route = if inner.plan_intent { Route { plan: true, role: RoomRole::Planner, text: text.clone() } } else { route_room_message(&text, room) };
        if inner.operation.is_some() || room.pending.is_some() || room.phase == RoomPhase::Transferring { return Err("Espera a que termine la entrega o detén la sala antes de enviar otra tarea."); }
        if !inner.all_ready() { return Err("Espera a que ambas sesiones y sus colas estén disponibles."); }
        if (route.plan || route.role != room.active) && busy { return Err("Termina o detén el turno y resuelve la cola antes de cambiar de agente o de planificación."); }
        if inner.turns(route.role.peer()) > 0 { return Err("El otro agente sigue trabajando. Espera o detén la sala."); }
        if busy { return if route.text == text { Ok(None) } else { Err("Durante el turno, envía las aclaraciones sin prefijo al agente activo.") }; }
        let new_cycle = route.plan || room.phase == RoomPhase::Idle && route.role == RoomRole::Planner;
        let kind = match route.role {
            RoomRole::Planner if new_cycle || matches!(room.phase, RoomPhase::Planning | RoomPhase::Waiting) => SendKind::Plan,
            RoomRole::Planner => SendKind::Message,
            RoomRole::Executor => SendKind::Execute,
        };
        Ok(Some(Order { role: route.role, text: route.text, kind, new_cycle, images, previews, resume: false }))
    }

    /// Manda un mensaje a la conversación de un papel, sin preparar ninguna entrega: una aclaración o lo que esperaba.
    async fn send_to(self: Arc<Self>, role: Option<RoomRole>, message: Outgoing, now: bool) -> bool {
        let (role, sending, serial, token) = {
            let mut inner = self.lock();
            let room = &inner.room;
            let role = role.unwrap_or(room.active);
            if !inner.mounted || inner.operation.is_some() || room.pending.is_some() || matches!(room.phase, RoomPhase::Paused | RoomPhase::Failed | RoomPhase::Transferring) || inner.turns(role.peer()) > 0 { return false; }
            let kind = match role {
                RoomRole::Planner if matches!(room.phase, RoomPhase::Planning | RoomPhase::Waiting) => SendKind::Plan,
                RoomRole::Planner => SendKind::Message,
                RoomRole::Executor => SendKind::Execute,
            };
            let serial = inner.issue(role, kind, false);
            inner.change(|room| (room.active, room.phase, room.error) = (role, if role == RoomRole::Planner { RoomPhase::Planning } else { RoomPhase::Executing }, None));
            let session = inner.session(role).clone();
            let sending = if message.text == INBOX_WAKE { session.deliver_queued() } else if now { session.send_now(message) } else { session.send(message) };
            let token = inner.generation;
            self.commit(&mut inner);
            (role, sending, serial, token)
        };
        let accepted = sending.await;
        let mut inner = self.lock();
        if !inner.mounted || inner.generation != token { return false; }
        if accepted { inner.accept(role, serial); }
        else {
            inner.issued = [None, None];
            inner.stop_at(RoomPhase::Paused, "La aclaración no se entregó. Revisa la conversación antes de reanudar.");
        }
        self.commit(&mut inner);
        accepted
    }

    /// Detiene los dos agentes y lo que se estuviera entregando.
    fn stop(&self) {
        let mut inner = self.lock();
        inner.next_generation();
        (inner.operation, inner.issued) = (None, [None, None]);
        inner.set_working(false);
        inner.stop_at(RoomPhase::Paused, "Sala detenida. Revisa el historial antes de reanudar.");
        for role in RoomRole::BOTH { inner.session(role).clone().interrupt(); }
        self.commit(&mut inner);
    }

    fn perform(self: Arc<Self>, request: RoomRequest) {
        let mut inner = self.lock();
        let free = |inner: &Inner| inner.operation.is_none() && inner.room.pending.is_none() && !inner.any_busy() && !inner.any_queued();
        match request {
            RoomRequest::Select { role } if role == inner.room.active => {}
            RoomRequest::Select { role } if free(&inner) => { inner.set_plan_intent(false); inner.change(|room| room.active = role); }
            RoomRequest::Select { .. } => inner.say("Termina el turno y resuelve la cola antes de cambiar de agente."),
            RoomRequest::NewPlanning if free(&inner) => { inner.change(|room| room.active = RoomRole::Planner); inner.set_plan_intent(true); }
            RoomRequest::NewPlanning => inner.say("Termina o detén el turno y resuelve la cola antes de empezar otra planificación."),
            RoomRequest::CancelPlanning => inner.set_plan_intent(false),
            RoomRequest::Resume => self.resume(&mut inner),
            RoomRequest::ContinueQueue { role } => self.continue_queue(&mut inner, role),
            RoomRequest::CancelMessage { role, id } => {
                let (room, removed) = (self.clone(), inner.session(role).queue().remove(&id));
                tokio::spawn(async move { if let Err(failure) = removed.await { room.tell(failure.to_string()); } });
            }
            RoomRequest::SetModel { role, model } => inner.session(role).clone().set_model(&model),
            RoomRequest::SetEffort { role, effort } => inner.session(role).clone().set_effort(&effort),
            RoomRequest::Retry { role } => { tokio::spawn(inner.session(role).clone().start()); }
        }
        self.commit(&mut inner);
    }

    fn tell(&self, text: String) {
        let mut inner = self.lock();
        inner.say(text);
        self.commit(&mut inner);
    }

    /// Confirma que alguien revisó la conversación de `role` y sigue con `then`, que recibe la sala ya libre.
    fn recover_then<F>(&self, inner: &mut Inner, role: RoomRole, then: impl FnOnce(Arc<Self>) -> F + Send + 'static) where F: Future<Output = ()> + Send {
        let Some(room) = self.this.upgrade() else { return };
        let (token, cycle) = (inner.operate(), inner.room.cycle);
        let recovered = inner.session(role).clone().recover();
        tokio::spawn(async move {
            let recovered = recovered.await;
            {
                let mut inner = room.lock();
                if !inner.mounted || inner.generation != token || inner.room.cycle != cycle { return; }
                inner.finish(token);
                if let Err(error) = recovered { inner.say(error); room.commit(&mut inner); return; }
            }
            then(room).await;
        });
    }

    fn resume(&self, inner: &mut Inner) {
        let role = inner.room.pending.as_ref().map_or(inner.room.active, |pending| pending.role);
        if inner.any_busy() || inner.any_queued() || !inner.all_ready() || inner.operation.is_some() {
            return inner.say("Resuelve los turnos o mensajes pendientes y espera a que ambas sesiones estén listas.");
        }
        let (text, kind) = match role {
            RoomRole::Planner => ("Retoma la planificación de la tarea actual, teniendo en cuenta las aclaraciones y el estado actual. Entrega el plan definitivo cuando esté listo.", SendKind::Plan),
            RoomRole::Executor => ("Retoma la implementación de la tarea y el plan actuales. Comprueba primero qué cambios y pasos ya están hechos; continúa desde el estado actual sin repetirlos.", SendKind::Execute),
        };
        self.recover_then(inner, role, move |room| async move {
            let started = {
                let mut inner = room.lock();
                let started = room.begin(&mut inner, Order { role, text: text.into(), kind, new_cycle: false, images: Vec::new(), previews: Vec::new(), resume: true });
                room.commit(&mut inner);
                started
            };
            if let Some(started) = started { room.prepare(started).await; }
        });
    }

    /// La cola de una sala detenida o recuperada solo sigue si alguien lo pide.
    fn continue_queue(&self, inner: &mut Inner, role: RoomRole) {
        if inner.operation.is_some() || inner.any_busy() || !inner.all_ready() { return; }
        if inner.session(role).queue().inspect(|queue| !queue.outbox.is_empty()) { return inner.say("Revisa el envío directo pendiente antes de continuar con esta cola."); }
        inner.issued = [None, None];
        inner.change(|room| room.error = Some("Leyendo la cola por indicación tuya. Revisa el resultado antes de reanudar el ciclo.".into()));
        self.recover_then(inner, role, move |room| async move {
            let sending = { let mut inner = room.lock(); let sending = inner.session(role).clone().deliver_queued(); room.commit(&mut inner); sending };
            sending.await;
        });
    }

    /// Una operación de la cola conjunta, en la del agente que toca.
    fn queue_operation(self: Arc<Self>, command: &'static str, args: Value) -> QueueAnswer {
        let failed = |reason: &str| -> QueueAnswer { let failure = reason.into(); Box::pin(async move { Err(failure) }) };
        let mut inner = self.lock();
        if command == "list" {
            let loads = RoomRole::BOTH.map(|role| inner.session(role).queue().load());
            let room = self.clone();
            return Box::pin(async move {
                for load in loads { load.await?; }
                room.commit(&mut room.lock());
                Ok(room.queue.snapshot())
            });
        }
        let own = inner.active().queue();
        let id = args.text(if matches!(command, "ack_direct" | "restore_direct") { "dispatchId" } else { "messageId" });
        let (role, work) = match (command, RoomRole::split(id)) {
            ("enqueue", _) => match serde_json::from_value(args.field("message").clone()) { Ok(message) => (None, own.enqueue(message)), Err(error) => return failed(&error.to_string()) },
            // Quien lee la cola es el asistente, y cada uno lee la suya.
            ("read", _) => return own.read(None),
            ("ack", _) => return own.ack(args.text("receiptId"), || true),
            (_, None) => return failed("No se encontró el agente al que pertenece el mensaje en cola."),
            (_, Some((role, id))) => {
                let queue = inner.session(role).queue();
                (Some(role), match command {
                    "remove" => queue.remove(id),
                    "update" => queue.update(id, args.text("text"), args.text("expectedText")),
                    "ack_direct" => queue.ack_direct(id),
                    "restore_direct" => queue.restore_direct(id),
                    // Reservar un mensaje es el primer paso para enviarlo ya: aquí se sabe si a su agente le toca.
                    "claim_direct" => match (inner.send_reason(role), serde_json::from_value::<QueuedMessage>(args.field("expected").clone())) {
                        (Some(reason), _) => return failed(reason),
                        (None, Ok(expected)) => queue.claim_direct(id, &QueuedMessage { id: id.into(), ..expected }),
                        (None, Err(error)) => return failed(&error.to_string()),
                    },
                    _ => return failed("La cola de una sala no admite esa operación."),
                })
            }
        };
        inner.queue_writes += 1;
        drop(inner);
        let finished = tokio::spawn(async move {
            let answer = work.await;
            let mut inner = self.lock();
            inner.queue_writes -= 1;
            inner.dirty = true;
            self.commit(&mut inner);
            answer.map(|snapshot| match role { Some(role) => room_queue_snapshot(role, &snapshot), None => snapshot })
        });
        Box::pin(async move { finished.await.unwrap_or_else(|error| Err(error.to_string().into())) })
    }
}

/// Una entrega ya guardada.
struct Package {
    id: String,
    label: String,
    /// La petición que llevaba la entrega que se retoma.
    request: Option<String>,
    task: String,
}

fn planner_writes(room: &AgentRoom) -> bool { room.planner.mode.as_deref().is_some_and(|mode| mode != "plan") }

/// Una entrega aceptada, o que ya estaba en el historial, adelanta el sitio de ese agente. Las antiguas no dicen cuál es.
fn delivered_to(room: &mut AgentRoom, pending: &PendingDelivery) { if let Some(cursor) = &pending.cursor { room.delivered.insert(pending.role, cursor.clone()); } }

impl ChatSession for RoomSession {
    fn provider(&self) -> Provider { let inner = self.lock(); inner.room.participant(inner.room.active).agent.provider }

    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) {
        let mut inner = self.lock();
        inner.refresh();
        look(&inner.state);
    }

    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }
    fn terminals(&self) -> Option<Arc<AgentTerminals>> { self.active().terminals() }
    fn auto_compact_at(&self) -> Option<u64> { self.active().auto_compact_at() }
    fn extras(&self) -> SessionExtras { self.active().extras() }
    fn group(self: Arc<Self>) -> Option<Arc<dyn GroupSession>> { Some(self) }

    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) {
        let mut inner = self.lock();
        let before = inner.options.clone();
        change(&mut inner.options);
        let SessionOptions { desktop_enabled, desktop_fast, desktop_assist, a11y_enabled, .. } = before;
        let options = SessionOptions { desktop_enabled, desktop_fast, desktop_assist, a11y_enabled, ..inner.options.clone() };
        inner.options = options.clone();
        if (&options.worktree_root, &options.integrations, &options.auto_compact) == (&before.worktree_root, &before.integrations, &before.auto_compact) { return; }
        for seat in &inner.seats {
            seat.session.configure(&mut |own| {
                own.worktree_root.clone_from(&options.worktree_root);
                (own.integrations, own.auto_compact) = (options.integrations, options.auto_compact);
            });
        }
    }

    fn show(self: Arc<Self>) {
        let mut inner = self.lock();
        if std::mem::replace(&mut inner.shown, true) { return; }
        for role in RoomRole::BOTH { inner.session(role).clone().show(); }
        self.commit(&mut inner);
    }

    fn start(self: Arc<Self>) -> BoxFuture<()> { self.active().start() }
    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> {
        if message.text == INBOX_WAKE { return self.deliver_queued(); }
        run_now(self.send_to(None, message, false))
    }
    fn send_now(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { run_now(self.send_to(None, message, true)) }
    fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> { self.active().steer(message) }
    fn reads_inbox(&self) -> bool { self.active().reads_inbox() }
    fn notify_inbox(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.active().notify_inbox() }
    fn edit(self: Arc<Self>, _id: String, _message: Outgoing) -> BoxFuture<Result<(), String>> {
        Box::pin(async { Err("El historial compartido se conserva completo. Envía una corrección como mensaje nuevo.".into()) })
    }
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> {
        let role = { let inner = self.lock(); RoomRole::BOTH.into_iter().find(|role| inner.queued(*role)) };
        run_now(self.send_to(role, Outgoing { text: INBOX_WAKE.into(), ..Outgoing::default() }, false))
    }
    fn reset(self: Arc<Self>) { self.tell("El historial compartido se conserva. Usa Nueva planificación para iniciar otro ciclo.".into()); }

    fn run_command(self: Arc<Self>, name: &str, args: &str) -> bool {
        let (session, reason) = {
            let inner = self.lock();
            let command = local_command(inner.room.participant(inner.room.active).agent.provider, name);
            (inner.active().clone(), match command {
                None | Some("model" | "effort" | "fast" | "permissions" | "status" | "help") => None,
                Some("clear" | "new" | "reset") => Some("Usa Nueva planificación para conservar las dos conversaciones."),
                Some(_) => inner.command_reason(),
            })
        };
        match reason { Some(reason) => { self.tell(reason.into()); true } None => session.run_command(name, args) }
    }

    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.active().refresh_skills() }
    fn notice(&self, tone: Tone, text: &str) { self.active().notice(tone, text); }
    fn interrupt(self: Arc<Self>) { self.stop(); }
    fn refresh_usage(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.active().refresh_usage() }
    fn run_setup(self: Arc<Self>, action: &str) -> BoxFuture<()> { self.active().run_setup(action) }
    fn recover(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.active().recover() }

    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) {
        let found = {
            let mut inner = self.lock();
            inner.refresh();
            inner.thread.owner(&inner.state.items, item).and_then(|(role, index)| {
                let session = inner.session(role).clone();
                let own = session.read(|state| state.items.get(index).and_then(ChatItem::as_permission).filter(|card| card.state == Decision::Pending).map(|card| card.id.clone()));
                Some((session, own?))
            })
        };
        match found { Some((session, own)) => session.answer(&own, allowed, remember, choices), None => self.tell("Esta solicitud ya no está pendiente.".into()) }
    }

    fn set_mode(self: Arc<Self>, mode: &str) { self.active().set_mode(mode); }
    fn set_model(self: Arc<Self>, model: &str) { self.active().set_model(model); }
    fn set_effort(self: Arc<Self>, effort: &str) { self.active().set_effort(effort); }
    fn set_fast(self: Arc<Self>, fast: bool) { self.active().set_fast(fast); }

    fn close(self: Arc<Self>) {
        let mut inner = self.lock();
        if !std::mem::replace(&mut inner.mounted, false) { return; }
        inner.next_generation();
        inner.operation = None;
        self.closed.cancel();
        for seat in &inner.seats {
            seat.open.cancel();
            seat.session.clone().close();
        }
    }
}

impl RoomSession {
    /// La conversación que recibe lo que se le pide al chat.
    fn active(&self) -> Arc<dyn ChatSession> { self.lock().active().clone() }
}

impl GroupSession for RoomSession {
    fn members(&self) -> Vec<Member> {
        let inner = self.lock();
        RoomRole::BOTH.into_iter().map(|role| Member {
            id: role.name().into(),
            label: format!("{} · {}", inner.room.participant(role).agent.profile_name, if role == RoomRole::Planner { "planificación" } else { "ejecución" }),
            peer: message_queue_id(&format!("{}-{}", inner.room.id, role.name())),
            session: inner.session(role).clone(),
        }).collect()
    }

    fn saved(&self) -> Saved {
        let mut inner = self.lock();
        inner.refresh();
        Saved { field: "agentRoom", value: json!(inner.room) }
    }

    fn view(&self) -> Value { json!(self.lock().view()) }
    fn locked(&self) -> Option<String> { self.lock().locked().then(|| LOCKED.into()) }

    fn tasks(&self) -> Option<Vec<ChatTask>> {
        let mut inner = self.lock();
        inner.refresh();
        Some(room_tasks(&inner.state.items, &inner.room.planner.agent.profile_name, &inner.room.executor.agent.profile_name))
    }

    fn agent(&self) -> String { let inner = self.lock(); inner.room.participant(inner.room.active).agent.profile_name.clone() }

    fn send_reason(&self, message: &str) -> Option<String> {
        let inner = self.lock();
        inner.send_reason(RoomRole::split(message).map_or(inner.room.active, |(role, _)| role)).map(Into::into)
    }

    fn before_send(self: Arc<Self>, message: Outgoing) -> BoxFuture<BeforeSend> {
        run_now(async move {
            let started = {
                let mut inner = self.lock();
                match self.receive(&inner, message) {
                    Err(reason) => return BeforeSend::Blocked(reason.into()),
                    Ok(None) => return BeforeSend::Continue,
                    Ok(Some(order)) => { let started = self.begin(&mut inner, order); self.commit(&mut inner); started }
                }
            };
            let accepted = match started { Some(started) => self.clone().prepare(started).await, None => false };
            if accepted { BeforeSend::Accepted } else { BeforeSend::Blocked(self.lock().room.error.clone().unwrap_or_default()) }
        })
    }

    fn request(self: Arc<Self>, action: Value) -> BoxFuture<Result<Value, String>> {
        let request = serde_json::from_value::<RoomRequest>(action);
        Box::pin(async move { self.perform(request.map_err(|error| format!("Una sala no sabe hacer eso: {error}"))?); Ok(Value::Null) })
    }

    fn rename(&self, title: &str) {
        let mut inner = self.lock();
        if inner.title == title { return; }
        inner.title = title.into();
        inner.dirty = true;
        self.announce(&mut inner);
    }
}
