//! Un equipo en marcha: abre la conversación de cada miembro y las coordina. De `src/components/AgentTeamView.tsx`.
//!
//! El reparto guardado (qué tareas hay, cuál está reservada, qué informes llegaron) es de Trex y se usa con los comandos
//! `agent_team_*`. Aquí se decide cuándo entregar cada tarea ([`schedule`](super::schedule)), qué recibe el principal con
//! cada mensaje de la persona ([`send`](super::send)) y qué se ve de todo ello ([`view`](super::view)).
//!
//! Todo lo que cambia está en [`Inner`], detrás de un candado que se toma con [`TeamSession::enter`]. Lo que en la ventana
//! hacían los efectos de React ocurre al soltarlo ([`TeamSession::settle`]): enseñar a los miembros que ya pueden arrancar,
//! abrir el reparto, empezar a coordinar o dejar de hacerlo. El orden de los candados es siempre el equipo y luego sus
//! sesiones: ninguna sesión llama al equipo.
//!
//! Cada vez que el equipo se reanuda empieza una época: las sesiones se cierran y se abren otras con la misma conversación,
//! y lo que quedara pendiente de la anterior ya no vale. Nada se entrega dos veces: lo que no se sabe si llegó deja el
//! equipo en pausa hasta que la persona lo revisa.
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use serde_json::{json, Value};
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

use super::model::{normalize_agent_team, permission_change_note, with_member_permission, AgentTeam, TaskStatus, TaskUsage, TeamMember, TeamPhase, TeamSnapshot, TeamTask};
use super::schedule::Run;
use super::thread::JointThread;
use super::usage::{add_to_ledger, observe_usage, AccountPlans, UsageObservation};
use crate::backend::{Backend, BoxFuture, Failure};
use crate::chat::content::pending_permissions;
use crate::chat::permissions::default_agent_permission;
use crate::chat::plan_usage::PlanUsage;
use crate::chat::subagents::{Branch, NativeStatus, NativeSubagents};
use crate::chat::tasks::{chat_tasks, team_tasks, ChatTask};
use crate::chat::terminals::AgentTerminals;
use crate::chat::{ChatItem, ChatState, ContextUsage, Decision, ProcessState, QuestionChoice, Tone};
use crate::group::{BeforeSend, GroupContext, GroupSession, Member, Said, Saved};
use crate::handoff::HandoffSource;
use crate::launch::api::{call, send};
use crate::launch::lock;
use crate::launch::team::{TEAM_COORDINATOR_POLICY, TEAM_READER_POLICY};
use crate::process::run_now;
use crate::queue::{message_queue_id, ChatQueue, INBOX_WAKE};
use crate::session::{ChatSession, Delivery, Outgoing, Provider, SessionEvent, SessionExtras, SessionOptions, TeamBinding};

/// Lo que dice el móvil mientras no se puede escribir.
const LOCKED: &str = "Un flujo de trabajo controla esta sesión ahora mismo.";
const NOT_SENT: &str = "Revisa y reanuda el equipo antes de enviar nuevas instrucciones.";
pub(super) const STOPPED: &str = "Equipo detenido. Revisa los resultados antes de reanudar.";
/// Comandos que solo consultan o eligen algo del principal.
pub(super) const COMMANDS: [&str; 8] = ["help", "model", "models", "effort", "usage", "context", "skills", "status"];

/// La conversación de un miembro en esta época.
pub(super) struct Seat {
    pub id: String,
    pub session: Arc<dyn ChatSession>,
    /// Lo último que se miró de su estado.
    states: watch::Receiver<u64>,
    /// Con qué opciones está abierta.
    options: SessionOptions,
    shown: bool,
    observed: Option<UsageObservation>,
    pub turns: usize,
    pub context: Option<ContextUsage>,
    pub plan: Option<PlanUsage>,
}

/// Una tarea que se está entregando o que ya tiene un subagente.
pub(super) struct Attempt {
    pub serial: u64,
    pub task: String,
    pub member: String,
    /// El último turno que había terminado y los mensajes que ya estaban: el informe es del siguiente.
    pub previous: Option<String>,
    pub users: HashSet<String>,
    pub accepted: bool,
    /// Lo que había consumido al empezar; lo que crezca es de esta tarea.
    pub ledger: Option<TaskUsage>,
}

/// Se pidió resumir una conversación antes de darle una tarea.
pub(super) struct Compacting { pub at: u64, pub usage: Option<ContextUsage>, pub started: bool }

/// Lo que se olvida al empezar otra época.
#[derive(Default)]
pub(super) struct Epoch {
    pub attempts: Vec<Attempt>,
    /// El último turno del principal que ya se tuvo en cuenta.
    pub completion: Option<String>,
    /// Los informes que ya se le entregaron.
    pub feedback: Option<String>,
    pub waiting_reports: bool,
    pub compactions: HashMap<String, Compacting>,
    /// Quién recibió ya su función entera, y en qué conversación.
    pub briefings: HashMap<String, Option<String>>,
    /// El consumo que ya conocen las herramientas del principal, y cuándo se publicó.
    pub published: (String, u64),
}

pub(super) struct Inner {
    pub team: AgentTeam,
    /// Lo común a todos los miembros, con los ajustes de ahora.
    pub options: SessionOptions,
    /// En el orden del equipo: el primero es el principal.
    pub seats: Vec<Seat>,
    pub thread: JointThread,
    pub epoch: Epoch,

    pub mounted: bool,
    /// Alguien abrió el chat.
    visible: bool,
    pub snapshot: Option<TeamSnapshot>,
    /// La época que ya está abierta en Trex y la que se está abriendo.
    pub opened: String,
    opening: Option<String>,
    pub starting: bool,
    /// Se prepara el contexto del primer mensaje.
    pub preparing: bool,
    /// Los que ya pueden arrancar: el principal, los que tienen conversación y los que recibieron una tarea.
    pub activated: HashSet<String>,
    /// Sube cuando algo deja sin valor a lo que esté a medias.
    pub generation: u64,
    pub serial: u64,
    /// El mensaje de la persona que se está enviando.
    pub reservation: Option<u64>,
    pub ticking: bool,
    /// Quienes esperan a que acabe la vuelta del reparto en curso.
    pub waiters: Vec<oneshot::Sender<()>>,
    /// Cambios de permisos que el principal aún no sabe.
    pub notes: Vec<String>,
    pub plans: AccountPlans,
    pub said: Option<Said>,

    /// La coordinación en marcha y con qué época, fase y época abierta empezó.
    run: Option<CancellationToken>,
    seen: Option<(String, TeamPhase, String)>,
    /// Hay que repasar las opciones y quién puede arrancar.
    stale: bool,
    /// Algo cambió y todavía no se avisó.
    dirty: bool,
}

impl Inner {
    pub fn seat(&self, member: &str) -> Option<&Seat> { self.seats.iter().find(|seat| seat.id == member) }
    pub fn principal(&self) -> &Seat { &self.seats[0] }
    pub fn binding(&self) -> TeamBinding { TeamBinding { id: self.team.id.clone(), epoch: self.team.epoch.clone() } }

    pub fn is_open(&self) -> bool { self.opened == self.team.epoch }
    /// No se le puede escribir: está en pausa o todavía se prepara.
    pub fn locked(&self) -> bool { self.team.phase.stopped() || self.starting || !self.is_open() }
    pub fn busy(&self) -> bool { self.preparing || self.seats.iter().any(|seat| seat.turns > 0) }
    fn issued(&self) -> bool { self.snapshot.as_ref().is_some_and(|snapshot| snapshot.tasks.iter().any(|task| task.status.is_issued())) }

    /// Por qué no se pueden cambiar ahora los permisos de un miembro.
    pub fn permissions_locked(&self) -> Option<&'static str> {
        if self.starting { return Some("Preparando el equipo…"); }
        let active = self.snapshot.as_ref().is_some_and(|snapshot| snapshot.tasks.iter().any(|task| task.status.is_active()));
        (self.busy() || active).then_some("Espera a que el equipo termine su trabajo para cambiar permisos.")
    }

    pub fn next_serial(&mut self) -> u64 { self.serial += 1; self.serial }

    /// Cambia lo guardado. Con el equipo cerrado ya no cambia nada.
    pub fn change(&mut self, change: impl FnOnce(&mut AgentTeam)) {
        if !self.mounted { return; }
        change(&mut self.team);
        (self.stale, self.dirty) = (true, true);
    }

    /// Guarda la foto del reparto, si es otra: se consulta cada poco y casi siempre es la misma.
    pub fn set_snapshot(&mut self, snapshot: &TeamSnapshot) {
        if self.snapshot.as_ref() != Some(snapshot) { self.snapshot = Some(snapshot.clone()); self.dirty = true; }
    }

    pub fn set_preparing(&mut self, preparing: bool) { if self.preparing != preparing { self.preparing = preparing; self.dirty = true; } }
    fn set_starting(&mut self, starting: bool) { if self.mounted && self.starting != starting { self.starting = starting; self.dirty = true; } }
    fn set_opened(&mut self, epoch: String) { self.opened = epoch; (self.stale, self.dirty) = (true, true); }
    pub fn set_plan(&mut self, profile: String, plan: Option<PlanUsage>) { self.plans.insert(profile, plan); self.dirty = true; }
    pub fn activate(&mut self, member: &str) { if self.activated.insert(member.into()) { self.stale = true; } }
    pub fn release(&mut self) { for waiter in self.waiters.drain(..) { let _ = waiter.send(()); } }

    pub fn say(&mut self, text: impl Into<String>) {
        self.said = Some(Said { id: self.said.as_ref().map_or(0, |said| said.id) + 1, text: text.into() });
        self.dirty = true;
    }

    /// Pone al día lo que se sabe de los miembros que cambiaron.
    fn absorb(&mut self) {
        if !self.mounted { return; }
        let Self { team, seats, thread, stale, dirty, .. } = self;
        for (at, seat) in seats.iter_mut().enumerate() {
            if !seat.states.has_changed().unwrap_or(false) { continue; }
            seat.states.borrow_and_update();
            // Del principal también se ve lo que no está en su estado: lo que falta para usarlo, la lectura de su uso…
            *dirty |= at == 0;
            let Seat { id, session, observed, turns, context, plan, .. } = seat;
            session.inspect(&mut |state| {
                *dirty |= thread.absorb(id, state, &mut team.order);
                *dirty |= std::mem::replace(turns, state.pending_turns) != state.pending_turns;
                if *context != state.usage { context.clone_from(&state.usage); *dirty = true; }
                if *plan != state.plan { plan.clone_from(&state.plan); *dirty = true; }
                if let Some(delta) = observe_usage(observed, state) { add_to_ledger(team.usage.get_or_insert_default(), id, delta); *dirty = true; }
                if remember(team, id, state) { (*stale, *dirty) = (true, true); }
            });
        }
    }

    /// Las tareas del equipo o, mientras no reparte ninguna, la lista del principal.
    fn tasks(&self) -> Vec<ChatTask> {
        let members: Vec<Value> = self.team.members().map(|member| json!({ "id": member.id, "name": member.name })).collect();
        let shared = self.snapshot.as_ref().map(|snapshot| team_tasks(&json!(snapshot), &members)).unwrap_or_default();
        if !shared.is_empty() { return shared; }
        self.principal().session.read(|state| chat_tasks(&state.items, &self.team.master.name))
    }
}

/// Lo que se guarda de la conversación de un miembro. Solo el principal cambia de modelo sobre la marcha. `true` si cambió.
fn remember(team: &mut AgentTeam, id: &str, state: &ChatState) -> bool {
    let master = team.master.id == id;
    let Some(member) = team.member_mut(id) else { return false };
    let mut changed = false;
    let talked = || state.items.iter().any(|item| matches!(item, ChatItem::User(_)));
    if state.session_id.as_ref().is_some_and(|id| !id.is_empty()) && state.session_id != member.conversation_id && talked() {
        member.conversation_id.clone_from(&state.session_id);
        changed = true;
    }
    let agent = &mut member.agent;
    if master && (agent.model != state.model_choice || agent.effort != state.effort_choice || agent.fast != state.fast_choice) {
        agent.model.clone_from(&state.model_choice);
        agent.effort.clone_from(&state.effort_choice);
        agent.fast = state.fast_choice;
        changed = true;
    }
    changed
}

/// El equipo en pausa o con un fallo que esta vez no se abrió: sus conversaciones solo se leen.
fn history_only(team: &AgentTeam, opened: &str) -> bool { team.phase.stopped() && opened != team.epoch }

/// Con qué se abre la conversación de un miembro. `common`: lo que comparten todos. El control del equipo (`controls`) es
/// el que había en los ajustes al abrir el chat, y solo para quien puede actuar.
fn member_options(common: &SessionOptions, controls: [bool; 4], team: &AgentTeam, member: &TeamMember, history: bool) -> SessionOptions {
    let (agent, launch, name) = (&member.agent, &member.agent.launch, format!("{}-{}", team.id, member.id));
    let (master, read_only) = (member.id == team.master.id, !member.can_write || history);
    let mode = if read_only { Some("plan") } else { member.mode.as_deref().or_else(|| default_agent_permission(agent.provider)) };
    let [desktop_enabled, desktop_fast, desktop_assist, a11y_enabled] = controls.map(|enabled| enabled && !history);
    SessionOptions {
        session_id: format!("{name}-{}", team.epoch),
        queue_id: Some(message_queue_id(&name)),
        cwd: common.cwd.clone(),
        worktree_root: common.worktree_root.clone(),
        integrations: common.integrations,
        auto_compact: common.auto_compact,
        desktop_enabled, desktop_fast, desktop_assist, a11y_enabled,
        team: (master && !history).then(|| TeamBinding { id: team.id.clone(), epoch: team.epoch.clone() }),
        chat_label: Some(member.label()),
        command: launch.command.clone(), args: launch.args.clone(), shell: launch.shell.clone(), env: launch.env.clone(),
        conversation_id: member.conversation_id.clone(),
        mode: mode.map(String::from), model: agent.model.clone(), effort: agent.effort.clone(), fast: agent.fast,
        planning_only: read_only,
        planning_instruction: read_only.then(|| if master { TEAM_COORDINATOR_POLICY } else { TEAM_READER_POLICY }.into()),
        ..SessionOptions::default()
    }
}

pub struct TeamSession {
    this: Weak<Self>,
    pub(super) backend: Arc<dyn Backend>,
    pub(super) context: GroupContext,
    provider: Provider,
    /// Estaba en pausa al abrirlo: el contexto que hereda ya se revisó otra vez.
    pub(super) restored: bool,
    /// Lo que avisan las sesiones de los miembros.
    events: UnboundedSender<SessionEvent>,
    changes: watch::Sender<u64>,
    inner: Mutex<Inner>,
}

/// Un tramo con el candado puesto. Al soltarlo se hace lo que toque con lo que haya cambiado.
pub(super) struct Stretch<'a> { owner: &'a TeamSession, inner: MutexGuard<'a, Inner> }

impl Deref for Stretch<'_> { type Target = Inner; fn deref(&self) -> &Inner { &self.inner } }
impl DerefMut for Stretch<'_> { fn deref_mut(&mut self) -> &mut Inner { &mut self.inner } }
impl Drop for Stretch<'_> { fn drop(&mut self) { self.owner.settle(&mut self.inner); } }

impl TeamSession {
    /// Abre un equipo tal como está guardado; `None` si lo guardado no vale o falta alguno de sus asistentes. Uno que estaba
    /// trabajando sigue: tras cerrar Trex hay que pasarlo antes por [`restore_agent_team`](super::restore_agent_team).
    pub fn new(context: GroupContext, team: &Value) -> Option<Arc<Self>> {
        let team = normalize_agent_team(team)?;
        let (events, received) = mpsc::unbounded_channel();
        let seats = open_seats(&context, &context.options, &team, "", &HashSet::new(), &events)?;
        let activated = std::iter::once(&team.master).chain(team.workers.iter().filter(|member| member.conversation_id.is_some())).map(|member| member.id.clone()).collect();
        tokio::spawn(forward(received, context.events.clone()));
        let session = Arc::new_cyclic(|this| Self {
            this: this.clone(), backend: context.launcher.backend(), provider: team.master.agent.provider, restored: team.phase == TeamPhase::Paused, events, changes: watch::Sender::default(),
            inner: Mutex::new(Inner {
                options: context.options.clone(), seats, thread: JointThread::new(team.members().map(|member| member.id.as_str())), epoch: Epoch::default(), team,
                mounted: true, visible: false, snapshot: None, opened: String::new(), opening: None, starting: false, preparing: false, activated, generation: 0, serial: 0,
                reservation: None, ticking: false, waiters: Vec::new(), notes: Vec::new(), plans: AccountPlans::new(), said: None, run: None, seen: None, stale: true, dirty: false,
            }),
            context,
        });
        session.follow_seats(&session.enter());
        Some(session)
    }

    pub(super) fn enter(&self) -> Stretch<'_> {
        let mut inner = lock(&self.inner);
        inner.absorb();
        Stretch { owner: self, inner }
    }

    /// Pide algo al reparto guardado. Empieza ya; la respuesta se espera con el candado suelto. El latido cambia cada vez y
    /// nadie lo lee: sin él, un equipo quieto no cambia.
    pub(super) fn ask(&self, command: &'static str, args: Value) -> BoxFuture<Result<TeamSnapshot, Failure>> {
        let backend = self.backend.clone();
        run_now(async move { call(&*backend, command, args).await.map(|snapshot| TeamSnapshot { heartbeat: 0, ..snapshot }) })
    }

    /// Lo mismo, si ya no importa qué conteste.
    pub(super) fn tell(&self, command: &str, args: Value) { send(&*self.backend, command, args); }

    /// Hace algo cuando llegue una respuesta, si el equipo sigue abierto.
    pub(super) fn then<T: Send + 'static>(&self, answer: BoxFuture<T>, act: impl FnOnce(&Self, &mut Inner, T) + Send + 'static) {
        let team = self.this.clone();
        tokio::spawn(async move {
            let value = answer.await;
            if let Some(team) = team.upgrade() { let mut inner = team.enter(); act(&team, &mut inner, value); }
        });
    }

    pub(super) fn source(&self, inner: &Inner, title: String) -> HandoffSource {
        let agent = &inner.team.master.agent;
        HandoffSource {
            session_id: inner.options.session_id.clone(), provider: agent.provider, profile_id: Some(agent.profile_id.clone()), profile_name: agent.profile_name.clone(), title,
            project_id: self.context.project_id.clone(), project_name: self.context.project_name.clone(), cwd: inner.options.cwd.clone(),
        }
    }

    // --- Lo que hacían los efectos ------------------------------------------------------------------

    fn settle(&self, inner: &mut Inner) {
        if inner.mounted {
            self.refresh_seats(inner);
            let held = inner.team.master.can_write && inner.issued();
            inner.dirty |= inner.thread.hold(held);
            self.react(inner);
        }
        if std::mem::take(&mut inner.dirty) { self.changed(); }
    }

    fn changed(&self) { self.changes.send_modify(|version| *version += 1); }

    /// Da a cada miembro sus opciones de ahora y arranca a los que ya pueden.
    fn refresh_seats(&self, inner: &mut Inner) {
        if !std::mem::take(&mut inner.stale) { return; }
        let Inner { team, options, seats, opened, activated, visible, .. } = inner;
        let history = history_only(team, opened);
        for (seat, member) in seats.iter_mut().zip(team.members()) {
            let now = member_options(options, controls(&self.context.options), team, member, history);
            if seat.options != now {
                seat.session.configure(&mut |options| options.clone_from(&now));
                seat.options = now;
            }
            let wanted = activated.contains(&seat.id) && (*opened == team.epoch || history && *visible && member.conversation_id.is_some());
            if wanted && !std::mem::replace(&mut seat.shown, true) { seat.session.clone().show(); }
        }
    }

    /// Abre el reparto, lo coordina o deja de hacerlo cuando cambian la época o la fase.
    fn react(&self, inner: &mut Inner) {
        let now = (&inner.team.epoch, inner.team.phase, &inner.opened);
        if inner.seen.as_ref().is_some_and(|(epoch, phase, opened)| (epoch, *phase, opened) == now) { return; }
        let before = inner.seen.replace((inner.team.epoch.clone(), inner.team.phase, inner.opened.clone()));
        if let Some(run) = inner.run.take() { run.cancel(); }

        if inner.team.phase.stopped() {
            let saved = self.ask("agent_team_snapshot", json!({ "id": inner.team.id }));
            self.then(saved, |_, inner, saved| if let Ok(saved) = saved { if inner.mounted { inner.set_snapshot(&saved); } });
        } else if !inner.is_open() && inner.opening.as_ref() != Some(&inner.team.epoch) {
            self.open(inner);
        }
        if !inner.is_open() { return; }
        if before.is_none_or(|(epoch, _, opened)| epoch != inner.team.epoch || opened != inner.opened) { self.read_quotas(inner); }
        if inner.team.phase == TeamPhase::Running {
            let run = Run::new(inner.binding());
            inner.run = Some(run.stopped.clone());
            tokio::spawn(Self::keep_alive(self.this.clone(), run.clone()));
            tokio::spawn(Self::schedule(self.this.clone(), run));
        }
    }

    /// Avisa de lo que cambia en las sesiones de esta época, hasta que se cierran.
    fn follow_seats(&self, inner: &Inner) {
        for (at, seat) in inner.seats.iter().enumerate() {
            let (team, mut states) = (self.this.clone(), seat.session.changes());
            tokio::spawn(async move {
                while states.changed().await.is_ok() {
                    match team.upgrade() { Some(team) => drop(team.enter()), None => return }
                }
            });
            // El chat es el del principal: también su cola, sus terminales y sus subagentes.
            if at > 0 { continue; }
            let (terminals, subagents) = (seat.session.terminals(), seat.session.subagents());
            for mut changes in [Some(seat.session.queue().changes()), terminals.map(|terminals| terminals.changes()), subagents.map(|children| children.changes())].into_iter().flatten() {
                let team = self.this.clone();
                tokio::spawn(async move {
                    while changes.changed().await.is_ok() {
                        match team.upgrade() { Some(team) => team.changed(), None => return }
                    }
                });
            }
        }
    }

    // --- Abrir, parar y reanudar --------------------------------------------------------------------

    fn ask_open(&self, team: &AgentTeam, cwd: &str, resume: bool) -> BoxFuture<Result<TeamSnapshot, Failure>> {
        let members: Vec<Value> = team.workers.iter().map(|member| json!({ "id": member.id, "name": member.name, "role": member.role, "canWrite": member.can_write })).collect();
        self.ask("agent_team_open", json!({ "id": team.id, "epoch": team.epoch, "cwd": cwd, "resume": resume, "coordinatorCanWrite": team.master.can_write, "members": members }))
    }

    fn open(&self, inner: &mut Inner) {
        let epoch = inner.team.epoch.clone();
        inner.opening = Some(epoch.clone());
        inner.set_starting(true);
        self.then(self.ask_open(&inner.team, &inner.options.cwd, false), move |_, inner, opened| {
            if inner.mounted && inner.team.epoch == epoch {
                match opened {
                    Ok(snapshot) => { inner.set_snapshot(&snapshot); inner.set_opened(epoch.clone()); }
                    Err(error) => inner.change(|team| (team.phase, team.error) = (TeamPhase::Failed, Some(error.to_string()))),
                }
            }
            if inner.opening.as_ref() == Some(&epoch) { inner.opening = None; inner.set_starting(false); }
        });
    }

    /// Detiene a todos y deja el equipo en pausa. Lo que estuviera a medias no se repite solo.
    pub(super) fn stop(&self, inner: &mut Inner, reason: &str) {
        inner.generation += 1;
        inner.epoch.attempts.clear();
        inner.epoch.waiting_reports = false;
        inner.release();
        inner.reservation = None;
        inner.set_preparing(false);
        let binding = inner.binding();
        inner.change(|team| (team.phase, team.error) = (TeamPhase::Paused, Some(reason.into())));
        for seat in &inner.seats { seat.session.clone().interrupt(); }
        self.then(self.ask("agent_team_pause", json!(binding)), move |_, inner, paused| {
            if !inner.mounted || inner.team.epoch != binding.epoch { return; }
            match paused { Ok(snapshot) => inner.set_snapshot(&snapshot), Err(error) => inner.say(error.to_string()) }
        });
    }

    /// Vuelve a abrir el equipo en otra época. `permission`: antes cambia los permisos de ese miembro.
    pub(super) fn resume(&self, inner: &mut Inner, permission: Option<(String, String)>) {
        if inner.starting { return; }
        inner.generation += 1;
        let token = inner.generation;
        inner.set_starting(true);
        let changed = permission.and_then(|(member, mode)| with_member_permission(&inner.team, &member, &mode));
        let mut next = changed.unwrap_or_else(|| inner.team.clone());
        (next.epoch, next.phase, next.error) = (self.backend.uuid(), TeamPhase::Running, None);
        self.then(self.ask_open(&next, &inner.options.cwd, true), move |session, inner, opened| {
            match opened {
                // Se detuvo o se cerró mientras se abría: esa época ya no la va a coordinar nadie.
                Ok(_) if !inner.mounted || inner.generation != token => session.tell("agent_team_pause", json!({ "id": next.id, "epoch": next.epoch })),
                Ok(snapshot) => session.begin_epoch(inner, next, snapshot),
                Err(error) => inner.change(|team| (team.phase, team.error) = (TeamPhase::Paused, Some(error.to_string()))),
            }
            inner.set_starting(false);
        });
    }

    fn begin_epoch(&self, inner: &mut Inner, team: AgentTeam, snapshot: TeamSnapshot) {
        for seat in &inner.seats { seat.session.clone().interrupt(); }
        for seat in &inner.seats { seat.session.clone().close(); }
        inner.change(|current| *current = team);
        inner.epoch = Epoch::default();
        inner.set_snapshot(&snapshot);
        inner.set_opened(inner.team.epoch.clone());
        // Sus asistentes ya se pudieron abrir una vez.
        let Some(seats) = open_seats(&self.context, &inner.options, &inner.team, &inner.opened, &inner.activated, &self.events) else {
            return self.stop(inner, "No se pudieron volver a abrir las conversaciones del equipo.");
        };
        inner.seats = seats;
        inner.thread = JointThread::new(inner.team.members().map(|member| member.id.as_str()));
        inner.absorb();
        self.follow_seats(inner);
    }

    // --- Lo que pide la persona -----------------------------------------------------------------------

    /// Cambia los permisos de un miembro. En pausa se guardan para cuando se reanude; con el equipo quieto se abre otra época,
    /// para que el reparto y todas las sesiones empiecen con los nuevos.
    pub(super) fn set_member_mode(&self, inner: &mut Inner, id: &str, mode: &str) {
        let Some(updated) = with_member_permission(&inner.team, id, mode) else { return };
        let (Some(member), Some(changed)) = (inner.team.member(id), updated.member(id)) else { return };
        if member.permission() == Some(mode) { return; }
        if let Some(reason) = inner.permissions_locked() { return inner.say(reason); }
        let (own, name) = (format!("{}:", changed.name), changed.name.clone());
        let note = permission_change_note(changed);
        inner.notes.retain(|note| !note.starts_with(&own));
        inner.notes.push(note);
        if inner.team.phase.stopped() {
            inner.change(|team| *team = updated);
            return inner.say(format!("Los permisos de {name} se aplicarán al reanudar el equipo."));
        }
        self.resume(inner, Some((id.into(), mode.into())));
    }

    /// Carga la conversación de un subagente que aún no arrancó, o lo arranca otra vez si se cerró.
    pub(super) fn load(&self, inner: &mut Inner, id: &str) {
        if inner.team.member(id).is_none() { return; }
        inner.activate(id);
        let Some(seat) = inner.seat(id) else { return };
        // Uno que todavía no se enseñó no se cerró: lo arranca `show`.
        if seat.session.read(|state| matches!(state.process, ProcessState::Failed | ProcessState::Exited)) { drop(run_now(seat.session.clone().start())); }
    }

    /// Solo Trex CLI deja operaciones por revisar.
    pub(super) fn recover_member(&self, inner: &Inner, id: &str) {
        let (Some(seat), Some(member)) = (inner.seat(id).filter(|seat| seat.session.provider() == Provider::Trex), inner.team.member(id)) else { return };
        let name = member.name.clone();
        self.then(run_now(seat.session.clone().recover()), move |_, inner, recovered| {
            inner.say(match recovered { Ok(()) => format!("Operaciones revisadas para {name}"), Err(error) => error });
        });
    }

    fn principal(&self) -> Arc<dyn ChatSession> { self.enter().principal().session.clone() }
    fn say(&self, text: &str) { self.enter().say(text); }
}

/// El control del ordenador, tal como estaba en los ajustes al abrir el chat.
fn controls(options: &SessionOptions) -> [bool; 4] { [options.desktop_enabled, options.desktop_fast, options.desktop_assist, options.a11y_enabled] }

/// `ready`: los que arrancan nada más abrirlos.
fn open_seats(context: &GroupContext, common: &SessionOptions, team: &AgentTeam, opened: &str, ready: &HashSet<String>, events: &UnboundedSender<SessionEvent>) -> Option<Vec<Seat>> {
    let history = history_only(team, opened);
    team.members().map(|member| {
        let options = member_options(common, controls(&context.options), team, member, history);
        let session = (context.open_session)(&context.launcher, member.agent.provider, options.clone(), events.clone())?;
        let (mut states, shown) = (session.changes(), ready.contains(&member.id));
        states.mark_changed();
        if shown { session.clone().show(); }
        Some(Seat { id: member.id.clone(), session, states, options, shown, observed: None, turns: 0, context: None, plan: None })
    }).collect()
}

/// El chat está en marcha si lo está alguno. Que uno se cierre no cierra el chat.
async fn forward(mut events: mpsc::UnboundedReceiver<SessionEvent>, chat: UnboundedSender<SessionEvent>) {
    while let Some(event) = events.recv().await { if event == SessionEvent::Running { let _ = chat.send(event); } }
}

impl ChatSession for TeamSession {
    fn provider(&self) -> Provider { self.provider }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(self.enter().thread.state()); }
    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.principal().queue() }
    fn terminals(&self) -> Option<Arc<AgentTerminals>> { self.principal().terminals() }
    fn subagents(&self) -> Option<Arc<NativeSubagents>> { self.principal().subagents() }
    fn auto_compact_at(&self) -> Option<u64> { self.principal().auto_compact_at() }
    fn extras(&self) -> SessionExtras { self.principal().extras() }
    fn group(self: Arc<Self>) -> Option<Arc<dyn GroupSession>> { Some(self) }
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) {
        let mut inner = self.enter();
        change(&mut inner.options);
        inner.stale = true;
    }

    fn show(self: Arc<Self>) {
        let mut inner = self.enter();
        (inner.visible, inner.stale) = (true, true);
    }
    fn start(self: Arc<Self>) -> BoxFuture<()> { self.principal().start() }
    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { run_now(self.send_message(message)) }
    fn send_now(self: Arc<Self>, _message: Outgoing) -> BoxFuture<bool> {
        self.say("Usa la cola para incorporar aclaraciones sin interrumpir una delegación.");
        Box::pin(async { false })
    }
    fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> { self.principal().steer(message) }
    fn reads_inbox(&self) -> bool { self.principal().reads_inbox() }
    fn notify_inbox(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.principal().notify_inbox() }
    fn edit(self: Arc<Self>, _id: String, _message: Outgoing) -> BoxFuture<Result<(), String>> {
        Box::pin(async { Err("El historial del equipo se conserva. Envía una corrección como mensaje nuevo.".into()) })
    }
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { run_now(self.send_message(Outgoing { text: INBOX_WAKE.into(), ..Outgoing::default() })) }
    fn reset(self: Arc<Self>) { self.say("Usa Nuevo ciclo para conservar los historiales y revisar las delegaciones."); }
    fn run_command(self: Arc<Self>, name: &str, args: &str) -> bool {
        let principal = {
            let mut inner = self.enter();
            if !COMMANDS.contains(&name) || inner.busy() {
                inner.say("Ese comando no está disponible durante un flujo delegado. Usa los controles del equipo.");
                return true;
            }
            inner.principal().session.clone()
        };
        principal.run_command(name, args)
    }
    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.principal().refresh_skills() }
    fn notice(&self, tone: Tone, text: &str) { self.principal().notice(tone, text); }
    fn interrupt(self: Arc<Self>) { self.stop(&mut self.enter(), STOPPED); }
    fn refresh_usage(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.principal().refresh_usage() }
    fn run_setup(self: Arc<Self>, action: &str) -> BoxFuture<()> { self.principal().run_setup(action) }
    fn recover(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.principal().recover() }
    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) {
        let mut inner = self.enter();
        let asked = inner.thread.owner(item).and_then(|(member, original)| Some((inner.seat(member)?.session.clone(), original.to_string())))
            .filter(|(session, original)| session.read(|state| {
                state.items.iter().find(|item| item.id() == original).and_then(ChatItem::as_permission).is_some_and(|permission| permission.state == Decision::Pending)
            }));
        match asked { Some((session, original)) => session.answer(&original, allowed, remember, choices), None => inner.say("Esta solicitud ya no está pendiente.") }
    }
    fn set_mode(self: Arc<Self>, _mode: &str) { self.say("Cambia los permisos de cada agente en el panel «Equipo» (Agentes, uso y permisos)."); }
    fn set_model(self: Arc<Self>, model: &str) {
        let mut inner = self.enter();
        if inner.busy() { return inner.say("Espera a que termine el turno antes de cambiar el modelo principal."); }
        inner.principal().session.clone().set_model(model);
    }
    fn set_effort(self: Arc<Self>, effort: &str) {
        let mut inner = self.enter();
        if inner.busy() { return inner.say("Espera a que termine el turno antes de cambiar el esfuerzo principal."); }
        inner.principal().session.clone().set_effort(effort);
    }
    fn set_fast(self: Arc<Self>, fast: bool) { self.principal().set_fast(fast); }

    fn close(self: Arc<Self>) {
        let mut inner = self.enter();
        if !std::mem::replace(&mut inner.mounted, false) { return; }
        inner.generation += 1;
        inner.release();
        if let Some(run) = inner.run.take() { run.cancel(); }
        for seat in &inner.seats { seat.session.clone().interrupt(); }
        self.tell("agent_team_pause", json!(inner.binding()));
        for seat in &inner.seats { seat.session.clone().close(); }
    }
}

impl GroupSession for TeamSession {
    fn members(&self) -> Vec<Member> {
        let inner = self.enter();
        inner.seats.iter().zip(inner.team.members())
            .map(|(seat, member)| Member { id: seat.id.clone(), label: member.label(), peer: message_queue_id(&format!("{}-{}", inner.team.id, seat.id)), session: seat.session.clone() }).collect()
    }
    fn saved(&self) -> Saved { Saved { field: "agentTeam", value: json!(self.enter().team) } }
    fn view(&self) -> Value { json!(self.look(&self.enter())) }
    fn locked(&self) -> Option<String> {
        let inner = self.enter();
        (inner.locked() || inner.preparing).then(|| LOCKED.into())
    }
    fn tasks(&self) -> Option<Vec<ChatTask>> { Some(self.enter().tasks()) }
    fn agent(&self) -> String { self.enter().team.master.agent.profile_name.clone() }
    fn workers(&self) -> Vec<Branch> {
        let inner = self.enter();
        inner.team.workers.iter().filter_map(|member| {
            let status = inner.snapshot.as_ref().and_then(|snapshot| worker_status(snapshot, &member.id));
            let known = status.is_some() || member.conversation_id.is_some();
            // Su tarea sigue en marcha, pero no avanza hasta que la persona conteste.
            let asks = || inner.seats.iter().any(|seat| seat.id == member.id && seat.session.read(|state| pending_permissions(&state.items).next().is_some()));
            let status = status.map(|status| if status == NativeStatus::Running && asks() { NativeStatus::Waiting } else { status });
            known.then(|| Branch { id: member.id.clone(), parent: String::new(), title: member.name.clone(), status: status.unwrap_or(NativeStatus::Unknown), team: true })
        }).collect()
    }
    fn send_reason(&self, _message: &str) -> Option<String> { Some(super::view::SEND_REASON.into()) }
    fn before_send(self: Arc<Self>, _message: Outgoing) -> BoxFuture<BeforeSend> {
        let answer = if self.enter().locked() { BeforeSend::Blocked(NOT_SENT.into()) } else { BeforeSend::Continue };
        Box::pin(async { answer })
    }
    fn request(self: Arc<Self>, action: Value) -> BoxFuture<Result<Value, String>> {
        let answer = self.act(action);
        Box::pin(async { answer.map(|()| Value::Null) })
    }
    /// El nombre del chat no sale en nada de lo que se entrega.
    fn rename(&self, _title: &str) {}
}

/// Cómo le fue a un subagente con su última tarea: la de este ciclo o, si no tuvo, la primera de los anteriores.
fn worker_status(snapshot: &TeamSnapshot, member: &str) -> Option<NativeStatus> {
    let mut tasks = snapshot.tasks.iter().filter(|task| task.member_id == member);
    let task = tasks.clone().rfind(|task| task.epoch == snapshot.epoch).or_else(|| tasks.next())?;
    Some(match task.status {
        TaskStatus::Queued | TaskStatus::Claimed => NativeStatus::Starting,
        TaskStatus::Running => NativeStatus::Running,
        TaskStatus::Completed => NativeStatus::Completed,
        TaskStatus::Failed => NativeStatus::Failed,
        TaskStatus::Cancelled => NativeStatus::Interrupted,
        TaskStatus::Uncertain => NativeStatus::Unknown,
    })
}

/// Las tareas en espera de una época, en su orden.
pub(super) fn waiting_tasks(snapshot: &TeamSnapshot, epoch: &str) -> Vec<TeamTask> {
    snapshot.tasks.iter().filter(|task| task.epoch == epoch && task.status == TaskStatus::Queued).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_shows_how_its_last_task_of_this_cycle_went() {
        let task = |member: &str, epoch: &str, status: &str| json!({ "id": format!("{member}-{epoch}-{status}"), "epoch": epoch, "key": "k", "memberId": member, "instruction": "", "status": status, "report": null, "createdAt": 1, "updatedAt": 1 });
        let tasks = [task("a", "e1", "failed"), task("a", "e2", "completed"), task("a", "e2", "running"), task("b", "e1", "cancelled"), task("b", "e1", "completed")];
        let snapshot: TeamSnapshot = serde_json::from_value(json!({ "id": "t", "epoch": "e2", "phase": "running", "tasks": tasks })).unwrap();
        assert_eq!(["a", "b", "c"].map(|member| worker_status(&snapshot, member)), [Some(NativeStatus::Running), Some(NativeStatus::Interrupted), None]);
    }
}
