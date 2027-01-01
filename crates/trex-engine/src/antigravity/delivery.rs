//! Lo que la persona manda a Antigravity: mensajes, la cola, lo que se suma al turno en curso, y detenerlo; y la lectura del
//! uso, que también es un mensaje. De `src/hooks/useAntigravityChat.ts`.
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::connection::{Connection, Problem, Reply};
use super::protocol::{acp_prompt, text_block};
use super::reducer::AntigravityAction;
use super::session::{Active, AntigravitySession, Inner, Later, Missing};
use crate::backend::BoxFuture;
use crate::chat::references::FILE_SHARING_INSTRUCTIONS;
use crate::chat::{BaseAction, QueuedRead, Tone};
use crate::coordination::PEER_INSTRUCTIONS;
use crate::json::{Fields, Json};
use crate::launch::integrations::{integration_context, integration_instructions};
use crate::launch::memory::{memory_instructions, SessionMemory};
use crate::process::run_now;
use crate::queue::{inbox_receipt_header, QueueReceipt, INBOX_WAKE};
use crate::session::{Delivery, Outgoing, Provider, UsageReading};
use crate::text::script_regex;

const TASKS_INSTRUCTIONS: &str = "For multi-step work, in ordinary chats too, publish and update the chat task list with trex_update_tasks (trex_inbox MCP server; plan:[{step,status}], at most one in_progress); mark work completed only after verifying it. Messages the user types while you work are queued by trex and delivered as the next user turn with their attachments; do not poll an inbox or claim an attachment that was not delivered.";

/// Lo que espera una lectura del uso.
const USAGE_LIMIT: Duration = Duration::from_secs(30);
/// Lo que se espera a que el turno acepte un mensaje más.
const STEER_LIMIT: Duration = Duration::from_secs(120);
/// Lo que se espera a que el turno anterior se detenga.
const STOP_LIMIT: Duration = Duration::from_secs(30);

fn supports_images(connection: &Connection) -> bool { connection.capabilities().field("promptCapabilities").flag("image") }

/// Un mensaje ya escrito, o a punto de escribirse.
struct Turn {
    id: String,
    generation: u64,
    session: String,
    /// El contexto que lleva, si hizo falta.
    context: Option<String>,
    /// La tanda de la cola que entrega.
    receipt: Option<QueueReceipt>,
    active: Active,
}

/// Lo que se va a mandar: los bloques, y cómo se ve en el hilo.
struct Prepared { prompt: Vec<Value>, display: String, previews: Vec<String> }

impl Prepared {
    fn message(message: Outgoing, images: bool) -> Result<Self, Problem> {
        let prompt = acp_prompt(&message.text, &message.images, images)?;
        Ok(Self { prompt, display: message.display.unwrap_or(message.text), previews: message.previews })
    }

    fn queued(receipt: &QueueReceipt, images: bool) -> Result<Self, Problem> {
        let mut prompt = vec![text_block(&inbox_receipt_header(&receipt.id))];
        for (index, message) in receipt.messages.iter().enumerate() {
            prompt.extend(acp_prompt(&format!("Mensaje {} ({}):\n{}", index + 1, message.id, message.text), &message.images, images)?);
        }
        Ok(Self { prompt, display: "Mensajes en cola".into(), previews: receipt.messages.iter().flat_map(|message| message.previews.clone()).collect() })
    }
}

/// Lo que Trex le cuenta al asistente. Viaja a la vista, como texto del mensaje: no hay otro canal documentado.
fn session_context(inner: &Inner, memory: Option<&SessionMemory>) -> String {
    let integrations = integration_instructions(Provider::Antigravity, &integration_context(&inner.options, inner.tools.clone()));
    let instructions = format!("{FILE_SHARING_INSTRUCTIONS} {TASKS_INSTRUCTIONS} {PEER_INSTRUCTIONS}");
    let parts: Vec<String> = [instructions, integrations, memory_instructions(memory)].into_iter().filter(|part| !part.is_empty()).collect();
    let planning = inner.options.planning_instruction.as_deref().filter(|text| !text.is_empty()).map(|text| format!("\n{text}")).unwrap_or_default();
    format!("<trex_context>\n{}{planning}\n</trex_context>", parts.join(" "))
}

// --- Mensajes ---------------------------------------------------------------------

impl AntigravitySession {
    /// `false` si no llegó a salir. Con el texto que despierta a un chat para leer su cola, lo que se manda es la cola.
    pub(super) fn send_message(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> {
        run_now(async move {
            let (generation, startup) = {
                let mut inner = self.lock();
                if inner.sending || inner.active.is_some() || !inner.mounted { return false; }
                inner.sending = true;
                (inner.generation, self.begin(&mut inner))
            };
            let sent = self.carry_out(generation, startup, message).await;
            let mut inner = self.lock();
            inner.sending = false;
            sent.unwrap_or_else(|problem| {
                self.notify(&mut inner, Tone::Error, problem.to_string());
                false
            })
        })
    }

    async fn carry_out(self: &Arc<Self>, generation: u64, startup: Later<Result<(), Problem>>, message: Outgoing) -> Result<bool, Problem> {
        let Some(started) = startup.wait().await else { return Ok(false) };
        started?;
        let usage = self.lock().usage_request.clone();
        if let Some(usage) = usage { usage.wait().await; }
        let usable = |inner: &Inner| inner.open_session().filter(|_| inner.is_current(generation));
        if usable(&self.lock()).is_none() { return Ok(false); }

        let mut receipt = None;
        if message.text == INBOX_WAKE {
            receipt = self.queue.read(None).await?.receipt.filter(|receipt| !receipt.messages.is_empty());
            if receipt.is_none() { return Ok(true); }
        }
        let (images, cwd) = {
            let inner = self.lock();
            let Some((connection, _)) = usable(&inner) else { return Ok(false) };
            (supports_images(&connection), inner.options.cwd.clone())
        };
        let prepared = match &receipt { Some(receipt) => Prepared::queued(receipt, images)?, None => Prepared::message(message, images)? };
        let memory = match self.launcher.loaded_memory(&cwd) { Some(memory) => Some(memory), None => self.launcher.load_memory(&cwd).await };

        let (turn, written) = {
            let mut inner = self.lock();
            let Some((connection, session)) = usable(&inner) else { return Ok(false) };
            self.write_turn(&mut inner, &connection, session, prepared, memory, receipt)
        };
        let written = written.await;
        if let Err(problem) = &written {
            let mut inner = self.lock();
            self.notify(&mut inner, Tone::Error, problem.to_string());
            self.finish(&mut inner, &turn, Err(problem.clone()));
        }
        Ok(written.is_ok())
    }

    /// Enseña el mensaje, lo escribe y sigue su respuesta, que llega cuando termina el turno.
    fn write_turn(self: &Arc<Self>, inner: &mut Inner, connection: &Arc<Connection>, session: String, prepared: Prepared, memory: Option<SessionMemory>,
        receipt: Option<QueueReceipt>) -> (Arc<Turn>, BoxFuture<Result<(), Problem>>) {
        let Prepared { mut prompt, display, previews } = prepared;
        // El contexto se queda en el historial de la conversación: solo se repite si es otra o si cambió.
        let context = session_context(inner, memory.as_ref());
        let context = (inner.context_sent.as_ref() != Some(&(session.clone(), context.clone()))).then_some(context);
        if let Some(context) = &context { prompt.insert(0, text_block(context)); }
        let id = self.local_id();
        self.dispatch(inner, BaseAction::Send { id: id.clone(), text: display, previews, now: self.backend.now() });
        let active = Active { id: id.clone(), stopped: CancellationToken::new(), done: CancellationToken::new() };
        inner.active = Some(active.clone());
        let (reply, written) = connection.issue("session/prompt", json!({ "sessionId": session, "prompt": prompt }), None);
        if let Some(context) = &context { inner.context_sent = Some((session.clone(), context.clone())); }
        let turn = Arc::new(Turn { id, generation: inner.generation, session, context, receipt, active });
        tokio::spawn(self.clone().follow(turn.clone(), reply));
        (turn, written)
    }

    async fn follow(self: Arc<Self>, turn: Arc<Turn>, reply: Reply) {
        let (outcome, receipt) = {
            let (mut inner, answer) = self.answered(reply).await;
            // Si no llegó a escribirse, lo cierra quien lo estaba escribiendo.
            if matches!(answer, Err(Problem::Unwritten(_))) { return; }
            let mine = inner.is_current(turn.generation) && inner.active.as_ref().is_some_and(|active| active.id == turn.id);
            let outcome = answer.and_then(|result| match result.text("stopReason") {
                "end_turn" | "max_tokens" | "max_turn_requests" | "refusal" | "cancelled" => Ok(result),
                _ => Err("Antigravity no confirmó el final del turno. Revisa la conversación antes de reenviar.".into()),
            });
            let answered = outcome.as_ref().is_ok_and(|result| result.text("stopReason") != "cancelled") && !turn.active.stopped.is_cancelled();
            match turn.receipt.as_ref().filter(|_| mine && answered) {
                Some(receipt) => (outcome, receipt),
                None => return self.finish(&mut inner, &turn, outcome),
            }
        };
        // La tanda sigue reservada hasta que Antigravity termina con ella: si algo falla, se entrega otra vez la misma.
        let (session, generation) = (self.clone(), turn.generation);
        let acknowledged = self.queue.ack(&receipt.id, move || session.lock().is_current(generation)).await;
        let mut inner = self.lock();
        match acknowledged {
            Ok(_) if inner.is_current(turn.generation) => self.dispatch(&mut inner, AntigravityAction::Receipt { id: &turn.id, messages: &receipt.messages }),
            Ok(_) => {}
            Err(failure) => self.notify(&mut inner, Tone::Warn, format!("La respuesta llegó, pero la confirmación de la cola sigue pendiente: {failure}")),
        }
        self.finish(&mut inner, &turn, outcome);
    }

    /// Cierra el turno. Las peticiones de los subagentes siguen esperando.
    fn finish(&self, inner: &mut Inner, turn: &Turn, outcome: Result<Json, Problem>) {
        if inner.active.as_ref().is_some_and(|active| active.id == turn.id) {
            inner.cancel_approvals(false);
            inner.active = None;
        }
        if inner.is_current(turn.generation) {
            if let Err(problem) = &outcome {
                // Un mensaje que falló puede no estar en el historial: el siguiente vuelve a llevar el contexto.
                let sent = inner.context_sent.as_ref().is_some_and(|(session, text)| *session == turn.session && turn.context.as_ref() == Some(text));
                if sent { inner.context_sent = None; }
                if problem.needs_login() {
                    self.set_missing(inner, Missing::Login);
                    inner.startup = None;
                }
            }
            let (retained, problem) = (inner.child_approvals(), outcome.as_ref().err().map(Problem::to_string));
            let outcome = outcome.as_ref().map_err(|_| problem.as_deref().unwrap_or(""));
            self.dispatch(inner, AntigravityAction::Finished { id: &turn.id, outcome, now: self.backend.now(), retained });
        }
        turn.active.done.cancel();
    }

    /// Suma un mensaje al turno en curso. ACP dirige una segunda petición al turno activo: su respuesta no lo termina ni
    /// retira los permisos que esperan.
    pub(super) fn steer_turn(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> {
        run_now(async move {
            let (active, generation, session, reply) = {
                let inner = self.lock();
                let active = inner.active.clone().filter(|active| inner.mounted && !active.stopped.is_cancelled());
                let Some((active, (connection, session))) = active.zip(inner.open_session()) else { return Delivery::Defer };
                let images = supports_images(&connection);
                if !message.images.is_empty() && !images { return Delivery::Defer; }
                // Con una imagen que no vale no se escribe nada y el mensaje se queda reservado, para revisarlo.
                let Ok(prompt) = acp_prompt(&message.text, &message.images, images) else { return Delivery::Uncertain };
                let params = json!({ "sessionId": session, "prompt": prompt });
                (active, inner.generation, session, connection.issue("session/prompt", params, Some(STEER_LIMIT)).0)
            };
            let (mut inner, answer) = self.answered(reply).await;
            match answer {
                Ok(answer) => {
                    let same = inner.is_current(generation) && inner.session.as_ref() == Some(&session) && !active.stopped.is_cancelled();
                    if !same || !matches!(answer.text("stopReason"), "end_turn" | "max_tokens" | "max_turn_requests" | "refusal") { return Delivery::Uncertain; }
                    let read = QueuedRead { id: self.backend.uuid(), text: message.text, previews: message.previews };
                    self.dispatch(&mut inner, BaseAction::QueuedRead { messages: vec![read] });
                    Delivery::Accepted
                }
                // Los servidores anteriores rechazan un segundo mensaje durante el turno.
                Err(Problem::Rejected { message, .. }) if script_regex("(?i)busy|in progress|already running|concurrent|unsupported").is_match(&message) => Delivery::Defer,
                Err(_) => Delivery::Uncertain,
            }
        })
    }

    /// Detiene la respuesta en curso, si la hay, y manda el mensaje cuando el asistente confirma que paró.
    pub(super) fn replace_turn(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> {
        run_now(async move {
            let (generation, previous) = {
                let mut inner = self.lock();
                let previous = inner.active.clone();
                if previous.is_some() { self.stop_turn(&mut inner); }
                (inner.generation, previous)
            };
            if let Some(previous) = previous {
                if tokio::time::timeout(STOP_LIMIT, previous.done.cancelled()).await.is_err() {
                    self.notify(&mut self.lock(), Tone::Error, "Antigravity no confirmó la interrupción. Revisa la conversación antes de reenviar.");
                    return false;
                }
            }
            let current = self.lock().is_current(generation);
            current && self.send_message(message).await
        })
    }

    /// Detiene el turno o, si el mensaje todavía no salió, cancela el arranque que esperaba.
    pub(super) fn stop_turn(self: &Arc<Self>, inner: &mut Inner) {
        let Some((turn, (connection, session))) = inner.active.clone().zip(inner.open_session()) else {
            if inner.sending {
                inner.disconnect();
                if let Some(opening) = &inner.opening { drop(opening.close()); }
            }
            return;
        };
        turn.stopped.cancel();
        self.dispatch(inner, BaseAction::InterruptSend { id: turn.id });
        inner.cancel_approvals(false);
        let (written, this) = (connection.notify("session/cancel", json!({ "sessionId": session })), self.clone());
        tokio::spawn(async move {
            if let Err(problem) = written.await { this.notify(&mut this.lock(), Tone::Error, problem.to_string()); }
        });
    }
}

// --- El uso de la cuenta -----------------------------------------------------------

impl AntigravitySession {
    /// Pregunta el uso, o devuelve la lectura que ya está en marcha.
    pub(super) fn ask_usage(self: &Arc<Self>, inner: &mut Inner) -> Option<Later<()>> {
        if inner.usage_request.is_some() { return inner.usage_request.clone(); }
        let (connection, session) = inner.open_session()?;
        inner.usage = UsageReading { loading: true, error: None };
        self.changed();
        let command = inner.reader.begin(&session);
        let reply = connection.issue("session/prompt", command, Some(USAGE_LIMIT)).0;
        let (done, request) = Later::pending();
        inner.usage_request = Some(request.clone());
        let (this, generation, mine) = (self.clone(), inner.generation, request.clone());
        tokio::spawn(async move {
            this.read_usage(generation, &session, &connection, reply).await;
            {
                let mut inner = this.lock();
                if inner.usage_request.as_ref().is_some_and(|current| current.is(&mine)) {
                    (inner.usage_request, inner.usage.loading) = (None, false);
                    this.changed();
                }
            }
            done.send_replace(Some(()));
        });
        Some(request)
    }

    async fn read_usage(self: &Arc<Self>, generation: u64, session: &str, connection: &Arc<Connection>, reply: Reply) {
        {
            let (mut inner, answer) = self.answered(reply).await;
            if !inner.is_current(generation) { return; }
            let tier = inner.tier.clone();
            let read = match answer {
                Ok(answer) => inner.reader.finish(&answer, tier.as_deref()),
                Err(problem) => {
                    inner.reader.cancel();
                    Err(problem.to_string())
                }
            };
            let error = match read {
                Ok(report) => return self.dispatch(&mut inner, AntigravityAction::UsageSnapshot { session, report }),
                Err(error) => error,
            };
            let stuck = error.contains("no respondió a session/prompt");
            inner.usage.error = Some(error);
            self.changed();
            if !stuck { return; }
            // Sin su respuesta no se sabe si lo siguiente que diga es del informe o de la conversación.
            inner.disconnect();
        }
        connection.close().await;
        self.dispatch(&mut self.lock(), BaseAction::SpawnFailed { message: "La consulta de uso no terminó. Reconecta Antigravity para continuar.".into() });
    }
}
