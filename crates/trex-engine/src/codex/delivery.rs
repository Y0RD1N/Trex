//! Lo que la persona manda a Codex: mensajes, la cola, comandos, y detener el turno. De `src/hooks/useCodexChat.ts`.
//!
//! Un envío aparece en el hilo al momento, como reserva, y se escribe cuando Codex está listo y acabaron las
//! entregas anteriores: van de una en una. Lo que aún no se escribió se retira sin más al detener. Lo ya escrito
//! sigue su curso aunque nadie lo espere, porque hay que saber qué turno abrió para poder pararlo.
use std::future::Future;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::gateways::planning_approval_allowed;
use super::protocol::{answer_result, filled, inbox_input, result_line, turn_overrides, user_input, Current, INIT_PROMPT};
use super::reducer::CodexAction;
use super::session::{opened, CodexSession, Inner, Later, Problem, Stop, Submission, Thread};
use crate::backend::BoxFuture;
use crate::chat::commands::mentioned_skills;
use crate::chat::models::fast_speed;
use crate::chat::{BaseAction, ChatItem, OutgoingImage, QuestionChoice, QueuedRead, Tone};
use crate::json::{Fields, Json};
use crate::launch::safety::codex_planning_turn;
use crate::process::run_now;
use crate::queue::{deliver_inbox, InboxDelivery, INBOX_WAKE};
use crate::session::{ChatSession, Delivery, Outgoing};

const SEND_FAILED: &str = "No se pudo enviar el mensaje";

/// Un envío en marcha y lo que tiene que seguir igual para que valga.
#[derive(Clone)]
struct Ticket { id: String, epoch: u64, signal: CancellationToken }

/// Lo que hay que pedirle a Codex.
enum Work {
    Message(Message),
    Compact,
    /// Una revisión de los cambios, o de lo que se indique.
    Review(String),
}

enum Message {
    Written { text: String, images: Vec<OutgoingImage> },
    /// Los mensajes de la cola, ya con la forma que espera Codex.
    Queued(Vec<Value>),
}

type Outcome = Result<(), Problem>;

/// Deja de esperar si la persona detiene el envío.
async fn until_cancelled<T>(signal: &CancellationToken, work: impl Future<Output = T>) -> Result<T, Problem> {
    tokio::select! {
        biased;
        () = signal.cancelled() => Err(Problem::Cancelled),
        value = work => Ok(value),
    }
}

async fn finished(task: JoinHandle<Outcome>) -> Outcome { task.await.unwrap_or(Err(Problem::Cancelled)) }

impl Inner {
    /// Empieza `work` cuando terminen las entregas anteriores. Sigue aunque nadie lo espere.
    fn after_deliveries<T: Send + 'static>(&mut self, work: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
        let (done, tail) = oneshot::channel::<()>();
        let previous = self.tail.replace(tail);
        tokio::spawn(async move {
            // Al soltarlo, termine como termine esta, empieza la siguiente.
            let _done = done;
            if let Some(previous) = previous { let _ = previous.await; }
            work.await
        })
    }
}

// --- Envíos ----------------------------------------------------------------------

impl CodexSession {
    pub(super) fn send_message(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> {
        // Con este texto se despierta a un chat que tiene mensajes en cola: lo que se manda es la cola.
        if message.text == INBOX_WAKE { return self.deliver_queue(); }
        let Outgoing { text, images, previews, display } = message;
        self.submit(display.unwrap_or_else(|| text.clone()), previews, Work::Message(Message::Written { text, images }), SEND_FAILED)
    }

    /// La cola viaja como el siguiente turno: una sola petición, sin despertar a Codex para que la lea.
    pub(super) fn deliver_queue(self: Arc<Self>) -> BoxFuture<bool> {
        run_now(async move {
            if !self.lock().mounted { return false; }
            let session = self.clone();
            let send = |delivery: InboxDelivery| {
                let sent = self.clone().submit(delivery.display, delivery.previews, Work::Message(Message::Queued(inbox_input(&delivery.parts))), SEND_FAILED);
                async move { Ok(sent.await) }
            };
            let delivered = deliver_inbox(&self.queue, send, move || session.lock().mounted, |warning| self.notice(Tone::Warn, &warning)).await;
            delivered.unwrap_or_else(|failure| {
                self.notice(Tone::Error, &format!("No se pudo leer la cola: {failure}"));
                false
            })
        })
    }

    /// Enseña en el hilo lo que se manda y se lo pide a Codex en cuanto esté listo. Es `false` si no llegó a salir.
    fn submit(self: Arc<Self>, display: String, previews: Vec<String>, work: Work, failure: &'static str) -> BoxFuture<bool> {
        run_now(async move {
            let (ticket, ready, previous, entered) = {
                let mut inner = self.lock();
                if !inner.mounted { return false; }
                if inner.stop.requested {
                    self.notify(&mut inner, Tone::Info, "Espera a que termine el turno detenido antes de volver a enviar.");
                    return false;
                }
                let ticket = Ticket { id: self.local_id(), epoch: inner.delivery_epoch, signal: CancellationToken::new() };
                inner.submissions.push(Submission { id: ticket.id.clone(), issued: false, generation: 0, signal: ticket.signal.clone() });
                self.dispatch(&mut inner, CodexAction::Send { id: ticket.id.clone(), text: display, previews, now: self.backend.now(), deferred: true });
                let ready = match &inner.process_ready {
                    Some(ready) => Some(ready.clone()),
                    None if self.has_process(&inner) => None,
                    None => Some(self.begin(&mut inner)),
                };
                let (entered, entrance) = oneshot::channel();
                (ticket, ready, inner.entrance.replace(entrance), entered)
            };
            let outcome = self.carry_out(&ticket, ready, previous, entered, work).await;
            let mut inner = self.lock();
            let issued = inner.submissions.iter().any(|entry| entry.id == ticket.id && entry.issued);
            inner.submissions.retain(|entry| entry.id != ticket.id);
            let Err(problem) = outcome else { return true };
            if problem != Problem::Cancelled && self.check_ticket(&inner, &ticket).is_ok() {
                self.dispatch(&mut inner, CodexAction::SendFailed { id: &ticket.id, message: &format!("{failure}: {problem}") });
            } else if !issued {
                self.dispatch(&mut inner, BaseAction::CancelSend { id: ticket.id });
            }
            false
        })
    }

    /// `previous` es el envío anterior: si los dos esperaban a que Codex arrancara, él entra antes.
    async fn carry_out(self: &Arc<Self>, ticket: &Ticket, ready: Option<Later<()>>, previous: Option<oneshot::Receiver<()>>, entered: oneshot::Sender<()>, work: Work) -> Outcome {
        if let Some(ready) = ready { until_cancelled(&ticket.signal, ready.wait()).await?; }
        if let Some(previous) = previous { let _ = until_cancelled(&ticket.signal, previous).await?; }
        let working = {
            let mut inner = self.lock();
            self.check_ticket(&inner, ticket)?;
            self.begin_work(&mut inner, ticket.clone(), work)
        };
        drop(entered);
        until_cancelled(&ticket.signal, finished(working)).await??;
        self.check_ticket(&self.lock(), ticket)
    }

    fn begin_work(self: &Arc<Self>, inner: &mut Inner, ticket: Ticket, work: Work) -> JoinHandle<Outcome> {
        let (session, thread) = (self.clone(), inner.open_thread());
        match work {
            Work::Message(message) => self.deliver(inner, ticket, message),
            Work::Compact => tokio::spawn(async move { session.compact(ticket, thread).await }),
            Work::Review(target) => tokio::spawn(async move { session.review(ticket, thread, target).await }),
        }
    }

    fn check_ticket(&self, inner: &Inner, ticket: &Ticket) -> Outcome {
        if inner.mounted && inner.delivery_epoch == ticket.epoch && !ticket.signal.is_cancelled() { Ok(()) } else { Err(Problem::Cancelled) }
    }

    /// Se va a escribir ahora mismo: desde aquí ya no se puede retirar.
    fn mark_issued(&self, inner: &mut Inner, ticket: &Ticket, turn: Option<&str>) -> Outcome {
        if ticket.signal.is_cancelled() { return Err(Problem::Cancelled); }
        self.check_delivery(inner)?;
        let generation = inner.thread_generation;
        for entry in inner.submissions.iter_mut().filter(|entry| entry.id == ticket.id) { (entry.issued, entry.generation) = (true, generation); }
        self.dispatch(inner, CodexAction::SendIssued { id: &ticket.id, turn_id: turn, now: self.backend.now() });
        Ok(())
    }
}

// --- Turnos ----------------------------------------------------------------------

impl CodexSession {
    fn deliver(self: &Arc<Self>, inner: &mut Inner, ticket: Ticket, message: Message) -> JoinHandle<Outcome> {
        let (session, process) = (self.clone(), inner.ready_process.clone());
        inner.after_deliveries(async move { session.write_turn(ticket, process.ok_or(Problem::Cancelled)?, message).await })
    }

    /// Empieza un turno con el mensaje o, si Codex está trabajando, lo suma al turno en curso.
    async fn write_turn(self: Arc<Self>, ticket: Ticket, process: String, message: Message) -> Outcome {
        let check = |inner: &Inner| self.check_ticket(inner, &ticket).and_then(|()| if self.is_ready(inner, &process) { Ok(()) } else { Err(Problem::Cancelled) });
        let thread = { let inner = self.lock(); check(&inner)?; inner.open_thread() };
        let thread = until_cancelled(&ticket.signal, opened(thread)).await??;
        let (reply, turn) = {
            let mut inner = self.lock();
            check(&inner)?;
            let turn = inner.turn_id.clone();
            let input = match message {
                Message::Written { text, images } => user_input(&text, &images, &mentioned_skills(&text, &inner.state.skills)),
                Message::Queued(input) => input,
            };
            self.mark_issued(&mut inner, &ticket, turn.as_deref())?;
            let mut params = Json::from_iter([("threadId".to_string(), json!(thread)), ("input".to_string(), json!(input)), ("clientUserMessageId".to_string(), json!(ticket.id))]);
            let method = match &turn {
                Some(turn) => { params.insert("expectedTurnId".into(), json!(turn)); "turn/steer" }
                None => { params.extend(self.next_turn(&inner)?); "turn/start" }
            };
            (self.request(&mut inner, method, Value::Object(params), Some(&process)), turn)
        };
        let (mut inner, answer) = self.answered(reply).await;
        let same_thread = inner.mounted && self.is_ready(&inner, &process) && inner.active_thread.as_ref() == Some(&thread);
        let stopped = inner.stop.messages.contains(&ticket.id);
        let answer = answer.inspect_err(|problem| {
            if same_thread && stopped && matches!(problem, Problem::Rejected(_)) { self.stopped_message_rejected(&mut inner, &ticket, turn.as_deref(), problem); }
        })?;
        // Para detener un turno hay que saber cuál es. Una conversación nueva, en cambio, no puede heredarlo aunque siga en el mismo proceso.
        if !same_thread || (inner.delivery_epoch != ticket.epoch && !stopped) { return Err(Problem::Cancelled); }
        let accepted = match answer.field("turn").text("id") { "" => answer.text("turnId"), id => id };
        if !accepted.is_empty() {
            // El final puede llegar antes que la respuesta, si el turno se detuvo.
            if stopped && inner.turn_completed(accepted) { inner.stop = Stop::default(); }
            self.bind_turn(&mut inner, &ticket, accepted);
        }
        check(&inner)
    }

    /// Con qué ajustes empieza el siguiente turno.
    fn next_turn(&self, inner: &Inner) -> Result<Json, Problem> {
        let (state, choices) = (&inner.state, &inner.choices);
        let fast = fast_speed(&state.models, state.model.as_deref(), choices.model.as_deref().or(state.model_choice.as_deref()));
        let overrides = turn_overrides(choices, Current { model: state.model.as_deref(), effort: state.effort.as_deref(), fast_tier: fast.map(|fast| fast.tier.as_str()) });
        if !self.planning_only { return Ok(overrides); }
        let (model, effort) = (choices.model.as_deref().or(inner.thread_model.as_deref()), choices.effort.as_deref().or(state.effort.as_deref()));
        Ok(codex_planning_turn(&overrides, model, effort, inner.options.planning_instruction.as_deref())?)
    }

    fn bind_turn(self: &Arc<Self>, inner: &mut Inner, ticket: &Ticket, turn: &str) {
        self.turn_known(inner, turn);
        self.dispatch(inner, BaseAction::BindTurn { id: ticket.id.clone(), turn_id: turn.into() });
    }

    /// Codex rechazó un mensaje ya detenido. Si no queda ningún turno que pueda ser suyo, termina la espera; con un fallo
    /// de transporte no se sabe, y se sigue esperando.
    fn stopped_message_rejected(&self, inner: &mut Inner, ticket: &Ticket, turn: Option<&str>, problem: &Problem) {
        let idle = turn.is_none() && inner.stop.turn.is_none() && inner.turn_id.is_none();
        let over = inner.stop.turn.as_deref().or(turn).is_some_and(|turn| inner.turn_completed(turn));
        if idle || over { inner.stop = Stop::default(); }
        self.dispatch(inner, CodexAction::SendFailed { id: &ticket.id, message: &format!("{SEND_FAILED}: {problem}") });
    }

    /// Codex empezó un turno, o dijo cuál es.
    pub(super) fn turn_known(self: &Arc<Self>, inner: &mut Inner, turn: &str) {
        if inner.turn_completed(turn) { return; }
        inner.turn_id = Some(turn.into());
        self.dispatch(inner, CodexAction::TurnStarted(turn));
        if inner.stop.requested { self.stop_turn(inner); }
    }

    /// Detiene el turno en curso, o en cuanto se sepa cuál es.
    fn stop_turn(self: &Arc<Self>, inner: &mut Inner) {
        inner.stop.requested = true;
        let thread = inner.active_thread.clone().or_else(|| inner.state.session_id.clone()).filter(|thread| !thread.is_empty());
        let Some((turn, thread)) = inner.turn_id.clone().zip(thread) else { return };
        inner.stop.turn = Some(turn.clone());
        let process = inner.ready_process.clone();
        let reply = self.request(inner, "turn/interrupt", json!({ "threadId": thread, "turnId": turn }), process.as_deref());
        let session = self.clone();
        tokio::spawn(async move {
            let (mut inner, answer) = session.answered(reply).await;
            if let Err(problem) = answer { session.notify(&mut inner, Tone::Error, problem.to_string()); }
        });
    }

    pub(super) fn stop_turns(self: &Arc<Self>) {
        let mut inner = self.lock();
        inner.delivery_epoch += 1;
        inner.cancel_deferred();
        let generation = inner.thread_generation;
        let issued: Vec<String> = inner.submissions.iter().filter(|entry| entry.issued && entry.generation == generation).map(|entry| entry.id.clone()).collect();
        if !inner.mounted || (issued.is_empty() && inner.turn_id.is_none()) || !self.has_process(&inner) { return; }
        self.dispatch(&mut inner, CodexAction::InterruptIssued);
        inner.stop.turn = inner.turn_id.clone();
        inner.stop.messages.extend(issued);
        self.stop_turn(&mut inner);
    }

    /// Suma un mensaje de la cola al turno en curso. Si ese turno ya no lo admite, es del siguiente; y si se perdió la
    /// respuesta, no se repite nunca. No aparece en el hilo hasta que Codex lo acepta.
    pub(super) fn steer_turn(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> {
        let operation = {
            let mut inner = self.lock();
            let (epoch, expected, process, thread) = (inner.delivery_epoch, inner.turn_id.clone(), inner.ready_process.clone(), inner.active_thread.clone());
            let session = self.clone();
            inner.after_deliveries(async move {
                let (id, Some(process), Some(thread)) = (session.backend.uuid(), process, thread) else { return Delivery::Defer };
                let (reply, turn) = {
                    let mut inner = session.lock();
                    let Some(turn) = inner.turn_id.clone().filter(|turn| expected.as_ref().is_none_or(|expected| expected == turn)) else { return Delivery::Defer };
                    let current = inner.mounted && inner.delivery_epoch == epoch && session.is_ready(&inner, &process) && inner.active_thread.as_ref() == Some(&thread);
                    if !current || inner.turn_completed(&turn) || session.check_delivery(&inner).is_err() { return Delivery::Defer; }
                    let input = user_input(&message.text, &message.images, &mentioned_skills(&message.text, &inner.state.skills));
                    let params = json!({ "threadId": thread, "expectedTurnId": turn, "clientUserMessageId": id, "input": input });
                    (session.request(&mut inner, "turn/steer", params, Some(&process)), turn)
                };
                let (mut inner, answer) = session.answered(reply).await;
                match answer {
                    Ok(answer) if answer.text("turnId") == turn => {}
                    Err(Problem::Rejected(_)) => return Delivery::Defer,
                    _ => return Delivery::Uncertain,
                }
                if inner.ready_process.as_ref() == Some(&process) && inner.active_thread.as_ref() == Some(&thread) {
                    session.dispatch(&mut inner, BaseAction::QueuedRead { messages: vec![QueuedRead { id, text: message.text, previews: message.previews }] });
                }
                Delivery::Accepted
            })
        };
        Box::pin(async move { operation.await.unwrap_or(Delivery::Uncertain) })
    }
}

// --- Editar, comandos y tarjetas -------------------------------------------------

impl CodexSession {
    /// Sustituye un mensaje: el hilo sigue en una rama que llega hasta justo antes de él.
    pub(super) fn edit_message(self: Arc<Self>, id: String, message: Outgoing) -> BoxFuture<Result<(), String>> {
        run_now(async move {
            let (epoch, turn, ready) = {
                let mut inner = self.lock();
                if inner.state.pending_turns > 0 || inner.editing { return Err("Espera a que termine la respuesta para editar el mensaje.".into()); }
                let original = inner.state.items.iter().filter_map(ChatItem::as_user).find(|item| item.id == id);
                let turn = original.and_then(|item| filled(&item.provider_turn_id)).ok_or("No se encontró el turno original de este mensaje.")?.to_string();
                inner.editing = true;
                let ready = if inner.alive() && self.has_process(&inner) { None } else { Some(self.begin(&mut inner)) };
                (inner.delivery_epoch, turn, ready)
            };
            if let Some(ready) = ready { ready.wait().await; }
            let outcome = self.regenerate(epoch, &turn, &id, message).await;
            self.lock().editing = false;
            outcome.map_err(|problem| problem.to_string())
        })
    }

    async fn regenerate(self: &Arc<Self>, epoch: u64, turn: &str, item: &str, message: Outgoing) -> Outcome {
        if self.lock().delivery_epoch != epoch { return Ok(()); }
        let Outgoing { text, images, previews, .. } = message;
        let delivery = self.fork_thread(turn, epoch, item, |inner| {
            let ticket = Ticket { id: self.local_id(), epoch, signal: CancellationToken::new() };
            self.dispatch(inner, CodexAction::Send { id: ticket.id.clone(), text: text.clone(), previews, now: self.backend.now(), deferred: true });
            self.deliver(inner, ticket, Message::Written { text, images })
        }).await?;
        match delivery { Some(delivery) => finished(delivery).await, None => Ok(()) }
    }

    /// Los comandos de la terminal de Codex que el servidor ofrece como peticiones.
    pub(super) fn command(self: Arc<Self>, name: &str, args: &str) -> bool {
        let label = if args.is_empty() { format!("/{name}") } else { format!("/{name} {args}") };
        match name {
            "compact" => drop(self.submit(label, Vec::new(), Work::Compact, "No se pudo resumir la conversación")),
            "review" if self.planning_only => self.notice(Tone::Info, "Esta pestaña está dedicada al plan del workflow. Pide la revisión en el mensaje del plan."),
            "review" => drop(self.submit(label, Vec::new(), Work::Review(args.into()), "No se pudo empezar la revisión")),
            "init" => drop(self.send_message(Outgoing { text: INIT_PROMPT.into(), display: Some(label), ..Outgoing::default() })),
            "mcp" => {
                let thread = self.lock().open_thread();
                tokio::spawn(async move {
                    match self.servers(thread).await {
                        Ok(servers) if servers.is_empty() => self.notice(Tone::Info, "No hay servidores MCP configurados."),
                        Ok(servers) => self.notice(Tone::Info, &format!("Servidores MCP\n{}", servers.join("\n"))),
                        Err(problem) => self.notice(Tone::Error, &format!("No se pudieron leer los servidores MCP: {problem}")),
                    }
                });
            }
            _ => return false,
        }
        true
    }

    async fn compact(self: Arc<Self>, ticket: Ticket, thread: Thread) -> Outcome {
        let thread = until_cancelled(&ticket.signal, opened(thread)).await??;
        let reply = {
            let mut inner = self.lock();
            let turn = inner.turn_id.clone();
            self.mark_issued(&mut inner, &ticket, turn.as_deref())?;
            let process = inner.ready_process.clone();
            self.request(&mut inner, "thread/compact/start", json!({ "threadId": thread }), process.as_deref())
        };
        let answer = self.answered(reply).await.1;
        answer.map(|_| ())
    }

    async fn review(self: Arc<Self>, ticket: Ticket, thread: Thread, instructions: String) -> Outcome {
        let thread = until_cancelled(&ticket.signal, opened(thread)).await??;
        let target = if instructions.is_empty() { json!({ "type": "uncommittedChanges" }) } else { json!({ "type": "custom", "instructions": instructions }) };
        let reply = {
            let mut inner = self.lock();
            self.mark_issued(&mut inner, &ticket, None)?;
            let process = inner.ready_process.clone();
            self.request(&mut inner, "review/start", json!({ "threadId": thread, "delivery": "inline", "target": target }), process.as_deref())
        };
        let (mut inner, answer) = self.answered(reply).await;
        let answer = answer?;
        let turn = answer.field("turn").text("id");
        if !turn.is_empty() { self.bind_turn(&mut inner, &ticket, turn); }
        Ok(())
    }

    /// Los servidores MCP del hilo, uno por línea.
    async fn servers(self: &Arc<Self>, thread: Thread) -> Result<Vec<String>, Problem> {
        let thread = opened(thread).await?;
        let reply = self.request(&mut self.lock(), "mcpServerStatus/list", json!({ "detail": "toolsAndAuthOnly", "threadId": thread }), None);
        let answer = self.answered(reply).await.1?;
        Ok(answer.list("data").iter().map(|server| {
            let status = match server.field("runtimeStatus").as_str() {
                Some("connected") => "conectado",
                Some("disabled") => "desactivado",
                Some(other) => other,
                None => "sin conexión",
            };
            let tools = match server.record("tools").map_or(0, Json::len) { 0 => String::new(), 1 => " · 1 herramienta".into(), count => format!(" · {count} herramientas") };
            format!("• {} — {status}{tools}", server.text("name"))
        }).collect())
    }

    /// Contesta a una tarjeta. Quien planifica solo puede aprobar lo que no le quita el solo lectura, y nunca para siempre.
    pub(super) fn answer_card(self: &Arc<Self>, inner: &mut Inner, id: &str, allowed: bool, remember: bool, choices: &[QuestionChoice]) {
        let Some(card) = inner.state.items.iter().filter_map(ChatItem::as_permission).find(|card| card.id == id).cloned() else { return };
        let method = card.request.as_ref().map(|request| request.method.as_str());
        let allowed = allowed && (!self.planning_only || planning_approval_allowed(method, &card.input));
        let remember = remember && !self.planning_only;
        // Las preguntas quedan en el hilo con lo que se respondió, o sin respuesta si se omitieron.
        if card.tool_name == "AskUserQuestion" { self.dispatch(inner, CodexAction::Answered { id, choices: if allowed { choices } else { &[] } }); }
        else { self.dispatch(inner, BaseAction::Answer { id: id.into(), allowed }); }
        let Some(request) = &card.request else { return };
        self.write_or_report(result_line(&request.id, &answer_result(&request.method, &card.input, allowed, remember, choices)));
    }
}
