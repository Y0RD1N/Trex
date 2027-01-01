//! Protocolo de Codex en modo chat (`codex app-server`). De `src/codexChat.ts`.
//!
//! Codex habla JSON-RPC por líneas: Trex abre o reanuda un hilo, empieza turnos y responde a las
//! peticiones de permiso. Aquí están las líneas que se le mandan y la lectura de lo que ofrece. Lo que
//! va contando de la conversación se aplica al estado en `reducer`, y cada elemento, en `items`.
use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::chat::models::speed_hint;
use crate::chat::references::image_reference;
use crate::chat::{choice_answers, FastSpeed, ModelInfo, OutgoingImage, QuestionChoice, SkillInfo};
use crate::json::{list, stringify, truthy, Fields, Json};
use crate::queue::InboxPart;
use crate::text::{is_space, trim};

/// Un texto que falta y uno vacío cuentan igual.
pub(super) fn filled(value: &Option<String>) -> Option<&str> { value.as_deref().filter(|text| !text.is_empty()) }

// --- Lanzamiento --------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CodexLaunch {
    /// Argumentos del proceso: el subcomando y las opciones de configuración.
    pub flags: Vec<String>,
    /// Conversación indicada en el perfil (`resume <id>`).
    pub resume_id: Option<String>,
    /// Ajustes del hilo que en la terminal serían opciones del CLI.
    pub thread: Json,
    /// Opciones del perfil que el chat no usa.
    pub ignored: Vec<String>,
}

/// Sin esta función, Codex solo pregunta con opciones en el modo planificar; con ella, también al
/// trabajar. Codex la marca «en desarrollo» y avisa al arrancar.
pub const QUESTIONS_FEATURE: &str = "default_mode_request_user_input";

const SANDBOXES: [&str; 3] = ["read-only", "workspace-write", "danger-full-access"];
const APPROVALS: [&str; 4] = ["untrusted", "on-failure", "on-request", "never"];
static UUID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").expect("expresión fija"));

/// Separa los argumentos libres de un perfil respetando comillas, como el backend. La barra invertida
/// solo escapa dentro de comillas dobles (fuera es parte de las rutas de Windows). `None` si una
/// comilla queda abierta.
pub fn split_profile_args(input: &str) -> Option<Vec<String>> {
    let (mut args, mut current, mut started) = (Vec::new(), String::new(), false);
    let mut letters = input.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\'' => loop {
                match letters.next()? { '\'' => break, inner => current.push(inner) }
            },
            '"' => loop {
                match letters.next()? {
                    '"' => break,
                    '\\' => current.push(letters.next_if(|next| matches!(next, '"' | '\\')).unwrap_or('\\')),
                    inner => current.push(inner),
                }
            },
            space if is_space(space) => {
                if started { args.push(std::mem::take(&mut current)); }
                started = false;
                continue;
            }
            other => current.push(other),
        }
        started = true;
    }
    if started { args.push(current); }
    Some(args)
}

/// Traduce los argumentos del perfil al servidor de Codex. `None` si el perfil pide algo que solo
/// existe en la terminal (otro subcomando, un servidor remoto, perfiles de configuración…).
pub fn codex_launch(profile_args: Option<&str>) -> Option<CodexLaunch> {
    let args = split_profile_args(profile_args.unwrap_or(""))?;
    let mut launch = CodexLaunch { flags: vec!["app-server".into()], ..CodexLaunch::default() };
    let mut rest = args.iter().map(String::as_str).peekable();
    let mut first = true;
    while let Some(arg) = rest.next() {
        let (name, inline) = match arg.split_once('=') { Some((name, value)) if arg.starts_with("--") => (name, Some(value)), _ => (arg, None) };
        let mut value = || inline.or_else(|| rest.next());
        match name {
            "-c" | "--config" | "--enable" | "--disable" => {
                let option = value()?;
                launch.flags.extend([if name == "--config" { "-c" } else { name }.to_string(), option.to_string()]);
            }
            "--strict-config" => launch.flags.push(name.into()),
            "-m" | "--model" => launch.set("model", value().filter(|model| !model.is_empty())?),
            "-s" | "--sandbox" => launch.set("sandbox", value().filter(|sandbox| SANDBOXES.contains(sandbox))?),
            "-a" | "--ask-for-approval" => launch.set("approvalPolicy", value().filter(|approval| APPROVALS.contains(approval))?),
            "--full-auto" => launch.permissions(NativePermissions { sandbox: "workspace-write", approval_policy: "on-request" }),
            "--dangerously-bypass-approvals-and-sandbox" | "--yolo" => {
                launch.permissions(NativePermissions { sandbox: "danger-full-access", approval_policy: "never" });
            }
            "--search" => launch.flags.extend(["-c".to_string(), "web_search=\"live\"".to_string()]),
            "-C" | "--cd" => launch.set("cwd", value().filter(|cwd| !cwd.is_empty())?),
            "--no-alt-screen" | "--no-daemon" => {}
            "-i" | "--image" | "--add-dir" => launch.ignored.push(trim(&format!("{name} {}", value().unwrap_or(""))).to_string()),
            "resume" if first => {
                launch.resume_id = rest.next_if(|id| UUID.is_match(id)).map(str::to_string);
                if launch.resume_id.is_none() { rest.next_if_eq(&"--last"); }
            }
            // Otros subcomandos, mensajes iniciales u opciones solo de la terminal.
            _ => return None,
        }
        first = false;
    }
    // Las preguntas con opciones se responden en el chat, salvo que el perfil las apague.
    let decided = launch.flags.windows(2).any(|pair| matches!(pair[0].as_str(), "--enable" | "--disable") && pair[1] == QUESTIONS_FEATURE);
    if !decided { launch.flags.extend(["--enable".to_string(), QUESTIONS_FEATURE.to_string()]); }
    Some(launch)
}

impl CodexLaunch {
    fn set(&mut self, key: &str, value: &str) { self.thread.insert(key.into(), json!(value)); }

    fn permissions(&mut self, permissions: NativePermissions) {
        self.set("sandbox", permissions.sandbox);
        self.set("approvalPolicy", permissions.approval_policy);
    }
}

/// Aviso de funciones «en desarrollo» sin la que activa Trex para las preguntas: `None` si solo
/// hablaba de ella.
pub fn visible_warning(message: &str) -> Option<String> {
    let listed = message.strip_prefix("Under-development features enabled: ").and_then(|rest| rest.split_once('.')).filter(|(features, _)| !features.is_empty());
    let Some((features, _)) = listed else { return Some(message.to_string()) };
    let others: Vec<&str> = features.split(',').enumerate().map(|(index, feature)| if index > 0 { feature.trim_start_matches(is_space) } else { feature })
        .filter(|feature| !matches!(trim(feature), "" | QUESTIONS_FEATURE)).collect();
    (!others.is_empty()).then(|| message.replacen(features, &others.join(", "), 1))
}

/// El perfil puede abrirse como chat.
pub fn codex_chat_supported(profile_args: Option<&str>) -> bool { codex_launch(profile_args).is_some() }

// --- Mensajes hacia Codex -----------------------------------------------------

pub fn request_line(id: u64, method: &str, params: &Value) -> String { stringify(&json!({ "id": id, "method": method, "params": params })) }

pub fn notification_line(method: &str, params: Option<&Value>) -> String {
    stringify(&match params { Some(params) => json!({ "method": method, "params": params }), None => json!({ "method": method }) })
}

/// El `id` de una petición de Codex se devuelve como llegó: puede ser un número o un texto.
pub fn result_line(id: &Value, result: &Value) -> String { stringify(&json!({ "id": id, "result": result })) }

pub fn error_line(id: &Value, message: &str) -> String { stringify(&json!({ "id": id, "error": { "code": -32601, "message": message } })) }

/// Notificaciones que el chat no usa: se piden apagadas para no recibirlas.
pub const OPT_OUT_NOTIFICATIONS: [&str; 10] = [
    "hook/started", "hook/completed", "mcpServer/startupStatus/updated", "remoteControl/status/changed",
    "rawResponseItem/completed", "rawResponse/completed", "app/list/updated", "fs/changed", "deprecationNotice",
    "item/commandExecution/terminalInteraction",
];

fn text_input(text: &str) -> Value { json!({ "type": "text", "text": text, "text_elements": [] }) }

fn image_input(image: &OutgoingImage) -> Value { json!({ "type": "image", "url": format!("data:{};base64,{}", image.media_type, image.data) }) }

pub fn user_input(value: &str, images: &[OutgoingImage], skills: &[SkillInfo]) -> Vec<Value> {
    let mut input: Vec<Value> = images.iter().enumerate().flat_map(|(index, image)| [text_input(&image_reference(index)), image_input(image)]).collect();
    if !value.is_empty() { input.push(text_input(value)); }
    // Las skills nombradas con `$nombre` se adjuntan para que Codex cargue sus instrucciones.
    input.extend(skills.iter().map(|skill| json!({ "type": "skill", "name": skill.name, "path": skill.path })));
    input
}

/// Mensajes de la cola entregados como un solo turno, cada imagen junto a su mensaje.
pub fn inbox_input(parts: &[InboxPart]) -> Vec<Value> {
    parts.iter().map(|part| match part { InboxPart::Text { text } => text_input(text), InboxPart::Image { image } => image_input(image) }).collect()
}

/// Mensaje de `/init`: el mismo encargo que hace la terminal de Codex.
pub const INIT_PROMPT: &str = concat!(
    "Genera un archivo AGENTS.md en la raíz del repositorio que sirva de guía para quien contribuya, sea una persona o un agente.",
    " Explora el proyecto y documenta de forma breve y concreta: estructura y módulos principales; cómo instalar, compilar, ejecutar y probar;",
    " convenciones de estilo y de nombres; cómo escribir y ejecutar los tests; y pautas para commits y pull requests.",
    " Usa títulos en Markdown, sé específico de este repositorio y evita las generalidades. Si ya existe un AGENTS.md, mejóralo en lugar de reemplazarlo.",
);

// --- Modos de permisos --------------------------------------------------------

/// Los permisos de un hilo con los nombres de Codex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativePermissions { pub sandbox: &'static str, pub approval_policy: &'static str }

impl NativePermissions {
    /// Los de un modo del chat. Los modos son los preajustes de Codex: solo lectura, automático,
    /// acceso total y planificar.
    pub fn of_mode(mode: &str) -> Self {
        match mode {
            "read-only" => Self { sandbox: "read-only", approval_policy: "on-request" },
            "full" => Self { sandbox: "danger-full-access", approval_policy: "never" },
            _ => Self { sandbox: "workspace-write", approval_policy: "on-request" },
        }
    }

    /// Los que confirma Codex al abrir un hilo. Nunca se deducen de lo que se pidió: sin una respuesta
    /// clara no hay confirmación.
    pub fn confirmed(response: &Value) -> Option<Self> {
        let sandbox = match response.field("sandboxPolicy") { Value::Null => response.field("sandbox"), policy => policy };
        let sandbox = match sandbox.as_str().unwrap_or_else(|| sandbox.text("type")) {
            "readOnly" | "read-only" => "read-only",
            "workspaceWrite" | "workspace-write" => "workspace-write",
            "dangerFullAccess" | "danger-full-access" => "danger-full-access",
            _ => return None,
        };
        let approval_policy = APPROVALS.into_iter().find(|known| *known == response.text("approvalPolicy"))?;
        Some(Self { sandbox, approval_policy })
    }

    fn sandbox_policy(self) -> Value {
        match self.sandbox {
            "read-only" => json!({ "type": "readOnly", "networkAccess": false }),
            "danger-full-access" => json!({ "type": "dangerFullAccess" }),
            _ => json!({ "type": "workspaceWrite", "writableRoots": [], "networkAccess": false, "excludeTmpdirEnvVar": false, "excludeSlashTmp": false }),
        }
    }
}

/// Lo elegido en el chat para los siguientes turnos. Lo que falta lo decide el hilo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices { pub mode: Option<String>, pub model: Option<String>, pub effort: Option<String>, pub fast: Option<bool> }

/// Lo que usa el hilo ahora mismo.
#[derive(Debug, Clone, Copy, Default)]
pub struct Current<'a> { pub model: Option<&'a str>, pub effort: Option<&'a str>, pub fast_tier: Option<&'a str> }

/// Ajustes del siguiente turno según lo elegido en el chat.
pub fn turn_overrides(choices: &Choices, current: Current) -> Json {
    let mut overrides = Json::new();
    let mut set = |key: &str, value: Value| { overrides.insert(key.into(), value); };
    if let Some(model) = filled(&choices.model) { set("model", json!(model)); }
    if let Some(effort) = filled(&choices.effort) { set("effort", json!(effort)); }
    // El nivel de servicio queda en el hilo; «default» es la velocidad estándar.
    if let Some(fast) = choices.fast { set("serviceTier", json!(current.fast_tier.filter(|tier| fast && !tier.is_empty()).unwrap_or("default"))); }
    if let Some(mode) = filled(&choices.mode) {
        let permissions = NativePermissions::of_mode(mode);
        set("sandboxPolicy", permissions.sandbox_policy());
        set("approvalPolicy", json!(permissions.approval_policy));
        // El modo plan es un modo de colaboración y lleva consigo el modelo y el esfuerzo.
        if let Some(model) = choices.model.as_deref().or(current.model).filter(|model| !model.is_empty()) {
            set("collaborationMode", json!({ "mode": if mode == "plan" { "plan" } else { "default" },
                "settings": { "model": model, "reasoning_effort": choices.effort.as_deref().or(current.effort), "developer_instructions": null } }));
        }
    }
    overrides
}

/// Velocidad del hilo según su nivel de servicio: cualquiera distinto del estándar es la rápida.
pub(super) fn is_fast_tier(tier: &Value) -> bool { tier.as_str().is_some_and(|tier| !tier.is_empty() && tier != "default") }

/// Modo que corresponde a los ajustes reales del hilo.
pub(super) fn mode_of(settings: &Value) -> Option<&'static str> {
    if settings.field("collaborationMode").text("mode") == "plan" { return Some("plan"); }
    let sandbox = settings.record("sandboxPolicy").or_else(|| settings.record("sandbox")).map_or("", |sandbox| sandbox.text("type"));
    match if sandbox.is_empty() { settings.text("sandbox") } else { sandbox } {
        "" => None,
        // Sin límites del sandbox pero pidiendo permiso no es «Permitir todo».
        "dangerFullAccess" | "danger-full-access" => Some(if settings.get("approvalPolicy").is_some_and(|policy| policy != "never") { "auto" } else { "full" }),
        "readOnly" | "read-only" => Some("read-only"),
        _ => Some("auto"),
    }
}

// --- Respuestas a las peticiones de Codex -------------------------------------

/// Respuesta que acepta un permiso sin mostrar la tarjeta; `None` si la petición no es un permiso.
/// Con «Permitir todo» se aceptan solos los permisos, nunca las preguntas.
pub fn auto_approval(method: &str, params: &Value) -> Option<Value> {
    let known = matches!(method, "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" | "item/permissions/requestApproval");
    known.then(|| answer_result(method, params, true, false, &[]))
}

/// Lo que espera Codex como respuesta a una tarjeta de permiso o de preguntas.
pub fn answer_result(method: &str, input: &impl Fields, allowed: bool, remember: bool, choices: &[QuestionChoice]) -> Value {
    let decisions = input.list("availableDecisions");
    let offers = |decision: &str| decisions.is_empty() || decisions.iter().any(|entry| entry == decision || truthy(entry.field(decision)));
    match method {
        "item/tool/requestUserInput" => {
            let questions = input.list("questions");
            // Las preguntas que se dejaron sin responder no se mandan.
            let answers: Json = choices.iter().enumerate().filter(|_| allowed).filter_map(|(index, choice)| {
                let id = questions.get(index).map_or("", |question| question.text("id"));
                let values = choice_answers(choice);
                (!values.is_empty()).then(|| (if id.is_empty() { index.to_string() } else { id.to_string() }, json!({ "answers": values })))
            }).collect();
            json!({ "answers": answers })
        }
        "item/permissions/requestApproval" if allowed => {
            json!({ "permissions": input.record("permissions").cloned().unwrap_or_default(), "scope": if remember { "session" } else { "turn" } })
        }
        "item/permissions/requestApproval" => json!({ "permissions": {}, "scope": "turn" }),
        _ if !allowed => json!({ "decision": if offers("decline") { "decline" } else { "cancel" } }),
        _ if !remember => json!({ "decision": "accept" }),
        _ if offers("acceptForSession") => json!({ "decision": "acceptForSession" }),
        _ => match decisions.iter().find(|entry| truthy(entry.field("acceptWithExecpolicyAmendment"))) {
            Some(amendment) => json!({ "decision": amendment }),
            None => json!({ "decision": "accept" }),
        },
    }
}

/// Opción de «permitir siempre» que admite la petición.
pub(super) fn remember_option(method: &str, params: &Value) -> Vec<Value> {
    let session = |label: &str| vec![json!({ "type": "session", "label": label })];
    let decisions = params.list("availableDecisions");
    match method {
        "item/fileChange/requestApproval" => session("Permitir ediciones en esta sesión"),
        "item/permissions/requestApproval" => session("Permitir en esta sesión"),
        _ if decisions.is_empty() || decisions.iter().any(|entry| entry == "acceptForSession") => session("Permitir en esta sesión"),
        _ if decisions.iter().any(|entry| truthy(entry.field("acceptWithExecpolicyAmendment"))) => {
            vec![json!({ "type": "rule", "label": "Permitir siempre este comando" })]
        }
        _ => Vec::new(),
    }
}

/// Quita el envoltorio del shell (`/bin/zsh -lc "…"`) para mostrar el comando.
pub fn shell_command(command: &str) -> String {
    static WRAPPER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\S*sh\S*\s+-l?c\s+(?:'((?s:.*))'|"((?s:.*))")$"#).expect("expresión fija"));
    static ESCAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\\(["\\$`])"#).expect("expresión fija"));
    let Some(wrapped) = WRAPPER.captures(trim(command)) else { return command.to_string() };
    match (wrapped.get(1), wrapped.get(2)) {
        (Some(single), _) => single.as_str().replace(r"'\''", "'"),
        (_, Some(double)) => ESCAPED.replace_all(double.as_str(), "$1").into_owned(),
        _ => command.to_string(),
    }
}

// --- Catálogo de modelos ------------------------------------------------------

/// Catálogo de `model/list`; `windows` son las ventanas de contexto de la caché de Codex.
pub fn parse_codex_models(raw: &Value, windows: &BTreeMap<String, u64>) -> Vec<ModelInfo> {
    list(raw).iter().filter(|model| !model.text("id").is_empty() && !model.flag("hidden")).map(|model| {
        let or_id = |key: &str| match model.text(key) { "" => model.text("id"), value => value }.to_string();
        let value = or_id("model");
        ModelInfo {
            context_window: windows.get(&value).copied().filter(|tokens| *tokens > 0),
            resolved_model: value.clone(),
            value,
            display_name: or_id("displayName"),
            description: model.text("description").to_string(),
            efforts: model.list("supportedReasoningEfforts").iter().map(|option| option.text("reasoningEffort")).filter(|effort| !effort.is_empty())
                .map(str::to_string).collect(),
            featured: true,
            default_effort: Some(model.text("defaultReasoningEffort")).filter(|effort| !effort.is_empty()).map(str::to_string),
            fast: fast_speed_of(model),
            ..ModelInfo::default()
        }
    }).collect()
}

/// Nivel de servicio rápido del modelo (`serviceTiers`; antes, `additionalSpeedTiers`).
fn fast_speed_of(model: &Value) -> Option<FastSpeed> {
    if let Some(tier) = model.list("serviceTiers").iter().find(|entry| is_fast_tier(entry.field("id"))) {
        return Some(FastSpeed { tier: tier.text("id").to_string(), hint: speed_hint(tier.text("description")) });
    }
    model.list("additionalSpeedTiers").iter().any(|tier| tier == "fast").then(|| FastSpeed { tier: "fast".into(), hint: speed_hint("") })
}
