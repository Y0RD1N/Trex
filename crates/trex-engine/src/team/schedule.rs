//! El reparto: mirar cada poco qué tareas hay, entregarlas a quien toque y llevar los informes al principal.
//!
//! Cada vuelta ([`TeamSession::tick`]) sigue el mismo orden que en la ventana, y el orden importa: primero si el equipo sigue
//! en marcha, luego si el principal terminó, después los informes que llegaron y solo al final las tareas nuevas. Una tarea se
//! reserva en Trex antes de entregarla. Si después no se puede saber si llegó, queda como incierta y el equipo se para: nunca
//! se entrega otra vez sola.
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::time::{sleep_until, Instant};
use tokio_util::sync::CancellationToken;

use super::budget::{budget_note, budget_refusal, budget_remaining};
use super::model::{plan_unfinished, team_git_snapshot, team_reports_prompt, team_role_block, team_role_block_needed, team_role_reminder, team_task_runnable, TaskStatus, TaskUsage, TeamMember, TeamPhase,
    TeamSnapshot, TeamTask};
use super::session::{waiting_tasks, Attempt, Compacting, Inner, TeamSession};
use super::usage::{compaction_needed, member_quota, request_compaction, team_usage_report, team_usage_view, Compaction};
use crate::backend::{BoxFuture, Failure};
use crate::chat::format::js_round;
use crate::chat::plan_usage::PlanUsage;
use crate::chat::token_usage::subtract_usage_totals;
use crate::chat::{ChatItem, ChatState, CompletionStatus, ContextUsage, ProcessState, Tone};
use crate::handoff::{build_handoff_prompt, planning_context, prepare_handoff, sanitize_handoff_text, HandoffContext, PreparedHandoff};
use crate::json::stringify;
use crate::process::run_now;
use crate::session::{ChatSession, Outgoing, TeamBinding};
use crate::text::{head, len16, trim};

/// Una entrega lenta no puede dejar sin latido al equipo: por eso no lo da el reparto.
const HEARTBEAT: Duration = Duration::from_millis(3000);
const EVERY: Duration = Duration::from_millis(750);
/// El consumo se publica como mucho cada tanto.
const PUBLISH_EVERY: u64 = 1500;
/// Lo que se espera a que una conversación termine de resumirse.
const COMPACTING: u64 = 45_000;
const REPORT_TRANSPORT_LIMIT: usize = 900_000;

const COORDINATION_PAUSED: &str = "La coordinación se pausó. Revisa las tareas antes de continuar.";

/// La coordinación de una época mientras el equipo está en marcha. `stopped` se cancela al parar o al empezar otra.
#[derive(Clone)]
pub(super) struct Run { binding: TeamBinding, pub stopped: CancellationToken }

impl Run {
    pub fn new(binding: TeamBinding) -> Self { Self { binding, stopped: CancellationToken::new() } }
    fn is_current(&self, inner: &Inner) -> bool { !self.stopped.is_cancelled() && inner.mounted && inner.team.epoch == self.binding.epoch && !inner.team.phase.stopped() }
}

/// La siguiente vez que toca. Las que pasaron mientras se hacía otra cosa no se recuperan.
fn following(last: Instant, every: Duration) -> Instant {
    let mut next = last + every;
    while next < Instant::now() { next += every; }
    next
}

/// Un subagente libre, tal como estaba al mirarlo.
struct Worker {
    session: Arc<dyn ChatSession>,
    process: ProcessState,
    conversation: Option<String>,
    previous: Option<String>,
    users: HashSet<String>,
    usage: Option<ContextUsage>,
    plan: Option<PlanUsage>,
    compaction: Option<Compaction>,
}

impl Worker {
    /// `None` si todavía arranca o está ocupado.
    fn free(session: &Arc<dyn ChatSession>) -> Option<Self> {
        session.read(|state| {
            if state.process == ProcessState::Starting || state.pending_turns > 0 { return None; }
            let sent = state.items.iter().filter_map(ChatItem::as_user).map(|user| &user.id);
            Some(Self {
                session: session.clone(), process: state.process, conversation: state.session_id.clone(), previous: state.last_completion.as_ref().map(|last| last.id.clone()),
                users: state.pending_message_ids.iter().chain(sent).cloned().collect(), usage: state.usage.clone(), plan: state.plan.clone(),
                compaction: compaction_needed(state.usage.as_ref(), state.history_count, &state.items),
            })
        })
    }
}

/// Cómo va una tarea entregada.
enum Progress { Waiting, Closed, Ended { status: TaskStatus, report: String } }

fn progress(state: &ChatState, attempt: &Attempt) -> Progress {
    let ended = state.last_completion.as_ref().filter(|done| Some(&done.id) != attempt.previous.as_ref() && done.message_ids.iter().any(|id| !attempt.users.contains(id)));
    let Some(done) = ended else { return if matches!(state.process, ProcessState::Failed | ProcessState::Exited) { Progress::Closed } else { Progress::Waiting } };
    let ids: HashSet<&str> = done.item_ids.iter().map(String::as_str).collect();
    let texts: Vec<&str> = state.items.iter().filter_map(|item| match item { ChatItem::Text(text) if text.done && ids.contains(text.id.as_str()) => Some(text.text.as_str()), _ => None }).collect();
    let report = sanitize_handoff_text(&texts.join("\n\n"));
    let report = trim(&report);
    let status = match done.status {
        CompletionStatus::Interrupted => TaskStatus::Uncertain,
        CompletionStatus::Completed if !report.is_empty() => TaskStatus::Completed,
        CompletionStatus::Completed | CompletionStatus::Failed => TaskStatus::Failed,
    };
    let report = if report.is_empty() { "El subagente terminó sin un informe final utilizable. Revisa su historial y solicita una explicación." } else { report };
    // Un informe largo conserva su resultado: Trex guarda el texto entero y da al principal un extracto.
    let report = if len16(report) > REPORT_TRANSPORT_LIMIT { format!("{}\n\n[Informe recortado por tamaño; el texto completo sigue en el historial del subagente.]", head(report, REPORT_TRANSPORT_LIMIT)) } else { report.into() };
    Progress::Ended { status, report }
}

/// Lo que hace falta para entregar una tarea ya reservada.
struct Order {
    serial: u64,
    task: TeamTask,
    member: TeamMember,
    worker: Worker,
    /// Quién delega.
    title: String,
    /// Qué se le dice, además de la tarea.
    instruction: String,
    context: BoxFuture<Result<PreparedHandoff, String>>,
}

/// Por qué no se entrega una tarea ya reservada.
enum Refusal {
    /// Su asistente no arrancó.
    Closed,
    /// No queda presupuesto: se para el equipo.
    Budget(String),
    /// Su cuenta no tiene margen; otro la puede hacer.
    Quota(String),
}

impl Refusal {
    fn report(&self) -> String {
        match self {
            Self::Closed => "No se pudo iniciar este subagente. Revisa su cuenta o conexión.".into(),
            Self::Budget(refusal) => format!("{refusal} La delegación no se inició."),
            Self::Quota(quota) => format!("{quota} La delegación no se inició: asígnala a otro colaborador con margen."),
        }
    }
}

fn refusal(inner: &Inner, member: &TeamMember, worker: &Worker) -> Option<Refusal> {
    if worker.process != ProcessState::Ready { return Some(Refusal::Closed); }
    if let Some(refusal) = budget_refusal(&inner.team, &member.id) { return Some(Refusal::Budget(refusal)); }
    let quota = member_quota(member, worker.plan.as_ref(), &inner.plans).filter(|quota| quota.blocked)?;
    Some(Refusal::Quota(format!("La cuenta {} de {} está al {} % de su cuota.", quota.label, member.name, js_round(quota.peak))))
}

impl TeamSession {
    // --- Las dos esperas ------------------------------------------------------------------------------

    /// El latido que mantiene la coordinación en Trex.
    pub(super) async fn keep_alive(team: Weak<Self>, run: Run) {
        let mut next = Instant::now();
        loop {
            next = following(next, HEARTBEAT);
            tokio::select! { () = run.stopped.cancelled() => return, () = sleep_until(next) => {} }
            let Some(beat) = team.upgrade().map(|team| team.ask("agent_team_poll", json!(run.binding))) else { return };
            let answer = beat.await;
            let Some(team) = team.upgrade() else { return };
            let mut inner = team.enter();
            if run.stopped.is_cancelled() || !inner.mounted || inner.team.epoch != run.binding.epoch || inner.team.phase != TeamPhase::Running { continue; }
            match answer {
                Ok(snapshot) if snapshot.phase == TeamPhase::Running => {}
                Ok(_) => team.stop(&mut inner, COORDINATION_PAUSED),
                Err(error) => team.stop(&mut inner, &format!("Se perdió la conexión del equipo: {error}")),
            }
        }
    }

    pub(super) async fn schedule(team: Weak<Self>, run: Run) {
        let mut next = Instant::now();
        while !run.stopped.is_cancelled() {
            match team.upgrade() { Some(team) => team.tick(&run).await, None => return }
            next = following(next, EVERY);
            tokio::select! { () = run.stopped.cancelled() => return, () = sleep_until(next) => {} }
        }
    }

    // --- Una vuelta -----------------------------------------------------------------------------------

    async fn tick(self: Arc<Self>, run: &Run) {
        let news = {
            let mut inner = self.enter();
            if inner.ticking || !run.is_current(&inner) { return; }
            inner.ticking = true;
            self.ask("agent_team_poll", json!(run.binding))
        };
        let outcome = self.round(run, news).await;
        let mut inner = self.enter();
        if let Err(error) = outcome { if run.is_current(&inner) { self.stop(&mut inner, &format!("No se pudo coordinar el equipo: {error}")); } }
        inner.ticking = false;
        inner.release();
    }

    async fn round(self: &Arc<Self>, run: &Run, news: BoxFuture<Result<TeamSnapshot, Failure>>) -> Result<(), String> {
        let mut value = news.await.map_err(text)?;
        let (rested, serials) = {
            let mut inner = self.enter();
            if !run.is_current(&inner) { return Ok(()); }
            inner.set_snapshot(&value);
            // Se mira ahora: si mientras llegan los informes empieza otra cosa, la reserva del mensaje lo dice.
            let rested = inner.principal().session.read(|state| {
                state.process == ProcessState::Ready && state.pending_turns == 0 && state.last_completion.as_ref().is_some_and(|last| last.status == CompletionStatus::Completed)
            });
            if !self.review(&mut inner, run, &value) { return Ok(()); }
            (rested, inner.epoch.attempts.iter().map(|attempt| attempt.serial).collect::<Vec<_>>())
        };

        for serial in serials {
            let (status, finished) = {
                let mut inner = self.enter();
                let Some(attempt) = inner.epoch.attempts.iter().find(|attempt| attempt.serial == serial && attempt.accepted) else { continue };
                let Some(seat) = inner.seat(&attempt.member) else { continue };
                match seat.session.read(|state| progress(state, attempt)) {
                    Progress::Waiting => continue,
                    Progress::Closed => { self.stop(&mut inner, "El subagente se cerró sin confirmar el resultado. No se repetirá la tarea."); return Ok(()); }
                    Progress::Ended { status, report } => {
                        let usage = subtract_usage_totals(spent(&inner, &attempt.member).as_ref(), attempt.ledger.as_ref());
                        (status, self.ask("agent_team_finish", finish(run, &attempt.task, status, Some(&report), Some(usage))))
                    }
                }
            };
            value = finished.await.map_err(text)?;
            let mut inner = self.enter();
            if !run.is_current(&inner) { return Ok(()); }
            inner.epoch.attempts.retain(|attempt| attempt.serial != serial);
            inner.set_snapshot(&value);
            if status == TaskStatus::Uncertain { self.stop(&mut inner, "Una delegación se interrumpió. Revisa los archivos y el historial antes de continuar."); return Ok(()); }
        }

        let reports = {
            let mut inner = self.enter();
            if !run.is_current(&inner) { return Ok(()); }
            pending_reports(&mut inner, run, &value, rested).map(|text| {
                inner.principal().session.clone().send(Outgoing { text, display: Some("Informes del equipo listos para revisión".into()), ..Outgoing::default() })
            })
        };
        if let Some(reports) = reports {
            let accepted = reports.await;
            let mut inner = self.enter();
            if !run.is_current(&inner) { return Ok(()); }
            if !accepted { self.stop(&mut inner, "No se pudo confirmar la entrega de los informes al principal. No se repetirán automáticamente."); return Ok(()); }
        }

        {
            let mut inner = self.enter();
            if !run.is_current(&inner) { return Ok(()); }
            if value.tasks.iter().any(|task| task.status.is_issued() && !inner.epoch.attempts.iter().any(|attempt| attempt.task == task.id)) {
                self.stop(&mut inner, "Se encontró una entrega anterior sin confirmación. No se ha vuelto a ejecutar.");
                return Ok(());
            }
        }

        for queued in waiting_tasks(&value, &run.binding.epoch) {
            let (member, worker, claimed) = {
                let mut inner = self.enter();
                // Quien puede escribir trabaja solo: mientras el principal tenga el turno no se entrega nada.
                if inner.team.master.can_write && (inner.reservation.is_some() || inner.principal().session.read(|state| state.pending_turns > 0)) { break; }
                let Some((member, worker)) = self.worker_for(&mut inner, &value, &queued)? else { continue };
                (member, worker, self.ask("agent_team_claim", json!({ "id": run.binding.id, "epoch": run.binding.epoch, "taskId": queued.id })))
            };
            value = claimed.await.map_err(text)?;
            let (refusal, refused) = {
                let mut inner = self.enter();
                if !run.is_current(&inner) { return Ok(()); }
                let Some(task) = value.tasks.iter().find(|task| task.id == queued.id && task.status == TaskStatus::Claimed).cloned() else { continue };
                inner.set_snapshot(&value);
                let Some(refusal) = refusal(&inner, &member, &worker) else { self.issue(&mut inner, run, task, member, worker); continue };
                let refused = self.ask("agent_team_finish", finish(run, &task.id, TaskStatus::Failed, Some(&refusal.report()), None));
                (refusal, refused)
            };
            let answer = refused.await.map_err(text)?;
            let mut inner = self.enter();
            if run.is_current(&inner) { inner.set_snapshot(&answer); }
            // Con uno que no arrancó se sigue con lo que había.
            if matches!(refusal, Refusal::Closed) { continue; }
            if !run.is_current(&inner) { return Ok(()); }
            value = answer;
            if let Refusal::Budget(refusal) = refusal { self.stop(&mut inner, &format!("{refusal} Amplía el presupuesto en el panel del equipo y reanuda para continuar.")); return Ok(()); }
        }
        Ok(())
    }

    /// El subagente de una tarea, si ya la puede recibir. Si aún no había arrancado, arranca ahora.
    fn worker_for(&self, inner: &mut Inner, value: &TeamSnapshot, queued: &TeamTask) -> Result<Option<(TeamMember, Worker)>, String> {
        if inner.epoch.attempts.iter().any(|attempt| attempt.member == queued.member_id) || !team_task_runnable(value, queued, &inner.team) { return Ok(None); }
        let member = inner.team.worker(&queued.member_id).cloned().ok_or("La tarea apunta a un participante que ya no existe.")?;
        inner.activate(&member.id);
        let Some(session) = inner.seat(&member.id).map(|seat| seat.session.clone()) else { return Ok(None) };
        let queue = session.queue();
        if let Some(error) = queue.error() { return Err(format!("No se pudo cargar la cola de {}: {error}", member.name)); }
        let Some(worker) = Worker::free(&session).filter(|_| queue.ready()) else { return Ok(None) };
        Ok((!self.compacts(inner, queued, &member, &worker)).then_some((member, worker)))
    }

    /// Lo primero de cada vuelta: si el equipo sigue en marcha y si el principal terminó. `false` si ya no hay que seguir.
    fn review(&self, inner: &mut Inner, run: &Run, value: &TeamSnapshot) -> bool {
        if value.phase != TeamPhase::Running { self.stop(inner, COORDINATION_PAUSED); return false; }
        self.publish_usage(inner, run);
        let (completion, process) = inner.principal().session.read(|state| (state.last_completion.as_ref().map(|last| (last.id.clone(), last.status)), state.process));
        if let Some((id, status)) = completion.filter(|(id, _)| Some(id) != inner.epoch.completion.as_ref()) {
            inner.epoch.completion = Some(id);
            if status != CompletionStatus::Completed { self.stop(inner, "El principal se interrumpió o falló. Revisa las delegaciones antes de reanudar."); return false; }
            inner.epoch.waiting_reports = value.tasks.iter().any(|task| task.status.is_active());
            if !inner.epoch.waiting_reports {
                if plan_unfinished(value) {
                    self.stop(inner, "El principal terminó con tareas del plan pendientes o sin validar. Revisa los resultados antes de reanudar.");
                    return false;
                }
                inner.change(|team| (team.phase, team.error) = (TeamPhase::Completed, None));
            }
        }
        if matches!(process, ProcessState::Failed | ProcessState::Exited) && inner.team.phase != TeamPhase::Completed {
            self.stop(inner, "No se pudo mantener la sesión del principal. Revisa su cuenta y reanuda el equipo.");
            return false;
        }
        true
    }

    /// Cuenta a las herramientas del principal el consumo, el presupuesto y las cuotas, si cambiaron.
    fn publish_usage(&self, inner: &mut Inner, run: &Run) {
        let report = team_usage_report(&inner.team, team_usage_view(&inner.team, &inner.readings(), &inner.plans));
        let (report, now) = (stringify(&report), self.backend.now());
        let (last, at) = &inner.epoch.published;
        if report == *last || now.saturating_sub(*at) < PUBLISH_EVERY { return; }
        let usage = crate::json::parse(&report).unwrap_or(Value::Null);
        inner.epoch.published = (report.clone(), now);
        let sent = self.ask("agent_team_poll", json!({ "id": run.binding.id, "epoch": run.binding.epoch, "usage": usage }));
        self.then(sent, move |_, inner, sent| if sent.is_err() && inner.epoch.published.0 == report { inner.epoch.published = (String::new(), now); });
    }

    /// Una conversación larga se resume antes de darle otra tarea, en vez de volver a leerla entera. `true` si hay que esperar.
    fn compacts(&self, inner: &mut Inner, task: &TeamTask, member: &TeamMember, worker: &Worker) -> bool {
        let now = self.backend.now();
        if let Some(asked) = inner.epoch.compactions.get(&task.id) { return asked.started && worker.usage == asked.usage && now.saturating_sub(asked.at) < COMPACTING; }
        let Some(needed) = worker.compaction else { return false };
        let started = request_compaction(&worker.session);
        inner.epoch.compactions.insert(task.id.clone(), Compacting { at: now, usage: worker.usage.clone(), started });
        if !started { return false; }
        // El resumen puede perder su función: la siguiente tarea la lleva otra vez.
        inner.epoch.briefings.remove(&member.id);
        let full = needed.percent.map(|percent| format!(" al {} %", js_round(percent))).unwrap_or_default();
        worker.session.notice(Tone::Info, &format!("Contexto de {}{full}: se resume la conversación antes de la nueva tarea.", member.name));
        true
    }

    // --- Entregar una tarea ---------------------------------------------------------------------------

    /// Entrega una tarea ya reservada, sin hacer esperar a las demás.
    fn issue(self: &Arc<Self>, inner: &mut Inner, run: &Run, task: TeamTask, member: TeamMember, mut worker: Worker) {
        let serial = inner.next_serial();
        inner.epoch.attempts.push(Attempt {
            serial, task: task.id.clone(), member: member.id.clone(), previous: worker.previous.take(), users: std::mem::take(&mut worker.users), accepted: false, ledger: spent(inner, &member.id),
        });
        // La función entera va una vez en cada conversación; después basta con recordarla.
        let briefed = !team_role_block_needed(inner.epoch.briefings.get(&member.id), worker.conversation.as_deref());
        let budget = budget_note(budget_remaining(&inner.team, &member.id));
        let title = format!("Delegación de {}", inner.team.master.name);
        let instruction = if briefed { format!("{}{budget}", team_role_reminder(&member)) }
            else { "Realiza únicamente la tarea y función recibidas. Respeta sus restricciones y entrega un informe final breve y verificable.".into() };
        let context = planning_context(&task.instruction, &self.source(inner, title.clone()), self.backend.now()).map(|context| {
            if briefed { return context; }
            let content = format!("# Función e instrucciones de esta delegación\n\n{}{budget}\n\n{}", team_role_block(&member), context.content);
            HandoffContext { content, ..context }
        });
        let (backend, git) = (self.backend.clone(), team_git_snapshot(member.role));
        let context = run_now(async move { prepare_handoff(&*backend, &context?, git).await.map_err(text) });
        let (team, run, order) = (self.clone(), run.clone(), Order { serial, task, member, worker, title, instruction, context });
        tokio::spawn(async move {
            if let Err(error) = team.deliver(&run, order).await {
                let mut inner = team.enter();
                if run.is_current(&inner) { team.stop(&mut inner, &format!("No se pudo entregar la delegación: {error}")); }
            }
        });
    }

    async fn deliver(&self, run: &Run, order: Order) -> Result<(), String> {
        let Order { serial, task, member, worker, title, instruction, context } = order;
        let valid = |inner: &Inner| run.is_current(inner) && inner.epoch.attempts.iter().any(|attempt| attempt.serial == serial);
        let prepared = context.await?;
        let accepted = {
            let inner = self.enter();
            if !valid(&inner) { return Ok(()); }
            let text = build_handoff_prompt(&prepared, &instruction)?;
            worker.session.clone().send(Outgoing { text, display: Some(format!("{title}\n\n{}", task.instruction)), ..Outgoing::default() })
        };
        let accepted = accepted.await;
        let answer = {
            let mut inner = self.enter();
            if !valid(&inner) { return Ok(()); }
            if accepted {
                let conversation = worker.session.read(|state| state.session_id.clone()).or(worker.conversation).or_else(|| inner.epoch.briefings.get(&member.id).cloned().flatten());
                inner.epoch.briefings.insert(member.id, conversation);
                self.ask("agent_team_finish", finish(run, &task.id, TaskStatus::Running, None, None))
            } else {
                self.ask("agent_team_finish", finish(run, &task.id, TaskStatus::Uncertain, Some("No se pudo confirmar la entrega. Revisa el historial; no se repetirá automáticamente."), None))
            }
        };
        let snapshot = answer.await.map_err(text)?;
        let mut inner = self.enter();
        if !accepted {
            self.stop(&mut inner, "Entrega de una delegación sin confirmar. Revisa y reanuda el equipo.");
        } else if run.is_current(&inner) {
            if let Some(attempt) = inner.epoch.attempts.iter_mut().find(|attempt| attempt.serial == serial) { attempt.accepted = true; }
            inner.set_snapshot(&snapshot);
        }
        Ok(())
    }
}

/// El aviso de que terminaron todas las tareas, si el principal ya no trabaja y todavía no lo sabe.
fn pending_reports(inner: &mut Inner, run: &Run, value: &TeamSnapshot, rested: bool) -> Option<String> {
    if !inner.epoch.waiting_reports || inner.reservation.is_some() || !rested || value.tasks.iter().any(|task| task.status.is_active()) { return None; }
    let finished: Vec<&TeamTask> = value.tasks.iter().filter(|task| task.epoch == run.binding.epoch).collect();
    let mut keys: Vec<String> = finished.iter().map(|task| format!("{}:{}", task.id, task.status.name())).collect();
    keys.sort();
    let key = keys.join("|");
    if finished.is_empty() || inner.epoch.feedback.as_ref() == Some(&key) || inner.team.phase == TeamPhase::Completed { return None; }
    inner.epoch.feedback = Some(key);
    inner.epoch.waiting_reports = false;
    Some(team_reports_prompt(finished))
}

fn spent(inner: &Inner, member: &str) -> Option<TaskUsage> { inner.team.usage.as_ref().and_then(|usage| usage.get(member)).cloned() }

/// El resultado de una tarea para el reparto guardado. `usage` solo acompaña a un informe.
fn finish(run: &Run, task: &str, status: TaskStatus, report: Option<&str>, usage: Option<Option<TaskUsage>>) -> Value {
    let mut args = json!({ "id": run.binding.id, "epoch": run.binding.epoch, "taskId": task, "status": status, "report": report });
    if let Some(usage) = usage { args["usage"] = json!(usage); }
    args
}

fn text(error: Failure) -> String { error.to_string() }
