//! La sesión de Trex CLI: `trex-agent app-server` por JSON-RPC. De `src/hooks/useTrexChat.ts`.
//!
//! Al arrancar se presenta, pide el catálogo de modelos y abre la conversación del chat o una nueva, con su
//! historial y sus herramientas (`startup`). El CLI lleva un turno cada vez: un mensaje enviado durante otro lo
//! interrumpe y espera a que termine (`delivery`). Lo que dice el CLI llega por `lines`.
//!
//! Todo lo que cambia está en [`Inner`], detrás de un candado. Un tramo con el candado puesto es lo que en
//! JavaScript ocurría entre dos `await`. Mientras se espera puede arrancar otro proceso o cambiar el modo
//! (`generation`): quien vuelve de esperar comprueba que lo suyo sigue valiendo.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{oneshot, watch};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::protocol::{filled, trex_request};
use super::reducer::TrexAction;
use crate::backend::{Backend, BoxFuture};
use crate::chat::terminals::AgentTerminals;
use crate::chat::{BaseAction, ChatItem, ChatState, Decision, QuestionChoice, Tone};
use crate::launch::{lock, Launcher};
use crate::process::{run_now, AgentProcess};
use crate::queue::{ChatQueue, InboxRequests, QueueReceipt, INBOX_WAKE};
use crate::session::{ChatSession, Delivery, Outgoing, Provider, SessionEvent, SessionExtras, SessionOptions, UsageReading};

/// Cuánto se espera la respuesta a una petición.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);

/// Una herramienta se cortó sin saber si llegó a actuar: el CLI no la repite ni continúa hasta que la persona confirma
/// que revisó su efecto.
pub(super) const RECOVERY_NOTICE: &str = "Una acción se cortó sin confirmar si llegó a hacerse (archivos, navegador o un servicio externo), así que no se repetirá sola. Revisa su efecto y escribe /recover para continuar.";
pub(super) const RECOVERY_BLOCKED: &str = "Escribe /recover para confirmar que revisaste la acción interrumpida; después podrás continuar.";
pub(super) const CANCELLED: &str = "Envío cancelado.";

/// Lo que sale mal es el texto que ve la persona.
pub(super) type Outcome<T = ()> = Result<T, String>;

/// Un arranque, al que pueden esperar varios.
pub(super) type Ready = watch::Receiver<Option<Outcome>>;

pub(super) async fn opened(mut ready: Ready) -> Outcome {
    let outcome = ready.wait_for(Option::is_some).await.map(|outcome| outcome.clone());
    outcome.ok().flatten().unwrap_or_else(|| Err(CANCELLED.into()))
}

/// La respuesta del CLI a una petición. Se espera con [`TrexSession::answered`].
pub(super) type Reply = oneshot::Receiver<Answer>;

pub(super) struct Answer {
    result: Outcome<Value>,
    /// Se suelta cuando quien preguntó ya tiene el candado.
    _attended: Option<oneshot::Sender<()>>,
}

struct Pending { process: String, answer: oneshot::Sender<Answer>, timer: AbortHandle }

/// Lo que se elige en el chat: vale desde el siguiente turno, y el modo desde el siguiente arranque.
pub(super) struct Choices { pub mode: String, pub model: Option<String>, pub effort: Option<String> }

/// Un mensaje que todavía no terminó de enviarse.
#[derive(Clone)]
pub(super) struct Attempt {
    pub id: String,
    pub signal: CancellationToken,
    /// Ya se escribió al CLI. Antes se puede retirar sin más.
    pub issued: bool,
    /// Ya se ve en el hilo.
    pub displayed: bool,
}

/// El turno que lleva el CLI. Sigue aquí aunque se detenga: solo su aviso final confirma que también terminaron sus
/// herramientas.
#[derive(Clone)]
pub(super) struct ActiveTurn {
    pub id: String,
    pub process: String,
    pub session: String,
    pub settled: CancellationToken,
    /// Se empezó para que lea la cola: su primera lectura se queda con todo lo que haya.
    pub inbox_wake: bool,
}

/// Mensajes de la cola que leyó el CLI y todavía no confirmó.
pub(super) struct Delivered { pub process: String, pub message: String, pub receipt: QueueReceipt }

pub(super) struct Inner {
    pub state: ChatState,
    /// Los datos del chat, con sus últimos cambios.
    pub options: SessionOptions,
    pub choices: Choices,
    pub mounted: bool,
    pending: HashMap<String, Pending>,

    pub generation: u64,
    /// El último arranque; nada si el siguiente mensaje tiene que empezar otro.
    pub ready: Option<Ready>,
    /// El proceso al que se le puede hablar.
    pub process: Option<String>,
    /// La conversación guardada por el CLI.
    pub conversation: Option<String>,
    /// Falta confirmar que se revisó una acción interrumpida.
    pub recovery: bool,
    pub supports_compact: bool,
    pub auto_compact_at: Option<u64>,
    pub usage: UsageReading,

    pub sending: Option<Attempt>,
    pub turn: Option<ActiveTurn>,
    pub receipts: HashMap<String, Delivered>,
}

impl Inner {
    fn new(options: SessionOptions) -> Self {
        let mode = if options.planning_only { "plan" } else { options.mode.as_deref().unwrap_or("ask") };
        Self {
            state: ChatState::new(Some(mode), options.model.as_deref(), options.effort.as_deref(), None),
            choices: Choices { mode: mode.into(), model: options.model.clone(), effort: options.effort.clone() },
            conversation: options.conversation_id.clone(), options, mounted: true, pending: HashMap::new(), generation: 0, ready: None, process: None,
            recovery: false, supports_compact: false, auto_compact_at: None, usage: UsageReading::default(), sending: None, turn: None, receipts: HashMap::new(),
        }
    }

    /// Da una respuesta a quien preguntó y devuelve cuándo la habrá atendido, si la espera alguien.
    pub fn settle(&mut self, id: &str, result: Outcome<Value>) -> Option<oneshot::Receiver<()>> {
        let pending = self.pending.remove(id)?;
        pending.timer.abort();
        let (attended, waiting) = oneshot::channel();
        pending.answer.send(Answer { result, _attended: Some(attended) }).ok()?;
        Some(waiting)
    }

    /// Lo que se preguntó con ese id lo tiene que contestar este proceso.
    pub fn asked(&self, id: &str, process: &str) -> bool { self.pending.get(id).is_some_and(|pending| pending.process == process) }

    /// Nadie contestará ya a lo que se preguntó.
    pub fn reject_pending(&mut self, reason: &str) {
        for (_, pending) in self.pending.drain() {
            pending.timer.abort();
            let _ = pending.answer.send(Answer { result: Err(reason.into()), _attended: None });
        }
    }

    pub fn cancel_sending(&self) { if let Some(attempt) = &self.sending { attempt.signal.cancel(); } }

    /// Lo próximo que se mande empezará otro proceso.
    pub fn restart_later(&mut self) {
        self.ready = None;
        self.generation += 1;
    }

    pub fn is_conversation(&self, id: &Value) -> bool { id.as_str().is_some_and(|id| self.conversation.as_deref() == Some(id)) }

    /// El proceso y la conversación, si ya están los dos.
    pub fn connection(&self) -> Option<(String, String)> { self.process.clone().zip(filled(&self.conversation).map(str::to_string)) }
}

pub struct TrexSession {
    pub(super) launcher: Arc<Launcher>,
    pub(super) backend: Arc<dyn Backend>,
    pub(super) session_id: String,
    /// Chat de planificación: solo lee, durante toda su vida.
    pub(super) planning_only: bool,
    pub(super) process: Arc<AgentProcess>,
    pub(super) queue: Arc<ChatQueue>,
    pub(super) inbox_requests: InboxRequests,
    pub(super) events: UnboundedSender<SessionEvent>,
    changes: watch::Sender<u64>,
    inner: Mutex<Inner>,
}

impl TrexSession {
    pub fn new(launcher: Arc<Launcher>, options: SessionOptions, events: UnboundedSender<SessionEvent>) -> Arc<Self> {
        let backend = launcher.backend();
        let session = Arc::new(Self {
            process: AgentProcess::for_provider(backend.clone(), options.session_id.as_str(), Provider::Trex),
            queue: ChatQueue::new(backend.clone(), options.queue_id.as_ref().unwrap_or(&options.session_id).as_str()),
            session_id: options.session_id.clone(), planning_only: options.planning_only,
            launcher, backend, inbox_requests: InboxRequests::default(), events, changes: watch::Sender::default(), inner: Mutex::new(Inner::new(options)),
        });
        drop(session.queue.load());
        session
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Inner> { lock(&self.inner) }

    fn changed(&self) { self.changes.send_modify(|version| *version += 1); }

    /// Un identificador propio, para las peticiones y los avisos de este chat.
    pub(super) fn local_id(&self) -> String { format!("trex-{}", self.backend.uuid()) }

    /// Aplica al estado algo que pasó y avisa a quien lo mira. Con el chat cerrado ya no cambia nada.
    pub(super) fn dispatch<'a>(&self, inner: &mut Inner, action: impl Into<TrexAction<'a>>) {
        if !inner.mounted { return; }
        inner.state.apply_trex_timed(action.into(), self.backend.now());
        self.changed();
    }

    pub(super) fn notify(&self, inner: &mut Inner, tone: Tone, text: impl Into<String>) {
        self.dispatch(inner, BaseAction::Notice { id: self.local_id(), tone, text: text.into() });
    }

    /// Pregunta algo al proceso que atiende el chat.
    pub(super) fn request(self: &Arc<Self>, inner: &mut Inner, process: &str, method: &str, params: Value) -> Reply {
        let (answer, reply) = oneshot::channel();
        if !inner.mounted || inner.process.as_deref() != Some(process) || !self.process.is_current(process) {
            let _ = answer.send(Answer { result: Err("La sesión de Trex CLI ya no está activa.".into()), _attended: None });
            return reply;
        }
        let id = self.local_id();
        let line = trex_request(&id, method, &params);
        let (session, name, late) = (Arc::downgrade(self), id.clone(), format!("Trex CLI tardó demasiado en responder a {method}."));
        let timer = tokio::spawn(async move {
            tokio::time::sleep(ANSWER_LIMIT).await;
            if let Some(session) = session.upgrade() { drop(session.lock().settle(&name, Err(late))); }
        }).abort_handle();
        inner.pending.insert(id.clone(), Pending { process: process.into(), answer, timer });
        let (session, process) = (self.clone(), process.to_string());
        drop(run_now(async move {
            let Err(failure) = session.process.write(&process, line).await else { return };
            // Si falla en el acto, quien hizo la petición todavía tiene el candado.
            tokio::task::yield_now().await;
            drop(session.lock().settle(&id, Err(failure.to_string())));
        }));
        reply
    }

    /// Espera una respuesta y sigue con el candado ya puesto. La siguiente línea del CLI no se lee hasta entonces, así
    /// que lo que se haga aquí va siempre delante de ella.
    pub(super) async fn answered(&self, reply: Reply) -> (MutexGuard<'_, Inner>, Outcome<Value>) {
        let answer = reply.await;
        let inner = self.lock();
        (inner, answer.map_or_else(|_| Err(CANCELLED.into()), |answer| answer.result))
    }

    /// Pregunta algo que solo importa si sale mal: entonces lo cuenta en el chat.
    pub(super) fn ask_and_report(self: &Arc<Self>, inner: &mut Inner, process: &str, method: &str, params: Value, done: impl FnOnce(&Self, &mut Inner, Value) + Send + 'static) {
        let (session, reply) = (self.clone(), self.request(inner, process, method, params));
        tokio::spawn(async move {
            let (mut inner, answer) = session.answered(reply).await;
            match answer { Ok(result) => done(&session, &mut inner, result), Err(reason) => session.notify(&mut inner, Tone::Error, reason) }
        });
    }
}

impl ChatSession for TrexSession {
    fn provider(&self) -> Provider { Provider::Trex }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(&self.lock().state) }
    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }
    fn terminals(&self) -> Option<Arc<AgentTerminals>> { Some(self.process.terminals().clone()) }
    fn auto_compact_at(&self) -> Option<u64> { self.lock().auto_compact_at }
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) { change(&mut self.lock().options) }

    fn extras(&self) -> SessionExtras {
        let inner = self.lock();
        SessionExtras { usage: Some(inner.usage.clone()), supports_compact: Some(inner.supports_compact), ..SessionExtras::default() }
    }

    /// Volver a mirarlo también lo arranca, si se cerró o cambió de modo. Mientras siga en marcha no hace nada.
    fn show(self: Arc<Self>) { drop(self.begin(&mut self.lock())); }

    fn start(self: Arc<Self>) -> BoxFuture<()> {
        let ready = {
            let mut inner = self.lock();
            if !inner.mounted { return Box::pin(async {}); }
            inner.cancel_sending();
            if let Some(turn) = inner.turn.take() { self.dispatch(&mut inner, BaseAction::CancelSend { id: turn.id }); }
            inner.process = None;
            inner.restart_later();
            self.begin(&mut inner)
        };
        Box::pin(async move { let _ = opened(ready).await; })
    }

    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> {
        // Con este texto se despierta a un chat que tiene mensajes en cola: lo que se manda es la cola.
        if message.text == INBOX_WAKE { self.deliver_queue() } else { self.submit(message, false) }
    }

    fn send_now(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> { self.submit(message, true) }
    /// El CLI no admite añadir texto a un turno: lee la cola él mismo cuando se le avisa.
    fn steer(self: Arc<Self>, _message: Outgoing) -> BoxFuture<Delivery> { Box::pin(async { Delivery::Defer }) }
    fn reads_inbox(&self) -> bool { true }
    fn notify_inbox(self: Arc<Self>) -> BoxFuture<Result<(), String>> { self.announce_inbox() }

    fn edit(self: Arc<Self>, _id: String, _message: Outgoing) -> BoxFuture<Result<(), String>> {
        Box::pin(async { Err("Envía una corrección nueva para conservar el historial de Trex CLI.".into()) })
    }

    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { self.deliver_queue() }
    fn interrupt(self: Arc<Self>) { self.stop_turn() }

    fn reset(self: Arc<Self>) {
        let mut inner = self.lock();
        if inner.turn.is_some() { return self.notify(&mut inner, Tone::Info, "Detén el agente antes de empezar otra conversación."); }
        inner.cancel_sending();
        (inner.conversation, inner.recovery) = (None, false);
        inner.restart_later();
        self.dispatch(&mut inner, BaseAction::Reset);
        drop(self.begin(&mut inner));
    }

    fn run_command(self: Arc<Self>, name: &str, _args: &str) -> bool {
        match name {
            "compact" => self.compact(),
            "recover" => drop(run_now(async move {
                match self.clone().confirm_recovery().await {
                    Ok(()) => self.notice(Tone::Info, "Revisión confirmada. Puedes continuar con un mensaje nuevo."),
                    Err(reason) => self.notice(Tone::Error, &reason),
                }
            })),
            _ => return false,
        }
        true
    }

    fn recover(self: Arc<Self>) -> BoxFuture<Result<(), String>> { run_now(self.confirm_recovery()) }
    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
    fn notice(&self, tone: Tone, text: &str) { self.notify(&mut self.lock(), tone, text) }

    /// Lo que gastó la conversación. A mitad de un turno no se pregunta: ya lo va contando él.
    fn refresh_usage(self: Arc<Self>) -> BoxFuture<Result<(), String>> {
        run_now(async move {
            let (reply, generation, process, conversation) = {
                let mut inner = self.lock();
                if inner.usage.loading || inner.turn.is_some() || inner.sending.is_some() { return Ok(()); }
                let Some((process, conversation)) = inner.connection() else { return Ok(()) };
                inner.usage = UsageReading { loading: true, error: None };
                self.changed();
                (self.request(&mut inner, &process, "session/usage", json!({ "sessionId": conversation })), inner.generation, process, conversation)
            };
            let (mut inner, answer) = self.answered(reply).await;
            inner.usage.loading = false;
            let current = inner.generation == generation;
            match answer {
                Ok(result) if current && inner.connection() == Some((process, conversation)) => self.dispatch(&mut inner, TrexAction::Usage(&result)),
                Err(reason) if current => inner.usage.error = Some(reason),
                _ => {}
            }
            self.changed();
            Ok(())
        })
    }

    fn answer(self: Arc<Self>, item: &str, allowed: bool, _remember: bool, _choices: Option<Vec<QuestionChoice>>) {
        let mut inner = self.lock();
        let card = inner.state.items.iter().filter_map(ChatItem::as_permission).find(|card| card.id == item && card.state == Decision::Pending);
        let Some((process, card)) = inner.process.clone().zip(card) else { return };
        let request = card.request.as_ref().map(|request| &request.id).filter(|id| !id.is_null()).cloned().unwrap_or_else(|| json!(card.id));
        let id = card.id.clone();
        self.ask_and_report(&mut inner, &process, "permission/respond", json!({ "id": request, "allowed": allowed }),
            move |session, inner, _| session.dispatch(inner, BaseAction::Answer { id, allowed }));
    }

    /// El CLI recibe el modo al abrir la conversación: cambiarlo hace que el próximo mensaje arranque otro proceso.
    fn set_mode(self: Arc<Self>, mode: &str) {
        if self.planning_only && mode != "plan" { return; }
        let mut inner = self.lock();
        if inner.turn.is_some() { return self.notify(&mut inner, Tone::Info, "Detén el agente antes de cambiar sus permisos."); }
        if !["ask", "auto", "plan", "full"].contains(&mode) { return; }
        inner.cancel_sending();
        inner.choices.mode = mode.into();
        self.dispatch(&mut inner, BaseAction::Mode(mode.into()));
        inner.restart_later();
    }

    fn set_model(self: Arc<Self>, model: &str) {
        let mut inner = self.lock();
        let Some(efforts) = inner.state.models.iter().find(|known| known.value == model).map(|known| known.efforts.clone()) else { return };
        inner.choices.model = Some(model.into());
        self.dispatch(&mut inner, BaseAction::Model(model.into()));
        if filled(&inner.state.effort_choice).is_none_or(|effort| efforts.iter().any(|known| known == effort)) { return; }
        inner.choices.effort = None;
        self.dispatch(&mut inner, BaseAction::Effort(String::new()));
    }

    fn set_effort(self: Arc<Self>, effort: &str) {
        let mut inner = self.lock();
        let model = inner.choices.model.as_ref().or(inner.state.model.as_ref());
        if !inner.state.models.iter().any(|known| Some(&known.value) == model && known.efforts.iter().any(|level| level == effort)) { return; }
        inner.choices.effort = Some(effort.into());
        self.dispatch(&mut inner, BaseAction::Effort(effort.into()));
    }

    fn set_fast(self: Arc<Self>, _fast: bool) {}

    fn close(self: Arc<Self>) {
        let mut inner = self.lock();
        inner.mounted = false;
        inner.restart_later();
        inner.cancel_sending();
        (inner.process, inner.turn) = (None, None);
        // Quien esperaba una respuesta termina aquí: si no, retendría la sesión para siempre.
        inner.reject_pending("Se cerró la sesión.");
        self.process.close();
    }
}

impl TrexSession {
    /// Resume la conversación para liberar contexto.
    fn compact(self: &Arc<Self>) {
        let mut inner = self.lock();
        if !inner.supports_compact { return self.notify(&mut inner, Tone::Warn, "Actualiza Trex CLI para resumir el contexto."); }
        let connection = inner.connection().filter(|_| inner.turn.is_none() && inner.sending.is_none());
        let Some((process, conversation)) = connection else { return self.notify(&mut inner, Tone::Info, "Espera a que termine el agente antes de resumir.") };
        let (generation, asked) = (inner.generation, process.clone());
        self.ask_and_report(&mut inner, &process, "session/compact", json!({ "sessionId": conversation }), move |session, inner, result| {
            if inner.generation != generation || inner.process.as_ref() != Some(&asked) { return; }
            let models = inner.state.models.clone();
            session.dispatch(inner, TrexAction::Ready { result: &result, models });
            session.notify(inner, Tone::Info, "Contexto resumido. El historial completo sigue disponible.");
        });
    }

    /// La persona revisó el efecto de la acción que se cortó: el CLI puede continuar.
    async fn confirm_recovery(self: Arc<Self>) -> Outcome {
        let ready = self.begin(&mut self.lock());
        opened(ready).await?;
        let reply = {
            let mut inner = self.lock();
            if !inner.recovery { return Ok(()); }
            if inner.state.pending_turns > 0 { return Err("Espera a que termine la respuesta antes de confirmar la revisión.".into()); }
            let (process, conversation) = inner.connection().ok_or("Trex CLI no está listo para recuperar la sesión.")?;
            self.request(&mut inner, &process, "session/recover", json!({ "sessionId": conversation, "action": "acknowledge" }))
        };
        let (mut inner, answer) = self.answered(reply).await;
        answer?;
        inner.recovery = false;
        Ok(())
    }
}
