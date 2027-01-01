//! La sesión de Antigravity: su servidor ACP. De `src/hooks/useAntigravityChat.ts`.
//!
//! Al arrancar abre la conexión, reúne las herramientas y crea o recupera la conversación (`startup`). Cada mensaje es un
//! `session/prompt` que contesta cuando termina el turno (`delivery`); lo que va contando y los permisos llegan por `lines`.
//!
//! Todo lo que cambia está en [`Inner`], detrás de un candado. Un tramo con el candado puesto es lo que en JavaScript ocurría
//! entre dos `await`. `generation` cambia al reconectar, al cancelar un arranque y cuando el proceso termina: quien vuelve de
//! esperar comprueba que sigue siendo la suya.
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::connection::{Answer, Connection, Problem, Reply};
use super::protocol::{acp_configs, effort_config, model_config, AcpConfig};
use super::reducer::AntigravityAction;
use super::usage::UsageReader;
use crate::backend::{Backend, BoxFuture};
use crate::chat::subagents::NativeSubagents;
use crate::chat::{BaseAction, ChatCompletion, ChatState, ProcessState, QuestionChoice, Tone};
use crate::json::{Fields, Json};
use crate::launch::integrations::ConnectedTools;
use crate::launch::{lock, Launcher};
use crate::queue::{message_queue_id, ChatQueue, INBOX_WAKE};
use crate::session::{ChatSession, Delivery, ModeChoice, Outgoing, Provider, SessionEvent, SessionExtras, SessionOptions, Setup, UsageReading};

/// Un resultado al que pueden esperar varios, como una promesa de JavaScript.
pub(super) struct Later<T>(watch::Receiver<Option<T>>);

impl<T> Clone for Later<T> { fn clone(&self) -> Self { Self(self.0.clone()) } }

impl<T: Clone> Later<T> {
    pub fn pending() -> (watch::Sender<Option<T>>, Self) {
        let (sender, receiver) = watch::channel(None);
        (sender, Self(receiver))
    }

    pub fn is(&self, other: &Self) -> bool { self.0.same_channel(&other.0) }

    /// `None` si quien tenía que darlo desapareció.
    pub async fn wait(mut self) -> Option<T> {
        let value = self.0.wait_for(Option::is_some).await;
        value.ok().and_then(|value| value.clone())
    }
}

/// Una petición de permiso del servidor que espera a la persona. Sin `turn` es de un subagente: sobrevive al turno principal.
pub(super) struct Approval { pub card: String, pub id: Value, pub params: Json, pub turn: Option<String> }

/// El turno en curso. `stopped` se cancela cuando la persona lo detiene y `done`, cuando termina.
#[derive(Clone)]
pub(super) struct Active { pub id: String, pub stopped: CancellationToken, pub done: CancellationToken }

/// Lo que falta para poder usarlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Missing { Nothing, Runtime, Login }

const INSTALL: &str = "Instalar componente oficial";

/// El modelo, el esfuerzo y el modo elegidos: se aplican al abrir cada conversación.
pub(super) struct Choices { pub model: Option<String>, pub effort: Option<String>, pub mode: Option<String> }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice { Model, Effort }

/// Una elección que se pidió al servidor y falta que confirme.
pub(super) struct Asked { choice: Choice, value: String, config: String, session: String, generation: u64, connection: Arc<Connection>, reply: Reply }

/// Cuando algo de esto cambia puede tocar leer el uso de la cuenta.
#[derive(Debug, Clone, PartialEq)]
struct Watched { process: ProcessState, session: Option<String>, completion: Option<ChatCompletion>, usage_command: bool }

impl Watched {
    fn of(state: &ChatState) -> Self {
        Self {
            process: state.process, session: state.session_id.clone(), completion: state.last_completion.clone(),
            usage_command: state.commands.iter().any(|command| command.name == "usage"),
        }
    }
}

pub(super) struct Inner {
    pub state: ChatState,
    /// Los datos del chat, con sus últimos cambios.
    pub options: SessionOptions,
    pub mounted: bool,
    /// Ya arrancó al verse por primera vez.
    shown: bool,
    pub generation: u64,
    /// La última conexión que se pidió, aunque todavía se esté abriendo.
    pub opening: Option<Arc<Connection>>,
    /// La que ya sirve para hablar.
    pub connection: Option<Arc<Connection>>,
    /// El arranque en curso o el que ya terminó bien.
    pub startup: Option<Later<Result<(), Problem>>>,
    /// La conversación que hay que recuperar al reconectar.
    pub conversation: Option<String>,
    /// La conversación abierta.
    pub session: Option<String>,
    /// Lo que llega es el historial.
    pub replay: bool,
    pub active: Option<Active>,
    /// Hay un mensaje de camino, aunque su turno aún no haya empezado.
    pub sending: bool,
    pub configs: Vec<AcpConfig>,
    pub modes: Vec<ModeChoice>,
    pub approvals: Vec<Approval>,
    /// Lo que se contó de la conversación antes de saber su id.
    pub early: Vec<(String, Json)>,
    pub reader: UsageReader,
    /// La lectura del uso en curso.
    pub usage_request: Option<Later<()>>,
    pub usage: UsageReading,
    pub tier: Option<String>,
    pub missing: Missing,
    pub setup_busy: bool,
    pub choices: Choices,
    /// Lo que esta conversación tiene conectado.
    pub tools: ConnectedTools,
    /// La conversación y el texto del último contexto enviado: se queda en su historial y solo se repite si cambia algo.
    pub context_sent: Option<(String, String)>,
    /// Los mensajes de la persona que repite un historial: si ya llevan este contexto, no hace falta enviarlo otra vez.
    pub replayed_text: String,
    watched: Watched,
    /// El estado cambió desde que se miró lo de `watched`.
    touched: bool,
}

impl Inner {
    fn new(options: SessionOptions) -> Self {
        let state = ChatState::new(options.mode.as_deref(), options.model.as_deref(), options.effort.as_deref(), None);
        Self {
            watched: Watched::of(&state), state, mounted: true, shown: false, generation: 0, opening: None, connection: None, startup: None,
            conversation: options.conversation_id.clone(), session: None, replay: false, active: None, sending: false, configs: Vec::new(), modes: Vec::new(),
            approvals: Vec::new(), early: Vec::new(), reader: UsageReader::default(), usage_request: None, usage: UsageReading::default(), tier: None,
            missing: Missing::Nothing, setup_busy: false,
            choices: Choices { model: options.model.clone(), effort: options.effort.clone(), mode: options.mode.clone() },
            tools: ConnectedTools::default(), context_sent: None, replayed_text: String::new(), touched: false, options,
        }
    }

    pub fn is_current(&self, generation: u64) -> bool { self.mounted && self.generation == generation }

    /// La conexión y la conversación, si las dos sirven.
    pub fn open_session(&self) -> Option<(Arc<Connection>, String)> { self.connection.clone().zip(self.session.clone()) }

    /// Olvida la conexión: lo próximo que haga falta abre otra.
    pub fn disconnect(&mut self) {
        self.generation += 1;
        (self.connection, self.startup, self.session) = (None, None, None);
    }

    /// Contesta «cancelado» a las peticiones que esperan; las de los subagentes, solo si se pide.
    pub fn cancel_approvals(&mut self, children: bool) {
        let (kept, old): (Vec<_>, Vec<_>) = std::mem::take(&mut self.approvals).into_iter().partition(|approval| !children && approval.turn.is_none());
        self.approvals = kept;
        let Some(connection) = &self.connection else { return };
        for approval in old { drop(connection.reply(&approval.id, cancelled())); }
    }

    /// Las peticiones de los subagentes, que siguen esperando al terminar un turno.
    pub fn child_approvals(&self) -> Vec<String> { self.approvals.iter().filter(|approval| approval.turn.is_none()).map(|approval| approval.card.clone()).collect() }

    fn setup_actions(&self) -> Vec<(String, String)> {
        match self.missing {
            Missing::Nothing => Vec::new(),
            Missing::Runtime => vec![(INSTALL.into(), String::new())],
            Missing::Login => login_methods(self.connection.as_deref()),
        }
    }
}

/// Las cuentas con las que se puede iniciar sesión: el texto del botón y el id del método.
fn login_methods(connection: Option<&Connection>) -> Vec<(String, String)> {
    connection.map_or(&[][..], Connection::auth_methods).iter().filter_map(|method| match method.text("id") {
        id @ "oauth-business" => Some(("Conectar Gemini Enterprise".into(), id.into())),
        id @ "oauth-personal" => Some(("Iniciar sesión con Google".into(), id.into())),
        _ => None,
    }).collect()
}

pub(super) fn cancelled() -> Value { json!({ "outcome": { "outcome": "cancelled" } }) }

pub struct AntigravitySession {
    pub(super) launcher: Arc<Launcher>,
    pub(super) backend: Arc<dyn Backend>,
    pub(super) queue: Arc<ChatQueue>,
    pub(super) subagents: Arc<NativeSubagents>,
    pub(super) events: UnboundedSender<SessionEvent>,
    changes: watch::Sender<u64>,
    inner: Mutex<Inner>,
}

/// El candado de la sesión. Al soltarlo, si el estado cambió, se decide si toca leer el uso: en la ventana era un efecto, que
/// también corría al terminar cada tramo.
pub(super) struct Locked<'a> { session: &'a Arc<AntigravitySession>, inner: MutexGuard<'a, Inner> }

impl Deref for Locked<'_> { type Target = Inner; fn deref(&self) -> &Inner { &self.inner } }
impl DerefMut for Locked<'_> { fn deref_mut(&mut self) -> &mut Inner { &mut self.inner } }
impl Drop for Locked<'_> { fn drop(&mut self) { self.session.watch_usage(&mut self.inner); } }

impl AntigravitySession {
    pub fn new(launcher: Arc<Launcher>, options: SessionOptions, events: UnboundedSender<SessionEvent>) -> Arc<Self> {
        let backend = launcher.backend();
        let session = Arc::new(Self {
            queue: ChatQueue::new(backend.clone(), message_queue_id(options.queue_id.as_ref().unwrap_or(&options.session_id))),
            subagents: NativeSubagents::new(backend.clone()), launcher, backend, events, changes: watch::Sender::default(), inner: Mutex::new(Inner::new(options)),
        });
        drop(session.queue.load());
        session
    }

    pub(super) fn lock(self: &Arc<Self>) -> Locked<'_> { Locked { session: self, inner: lock(&self.inner) } }

    /// Un identificador propio, para los mensajes y avisos de este chat.
    pub(super) fn local_id(&self) -> String { format!("trex-{}", self.backend.uuid()) }

    pub(super) fn changed(&self) { self.changes.send_modify(|version| *version += 1); }

    /// Aplica al estado algo que pasó y avisa a quien lo mira. Con el chat cerrado ya no cambia nada.
    pub(super) fn dispatch<'a>(&self, inner: &mut Inner, action: impl Into<AntigravityAction<'a>>) {
        if !inner.mounted { return; }
        inner.state.apply_antigravity_timed(action.into(), self.backend.now());
        inner.touched = true;
        self.changed();
    }

    pub(super) fn notify(&self, inner: &mut Inner, tone: Tone, text: impl Into<String>) {
        self.dispatch(inner, BaseAction::Notice { id: self.local_id(), tone, text: text.into() });
    }

    pub(super) fn set_missing(&self, inner: &mut Inner, missing: Missing) {
        inner.missing = missing;
        self.changed();
    }

    /// Espera una respuesta y sigue con el candado ya puesto. La siguiente línea no se lee hasta entonces, así que lo que se
    /// haga aquí va siempre delante de ella.
    pub(super) async fn answered(self: &Arc<Self>, reply: Reply) -> (Locked<'_>, Result<Json, Problem>) {
        let Answer { result, attended } = reply.wait().await;
        let inner = self.lock();
        drop(attended);
        (inner, result)
    }

    /// Lee el uso cuando la sesión queda lista, al acabar cada respuesta y al anunciarse el comando, si no hay nada en marcha.
    fn watch_usage(self: &Arc<Self>, inner: &mut Inner) {
        if !std::mem::take(&mut inner.touched) { return; }
        let now = Watched::of(&inner.state);
        if now == inner.watched { return; }
        inner.watched = now;
        let idle = inner.state.process == ProcessState::Ready && inner.state.pending_turns == 0 && !inner.sending && inner.active.is_none();
        if idle && inner.reader.supported() { drop(self.ask_usage(inner)); }
    }

    /// Lo que se espera de `ask` termina en el chat: bien no dice nada y mal deja un aviso.
    fn report(self: &Arc<Self>, asked: Result<Asked, Problem>) {
        let session = self.clone();
        tokio::spawn(async move {
            let confirmed = match asked { Ok(asked) => session.confirm(asked).await, Err(problem) => Err(problem) };
            if let Err(problem) = confirmed { session.notify(&mut session.lock(), Tone::Error, problem.to_string()); }
        });
    }

    /// Pide al servidor otro modelo u otro esfuerzo, si lo ofrece.
    pub(super) fn ask(&self, inner: &Inner, choice: Choice, value: &str) -> Result<Asked, Problem> {
        let config = match choice { Choice::Model => model_config(&inner.configs), Choice::Effort => effort_config(&inner.configs) };
        let available = inner.open_session().zip(config.filter(|config| config.offers(value)));
        let ((connection, session), config) = available.ok_or("Esta elección no está disponible en Antigravity.")?;
        let reply = connection.ask("session/set_config_option", json!({ "sessionId": session, "configId": config.id, "value": value }));
        Ok(Asked { choice, value: value.into(), config: config.id.clone(), session, generation: inner.generation, connection, reply })
    }

    /// Espera a que el servidor confirme la elección. Lo que vale es lo que él dice que quedó puesto.
    pub(super) async fn confirm(self: &Arc<Self>, asked: Asked) -> Result<(), Problem> {
        let Asked { choice, value, config, session, generation, connection, reply } = asked;
        let (mut inner, answer) = self.answered(reply).await;
        let answer = answer?;
        let same = inner.open_session().is_some_and(|(current, id)| Arc::ptr_eq(&current, &connection) && id == session);
        if !inner.is_current(generation) || !same { return Err("La sesión cambió antes de confirmar la configuración.".into()); }
        let options = answer.field("configOptions");
        inner.configs = acp_configs(options);
        if inner.configs.is_empty() { return Err("Antigravity no confirmó la configuración elegida.".into()); }
        if inner.configs.iter().find(|known| known.id == config).is_none_or(|known| known.current != value) {
            return Err("Antigravity no confirmó el valor solicitado; se conserva la configuración real del servidor.".into());
        }
        let update = Json::from_iter([("sessionUpdate".to_string(), json!("config_option_update")), ("configOptions".to_string(), options.clone())]);
        self.dispatch(&mut inner, AntigravityAction::Update { session: &session, update: &update, turn: None, replay: true });
        match choice {
            Choice::Model => {
                inner.choices.model = Some(value.clone());
                self.dispatch(&mut inner, BaseAction::Model(value));
            }
            Choice::Effort => {
                inner.choices.effort = Some(value.clone());
                self.dispatch(&mut inner, BaseAction::Effort(value));
            }
        }
        Ok(())
    }

    /// Empieza de cero, con otro proceso.
    fn new_conversation(self: &Arc<Self>, inner: &mut Inner) {
        inner.conversation = None;
        self.subagents.reset();
        self.dispatch(inner, BaseAction::Reset);
        let restarting = self.reconnect(inner);
        let session = self.clone();
        tokio::spawn(async move {
            if let Some(Err(problem)) = restarting.wait().await { session.notify(&mut session.lock(), Tone::Error, problem.to_string()); }
        });
    }

    async fn act(self: Arc<Self>, action: String) {
        let methods = {
            let mut inner = self.lock();
            let Some((label, method)) = inner.setup_actions().into_iter().find(|(label, _)| *label == action) else { return };
            // Instalar se puede pedir otra vez; iniciar sesión, solo si no se está haciendo ya.
            if label != INSTALL && inner.setup_busy { return; }
            inner.setup_busy = true;
            self.changed();
            (label != INSTALL).then_some(method).zip(inner.connection.clone())
        };
        let done = match methods { Some((method, connection)) => self.log_in(connection, &method).await, None => self.install().await };
        let mut inner = self.lock();
        if let Err(problem) = done { self.notify(&mut inner, Tone::Error, problem.to_string()); }
        if inner.mounted { inner.setup_busy = false; }
        self.changed();
    }
}

impl ChatSession for AntigravitySession {
    fn provider(&self) -> Provider { Provider::Antigravity }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(&lock(&self.inner).state) }
    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }
    fn subagents(&self) -> Option<Arc<NativeSubagents>> { Some(self.subagents.clone()) }
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) { change(&mut lock(&self.inner).options) }

    fn extras(&self) -> SessionExtras {
        let inner = lock(&self.inner);
        let actions: Vec<String> = inner.setup_actions().into_iter().map(|(label, _)| label).collect();
        let description = if inner.missing == Missing::Runtime { "Descarga verificada de Google. Tu instalación de agy se conserva." }
            else { "Conecta la cuenta de Google que quieres usar en Trex." };
        SessionExtras {
            modes: Some(inner.modes.clone()), setup: (!actions.is_empty()).then(|| Setup { busy: inner.setup_busy, description: description.into(), actions }),
            usage: Some(inner.usage.clone()), supports_compact: None,
        }
    }

    fn show(self: Arc<Self>) {
        let mut inner = self.lock();
        if !std::mem::replace(&mut inner.shown, true) { drop(self.begin(&mut inner)); }
    }

    fn start(self: Arc<Self>) -> BoxFuture<()> {
        let restarting = self.restart(&mut self.lock());
        Box::pin(async move { if let Some(restarting) = restarting { restarting.wait().await; } })
    }

    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.send_message(message) }
    fn send_now(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.replace_turn(message) }
    fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> { self.steer_turn(message) }
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { self.send_message(Outgoing { text: INBOX_WAKE.into(), ..Outgoing::default() }) }
    fn interrupt(self: Arc<Self>) { self.stop_turn(&mut self.lock()) }
    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
    fn notice(&self, tone: Tone, text: &str) { self.notify(&mut lock(&self.inner), tone, text) }
    fn run_setup(self: Arc<Self>, action: &str) -> BoxFuture<()> { crate::process::run_now(self.act(action.into())) }

    fn edit(self: Arc<Self>, _id: String, _message: Outgoing) -> BoxFuture<Result<(), String>> {
        Box::pin(async { Err("Antigravity no anuncia edición o bifurcación del historial. Envía una corrección nueva.".into()) })
    }

    fn reset(self: Arc<Self>) {
        let mut inner = self.lock();
        if inner.active.is_some() { self.notify(&mut inner, Tone::Info, "Detén el agente antes de crear una conversación."); } else { self.new_conversation(&mut inner); }
    }

    fn run_command(self: Arc<Self>, name: &str, _args: &str) -> bool {
        if !matches!(name, "new" | "clear") { return false; }
        let mut inner = self.lock();
        if inner.active.is_some() { self.stop_turn(&mut inner); } else { self.new_conversation(&mut inner); }
        true
    }

    fn refresh_usage(self: Arc<Self>) -> BoxFuture<Result<(), String>> {
        let request = {
            let mut inner = self.lock();
            let running = inner.usage_request.clone();
            if running.is_none() && (inner.active.is_some() || inner.sending) { Err("Espera a que termine la respuesta para actualizar el uso.") }
            else if running.is_none() && inner.open_session().is_none() { Err("Antigravity todavía no está conectado.") }
            else { Ok(running.or_else(|| if inner.reader.supported() { self.ask_usage(&mut inner) } else { None })) }
        };
        Box::pin(async move {
            if let Some(request) = request? { request.wait().await; }
            Ok(())
        })
    }

    fn answer(self: Arc<Self>, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) {
        self.answer_card(&mut self.lock(), item, allowed, remember, &choices.unwrap_or_default());
    }

    fn set_mode(self: Arc<Self>, mode: &str) {
        let mut inner = self.lock();
        let open = inner.open_session().filter(|_| inner.active.is_none() && inner.modes.iter().any(|known| known.value == mode));
        let Some((connection, session)) = open else { return self.notify(&mut inner, Tone::Info, "Espera a que termine la respuesta para cambiar permisos.") };
        let reply = connection.ask("session/set_mode", json!({ "sessionId": session, "modeId": mode }));
        let (this, generation, mode) = (self.clone(), inner.generation, mode.to_string());
        tokio::spawn(async move {
            let (mut inner, answer) = this.answered(reply).await;
            if let Err(problem) = answer { return this.notify(&mut inner, Tone::Error, problem.to_string()); }
            if !inner.is_current(generation) { return; }
            inner.choices.mode = Some(mode.clone());
            this.dispatch(&mut inner, BaseAction::Mode(mode));
        });
    }

    fn set_model(self: Arc<Self>, model: &str) {
        let mut inner = self.lock();
        if inner.active.is_some() { return self.notify(&mut inner, Tone::Info, "Espera a que termine la respuesta para cambiar el modelo."); }
        self.report(self.ask(&inner, Choice::Model, model));
    }

    fn set_effort(self: Arc<Self>, effort: &str) {
        let mut inner = self.lock();
        if inner.active.is_some() { return self.notify(&mut inner, Tone::Info, "Espera a que termine la respuesta para cambiar el esfuerzo."); }
        self.report(self.ask(&inner, Choice::Effort, effort));
    }

    fn set_fast(self: Arc<Self>, _fast: bool) {}

    fn close(self: Arc<Self>) {
        let mut inner = self.lock();
        inner.mounted = false;
        inner.generation += 1;
        // Con la conexión ya cerrada no se contesta a los permisos: el proceso termina con ellos.
        if let Some(opening) = &inner.opening { drop(opening.close()); }
        inner.approvals.clear();
    }
}
