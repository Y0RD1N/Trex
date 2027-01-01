//! El navegador de pruebas y el de la persona. De `src/browser.ts` y `src/browserConnection.ts`.
//!
//! También están aquí los modos de permiso de las pasarelas (escritorio, accesibilidad, aplicaciones) y los
//! archivos que devuelven sus herramientas.
use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{api, lock, wsl_path, Launcher};
use crate::json::{stringify, Fields, Json};
use crate::text::{is_space, len16, one_line, trim};

/// Lo que puede hacer una pasarela según el modo del chat: mirar, actuar con permiso o actuar sin preguntar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserMode { Observe, Qa, Full }

/// Una pasarela por stdio: el ejecutable de Trex y sus argumentos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserConfig { pub command: String, pub args: Vec<String> }

/// Nombre del servidor MCP que ve el asistente (sus herramientas son `mcp__trex_chrome__…`).
pub const CHROME_SERVER: &str = "trex_chrome";
pub const LAB_READ_TOOLS: [&str; 7] = ["lab_tabs", "lab_read", "lab_logs", "lab_check", "lab_screenshot", "lab_audit", "lab_compare"];
/// Su token viaja en el entorno del asistente, nunca en la línea de comandos.
pub const CHROME_TOKEN_ENV: &str = "TREX_CHROME_TOKEN";
/// Trex CLI recibe también la dirección del puente en su entorno.
pub const CHROME_URL_ENV: &str = "TREX_CHROME_URL";
/// Las herramientas que solo miran. Debe coincidir con `OBSERVE_TOOLS` de `browser_bridge.rs`.
pub const CHROME_READ_TOOLS: [&str; 12] = ["tabs_list", "read_page", "screenshot", "wait_for", "find", "extract", "read_pdf", "full_page", "history",
    "read_console", "network_summary", "wait_until"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeHttp { pub url: String, pub token: String }

/// Para los asistentes sin MCP por HTTP: el adaptador de Trex y el token que debe ir en su entorno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeStdio { pub command: String, pub args: Vec<String>, pub token: String, pub env: BTreeMap<String, String> }

/// Lo que la extensión sabe del chat: su nombre, para el grupo de pestañas que le abre, y la carpeta del
/// proyecto, la única desde la que puede subir archivos a una página.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChromeChat<'a> { pub label: Option<&'a str>, pub cwd: Option<&'a str> }

pub fn browser_mode(mode: Option<&str>, planning_only: bool) -> BrowserMode {
    match mode {
        _ if planning_only => BrowserMode::Observe,
        Some("plan" | "read-only") => BrowserMode::Observe,
        Some("full" | "bypassPermissions") => BrowserMode::Full,
        _ => BrowserMode::Qa,
    }
}

/// Planificar o solo lectura es mirar. En otro modo, las acciones pasan por los permisos del propio asistente.
pub fn chrome_mode(mode: Option<&str>, planning_only: bool) -> &'static str {
    if browser_mode(mode, planning_only) == BrowserMode::Observe { "observe" } else { "full" }
}

pub fn chrome_env(value: Option<&ChromeHttp>) -> BTreeMap<String, String> {
    value.map(|chrome| (CHROME_TOKEN_ENV.to_string(), chrome.token.clone())).into_iter().collect()
}

/// Trex CLI habla MCP por HTTP él mismo: recibe la dirección y el token en su entorno, nunca en un mensaje.
pub fn trex_cli_chrome_env(value: Option<&ChromeHttp>) -> BTreeMap<String, String> {
    let mut env = chrome_env(value);
    if let Some(chrome) = value { env.insert(CHROME_URL_ENV.into(), chrome.url.clone()); }
    env
}

pub fn claude_chrome_server(value: &ChromeHttp) -> Value {
    json!({ "type": "http", "url": value.url, "headers": { "Authorization": format!("Bearer ${{{CHROME_TOKEN_ENV}}}") } })
}

/// Nombre del chat para su grupo de pestañas: sin caracteres de control y como mucho 100 bytes, sin partir un
/// carácter. Nada si no queda nombre.
pub fn chrome_chat_label(value: Option<&str>) -> Option<String> {
    let clean = one_line(&value?.replace(|letter: char| letter.is_ascii_control(), " "));
    let end = clean.char_indices().map(|(at, letter)| at + letter.len_utf8()).take_while(|end| *end <= 100).last()?;
    Some(trim(&clean[..end]).to_string())
}

/// Un asistente dentro de WSL lanza el ejecutable de Windows por su ruta de `/mnt`.
pub fn browser_config_for_shell(config: &BrowserConfig, shell: &str) -> BrowserConfig {
    let command = if shell == "wsl" { wsl_path(&config.command) } else { None };
    BrowserConfig { command: command.unwrap_or_else(|| config.command.clone()), args: config.args.clone() }
}

fn pattern(text: &str) -> Regex { Regex::new(text).expect("expresión fija") }
static ARTIFACT_ID: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[a-zA-Z0-9_:.\-]{1,256}$"));
static CHECKSUM: LazyLock<Regex> = LazyLock::new(|| pattern(r"^([a-fA-F0-9]{64})?$"));
static MIME_TYPE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Za-z0-9!#$&^_.+\-]+/[A-Za-z0-9!#$&^_.+\-]+$"));

/// El entero, si JavaScript puede representarlo sin perder nada.
fn safe_integer(value: &Value) -> Option<i64> {
    value.as_f64().filter(|number| number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0).map(|number| number as i64)
}

fn artifact(raw: &Value) -> Option<Value> {
    let item = raw.as_object()?;
    let present = |first: &str, second: &str| item.get(first).filter(|value| !value.is_null()).or_else(|| item.get(second));
    let id = present("id", "artifactId")?.as_str().filter(|id| ARTIFACT_ID.is_match(id) && !id.contains(".."))?;
    let mime = item.text("mimeType");
    if len16(mime) > 128 || !MIME_TYPE.is_match(mime) { return None; }
    let mut artifact = Json::from_iter([("id".to_string(), json!(id))]);
    // Los ligeros que reciben los asistentes no llevan suma ni tamaño: que falten vale; que estén mal, no.
    if let Some(checksum) = item.get("sha256") {
        artifact.insert("sha256".into(), json!(checksum.as_str().filter(|checksum| CHECKSUM.is_match(checksum))?));
    }
    artifact.insert("mimeType".into(), json!(mime));
    if let Some(size) = present("sizeBytes", "bytes") {
        artifact.insert("sizeBytes".into(), json!(safe_integer(size).filter(|size| *size >= 0)?));
    }
    for side in ["width", "height"] {
        if let Some(length) = safe_integer(item.field(side)).filter(|length| *length > 0) { artifact.insert(side.into(), json!(length)); }
    }
    artifact.insert("kind".into(), json!(item.field("kind").as_str().unwrap_or("artifact")));
    artifact.insert("storage".into(), json!(if item.text("storage") == "local" { "local" } else { "broker" }));
    let provenance = item.get("provenance").filter(|value| !value.is_null()).cloned();
    let origin = || ["projectId", "profile"].into_iter().filter_map(|key| Some((key.to_string(), item.get(key)?.clone()))).collect::<Json>();
    artifact.insert("provenance".into(), provenance.unwrap_or_else(|| Value::Object(origin())));
    Some(Value::Object(artifact))
}

/// Los archivos (capturas, vídeos…) que devolvió una herramienta, solo con sus datos.
pub fn browser_artifacts(value: &Value) -> Vec<Value> { crate::json::list(value).iter().take(32).filter_map(artifact).collect() }

const ARTIFACT_TEXT_LIMIT: usize = 262_144;

/// Busca los archivos en el resultado de una herramienta. Solo lee sus datos: los bytes de una imagen no
/// llegan nunca al chat.
pub fn browser_result_artifacts(raw: &Value) -> Vec<Value> {
    if let Value::String(text) = raw {
        if len16(text) > ARTIFACT_TEXT_LIMIT { return Vec::new(); }
        return serde_json::from_str(text).map(|parsed| browser_result_artifacts(&parsed)).unwrap_or_default();
    }
    let direct = browser_artifacts(raw.field("artifacts"));
    if !direct.is_empty() { return direct; }
    let structured = browser_artifacts(raw.field("structuredContent").field("artifacts"));
    if !structured.is_empty() { return structured; }
    let content = raw.field("content");
    if content.is_string() { return browser_result_artifacts(content); }
    for block in crate::json::list(content).iter().take(32) {
        let text = block.text("text");
        if block.text("type") != "text" || len16(text) > ARTIFACT_TEXT_LIMIT { continue; }
        let Ok(parsed) = serde_json::from_str::<Value>(text) else { continue };
        let own = parsed.field("artifacts");
        let found = browser_artifacts(if own.is_null() { parsed.field("structuredContent").field("artifacts") } else { own });
        if !found.is_empty() { return found; }
    }
    Vec::new()
}

const RESULT_TEXT_LIMIT: usize = 8 * 1024 * 1024;

/// El resultado de una herramienta como texto para el chat: las imágenes se quedan en una nota.
pub fn browser_tool_result_text(raw: &Value) -> String {
    let parsed;
    let value = match raw {
        Value::String(text) if len16(text) > RESULT_TEXT_LIMIT => return "[Resultado del navegador omitido por tamaño]".into(),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(value) => { parsed = value; &parsed }
            Err(_) => return text.clone(),
        },
        other => other,
    };
    match value { Value::String(text) => text.clone(), other => stringify(&scrub(other, 0)) }
}

fn scrub(item: &Value, depth: usize) -> Value {
    if depth > 16 || item.as_str().is_some_and(|text| len16(text) > RESULT_TEXT_LIMIT) { return json!("[Contenido omitido]"); }
    match item {
        Value::String(text) if text.trim_start_matches(is_space).starts_with(['[', '{']) => match serde_json::from_str::<Value>(text) {
            Ok(inner) => scrub(&inner, depth + 1),
            Err(_) => item.clone(),
        },
        Value::Array(entries) => entries.iter().take(128).map(|entry| scrub(entry, depth + 1)).collect(),
        Value::Object(object) => {
            let data = object.field("data").is_string();
            if object.text("type") == "image" || (data && (object.text("type") == "base64" || object.text("mimeType").starts_with("image/"))) {
                let mime = object.get("mimeType").filter(|mime| !mime.is_null()).cloned().unwrap_or_else(|| json!("image/*"));
                return json!({ "type": "image", "mimeType": mime, "text": "[Imagen de herramienta]" });
            }
            object.iter().map(|(key, entry)| (key.clone(), scrub(entry, depth + 1))).collect()
        }
        _ => item.clone(),
    }
}

/// Qué parte de «Tu navegador» está activa.
#[derive(Default)]
pub(super) struct Chrome {
    /// El puente de la extensión, las pruebas o ambos está escuchando.
    ready: bool,
    lab: bool,
}

impl Launcher {
    /// Consulta inmediata, sin esperas: con la función apagada (lo normal), abrir un chat no hace ninguna
    /// llamada de más ni cambia el orden de su arranque.
    pub fn chrome_available(&self) -> bool { lock(&self.chrome).ready }

    pub fn set_chrome_available(&self, ready: bool, lab: bool) { *lock(&self.chrome) = Chrome { ready, lab }; }

    /// Pregunta si la función está activa. Hay que hacerlo al arrancar y cada vez que el puente avise de un
    /// cambio (`browser-bridge://status`). Donde no hay navegador el comando falla y cuenta como apagada.
    pub async fn refresh_chrome(&self) {
        let status = api::browser_bridge_status(&*self.backend).await.unwrap_or_default();
        self.set_chrome_available((status.enabled || status.lab_enabled) && status.running, status.lab_enabled);
    }

    /// Acceso al navegador de la persona y a las pruebas aisladas. Nada si la función está apagada o no se
    /// puede preparar: el chat sigue sin ella y sin avisos, porque es un extra y no debe impedir que arranque.
    pub async fn connect_chrome(&self, session_id: &str, mode: Option<&str>, planning_only: bool, shell: &str, chat: ChromeChat<'_>) -> Option<ChromeHttp> {
        // Un asistente dentro de WSL no alcanza el puerto local de Windows.
        if shell == "wsl" { return None; }
        let (label, cwd) = chat.arguments();
        let session = api::browser_bridge_mcp_session(&*self.backend, session_id, chrome_mode(mode, planning_only), label.as_deref(), cwd).await.ok()??;
        Some(ChromeHttp { url: session.url, token: session.token })
    }

    /// Igual que `connect_chrome`, para los asistentes que solo hablan MCP por stdio (Antigravity).
    pub async fn connect_chrome_stdio(&self, session_id: &str, mode: Option<&str>, planning_only: bool, shell: &str, chat: ChromeChat<'_>) -> Option<ChromeStdio> {
        if shell == "wsl" { return None; }
        let (label, cwd) = chat.arguments();
        let session = api::browser_bridge_mcp_stdio(&*self.backend, session_id, chrome_mode(mode, planning_only), label.as_deref(), cwd).await.ok()??;
        let env = BTreeMap::from([(CHROME_TOKEN_ENV.to_string(), session.token.clone())]);
        Some(ChromeStdio { command: session.command, args: session.args, token: session.token, env })
    }

    /// Al cerrar un chat se elimina su perfil temporal, incluso si el puerto está ocupado. Sus pestañas
    /// personales quedan abiertas y sin dueño en la extensión.
    pub fn end_chrome_session(&self, session_id: &str) {
        let wanted = { let chrome = lock(&self.chrome); chrome.ready || chrome.lab };
        if wanted { api::send(&*self.backend, "browser_bridge_end_session", json!({ "session": session_id })); }
    }

    /// El modo del chat cambió: sus herramientas del navegador pasan a mirar o a manejar, sin reiniciar nada.
    pub fn sync_chrome_mode(&self, session_id: &str, mode: Option<&str>, planning_only: bool) {
        api::send(&*self.backend, "browser_bridge_set_mode", json!({ "session": session_id, "mode": chrome_mode(mode, planning_only) }));
    }
}

impl<'a> ChromeChat<'a> {
    fn arguments(&self) -> (Option<String>, Option<&'a str>) { (chrome_chat_label(self.label), self.cwd.map(trim).filter(|cwd| !cwd.is_empty())) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::fake::FakeBackend;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const ID: &str = "A0b1c2d3-1234-4567-8910-AbCdEf012345";

    /// Lo que devuelve el núcleo, lo que queda de ello y un archivo de Trex CLI, que ya viene con su forma final.
    fn core() -> Value {
        json!({ "artifactId": ID, "sha256": SHA, "mimeType": "image/png", "bytes": 2048, "width": 640, "height": 480, "kind": "screenshot", "projectId": "project-1", "profile": "BROWSER27", "createdAt": "2026-10-24" })
    }
    fn expected() -> Value {
        json!({ "id": ID, "sha256": SHA, "mimeType": "image/png", "sizeBytes": 2048, "width": 640, "height": 480, "kind": "screenshot", "storage": "broker", "provenance": { "projectId": "project-1", "profile": "BROWSER27" } })
    }
    fn cli() -> Value {
        json!({ "id": "local:Content.Hash-01", "sha256": SHA, "mimeType": "image/png", "sizeBytes": 2048, "width": 640, "height": 480, "kind": "image", "storage": "local",
            "provenance": { "brokerArtifactId": ID, "tool": { "name": "browser_take_screenshot" } } })
    }
    fn with(base: Value, changes: Value) -> Value {
        let mut data = base.as_object().unwrap().clone();
        data.extend(changes.as_object().unwrap().clone());
        Value::Object(data)
    }
    fn text_block(value: &Value) -> Value { json!({ "type": "text", "text": value.to_string() }) }

    #[test]
    fn planning_only_looks_and_the_rest_follows_the_permissions_of_the_chat() {
        for (mode, tools, chrome) in [(Some("plan"), BrowserMode::Observe, "observe"), (Some("read-only"), BrowserMode::Observe, "observe"), (Some("full"), BrowserMode::Full, "full"),
            (Some("bypassPermissions"), BrowserMode::Full, "full"), (Some("default"), BrowserMode::Qa, "full"), (Some("inventado"), BrowserMode::Qa, "full"), (Some(""), BrowserMode::Qa, "full"), (None, BrowserMode::Qa, "full")] {
            assert_eq!((browser_mode(mode, false), chrome_mode(mode, false)), (tools, chrome), "{mode:?}");
            assert_eq!((browser_mode(mode, true), chrome_mode(mode, true)), (BrowserMode::Observe, "observe"), "{mode:?}");
        }
    }

    #[test]
    fn the_name_of_a_chat_fits_without_breaking_a_character() {
        assert_eq!(chrome_chat_label(Some(&"🦖".repeat(100))), Some("🦖".repeat(25)));
        assert_eq!(chrome_chat_label(Some("Claude Code ·\n  Revisar\tla web ")).as_deref(), Some("Claude Code · Revisar la web"));
        for empty in [Some(""), Some("\n\r"), None] { assert_eq!(chrome_chat_label(empty), None); }
    }

    #[test]
    fn the_token_travels_in_the_environment_and_never_on_the_command_line() {
        let session = ChromeHttp { url: "http://127.0.0.1:7341/mcp".into(), token: "a".repeat(64) };
        assert_eq!(claude_chrome_server(&session), json!({ "type": "http", "url": session.url, "headers": { "Authorization": "Bearer ${TREX_CHROME_TOKEN}" } }));
        assert_eq!(chrome_env(Some(&session)), BTreeMap::from([("TREX_CHROME_TOKEN".into(), session.token.clone())]));
        assert_eq!(trex_cli_chrome_env(Some(&session)).get("TREX_CHROME_URL"), Some(&session.url));
        assert!(chrome_env(None).is_empty() && trex_cli_chrome_env(None).is_empty());
    }

    #[test]
    fn only_wsl_sees_the_program_through_its_own_path() {
        let config = |command: &str| BrowserConfig { command: command.into(), args: vec!["mcp".into(), r"D:\work\with spaces".into(), "literal;$() --flag".into()] };
        let native = r"C:\Program Files\Trex\trex.exe";
        assert_eq!(browser_config_for_shell(&config(native), "wsl"), config("/mnt/c/Program Files/Trex/trex.exe"));
        for shell in ["default", "powershell", "bash"] { assert_eq!(browser_config_for_shell(&config(native), shell), config(native)); }
        for command in ["trex", "/usr/local/bin/trex", "C:relative.exe", r"\\server\share\browser.exe"] { assert_eq!(browser_config_for_shell(&config(command), "wsl"), config(command)); }
    }

    #[test]
    fn files_keep_their_details_but_never_their_bytes_or_paths() {
        let private = json!({ "data": "imagen", "path": "C:/private/image.png", "token": "secreto" });
        assert_eq!(browser_artifacts(&json!([with(core(), private), cli()])), [expected(), cli()]);
        let lean = json!({ "artifactId": ID, "kind": "screenshot", "mimeType": "image/png" });
        let shown = json!({ "id": ID, "mimeType": "image/png", "kind": "screenshot", "storage": "broker", "provenance": {} });
        assert_eq!(browser_artifacts(&json!([lean])), [shown.clone()]);
        assert_eq!(browser_artifacts(&json!([with(lean.clone(), json!({ "sizeBytes": 12, "width": 0, "height": "480" }))])), [with(shown, json!({ "sizeBytes": 12 }))]);
        for bad in [json!({ "sha256": 42 }), json!({ "sha256": null }), json!({ "sha256": "g".repeat(64) }), json!({ "sizeBytes": -1 }), json!({ "sizeBytes": "12" }), json!({ "bytes": 1.5 }), json!({ "sizeBytes": 9_007_199_254_740_992_u64 }),
            json!({ "mimeType": null }), json!({ "mimeType": "image/png\n" }), json!({ "mimeType": "image/" }), json!({ "mimeType": "text/plain;secret=value" }), json!({ "artifactId": "../x" }), json!({ "id": "a b" }), json!({ "id": "" })] {
            assert_eq!(browser_artifacts(&json!([with(lean.clone(), bad.clone()), cli()])), [cli()], "{bad}");
        }
        assert_eq!(browser_artifacts(&Value::Array(vec![cli(); 40])).len(), 32);
        for other in [Value::Null, json!({}), json!("[]"), json!([null, false, 1, []])] { assert!(browser_artifacts(&other).is_empty()); }
    }

    #[test]
    fn files_are_found_wherever_each_assistant_leaves_them() {
        let own = json!({ "artifacts": [core()] });
        for raw in [own.clone(), json!({ "structuredContent": own }), json!({ "content": [text_block(&own)] }), json!({ "content": [text_block(&json!({ "structuredContent": own }))] }), json!({ "content": own.to_string() }),
            json!({ "artifacts": [{}], "structuredContent": own }), json!({ "structuredContent": { "artifacts": [{}] }, "content": [{ "type": "text", "text": "{roto" }, text_block(&own)] })] {
            assert_eq!(browser_result_artifacts(&raw), [expected()], "{raw}");
            assert_eq!(browser_result_artifacts(&json!(raw.to_string())), [expected()], "{raw}");
        }
        assert_eq!(browser_result_artifacts(&json!({ "artifacts": [cli()], "structuredContent": own })), [cli()]);
        let padded = |size: usize| { let empty = with(own.clone(), json!({ "padding": "" })).to_string().len(); json!(with(own.clone(), json!({ "padding": "x".repeat(size - empty) })).to_string()) };
        assert_eq!((browser_result_artifacts(&padded(262_144)).len(), browser_result_artifacts(&padded(262_145)).len()), (1, 0));
        let late = [vec![json!({ "type": "text", "text": "nada" }); 32], vec![text_block(&own)]].concat();
        for raw in [json!({ "content": late }), json!("texto"), json!("null"), json!(42), Value::Null, json!({ "content": [{ "type": "image", "data": "x", "mimeType": "image/png" }] })] { assert!(browser_result_artifacts(&raw).is_empty()); }
    }

    #[test]
    fn the_text_of_a_result_never_carries_an_image() {
        let inner = json!({ "content": [{ "type": "image", "data": "SECRETO", "mimeType": "image/jpeg" }, { "type": "text", "text": "Captura lista" }] });
        let raw = json!({ "content": [{ "type": "image", "data": "SECRETO", "mimeType": "image/png" }, text_block(&inner)], "structuredContent": { "a": { "type": "base64", "data": "SECRETO" }, "b": { "mimeType": "image/png", "data": "SECRETO" } } });
        for raw in [raw.clone(), json!(raw.to_string())] {
            let shown = browser_tool_result_text(&raw);
            assert!(!shown.contains("SECRETO") && shown.contains("Captura lista") && shown.contains("image/jpeg"), "{shown}");
        }
        for text in ["", "Navegador listo", "{roto", "[sin acabar", r#"Explica {"type":"image","data":"x"} en un ejemplo."#] { assert_eq!(browser_tool_result_text(&json!(text)), text); }
        let plain = json!({ "content": [{ "type": "text", "text": "hola" }], "structuredContent": { "data": "respuesta", "mimeType": "application/json" } });
        assert_eq!(browser_tool_result_text(&plain), plain.to_string());
        let huge = json!({ "content": [{ "type": "image", "data": "SECRETO".repeat(1_300_000) }] }).to_string();
        assert_eq!(browser_tool_result_text(&json!(huge)), "[Resultado del navegador omitido por tamaño]");
        assert_eq!(browser_tool_result_text(&json!({ "content": [{ "type": "text", "text": huge }] })), r#"{"content":[{"type":"text","text":"[Contenido omitido]"}]}"#);
    }

    #[tokio::test]
    async fn a_computer_without_the_browser_of_the_person_starts_its_chats_without_it() {
        let backend = FakeBackend::new(|_, _| Err("no hay puente".into()));
        let launcher = Launcher::new(backend.clone());
        launcher.refresh_chrome().await;
        assert!(!launcher.chrome_available());
        assert_eq!(launcher.connect_chrome("t-1", None, false, "default", ChromeChat::default()).await, None);
        launcher.end_chrome_session("t-1");
        assert_eq!(backend.count("browser_bridge_end_session"), 0);
    }

    #[tokio::test]
    async fn a_chat_connects_with_its_mode_its_name_and_its_folder() {
        let backend = FakeBackend::new(|command, _| Ok(match command {
            "browser_bridge_status" => json!({ "enabled": true, "labEnabled": false, "running": true }),
            _ => json!({ "url": "http://127.0.0.1:1/mcp", "token": "t", "mode": "observe", "connected": true }),
        }));
        let launcher = Launcher::new(backend.clone());
        launcher.refresh_chrome().await;
        assert!(launcher.chrome_available());
        let chat = ChromeChat { label: Some(" Codex\n· Web "), cwd: Some(" /srv/web ") };
        assert_eq!(launcher.connect_chrome("t-1", Some("plan"), false, "default", chat).await.unwrap().token, "t");
        assert_eq!(launcher.connect_chrome("t-1", None, false, "wsl", chat).await, None, "desde WSL no se alcanza el puerto de Windows");
        assert_eq!(backend.args("browser_bridge_mcp_session"), [json!({ "session": "t-1", "mode": "observe", "label": "Codex · Web", "cwd": "/srv/web" })]);
        launcher.sync_chrome_mode("t-1", Some("full"), false);
        launcher.end_chrome_session("t-1");
        assert_eq!((backend.args("browser_bridge_set_mode"), backend.count("browser_bridge_end_session")), (vec![json!({ "session": "t-1", "mode": "full" })], 1));
    }
}
