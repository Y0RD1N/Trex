//! La sesión de Claude Code: `claude -p` con stream-json. De `src/hooks/useClaudeChat.ts`.
//!
//! Al arrancar (`startup`) se lanza el CLI con las herramientas del chat y se le pide su catálogo. Cada mensaje, y cada
//! interrupción o edición, es una línea JSON (`delivery`); lo que contesta llega por `lines`, y lo que pide permiso para
//! hacer lo decide la persona o el modo del chat (`permissions`).
//!
//! Todo lo que cambia está en [`Inner`], detrás de un candado. Un tramo con el candado puesto ([`Stretch`]) es lo que en
//! JavaScript ocurría entre dos `await`: lo que se escribe a Claude sale en ese orden y nadie ve nada a medias. Cada
//! arranque y cada mensaje lleva su [`CancellationToken`]: cancelarlo termina también lo que estuviera esperando.
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{oneshot, watch, SetOnce};
use tokio_util::sync::CancellationToken;

use super::protocol::control_line;
use super::reducer::ClaudeAction;
use crate::backend::{Backend, BoxFuture, Failure};
use crate::chat::subagents::NativeSubagents;
use crate::chat::terminals::AgentTerminals;
use crate::chat::{allows_all, auto_allowed, BaseAction, ChatItem, ChatState, CommandInfo, QuestionChoice, Tone};
use crate::json::{Fields, Json};
use crate::launch::browser::{browser_mode, BrowserMode};
use crate::launch::integrations::IntegrationContext;
use crate::launch::safety::claude_profile_permission_mode;
use crate::launch::{lock, Launcher};
use crate::process::{run_now, AgentProcess};
use crate::queue::{ChatQueue, InboxRequests};
use crate::session::{ChatSession, Delivery, Outgoing, Provider, SessionEvent, SessionOptions};

/// El uso del plan se pide al servidor de Claude: como mucho una vez por minuto.
const USAGE_INTERVAL_MS: u64 = 60_000;
/// Lo que se espera a que el CLI confirme que abrió la conversación.
const CONFIRMATION_WAIT: Duration = Duration::from_secs(15);
const SKILLS_WAIT: Duration = Duration::from_secs(10);

/// Por qué no salió algo. Se escribe como el texto que ve la persona.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Problem {
    /// Dejó de hacer falta: se detuvo, se reinició o se cerró. Nadie llega a leerlo.
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(match self { Self::Cancelled => "Envío cancelado.", Self::Failed(text) => text }) }
}

impl From<Failure> for Problem { fn from(failure: Failure) -> Self { Self::Failed(failure.to_string()) } }
impl From<String> for Problem { fn from(text: String) -> Self { Self::Failed(text) } }
impl From<&String> for Problem { fn from(text: &String) -> Self { Self::Failed(text.clone()) } }
impl From<&str> for Problem { fn from(text: &str) -> Self { Self::Failed(text.into()) } }

/// Un resultado al que pueden esperar varios, como una promesa de JavaScript: solo cuenta el primero que se le dé.
pub(super) type Promise<T> = Arc<SetOnce<T>>;
/// El proceso al que ya se le puede hablar, o nada si no arrancó.
pub(super) type Ready = Promise<Option<String>>;
/// Lo que contestó Claude a algo que hay que esperar, o por qué no lo hizo.
pub(super) type Confirmation = Promise<Result<(), String>>;

/// Espera algo mientras siga haciendo falta.
pub(super) async fn while_current<T>(token: &CancellationToken, work: impl Future<Output = T>) -> Result<T, Problem> {
    tokio::select! {
        biased;
        () = token.cancelled() => Err(Problem::Cancelled),
        value = work => { still_wanted(token)?; Ok(value) }
    }
}

pub(super) fn still_wanted(token: &CancellationToken) -> Result<(), Problem> { if token.is_cancelled() { Err(Problem::Cancelled) } else { Ok(()) } }

/// Una confirmación que falla sola si Claude no contesta a tiempo.
pub(super) fn expect_confirmation() -> Confirmation {
    let confirmation = Confirmation::default();
    let late = confirmation.clone();
    tokio::spawn(async move {
        if tokio::time::timeout(CONFIRMATION_WAIT, late.wait()).await.is_err() {
            let _ = late.set(Err("Claude no confirmó la inicialización de la conversación.".into()));
        }
    });
    confirmation
}

/// Peticiones propias cuya respuesta hay que atender: datos que guardar o un cambio que deshacer.
pub(super) enum Control {
    Initialize { ready: Option<Confirmation>, mode_revision: u64 },
    Settings,
    Context,
    Usage,
    Skills(Confirmation),
    DesktopStatus(oneshot::Sender<Result<Json, String>>),
    Mode { permission_mode: Option<String>, mode_choice: Option<String>, mode_revision: u64 },
}

/// El sitio de un mensaje en una fila: le toca cuando el anterior ya pasó o se retiró, que es cuando suelta el suyo.
pub(super) struct Place { ahead: Option<oneshot::Receiver<()>>, _behind: oneshot::Sender<()> }

/// El último de una fila.
type Row = Option<oneshot::Receiver<()>>;

impl Place {
    pub fn last_in(row: &mut Row) -> Self {
        let (behind, next) = oneshot::channel();
        Self { ahead: row.replace(next), _behind: behind }
    }

    /// Ya no hay nadie delante.
    pub fn is_first(&mut self) -> bool { self.ahead.as_mut().is_none_or(|ahead| ahead.try_recv() != Err(oneshot::error::TryRecvError::Empty)) }

    pub async fn reached(&mut self) {
        if let Some(ahead) = &mut self.ahead { let _ = ahead.await; }
        self.ahead = None;
    }
}

/// Un mensaje, o una edición, que la persona mandó y todavía no terminó de salir.
pub(super) struct Request {
    pub token: CancellationToken,
    /// Su mensaje en el hilo. Una edición no lo tiene hasta que Claude acepta volver atrás.
    pub id: Option<String>,
    pub edit: Option<Rollback>,
}

/// Mientras se prepara una edición, quien quiera escribir espera a su proceso. Si se cancela, vuelve el que había.
pub(super) struct Rollback {
    pub ready: Ready,
    pub previous: Option<Ready>,
    /// Ya se pidió el proceso nuevo: el anterior no se recupera.
    pub replacing: bool,
}

/// La persona detuvo mensajes ya escritos y Claude aún no confirma que los dejó.
#[derive(Default)]
pub(super) struct Cancellation { ids: HashSet<String>, pub released: Promise<()> }

impl Cancellation { pub fn add(&mut self, id: &str) { self.ids.insert(id.into()); } }

/// Lo que se le dijo al proceso en marcha: sus herramientas y si las instrucciones de Trex fueron al lanzarlo.
#[derive(Clone, Default)]
pub(super) struct Guidance { pub integrations: IntegrationContext, pub appended: bool }

pub(super) struct Inner {
    pub state: ChatState,
    /// Los datos del chat, con sus últimos cambios.
    pub options: SessionOptions,
    pub mounted: bool,
    /// Ya arrancó al verse por primera vez.
    shown: bool,
    /// Tras empezar una conversación nueva, la que traía el chat ya no se reanuda…
    pub fresh: bool,
    /// …ni la que elija su perfil.
    pub conversation_override: bool,
    pub editing: bool,

    /// El modo con el que deben abrirse las herramientas conectadas, aunque nadie lo eligiera en el chat.
    pub mode_intent: Option<String>,
    /// Escritorio, accesibilidad y aplicaciones reciben su modo al arrancar y no lo cambian: aquí está cuál.
    pub bound_mode: Option<BrowserMode>,
    /// El proceso arrancó con el servidor de aplicaciones.
    pub apps_bound: bool,
    /// Se está preparando el control de escritorio, con el modo de `mode_intent`.
    pub connecting: bool,
    /// Sube con cada cambio de modo: una respuesta a una pregunta anterior ya no vale.
    pub mode_revision: u64,

    /// Cancela el arranque en curso, o lo que dependa del proceso en marcha.
    pub startup: Option<CancellationToken>,
    pub process_ready: Option<Ready>,
    /// El proceso al que ya se le puede hablar.
    pub ready_process: Option<String>,
    /// El ajuste de la memoria con el que arrancó.
    pub memory_revision: Option<u64>,
    pub guidance: Guidance,
    pub auto_compact_at: Option<u64>,
    /// Un chat de planificación no manda nada hasta que Claude confirma el modo plan.
    pub planner_ready: Option<Confirmation>,
    pub planner_mode: Option<String>,

    pub controls: HashMap<String, Control>,
    pub skills_request: Option<Confirmation>,
    /// Los comandos que dijo tener, en orden: si cambian, pueden haber cambiado las skills.
    pub known_commands: Option<Vec<CommandInfo>>,
    usage_at: Option<u64>,

    pub requests: Vec<Request>,
    /// Mensajes ya escritos a Claude cuya respuesta no terminó.
    pub issued: Vec<String>,
    pub cancellation: Option<Cancellation>,
    /// Los mensajes se enseñan y se escriben en el orden en que se mandaron.
    pub announcing: Row,
    pub writing: Row,
    /// La lista de mensajes pendientes se rehízo: hay que repasar `issued` y `cancellation`.
    pending_changed: bool,
}

impl Inner {
    fn new(options: SessionOptions) -> Self {
        let integrations = options.integrations.unwrap_or_default();
        let connects = options.desktop_enabled || options.a11y_enabled || integrations.github || integrations.blender || integrations.hyperframes;
        let profile = || claude_profile_permission_mode(options.args.as_deref(), escapes_as_windows(&options.shell)).ok().flatten();
        let mode_intent = options.mode.clone().or_else(|| if connects { profile() } else { None }).filter(|mode| !mode.is_empty());
        let mode = if options.planning_only { Some("plan") } else { options.mode.as_deref() };
        Self {
            state: ChatState::new(mode, options.model.as_deref(), options.effort.as_deref(), options.fast),
            mounted: true, shown: false, fresh: false, conversation_override: options.peer_reply, editing: false, options,
            mode_intent, bound_mode: None, apps_bound: false, connecting: false, mode_revision: 0,
            startup: None, process_ready: None, ready_process: None, memory_revision: None, guidance: Guidance::default(), auto_compact_at: None,
            planner_ready: None, planner_mode: None, controls: HashMap::new(), skills_request: None, known_commands: None, usage_at: None,
            requests: Vec::new(), issued: Vec::new(), cancellation: None, announcing: None, writing: None, pending_changed: false,
        }
    }

    /// Los permisos del proceso se fijaron al arrancar: si cambian, hay que abrir otro.
    pub fn mode_bound(&self) -> bool { self.options.desktop_enabled || self.options.a11y_enabled || self.apps_bound }

    /// Hay algo de la persona que Claude aún no terminó.
    pub fn busy(&self) -> bool { self.state.pending_turns > 0 || !self.requests.is_empty() || !self.issued.is_empty() }

    pub fn cancel_startup(&self) { if let Some(startup) = &self.startup { startup.cancel(); } }

    /// Nadie contestará ya a lo que se preguntó.
    pub fn reject_controls(&mut self, initialize: &str, skills: &str) {
        for control in std::mem::take(&mut self.controls).into_values() {
            let (promise, reason) = match control { Control::Initialize { ready: Some(ready), .. } => (ready, initialize), Control::Skills(request) => (request, skills), _ => continue };
            let _ = promise.set(Err(reason.into()));
        }
        self.skills_request = None;
    }

    pub fn finish_skills(&mut self, request: &Confirmation, result: Result<(), String>) {
        let _ = request.set(result);
        if self.skills_request.as_ref().is_some_and(|current| Arc::ptr_eq(current, request)) { self.skills_request = None; }
    }

    /// Deshace lo que hizo una edición que no llegó a salir.
    pub fn roll_back(&mut self, edit: Rollback) {
        if self.process_ready.as_ref().is_some_and(|current| Arc::ptr_eq(current, &edit.ready)) { self.process_ready = if edit.replacing { None } else { edit.previous }; }
        let _ = edit.ready.set(None);
    }

    pub fn take_request(&mut self, token: &CancellationToken) -> Option<Request> {
        let index = self.requests.iter().position(|request| request.token == *token)?;
        Some(self.requests.remove(index))
    }

    /// Olvida lo que Claude ya terminó y, si no queda nada detenido, deja pasar a los mensajes que esperaban.
    fn review_pending(&mut self) {
        if !std::mem::take(&mut self.pending_changed) { return; }
        let pending = &self.state.pending_message_ids;
        self.issued.retain(|id| pending.contains(id));
        let Some(cancellation) = &mut self.cancellation else { return };
        cancellation.ids.retain(|id| pending.contains(id));
        if !cancellation.ids.is_empty() { return; }
        let _ = cancellation.released.set(());
        self.cancellation = None;
    }
}

/// Un tramo con el candado puesto. Al terminar se repasa lo que dependa de los mensajes pendientes, como hacía la ventana
/// después de cada cambio.
pub(super) struct Stretch<'a>(MutexGuard<'a, Inner>);

impl Deref for Stretch<'_> {
    type Target = Inner;
    fn deref(&self) -> &Inner { &self.0 }
}
impl DerefMut for Stretch<'_> { fn deref_mut(&mut self) -> &mut Inner { &mut self.0 } }
impl Drop for Stretch<'_> { fn drop(&mut self) { self.0.review_pending(); } }

/// Esa acción vuelve a hacer la lista de mensajes pendientes.
fn rebuilds_pending(action: &ClaudeAction) -> bool {
    match action {
        ClaudeAction::Base(action) => matches!(action, BaseAction::Send { .. } | BaseAction::CancelSend { .. } | BaseAction::Rewind { .. } | BaseAction::Reset
            | BaseAction::SpawnFailed { .. } | BaseAction::Exit(_)),
        ClaudeAction::Line { event, .. } => event.text("type") == "result",
        ClaudeAction::SendFailed { .. } => true,
        _ => false,
    }
}

/// Los argumentos del perfil se leen como en Windows, donde `\` no es un escape.
pub(super) fn escapes_as_windows(shell: &str) -> bool { cfg!(windows) && shell != "wsl" }

pub struct ClaudeSession {
    pub(super) launcher: Arc<Launcher>,
    pub(super) backend: Arc<dyn Backend>,
    pub(super) session_id: String,
    /// Chat de planificación: solo lee, durante toda su vida.
    pub(super) planning_only: bool,
    pub(super) process: Arc<AgentProcess>,
    pub(super) queue: Arc<ChatQueue>,
    pub(super) subagents: Arc<NativeSubagents>,
    pub(super) inbox: InboxRequests,
    pub(super) events: UnboundedSender<SessionEvent>,
    changes: watch::Sender<u64>,
    inner: Mutex<Inner>,
}

impl ClaudeSession {
    pub fn new(launcher: Arc<Launcher>, options: SessionOptions, events: UnboundedSender<SessionEvent>) -> Arc<Self> {
        let backend = launcher.backend();
        let session = Arc::new(Self {
            process: AgentProcess::for_provider(backend.clone(), options.session_id.as_str(), Provider::Claude),
            queue: ChatQueue::new(backend.clone(), options.queue_id.as_ref().unwrap_or(&options.session_id).as_str()),
            subagents: NativeSubagents::new(backend.clone()),
            session_id: options.session_id.clone(), planning_only: options.planning_only,
            launcher, backend, inbox: InboxRequests::default(), events, changes: watch::Sender::default(), inner: Mutex::new(Inner::new(options)),
        });
        session.subagents.set_reader(Some(session.subagent_reader()));
        drop(session.queue.load());
        session
    }

    /// Umbral de resumen automático con el que arrancó el proceso en curso; nada si decide Claude Code.
    pub fn auto_compact_at(&self) -> Option<u64> { self.lock().auto_compact_at }

    pub(super) fn lock(&self) -> Stretch<'_> { Stretch(lock(&self.inner)) }

    /// Un identificador propio, para las peticiones y los avisos de este chat.
    pub(super) fn local_id(&self) -> String { format!("trex-{}", self.backend.uuid()) }

    /// Aplica al estado algo que pasó y avisa a quien lo mira. Con el chat cerrado ya no cambia nada.
    pub(super) fn dispatch<'a>(&self, inner: &mut Inner, action: impl Into<ClaudeAction<'a>>) {
        if !inner.mounted { return; }
        let action = action.into();
        inner.pending_changed |= rebuilds_pending(&action);
        inner.state.apply_claude_timed(action, self.backend.now());
        if self.planning_only { (inner.state.permission_mode, inner.state.mode_choice) = (Some("plan".into()), Some("plan".into())); }
        self.changes.send_modify(|version| *version += 1);
    }

    pub(super) fn notify(&self, inner: &mut Inner, tone: Tone, text: impl Into<String>) {
        self.dispatch(inner, BaseAction::Notice { id: self.local_id(), tone, text: text.into() });
    }

    // --- Escribir a Claude ------------------------------------------------------------

    /// Escribe a ese proceso. Sale en este momento, aunque nadie espere el resultado.
    pub(super) fn write(&self, process: &str, line: String) -> BoxFuture<Result<(), Failure>> {
        let (agent, process) = (self.process.clone(), process.to_string());
        run_now(async move { agent.write(&process, line).await })
    }

    /// Escribe al último proceso que se lanzó, aunque todavía esté arrancando.
    pub(super) fn write_latest(&self, line: String) -> BoxFuture<Result<(), Failure>> {
        let agent = self.process.clone();
        // Tokio puede cortar una tarea que lleva mucho seguido: aquí dejaría salir antes a la línea siguiente.
        run_now(tokio::task::unconstrained(async move { agent.write_latest(line).await }))
    }

    /// Si no se pudo escribir, lo cuenta en el chat, salvo que el proceso ya fuera otro.
    pub(super) fn report(self: &Arc<Self>, inner: &Inner, written: BoxFuture<Result<(), Failure>>) {
        let (session, startup) = (self.clone(), inner.startup.clone());
        tokio::spawn(async move {
            let Err(failure) = written.await else { return };
            let mut inner = session.lock();
            if inner.startup == startup && startup.is_none_or(|startup| !startup.is_cancelled()) { session.notify(&mut inner, Tone::Error, failure.to_string()); }
        });
    }

    pub(super) fn write_or_report(self: &Arc<Self>, inner: &Inner, line: String) { self.report(inner, self.write_latest(line)); }

    /// Petición de control al CLI; `pending` marca las que traen una respuesta que atender.
    pub(super) fn control(self: &Arc<Self>, inner: &mut Inner, request: Value, pending: Option<Control>) {
        let id = self.local_id();
        if let Some(pending) = pending { inner.controls.insert(id.clone(), pending); }
        self.write_or_report(inner, control_line(&id, &request));
    }

    pub(super) fn apply_settings(self: &Arc<Self>, inner: &mut Inner, settings: Value) {
        self.control(inner, json!({ "subtype": "apply_flag_settings", "settings": settings }), None);
    }

    pub(super) fn refresh_settings(self: &Arc<Self>, inner: &mut Inner) { self.control(inner, json!({ "subtype": "get_settings" }), Some(Control::Settings)); }

    /// Lo mismo que mide `/context`; el CLI lo calcula al momento, sin llamar al modelo.
    pub(super) fn refresh_context(self: &Arc<Self>, inner: &mut Inner) { self.control(inner, json!({ "subtype": "get_context_usage" }), Some(Control::Context)); }

    /// Lo mismo que `/usage`: sesión de 5 horas, semana y uso extra de la cuenta.
    pub(super) fn refresh_usage(self: &Arc<Self>, inner: &mut Inner, force: bool) {
        let now = self.backend.now();
        if !force && inner.usage_at.is_some_and(|at| now.saturating_sub(at) < USAGE_INTERVAL_MS) { return; }
        inner.usage_at = Some(now);
        self.control(inner, json!({ "subtype": "get_usage" }), Some(Control::Usage));
    }

    /// Vuelve a buscar las skills. Quien lo pida mientras ya se están buscando espera a esa misma respuesta.
    pub(super) fn reload_skills(self: &Arc<Self>, inner: &mut Inner) -> Confirmation {
        if let Some(request) = &inner.skills_request { return request.clone(); }
        let (id, request) = (self.local_id(), Confirmation::default());
        inner.controls.insert(id.clone(), Control::Skills(request.clone()));
        inner.skills_request = Some(request.clone());
        let written = self.write_latest(control_line(&id, &json!({ "subtype": "reload_skills" })));
        let (session, request_) = (self.clone(), request.clone());
        tokio::spawn(async move {
            let failed = async { if let Err(failure) = written.await { failure.to_string() } else { std::future::pending().await } };
            let reason = tokio::select! {
                _ = request_.wait() => return,
                reason = failed => reason,
                () = tokio::time::sleep(SKILLS_WAIT) => "Claude no respondió al cargar las skills.".into(),
            };
            let mut inner = session.lock();
            inner.controls.remove(&id);
            inner.finish_skills(&request_, Err(reason));
        });
        request
    }
}

impl ChatSession for ClaudeSession {
    fn provider(&self) -> Provider { Provider::Claude }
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
        self.begin(&mut inner, false, None);
        self.load_history(&inner);
    }

    fn start(self: Arc<Self>) -> BoxFuture<()> {
        let ready = self.begin(&mut self.lock(), false, None);
        Box::pin(async move { ready.wait().await; })
    }

    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.send_message(message) }
    fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> { self.steer_turn(message) }
    fn edit(self: Arc<Self>, id: String, message: Outgoing) -> BoxFuture<Result<(), String>> { self.edit_message(id, message) }
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { self.deliver_queue() }
    fn interrupt(self: Arc<Self>) { self.stop_turns() }

    /// El CLI no cambia de conversación en mitad del proceso: se lanza otro sin reanudar nada.
    fn reset(self: Arc<Self>) {
        let mut inner = self.lock();
        (inner.fresh, inner.conversation_override) = (true, true);
        self.subagents.reset();
        self.dispatch(&mut inner, BaseAction::Reset);
        self.begin(&mut inner, true, None);
    }

    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> {
        let request = self.reload_skills(&mut self.lock());
        Box::pin(async move { request.wait().await.clone() })
    }

    fn notice(&self, tone: Tone, text: &str) { self.notify(&mut self.lock(), tone, text) }

    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) {
        let mut inner = self.lock();
        let card = inner.state.items.iter().filter_map(ChatItem::as_permission).find(|card| card.id == item).cloned();
        if let Some(card) = card { self.answer_card(&mut inner, &card, allowed, remember, &choices.unwrap_or_default()); }
    }

    fn set_mode(self: Arc<Self>, mode: &str) {
        if self.planning_only { return; }
        let mut inner = self.lock();
        let bound = inner.bound_mode.or_else(|| inner.connecting.then(|| browser_mode(inner.mode_intent.as_deref().or(inner.state.mode_choice.as_deref()), false)));
        let reconnect = bound.is_some_and(|bound| bound != browser_mode(Some(mode), false));
        if reconnect && inner.busy() {
            self.notify(&mut inner, Tone::Info, "Detén la respuesta antes de cambiar los permisos de las herramientas conectadas.");
            return;
        }
        inner.mode_revision += 1;
        inner.mode_intent = Some(mode.into());
        let (permission_mode, mode_choice) = (inner.state.permission_mode.clone(), inner.state.mode_choice.clone());
        self.dispatch(&mut inner, BaseAction::Mode(mode.into()));
        if reconnect {
            // Las herramientas se conectaron con otros permisos: el próximo mensaje arranca otro proceso.
            inner.cancel_startup();
            (inner.process_ready, inner.ready_process) = (None, None);
            return;
        }
        let undo = Control::Mode { permission_mode, mode_choice, mode_revision: inner.mode_revision };
        self.control(&mut inner, json!({ "subtype": "set_permission_mode", "mode": mode }), Some(undo));
        // Lo que estaba esperando permiso se acepta al pasar a «Permitir todo».
        if !allows_all(Some(mode)) { return; }
        for card in auto_allowed(&inner.state.items) { self.answer_card(&mut inner, &card, true, false, &[]); }
    }

    // Cambiar de modelo puede cambiar también el esfuerzo: después se leen los valores reales.
    fn set_model(self: Arc<Self>, model: &str) {
        let mut inner = self.lock();
        self.dispatch(&mut inner, BaseAction::Model(model.into()));
        self.control(&mut inner, json!({ "subtype": "set_model", "model": model }), None);
        self.refresh_settings(&mut inner);
    }

    fn set_effort(self: Arc<Self>, effort: &str) {
        let mut inner = self.lock();
        self.dispatch(&mut inner, BaseAction::Effort(effort.into()));
        self.apply_settings(&mut inner, json!({ "effortLevel": effort }));
        self.refresh_settings(&mut inner);
    }

    // En modo SDK, Claude Code solo usa la velocidad rápida si se pide en los ajustes de la sesión. Si la cuenta no la
    // tiene, lo dice el resultado de la siguiente respuesta.
    fn set_fast(self: Arc<Self>, fast: bool) {
        let mut inner = self.lock();
        self.dispatch(&mut inner, BaseAction::Fast(fast));
        self.apply_settings(&mut inner, json!({ "fastMode": fast }));
    }

    fn close(self: Arc<Self>) {
        let mut inner = self.lock();
        inner.mounted = false;
        self.cancel_requests(&mut inner, None);
        self.invalidate_issued(&mut inner);
        inner.cancel_startup();
        inner.ready_process = None;
        self.subagents.set_reader(None);
        self.process.close();
    }
}
