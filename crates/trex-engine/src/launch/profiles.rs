//! Perfiles, conversaciones guardadas y catálogo de modelos de cada cuenta. De `src/profiles.ts`,
//! `src/profileModels.ts` y `src/conversations.ts`.
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use super::api::call;
use super::Launcher;
use crate::backend::{Backend, Failure};
use crate::chat::ModelInfo;
use crate::config::{Conversation, LaunchMode, LauncherProfile, PersistedTab, SessionLaunch, Settings, TabKind};
use crate::json::{list, Fields};
use crate::session::Provider;
use crate::text::{is_space, len16, trim, SPACE};

/// El nombre de un asistente tal como lo lee la persona.
pub fn provider_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
        Provider::Trex => "Trex CLI",
        Provider::Antigravity => "Antigravity",
    }
}

// --- Perfiles -----------------------------------------------------------------

/// El perfil de Trex CLI que piden los argumentos (`--profile`), o el nombre del perfil si no lo dicen.
pub fn trex_profile_name(profile: &LauncherProfile) -> String {
    let (mut words, mut word, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    for letter in profile.args.chars() {
        match quote {
            Some(open) if letter == open => quote = None,
            Some(_) => word.push(letter),
            None if letter == '\'' || letter == '"' => (quote, started) = (Some(letter), true),
            None if is_space(letter) => if std::mem::take(&mut started) { words.push(std::mem::take(&mut word)); },
            None => { word.push(letter); started = true; }
        }
    }
    if quote.is_some() { return profile.name.clone(); }
    if started { words.push(word); }
    let named = words.iter().enumerate().find_map(|(at, word)| match word.strip_prefix("--profile=") {
        Some(name) => Some(name),
        None if word == "--profile" => words.get(at + 1).map(String::as_str).filter(|name| !name.is_empty()),
        None => None,
    });
    named.filter(|name| !name.is_empty()).unwrap_or(&profile.name).to_string()
}

/// Un perfil con lo que trae de fábrica su asistente.
fn stock_profile(id: &str, provider: Provider, command: &str) -> LauncherProfile {
    LauncherProfile { id: id.into(), name: provider_label(provider).into(), provider, command: command.into(), args: String::new(), shell: String::new(),
        launch_mode: LaunchMode::Arg, config_dir: String::new() }
}

fn default_command(provider: Provider) -> &'static str {
    match provider { Provider::Antigravity => "antigravity-acp", Provider::Trex => "trex-agent", other => other.name() }
}

fn legacy_claude(settings: &Settings) -> LauncherProfile {
    let command = Some(trim(&settings.claude_command)).filter(|command| !command.is_empty()).unwrap_or("claude");
    LauncherProfile { args: settings.claude_args.clone(), launch_mode: settings.launch_mode, ..stock_profile("claude-default", Provider::Claude, command) }
}

pub fn initial_profiles(settings: &Settings) -> Vec<LauncherProfile> { vec![legacy_claude(settings), stock_profile("codex-default", Provider::Codex, "codex")] }

/// Solo las instalaciones antiguas sin perfiles se migran al comando de Claude anterior.
pub fn normalize_profiles(raw: &Value, legacy: &Settings) -> Vec<LauncherProfile> {
    let mut ids = HashSet::new();
    let profiles: Vec<LauncherProfile> = list(raw).iter().filter_map(|entry| {
        let id = entry.text("id");
        let provider = Provider::ALL.into_iter().find(|provider| provider.name() == entry.text("provider"));
        if trim(id).is_empty() || ids.contains(id) { return None; }
        let provider = provider?;
        ids.insert(id);
        let filled = |key: &str, fallback: &str| match trim(entry.text(key)) { "" => fallback, value => value }.to_string();
        Some(LauncherProfile { id: id.into(), provider, name: filled("name", provider_label(provider)), command: filled("command", default_command(provider)),
            args: entry.text("args").into(), shell: entry.text("shell").into(), launch_mode: launch_mode(entry), config_dir: filled("configDir", "") })
    }).collect();
    if profiles.is_empty() { initial_profiles(legacy) } else { profiles }
}

fn launch_mode(entry: &impl Fields) -> LaunchMode { if entry.text("launchMode") == "inject" { LaunchMode::Inject } else { LaunchMode::Arg } }

pub fn default_profile(settings: &Settings) -> &LauncherProfile {
    static FALLBACK: LazyLock<LauncherProfile> = LazyLock::new(|| stock_profile("claude-default", Provider::Claude, "claude"));
    settings.profiles.iter().find(|profile| profile.id == settings.default_profile_id).or(settings.profiles.first()).unwrap_or(&FALLBACK)
}

/// La elección opcional del instalador nunca elimina la configuración de una cuenta.
pub fn profiles_for_installation(settings: &Settings, trex_installed: bool) -> Vec<LauncherProfile> {
    let profiles: Vec<LauncherProfile> = settings.profiles.iter().filter(|profile| trex_installed || profile.provider != Provider::Trex).cloned().collect();
    if profiles.is_empty() { initial_profiles(settings) } else { profiles }
}

/// La variable con la que cada asistente cambia de carpeta y, con ella, de cuenta.
pub(super) fn account_variable(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "CLAUDE_CONFIG_DIR",
        Provider::Codex => "CODEX_HOME",
        Provider::Trex => "TREX_HOME",
        Provider::Antigravity => "GEMINI_HOME",
    }
}

/// Con qué se lanza un perfil; sin él, una terminal limpia.
pub fn launch_for_profile(settings: &Settings, profile: Option<&LauncherProfile>) -> SessionLaunch {
    let Some(profile) = profile else { return SessionLaunch { shell: settings.shell.clone(), ..SessionLaunch::default() } };
    let filled = |value: &str| Some(trim(value).to_string()).filter(|value| !value.is_empty());
    SessionLaunch {
        profile_id: Some(profile.id.clone()),
        profile_name: Some(profile.name.clone()),
        command: filled(&profile.command),
        args: filled(&profile.args),
        shell: if profile.shell.is_empty() { &settings.shell } else { &profile.shell }.clone(),
        launch_mode: profile.launch_mode,
        env: filled(&profile.config_dir).map(|dir| BTreeMap::from([(account_variable(profile.provider).to_string(), dir)])),
    }
}

/// Conserva el comando original aunque después se renombre o elimine su perfil.
pub fn restore_launch(tab: &PersistedTab, settings: &Settings) -> SessionLaunch {
    if let Some(launch) = &tab.launch { return launch.clone(); }
    let Some(provider) = tab.kind.provider().filter(|provider| *provider != Provider::Claude || settings.auto_run_claude) else {
        return launch_for_profile(settings, None);
    };
    let saved = settings.profiles.iter().find(|profile| profile.provider == provider);
    let profile = match (provider, saved) {
        // Las pestañas antiguas de Claude conservan los ajustes antiguos, aunque el predeterminado sea Codex.
        (Provider::Claude, _) => LauncherProfile { id: saved.map_or("claude-default", |profile| &profile.id).into(), ..legacy_claude(settings) },
        (_, Some(profile)) => profile.clone(),
        (Provider::Codex, None) => stock_profile("codex-default", provider, "codex"),
        (Provider::Trex, None) => LauncherProfile { name: "TREX1".into(), args: "--profile TREX1".into(), ..stock_profile("trex-default", provider, "trex-agent") },
        (Provider::Antigravity, None) => stock_profile("antigravity-default", provider, "antigravity-acp"),
    };
    launch_for_profile(settings, Some(&profile))
}

/// Un lanzamiento guardado, si está completo. Nunca se sustituye en silencio por el de otra cuenta.
pub fn normalize_launch(raw: &Value, kind: TabKind) -> Option<SessionLaunch> {
    let saved = |key: &str| raw.field(key).as_str().map(str::to_string);
    let shell = saved("shell")?;
    let command = saved("command").filter(|_| kind != TabKind::Shell);
    if kind != TabKind::Shell && trim(command.as_deref().unwrap_or("")).is_empty() { return None; }
    let variable = |name: &str| !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
    let env: BTreeMap<String, String> = raw.record("env").into_iter().flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str().filter(|_| variable(name))?.to_string()))).collect();
    Some(SessionLaunch { profile_id: saved("profileId"), profile_name: saved("profileName"), command, args: saved("args"), shell, launch_mode: launch_mode(raw),
        env: Some(env).filter(|env| !env.is_empty()) })
}

/// Por qué no se pueden guardar estos perfiles, dicho a la persona.
pub fn profiles_error(profiles: &[LauncherProfile]) -> Option<String> {
    static FULL_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(/|~[\\/]|[A-Za-z]:[\\/]|\\\\)").unwrap());
    if profiles.is_empty() { return Some("Añade al menos un perfil.".into()); }
    for LauncherProfile { name, provider, command, args, config_dir, .. } in profiles {
        if trim(name).is_empty() { return Some("Todos los perfiles necesitan un nombre.".into()); }
        if trim(command).is_empty() { return Some(format!("Escribe el comando de «{name}».")); }
        if *provider == Provider::Antigravity && !trim(args).is_empty() {
            return Some(format!("Deja vacíos los argumentos de «{name}»: el chat usa el servidor oficial y el modelo se elige dentro de la conversación."));
        }
        if [command, args, config_dir].iter().any(|value| value.contains(['\r', '\n', '\0'])) {
            return Some(format!("Revisa los campos de «{name}»: deben ocupar una sola línea."));
        }
        if !trim(config_dir).is_empty() && !FULL_PATH.is_match(trim(config_dir)) {
            return Some(format!("La carpeta de «{name}» debe ser una ruta completa o empezar por ~/."));
        }
    }
    let names: HashSet<String> = profiles.iter().map(|profile| trim(&profile.name).to_lowercase()).collect();
    (names.len() < profiles.len()).then(|| "Usa nombres distintos para reconocer cada perfil.".into())
}

// --- Conversaciones guardadas -------------------------------------------------

/// El id de una conversación de Claude Code o de Codex: un UUID.
pub fn valid_conversation_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(at, byte)| if matches!(at, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() })
}

/// El de una conversación de ese asistente.
pub fn valid_conversation(provider: Provider, id: &str) -> bool { if provider == Provider::Antigravity { valid_acp_id(id) } else { valid_conversation_id(id) } }

/// El de una conversación de Antigravity, que elige el asistente.
pub fn valid_acp_id(id: &str) -> bool { !id.is_empty() && len16(id) <= 512 && !id.bytes().any(|byte| byte.is_ascii_control()) }

/// El perfil se puede abrir en una conversación elegida por Trex: no elige ya la suya ni ejecuta un modo distinto.
pub fn can_resume(launch: &SessionLaunch, provider: Provider) -> bool {
    static CLAUDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(
        r"(?:^|{SPACE})(?:--resume(?:=|{SPACE}|$)|-r(?:{SPACE}|$)|(?:--continue|-c|--session-id|--fork-session|--print|-p|--remote-control|--bg)(?-u:\b))")).unwrap());
    static CODEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(
        r"(?:^|{SPACE})(?:resume|fork|exec|app-server|--remote|--worktree|--cd|-C)(?:{SPACE}|=|$)")).unwrap());
    if launch.command.as_deref().unwrap_or("").is_empty() { return false; }
    let args = launch.args.as_deref().unwrap_or("");
    match provider {
        Provider::Antigravity => trim(args).is_empty(),
        Provider::Claude => !CLAUDE.is_match(args),
        Provider::Codex | Provider::Trex => !CODEX.is_match(args),
    }
}

/// Por qué un perfil no sirve para seguir un trabajo con él; nada si sirve. `source` es el del chat del que viene.
pub fn target_reason(profile: &LauncherProfile, source: Option<&str>, settings: &Settings) -> Option<&'static str> {
    if source == Some(&*profile.id) { return Some("Es el perfil de esta conversación."); }
    if trim(&profile.command).is_empty() { return Some("Añade el comando de este perfil en Ajustes."); }
    if !can_resume(&launch_for_profile(settings, Some(profile)), profile.provider) { return Some("Este perfil abre una conversación concreta o usa un modo especial. Elige uno sin esas opciones."); }
    // La ventana no lleva los asistentes dentro: esto último se lo dice el servidor al guardar.
    #[cfg(feature = "codex")]
    if profile.provider == Provider::Codex && !crate::codex::codex_chat_supported(Some(&profile.args)) { return Some("Este perfil usa opciones de terminal. Elige un perfil compatible con el chat."); }
    None
}

/// El mismo lanzamiento, para seguir la conversación `id` en una terminal.
pub fn resumed_launch(launch: &SessionLaunch, provider: Provider, id: &str) -> Result<SessionLaunch, String> {
    let valid = valid_conversation(provider, id);
    if !valid { return Err("La conversación necesita un identificador válido.".into()); }
    if !can_resume(launch, provider) {
        return Err("Este perfil ya contiene opciones de recuperación. Crea un perfil sin --resume / --continue para elegir una conversación.".into());
    }
    let args = trim(launch.args.as_deref().unwrap_or(""));
    let args = match provider {
        Provider::Antigravity => args.to_string(),
        Provider::Claude => trim(&format!("{args} --resume {id}")).to_string(),
        Provider::Codex | Provider::Trex => trim(&format!("{args} resume {id}")).to_string(),
    };
    Ok(SessionLaunch { args: Some(args), ..launch.clone() })
}

/// Mensajes guardados de una conversación de Claude Code, para cargarla en el chat.
pub async fn read_conversation(backend: &dyn Backend, config_dir: &str, id: &str) -> Result<Vec<Value>, Failure> {
    call(backend, "read_conversation", json!({ "configDir": config_dir, "id": id })).await
}

/// Los de un subagente de esa conversación.
pub async fn read_claude_subagent(backend: &dyn Backend, config_dir: &str, cwd: &str, id: &str, child_id: &str) -> Result<Vec<Value>, Failure> {
    call(backend, "read_conversation", json!({ "configDir": config_dir, "cwd": cwd, "id": id, "childId": child_id })).await
}

impl Launcher {
    /// Carpeta donde guarda sus conversaciones el perfil: la indicada en él o la que elige su propio lanzador (un script
    /// o alias que exporta `CLAUDE_CONFIG_DIR` o `CODEX_HOME`); vacía si usa la de siempre.
    pub async fn profile_account_dir(&self, profile: &LauncherProfile, shell: &str) -> String {
        let chosen = trim(&profile.config_dir);
        if !chosen.is_empty() || matches!(profile.provider, Provider::Trex | Provider::Antigravity) { return chosen.to_string(); }
        let shell = if profile.shell.is_empty() { shell } else { &profile.shell };
        call::<Option<String>>(&*self.backend, "detect_account_dir", json!({ "provider": profile.provider, "command": profile.command, "shell": shell })).await
            .ok().flatten().unwrap_or_default()
    }

    /// Conversaciones guardadas de un perfil en un proyecto, las de «Recuperar conversación».
    pub async fn list_profile_conversations(&self, profile: &LauncherProfile, settings: &Settings, cwd: &str) -> Result<Vec<Conversation>, String> {
        // Un lanzador como `claude2` guarda sus conversaciones en su propia carpeta.
        let config_dir = self.profile_account_dir(profile, &settings.shell).await;
        let found = match profile.provider {
            #[cfg(feature = "antigravity")]
            Provider::Antigravity => return crate::antigravity::list_conversations(self.backend(), &profile.command, &config_dir, cwd).await,
            #[cfg(not(feature = "antigravity"))]
            Provider::Antigravity => return Err(unavailable(profile.provider, "recuperar conversaciones")),
            Provider::Trex => call(&*self.backend, "trex_cli_conversations", json!({ "name": trex_profile_name(profile), "configDir": config_dir, "cwd": cwd })).await,
            provider => call(&*self.backend, "list_conversations", json!({ "provider": provider, "configDir": config_dir, "cwd": cwd })).await,
        };
        found.map_err(|error| error.to_string())
    }

    /// Modelos que ofrece la cuenta de un perfil, sin abrir una conversación ni gastar su cuota. Si se deja de esperar,
    /// el proceso que los consulta se cierra.
    pub async fn load_profile_models(&self, profile: &LauncherProfile, settings: &Settings, cwd: &str) -> Result<Vec<ModelInfo>, String> {
        let launch = launch_for_profile(settings, Some(profile));
        if !can_resume(&launch, profile.provider) { return Err("Este perfil no admite consultar modelos para una conversación nueva.".into()); }
        match profile.provider {
            #[cfg(feature = "claude")]
            Provider::Claude => catalog::claude(self.backend(), &launch, cwd).await,
            #[cfg(feature = "codex")]
            Provider::Codex => catalog::codex(self.backend(), &launch, cwd).await,
            #[cfg(feature = "antigravity")]
            Provider::Antigravity => crate::antigravity::list_models(self.backend(), &profile.command, trim(&profile.config_dir), cwd).await,
            #[cfg(feature = "trex")]
            Provider::Trex => catalog::trex(self.backend(), &launch, cwd).await,
            #[allow(unreachable_patterns)]
            provider => { let _ = cwd; Err(unavailable(provider, "consultar los modelos")) }
        }
    }
}

#[allow(dead_code)]
fn unavailable(provider: Provider, what: &str) -> String { format!("Este Trex todavía no sabe {what} de {}.", provider_label(provider)) }

// --- Catálogo de modelos ------------------------------------------------------

/// Lo mínimo del protocolo de cada asistente para pedirle su catálogo. [`accounts`](super::accounts) lo usa para la cuota.
#[cfg(any(feature = "claude", feature = "codex", feature = "trex"))]
pub(super) mod catalog {
    use std::future::Future;
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::{json, Value};
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    use super::super::api::send;
    use super::{ModelInfo, SessionLaunch};
    use crate::backend::{AgentEvent, Backend};
    use crate::json::{parse, Fields, Json};
    use crate::process::run_now;

    const TIMEOUT: Duration = Duration::from_secs(15);

    /// El proceso que contesta. Al soltarlo se cierra, también si la consulta se cancela a medias.
    pub struct Process { backend: Arc<dyn Backend>, id: String }
    impl Drop for Process { fn drop(&mut self) { send(&*self.backend, "agent_kill", json!({ "id": self.id })); } }

    pub struct Wire { process: Arc<Process>, events: UnboundedReceiver<AgentEvent> }
    /// Lo que se dice si se cierra a medias.
    pub const CLOSED: &str = "El asistente se cerró antes de cargar los modelos.";

    impl Wire {
        /// `name`: para qué se consulta; así empieza el id del proceso.
        pub async fn open(backend: Arc<dyn Backend>, name: &str, launch: &SessionLaunch, cwd: &str, profile_args: Option<&str>, flags: Vec<String>) -> Result<Self, String> {
            let id = format!("{name}-{}", backend.uuid());
            let request = json!({ "id": id, "cwd": cwd, "command": launch.command, "profileArgs": profile_args, "flags": flags, "shell": launch.shell, "env": launch.env });
            let (sender, events) = unbounded_channel();
            let process = Arc::new(Process { backend, id });
            // El arranque sigue aunque se cancele la consulta, y guarda el proceso hasta que haya algo que cerrar.
            let starting = process.clone();
            run_now(async move { starting.backend.spawn_agent(request, sender).await }).await.map_err(|error| error.to_string())?;
            Ok(Self { process, events })
        }

        pub async fn write(&self, line: String) -> Result<(), String> {
            let written = self.process.backend.call("agent_write", json!({ "id": self.process.id, "line": line })).await;
            written.map(|_| ()).map_err(|error| error.to_string())
        }

        /// El siguiente mensaje del asistente. Lo que no es un objeto (ruido del shell) se salta.
        pub async fn next(&mut self) -> Result<Json, String> {
            loop {
                match self.events.recv().await {
                    Some(AgentEvent::Line(line)) => if let Some(Value::Object(message)) = parse(&line) { return Ok(message); },
                    Some(AgentEvent::Stderr(_)) => {}
                    Some(AgentEvent::Exit(_)) | None => return Err(CLOSED.into()),
                }
            }
        }
    }

    async fn in_time(work: impl Future<Output = Result<Vec<ModelInfo>, String>>) -> Result<Vec<ModelInfo>, String> {
        let late = |_| Err("El asistente tardó demasiado en responder al cargar los modelos. Puedes volver a intentarlo.".into());
        tokio::time::timeout(TIMEOUT, work).await.unwrap_or_else(late)
    }

    #[cfg(feature = "claude")]
    pub async fn claude(backend: Arc<dyn Backend>, launch: &SessionLaunch, cwd: &str) -> Result<Vec<ModelInfo>, String> {
        use crate::claude::protocol::{claude_chat_flags, control_line, parse_models, LaunchChoices};

        let args = launch.args.as_deref();
        in_time(async {
            let mut wire = Wire::open(backend, "trex-models", launch, cwd, args, claude_chat_flags(args, None, &LaunchChoices::default())).await?;
            let request = format!("{}-initialize", wire.process.id);
            wire.write(control_line(&request, &json!({ "subtype": "initialize" }))).await?;
            loop {
                let message = wire.next().await?;
                let response = message.field("response");
                if message.text("type") != "control_response" || response.text("request_id") != request { continue; }
                if response.text("subtype") == "success" { return Ok(parse_models(response.field("response").field("models"))); }
                return Err(response.field("error").as_str().unwrap_or("Claude no pudo cargar sus modelos.").into());
            }
        }).await
    }

    /// La respuesta a lo que se acaba de pedir con ese id. `failed`: qué decir si falla sin explicarse.
    #[cfg(any(feature = "codex", feature = "trex"))]
    async fn answer(wire: &mut Wire, id: Value, failed: &str) -> Result<Value, String> {
        loop {
            let mut message = wire.next().await?;
            if message.field("id") != &id { continue; }
            if crate::json::truthy(message.field("error")) { return Err(message.field("error").field("message").as_str().unwrap_or(failed).into()); }
            if let Some(result) = message.get_mut("result") { return Ok(result.take()); }
        }
    }

    #[cfg(feature = "trex")]
    pub async fn trex(backend: Arc<dyn Backend>, launch: &SessionLaunch, cwd: &str) -> Result<Vec<ModelInfo>, String> {
        use crate::trex::protocol::{parse_trex_models, trex_request};

        const FAILED: &str = "Trex CLI no pudo cargar sus modelos.";
        in_time(async {
            let mut wire = Wire::open(backend, "trex-models", launch, cwd, launch.args.as_deref(), vec!["app-server".into()]).await?;
            wire.write(trex_request("1", "initialize", &json!({ "protocolVersion": 1, "client": "trex-models", "inbox": false }))).await?;
            if answer(&mut wire, json!("1"), FAILED).await?.field("protocolVersion") != 1 { return Err("Trex CLI necesita actualizarse para consultar sus modelos.".into()); }
            wire.write(trex_request("2", "models/list", &json!({}))).await?;
            Ok(parse_trex_models(answer(&mut wire, json!("2"), FAILED).await?.field("models")))
        }).await
    }

    #[cfg(feature = "codex")]
    pub async fn ask_codex(wire: &mut Wire, id: u64, method: &str, params: Value) -> Result<Value, String> {
        wire.write(crate::codex::protocol::request_line(id, method, &params)).await?;
        answer(wire, json!(id), "Codex no pudo cargar sus modelos.").await
    }

    /// Lo primero que hay que decirle a Codex.
    #[cfg(feature = "codex")]
    pub async fn greet_codex(wire: &mut Wire) -> Result<(), String> {
        ask_codex(wire, 1, "initialize", json!({ "clientInfo": { "name": "trex", "title": "trex", "version": "0.1.0" },
            "capabilities": { "experimentalApi": true, "requestAttestation": false } })).await?;
        wire.write(crate::codex::protocol::notification_line("initialized", None)).await
    }

    #[cfg(feature = "codex")]
    pub async fn codex(backend: Arc<dyn Backend>, launch: &SessionLaunch, cwd: &str) -> Result<Vec<ModelInfo>, String> {
        use crate::codex::protocol::{codex_launch, parse_codex_models};

        let flags = codex_launch(launch.args.as_deref()).ok_or("Este perfil de Codex solo funciona en la terminal.")?.flags;
        in_time(async {
            let mut wire = Wire::open(backend, "trex-models", launch, cwd, None, flags).await?;
            greet_codex(&mut wire).await?;
            let (mut models, mut cursors, mut params) = (Vec::<ModelInfo>::new(), Vec::<String>::new(), json!({}));
            loop {
                let page = ask_codex(&mut wire, cursors.len() as u64 + 2, "model/list", params).await?;
                for model in parse_codex_models(page.field("data"), &Default::default()) {
                    if !models.iter().any(|known| known.value == model.value) { models.push(model); }
                }
                let cursor = page.text("nextCursor").to_string();
                if cursor.is_empty() { return Ok(models); }
                if cursors.contains(&cursor) { return Err("Codex devolvió una página de modelos repetida. Vuelve a intentarlo.".into()); }
                params = json!({ "cursor": cursor });
                cursors.push(cursor);
            }
        }).await
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::FakeBackend;
    use super::*;

    fn settings() -> Settings {
        let legacy = Settings { claude_command: "claude1".into(), claude_args: "--continue".into(), launch_mode: LaunchMode::Inject, shell: "zsh".into(),
            default_profile_id: "codex-default".into(), ..Settings::default() };
        Settings { profiles: initial_profiles(&legacy), ..legacy }
    }
    fn second() -> LauncherProfile {
        LauncherProfile { id: "claude-2".into(), name: "Claude 2".into(), provider: Provider::Claude, command: "claude2".into(), args: "--resume".into(),
            shell: "bash".into(), launch_mode: LaunchMode::Arg, config_dir: "~/.claude-2".into() }
    }
    fn tab(kind: TabKind, launch: Option<SessionLaunch>) -> PersistedTab {
        PersistedTab { launch, ..serde_json::from_value(json!({ "projectId": "p1", "kind": kind })).unwrap() }
    }
    fn env(name: &str, value: &str) -> Option<BTreeMap<String, String>> { Some(BTreeMap::from([(name.into(), value.into())])) }

    #[test]
    fn migration_keeps_the_custom_command_and_adds_codex() {
        for empty in [Value::Null, json!([]), json!([null, 3])] {
            let profiles = normalize_profiles(&empty, &settings());
            assert_eq!((profiles[0].command.as_str(), profiles[0].args.as_str(), profiles[0].launch_mode), ("claude1", "--continue", LaunchMode::Inject));
            assert_eq!((profiles[1].provider, profiles[1].command.as_str(), profiles[1].args.as_str()), (Provider::Codex, "codex", ""));
        }
    }

    #[test]
    fn normalizing_does_not_mix_accounts_nor_repeat_ids() {
        let mut raw = json!(initial_profiles(&settings()));
        raw.as_array_mut().unwrap().extend([json!(second()), json!(LauncherProfile { command: "wrong-account".into(), ..second() }), Value::Null]);
        let commands: Vec<String> = normalize_profiles(&raw, &settings()).into_iter().map(|profile| profile.command).collect();
        assert_eq!(commands, ["claude1", "codex", "claude2"]);
        let filled = normalize_profiles(&json!([{ "id": "a", "provider": "otro" }, { "id": "a", "provider": "antigravity", "configDir": " ~/.g ", "launchMode": 1 },
            { "id": "t", "provider": "trex", "name": " ", "command": " " }]), &settings());
        assert_eq!(filled, [
            LauncherProfile { config_dir: "~/.g".into(), ..stock_profile("a", Provider::Antigravity, "antigravity-acp") }, stock_profile("t", Provider::Trex, "trex-agent"),
        ], "lo que falta sale de su asistente");
    }

    #[test]
    fn each_launch_keeps_its_command_shell_and_account_folder() {
        let config = settings();
        let one = launch_for_profile(&config, Some(&LauncherProfile { config_dir: " ~/.claude-1 ".into(), ..config.profiles[0].clone() }));
        let two = launch_for_profile(&config, Some(&second()));
        assert_eq!((one.command.as_deref(), one.shell.as_str(), one.env), (Some("claude1"), "zsh", env("CLAUDE_CONFIG_DIR", "~/.claude-1")));
        assert_eq!((two.command.as_deref(), two.shell.as_str(), two.env), (Some("claude2"), "bash", env("CLAUDE_CONFIG_DIR", "~/.claude-2")));
        let codex = launch_for_profile(&config, Some(&LauncherProfile { config_dir: "~/.codex-work".into(), args: "resume --last".into(), ..default_profile(&config).clone() }));
        assert_eq!((codex.command.as_deref(), codex.args.as_deref(), codex.env), (Some("codex"), Some("resume --last"), env("CODEX_HOME", "~/.codex-work")));
        assert_eq!(launch_for_profile(&config, None), SessionLaunch { shell: "zsh".into(), ..SessionLaunch::default() }, "un shell limpio no hereda el perfil");
    }

    #[test]
    fn there_is_always_a_default_profile() {
        let config = settings();
        assert_eq!(default_profile(&config).provider, Provider::Codex);
        assert_eq!(default_profile(&Settings { default_profile_id: "borrado".into(), ..config.clone() }).id, "claude-default");
        assert_eq!(default_profile(&Settings { profiles: Vec::new(), ..config }).id, "claude-default");
    }

    #[test]
    fn restoring_a_session_of_a_deleted_profile_keeps_its_account() {
        let config = settings();
        let original = launch_for_profile(&config, Some(&second()));
        assert_eq!(restore_launch(&tab(TabKind::Claude, Some(original.clone())), &config), original);
    }

    #[test]
    fn old_tabs_open_with_the_assistant_they_had() {
        let mut config = settings();
        let command = |kind, config: &Settings| restore_launch(&tab(kind, None), config).command;
        assert_eq!(command(TabKind::Claude, &config).as_deref(), Some("claude1"), "no pasa a Codex al cambiar el predeterminado");
        assert_eq!(command(TabKind::Shell, &config), None);
        assert_eq!(command(TabKind::Antigravity, &config).as_deref(), Some("antigravity-acp"));
        let trex = restore_launch(&tab(TabKind::Trex, None), &config);
        assert_eq!((trex.command.as_deref(), trex.args.as_deref(), trex.profile_name.as_deref()), (Some("trex-agent"), Some("--profile TREX1"), Some("TREX1")));
        config.profiles.retain(|profile| profile.provider != Provider::Codex);
        assert_eq!(command(TabKind::Codex, &config).as_deref(), Some("codex"));
        config.auto_run_claude = false;
        assert_eq!(command(TabKind::Claude, &config), None);
    }

    #[test]
    fn an_incomplete_stored_launch_is_rejected_to_avoid_changing_account() {
        assert_eq!(normalize_launch(&json!({ "shell": "zsh", "profileId": "claude-2" }), TabKind::Claude), None);
        assert_eq!(normalize_launch(&json!({ "command": "claude2" }), TabKind::Claude), None);
        let launch = launch_for_profile(&settings(), Some(&second()));
        assert_eq!(normalize_launch(&json!(launch), TabKind::Claude), Some(launch));
        let odd = normalize_launch(&json!({ "shell": "", "command": "x", "launchMode": "inject", "env": { "BIEN_1": "a", "1MAL": "b", "CON ESPACIO": "c", "N": 3 } }), TabKind::Shell).unwrap();
        assert_eq!(odd, SessionLaunch { launch_mode: LaunchMode::Inject, env: env("BIEN_1", "a"), ..SessionLaunch::default() });
    }

    #[test]
    fn validation_stops_empty_commands_confusing_names_and_relative_folders() {
        assert_eq!(profiles_error(&[second()]), None);
        let wrong = |profiles: &[LauncherProfile]| profiles_error(profiles).unwrap_or_default();
        assert_eq!(wrong(&[]), "Añade al menos un perfil.");
        assert_eq!(wrong(&[LauncherProfile { name: " ".into(), ..second() }]), "Todos los perfiles necesitan un nombre.");
        assert_eq!(wrong(&[LauncherProfile { command: " ".into(), ..second() }]), "Escribe el comando de «Claude 2».");
        assert_eq!(wrong(&[second(), LauncherProfile { id: "another".into(), name: "claude 2 ".into(), ..second() }]), "Usa nombres distintos para reconocer cada perfil.");
        assert_eq!(wrong(&[LauncherProfile { config_dir: "relative/config".into(), ..second() }]), "La carpeta de «Claude 2» debe ser una ruta completa o empezar por ~/.");
        assert_eq!(wrong(&[LauncherProfile { args: "--resume\nclaude1".into(), ..second() }]), "Revisa los campos de «Claude 2»: deben ocupar una sola línea.");
        assert!(wrong(&[LauncherProfile { provider: Provider::Antigravity, ..second() }]).starts_with("Deja vacíos los argumentos de «Claude 2»"));
        for full in ["/srv/claude", "~/.claude", "~\\.claude", "D:\\claude", "d:/claude", "\\\\nas\\claude"] {
            assert_eq!(profiles_error(&[LauncherProfile { config_dir: full.into(), ..second() }]), None, "{full}");
        }
    }

    #[test]
    fn trex_profiles_are_found_by_name_and_stay_independent() {
        let named = |args: &str| trex_profile_name(&LauncherProfile { args: args.into(), name: "Other".into(), ..stock_profile("t", Provider::Trex, "trex-agent") });
        // Los argumentos son los que escribe el formulario de perfiles para cada nombre.
        for (args, name) in [("--profile 'TREX1'", "TREX1"), ("--profile 'Work account'", "Work account"), (r#"--profile 'Work'"'"'s \"API\"'"#, r#"Work's \"API\""#),
            (r#"--profile 'account\path'"'"'s \"key\"'"#, r#"account\path's \"key\""#), ("--profile 'Trabajo 🦖'", "Trabajo 🦖"), (r#"--profile="Work account" app-server"#, "Work account"),
            ("--profile=", "Other"), ("--profile", "Other"), ("--profile ''", "Other"), ("--profile 'sin cerrar", "Other"), ("", "Other")] {
            assert_eq!(named(args), name, "{args}");
        }
        let trex = |id: &str, dir: &str| LauncherProfile { config_dir: dir.into(), ..stock_profile(id, Provider::Trex, "trex-agent") };
        let config = Settings { profiles: vec![trex("one", "C:/accounts/one"), trex("two", "C:/accounts/two")], ..settings() };
        assert_eq!(launch_for_profile(&config, Some(&config.profiles[1])).env, env("TREX_HOME", "C:/accounts/two"));
        assert_eq!(profiles_for_installation(&config, false).iter().map(|profile| profile.provider).collect::<Vec<_>>(), [Provider::Claude, Provider::Codex]);
        assert_eq!(profiles_for_installation(&config, true), config.profiles);
    }

    #[test]
    fn resuming_by_id_keeps_the_account_the_shell_and_the_options_of_the_profile() {
        let id = "550e8400-e29b-41d4-a716-446655440000";
        let launch = SessionLaunch { command: Some("claude-work".into()), args: Some("--model sonnet".into()), shell: "zsh".into(), launch_mode: LaunchMode::Inject,
            env: env("CLAUDE_CONFIG_DIR", "~/.claude-work"), ..SessionLaunch::default() };
        let with = |args: &str| SessionLaunch { args: Some(args.into()), ..launch.clone() };
        assert_eq!(resumed_launch(&launch, Provider::Claude, id), Ok(with(&format!("--model sonnet --resume {id}"))));
        assert_eq!(resumed_launch(&with("-m model"), Provider::Codex, id), Ok(with(&format!("-m model resume {id}"))));
        assert_eq!(resumed_launch(&with(""), Provider::Antigravity, "opaque/session-1"), Ok(with("")));
        assert_eq!(resumed_launch(&launch, Provider::Claude, "id; rm -rf /").unwrap_err(), "La conversación necesita un identificador válido.");
        assert!(resumed_launch(&with("-c"), Provider::Claude, id).unwrap_err().starts_with("Este perfil ya contiene opciones de recuperación."));
        for args in ["--continue", "--model opus -c", "--resume", "--resume=x", "-r", "-r x", "-p", "--print", "--bg", "--session-id=1", "-cñ", "\u{a0}--continue"] {
            assert!(!can_resume(&with(args), Provider::Claude), "{args}");
        }
        for args in ["", "--resumen", "-rx", "--continued", "--model=-c", "-cx"] { assert!(can_resume(&with(args), Provider::Claude), "{args}"); }
        for args in ["resume --last", "exec", "-C /tmp", "--cd=/tmp", "--remote ws://example", "-m x fork"] { assert!(!can_resume(&with(args), Provider::Codex), "{args}"); }
        for args in ["", "-m resumed", "-c model=x"] { assert!(can_resume(&with(args), Provider::Codex), "{args}"); }
        assert!(!can_resume(&with("--model x"), Provider::Antigravity));
        assert!(!can_resume(&SessionLaunch::default(), Provider::Claude), "sin comando no hay nada que retomar");
        for wrong in ["../../session", "", "550e8400-e29b-41d4-a716-44665544000g", "550e8400-e29b-41d4-a716-446655440000\n"] { assert!(!valid_conversation_id(wrong), "{wrong}"); }
        assert!(valid_conversation_id("550E8400-e29b-41d4-a716-446655440000") && valid_acp_id("a b") && !valid_acp_id("a\nb") && !valid_acp_id(&"x".repeat(513)));
    }

    #[tokio::test]
    async fn saved_conversations_are_looked_for_in_the_account_of_the_profile() {
        let backend = FakeBackend::new(|command, args| match command {
            "detect_account_dir" if args.text("command") == "claude2" => Ok(json!("/home/pi/.claude2")),
            "detect_account_dir" if args.text("command") == "roto" => Err("sin shell".into()),
            "detect_account_dir" => Ok(Value::Null),
            "list_conversations" => Ok(json!([{ "id": "a", "provider": "claude", "title": "Uno", "cwd": "/p", "updatedAt": 5 }])),
            _ => Ok(json!([])),
        });
        let launcher = Launcher::new(backend.clone());
        let claude = |command: &str, shell: &str, dir: &str| LauncherProfile { shell: shell.into(), config_dir: dir.into(), ..stock_profile("c", Provider::Claude, command) };
        let found = launcher.list_profile_conversations(&claude("claude2", "", ""), &settings(), "/p").await.unwrap();
        assert_eq!((found.len(), found[0].title.as_str(), found[0].updated_at), (1, "Uno", 5.0));
        for profile in [claude("roto", "bash", ""), claude("claude", "", " ~/.otra ")] { launcher.list_profile_conversations(&profile, &settings(), "/p").await.unwrap(); }
        let trex = LauncherProfile { args: "--profile TREX2".into(), ..stock_profile("t", Provider::Trex, "trex-agent") };
        assert!(launcher.list_profile_conversations(&trex, &settings(), "/p").await.unwrap().is_empty());
        assert_eq!(backend.calls(), [
            ("detect_account_dir", json!({ "provider": "claude", "command": "claude2", "shell": "zsh" })),
            ("list_conversations", json!({ "provider": "claude", "configDir": "/home/pi/.claude2", "cwd": "/p" })),
            ("detect_account_dir", json!({ "provider": "claude", "command": "roto", "shell": "bash" })),
            ("list_conversations", json!({ "provider": "claude", "configDir": "", "cwd": "/p" })),
            ("list_conversations", json!({ "provider": "claude", "configDir": "~/.otra", "cwd": "/p" })),
            ("trex_cli_conversations", json!({ "name": "TREX2", "configDir": "", "cwd": "/p" })),
        ].map(|(command, args)| (command.to_string(), args)));
        assert!(launcher.list_profile_conversations(&stock_profile("g", Provider::Antigravity, "agy"), &settings(), "/p").await.is_err(), "sin su componente no hay a quién preguntar");
    }

    #[tokio::test]
    async fn a_saved_conversation_is_read_with_its_account() {
        let backend = FakeBackend::new(|_, _| Ok(json!([{ "type": "user" }])));
        assert_eq!(read_conversation(&*backend, "/c", "id").await.unwrap().len(), 1);
        read_claude_subagent(&*backend, "/c", "/p", "id", "hijo").await.unwrap();
        assert_eq!(backend.args("read_conversation"), [json!({ "configDir": "/c", "id": "id" }), json!({ "configDir": "/c", "cwd": "/p", "id": "id", "childId": "hijo" })]);
    }

    /// La consulta de modelos, con el asistente contestando desde la prueba.
    #[cfg(all(feature = "claude", feature = "codex"))]
    mod models {
        use std::sync::Arc;

        use tokio::task::JoinHandle;

        use super::super::super::fake::{settle, Reply};
        use super::*;
        use crate::backend::AgentEvent;

        fn profile(provider: Provider, args: &str) -> LauncherProfile {
            let name = provider.name();
            LauncherProfile { args: args.into(), config_dir: format!("~/.{name}-work"), ..stock_profile(name, provider, &format!("{name}-work")) }
        }
        fn load(backend: &Arc<FakeBackend>, profile: LauncherProfile) -> JoinHandle<Result<Vec<String>, String>> {
            let launcher = Launcher::new(backend.clone());
            let config = Settings { shell: "powershell".into(), ..Settings::default() };
            tokio::spawn(async move {
                launcher.load_profile_models(&profile, &config, "D:\\project").await.map(|models| models.into_iter().map(|model| model.value).collect())
            })
        }
        fn quiet() -> Arc<FakeBackend> { FakeBackend::new(|_, _| Ok(Value::Null)) }
        fn say(backend: &FakeBackend, message: Value) { backend.emit(AgentEvent::Line(message.to_string())); }
        fn written(backend: &FakeBackend) -> Vec<Value> { backend.args("agent_write").iter().map(|args| serde_json::from_str(args.text("line")).unwrap()).collect() }
        fn claude_answer(id: &str, response: Value) -> Value { json!({ "type": "control_response", "response": { "request_id": id, "subtype": "success", "response": response } }) }

        #[tokio::test(start_paused = true)]
        async fn claude_is_only_asked_to_initialize_with_the_target_account() {
            let backend = quiet();
            let models = load(&backend, LauncherProfile { shell: "bash".into(), ..profile(Provider::Claude, r#"--model mi-alias --add-dir "D:\shared""#) });
            settle().await;
            let sent = written(&backend);
            assert_eq!(sent, [json!({ "type": "control_request", "request_id": "trex-models-uuid-1-initialize", "request": { "subtype": "initialize" } })]);
            backend.emit(AgentEvent::Line("ruido previo del shell".into()));
            backend.emit(AgentEvent::Stderr("aviso".into()));
            say(&backend, claude_answer("otra-consulta", json!({ "models": [{ "value": "otra-cuenta" }] })));
            say(&backend, claude_answer("trex-models-uuid-1-initialize", json!({ "models": [{ "value": "modelo-cuenta-2" }] })));
            assert_eq!(models.await.unwrap().unwrap(), ["modelo-cuenta-2"]);
            let request = &backend.args("agent_spawn")[0];
            assert_eq!((request.text("id"), request.text("command"), request.text("shell"), request.text("cwd")), ("trex-models-uuid-1", "claude-work", "bash", "D:\\project"));
            assert_eq!((request.text("profileArgs"), request.field("env")), (r#"--model mi-alias --add-dir "D:\shared""#, &json!({ "CLAUDE_CONFIG_DIR": "~/.claude-work" })));
            assert!(request.list("flags").contains(&json!("stream-json")) && !request.list("flags").contains(&json!("--resume")));
            assert_eq!(backend.args("agent_kill"), [json!({ "id": "trex-models-uuid-1" })]);
        }

        #[tokio::test(start_paused = true)]
        async fn codex_pages_its_list_without_creating_threads() {
            let backend = quiet();
            let models = load(&backend, profile(Provider::Codex, r#"-c model_provider="cuenta2" --model modelo-perfil"#));
            settle().await;
            say(&backend, json!({ "id": 1, "result": {} }));
            settle().await;
            say(&backend, json!({ "id": 1, "result": { "data": [{ "id": "tarde" }] } }));
            say(&backend, json!({ "id": 2, "result": { "data": [{ "id": "modelo-a" }], "nextCursor": "segunda-pagina" } }));
            settle().await;
            say(&backend, json!({ "id": 3, "result": { "data": [{ "id": "modelo-a" }, { "id": "modelo-b" }, { "id": "oculto", "hidden": true }], "nextCursor": null } }));
            assert_eq!(models.await.unwrap().unwrap(), ["modelo-a", "modelo-b"]);
            let sent = written(&backend);
            assert_eq!(sent.iter().map(|message| message.text("method")).collect::<Vec<_>>(), ["initialize", "initialized", "model/list", "model/list"]);
            assert_eq!(sent[0].field("params"), &json!({ "clientInfo": { "name": "trex", "title": "trex", "version": "0.1.0" }, "capabilities": { "experimentalApi": true, "requestAttestation": false } }));
            assert_eq!((sent[2].field("params"), sent[3].field("params")), (&json!({}), &json!({ "cursor": "segunda-pagina" })));
            let request = &backend.args("agent_spawn")[0];
            assert_eq!(request.field("flags"), &json!(["app-server", "-c", "model_provider=cuenta2", "--enable", "default_mode_request_user_input"]));
            assert_eq!((request.field("profileArgs"), request.text("shell"), request.field("env")), (&Value::Null, "powershell", &json!({ "CODEX_HOME": "~/.codex-work" })));
            assert_eq!(backend.count("agent_kill"), 1);
        }

        #[tokio::test(start_paused = true)]
        async fn an_empty_catalog_is_not_an_error() {
            let backend = quiet();
            let models = load(&backend, profile(Provider::Claude, ""));
            settle().await;
            say(&backend, claude_answer("trex-models-uuid-1-initialize", json!({})));
            assert!(models.await.unwrap().unwrap().is_empty());
        }

        #[tokio::test(start_paused = true)]
        async fn special_profiles_are_rejected_before_starting_a_process() {
            let backend = quiet();
            for target in [profile(Provider::Claude, "--continue"), profile(Provider::Codex, "resume --last"), profile(Provider::Codex, "--remote ws://example")] {
                assert!(load(&backend, target).await.unwrap().unwrap_err().contains("perfil"));
            }
            assert!(backend.calls().is_empty());
        }

        #[tokio::test(start_paused = true)]
        async fn trex_cli_is_asked_through_its_own_protocol_and_an_old_one_is_told_to_update() {
            let backend = quiet();
            let models = load(&backend, profile(Provider::Trex, "--model mi-modelo"));
            settle().await;
            let first = written(&backend).remove(0);
            assert_eq!((first.text("method"), first.field("params")), ("initialize", &json!({ "protocolVersion": 1, "client": "trex-models", "inbox": false })));
            say(&backend, json!({ "id": first["id"], "result": { "protocolVersion": 1 } }));
            settle().await;
            let second = written(&backend).remove(1);
            assert_eq!(second.text("method"), "models/list");
            say(&backend, json!({ "id": second["id"], "result": { "models": [{ "id": "glm/glm-5" }, { "id": "kimi/k3" }] } }));
            assert_eq!(models.await.unwrap().unwrap(), ["glm/glm-5", "kimi/k3"]);
            let request = &backend.args("agent_spawn")[0];
            assert_eq!((request.field("flags"), request.text("profileArgs")), (&json!(["app-server"]), "--model mi-modelo"));

            let backend = quiet();
            let models = load(&backend, profile(Provider::Trex, ""));
            settle().await;
            say(&backend, json!({ "id": written(&backend)[0]["id"], "result": { "protocolVersion": 0 } }));
            assert!(models.await.unwrap().unwrap_err().contains("actualizarse"));
        }

        #[tokio::test(start_paused = true)]
        async fn protocol_errors_close_the_process_and_keep_the_explanation() {
            let failed = json!({ "type": "control_response", "response": { "request_id": "trex-models-uuid-1-initialize", "subtype": "error", "error": "Cuenta sin acceso" } });
            for (provider, answer) in [(Provider::Claude, failed), (Provider::Codex, json!({ "id": 1, "error": { "message": "Cuenta sin acceso" } }))] {
                let backend = quiet();
                let models = load(&backend, profile(provider, ""));
                settle().await;
                say(&backend, answer);
                assert_eq!(models.await.unwrap().unwrap_err(), "Cuenta sin acceso");
                assert_eq!(backend.count("agent_kill"), 1);
            }
        }

        #[tokio::test(start_paused = true)]
        async fn a_repeated_cursor_fails_instead_of_asking_forever() {
            let backend = quiet();
            let models = load(&backend, profile(Provider::Codex, ""));
            settle().await;
            say(&backend, json!({ "id": 1, "result": {} }));
            for id in 2..=3 {
                settle().await;
                say(&backend, json!({ "id": id, "result": { "data": [{ "id": "modelo" }], "nextCursor": "repetido" } }));
            }
            assert_eq!(models.await.unwrap().unwrap_err(), "Codex devolvió una página de modelos repetida. Vuelve a intentarlo.");
            assert_eq!(written(&backend).iter().filter(|message| message.text("method") == "model/list").count(), 2);
        }

        #[tokio::test(start_paused = true)]
        async fn a_closed_or_silent_assistant_does_not_leave_anyone_waiting() {
            let closed = quiet();
            let models = load(&closed, profile(Provider::Claude, ""));
            settle().await;
            closed.emit(AgentEvent::Exit(Some(1)));
            assert_eq!(models.await.unwrap().unwrap_err(), "El asistente se cerró antes de cargar los modelos.");
            let deaf = FakeBackend::new(|command, _| if command == "agent_write" { Err("No se pudo escribir".into()) } else { Ok(Value::Null) });
            assert_eq!(load(&deaf, profile(Provider::Claude, "")).await.unwrap().unwrap_err(), "No se pudo escribir");
            let missing = FakeBackend::new(|command, _| if command == "agent_spawn" { Err("No se encontró el comando".into()) } else { Ok(Value::Null) });
            assert_eq!(load(&missing, profile(Provider::Codex, "")).await.unwrap().unwrap_err(), "No se encontró el comando");
            assert_eq!(missing.count("agent_write"), 0);
            let silent = quiet();
            let error = load(&silent, profile(Provider::Claude, "")).await.unwrap().unwrap_err();
            assert_eq!(error, "El asistente tardó demasiado en responder al cargar los modelos. Puedes volver a intentarlo.");
            settle().await;
            for backend in [closed, deaf, missing, silent] { assert_eq!((backend.count("agent_spawn"), backend.count("agent_kill")), (1, 1)); }
        }

        #[tokio::test(start_paused = true)]
        async fn cancelling_while_it_starts_closes_the_process_once_it_exists() {
            let gate = Arc::new(tokio::sync::Notify::new());
            let held = gate.clone();
            let backend = FakeBackend::slow(move |command, _| -> Reply {
                let wait = (command == "agent_spawn").then(|| held.clone());
                Box::pin(async move { if let Some(wait) = wait { wait.notified().await; } Ok(Value::Null) })
            });
            let models = load(&backend, profile(Provider::Claude, ""));
            settle().await;
            models.abort();
            settle().await;
            assert_eq!((backend.count("agent_spawn"), backend.count("agent_kill")), (1, 0));
            gate.notify_one();
            settle().await;
            assert_eq!((backend.count("agent_kill"), backend.count("agent_write")), (1, 0));
        }
    }
}
