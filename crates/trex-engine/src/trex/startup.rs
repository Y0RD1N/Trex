//! Arranque de Trex CLI: el proceso, lo que recibe y la conversación que abre. De `src/hooks/useTrexChat.ts`.
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::watch;

use super::protocol::{filled, parse_trex_models, PROTOCOL_VERSION};
use super::reducer::TrexAction;
use super::session::{Inner, Outcome, Ready, TrexSession, RECOVERY_NOTICE};
use crate::chat::references::FILE_SHARING_INSTRUCTIONS;
use crate::chat::tasks::task_instructions;
use crate::chat::{BaseAction, ModelInfo, Tone};
use crate::json::{Fields, Json};
use crate::launch::accessibility::{accessibility_keyboard, accessibility_server, accessibility_window_capture, A11Y_SERVER};
use crate::launch::api::{agent_team_mcp_config, message_queue_mcp_config, QueuePeer, TeamMcpConfig};
use crate::launch::auto_compact::{auto_compact_tokens, trex_auto_compact_settings};
use crate::launch::browser::{trex_cli_chrome_env, BrowserMode, ChromeChat, ChromeHttp};
use crate::launch::images::{image_bridge, ImageBridge};
use crate::launch::integrations::{assert_integration_restrictions, integration_context, integration_instructions, integration_restrictions, ConnectedTools};
use crate::launch::memory::memory_instructions;
use crate::queue::TREX_INBOX_INSTRUCTIONS;
use crate::session::{Provider, SessionEvent, SessionOptions};

/// Cómo llama el CLI a la conexión de coordinación, que ya tiene su propio aviso.
const COORDINATION_SERVER: &str = "trex_coordination";
const CANCELLED: &str = "Se canceló el arranque de Trex CLI.";
const REPLACED: &str = "La sesión se sustituyó durante el arranque.";

/// Un arranque en curso, con los datos que tenía el chat al pedirlo.
struct Start { generation: u64, options: SessionOptions }

impl Start {
    fn is_current(&self, inner: &Inner) -> bool { inner.mounted && inner.generation == self.generation }
}

/// Lo que se le ofrece a la conversación. Lo que falta no se pudo conectar o no se pidió.
#[derive(Default)]
struct Offer {
    images: Option<ImageBridge>,
    team: Option<TeamMcpConfig>,
    /// `true`, o un objeto con lo que tiene permitido.
    accessibility: Option<Value>,
    coordination: Option<Value>,
}

impl TrexSession {
    /// Arranca el proceso si no lo está ya, y devuelve cuándo se le puede hablar.
    pub(super) fn begin(self: &Arc<Self>, inner: &mut Inner) -> Ready {
        if !inner.mounted { return watch::channel(Some(Err("Se cerró la sesión.".into()))).1; }
        if let Some(ready) = &inner.ready { return ready.clone(); }
        inner.generation += 1;
        inner.reject_pending("La sesión de Trex CLI se está reiniciando.");
        // Lo que leyó de la cola un proceso anterior ya no lo puede confirmar.
        inner.receipts.clear();
        self.inbox_requests.clear();
        let start = Start { generation: inner.generation, options: inner.options.clone() };
        let (done, ready) = watch::channel(None);
        inner.ready = Some(ready.clone());
        let session = self.clone();
        tokio::spawn(async move {
            let outcome = session.open(&start).await;
            if let Err(message) = &outcome {
                let mut inner = session.lock();
                if inner.generation == start.generation {
                    inner.ready = None;
                    session.dispatch(&mut inner, BaseAction::SpawnFailed { message: message.clone() });
                }
            }
            done.send_replace(Some(outcome));
        });
        ready
    }

    fn check(&self, inner: &Inner, start: &Start, process: &str) -> Outcome {
        if start.is_current(inner) && self.process.is_current(process) { Ok(()) } else { Err(REPLACED.into()) }
    }

    async fn open(self: &Arc<Self>, start: &Start) -> Outcome {
        // La conversación recuperada sustituye al hilo: lo que haya que avisar va después de ella.
        let mut notices = Vec::new();
        let chrome = self.connect_browser(&start.options).await;
        let images = self.connect_images(&start.options, &mut notices).await;
        let process = self.launch(start, chrome.as_ref(), images.as_ref()).await?;

        let greeting = {
            let mut inner = self.lock();
            if !start.is_current(&inner) { return Err(CANCELLED.into()); }
            inner.process = Some(process.clone());
            self.request(&mut inner, &process, "initialize", json!({ "protocolVersion": PROTOCOL_VERSION, "client": "trex", "inbox": true }))
        };
        let (mut models, catalogue) = {
            let (mut inner, greeting) = self.answered(greeting).await;
            let greeting = greeting?;
            self.check(&inner, start, &process)?;
            if greeting.number("protocolVersion") != Some(PROTOCOL_VERSION as f64) { return Err("La versión de Trex CLI no es compatible con esta app.".into()); }
            (parse_trex_models(greeting.field("models")), self.request(&mut inner, &process, "models/list", json!({})))
        };
        {
            let (inner, catalogue) = self.answered(catalogue).await;
            self.check(&inner, start, &process)?;
            match catalogue {
                Ok(catalogue) => models = parse_trex_models(catalogue.field("models")),
                Err(reason) => notices.push(format!("No se pudo actualizar el catálogo: {reason}")),
            }
        }
        let offer = Offer { images, ..Offer::default() };
        self.open_conversation(start, &process, models, offer, notices).await
    }

    // --- El proceso ---------------------------------------------------------------

    /// El navegador de la persona: el CLI se conecta él mismo por HTTP con lo que recibe en su entorno. Con la función
    /// apagada no se pide nada.
    async fn connect_browser(&self, options: &SessionOptions) -> Option<ChromeHttp> {
        if options.peer_reply || !self.launcher.chrome_available() { return None; }
        let mode = self.lock().choices.mode.clone();
        let chat = ChromeChat { label: options.chat_label.as_deref(), cwd: Some(&options.cwd) };
        self.launcher.connect_chrome(&self.session_id, Some(&mode), self.planning_only, &options.shell, chat).await
    }

    async fn connect_images(&self, options: &SessionOptions, notices: &mut Vec<String>) -> Option<ImageBridge> {
        if !options.images || self.planning_only || options.peer_reply { return None; }
        image_bridge(&*self.backend, &self.session_id).await.map_err(|warning| notices.push(warning)).ok()
    }

    async fn launch(self: &Arc<Self>, start: &Start, chrome: Option<&ChromeHttp>, images: Option<&ImageBridge>) -> Outcome<String> {
        let options = &start.options;
        let mut extra = trex_cli_chrome_env(chrome);
        if let Some(images) = images { extra.insert("TREX_IMAGES_TOKEN".into(), images.token.clone()); }
        if options.desktop_enabled || options.a11y_enabled { extra.insert("TREX_AURA_AGENT".into(), "trex".into()); }
        let env = if extra.is_empty() { json!(options.env) } else {
            let mut env = options.env.clone().unwrap_or_default();
            env.extend(extra);
            json!(env)
        };
        if !start.is_current(&self.lock()) { return Err(CANCELLED.into()); }
        let request = json!({ "cwd": options.cwd, "command": options.command.as_deref().unwrap_or("trex-agent"), "profileArgs": options.args,
            "flags": ["app-server"], "shell": options.shell, "env": env });
        let process = self.process.spawn(request, self.event_handler()).await.map_err(|failure| failure.to_string())?;
        process.ok_or_else(|| CANCELLED.into())
    }

    // --- La conversación ----------------------------------------------------------

    async fn open_conversation(self: &Arc<Self>, start: &Start, process: &str, mut models: Vec<ModelInfo>, mut offer: Offer, mut notices: Vec<String>) -> Outcome {
        let (options, check) = (&start.options, || self.check(&self.lock(), start, process));
        if let Some(team) = &options.team {
            offer.team = Some(agent_team_mcp_config(&*self.backend, team).await.map_err(|failure| failure.to_string())?);
            check()?;
        }
        let available = self.launcher.detected_integrations(&options.cwd).await;
        check()?;
        // Experimental: donde no se puede usar, el chat sigue sin él y lo avisa.
        if options.a11y_enabled {
            match accessibility_server(&*self.backend, BrowserMode::Full, Some(&self.session_id)).await {
                Ok(server) => offer.accessibility = Some(accessibility_grant(&server.args, accessibility_keyboard(&server))),
                Err(warning) => notices.push(warning),
            }
            check()?;
        }
        // Sin coordinación el chat funciona igual.
        if !options.peer_reply {
            offer.coordination = self.coordination_server(options).await;
            if offer.coordination.is_none() { notices.push("La coordinación con las otras sesiones del proyecto no está disponible en este chat.".into()); }
            check()?;
        }
        // Se anuncian solo las aplicaciones instaladas; las restricciones siguen a las preferencias.
        let tools = integration_context(options, ConnectedTools { available, a11y: offer.accessibility.is_some(), ..ConnectedTools::default() });
        let memory = if offer.coordination.is_some() { self.launcher.load_memory(&options.cwd).await } else { None };
        let instructions = [FILE_SHARING_INSTRUCTIONS.to_string(), TREX_INBOX_INSTRUCTIONS.into(), task_instructions(Provider::Trex),
            integration_instructions(Provider::Trex, &tools), memory_instructions(memory.as_ref())];
        let instructions = instructions.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");

        let reply = {
            let mut inner = self.lock();
            let params = self.conversation_params(&mut inner, options, &offer, instructions);
            self.request(&mut inner, process, "session/start", params)
        };
        let (mut inner, result) = self.answered(reply).await;
        let result = result?;
        self.check(&inner, start, process)?;
        self.confirm(options, &offer, &result, &mut notices)?;

        let conversation = result.text("sessionId").to_string();
        inner.conversation = Some(conversation.clone());
        if conversation.is_empty() { return Err("Trex CLI no devolvió el identificador de conversación.".into()); }
        self.process.terminals().bind(&conversation);
        inner.recovery = result.flag("recoveryRequired");
        inner.supports_compact = result.field("contextManagement").is_object() || result.field("contextManagement").is_array();
        // La accesibilidad y la coordinación ya tienen sus avisos.
        let unavailable: Vec<&str> = result.list("unavailableMcpServers").iter().filter_map(Value::as_str)
            .filter(|server| ![A11Y_SERVER, COORDINATION_SERVER].contains(server)).collect();
        if !unavailable.is_empty() { notices.push(format!("No se pudieron conectar algunos servidores MCP: {}.", unavailable.join(", "))); }
        if let Some(model) = result.field("model").as_str().filter(|model| !models.iter().any(|known| known.value == *model)) {
            models.insert(0, ModelInfo { value: model.into(), resolved_model: model.into(), display_name: model.into(),
                description: "Modelo configurado en el perfil".into(), featured: true, ..ModelInfo::default() });
        }
        self.dispatch(&mut inner, TrexAction::Ready { result: &result, models });
        for notice in notices { self.notify(&mut inner, Tone::Warn, notice); }
        if inner.recovery { self.notify(&mut inner, Tone::Warn, RECOVERY_NOTICE); }
        let _ = self.events.send(SessionEvent::Running);
        Ok(())
    }

    /// `trex_peers`, `trex_claim` y las demás herramientas de Trex, con la misma identidad que este chat tiene en el proyecto.
    async fn coordination_server(&self, options: &SessionOptions) -> Option<Value> {
        let session = options.queue_id.as_ref().unwrap_or(&options.session_id).clone();
        let peer = QueuePeer { session, project: options.cwd.clone(), requests: options.project_requests };
        let config = message_queue_mcp_config(&*self.backend, &peer.session, false, Some(&peer), true).await.ok()?;
        let (command, args) = (config.field("mcp_servers.trex_inbox.command"), config.field("mcp_servers.trex_inbox.args"));
        let valid = command.is_string() && args.as_array().is_some_and(|args| args.iter().all(Value::is_string));
        valid.then(|| json!({ "command": command, "args": args }))
    }

    /// Lo que recibe la conversación. El modo, el modelo y el esfuerzo son los elegidos ahora, no al pedir el arranque.
    fn conversation_params(&self, inner: &mut Inner, options: &SessionOptions, offer: &Offer, instructions: String) -> Value {
        inner.auto_compact_at = auto_compact_tokens(options.auto_compact.as_ref(), Provider::Trex);
        let mut settings = match integration_restrictions(options.integrations) { Value::Object(settings) => settings, _ => Json::new() };
        settings.extend(trex_auto_compact_settings(inner.auto_compact_at));
        if options.peer_reply { settings.insert("mcpServers".into(), json!([])); }

        let choices = &inner.choices;
        let mut params = json!({ "cwd": options.cwd, "mode": choices.mode, "model": choices.model, "effort": choices.effort, "conversationId": inner.conversation,
            "instructions": instructions });
        if let Some(role) = filled(&options.planning_instruction) { params["roleInstructions"] = json!(role); }
        if let Some(images) = &offer.images { params["imageServer"] = json!({ "command": images.command, "args": images.args }); }
        params["settings"] = Value::Object(settings);
        params["desktopEnabled"] = json!(options.desktop_enabled);
        if options.desktop_enabled && options.desktop_fast { (params["desktopFast"], params["desktopAssist"]) = (json!(true), json!(options.desktop_assist)); }
        if let Some(accessibility) = &offer.accessibility { params["accessibility"] = accessibility.clone(); }
        if let Some(team) = &offer.team { params["team"] = json!({ "command": team.command, "args": team.call_args }); }
        if let Some(coordination) = &offer.coordination { params["coordination"] = coordination.clone(); }
        params
    }

    /// Comprueba que el CLI aplicó lo que se le pidió. Una versión anterior que ignora un extra solo deja un aviso; si no
    /// confirma una restricción o unas instrucciones, el chat no arranca.
    fn confirm(&self, options: &SessionOptions, offer: &Offer, result: &Value, notices: &mut Vec<String>) -> Outcome {
        let fast = options.desktop_enabled && options.desktop_fast;
        let accessible = result.field("accessibilityEnabled");
        let coordinated = result.field("coordinationEnabled");
        let window_scope = offer.accessibility.as_ref().is_some_and(|grant| !grant.field("windowScope").is_null());
        let mut warn = |missing: bool, text: &str| if missing { notices.push(text.into()); };
        let require = |confirmed: bool, text: &str| if confirmed { Ok(()) } else { Err(text.to_string()) };

        assert_integration_restrictions(result, options.integrations)?;
        require(result.flag("instructionsApplied"), "Trex CLI no confirmó las instrucciones de las herramientas. Actualiza el CLI antes de iniciar esta conversación.")?;
        warn(fast && options.desktop_assist && !result.flag("desktopAssist"), "Actualiza Trex CLI para activar la percepción local del escritorio.");
        warn(offer.images.is_some() && result.get("imagesEnabled").is_none(), "Actualiza Trex CLI para usar las herramientas de imágenes en este chat.");
        warn(fast && !result.flag("desktopFast"), "Actualiza Trex CLI para usar el modo rápido. Este chat usa la velocidad normal.");
        require(!options.desktop_enabled || result.flag("desktopEnabled"), "Este Trex CLI no confirmó el control de computadora. Actualiza el CLI antes de activarlo.")?;
        require(!window_scope || accessible != &json!(true) || result.flag("accessibilityWindowScope"),
            "Trex CLI no confirmó la selección de ventanas de este chat. Actualiza el CLI antes de iniciar la conversación.")?;
        warn(offer.accessibility.is_some() && accessible != &json!(true), if accessible == &json!(false) {
            "El control por accesibilidad (experimental) no pudo conectarse; el chat sigue sin él."
        } else { "Este Trex CLI no reconoce el control por accesibilidad (experimental). Actualízalo para usarlo." });
        warn(offer.coordination.is_some() && coordinated != &json!(true), if coordinated == &json!(false) {
            "No se pudo conectar la coordinación con las otras sesiones del proyecto; el chat sigue sin ella."
        } else { "Este Trex CLI no reconoce la coordinación entre sesiones. Actualízalo para usarla." });
        require(!self.planning_only || result.text("mode") == "plan", "Trex CLI no confirmó el modo de planificación de solo lectura.")?;
        require(offer.team.is_none() || result.flag("teamEnabled"), "Este Trex CLI no confirmó la delegación. Actualiza el CLI antes de usarlo como agente principal.")?;
        require(filled(&options.planning_instruction).is_none() || result.flag("rolePolicyApplied"),
            "Este Trex CLI no confirmó las instrucciones de la función. Actualiza el CLI antes de iniciar el equipo.")
    }
}

/// Lo que se le permite al control por accesibilidad. El motor lo arranca el propio CLI: solo necesita saber esto.
fn accessibility_grant(args: &[String], keyboard: bool) -> Value {
    let mut grant = Json::new();
    if args.iter().any(|arg| arg == "--fast") { grant.insert("fast".into(), json!(true)); }
    if keyboard { grant.insert("keyboard".into(), json!(true)); }
    if accessibility_window_capture(&json!(args)) { grant.insert("windowCapture".into(), json!(true)); }
    let scope = args.iter().position(|arg| arg == "--window-scope").and_then(|at| args.get(at + 1)).filter(|scope| !scope.is_empty());
    if let Some(scope) = scope { grant.insert("windowScope".into(), json!(scope)); }
    if grant.is_empty() { json!(true) } else { Value::Object(grant) }
}
