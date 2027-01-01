//! La sesión de Codex: `codex app-server` por JSON-RPC. De `src/hooks/useCodexChat.ts`.
//!
//! Al arrancar se presenta, pide el catálogo de modelos y abre un hilo nuevo o reanuda la conversación del
//! chat, con su historial (`startup`). Cada mensaje es un turno; uno enviado mientras Codex trabaja se suma
//! al turno en curso (`delivery`). Lo que dice Codex llega por `lines`.
//!
//! Todo lo que cambia está en [`Inner`], detrás de un candado. Un tramo con el candado puesto es lo que en
//! JavaScript ocurría entre dos `await`: lo que se escribe a Codex sale en ese orden y nadie ve nada a medias.
//! Mientras se espera una respuesta puede arrancar otro proceso (`startup_epoch`), abrirse otro hilo
//! (`thread_generation`) o detenerse lo que se iba a entregar (`delivery_epoch`): quien vuelve de esperar
//! comprueba que lo suyo sigue valiendo y, si no, lo deja con [`Problem::Cancelled`].
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

use super::gateways::{Gateway, GatewayThread};
use super::protocol::{request_line, Choices};
use super::reducer::CodexAction;
use crate::backend::{Backend, BoxFuture, Failure};
use crate::chat::subagents::NativeSubagents;
use crate::chat::terminals::AgentTerminals;
use crate::chat::{allows_all, auto_allowed, BaseAction, ChatState, ProcessState, QuestionChoice, Tone};
use crate::json::{Fields, Json};
use crate::launch::browser::{browser_mode, BrowserMode};
use crate::launch::{lock, Launcher};
use crate::process::{run_now, AgentProcess};
use crate::queue::{ChatQueue, InboxRequests};
use crate::session::{ApplicationIntegrations, ChatSession, Delivery, Outgoing, Provider, SessionEvent, SessionOptions};

/// Por qué no salió algo. Se escribe como el texto que ve la persona.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Problem {
    /// Dejó de hacer falta: se detuvo, se reinició o se cerró.
    Cancelled,
    /// Codex contestó que no. Es la única respuesta que asegura que no hizo nada.
    Rejected(String),
    /// Codex no confirmó los permisos con los que se conectaron las herramientas.
    Permissions(String),
    /// El hilo no recibió esas herramientas.
    Connection(String),
    /// El hilo tiene otros permisos: hay que volver a conectar las herramientas con este modo.
    Reconnect(BrowserMode),
    Failed(String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "Envío cancelado.",
            Self::Reconnect(_) => "Los permisos confirmados de Codex requieren reconectar sus herramientas.",
            Self::Rejected(text) | Self::Permissions(text) | Self::Connection(text) | Self::Failed(text) => text,
        })
    }
}

impl From<Failure> for Problem { fn from(failure: Failure) -> Self { Self::Failed(failure.to_string()) } }
impl From<String> for Problem { fn from(text: String) -> Self { Self::Failed(text) } }
impl From<&str> for Problem { fn from(text: &str) -> Self { Self::Failed(text.into()) } }

/// Un resultado al que pueden esperar varios, como una promesa de JavaScript.
pub(super) struct Later<T>(watch::Receiver<Option<T>>);

impl<T> Clone for Later<T> { fn clone(&self) -> Self { Self(self.0.clone()) } }

impl<T: Clone> Later<T> {
    pub fn pending() -> (watch::Sender<Option<T>>, Self) {
        let (sender, receiver) = watch::channel(None);
        (sender, Self(receiver))
    }

    pub fn done(value: T) -> Self { Self(watch::channel(Some(value)).1) }

    pub fn is(&self, other: &Self) -> bool { self.0.same_channel(&other.0) }

    /// `None` si quien tenía que darlo desapareció.
    pub async fn wait(mut self) -> Option<T> {
        let value = self.0.wait_for(Option::is_some).await;
        value.ok().and_then(|value| value.clone())
    }
}

/// El hilo de Codex, abierto o abriéndose.
pub(super) type Thread = Later<Result<String, Problem>>;

pub(super) async fn opened(thread: Thread) -> Result<String, Problem> { thread.wait().await.unwrap_or(Err(Problem::Cancelled)) }

/// La respuesta de Codex a una petición. Se espera con [`CodexSession::answered`].
pub(super) type Reply = oneshot::Receiver<Answer>;

pub(super) struct Answer {
    result: Result<Value, Problem>,
    /// Se suelta cuando quien preguntó ya tiene el candado.
    _attended: Option<oneshot::Sender<()>>,
}

impl Answer { fn failed(problem: Problem) -> Self { Self { result: Err(problem), _attended: None } } }

struct Pending {
    /// Los números de las peticiones se repiten en cada proceso; este, nunca.
    serial: u64,
    answer: oneshot::Sender<Answer>,
}

/// Un mensaje o comando de la persona que todavía no terminó de enviarse.
pub(super) struct Submission {
    pub id: String,
    /// Ya se escribió a Codex, en el hilo `generation`. Antes se puede retirar sin más.
    pub issued: bool,
    pub generation: u64,
    pub signal: CancellationToken,
}

/// La persona detuvo el turno y Codex aún no confirma que terminó.
#[derive(Default)]
pub(super) struct Stop { pub requested: bool, pub turn: Option<String>, pub messages: HashSet<String> }

/// Turnos terminados que se recuerdan: un aviso atrasado no los reabre.
const COMPLETED_TURNS: usize = 64;

pub(super) struct Inner {
    pub state: ChatState,
    /// Los datos del chat, con sus últimos cambios.
    pub options: SessionOptions,
    /// Modo, modelo, esfuerzo y velocidad elegidos: se aplican al empezar cada turno.
    pub choices: Choices,
    pub mounted: bool,
    /// Ya arrancó al verse por primera vez.
    pub shown: bool,

    next_id: u64,
    serial: u64,
    pending: BTreeMap<u64, Pending>,

    pub startup_epoch: u64,
    /// El arranque en curso.
    pub process_ready: Option<Later<()>>,
    /// El proceso al que ya se le puede hablar.
    pub ready_process: Option<String>,
    /// Los servidores de herramientas de este proceso, con la forma de la configuración de Codex.
    pub tools: Json,
    pub available: Option<ApplicationIntegrations>,
    /// Umbral de resumen automático con el que arrancó.
    pub auto_compact_at: Option<u64>,

    /// Cambia con cada hilo: también al empezar otra conversación en el mismo proceso.
    pub thread_generation: u64,
    pub thread: Option<Thread>,
    /// El hilo del que se atienden los avisos.
    pub active_thread: Option<String>,
    /// El que hay que reanudar si el proceso se reinicia.
    pub resume_thread: Option<String>,
    /// El modelo que confirmó Codex al abrir el hilo.
    pub thread_model: Option<String>,
    /// El historial se enseña una sola vez, no en cada reinicio.
    pub history_loaded: bool,
    /// Se empezó una conversación nueva: la que traía el chat ya no se reanuda.
    pub fresh: bool,
    pub gateway: Option<Gateway>,
    pub gateway_thread: Option<GatewayThread>,

    pub turn_id: Option<String>,
    completed_turns: VecDeque<String>,
    pub stop: Stop,

    pub editing: bool,
    pub delivery_epoch: u64,
    /// Se cierra cuando termina la última entrega: van de una en una y en orden.
    pub tail: Option<oneshot::Receiver<()>>,
    /// Se cierra cuando el último envío ya está en esa fila.
    pub entrance: Option<oneshot::Receiver<()>>,
    pub submissions: Vec<Submission>,
}

impl Inner {
    fn new(options: SessionOptions) -> Self {
        let mode = if options.planning_only { Some("plan") } else { options.mode.as_deref() };
        let state = ChatState::new(mode, options.model.as_deref(), options.effort.as_deref(), options.fast);
        let choices = Choices { mode: state.mode_choice.clone(), model: state.model_choice.clone(), effort: state.effort_choice.clone(), fast: state.fast_choice };
        Self {
            fresh: options.peer_reply, state, options, choices, mounted: true, shown: false, next_id: 1, serial: 0, pending: BTreeMap::new(),
            startup_epoch: 0, process_ready: None, ready_process: None, tools: Json::new(), available: None, auto_compact_at: None,
            thread_generation: 0, thread: None, active_thread: None, resume_thread: None, thread_model: None, history_loaded: false,
            gateway: None, gateway_thread: None, turn_id: None, completed_turns: VecDeque::new(), stop: Stop::default(),
            editing: false, delivery_epoch: 0, tail: None, entrance: None, submissions: Vec::new(),
        }
    }

    pub fn alive(&self) -> bool { matches!(self.state.process, ProcessState::Ready | ProcessState::Starting) }

    pub fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn restart_ids(&mut self) { self.next_id = 1; }

    /// Da una respuesta a quien preguntó y devuelve cuándo la habrá atendido, si la espera alguien.
    pub fn settle(&mut self, id: u64, result: Result<Value, Problem>) -> Option<oneshot::Receiver<()>> {
        let pending = self.pending.remove(&id)?;
        let (attended, waiting) = oneshot::channel();
        pending.answer.send(Answer { result, _attended: Some(attended) }).ok()?;
        Some(waiting)
    }

    /// Nadie contestará ya a lo que se preguntó.
    pub fn reject_pending(&mut self, reason: &str) {
        for pending in std::mem::take(&mut self.pending).into_values() { let _ = pending.answer.send(Answer::failed(reason.into())); }
    }

    /// Retira lo que la persona envió y aún no se había escrito.
    pub fn cancel_deferred(&self) { for entry in self.submissions.iter().filter(|entry| !entry.issued) { entry.signal.cancel(); } }

    pub fn turn_completed(&self, turn: &str) -> bool { self.completed_turns.iter().any(|completed| completed == turn) }

    pub fn complete_turn(&mut self, turn: &str) {
        if self.turn_completed(turn) { return; }
        self.completed_turns.push_back(turn.into());
        if self.completed_turns.len() > COMPLETED_TURNS { self.completed_turns.pop_front(); }
    }

    pub fn open_thread(&self) -> Thread { self.thread.clone().unwrap_or_else(|| Later::done(Err("La conversación no está abierta.".into()))) }
}

pub struct CodexSession {
    pub(super) launcher: Arc<Launcher>,
    pub(super) backend: Arc<dyn Backend>,
    pub(super) session_id: String,
    /// Chat de planificación: solo lee, durante toda su vida.
    pub(super) planning_only: bool,
    pub(super) process: Arc<AgentProcess>,
    pub(super) queue: Arc<ChatQueue>,
    pub(super) subagents: Arc<NativeSubagents>,
    pub(super) inbox_requests: InboxRequests,
    pub(super) events: UnboundedSender<SessionEvent>,
    changes: watch::Sender<u64>,
    inner: Mutex<Inner>,
}

impl CodexSession {
    pub fn new(launcher: Arc<Launcher>, options: SessionOptions, events: UnboundedSender<SessionEvent>) -> Arc<Self> {
        let backend = launcher.backend();
        let session = Arc::new(Self {
            process: AgentProcess::for_provider(backend.clone(), options.session_id.as_str(), Provider::Codex),
            queue: ChatQueue::new(backend.clone(), options.queue_id.as_ref().unwrap_or(&options.session_id).as_str()),
            subagents: NativeSubagents::new(backend.clone()),
            session_id: options.session_id.clone(), planning_only: options.planning_only,
            launcher, backend, inbox_requests: InboxRequests::default(), events, changes: watch::Sender::default(), inner: Mutex::new(Inner::new(options)),
        });
        session.subagents.set_reader(Some(session.subagent_reader()));
        drop(session.queue.load());
        session
    }

    /// Umbral de resumen automático con el que arrancó el proceso en curso; nada si decide Codex.
    pub fn auto_compact_at(&self) -> Option<u64> { self.lock().auto_compact_at }

    pub(super) fn lock(&self) -> MutexGuard<'_, Inner> { lock(&self.inner) }

    /// Un identificador propio, para los mensajes y avisos de este chat.
    pub(super) fn local_id(&self) -> String { format!("trex-{}", self.backend.uuid()) }

    /// Aplica al estado algo que pasó y avisa a quien lo mira. Con el chat cerrado ya no cambia nada.
    pub(super) fn dispatch<'a>(&self, inner: &mut Inner, action: impl Into<CodexAction<'a>>) {
        if !inner.mounted { return; }
        inner.state.apply_codex_timed(action.into(), self.backend.now());
        if self.planning_only { (inner.state.permission_mode, inner.state.mode_choice) = (Some("plan".into()), Some("plan".into())); }
        self.changes.send_modify(|version| *version += 1);
    }

    pub(super) fn notify(&self, inner: &mut Inner, tone: Tone, text: impl Into<String>) {
        self.dispatch(inner, BaseAction::Notice { id: self.local_id(), tone, text: text.into() });
    }

    /// Ese proceso es el que atiende el chat.
    pub(super) fn is_ready(&self, inner: &Inner, process: &str) -> bool { inner.ready_process.as_deref() == Some(process) && self.process.is_current(process) }

    pub(super) fn has_process(&self, inner: &Inner) -> bool { inner.ready_process.as_deref().is_some_and(|process| self.process.is_current(process)) }

    /// El hilo que se abría es el de ahora, y en su proceso.
    pub(super) fn check_thread(&self, inner: &Inner, generation: u64, process: Option<&str>) -> Result<(), Problem> {
        let valid = inner.mounted && inner.thread_generation == generation && process.is_none_or(|process| self.is_ready(inner, process));
        if valid { Ok(()) } else { Err(Problem::Cancelled) }
    }

    /// Pregunta algo a Codex. Con `process`, solo a ese y mientras sea el que atiende el chat; sin él, al
    /// último que se lanzó, aunque todavía esté arrancando.
    pub(super) fn request(self: &Arc<Self>, inner: &mut Inner, method: &str, params: Value, process: Option<&str>) -> Reply {
        if !inner.mounted || process.is_some_and(|process| !self.is_ready(inner, process)) {
            let (answer, reply) = oneshot::channel();
            let _ = answer.send(Answer::failed(Problem::Cancelled));
            return reply;
        }
        let id = inner.take_id();
        self.write_request(inner, id, method, params, process)
    }

    pub(super) fn write_request(self: &Arc<Self>, inner: &mut Inner, id: u64, method: &str, params: Value, process: Option<&str>) -> Reply {
        let (answer, reply) = oneshot::channel();
        inner.serial += 1;
        let serial = inner.serial;
        inner.pending.insert(id, Pending { serial, answer });
        let (session, process, line) = (self.clone(), process.map(str::to_string), request_line(id, method, &params));
        drop(run_now(async move {
            let written = match &process { Some(process) => session.process.write(process, line).await, None => session.process.write_latest(line).await };
            let Err(failure) = written else { return };
            // Si falla en el acto, quien hizo la petición todavía tiene el candado.
            tokio::task::yield_now().await;
            let mut inner = session.lock();
            if inner.pending.get(&id).is_some_and(|pending| pending.serial == serial) { drop(inner.settle(id, Err(failure.into()))); }
        }));
        reply
    }

    /// Espera una respuesta y sigue con el candado ya puesto. La siguiente línea de Codex no se lee hasta entonces, así
    /// que lo que se haga aquí va siempre delante de ella.
    pub(super) async fn answered(&self, reply: Reply) -> (MutexGuard<'_, Inner>, Result<Value, Problem>) {
        let answer = reply.await;
        let inner = self.lock();
        (inner, answer.map_or(Err(Problem::Cancelled), |answer| answer.result))
    }

    /// Contesta a algo que preguntó Codex. Si no se puede, lo cuenta en el chat.
    pub(super) fn write_or_report(self: &Arc<Self>, line: String) {
        let session = self.clone();
        drop(run_now(async move {
            if let Err(failure) = session.process.write_latest(line).await {
                tokio::task::yield_now().await;
                session.notice(Tone::Error, &failure.to_string());
            }
        }));
    }
}

impl ChatSession for CodexSession {
    fn provider(&self) -> Provider { Provider::Codex }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(&self.lock().state) }
    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }
    fn terminals(&self) -> Option<Arc<AgentTerminals>> { Some(self.process.terminals().clone()) }
    fn subagents(&self) -> Option<Arc<NativeSubagents>> { Some(self.subagents.clone()) }
    fn auto_compact_at(&self) -> Option<u64> { self.lock().auto_compact_at }
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) { change(&mut self.lock().options) }

    fn show(self: Arc<Self>) {
        let mut inner = self.lock();
        if std::mem::replace(&mut inner.shown, true) { return; }
        self.begin(&mut inner);
    }

    fn start(self: Arc<Self>) -> BoxFuture<()> {
        let ready = {
            let mut inner = self.lock();
            inner.delivery_epoch += 1;
            inner.cancel_deferred();
            self.begin(&mut inner)
        };
        Box::pin(async move { ready.wait().await; })
    }

    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.send_message(message) }
    fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> { self.steer_turn(message) }
    fn edit(self: Arc<Self>, id: String, message: Outgoing) -> BoxFuture<Result<(), String>> { self.edit_message(id, message) }
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { self.deliver_queue() }
    fn reset(self: Arc<Self>) { self.new_conversation() }
    fn run_command(self: Arc<Self>, name: &str, args: &str) -> bool { self.command(name, args) }
    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.reload_skills() }
    fn interrupt(self: Arc<Self>) { self.stop_turns() }

    fn notice(&self, tone: Tone, text: &str) { self.notify(&mut self.lock(), tone, text) }

    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) {
        self.answer_card(&mut self.lock(), item, allowed, remember, &choices.unwrap_or_default());
    }

    // Codex aplica el modo, el modelo, el esfuerzo y la velocidad a partir del siguiente turno.
    fn set_mode(self: Arc<Self>, mode: &str) {
        if self.planning_only { return; }
        let mut inner = self.lock();
        let reconnect = inner.gateway.as_ref().is_some_and(|gateway| gateway.mode != browser_mode(Some(mode), false));
        if reconnect && (inner.state.pending_turns > 0 || !inner.submissions.is_empty() || inner.turn_id.is_some() || inner.editing) {
            self.notify(&mut inner, Tone::Info, "Detén la respuesta antes de cambiar los permisos de las herramientas conectadas.");
            return;
        }
        inner.choices.mode = Some(mode.into());
        if reconnect {
            // Las herramientas se conectaron con otros permisos: el próximo mensaje arranca otro proceso.
            inner.startup_epoch += 1;
            inner.thread_generation += 1;
            (inner.ready_process, inner.process_ready, inner.thread) = (None, None, None);
        }
        self.dispatch(&mut inner, BaseAction::Mode(mode.into()));
        // El turno en curso sigue con el modo anterior: lo que pida desde ahora se acepta aquí.
        if !allows_all(Some(mode)) { return; }
        for item in auto_allowed(&inner.state.items) { self.answer_card(&mut inner, &item.id, true, false, &[]); }
    }

    fn set_model(self: Arc<Self>, model: &str) {
        let mut inner = self.lock();
        inner.choices.model = Some(model.into());
        self.dispatch(&mut inner, BaseAction::Model(model.into()));
        // Si el modelo nuevo no admite el esfuerzo actual, pasa al suyo por defecto.
        let effort = inner.choices.effort.as_ref().or(inner.state.effort.as_ref()).filter(|effort| !effort.is_empty());
        let info = inner.state.models.iter().find(|info| info.value == model);
        let Some((effort, info)) = effort.zip(info) else { return };
        let default = info.default_effort.clone().filter(|default| !default.is_empty() && !info.efforts.contains(effort));
        if let Some(default) = default { self.choose_effort(&mut inner, default); }
    }

    fn set_effort(self: Arc<Self>, effort: &str) { self.choose_effort(&mut self.lock(), effort.into()) }

    fn set_fast(self: Arc<Self>, fast: bool) {
        let mut inner = self.lock();
        inner.choices.fast = Some(fast);
        self.dispatch(&mut inner, BaseAction::Fast(fast));
    }

    fn close(self: Arc<Self>) {
        let mut inner = self.lock();
        inner.mounted = false;
        inner.startup_epoch += 1;
        inner.thread_generation += 1;
        inner.delivery_epoch += 1;
        (inner.ready_process, inner.process_ready, inner.active_thread) = (None, None, None);
        (inner.gateway, inner.gateway_thread) = (None, None);
        inner.cancel_deferred();
        // Quien esperaba una respuesta termina aquí: si no, retendría la sesión para siempre.
        inner.reject_pending("La sesión se cerró.");
        self.subagents.set_reader(None);
        self.process.close();
    }
}

impl CodexSession {
    fn choose_effort(&self, inner: &mut Inner, effort: String) {
        inner.choices.effort = Some(effort.clone());
        self.dispatch(inner, BaseAction::Effort(effort));
    }

    /// Las skills de Codex. `force` hace que las vuelva a buscar en el disco.
    pub(super) fn skills_params(cwd: &str, force: bool) -> Value { json!({ "cwds": [cwd], "forceReload": force }) }

    pub(super) async fn show_skills(self: Arc<Self>, reply: Reply) -> Result<(), Problem> {
        let (mut inner, skills) = self.answered(reply).await;
        self.dispatch(&mut inner, CodexAction::Skills(skills?.field("data")));
        Ok(())
    }

    fn reload_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> {
        run_now(async move {
            let thread = self.lock().thread.clone();
            if let Some(thread) = thread { opened(thread).await.map_err(|problem| problem.to_string())?; }
            let reply = {
                let mut inner = self.lock();
                let params = Self::skills_params(&inner.options.cwd, true);
                self.request(&mut inner, "skills/list", params, None)
            };
            self.show_skills(reply).await.map_err(|problem| problem.to_string())
        })
    }
}
