//! Lo que se escribe al servidor ACP de Antigravity y la lectura de lo que ofrece. De `src/acpProtocol.ts` y de la primera
//! parte de `src/antigravityChat.ts`. No pasa por aquí ninguna credencial.
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::chat::{normalize_effort_choice, normalize_model_choice, ModelInfo, OutgoingImage};
use crate::json::{list, record, Fields, Json};
use crate::launch::browser::BrowserConfig;
use crate::session::ModeChoice;
use crate::text::{len16, script_regex};

// --- Lo que se manda ---------------------------------------------------------------

pub(super) fn request_line(id: u64, method: &str, params: Value) -> Value { json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }) }
pub(super) fn notification_line(method: &str, params: Value) -> Value { json!({ "jsonrpc": "2.0", "method": method, "params": params }) }
pub(super) fn reply_line(id: &Value, result: Value) -> Value { json!({ "jsonrpc": "2.0", "id": id, "result": result }) }
pub(super) fn rejection_line(id: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Unsupported client method" } })
}

/// Una imagen que se puede mandar o enseñar: de un tipo conocido, en base64 y sin pasar de 32 MiB.
pub(super) fn valid_image(kind: &str, data: &str) -> bool {
    let body = data.trim_end_matches('=');
    matches!(kind, "image/png" | "image/jpeg" | "image/webp" | "image/gif") && data.len() <= 32 * 1024 * 1024 && data.len() - body.len() <= 2
        && body.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
}

/// Un mensaje de la persona como bloques de ACP.
pub fn acp_prompt(text: &str, images: &[OutgoingImage], supported: bool) -> Result<Vec<Value>, String> {
    if !images.is_empty() && !supported { return Err("Esta versión de Antigravity no admite imágenes. Tus adjuntos se conservan.".into()); }
    let mut prompt = if text.is_empty() { Vec::new() } else { vec![text_block(text)] };
    for image in images {
        if !valid_image(&image.media_type, &image.data) { return Err("Una imagen no tiene un formato válido para Antigravity.".into()); }
        prompt.push(json!({ "type": "image", "mimeType": image.media_type, "data": image.data }));
    }
    Ok(prompt)
}

pub(super) fn text_block(text: &str) -> Value { json!({ "type": "text", "text": text }) }

/// Un servidor de herramientas para la sesión. Lo que va en `env` no se ve en la línea de comandos.
pub fn acp_mcp_server(name: &str, config: &BrowserConfig, env: &[(&str, &str)]) -> Result<Value, String> {
    let named = name.starts_with(|letter: char| letter.is_ascii_lowercase()) && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    if !named || config.command.is_empty() { return Err("Configuración MCP no válida.".into()); }
    let env: Vec<Value> = env.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
    Ok(json!({ "name": name, "command": config.command, "args": config.args, "env": env }))
}

/// La misma carpeta: en Windows no importan las mayúsculas ni el sentido de las barras.
pub fn same_acp_cwd(left: &str, right: &str) -> bool {
    let normalize = |path: &str| {
        let drive = path.as_bytes();
        let windows = path.starts_with("\\\\") || path.starts_with("//")
            || drive.len() > 2 && drive[0].is_ascii_alphabetic() && drive[1] == b':' && matches!(drive[2], b'/' | b'\\');
        if windows { return path.replace('\\', "/").trim_end_matches('/').to_lowercase(); }
        let path = path.trim_end_matches('/');
        if path.is_empty() { "/".into() } else { path.to_string() }
    };
    normalize(left) == normalize(right)
}

// --- Lo que ofrece la sesión -------------------------------------------------------

/// Una opción de la sesión (el modelo, el esfuerzo…) con el valor que tiene y los que admite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpConfig { pub id: String, pub category: String, pub current: String, pub options: Vec<ConfigValue> }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigValue { pub value: String, pub name: String, pub description: String }

impl AcpConfig { pub fn offers(&self, value: &str) -> bool { self.options.iter().any(|option| option.value == value) } }

pub fn acp_configs(raw: &Value) -> Vec<AcpConfig> {
    list(raw).iter().filter_map(|item| {
        let (id, current) = (item.field("id").as_str()?, item.field("currentValue").as_str()?);
        if item.text("type") != "select" { return None; }
        // Los valores pueden venir agrupados.
        let values = item.list("options").iter().flat_map(|option| option.field("options").as_array().map_or(std::slice::from_ref(option), Vec::as_slice));
        let options = values.filter_map(|option| {
            let (value, name) = (option.field("value").as_str()?, option.field("name").as_str()?);
            Some(ConfigValue { value: value.into(), name: name.into(), description: option.text("description").into() })
        }).collect();
        Some(AcpConfig { id: id.into(), category: item.text("category").into(), current: current.into(), options })
    }).collect()
}

pub fn model_config(configs: &[AcpConfig]) -> Option<&AcpConfig> { configs.iter().find(|config| config.category == "model" || config.id == "model") }

pub fn effort_config(configs: &[AcpConfig]) -> Option<&AcpConfig> {
    let effort = |name: &str| matches!(name, "thought_level" | "reasoning_effort" | "effort");
    configs.iter().find(|config| effort(&config.category) || effort(&config.id))
}

/// Los modelos de la cuenta. `legacy` es donde los anuncian los servidores que no los dan como una opción.
pub fn acp_models(configs: &[AcpConfig], legacy: &Value) -> Vec<ModelInfo> {
    let offered: Vec<ConfigValue> = match model_config(configs) {
        Some(config) => config.options.clone(),
        None => legacy.list("availableModels").iter().filter_map(record)
            .map(|item| ConfigValue { value: item.text("modelId").into(), name: item.text("name").into(), description: item.text("description").into() }).collect(),
    };
    let efforts: Vec<String> = effort_config(configs).map(|config| &config.options[..]).unwrap_or_default().iter()
        .filter(|option| normalize_effort_choice(Some(&option.value)).as_ref() == Some(&option.value)).map(|option| option.value.clone()).collect();
    let mut models: Vec<ModelInfo> = Vec::new();
    for item in offered {
        let Some(id) = normalize_model_choice(Some(&item.value)).filter(|id| !models.iter().any(|model| model.value == *id)) else { continue };
        models.push(ModelInfo {
            value: id.clone(), resolved_model: id.clone(), display_name: if item.name.is_empty() { id } else { item.name }, description: item.description,
            featured: true, efforts: efforts.clone(), ..ModelInfo::default()
        });
    }
    models
}

/// Los modos de permisos que se pueden elegir. Los de solo lectura no se ofrecen: aún no se ha comprobado que Antigravity
/// los cumpla y no se debe prometer.
pub fn acp_modes(raw: &Value) -> Vec<ModeChoice> {
    static READ_ONLY: LazyLock<Regex> = LazyLock::new(|| script_regex("(?i)plan|architect|read.?only"));
    raw.list("availableModes").iter().filter_map(|item| {
        let (id, name) = (item.field("id").as_str()?, item.field("name").as_str()?);
        if READ_ONLY.is_match(&format!("{id} {name}")) { return None; }
        Some(ModeChoice { value: id.into(), label: name.into(), description: Some(item.text("description").into()) })
    }).collect()
}

/// El plan de la cuenta («Google AI Pro»), si la respuesta lo trae.
pub fn antigravity_tier(result: &Json) -> Option<String> {
    let name = crate::text::trim(result.field("_meta").field("antigravity").field("tier").text("name"));
    (!name.is_empty() && len16(name) <= 100 && !name.bytes().any(|byte| byte.is_ascii_control())).then(|| name.to_string())
}
