//! Arranque de Claude Code: las herramientas que recibe, el proceso y su historial. De `src/hooks/useClaudeChat.ts`.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::protocol::{claude_chat_flags, control_line, has_option, LaunchChoices};
use super::reducer::ClaudeAction;
use super::session::{escapes_as_windows, expect_confirmation, still_wanted, while_current, ClaudeSession, Confirmation, Control, Guidance, Inner, Problem, Ready};
use crate::chat::messages::without_conversation_args;
use crate::chat::subagents::{claude_transcript, NativeHistoryPage, Reader};
use crate::chat::{BaseAction, Tone};
use crate::json::{record, Fields, Json};
use crate::launch::accessibility::{accessibility_server, A11Y_SERVER};
use crate::launch::api::{agent_team_mcp_config, trex_desktop_mcp_config};
use crate::launch::apps::{app_tools_for, apps_server, apps_wanted, APPS_SERVER};
use crate::launch::auto_compact::{claude_auto_compact, claude_auto_compact_env};
use crate::launch::browser::{browser_config_for_shell, browser_mode, chrome_env, claude_chrome_server, BrowserConfig, BrowserMode, ChromeChat, CHROME_SERVER};
use crate::launch::images::image_bridge;
use crate::launch::integrations::{integration_context, ConnectedTools, DESKTOP_INPUT_TOOLS, DESKTOP_READ_TOOLS};
use crate::launch::memory::{claude_memory_env, SessionMemory, MEMORY_OFF};
use crate::launch::profiles::{read_claude_subagent, read_conversation};
use crate::launch::safety::{claude_planning_args, claude_planning_flags};
use crate::launch::team::{TEAM_SERVER, TEAM_TOOLS};
use crate::process::run_now;
use crate::queue::inbox::claude_inbox_initialize;
use crate::session::{SessionEvent, SessionOptions};
use crate::text::trim;

pub(super) const DESKTOP_SERVER: &str = "trex_desktop";
const IMAGES_SERVER: &str = "trex_images";

/// Los modos con los que se pueden abrir herramientas que reciben sus permisos al arrancar.
pub(super) const CONFIRMED_MODES: [&str; 6] = ["default", "acceptEdits", "bypassPermissions", "plan", "dontAsk", "auto"];

/// Recién arrancado, Claude puede tardar en contestar mientras conecta sus otros servidores: una pregunta sin respuesta se
/// repite hasta el plazo, en vez de dar el arranque por fallido.
const DESKTOP_WAIT: Duration = Duration::from_secs(20);
const DESKTOP_ANSWER_WAIT: Duration = Duration::from_secs(3);
const DESKTOP_RETRY: Duration = Duration::from_millis(150);

pub(super) fn config_dir(options: &SessionOptions) -> String { options.env.as_ref().and_then(|env| env.get("CLAUDE_CONFIG_DIR")).cloned().unwrap_or_default() }

/// Un proceso que se va a lanzar, con lo que tenía el chat al pedirlo.
pub(super) struct Launch {
    pub token: CancellationToken,
    pub options: SessionOptions,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    pub fast: Option<bool>,
    /// La conversación que continúa.
    pub resume: Option<String>,
    /// Una edición continúa la suya en una rama nueva.
    pub branch: Option<Branch>,
}

/// La conversación nueva de una edición y el último mensaje que conserva de la anterior, si conserva alguno.
pub(super) struct Branch { pub point: Option<String>, pub session: String }

/// Un proceso listo para lanzarse.
pub(super) struct Prepared {
    pub request: Value,
    /// Recibe herramientas cuyos permisos se fijan al arrancar.
    pub access: bool,
    desktop: Option<BrowserConfig>,
    mode: BrowserMode,
    pub memory_revision: u64,
}

impl Launch {
    pub fn new(inner: &Inner, token: CancellationToken) -> Self {
        let state = &inner.state;
        Self {
            token, options: inner.options.clone(), model: state.model_choice.clone(), effort: state.effort_choice.clone(), mode: state.mode_choice.clone(),
            fast: state.fast_choice, resume: None, branch: None,
        }
    }
}

/// Una entrada de `--mcp-config`.
fn server(config: &BrowserConfig, extra: Value) -> Value {
    let mut server = json!({ "command": config.command, "args": config.args });
    if let (Value::Object(server), Value::Object(extra)) = (&mut server, extra) { server.extend(extra); }
    server
}

fn tool_names(server: &str, tools: &[&str]) -> String { tools.iter().map(|tool| format!("mcp__{server}__{tool}")).collect::<Vec<_>>().join(",") }

/// El escritorio que conectó Claude es el que se le dio, con las herramientas que tocan a este modo.
fn desktop_confirmed(server: &Json, mode: BrowserMode, expected: &BrowserConfig) -> bool {
    let (config, tools) = (server.field("config"), server.list("tools"));
    let has = |name: &&str| tools.iter().any(|tool| tool.text("name") == *name);
    let allowed = if mode == BrowserMode::Observe { !DESKTOP_INPUT_TOOLS.iter().any(|name| has(name)) } else { DESKTOP_INPUT_TOOLS.iter().all(|name| has(name)) };
    server.text("status") == "connected" && server.field("serverInfo").text("name") == "trex-desktop"
        && config.text("command") == expected.command && *config.field("args") == json!(expected.args) && DESKTOP_READ_TOOLS.iter().all(|name| has(name)) && allowed
}

// --- El arranque -----------------------------------------------------------------

impl ClaudeSession {
    /// Arranca el proceso, o lo sustituye por otro. `caller` es el mensaje que lo pide: es el único que no se cancela.
    pub(super) fn begin(self: &Arc<Self>, inner: &mut Inner, fresh: bool, caller: Option<&CancellationToken>) -> Ready {
        let ready = Ready::default();
        if !inner.mounted {
            let _ = ready.set(None);
            return ready;
        }
        self.cancel_requests(inner, caller);
        self.invalidate_issued(inner);
        inner.cancel_startup();
        let mut launch = Launch::new(inner, CancellationToken::new());
        inner.startup = Some(launch.token.clone());
        inner.ready_process = None;
        let confirmation = self.planning_only.then(|| Self::expect_plan(inner));
        self.inbox.clear();
        if !fresh { launch.resume = inner.state.session_id.clone().or_else(|| if inner.fresh { None } else { inner.options.conversation_id.clone() }); }
        inner.reject_controls("La sesión de Claude se está reiniciando.", "La sesión de Claude se está reiniciando.");
        inner.process_ready = Some(ready.clone());
        let (session, mine) = (self.clone(), ready.clone());
        tokio::spawn(async move {
            let process = session.launch(launch, confirmation).await;
            let mut inner = session.lock();
            if process.is_none() && inner.process_ready.as_ref().is_some_and(|current| Arc::ptr_eq(current, &mine)) { inner.process_ready = None; }
            let _ = mine.set(process);
        });
        ready
    }

    /// La pestaña planificadora espera la confirmación real del CLI antes de enviar trabajo.
    pub(super) fn expect_plan(inner: &mut Inner) -> Confirmation {
        let confirmation = expect_confirmation();
        (inner.planner_mode, inner.planner_ready) = (None, Some(confirmation.clone()));
        confirmation
    }

    async fn launch(self: &Arc<Self>, launch: Launch, mut confirmation: Option<Confirmation>) -> Option<String> {
        let problem = match self.start_process(&launch, &mut confirmation).await { Ok(process) => return process, Err(problem) => problem };
        if let Some(confirmation) = confirmation { let _ = confirmation.set(Err(problem.to_string())); }
        let mut inner = self.lock();
        if !launch.token.is_cancelled() { self.dispatch(&mut inner, BaseAction::SpawnFailed { message: format!("No se pudo iniciar Claude Code: {problem}") }); }
        None
    }

    async fn start_process(self: &Arc<Self>, launch: &Launch, confirmation: &mut Option<Confirmation>) -> Result<Option<String>, Problem> {
        let token = &launch.token;
        let prepared = self.prepare(launch).await?;
        if prepared.access && confirmation.is_none() { *confirmation = Some(expect_confirmation()); }
        let Some(process) = while_current(token, self.process.spawn(prepared.request.clone(), self.event_handler())).await?? else {
            if let Some(confirmation) = confirmation { let _ = confirmation.set(Err("El arranque de Claude fue sustituido.".into())); }
            return Ok(None);
        };
        {
            let mut inner = self.lock();
            still_wanted(token)?;
            inner.memory_revision = Some(prepared.memory_revision);
            inner.ready_process = Some(process.clone());
            self.running(&mut inner);
            // Modelos disponibles, modelo y esfuerzo en uso y contexto (el de la conversación reanudada), antes del primer mensaje.
            let initialize = Control::Initialize { ready: confirmation.clone(), mode_revision: inner.mode_revision };
            self.control(&mut inner, claude_inbox_initialize(), Some(initialize));
            // La velocidad elegida no tiene opción de lanzamiento propia: se aplica igual que al cambiarla.
            if let Some(fast) = launch.fast { self.apply_settings(&mut inner, json!({ "fastMode": fast })); }
            self.refresh_settings(&mut inner);
            self.refresh_context(&mut inner);
            self.refresh_usage(&mut inner, true);
            self.reload_skills(&mut inner);
        }
        if let Some(confirmation) = confirmation { while_current(token, confirmation.wait()).await?.clone()?; }
        self.confirm_tools(&process, &prepared, token).await?;
        Ok(Some(process))
    }

    pub(super) fn running(&self, inner: &mut Inner) {
        self.dispatch(inner, BaseAction::Spawned);
        let _ = self.events.send(SessionEvent::Running);
    }

    /// Reúne las herramientas, la memoria y los permisos del chat, y con ellos el proceso que hay que lanzar.
    pub(super) async fn prepare(self: &Arc<Self>, launch: &Launch) -> Result<Prepared, Problem> {
        let Launch { token, options, branch, .. } = launch;
        let (backend, cwd, shell, args) = (&*self.backend, options.cwd.as_str(), options.shell.as_str(), options.args.as_deref());
        let (editing, peer_reply) = (branch.is_some(), options.peer_reply);

        // Las aplicaciones instaladas (se recuerdan por carpeta) deciden si hace falta su servidor.
        let available = while_current(token, self.launcher.detected_integrations(cwd)).await?;
        let wanted = apps_wanted(options.integrations, available);
        let access = options.desktop_enabled || options.a11y_enabled || !wanted.is_empty();
        let chosen = {
            let mut inner = self.lock();
            if !editing { inner.connecting = options.desktop_enabled; }
            let intent = inner.mode_intent.clone().filter(|_| access);
            if self.planning_only { Some("plan".to_string()) } else { intent.or_else(|| launch.mode.clone()) }
        };
        let chosen = chosen.as_deref();
        let mode = browser_mode(chosen, self.planning_only);

        let desktop = if options.desktop_enabled { Some(self.connect_desktop(launch, mode).await?) } else { None };
        let a11y = if options.a11y_enabled { while_current(token, accessibility_server(backend, mode, Some(&self.session_id))).await?.map(Some) } else { Ok(None) };
        let a11y = self.usable(a11y, shell);
        let apps = if wanted.is_empty() { Ok(None) } else { while_current(token, apps_server(backend, mode, cwd, &wanted)).await?.map(Some) };
        let apps = self.usable(apps, shell);

        let new_conversation = {
            let mut inner = self.lock();
            inner.apps_bound = apps.is_some();
            editing || inner.conversation_override
        };
        let profile_args = if self.planning_only || (access && chosen.is_some()) { claude_planning_args(args, escapes_as_windows(shell), new_conversation, !editing && peer_reply)? }
            else if new_conversation { without_conversation_args(args)? } else { args.map(str::to_string) };
        // Solo lo que este proceso tiene de verdad: accesibilidad, aplicaciones conectadas y las instaladas.
        let connected = ConnectedTools { available, a11y: a11y.is_some(), a11y_fast: false, apps: if apps.is_some() { wanted.clone() } else { Vec::new() } };
        let integrations = integration_context(options, connected);
        // La memoria de Trex: la carpeta del proyecto y lo global. Sin ella el chat arranca igual.
        let memory_revision = self.launcher.memory_setting_revision();
        let memory = if peer_reply && !editing { Some(MEMORY_OFF) } else { self.memory(token, cwd).await? };

        let choices = LaunchChoices {
            model: launch.model.as_deref(), effort: launch.effort.as_deref(), mode: chosen, integrations: integrations.clone(),
            role_policy: options.planning_instruction.as_deref().filter(|_| self.planning_only), memory: memory.as_ref(), shell: Some(shell),
        };
        let mut flags = claude_chat_flags(profile_args.as_deref(), launch.resume.as_deref(), &choices);
        self.lock().guidance = Guidance { integrations, appended: flags.iter().any(|flag| flag == "--append-system-prompt") };
        if editing && self.planning_only { flags = claude_planning_flags(&flags); }
        let restricted = chosen == Some("bypassPermissions") && has_option(profile_args.as_deref(), &["--restricted"]);
        if let Some(chosen) = chosen.filter(|chosen| access && CONFIRMED_MODES.contains(chosen) && !restricted) {
            if !flags.iter().any(|flag| flag == "--permission-mode") { flags.extend(["--permission-mode".into(), chosen.into()]); }
        }

        let team = match options.team.as_ref().filter(|_| !editing) {
            Some(team) => {
                let config = while_current(token, agent_team_mcp_config(backend, team)).await??;
                Some(browser_config_for_shell(&BrowserConfig { command: config.command, args: config.args }, shell))
            }
            None => None,
        };
        // El navegador de la persona (extensión de Trex): solo si lo activó en Ajustes.
        let chrome = if (editing || !peer_reply) && self.launcher.chrome_available() {
            let chat = ChromeChat { label: options.chat_label.as_deref(), cwd: Some(cwd) };
            while_current(token, self.launcher.connect_chrome(&self.session_id, chosen, self.planning_only, shell, chat)).await?
        } else { None };
        if peer_reply && !editing { flags.extend(["--strict-mcp-config", "--no-session-persistence", "--tools", "Read,Glob,Grep"].map(String::from)); }
        let images = if options.images && !self.planning_only && !peer_reply { self.images(token).await? } else { None };

        let agent = || json!({ "env": { "TREX_AURA_AGENT": "claude" } });
        let mut servers = Json::new();
        let mut add = |name: &str, value: Option<Value>| if let Some(value) = value { servers.insert(name.into(), value); };
        add(IMAGES_SERVER, images.as_ref().map(|(config, _)| server(&browser_config_for_shell(config, shell), json!({ "env": { "TREX_IMAGES_TOKEN": "${TREX_IMAGES_TOKEN}" } }))));
        add(CHROME_SERVER, chrome.as_ref().map(claude_chrome_server));
        add(DESKTOP_SERVER, desktop.as_ref().map(|config| server(config, agent())));
        add(A11Y_SERVER, a11y.as_ref().map(|config| server(config, agent())));
        add(APPS_SERVER, apps.as_ref().map(|config| server(config, Value::Null)));
        add(TEAM_SERVER, team.as_ref().map(|config| server(config, json!({ "timeout": 1_900_000 }))));
        if !servers.is_empty() { flags.extend(["--mcp-config".into(), json!({ "mcpServers": servers }).to_string()]); }
        if team.is_some() { flags.extend(["--allowedTools".into(), tool_names(TEAM_SERVER, &TEAM_TOOLS)]); }
        // Mirar en una aplicación no cambia nada: solo ejecutar código, abrir y deshacer piden permiso.
        if apps.is_some() { flags.extend(["--allowedTools".into(), tool_names(APPS_SERVER, &app_tools_for(&wanted).read)]); }
        if !editing && self.planning_only { flags = claude_planning_flags(&flags); }
        if let Some(Branch { point, session }) = branch {
            if let Some(point) = point { flags.extend(["--resume-session-at".into(), point.clone(), "--fork-session".into()]); }
            flags.extend(["--session-id".into(), session.clone()]);
        }

        let auto_compact = claude_auto_compact(options.auto_compact.as_ref(), args);
        {
            let mut inner = self.lock();
            still_wanted(token)?;
            inner.bound_mode = access.then_some(mode);
            inner.auto_compact_at = auto_compact;
        }
        let mut env: BTreeMap<String, String> = options.env.clone().unwrap_or_default();
        env.extend(claude_auto_compact_env(auto_compact));
        env.extend(chrome_env(chrome.as_ref()));
        env.extend(claude_memory_env(memory.as_ref()));
        if let Some((_, token)) = images { env.insert("TREX_IMAGES_TOKEN".into(), token); }
        if team.is_some() { env.insert("CLAUDE_AUTO_BACKGROUND_TASKS".into(), "0".into()); }
        let command = Some(trim(options.command.as_deref().unwrap_or(""))).filter(|command| !command.is_empty()).unwrap_or("claude");
        let request = json!({ "cwd": cwd, "command": command, "profileArgs": profile_args, "flags": flags, "shell": shell, "env": env });
        Ok(Prepared { request, access, desktop, mode, memory_revision })
    }

    async fn connect_desktop(&self, launch: &Launch, mode: BrowserMode) -> Result<BrowserConfig, Problem> {
        let Launch { token, options, .. } = launch;
        let config = while_current(token, trex_desktop_mcp_config(&*self.backend, mode, options.desktop_fast, options.desktop_assist)).await;
        let mut inner = self.lock();
        if inner.startup.as_ref() == Some(token) { inner.connecting = false; }
        Ok(browser_config_for_shell(&config??, &options.shell))
    }

    /// La pasarela lista para usar en esa consola, o un aviso de por qué el chat arranca sin ella.
    fn usable(&self, server: Result<Option<BrowserConfig>, String>, shell: &str) -> Option<BrowserConfig> {
        let config = server.unwrap_or_else(|warning| {
            self.notify(&mut self.lock(), Tone::Warn, warning);
            None
        });
        config.map(|config| browser_config_for_shell(&config, shell))
    }

    async fn memory(&self, token: &CancellationToken, project: &str) -> Result<Option<SessionMemory>, Problem> {
        if let Some(memory) = self.launcher.loaded_memory(project) { return Ok(Some(memory)); }
        // La carga sirve a todos los chats del proyecto: sigue aunque este arranque se cancele.
        let (launcher, project) = (self.launcher.clone(), project.to_string());
        while_current(token, run_now(async move { launcher.load_memory(&project).await })).await
    }

    /// El servidor de imágenes y su token. Sin él, el chat arranca igual y lo avisa.
    async fn images(&self, token: &CancellationToken) -> Result<Option<(BrowserConfig, String)>, Problem> {
        match while_current(token, image_bridge(&*self.backend, &self.session_id)).await? {
            Ok(bridge) => Ok(Some((BrowserConfig { command: bridge.command, args: bridge.args }, bridge.token))),
            Err(warning) => {
                self.notify(&mut self.lock(), Tone::Warn, warning);
                Ok(None)
            }
        }
    }
}

// --- El control de escritorio ------------------------------------------------------

impl ClaudeSession {
    /// Comprueba lo que Claude conectó antes de dejarle trabajar. Si no es lo esperado, cierra el proceso.
    pub(super) async fn confirm_tools(self: &Arc<Self>, process: &str, prepared: &Prepared, token: &CancellationToken) -> Result<(), Problem> {
        still_wanted(token)?;
        let Some(desktop) = &prepared.desktop else { return Ok(()) };
        let confirmed = self.confirm_desktop(process, prepared.mode, desktop, token).await;
        if confirmed.is_err() { let _ = self.backend.call("agent_kill", json!({ "id": process })).await; }
        confirmed
    }

    async fn confirm_desktop(self: &Arc<Self>, process: &str, mode: BrowserMode, expected: &BrowserConfig, token: &CancellationToken) -> Result<(), Problem> {
        let (deadline, mut silent) = (Instant::now() + DESKTOP_WAIT, false);
        while Instant::now() < deadline {
            let status = while_current(token, self.desktop_status(process)).await??;
            if !self.process.is_current(process) { return Err("La sesión de Claude ya no está activa.".into()); }
            silent = status.is_none();
            let Some(status) = status else { continue };
            let server = status.list("mcpServers").iter().filter_map(record).find(|server| server.text("name") == DESKTOP_SERVER);
            if server.is_some_and(|server| server.text("status") == "pending") {
                while_current(token, tokio::time::sleep(DESKTOP_RETRY)).await?;
                continue;
            }
            let confirmed = server.is_some_and(|server| desktop_confirmed(server, mode, expected));
            return if confirmed { Ok(()) } else { Err("Claude no confirmó las herramientas y permisos del control de computadora.".into()) };
        }
        Err(if silent { "Claude no respondió al comprobar el escritorio." } else { "Claude tardó demasiado en conectar el control de computadora." }.into())
    }

    /// Pregunta qué servidores conectó. Nada si no contesta a tiempo.
    async fn desktop_status(self: &Arc<Self>, process: &str) -> Result<Option<Json>, String> {
        let (id, (answer, answered)) = (self.local_id(), oneshot::channel());
        let written = {
            let mut inner = self.lock();
            inner.controls.insert(id.clone(), Control::DesktopStatus(answer));
            self.write(process, control_line(&id, &json!({ "subtype": "mcp_status" })))
        };
        let wait = async {
            tokio::select! {
                status = answered => status.ok().transpose(),
                Err(failure) = written => Err(failure.to_string()),
            }
        };
        let status = tokio::time::timeout(DESKTOP_ANSWER_WAIT, wait).await.unwrap_or(Ok(None));
        self.lock().controls.remove(&id);
        status
    }
}

// --- El historial ------------------------------------------------------------------

impl ClaudeSession {
    /// Enseña lo guardado de la conversación que se recupera. Llega aunque el chat deje de verse mientras se lee.
    pub(super) fn load_history(self: &Arc<Self>, inner: &Inner) {
        let Some(conversation) = inner.options.conversation_id.clone().filter(|id| !id.is_empty()) else { return };
        let (session, startup, config_dir) = (self.clone(), inner.startup.clone(), config_dir(&inner.options));
        tokio::spawn(async move {
            let entries = read_conversation(&*session.backend, &config_dir, &conversation).await;
            let mut inner = session.lock();
            if inner.startup != startup || startup.is_none_or(|startup| startup.is_cancelled()) { return; }
            let entries = match entries {
                Ok(entries) => entries,
                Err(failure) => return session.notify(&mut inner, Tone::Warn, format!("No se pudo mostrar el historial: {failure}")),
            };
            let root = session.subagents.root_id();
            if root.is_empty() || root == conversation {
                session.subagents.bind(&conversation);
                for entry in entries.iter().filter_map(record) { session.subagents.claude(entry, true); }
            }
            session.dispatch(&mut inner, ClaudeAction::History(&entries));
        });
    }

    pub(super) fn subagent_reader(self: &Arc<Self>) -> Reader {
        let session = Arc::downgrade(self);
        Arc::new(move |child, _| {
            let session = session.upgrade();
            run_now(async move {
                let (Some(session), Some(transcript)) = (session, child.transcript_id) else { return Ok(NativeHistoryPage::default()) };
                let root = session.subagents.root_id();
                let (config_dir, cwd) = { let options = &session.lock().options; (config_dir(options), options.cwd.clone()) };
                let entries = read_claude_subagent(&*session.backend, &config_dir, &cwd, &root, &transcript).await.map_err(|failure| failure.to_string())?;
                // Mientras se leía pudo empezar otra conversación.
                let entries = if root == session.subagents.root_id() { claude_transcript(&entries) } else { Vec::new() };
                Ok(NativeHistoryPage { entries, next_cursor: None })
            })
        })
    }
}
