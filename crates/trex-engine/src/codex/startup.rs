//! Arranque de Codex: las herramientas que recibe, el proceso y su conversación. De `src/hooks/useCodexChat.ts`.
use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::watch;

use super::gateways::{chat_mode, sandbox_mode, Gateway, ToolCheck, DESKTOP_SERVER};
use super::items::is_picture;
use super::protocol::{codex_launch, filled, notification_line, CodexLaunch, OPT_OUT_NOTIFICATIONS};
use super::reducer::CodexAction;
use super::session::{opened, CodexSession, Inner, Later, Problem, Reply, Stop};
use crate::chat::subagents::{codex_transcript, NativeHistoryPage, Reader};
use crate::chat::{BaseAction, Tone};
use crate::json::{list, truthy, Fields, Json};
use crate::launch::accessibility::{accessibility_server, A11Y_SERVER};
use crate::launch::api::{agent_team_mcp_config, codex_context_windows, message_queue_mcp_config, trex_desktop_mcp_config, QueuePeer};
use crate::launch::apps::{apps_server, apps_wanted, AppId, APPS_SERVER};
use crate::launch::auto_compact::{codex_auto_compact, codex_auto_compact_flags};
use crate::launch::browser::{browser_config_for_shell, browser_mode, chrome_env, BrowserConfig, BrowserMode, ChromeChat, CHROME_SERVER, CHROME_TOKEN_ENV};
use crate::launch::safety::assert_codex_planning_thread;
use crate::process::run_now;
use crate::queue::inbox_config_for_shell;
use crate::session::{SessionEvent, SessionOptions};
use crate::text::trim;

/// Turnos de la conversación recuperada que se enseñan al abrirla.
const HISTORY_TURNS: usize = 40;

/// Un arranque en curso. La carpeta, el perfil y el entorno son los que tenía el chat al pedirlo.
struct Start { epoch: u64, generation: u64, options: SessionOptions, launch: CodexLaunch, mode: BrowserMode }

impl Start {
    fn is_current(&self, inner: &Inner) -> bool { inner.mounted && inner.startup_epoch == self.epoch && inner.thread_generation == self.generation }

    fn check(&self, inner: &Inner) -> Result<(), Problem> { if self.is_current(inner) { Ok(()) } else { Err(Problem::Cancelled) } }
}

/// Las pasarelas opcionales que aún se pueden conectar: la que falla se avisa una vez y no se vuelve a intentar.
struct Optional { a11y: bool, apps: Vec<AppId> }

/// El proceso recién lanzado, lo que contestará al saludo y a quién decirle qué hilo abrió.
struct Launched { process: String, greeting: Reply, opened: watch::Sender<Option<Result<String, Problem>>> }

/// Un hilo que se le pidió a Codex.
pub(super) struct Opening { reply: Reply, generation: u64, process: Option<String> }

/// Añade un servidor MCP a la configuración de Codex.
fn add_server(tools: &mut Json, server: &str, settings: Value) {
    let Value::Object(settings) = settings else { return };
    tools.extend(settings.into_iter().map(|(key, value)| (format!("mcp_servers.{server}.{key}"), value)));
}

// --- El proceso ------------------------------------------------------------------

impl CodexSession {
    /// Los argumentos del perfil. Los que solo entiende la terminal no llegan al chat; al planificar, abrirlo sin
    /// ellos podría quitarle una restricción.
    pub(super) fn profile(&self, inner: &Inner) -> Result<CodexLaunch, Problem> {
        match codex_launch(inner.options.args.as_deref()) {
            Some(launch) => Ok(launch),
            None if self.planning_only => Err("El perfil de Codex no admite un chat de planificación. Revisa sus argumentos.".into()),
            None => Ok(codex_launch(None).unwrap_or_default()),
        }
    }

    /// Arranca el proceso, o lo sustituye por otro. Devuelve cuándo se le puede hablar.
    pub(super) fn begin(self: &Arc<Self>, inner: &mut Inner) -> Later<()> {
        if !inner.mounted { return Later::done(()); }
        inner.startup_epoch += 1;
        inner.thread_generation += 1;
        self.inbox_requests.clear();
        inner.reject_pending("Codex se reinició.");
        inner.restart_ids();
        (inner.turn_id, inner.stop) = (None, Stop::default());
        (inner.thread, inner.active_thread, inner.thread_model) = (None, None, None);
        (inner.process_ready, inner.ready_process, inner.gateway, inner.gateway_thread) = (None, None, None, None);
        let launch = match self.profile(inner) {
            Ok(launch) => launch,
            Err(problem) => {
                self.start_failed(inner, &problem);
                return Later::done(());
            }
        };
        let mode = match inner.choices.mode.as_deref() {
            Some(mode) => browser_mode(Some(mode), self.planning_only),
            // Con permisos que solo están en la configuración de Codex, las pasarelas miran hasta que él diga cuáles son.
            None => launch.thread.get("sandbox").map_or(BrowserMode::Observe, |sandbox| sandbox_mode(crate::json::text(sandbox))),
        };
        let start = Start { epoch: inner.startup_epoch, generation: inner.thread_generation, options: inner.options.clone(), launch, mode };
        let (done, ready) = Later::pending();
        inner.process_ready = Some(ready.clone());
        let (session, mine) = (self.clone(), ready.clone());
        tokio::spawn(async move {
            let outcome = session.launch(&start).await;
            {
                let mut inner = session.lock();
                if let Err(problem) = outcome { if start.is_current(&inner) { session.start_failed(&mut inner, &problem); } }
                if inner.process_ready.as_ref().is_some_and(|current| current.is(&mine)) { inner.process_ready = None; }
            }
            done.send_replace(Some(()));
        });
        ready
    }

    fn start_failed(&self, inner: &mut Inner, problem: &Problem) {
        self.dispatch(inner, BaseAction::SpawnFailed { message: format!("No se pudo iniciar Codex: {problem}") });
    }

    /// Falla con `Cancelled` en cuanto otro arranque lo sustituye: lo que quede ya no le toca a este.
    async fn launch(self: &Arc<Self>, start: &Start) -> Result<(), Problem> {
        let cwd = start.options.cwd.as_str();
        // Las aplicaciones instaladas (se recuerdan por carpeta) deciden si hace falta su servidor.
        let available = self.launcher.detected_integrations(cwd).await;
        let apps = {
            let mut inner = self.lock();
            start.check(&inner)?;
            inner.available = available;
            let apps = apps_wanted(inner.options.integrations, available);
            if inner.options.desktop_enabled || inner.options.a11y_enabled || !apps.is_empty() { inner.gateway = Some(Gateway { mode: start.mode, pending: true }); }
            apps
        };
        let inbox = self.inbox_config(cwd).await?;
        start.check(&self.lock())?;
        // El resumen de la memoria de Trex va en las instrucciones de los hilos; sin él, el chat sigue igual.
        self.launcher.load_memory(cwd).await;
        start.check(&self.lock())?;

        let (mut mode, mut optional) = (start.mode, Optional { a11y: true, apps });
        for attempt in 1.. {
            let chrome = self.connect_tools(start, mode, &inbox, &mut optional).await?;
            let Launched { process, greeting, opened } = self.spawn_process(start, chrome).await?;
            let outcome = self.open_thread(start, &process, greeting).await;
            opened.send_replace(Some(outcome.clone()));
            let Err(problem) = outcome else { break };
            let mut inner = self.lock();
            if !start.is_current(&inner) || !self.process.is_current(&process) { break; }
            match problem {
                // Codex aún no trabajó: se cambia el proceso por otro con esos permisos y se reanuda este mismo hilo.
                Problem::Reconnect(confirmed) if attempt == 1 => {
                    mode = confirmed;
                    inner.gateway = Some(Gateway { mode, pending: true });
                    (inner.gateway_thread, inner.ready_process, inner.thread) = (None, None, None);
                    inner.reject_pending("Codex reconectó los permisos de sus herramientas.");
                    continue;
                }
                Problem::Connection(message) => {
                    (inner.gateway_thread, inner.ready_process) = (None, None);
                    self.dispatch(&mut inner, BaseAction::SpawnFailed { message });
                }
                problem => self.notify(&mut inner, Tone::Error, format!("No se pudo abrir la conversación de Codex: {problem}")),
            }
            break;
        }
        Ok(())
    }

    /// La bandeja de este chat, con la misma identidad que usa la coordinación. Una respuesta automática no tiene.
    async fn inbox_config(&self, cwd: &str) -> Result<Json, Problem> {
        let peer = {
            let options = &self.lock().options;
            let session = options.queue_id.clone().unwrap_or_else(|| self.session_id.clone());
            (!options.peer_reply).then(|| QueuePeer { session, project: cwd.into(), requests: options.project_requests })
        };
        let Some(peer) = peer else { return Ok(Json::new()) };
        Ok(message_queue_mcp_config(&*self.backend, &peer.session, false, Some(&peer), false).await?)
    }

    /// Prepara los servidores de herramientas y devuelve lo que necesitan en el entorno del proceso. Se leen los
    /// ajustes de ahora, no los de cuando se pidió el arranque.
    async fn connect_tools(self: &Arc<Self>, start: &Start, mode: BrowserMode, inbox: &Json, optional: &mut Optional) -> Result<BTreeMap<String, String>, Problem> {
        let (cwd, shell, backend) = (start.options.cwd.as_str(), start.options.shell.as_str(), &*self.backend);
        let approval = |otherwise: &str| if mode == BrowserMode::Full { json!("approve") } else { json!(otherwise) };

        let wanted = { let options = &self.lock().options; options.desktop_enabled.then_some((options.desktop_fast, options.desktop_assist)) };
        let desktop = match wanted {
            Some((fast, assist)) => Some(browser_config_for_shell(&trex_desktop_mcp_config(backend, mode, fast, assist).await?, shell)),
            None => None,
        };
        start.check(&self.lock())?;
        let wanted = optional.a11y && self.lock().options.a11y_enabled;
        let a11y = if wanted { self.usable(accessibility_server(backend, mode, Some(&self.session_id)).await, shell) } else { None };
        optional.a11y &= !wanted || a11y.is_some();
        start.check(&self.lock())?;
        let wanted = !optional.apps.is_empty();
        let apps = if wanted { self.usable(apps_server(backend, mode, cwd, &optional.apps).await, shell) } else { None };
        if apps.is_none() { optional.apps.clear(); }

        let mut tools = inbox_config_for_shell(inbox, shell);
        let chrome = {
            let mut inner = self.lock();
            start.check(&inner)?;
            inner.gateway = (desktop.is_some() || a11y.is_some() || apps.is_some()).then_some(Gateway { mode, pending: false });
            let options = &inner.options;
            if self.planning_only && !options.peer_reply { add_server(&mut tools, "trex_inbox", json!({ "disabled_tools": ["trex_skill_save"] })); }
            (!options.peer_reply && self.launcher.chrome_available()).then(|| options.chat_label.clone())
        };
        let agent = json!({ "TREX_AURA_AGENT": "codex" });
        if let Some(BrowserConfig { command, args }) = desktop {
            add_server(&mut tools, DESKTOP_SERVER, json!({ "command": command, "args": args, "env": agent, "enabled": true, "required": true,
                "tool_timeout_sec": 120, "default_tools_approval_mode": approval("prompt") }));
        }
        // Mirar nunca pide permiso: solo ejecutar código, abrir y deshacer, si no se permitió todo.
        if let Some(BrowserConfig { command, args }) = apps {
            add_server(&mut tools, APPS_SERVER, json!({ "command": command, "args": args, "enabled": true, "required": true,
                "tool_timeout_sec": 660, "default_tools_approval_mode": approval("writes") }));
        }
        if let Some(BrowserConfig { command, args }) = a11y {
            add_server(&mut tools, A11Y_SERVER, json!({ "command": command, "args": args, "env": agent, "enabled": true, "required": true,
                "tool_timeout_sec": 120, "default_tools_approval_mode": approval("prompt") }));
        }
        // El navegador de la persona es un extra: que falte no impide abrir el hilo.
        let chrome = match chrome {
            Some(label) => {
                let chat = ChromeChat { label: label.as_deref(), cwd: Some(cwd) };
                self.launcher.connect_chrome(&self.session_id, Some(chat_mode(mode)), self.planning_only, shell, chat).await
            }
            None => None,
        };
        if let Some(chrome) = &chrome {
            add_server(&mut tools, CHROME_SERVER, json!({ "url": chrome.url, "bearer_token_env_var": CHROME_TOKEN_ENV, "enabled": true, "required": false,
                "startup_timeout_sec": 15, "tool_timeout_sec": 90, "default_tools_approval_mode": approval("prompt") }));
        }
        let team = { let inner = self.lock(); start.check(&inner)?; inner.options.team.clone() };
        if let Some(team) = team {
            let server = agent_team_mcp_config(backend, &team).await?;
            let BrowserConfig { command, args } = browser_config_for_shell(&BrowserConfig { command: server.command, args: server.args }, shell);
            add_server(&mut tools, "trex_team", json!({ "command": command, "args": args, "enabled": true, "required": true,
                "tool_timeout_sec": 1900, "default_tools_approval_mode": "approve" }));
        }
        let mut inner = self.lock();
        start.check(&inner)?;
        inner.tools = tools;
        Ok(chrome_env(chrome.as_ref()))
    }

    /// La pasarela lista para usar en esa consola, o un aviso de por qué no se puede.
    fn usable(&self, server: Result<BrowserConfig, String>, shell: &str) -> Option<BrowserConfig> {
        server.map(|config| browser_config_for_shell(&config, shell)).inspect_err(|warning| self.notify(&mut self.lock(), Tone::Warn, warning.as_str())).ok()
    }

    async fn spawn_process(self: &Arc<Self>, start: &Start, chrome: BTreeMap<String, String>) -> Result<Launched, Problem> {
        let Start { options, launch, .. } = start;
        let limit = {
            let mut inner = self.lock();
            inner.auto_compact_at = codex_auto_compact(inner.options.auto_compact.as_ref(), &launch.flags);
            inner.auto_compact_at
        };
        let flags = [launch.flags.clone(), codex_auto_compact_flags(limit)].concat();
        let command = Some(trim(options.command.as_deref().unwrap_or(""))).filter(|command| !command.is_empty()).unwrap_or("codex");
        let env: BTreeMap<String, String> = options.env.clone().into_iter().flatten().chain(chrome).collect();
        let request = json!({ "cwd": options.cwd, "command": command, "profileArgs": null, "flags": flags, "shell": options.shell, "env": env });
        let process = self.process.spawn(request, self.event_handler()).await?.ok_or(Problem::Cancelled)?;

        let mut inner = self.lock();
        start.check(&inner)?;
        if !self.process.is_current(&process) { return Err(Problem::Cancelled); }
        inner.ready_process = Some(process.clone());
        self.dispatch(&mut inner, BaseAction::Spawned);
        let _ = self.events.send(SessionEvent::Running);
        if !launch.ignored.is_empty() { self.notify(&mut inner, Tone::Info, format!("El chat no usa estas opciones del perfil: {}.", launch.ignored.join(", "))); }
        let greeting = self.request(&mut inner, "initialize", json!({
            "clientInfo": { "name": "trex", "title": "trex", "version": "0.1.0" },
            "capabilities": { "experimentalApi": true, "requestAttestation": false, "optOutNotificationMethods": OPT_OUT_NOTIFICATIONS },
        }), Some(&process));
        let (opened, thread) = Later::pending();
        inner.thread = Some(thread);
        Ok(Launched { process, greeting, opened })
    }
}

// --- La conversación --------------------------------------------------------------

impl CodexSession {
    /// Reanuda la conversación del chat o empieza una nueva.
    async fn open_thread(self: &Arc<Self>, start: &Start, process: &str, greeting: Reply) -> Result<String, Problem> {
        let (cwd, check) = (start.options.cwd.as_str(), |inner: &Inner| self.check_thread(inner, start.generation, Some(process)));
        let ready = {
            let (inner, greeting) = self.answered(greeting).await;
            greeting?;
            check(&inner)?;
            let (session, process) = (self.clone(), process.to_string());
            run_now(async move { session.process.write(&process, notification_line("initialized", None)).await })
        };
        ready.await?;

        let (overrides, resume, opening) = {
            let mut inner = self.lock();
            check(&inner)?;
            self.ask_models(&mut inner, start, process);
            // Lleva el número que le toca, pero sale después de la petición del hilo.
            let skills = inner.take_id();
            self.ask_plan(&mut inner, process);
            let mut overrides = Json::from_iter([("developerInstructions".to_string(), json!(self.chat_instructions(&inner, cwd)))]);
            overrides.extend(start.launch.thread.clone());
            overrides.insert("config".into(), Value::Object(inner.tools.clone()));
            if let Some(model) = filled(&inner.choices.model) { overrides.insert("model".into(), json!(model)); }
            let overrides = self.thread_overrides(&inner, overrides, cwd);

            let saved = if inner.fresh { None } else {
                let options = &inner.options;
                inner.state.session_id.as_ref().or(options.conversation_id.as_ref()).or(start.launch.resume_id.as_ref())
            };
            let resume = inner.resume_thread.as_ref().or(saved).filter(|id| !id.is_empty()).cloned();
            let opening = match &resume {
                Some(id) => {
                    let mut params = Json::from_iter([("threadId".to_string(), json!(id)), ("excludeTurns".to_string(), json!(true))]);
                    params.extend(overrides.clone());
                    Opening { reply: self.request(&mut inner, "thread/resume", Value::Object(params), Some(process)), generation: start.generation, process: Some(process.into()) }
                }
                None => self.ask_thread(&mut inner, cwd, overrides.clone(), Some(process)),
            };
            let reply = self.write_request(&mut inner, skills, "skills/list", Self::skills_params(cwd, true), None);
            tokio::spawn(self.clone().show_skills(reply));
            (overrides, resume, opening)
        };
        let opening = match resume {
            None => opening,
            Some(id) => match self.resume_thread(&id, cwd, opening).await {
                Ok(()) => return Ok(id),
                Err(problem) => {
                    check(&self.lock())?;
                    if matches!(problem, Problem::Permissions(_) | Problem::Connection(_) | Problem::Reconnect(_)) { return Err(problem); }
                    // Por ejemplo, si sigue abierta en otra ventana de Codex: al menos se ve lo que había.
                    let history = self.ask_history(&mut self.lock(), &id, process);
                    self.show_history(&id, history, false, start.generation, process).await;
                    let mut inner = self.lock();
                    check(&inner)?;
                    self.notify(&mut inner, Tone::Warn, format!("No se pudo reanudar la conversación ({problem}). Lo que escribas empezará una nueva."));
                    self.ask_thread(&mut inner, cwd, overrides, Some(process))
                }
            },
        };
        let id = self.start_thread(opening).await?;
        let mut inner = self.lock();
        self.subagents.bind(&id);
        check(&inner)?;
        inner.history_loaded = true;
        Ok(id)
    }

    /// El catálogo de modelos. Con la ventana de cada uno, el contexto se ve antes del primer mensaje.
    fn ask_models(self: &Arc<Self>, inner: &mut Inner, start: &Start, process: &str) {
        let reply = self.request(inner, "model/list", json!({}), Some(process));
        let (backend, home) = (self.backend.clone(), start.options.env.as_ref().and_then(|env| env.get("CODEX_HOME")).cloned().unwrap_or_default());
        let windows = run_now(async move { codex_context_windows(&*backend, &home).await });
        let session = self.clone();
        tokio::spawn(async move {
            let Ok(models) = session.answered(reply).await.1 else { return };
            let windows = windows.await.unwrap_or_default();
            session.dispatch(&mut session.lock(), CodexAction::Models { data: models.field("data"), windows: &windows });
        });
    }

    /// El uso del plan de la cuenta; después, Codex avisa de cada cambio.
    fn ask_plan(self: &Arc<Self>, inner: &mut Inner, process: &str) {
        let reply = self.request(inner, "account/rateLimits/read", json!({}), Some(process));
        let session = self.clone();
        tokio::spawn(async move {
            let (mut inner, plan) = session.answered(reply).await;
            if let Ok(plan) = plan { session.dispatch(&mut inner, CodexAction::Plan(&plan)); }
        });
    }

    fn ask_thread(self: &Arc<Self>, inner: &mut Inner, cwd: &str, overrides: Json, process: Option<&str>) -> Opening {
        let mut config = overrides.record("config").cloned().unwrap_or_default();
        config.extend(inner.tools.clone());
        let mut params = Json::from_iter([("cwd".to_string(), json!(cwd))]);
        params.extend(overrides);
        params.insert("config".into(), Value::Object(config));
        let params = Value::Object(self.thread_overrides(inner, params, cwd));
        Opening { reply: self.request(inner, "thread/start", params, process), generation: inner.thread_generation, process: process.map(str::to_string) }
    }

    /// Adopta el hilo nuevo cuando Codex lo confirma, con sus permisos y sus herramientas.
    async fn start_thread(self: &Arc<Self>, opening: Opening) -> Result<String, Problem> {
        let Opening { reply, generation, process } = opening;
        let process = process.as_deref();
        let (response, id, step) = {
            let (mut inner, response) = self.answered(reply).await;
            let response = response?;
            self.check_thread(&inner, generation, process)?;
            self.check_planner(&response)?;
            let id = response.field("thread").text("id").to_string();
            if id.is_empty() { return Err("Codex no devolvió la conversación.".into()); }
            let step = if inner.options.peer_reply {
                Err(self.request(&mut inner, "mcpServerStatus/list", json!({ "threadId": id, "detail": "toolsAndAuthOnly", "limit": 1 }), process))
            } else { Ok(self.confirm_thread(&mut inner, &response, &id, process)?) };
            (response, id, step)
        };
        let check = match step {
            Ok(check) => check,
            // Una respuesta automática no puede tener ningún servidor conectado.
            Err(servers) => {
                let (mut inner, servers) = self.answered(servers).await;
                let servers = servers?;
                let none = servers.field("data").as_array().is_some_and(Vec::is_empty) && !truthy(servers.field("nextCursor"));
                if !none { return Err("Codex no confirmó un chat de respuesta sin conexiones MCP.".into()); }
                self.check_thread(&inner, generation, process)?;
                self.confirm_thread(&mut inner, &response, &id, process)?
            }
        };
        self.confirm_tools(check).await?;
        let mut inner = self.lock();
        self.check_thread(&inner, generation, process)?;
        self.adopt_thread(&mut inner, &id, &response);
        Ok(id)
    }

    /// Quien planifica no manda nada si Codex no confirma que solo puede leer.
    fn check_planner(&self, response: &Value) -> Result<(), Problem> {
        if !self.planning_only { return Ok(()); }
        Ok(assert_codex_planning_thread(response.as_object().unwrap_or(&Json::new()))?)
    }

    /// Codex abrió el hilo: se comprueban sus permisos y se prepara la comprobación de sus herramientas.
    fn confirm_thread(&self, inner: &mut Inner, response: &Value, id: &str, process: Option<&str>) -> Result<ToolCheck, Problem> {
        inner.resume_thread = Some(id.into());
        self.confirm_permissions(inner, response, id, process)?;
        Ok(inner.tool_check(id, process))
    }

    /// Desde ahora se atienden los avisos de este hilo.
    fn adopt_thread(&self, inner: &mut Inner, id: &str, response: &Value) {
        inner.active_thread = Some(id.into());
        self.process.terminals().bind(id);
        inner.thread_model = Some(response.text("model").to_string()).filter(|model| !model.is_empty());
        self.dispatch(inner, CodexAction::Thread(response));
    }

    async fn resume_thread(self: &Arc<Self>, id: &str, cwd: &str, opening: Opening) -> Result<(), Problem> {
        let Opening { reply, generation, process } = opening;
        let process = process.as_deref();
        let (response, check) = {
            let (mut inner, response) = self.answered(reply).await;
            let response = response?;
            self.check_thread(&inner, generation, process)?;
            self.check_planner(&response)?;
            let check = self.confirm_thread(&mut inner, &response, id, process)?;
            (response, check)
        };
        self.confirm_tools(check).await?;
        let process = process.unwrap_or_default();
        let history = {
            let mut inner = self.lock();
            self.check_thread(&inner, generation, Some(process))?;
            self.adopt_thread(&mut inner, id, &response);
            self.ask_history(&mut inner, id, process)
        };
        self.show_history(id, history, true, generation, process).await;
        let mut inner = self.lock();
        self.check_thread(&inner, generation, Some(process))?;
        self.ask_subagents(&mut inner, id, cwd, process);
        inner.history_loaded = true;
        Ok(())
    }

    fn history_params(thread: &str) -> Value { json!({ "threadId": thread, "limit": HISTORY_TURNS, "itemsView": "full" }) }

    /// Los turnos guardados de la conversación, si no se enseñaron ya.
    fn ask_history(self: &Arc<Self>, inner: &mut Inner, thread: &str, process: &str) -> Option<Reply> {
        (!inner.history_loaded).then(|| self.request(inner, "thread/turns/list", Self::history_params(thread), Some(process)))
    }

    async fn show_history(self: &Arc<Self>, thread: &str, history: Option<Reply>, report: bool, generation: u64, process: &str) {
        let Some(history) = history else { return };
        let (mut inner, page) = self.answered(history).await;
        if self.check_thread(&inner, generation, Some(process)).is_err() { return; }
        match page {
            Ok(page) => {
                inner.history_loaded = true;
                let turns = oldest_first(&page);
                self.subagents.bind(thread);
                self.subagents.codex_history(&turns, None);
                for item in turns.iter().flat_map(|turn| turn.list("items")).filter(|item| is_picture(item)) { self.keep_picture(item); }
                self.dispatch(&mut inner, CodexAction::History(&turns));
            }
            Err(problem) if report => self.notify(&mut inner, Tone::Warn, format!("No se pudo mostrar el historial: {problem}")),
            Err(_) => {}
        }
    }

    /// Los subagentes que lanzó esta conversación antes de reanudarla.
    fn ask_subagents(self: &Arc<Self>, inner: &mut Inner, thread: &str, cwd: &str, process: &str) {
        let params = json!({ "parentThreadId": thread, "sourceKinds": ["subAgentThreadSpawn"], "limit": 64, "cwd": cwd });
        let reply = self.request(inner, "thread/list", params, Some(process));
        let (session, thread, process) = (self.clone(), thread.to_string(), process.to_string());
        tokio::spawn(async move {
            let (inner, page) = session.answered(reply).await;
            let Ok(page) = page else { return };
            if inner.active_thread.as_ref() != Some(&thread) || inner.ready_process.as_ref() != Some(&process) { return; }
            for child in page.list("data") { session.subagents.codex_thread(child, true); }
        });
    }

    /// Lee la conversación de un subagente cuando alguien la abre.
    pub(super) fn subagent_reader(self: &Arc<Self>) -> Reader {
        let session = Arc::downgrade(self);
        Arc::new(move |child, cursor| {
            let session = session.upgrade();
            run_now(async move {
                let (Some(session), Some(transcript)) = (session, child.transcript_id) else { return Ok(NativeHistoryPage::default()) };
                let root = session.subagents.root_id();
                let ready = session.lock().process_ready.clone();
                if let Some(ready) = ready { ready.wait().await; }
                if root != session.subagents.root_id() || !session.subagents.has(&child.id) { return Ok(NativeHistoryPage::default()); }
                let (process, reply) = {
                    let mut inner = session.lock();
                    let process = inner.ready_process.clone().ok_or("Conecta Codex para leer el historial del subagente.")?;
                    let mut params = Self::history_params(&transcript);
                    if let Some(cursor) = cursor.as_deref().filter(|cursor| !cursor.is_empty()) { params["cursor"] = json!(cursor); }
                    let reply = session.request(&mut inner, "thread/turns/list", params, Some(&process));
                    (process, reply)
                };
                let (inner, page) = session.answered(reply).await;
                let page = page.map_err(|problem| problem.to_string())?;
                if root != session.subagents.root_id() || inner.ready_process.as_ref() != Some(&process) { return Ok(NativeHistoryPage::default()); }
                let turns = oldest_first(&page);
                if cursor.is_none() { session.subagents.codex_history(&turns, Some(&child.id)); }
                Ok(NativeHistoryPage { entries: codex_transcript(&turns), next_cursor: page.field("nextCursor").as_str().map(str::to_string) })
            })
        })
    }

    /// Conversación nueva: otro hilo en el mismo proceso, o un proceso nuevo si se cerró.
    pub(super) fn new_conversation(self: &Arc<Self>) {
        let mut inner = self.lock();
        inner.thread_generation += 1;
        inner.delivery_epoch += 1;
        inner.cancel_deferred();
        inner.fresh = true;
        (inner.resume_thread, inner.active_thread, inner.gateway_thread) = (None, None, None);
        self.subagents.reset();
        (inner.turn_id, inner.stop) = (None, Stop::default());
        let reusable = inner.process_ready.is_none() && inner.alive() && inner.thread.is_some();
        self.dispatch(&mut inner, BaseAction::Reset);
        if !reusable {
            self.begin(&mut inner);
            return;
        }
        let launch = match self.profile(&inner) {
            Ok(launch) => launch,
            Err(problem) => return self.notify(&mut inner, Tone::Error, problem.to_string()),
        };
        let cwd = inner.options.cwd.clone();
        let mut overrides = Json::from_iter([("developerInstructions".to_string(), json!(self.chat_instructions(&inner, &cwd)))]);
        overrides.extend(launch.thread);
        let process = inner.ready_process.clone();
        let opening = self.ask_thread(&mut inner, &cwd, overrides, process.as_deref());
        let (done, thread) = Later::pending();
        inner.thread = Some(thread.clone());
        let session = self.clone();
        tokio::spawn(async move {
            let outcome = session.start_thread(opening).await;
            done.send_replace(Some(outcome.clone()));
            let Err(problem) = outcome else { return };
            let mut inner = session.lock();
            if inner.thread.as_ref().is_some_and(|current| current.is(&thread)) {
                session.notify(&mut inner, Tone::Error, format!("No se pudo abrir la conversación de Codex: {problem}"));
            }
        });
    }

    /// Abre una rama del hilo que llega hasta justo antes de `turn` y sigue en ella; `then` ocurre en el mismo tramo.
    /// Devuelve `None` si mientras tanto se detuvo o se empezó otra conversación.
    pub(super) async fn fork_thread<T>(self: &Arc<Self>, turn: &str, epoch: u64, item: &str, then: impl FnOnce(&mut Inner) -> T) -> Result<Option<T>, Problem> {
        let (launch, thread) = { let inner = self.lock(); (self.profile(&inner)?, inner.open_thread()) };
        let thread = opened(thread).await?;
        let reply = {
            let mut inner = self.lock();
            let cwd = inner.options.cwd.clone();
            let mut params = Json::from_iter([
                ("threadId".to_string(), json!(thread)), ("beforeTurnId".to_string(), json!(turn)), ("cwd".to_string(), json!(cwd)), ("excludeTurns".to_string(), json!(true)),
            ]);
            params.extend(launch.thread);
            params.insert("developerInstructions".into(), json!(self.chat_instructions(&inner, &cwd)));
            params.insert("config".into(), Value::Object(inner.tools.clone()));
            let params = Value::Object(self.thread_overrides(&inner, params, &cwd));
            self.request(&mut inner, "thread/fork", params, None)
        };
        let (response, id, before, confirmed, check) = {
            let (mut inner, response) = self.answered(reply).await;
            let response = response?;
            if inner.delivery_epoch != epoch { return Ok(None); }
            self.check_planner(&response)?;
            let id = response.field("thread").text("id").to_string();
            if id.is_empty() { return Err("Codex no devolvió la conversación regenerada.".into()); }
            let before = inner.gateway_thread.clone();
            self.confirm_permissions(&mut inner, &response, &id, None)?;
            (response, id.clone(), before, inner.gateway_thread.clone(), inner.tool_check(&id, None))
        };
        let outcome = self.confirm_tools(check).await;
        let mut inner = self.lock();
        if outcome.is_err() || inner.delivery_epoch != epoch {
            // Se sigue en el hilo de antes, con sus permisos.
            if inner.gateway_thread == confirmed { inner.gateway_thread = before; }
            return outcome.map(|()| None);
        }
        inner.thread = Some(Later::done(Ok(id.clone())));
        inner.resume_thread = Some(id.clone());
        (inner.fresh, inner.history_loaded) = (true, true);
        self.dispatch(&mut inner, BaseAction::Rewind { id: item.into(), session_id: id.clone() });
        self.adopt_thread(&mut inner, &id, &response);
        Ok(Some(then(&mut inner)))
    }
}

/// Codex da los turnos del más reciente al más antiguo.
fn oldest_first(page: &Value) -> Vec<Value> { list(page.field("data")).iter().rev().cloned().collect() }
