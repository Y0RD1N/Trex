//! Arranque de Antigravity: la conexión, sus herramientas y la conversación; también instalarlo e iniciar sesión. De
//! `src/hooks/useAntigravityChat.ts`.
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};

use super::connection::{Connection, Problem, AUTH_REQUIRED};
use super::protocol::{acp_configs, acp_mcp_server, acp_modes, antigravity_tier, effort_config, model_config};
use super::reducer::AntigravityAction;
use super::session::{AntigravitySession, Choice, Inner, Later, Missing};
use super::usage::UsageReader;
use crate::chat::{BaseAction, Tone};
use crate::json::Fields;
use crate::launch::accessibility::{accessibility_server, A11Y_SERVER};
use crate::launch::api::{call, message_queue_mcp_config, trex_desktop_mcp_config, QueuePeer};
use crate::launch::apps::{apps_server, apps_wanted, APPS_SERVER};
use crate::launch::browser::{BrowserConfig, BrowserMode, ChromeChat, CHROME_SERVER, CHROME_TOKEN_ENV};
use crate::launch::images::image_bridge;
use crate::launch::integrations::ConnectedTools;
use crate::launch::profiles::valid_acp_id;
use crate::process::run_now;
use crate::queue::message_queue_id;
use crate::session::{SessionEvent, SessionOptions};
use crate::text::{script_regex, trim};

/// Iniciar sesión pasa por el navegador de la persona.
const LOGIN_LIMIT: Duration = Duration::from_secs(600);

/// Un arranque en curso, con los datos que tenía el chat al pedirlo. `connected`: la conexión ya estaba abierta y vale.
struct Start { generation: u64, options: SessionOptions, opening: Arc<Connection>, connected: bool }

fn filled(value: &Option<String>) -> Option<&str> { value.as_deref().filter(|value| !value.is_empty()) }

/// El último contexto de Trex que repite un historial.
fn replayed_context(text: &str) -> Option<String> {
    static CONTEXT: LazyLock<Regex> = LazyLock::new(|| script_regex(r"<trex_context>\n[\s\S]*?\n</trex_context>"));
    CONTEXT.find_iter(text).last().map(|found| found.as_str().to_string())
}

/// Lo que hay que hacer para que la próxima vez arranque, si el fallo lo dice.
fn missing(problem: &Problem) -> Option<Missing> {
    static LOGIN: LazyLock<Regex> = LazyLock::new(|| script_regex("(?i)auth|login|sign.?in|autentic"));
    match problem {
        problem if problem.to_string().contains("componente ACP oficial") => Some(Missing::Runtime),
        Problem::Rejected { code, message } if *code == AUTH_REQUIRED || LOGIN.is_match(message) => Some(Missing::Login),
        _ => None,
    }
}

impl AntigravitySession {
    /// Conecta y abre la conversación, si no se hizo ya o se está haciendo.
    pub(super) fn begin(self: &Arc<Self>, inner: &mut Inner) -> Later<Result<(), Problem>> {
        if let Some(startup) = &inner.startup { return startup.clone(); }
        let connected = inner.connection.clone();
        let opening = connected.clone().unwrap_or_else(|| {
            (inner.reader, inner.tier) = (UsageReader::default(), None);
            inner.early.clear();
            inner.opening.insert(Connection::new(self.backend.clone())).clone()
        });
        let start = Start { generation: inner.generation, options: inner.options.clone(), opening, connected: connected.is_some() };
        let (done, startup) = Later::pending();
        inner.startup = Some(startup.clone());
        let session = self.clone();
        tokio::spawn(async move {
            let started = session.launch(&start).await;
            if let Err(problem) = &started {
                let mut inner = session.lock();
                if inner.is_current(start.generation) {
                    inner.startup = None;
                    if let Some(missing) = missing(problem) { session.set_missing(&mut inner, missing); }
                    session.dispatch(&mut inner, BaseAction::SpawnFailed { message: problem.to_string() });
                }
            }
            done.send_replace(Some(started));
        });
        startup
    }

    async fn launch(self: &Arc<Self>, start: &Start) -> Result<(), Problem> {
        let options = &start.options;
        if options.planning_only || options.team.is_some() {
            return Err("Antigravity todavía no está habilitado como planificador ni coordinador de equipos: sus restricciones de solo lectura requieren validación.".into());
        }
        if !trim(options.args.as_deref().unwrap_or("")).is_empty() {
            return Err("Los argumentos de agy no se aplican al servidor ACP. Usa un perfil Antigravity sin argumentos y elige el modelo dentro del chat.".into());
        }
        let connection = self.connect(start).await?;
        let servers = self.connect_tools(start).await?;
        self.open_conversation(start, &connection, servers).await
    }

    /// La conexión que ya había o la que se acaba de crear para este arranque.
    async fn connect(self: &Arc<Self>, start: &Start) -> Result<Arc<Connection>, Problem> {
        let (options, opening) = (&start.options, start.opening.clone());
        if start.connected { return Ok(opening); }
        let (session, generation) = (self.clone(), start.generation);
        let home = options.env.as_ref().and_then(|env| env.get("GEMINI_HOME")).map_or("", String::as_str);
        let command = options.command.as_deref().unwrap_or("antigravity-acp");
        opening.open(command, home, &options.cwd, true, Box::new(move |incoming| session.receive(generation, incoming))).await?;
        let current = {
            let mut inner = self.lock();
            let current = inner.is_current(generation);
            if current { inner.connection = Some(opening.clone()); }
            current
        };
        if current { return Ok(opening); }
        opening.close().await;
        Err("La conexión se sustituyó.".into())
    }

    /// Los servidores de herramientas del chat. Los opcionales que fallan se avisan y no impiden arrancar.
    async fn connect_tools(self: &Arc<Self>, start: &Start) -> Result<Vec<Value>, Problem> {
        let (options, backend, cwd) = (&start.options, &*self.backend, start.options.cwd.as_str());
        let warn = |warning: &String| self.notify(&mut self.lock(), Tone::Warn, warning.as_str());
        // Aquí no hay un modo de solo lectura (no arranca como planificador), así que las pasarelas van completas.
        let full = BrowserMode::Full;
        let detection = {
            let (launcher, cwd) = (self.launcher.clone(), cwd.to_string());
            run_now(async move { launcher.detected_integrations(&cwd).await })
        };
        let a11y = if options.a11y_enabled { accessibility_server(backend, full, Some(&options.session_id)).await.inspect_err(warn).ok() } else { None };
        let available = detection.await;
        let wanted = apps_wanted(options.integrations, available);
        let apps = if wanted.is_empty() { None } else { apps_server(backend, full, cwd, &wanted).await.inspect_err(warn).ok() };
        self.lock().tools = ConnectedTools {
            available, a11y: a11y.is_some(), a11y_fast: a11y.as_ref().is_some_and(|server| server.args.iter().any(|arg| arg == "--fast")),
            apps: if apps.is_some() { wanted } else { Vec::new() },
        };
        let id = options.queue_id.as_ref().unwrap_or(&options.session_id);
        let peer = QueuePeer { session: id.clone(), project: cwd.into(), requests: options.project_requests };
        let inbox = message_queue_mcp_config(backend, &message_queue_id(id), true, Some(&peer), false).await?;
        // El resumen de la memoria de Trex viaja en el contexto; sin él, el chat sigue igual.
        self.launcher.load_memory(cwd).await;
        let chrome = if self.launcher.chrome_available() {
            let chat = ChromeChat { label: options.chat_label.as_deref(), cwd: Some(cwd) };
            self.launcher.connect_chrome_stdio(&options.session_id, None, false, "", chat).await
        } else { None };
        let images = if options.images && !options.peer_reply { image_bridge(backend, &options.session_id).await.inspect_err(warn).ok() } else { None };

        let mut servers = Vec::new();
        if let Some(chrome) = chrome {
            servers.push(acp_mcp_server(CHROME_SERVER, &BrowserConfig { command: chrome.command, args: chrome.args }, &[(CHROME_TOKEN_ENV, &chrome.token)])?);
        }
        let args = inbox.list("mcp_servers.trex_inbox.args").iter().map(|arg| crate::json::text(arg).to_string()).collect();
        servers.push(acp_mcp_server("trex_inbox", &BrowserConfig { command: inbox.text("mcp_servers.trex_inbox.command").into(), args }, &[])?);
        if let Some(images) = images {
            servers.push(acp_mcp_server("trex_images", &BrowserConfig { command: images.command, args: images.args }, &[("TREX_IMAGES_TOKEN", &images.token)])?);
        }
        let agent = [("TREX_AURA_AGENT", "antigravity")];
        if options.desktop_enabled {
            servers.push(acp_mcp_server("trex_desktop", &trex_desktop_mcp_config(backend, full, options.desktop_fast, options.desktop_assist).await?, &agent)?);
        }
        if let Some(a11y) = a11y { servers.push(acp_mcp_server(A11Y_SERVER, &a11y, &agent)?); }
        if let Some(apps) = apps { servers.push(acp_mcp_server(APPS_SERVER, &apps, &[])?); }
        Ok(servers)
    }

    /// Crea la conversación o recupera la que tenía el chat, y le aplica el modelo, el esfuerzo y el modo elegidos.
    async fn open_conversation(self: &Arc<Self>, start: &Start, connection: &Arc<Connection>, servers: Vec<Value>) -> Result<(), Problem> {
        let mut params = json!({ "cwd": start.options.cwd, "mcpServers": servers });
        let (saved, reply) = {
            let mut inner = self.lock();
            if !inner.is_current(start.generation) { return Err("Se canceló la conexión.".into()); }
            let saved = inner.conversation.clone().filter(|id| !id.is_empty());
            if saved.is_some() && !connection.capabilities().flag("loadSession") {
                return Err("Este componente no permite recuperar el historial. La conversación se conserva.".into());
            }
            (inner.session, inner.replay) = (saved.clone(), saved.is_some());
            inner.replayed_text.clear();
            let method = match &saved {
                Some(id) => {
                    self.subagents.bind(id);
                    self.subagents.disconnected();
                    self.dispatch(&mut inner, AntigravityAction::HistoryStart { session: id });
                    params["sessionId"] = json!(id);
                    "session/load"
                }
                None => "session/new",
            };
            (saved, connection.ask(method, params))
        };

        let (choice, modes, current_mode) = {
            let (mut inner, answer) = self.answered(reply).await;
            inner.replay = false;
            let result = answer.inspect_err(|_| self.subagents.disconnected())?;
            if !inner.is_current(start.generation) { return Err("La sesión se sustituyó.".into()); }
            let history = saved.is_some();
            let id = saved.unwrap_or_else(|| result.text("sessionId").into());
            if !valid_acp_id(&id) { return Err("Antigravity no devolvió un identificador de conversación válido.".into()); }
            (inner.session, inner.conversation) = (Some(id.clone()), Some(id.clone()));
            self.subagents.bind(&id);
            // Una conversación nueva recibe el contexto con su primer mensaje. Una recuperada, solo si no lo lleva ya.
            let replayed = std::mem::take(&mut inner.replayed_text);
            inner.context_sent = if history { replayed_context(&replayed).map(|text| (id.clone(), text)) } else { None };
            inner.tier = antigravity_tier(&result);
            inner.configs = acp_configs(result.field("configOptions"));
            inner.modes = acp_modes(result.field("modes"));
            self.dispatch(&mut inner, AntigravityAction::Ready { session: &id, result: &result, history });
            for (session, update) in std::mem::take(&mut inner.early) { self.update(&mut inner, &session, &Value::Object(update)); }
            self.set_missing(&mut inner, Missing::Nothing);
            let modes: Vec<String> = inner.modes.iter().map(|mode| mode.value.clone()).collect();
            (self.pending_model(&inner)?, modes, result.field("modes").text("currentModeId").to_string())
        };
        if let Some(asked) = choice { self.confirm(asked).await?; }
        let effort = {
            let inner = self.lock();
            let wanted = filled(&inner.choices.effort).filter(|effort| effort_config(&inner.configs).is_none_or(|config| config.current != *effort));
            wanted.map(|effort| self.ask(&inner, Choice::Effort, effort)).transpose()?
        };
        if let Some(asked) = effort { self.confirm(asked).await?; }
        let mode = {
            let inner = self.lock();
            filled(&inner.choices.mode).filter(|mode| *mode != current_mode && modes.iter().any(|known| known == mode)).map(str::to_string)
                .map(|mode| (connection.ask("session/set_mode", json!({ "sessionId": inner.session, "modeId": mode })), mode))
        };
        if let Some((reply, mode)) = mode {
            let (mut inner, answer) = self.answered(reply).await;
            answer?;
            self.dispatch(&mut inner, BaseAction::Mode(mode));
        }
        let _ = self.events.send(SessionEvent::Running);
        Ok(())
    }

    fn pending_model(&self, inner: &Inner) -> Result<Option<super::session::Asked>, Problem> {
        let wanted = filled(&inner.choices.model).filter(|model| model_config(&inner.configs).is_none_or(|config| config.current != *model));
        wanted.map(|model| self.ask(inner, Choice::Model, model)).transpose()
    }
}

// --- Reconectar, instalar e iniciar sesión -----------------------------------------

impl AntigravitySession {
    /// Vuelve a empezar con otro proceso y la misma conversación, si no hay una respuesta en curso.
    pub(super) fn restart(self: &Arc<Self>, inner: &mut Inner) -> Option<Later<Result<(), Problem>>> {
        if inner.active.is_none() { return Some(self.reconnect(inner)); }
        self.notify(inner, Tone::Info, "Detén la respuesta antes de reconectar Antigravity.");
        None
    }

    pub(super) fn reconnect(self: &Arc<Self>, inner: &mut Inner) -> Later<Result<(), Problem>> {
        self.subagents.disconnected();
        inner.generation += 1;
        let cards: Vec<String> = inner.approvals.iter().map(|approval| approval.card.clone()).collect();
        for id in cards { self.dispatch(inner, BaseAction::Answer { id, allowed: false }); }
        inner.cancel_approvals(true);
        if let Some(opening) = &inner.opening { drop(opening.close()); }
        (inner.connection, inner.startup, inner.session) = (None, None, None);
        self.dispatch(inner, BaseAction::Spawned);
        inner.usage.error = None;
        self.begin(inner)
    }

    pub(super) async fn install(self: &Arc<Self>) -> Result<(), Problem> {
        let _: Value = call(&*self.backend, "antigravity_install", json!({})).await?;
        let restarting = self.restart(&mut self.lock());
        match restarting { Some(restarting) => restarting.wait().await.unwrap_or(Ok(())), None => Ok(()) }
    }

    pub(super) async fn log_in(self: &Arc<Self>, connection: Arc<Connection>, method: &str) -> Result<(), Problem> {
        let startup = {
            let (mut inner, answer) = self.answered(connection.issue("authenticate", json!({ "methodId": method }), Some(LOGIN_LIMIT)).0).await;
            answer?;
            inner.startup = None;
            self.begin(&mut inner)
        };
        startup.wait().await.unwrap_or(Ok(()))
    }
}
