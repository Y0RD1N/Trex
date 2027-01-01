//! Lo que llega de Claude Code: eventos, respuestas a lo que se le pidió y su salida. De `src/hooks/useClaudeChat.ts`.
use std::sync::Arc;

use serde_json::{json, Value};

use super::protocol::control_line;
use super::reducer::ClaudeAction;
use super::session::{ClaudeSession, Confirmation, Control, Guidance, Inner};
use super::startup::CONFIRMED_MODES;
use crate::backend::{AgentEvent, BoxFuture, Failure};
use crate::chat::commands::parse_claude_commands;
use crate::chat::{BaseAction, CommandInfo, QueuedRead, Tone};
use crate::coordination::{coordination_call, coordination_tools};
use crate::json::{parse, Fields, Json};
use crate::launch::browser::browser_mode;
use crate::launch::safety::assert_claude_planning_mode;
use crate::process::EventHandler;
use crate::queue::inbox::{claude_inbox_reply, ClaudeCoordination};
use crate::queue::ReadScope;
use crate::requests::{is_project_request_tool, project_request_tools};
use crate::session::{ChatSession, SessionEvent};

const SAVE_SKILL: &str = "trex_skill_save";

/// Los comandos siempre en el mismo orden, para saber si cambiaron.
fn sorted_commands(raw: &Value) -> Vec<CommandInfo> {
    let mut commands = parse_claude_commands(raw);
    commands.sort_by(|one, other| (&one.name, &one.description).cmp(&(&other.name, &other.description)));
    commands
}

fn settle(confirmation: Option<Confirmation>, result: Result<(), String>) { if let Some(confirmation) = confirmation { let _ = confirmation.set(result); } }

/// Una negativa como resultado de herramienta: Claude la lee y sigue.
fn refused(text: &str) -> BoxFuture<Result<Json, Failure>> {
    let answer = Json::from_iter([("content".to_string(), json!([{ "type": "text", "text": text }])), ("isError".to_string(), json!(true))]);
    Box::pin(async move { Ok(answer) })
}

impl ClaudeSession {
    pub(super) fn event_handler(self: &Arc<Self>) -> EventHandler {
        let session = Arc::downgrade(self);
        Arc::new(move |event, process| if let Some(session) = session.upgrade() { session.handle(event, process) })
    }

    fn handle(self: &Arc<Self>, event: AgentEvent, process: &str) {
        match event {
            AgentEvent::Line(line) => self.handle_line(&line, process),
            AgentEvent::Stderr(line) => self.dispatch(&mut self.lock(), BaseAction::Stderr(line)),
            AgentEvent::Exit(code) => self.exited(process, code),
        }
    }

    fn handle_line(self: &Arc<Self>, line: &str, process: &str) {
        // Antes de que hable el CLI puede haber ruido de la consola.
        let Some(event) = parse(line).filter(Value::is_object) else { return };
        let mut inner = self.lock();
        if !self.process.is_current(process) { return; }
        let (kind, subtype) = (event.text("type"), event.text("subtype"));
        if let (Some(message), true) = (event.as_object(), inner.mounted) {
            if let ("system", "init", Some(conversation)) = (kind, subtype, event.field("session_id").as_str()) { self.subagents.bind(conversation); }
            self.subagents.claude(message, false);
        }
        let reply = event.field("response");
        if kind == "control_response" {
            if let Some(control) = inner.controls.remove(reply.text("request_id")) { return self.handle_reply(&mut inner, control, reply, process); }
        }
        if kind == "system" && matches!(subtype, "init" | "status") && self.mode_reported(&mut inner, event.field("permissionMode").as_str(), process) { return; }
        let request = event.text("request_id");
        if kind == "control_request" && !request.is_empty() && self.handle_request(&mut inner, &event, request, process) { return; }

        self.dispatch(&mut inner, ClaudeAction::Line { event: &event, now: self.backend.now() });
        if kind == "system" && subtype == "commands_changed" {
            let commands = Some(sorted_commands(event.field("commands")));
            if commands != inner.known_commands {
                inner.known_commands = commands;
                self.reload_skills(&mut inner);
            }
        }
        // Al terminar cada respuesta se vuelve a medir el contexto, con el desglose por partes, y el uso del plan.
        if kind == "result" && !event.field("parent_tool_use_id").is_string() {
            self.refresh_context(&mut inner);
            self.refresh_usage(&mut inner, false);
        }
    }

    // --- Respuestas ----------------------------------------------------------------

    fn handle_reply(self: &Arc<Self>, inner: &mut Inner, control: Control, reply: &Value, process: &str) {
        let accepted = reply.text("subtype") == "success";
        let data = if accepted { reply.field("response") } else { &Value::Null };
        let outcome = |otherwise: &str| if accepted { Ok(()) } else { Err(reply.field("error").as_str().unwrap_or(otherwise).to_string()) };
        match control {
            Control::Initialize { ready, mode_revision } => {
                let result = outcome("Claude rechazó la reanudación.");
                let result = self.initialized(inner, data, result, mode_revision, process);
                settle(ready, result);
            }
            Control::Settings => {
                let applied = data.field("applied");
                self.dispatch(inner, ClaudeAction::Applied { model: applied.text("model"), effort: applied.text("effort") });
            }
            Control::Context => self.dispatch(inner, ClaudeAction::Context(data)),
            Control::Usage => if accepted { self.dispatch(inner, ClaudeAction::Plan(data)); },
            Control::Skills(request) => {
                if accepted { self.dispatch(inner, ClaudeAction::Skills(data.field("skills"))); }
                inner.finish_skills(&request, outcome("No se pudieron cargar las skills de Claude."));
            }
            Control::DesktopStatus(answer) => {
                let _ = answer.send(outcome("Claude rechazó el estado MCP.").map(|()| data.as_object().cloned().unwrap_or_default()));
            }
            Control::Mode { permission_mode, mode_choice, mode_revision } => {
                if accepted || (inner.mode_bound() && mode_revision != inner.mode_revision) { return; }
                inner.mode_intent = mode_choice.clone().or_else(|| permission_mode.clone());
                let reason = Some(reply.text("error")).filter(|reason| !reason.is_empty()).unwrap_or("Claude Code lo rechazó.");
                let message = if reason.contains("bypassPermissions") || reason.contains("skip-permissions") {
                    "Esta sesión de Claude Code no admite «Permitir todo» (su perfil lo impide, por ejemplo con --restricted).".to_string()
                } else { format!("No se pudo cambiar el modo de permisos: {reason}") };
                self.dispatch(inner, ClaudeAction::ModeRejected { permission_mode, mode_choice, message: &message });
            }
        }
    }

    /// El CLI dice lo que ofrece y con qué permisos abrió la conversación. Devuelve si se puede trabajar con él.
    fn initialized(self: &Arc<Self>, inner: &mut Inner, data: &Value, result: Result<(), String>, mode_revision: u64, process: &str) -> Result<(), String> {
        let mode = data.field("current_permission_mode").as_str();
        if !self.planning_only && inner.bound_mode.is_some() && result.is_ok() && !mode.is_some_and(|mode| CONFIRMED_MODES.contains(&mode)) {
            let reason = "Claude no confirmó sus permisos para las herramientas conectadas. Actualiza Claude Code o desactiva esas integraciones en Ajustes.";
            self.abandon_process(inner, process);
            self.notify(inner, Tone::Error, reason);
            return Err(reason.into());
        }
        // La persona cambió de modo después de preguntarlo: lo que diga el CLI ya no es lo último.
        let stale = inner.mode_bound() && mode_revision != inner.mode_revision;
        if !stale && result.is_ok() && self.sync_mode(inner, mode, process) {
            return Err("Los permisos efectivos cambiaron. Vuelve a enviar para abrir la sesión con el acceso correcto.".into());
        }
        inner.known_commands = Some(sorted_commands(data.field("commands")));
        self.dispatch(inner, ClaudeAction::Catalog {
            models: data.field("models"), permission_mode: mode.filter(|_| !stale), commands: data.field("commands"), agents: data.field("agents"), fast_state: data.field("fast_mode_state"),
        });
        result?;
        if !self.planning_only { return Ok(()); }
        inner.planner_mode = mode.map(str::to_string);
        assert_claude_planning_mode(mode)
    }

    // --- El modo de permisos ----------------------------------------------------------

    /// El CLI informa de su modo. Es `true` si por eso hubo que dejar el proceso.
    fn mode_reported(self: &Arc<Self>, inner: &mut Inner, mode: Option<&str>, process: &str) -> bool {
        if !self.planning_only { return self.sync_mode(inner, mode, process); }
        let Some(mode) = mode else { return false };
        inner.planner_mode = Some(mode.into());
        if mode == "plan" { return false; }
        if inner.state.pending_turns > 0 { self.write_or_report(inner, control_line(&self.local_id(), &json!({ "subtype": "interrupt" }))); }
        self.notify(inner, Tone::Error, "Claude abandonó el modo plan; se ha bloqueado el envío de trabajo en esta pestaña.");
        false
    }

    /// Escritorio, accesibilidad y aplicaciones reciben su modo al arrancar: lo que se les concedió nunca puede durar más que
    /// los permisos de Claude. Si ya no coinciden, se deja el proceso y el próximo mensaje abre otro.
    fn sync_mode(self: &Arc<Self>, inner: &mut Inner, mode: Option<&str>, process: &str) -> bool {
        let Some(mode) = mode.filter(|mode| CONFIRMED_MODES.contains(mode)) else { return false };
        if self.planning_only || inner.ready_process.as_deref() != Some(process) || !inner.mode_bound() { return false; }
        if inner.mode_intent.as_deref() != Some(mode) {
            inner.mode_revision += 1;
            inner.mode_intent = Some(mode.into());
        }
        if inner.bound_mode.is_none_or(|bound| bound == browser_mode(Some(mode), false)) { return false; }
        self.dispatch(inner, BaseAction::Mode(mode.into()));
        self.abandon_process(inner, process);
        self.notify(inner, Tone::Info,
            "Claude cambió sus permisos. El siguiente envío reabrirá la sesión con el acceso correspondiente para las herramientas conectadas.");
        true
    }

    fn abandon_process(&self, inner: &mut Inner, process: &str) {
        inner.cancel_startup();
        (inner.process_ready, inner.ready_process, inner.bound_mode) = (None, None, None);
        self.cancel_requests(inner, None);
        self.invalidate_issued(inner);
        self.process.kill(process.into());
    }

    // --- La cola y las herramientas de Trex ---------------------------------------------

    pub(super) fn answer_inbox(self: &Arc<Self>, inner: &Inner, id: &str, request: &Json, process: &str) {
        let (session, guidance, id, request, process) = (self.clone(), inner.guidance.clone(), id.to_string(), request.clone(), process.to_string());
        // Preguntas y encargos a otros proyectos: solo en un chat normal, que es quien recibe la respuesta.
        let options = &inner.options;
        let coordination = (!options.peer_reply).then(|| self.coordination(options.cwd.clone(), options.project_requests));
        tokio::spawn(async move {
            let Err(failure) = session.reply_inbox(&id, &request, &process, guidance, coordination).await else { return };
            session.notice(Tone::Error, &format!("La entrega de la cola quedó pendiente: {failure}"));
        });
    }

    async fn reply_inbox(self: &Arc<Self>, id: &str, request: &Json, process: &str, guidance: Guidance, coordination: Option<ClaudeCoordination>) -> Result<(), Failure> {
        let read = || self.inbox.read(&format!("{process}:{id}"), || self.queue.read(Some(ReadScope::Early)));
        let Some(reply) = claude_inbox_reply(id, request, read, &guidance.integrations, guidance.appended, coordination.as_ref()).await else { return Ok(()) };
        if !self.process.is_current(process) { return Ok(()); }
        self.write_latest(reply.line).await?;
        let Some(receipt) = reply.receipt.filter(|_| self.process.is_current(process)) else { return Ok(()) };
        self.dispatch(&mut self.lock(), BaseAction::QueuedRead { messages: receipt.messages.iter().map(QueuedRead::from).collect() });
        let (agent, process) = (self.process.clone(), process.to_string());
        self.queue.ack(&receipt.id, move || agent.is_current(&process)).await.map(|_| ())
    }

    fn coordination(self: &Arc<Self>, cwd: String, project_requests: bool) -> ClaudeCoordination {
        let (peer, planning_only) = (self.queue.queue_id().to_string(), self.planning_only);
        let (backend, project, session) = (self.backend.clone(), cwd.clone(), peer.clone());
        let tools = move || -> BoxFuture<Result<Vec<Json>, Failure>> {
            let (backend, project, session) = (backend.clone(), project.clone(), session.clone());
            Box::pin(async move {
                let requests = async { if project_requests { project_request_tools(&*backend, &project, &session).await.unwrap_or_default() } else { Vec::new() } };
                let (own, requests) = tokio::join!(coordination_tools(&*backend), requests);
                Ok(own?.into_iter().chain(requests).filter(|tool| !planning_only || tool.text("name") != SAVE_SKILL).collect())
            })
        };
        let session = self.clone();
        let call = move |name: &str, args: Value| {
            let planning = || planning_only || session.lock().state.permission_mode.as_deref() == Some("plan");
            if name == SAVE_SKILL && planning() { return refused("No se guardan skills en modo plan."); }
            if !project_requests && is_project_request_tool(name) { return refused("Este chat no puede pedir nada a otros proyectos."); }
            let (backend, project, session, name) = (session.backend.clone(), cwd.clone(), peer.clone(), name.to_string());
            Box::pin(async move { coordination_call(&*backend, &project, &session, &name, &args).await }) as BoxFuture<_>
        };
        ClaudeCoordination { tools: Box::new(tools), call: Box::new(call) }
    }

    // --- El final del proceso ------------------------------------------------------------

    /// El proceso terminó: lo que se esperaba de él ya no llegará.
    fn exited(self: &Arc<Self>, process: &str, code: Option<i32>) {
        let mut inner = self.lock();
        if !self.process.is_current(process) { return; }
        self.subagents.disconnected();
        inner.cancel_startup();
        inner.reject_controls("Claude se cerró antes de reanudar la conversación.", "La sesión de Claude se cerró.");
        self.dispatch(&mut inner, BaseAction::Exit(code));
        self.cancel_requests(&mut inner, None);
        self.invalidate_issued(&mut inner);
        (inner.process_ready, inner.ready_process) = (None, None);
        let _ = self.events.send(SessionEvent::Exited(code));
    }
}
