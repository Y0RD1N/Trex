//! Cómo se cuenta lo que hace el asistente: una frase por herramienta, el control por accesibilidad y el estado del chat.
//! De `src/chatState.ts`.
use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::content::{pending_permissions, questions_of};
use super::format::{format_number, js_round};
use super::state::{A11yEvent, A11yOutcome, ChatItem, ChatState};
use crate::json::{list, number_text, parse, record, truthy, Fields, Json};
use crate::text::{byte_at, head, is_space, len16, one_line, script_regex};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentActivity { #[default] Idle, Working, Waiting }

pub fn chat_activity(state: &ChatState) -> AgentActivity {
    if pending_permissions(&state.items).next().is_some() { return AgentActivity::Waiting; }
    if state.pending_turns > 0 { AgentActivity::Working } else { AgentActivity::Idle }
}

/// Título de la conversación a partir del primer mensaje.
pub fn conversation_title(value: &str) -> String {
    let line = one_line(value);
    if len16(&line) > 60 { format!("{}…", head(&line, 59).trim_end_matches(is_space)) } else { line }
}

/// Ruta relativa al proyecto cuando el archivo está dentro de él.
pub fn relative_path(path: &str, cwd: &str) -> String {
    let normalize = |value: &str| value.replace('\\', "/").trim_end_matches('/').to_string();
    let (file, root) = (normalize(path), normalize(cwd));
    if root.is_empty() || !file.to_lowercase().starts_with(&format!("{}/", root.to_lowercase())) { return path.to_string(); }
    file[byte_at(&file, len16(&root) + 1)..].to_string()
}

// --- Herramientas -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolIcon { Read, Edit, Run, Search, Web, Task, Todo, Plan, Question, Tool }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSummary { pub icon: ToolIcon, pub verb: String, pub target: String }

/// Icono, verbo en presente y en pasado, y sobre qué.
type Phrase = (ToolIcon, &'static str, &'static str, String);

/// Lo escrito, o esto otro si no hay nada.
fn or(value: &str, other: &str) -> String { if value.is_empty() { other } else { value }.to_string() }

/// Frase corta para la fila de una herramienta, en presente o en pasado.
pub fn describe_tool(name: &str, input: &Json, cwd: &str, running: bool) -> ToolSummary {
    let path = |key: &str| relative_path(input.text(key), cwd);
    let line = |key: &str| crate::text::first_line(input.text(key), 120);
    let (icon, live, done, target) = if let Some(tool) = a11y_tool_name(name) { describe_a11y(&tool, input) } else { match name {
        "Read" => (ToolIcon::Read, "Leyendo", "Leyó", path("file_path")),
        "Edit" | "MultiEdit" => (ToolIcon::Edit, "Editando", "Editó", path("file_path")),
        "Write" => (ToolIcon::Edit, "Escribiendo", "Escribió", path("file_path")),
        "TrexPatch" => {
            let files: Vec<String> = input.list("files").iter().map(|file| relative_path(file.text("file_path"), cwd)).filter(|file| !file.is_empty()).collect();
            (ToolIcon::Edit, "Editando", "Editó", files.join(", "))
        }
        "Delete" => (ToolIcon::Edit, "Eliminando", "Eliminó", path("file_path")),
        "Move" => (ToolIcon::Edit, "Moviendo", "Movió", format!("{} → {}", path("file_path"), path("destination"))),
        "NotebookEdit" => (ToolIcon::Edit, "Editando", "Editó", path("notebook_path")),
        "Bash" => (ToolIcon::Run, "Ejecutando", "Ejecutó", line("command")),
        "Grep" => {
            let place = if input.text("path").is_empty() { String::new() } else { format!("en {}", path("path")) };
            let parts = [input.text("pattern"), &place];
            (ToolIcon::Search, "Buscando", "Buscó", parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" "))
        }
        "Glob" => (ToolIcon::Search, "Buscando archivos", "Buscó archivos", input.text("pattern").into()),
        "LS" => (ToolIcon::Search, "Listando archivos", "Listó archivos", if input.text("path") == "." { String::new() } else { path("path") }),
        "ViewImage" => (ToolIcon::Read, "Viendo", "Vio", path("file_path")),
        "GenerateImage" => (ToolIcon::Read, "Generando imagen", "Imagen de Codex", line("prompt")),
        "WebFetch" => (ToolIcon::Web, "Abriendo", "Abrió", url_host(input.text("url")).unwrap_or_else(|| input.text("url").into())),
        "WebSearch" => (ToolIcon::Web, "Buscando en la web", "Buscó en la web", input.text("query").into()),
        "Task" | "Agent" => (ToolIcon::Task, "Delegando", "Delegó", input.text("description").into()),
        "TodoWrite" => (ToolIcon::Todo, "Actualizó las tareas", "Actualizó las tareas", String::new()),
        "ExitPlanMode" => (ToolIcon::Plan, "Propuso un plan", "Propuso un plan", String::new()),
        "AskUserQuestion" => (ToolIcon::Question, "Preguntando", "Preguntó", questions_of(input).into_iter().next().map_or(String::new(), |first| first.question)),
        "Skill" => (ToolIcon::Tool, "Usando", "Usó", or(input.text("skill"), input.text("command"))),
        _ => {
            static MCP: LazyLock<Regex> = LazyLock::new(|| script_regex("^mcp__(.+?)__(.+)$"));
            (ToolIcon::Tool, "Usando", "Usó", MCP.captures(name).map_or(name.into(), |parts| format!("{} · {}", &parts[1], &parts[2])))
        }
    } };
    ToolSummary { icon, verb: if running { live } else { done }.into(), target }
}

/// Servidor de una dirección web, con su puerto si no es el habitual: `new URL(url).host`. Nada si no es una dirección.
fn url_host(url: &str) -> Option<String> {
    let url: String = url.trim_matches(|letter| letter <= ' ').chars().filter(|letter| !matches!(letter, '\t' | '\n' | '\r')).collect();
    let (scheme, rest) = url.split_once(':')?;
    let named = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '+' | '-' | '.');
    if !scheme.starts_with(|letter: char| letter.is_ascii_alphabetic()) || !scheme.chars().all(named) { return None; }
    let usual = match scheme.to_ascii_lowercase().as_str() { "http" | "ws" => 80, "https" | "wss" => 443, "ftp" => 21, _ => return Some(String::new()) };
    let authority = rest.trim_start_matches(['/', '\\']).split(['/', '\\', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host).to_lowercase();
    // Los dos puntos de una dirección IPv6 van entre corchetes.
    let (name, port) = match host.rsplit_once(':').filter(|(_, port)| !port.contains(']')) { Some((name, port)) => (name, port), None => (&*host, "") };
    let valid = if name.starts_with('[') { name.ends_with(']') } else { !name.is_empty() && !name.contains(|letter| letter <= ' ' || "<>[]^|%:\u{7f}".contains(letter)) };
    if !valid || !port.bytes().all(|digit| digit.is_ascii_digit()) { return None; }
    let port = if port.is_empty() { usual } else { port.parse::<u16>().ok()? };
    Some(if port == usual { name.to_string() } else { format!("{name}:{port}") })
}

// --- Control por accesibilidad ----------------------------------------------------

/// Herramienta del control por accesibilidad (`a11y_click`…) sin el prefijo de cada proveedor: `mcp__trex_a11y__a11y_click`
/// (Claude, Codex) o `mcp_trex_a11y_a11y_click_1a2b3c4d` (Trex CLI). Nada si es otra.
pub fn a11y_tool_name(name: &str) -> Option<String> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| script_regex("(?:^|trex_a11y.*?)a11y_([a-z_]+?)(?:_[0-9a-f]{8})?$"));
    NAME.captures(name).map(|parts| parts[1].to_string())
}

/// El resultado de una herramienta de accesibilidad, sin los datos que el motor añade para la ventana.
#[derive(Debug, Clone, PartialEq)]
pub struct A11yResult<'a> { pub content: Cow<'a, Value>, pub events: Option<Vec<A11yEvent>>, pub text: Option<String> }

/// Los datos van en `structuredContent` y, copiados, en el último bloque de texto: hay asistentes que omiten lo primero.
pub fn a11y_result<'a>(name: &str, raw: &'a Value) -> A11yResult<'a> {
    let mut result = A11yResult { content: Cow::Borrowed(raw), events: None, text: None };
    if a11y_tool_name(name).is_none() { return result; }
    let envelope = packed(raw);
    let blocks = match &envelope {
        Some(Cow::Borrowed(envelope)) => Some(Cow::Borrowed(envelope.field("content"))),
        Some(Cow::Owned(envelope)) => Some(Cow::Owned(envelope.field("content").clone())),
        None => None,
    };
    if let Some(blocks) = blocks.filter(|blocks| blocks.is_array()) { result.content = blocks; }
    let footer = list(&result.content).last().filter(|last| last.text("type") == "text").and_then(|last| packed(last.field("text")).map(Cow::into_owned)).unwrap_or_default();
    let structured = envelope.as_ref().and_then(|envelope| envelope.record("structuredContent"));
    let shared = |key: &str| structured.map(|structured| structured.field(key)).filter(|value| !value.is_null()).unwrap_or_else(|| footer.field(key));
    let mut events: Vec<A11yEvent> = list(shared("trexA11yActivity")).iter().take(12).filter_map(record).filter_map(a11y_event).collect();
    if let Some(first) = events.first_mut() {
        first.timing = record(shared("trexA11yTiming")).and_then(accessibility_timing);
        result.text = envelope.as_ref().and_then(|envelope| envelope.field("text").as_str()).map(str::to_string);
        result.events = Some(events);
    }
    if let (true, Some((_, rest))) = (footer.field("trexA11yActivity").is_array(), list(&result.content).split_last()) {
        result.content = Cow::Owned(Value::Array(rest.to_vec()));
    }
    result
}

/// Un objeto, venga tal cual o escrito como texto.
fn packed(value: &Value) -> Option<Cow<'_, Json>> {
    let Some(text) = value.as_str() else { return record(value).map(Cow::Borrowed) };
    if len16(text) > 64_000 || !text.trim_start_matches(is_space).starts_with('{') { return None; }
    match parse(text) { Some(Value::Object(object)) => Some(Cow::Owned(object)), _ => None }
}

fn a11y_event(event: &Json) -> Option<A11yEvent> {
    let (window, tool) = (event.text("window_id"), event.text("tool"));
    let hexadecimal = window.strip_prefix(['w', 'W']).is_some_and(|id| !id.is_empty() && id.bytes().all(|digit| digit.is_ascii_hexdigit()));
    if !hexadecimal || tool.is_empty() || !tool.bytes().all(|letter| letter.is_ascii_lowercase() || letter == b'_') { return None; }
    let outcome = match event.text("outcome") {
        "done" => A11yOutcome::Done,
        "verified" => A11yOutcome::Verified,
        "error" => A11yOutcome::Error,
        "pending" => A11yOutcome::Pending,
        _ => return None,
    };
    let label = |key: &str| head(event.text(key), 120).to_string();
    Some(A11yEvent { timing: None, window_id: label("window_id"), title: label("title"), app: label("app"), tool: label("tool"), reference: label("reference"),
        control: label("control"), outcome, area: label("area") })
}

fn accessibility_timing(data: &Json) -> Option<String> {
    let metric = |key: &str| data.number(key).filter(|value| *value >= 0.0);
    let engine = metric("engineMs")?;
    let mut parts = vec![format!("Motor {} ms", number_text(engine))];
    for (key, label) in [("readMs", "lectura"), ("actionMs", "acción"), ("verifyMs", "verificación"), ("otherMs", "otros"), ("queueMs", "cola MCP")] {
        if let Some(value) = metric(key).filter(|value| *value > 0.0) { parts.push(format!("{label} {} ms", number_text(value))); }
    }
    if let Some(round_trip) = metric("roundTripMs") {
        parts.push(format!("MCP fuera del motor ≈{} ms", number_text(js_round(round_trip - engine - metric("queueMs").unwrap_or(0.0)).max(0.0))));
    }
    if let Some(provider) = metric("providerMs") { parts.push(format!("proveedor (paso completo) {} ms", number_text(provider))); }
    if let Some(thinking) = metric("thinkingStreamMs") { parts.push(format!("intervalo de razonamiento recibido {} ms", number_text(thinking))); }
    for (key, label) in [("reads", "lecturas"), ("reuse", "reutilizaciones"), ("partial", "parciales"), ("hints", "atajos por rol"), ("wakes", "avisos de Windows")] {
        if let Some(value) = metric(key).filter(|value| *value > 0.0) { parts.push(format!("{label}: {}", number_text(value))); }
    }
    Some(parts.join(" · "))
}

/// Si la respuesta de una acción del control por accesibilidad confirma que se comprobó.
pub fn a11y_verified(name: &str, output: Option<&str>) -> bool {
    static VERIFIED: LazyLock<Regex> = LazyLock::new(|| script_regex(concat!(r"^(?:Value verified|Now (?:checked|unchecked|mixed) \(verified\)|Selected .*\(verified\)|",
        r"(?:Expanded|Collapsed) \(verified\)|Window w[0-9A-F]+ is now .* \(verified\))")));
    a11y_tool_name(name).is_some() && VERIFIED.is_match(output.unwrap_or(""))
}

fn describe_a11y(tool: &str, input: &Json) -> Phrase {
    use ToolIcon::{Edit, Read, Run, Search, Tool};
    let quoted = |key: &str| if input.text(key).is_empty() { String::new() } else { format!("«{}»", input.text(key)) };
    let characters = |key: &str| match len16(input.text(key)) { 1 => "1 carácter".into(), count => format!("{} caracteres", format_number(count as f64)) };
    let window = || or(input.text("app"), "una ventana");
    // Las variantes de una acción llegan como argumento (toggle con state, click con button…).
    let variant = |key: &str, value: &str| input.text(key) == value;
    match tool {
        "list_windows" => (Search, "Revisando", "Revisó", "las ventanas abiertas".into()),
        "snapshot" => (Read, "Leyendo", "Leyó", or(input.text("app"), "la ventana")),
        "screenshot" => (Read, "Capturando", "Capturó", if truthy(input.field("ref_id")) { "un elemento".into() } else if truthy(input.field("region")) { "una región".into() }
            else { or(input.text("window_id"), "la ventana") }),
        "find" => (Search, "Buscando", "Buscó", or(&quoted("name"), &or(input.text("role"), "en la ventana"))),
        "get" => (Read, "Leyendo", "Leyó", "un elemento".into()),
        "wait" => (Tool, "Esperando", "Esperó", input.number("ms").map_or("a que cambie la ventana".into(), |ms| format!("{} ms", number_text(ms)))),
        "status" => (Tool, "Comprobando", "Comprobó", "el control por accesibilidad".into()),
        "right_click" => (Tool, "Abriendo", "Abrió", "un menú contextual".into()),
        "click" if variant("button", "right") => (Tool, "Abriendo", "Abrió", "un menú contextual".into()),
        "click" => (Tool, "Pulsando", "Pulsó", "un elemento".into()),
        "clear" => (Edit, "Vaciando", "Vació", "un campo".into()),
        "set_value" if !input.flag("append") && variant("value", "") => (Edit, "Vaciando", "Vació", "un campo".into()),
        "set_value" => (Edit, "Escribiendo", "Escribió", characters("value")),
        "type" => (Edit, "Escribiendo", "Escribió", characters("text")),
        "check" => (Tool, "Marcando", "Marcó", "una casilla".into()),
        "toggle" if variant("state", "on") => (Tool, "Marcando", "Marcó", "una casilla".into()),
        "uncheck" => (Tool, "Desmarcando", "Desmarcó", "una casilla".into()),
        "toggle" if variant("state", "off") => (Tool, "Desmarcando", "Desmarcó", "una casilla".into()),
        "toggle" => (Tool, "Cambiando", "Cambió", "una casilla".into()),
        "collapse" => (Tool, "Plegando", "Plegó", "un menú".into()),
        "expand" if input.flag("collapse") => (Tool, "Plegando", "Plegó", "un menú".into()),
        "expand" => (Tool, "Desplegando", "Desplegó", "un menú".into()),
        "select" => (Tool, "Eligiendo", "Eligió", or(&quoted("value"), "una opción")),
        "scroll" => (Tool, "Desplazando", "Desplazó", match input.text("direction") { "up" => "hacia arriba", "down" => "hacia abajo", _ => "la vista" }.into()),
        "scroll_to" => (Tool, "Desplazando", "Desplazó", "hasta un elemento".into()),
        "launch" => (Run, "Abriendo", "Abrió", or(input.text("app"), "una aplicación")),
        "close_app" => (Tool, "Cerrando", "Cerró", window()),
        "minimize" => (Tool, "Minimizando", "Minimizó", window()),
        "maximize" => (Tool, "Maximizando", "Maximizó", window()),
        "restore" => (Tool, "Restaurando", "Restauró", window()),
        "press" => (Run, "Pulsando", "Pulsó", or(input.text("keys"), "un atajo")),
        "window" => match input.text("action") {
            "minimize" => (Tool, "Minimizando", "Minimizó", window()),
            "maximize" => (Tool, "Maximizando", "Maximizó", window()),
            "restore" => (Tool, "Restaurando", "Restauró", window()),
            "close" => (Tool, "Cerrando", "Cerró", window()),
            _ => (Tool, "Cambiando", "Cambió", window()),
        },
        "batch" => (Tool, "Haciendo", "Hizo", match input.list("steps").len() { 1 => "1 paso".into(), steps => format!("{steps} pasos") }),
        "focus" => (Tool, "Enfocando", "Enfocó", "un elemento".into()),
        "focus_window" => (Tool, "Trayendo al frente", "Trajo al frente", window()),
        _ => (Tool, "Usando", "Usó", format!("el control por accesibilidad ({tool})")),
    }
}

/// La aplicación que maneja el agente, si se sabe cuál es.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct A11yActivity { pub app: Option<String> }

/// La aplicación que el agente está manejando, si lo último que hizo en este turno fue usar el control por accesibilidad.
/// Se saca de la respuesta del propio motor (`(notepad.exe)`, `(Google Chrome)`) o, si no, de lo que pidió.
pub fn a11y_activity(items: &[ChatItem]) -> Option<A11yActivity> {
    static APP: LazyLock<Regex> = LazyLock::new(|| script_regex(concat!(r"(?:^|[\n\r\x{2028}\x{2029}])(?:window|New window) w[0-9A-F]+ ",
        r#"(?:"[^"]*" \(([^)]+)\)|([^\s"][^"]*?) ")"#)));
    let turn = || items.iter().rev().take_while(|item| !matches!(item, ChatItem::User(_))).filter_map(ChatItem::as_tool);
    a11y_tool_name(&turn().next()?.name)?;
    // La más reciente que nombre alguna respuesta o petición del turno.
    let app = turn().filter(|tool| a11y_tool_name(&tool.name).is_some()).find_map(|tool| {
        let known = |app: &str| (!app.is_empty()).then(|| app.to_string());
        tool.a11y_events.as_ref().and_then(|events| known(&events.last()?.app))
            .or_else(|| APP.captures(tool.output.as_deref()?).and_then(|found| known(found.get(1).or(found.get(2))?.as_str())))
            .or_else(|| known(tool.input.text("app")))
    });
    let bare = |app: String| {
        let end = app.len().saturating_sub(4);
        if app.get(end..).is_some_and(|extension| extension.eq_ignore_ascii_case(".exe")) { app[..end].to_string() } else { app }
    };
    Some(A11yActivity { app: app.map(bare) })
}

/// Lo que se hizo en una ventana, de lo más reciente a lo más antiguo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A11yWindowHistory { pub window_id: String, pub title: String, pub app: String, pub events: Vec<A11yEvent> }

pub fn a11y_window_history(items: &[ChatItem]) -> Vec<A11yWindowHistory> {
    let mut windows: Vec<A11yWindowHistory> = Vec::new();
    let tools = items.iter().rev().filter_map(ChatItem::as_tool).filter(|tool| a11y_tool_name(&tool.name).is_some());
    for event in tools.flat_map(|tool| tool.a11y_events.iter().flatten().rev()).take(200) {
        match windows.iter_mut().find(|window| window.window_id == event.window_id) {
            Some(window) => window.events.push(event.clone()),
            None => windows.push(A11yWindowHistory { window_id: event.window_id.clone(), title: event.title.clone(), app: event.app.clone(), events: vec![event.clone()] }),
        }
    }
    windows
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::chat::state::{BaseAction, Decision, PermissionItem, ToolItem, ToolStatus, UserItem};

    fn object(value: Value) -> Json { value.as_object().cloned().unwrap_or_default() }

    fn summary(icon: ToolIcon, verb: &str, target: &str) -> ToolSummary { ToolSummary { icon, verb: verb.into(), target: target.into() } }

    fn tool(name: &str, input: Value, output: &str) -> ChatItem {
        ChatItem::Tool(ToolItem { id: name.into(), name: name.into(), input: object(input), status: ToolStatus::Done, output: Some(output.into()), patch: None, change_stats: None,
            artifacts: None, a11y_events: None, at: None })
    }

    fn a11y(tool_name: &str, input: Value, output: &str) -> ChatItem { tool(&format!("mcp__trex_a11y__a11y_{tool_name}"), input, output) }

    fn user() -> ChatItem {
        ChatItem::User(UserItem { id: "u".into(), text: "abre el bloc de notas".into(), images: 0, previews: vec![], provider_turn_id: None, from_queue: None, at: None })
    }

    #[test]
    fn the_chat_waits_works_or_rests() {
        let mut state = ChatState::new(None, None, None, None);
        assert_eq!(chat_activity(&state), AgentActivity::Idle);
        state.apply(BaseAction::Send { id: "u1".into(), text: "crea".into(), previews: vec![], now: 0 });
        assert_eq!(chat_activity(&state), AgentActivity::Working);
        state.items.push(ChatItem::Permission(PermissionItem { id: "p1".into(), tool_name: "Write".into(), tool_use_id: None, input: Json::new(), description: String::new(),
            suggestions: vec![], state: Decision::Pending, patch: None, request: None }));
        assert_eq!(chat_activity(&state), AgentActivity::Waiting);
        state.apply(BaseAction::Answer { id: "p1".into(), allowed: false });
        assert_eq!(chat_activity(&state), AgentActivity::Working);
        assert_eq!(serde_json::to_string(&AgentActivity::Waiting).unwrap(), "\"waiting\"");
    }

    #[test]
    fn labels_stay_short_and_readable() {
        assert_eq!(conversation_title("  arregla   el\nsidebar  "), "arregla el sidebar");
        assert_eq!(conversation_title(&"x".repeat(80)), format!("{}…", "x".repeat(59)));
        assert_eq!(conversation_title(&format!("{} {}", "x".repeat(58), "y".repeat(20))), format!("{}…", "x".repeat(58)), "sin espacio antes de los puntos");
        assert_eq!(relative_path(r"C:\work\app\src\a.ts", r"C:\work\app"), "src/a.ts");
        assert_eq!(relative_path(r"c:\Work\App\src\a.ts", r"C:\work\app\"), "src/a.ts");
        assert_eq!(relative_path("/etc/hosts", "/home/app"), "/etc/hosts");
        assert_eq!(relative_path(r"C:\otro\a.ts", ""), r"C:\otro\a.ts");
    }

    #[test]
    fn each_tool_says_what_it_does() {
        let row = |name: &str, input: Value| describe_tool(name, &object(input), "/app", false);
        assert_eq!(row("Edit", json!({ "file_path": "/app/notes.txt" })), summary(ToolIcon::Edit, "Editó", "notes.txt"));
        assert_eq!(row("Delete", json!({ "file_path": "/app/viejo.txt" })), summary(ToolIcon::Edit, "Eliminó", "viejo.txt"));
        assert_eq!(row("Move", json!({ "file_path": "/app/a.txt", "destination": "/b.txt" })).target, "a.txt → /b.txt");
        assert_eq!(row("TrexPatch", json!({ "files": [{ "file_path": "src/a.ts" }, {}, { "file_path": "/app/src/b.ts" }] })).target, "src/a.ts, src/b.ts");
        assert_eq!(describe_tool("Bash", &object(json!({ "command": "npm test\nmore" })), "/app", true), summary(ToolIcon::Run, "Ejecutando", "npm test"));
        assert_eq!(row("Bash", json!({ "command": "x".repeat(200) })).target, format!("{}…", "x".repeat(119)));
        assert_eq!(row("Grep", json!({ "pattern": "a b", "path": "/app/src" })), summary(ToolIcon::Search, "Buscó", "a b en src"));
        assert_eq!(row("Grep", json!({ "path": "/app/src" })).target, "en src");
        assert_eq!(row("LS", json!({ "path": "." })).target, "");
        assert_eq!(row("Skill", json!({ "command": "pdf" })).target, "pdf");
        assert_eq!(row("TodoWrite", json!({})), summary(ToolIcon::Todo, "Actualizó las tareas", ""));
        assert_eq!(row("AskUserQuestion", json!({ "questions": [{ "question": "¿Qué color prefieres?" }] })), summary(ToolIcon::Question, "Preguntó", "¿Qué color prefieres?"));
        assert_eq!(row("mcp__playwright__browser_click", json!({})), summary(ToolIcon::Tool, "Usó", "playwright · browser_click"));
        assert_eq!(row("mcp__a", json!({})).target, "mcp__a");
    }

    #[test]
    fn a_web_page_is_named_by_its_server() {
        for (url, host) in [("https://Example.com/a?b#c", "example.com"), ("http://localhost:3000/", "localhost:3000"), ("https://a.b:443", "a.b"), ("http://a.b:080/x", "a.b"),
            ("https://ana:clave@a.b:8443/", "a.b:8443"), (" https:a.b/x\n", "a.b"), ("http://[::1]:80/", "[::1]"), ("http://[::1]:81/", "[::1]:81"), ("mailto:ana@a.b", ""),
            ("a.b/c", "a.b/c"), ("https://", "https://"), ("https://a b/", "https://a b/"), ("https://a.b:99999/", "https://a.b:99999/"), ("", "")] {
            assert_eq!(describe_tool("WebFetch", &object(json!({ "url": url })), "", false).target, host, "{url}");
        }
    }

    #[test]
    fn accessibility_tools_read_as_plain_spanish() {
        for name in ["mcp__trex_a11y__a11y_list_windows", "mcp_trex_a11y_a11y_list_windows_1a2b3c4d", "a11y_list_windows"] { assert_eq!(a11y_tool_name(name).as_deref(), Some("list_windows")); }
        assert_eq!(a11y_tool_name("mcp__trex_desktop__desktop_click"), None);
        let live = |tool: &str, input: Value, running: bool| describe_tool(&format!("mcp__trex_a11y__a11y_{tool}"), &object(input), "C:/", running);
        let row = |tool: &str, input: Value| live(tool, input, false);
        assert_eq!(row("launch", json!({ "app": "notepad" })), summary(ToolIcon::Run, "Abrió", "notepad"));
        assert_eq!(live("type", json!({ "ref_id": "@s1:e1", "text": "x".repeat(1043) }), true), summary(ToolIcon::Edit, "Escribiendo", "1043 caracteres"));
        assert_eq!(row("type", json!({ "text": "x" })).target, "1 carácter");
        assert_eq!(row("select", json!({ "value": "Verde" })).target, "«Verde»");
        assert_eq!(row("press", json!({ "keys": "ctrl+s" })).target, "ctrl+s");
        // Las variantes llegan como argumento: cada una con su verbo.
        assert_eq!(row("set_value", json!({ "ref_id": "@s1:e1", "value": "x".repeat(5), "append": true })), summary(ToolIcon::Edit, "Escribió", "5 caracteres"));
        assert_eq!(row("set_value", json!({ "ref_id": "@s1:e1", "value": "" })), summary(ToolIcon::Edit, "Vació", "un campo"));
        assert_eq!(["on", "off", ""].map(|state| row("toggle", json!({ "state": state })).verb), ["Marcó", "Desmarcó", "Cambió"]);
        assert_eq!(row("click", json!({ "button": "right" })), summary(ToolIcon::Tool, "Abrió", "un menú contextual"));
        assert_eq!(row("expand", json!({ "collapse": true })).verb, "Plegó");
        assert_eq!(row("window", json!({ "app": "notepad", "action": "close" })), summary(ToolIcon::Tool, "Cerró", "notepad"));
        assert_eq!(live("batch", json!({ "steps": [{}, {}, {}] }), true), summary(ToolIcon::Tool, "Haciendo", "3 pasos"));
        assert_eq!(row("find", json!({ "role": "button" })).target, "button");
        assert_eq!(row("wait", json!({ "ms": 250 })).target, "250 ms");
        assert_eq!(row("screenshot", json!({ "region": [1], "window_id": "w1" })).target, "una región");
        assert_eq!(row("nuevo", json!({})).target, "el control por accesibilidad (nuevo)");
        let verified = |tool: &str, output: &str| a11y_verified(tool, Some(output));
        assert!(verified("mcp__trex_a11y__a11y_type", "Value verified: \"hola\"."));
        assert!(verified("mcp__trex_a11y__a11y_check", "Now checked (verified)."));
        assert!(!verified("mcp__trex_a11y__a11y_click", "Clicked (invoked)."), "un clic no tiene estado que comprobar");
        assert!(!verified("Bash", "Value verified"));
    }

    #[test]
    fn the_working_row_names_the_app_the_agent_is_driving_only_while_it_is() {
        let app = |items: &[ChatItem]| a11y_activity(items).map(|activity| activity.app.unwrap_or_default());
        assert_eq!(app(&[user()]), None);
        assert_eq!(app(&[user(), a11y("launch", json!({ "app": "notepad" }), "")]).as_deref(), Some("notepad"));
        let read = a11y("snapshot", json!({ "window_id": "w44" }), "window w44 \"Sin título: Bloc de notas\" (notepad.exe) · snapshot s1 · 26 elements · 61 ms");
        assert_eq!(app(&[user(), read.clone(), a11y("type", json!({ "ref_id": "@s1:e1", "text": "hola" }), "")]).as_deref(), Some("notepad"));
        // En macOS las apps se llaman como en el Dock, con espacios.
        let chrome = a11y("snapshot", json!({ "window_id": "w2A" }), "window w2A \"Correo\" (Google Chrome) · snapshot s2 · 40 elements · 90 ms");
        assert_eq!(app(&[user(), chrome]).as_deref(), Some("Google Chrome"));
        let opened = a11y("launch", json!({}), "Opened Visual Studio Code.\nNew window w2B Visual Studio Code \"trex\" (snapshot s3):");
        assert_eq!(app(&[user(), opened]).as_deref(), Some("Visual Studio Code"));
        assert_eq!(app(&[read.clone(), user(), a11y("wait", json!({}), "")]).as_deref(), Some(""), "lo de otro turno no cuenta");
        // Después de otra herramienta (por ejemplo, leer un archivo), ya no está manejando apps.
        assert_eq!(app(&[user(), read, tool("Read", json!({}), "")]), None);
    }

    #[test]
    fn numeric_timings_are_shown_once_per_batch_without_arbitrary_fields() {
        let event = |tool: &str| json!({ "tool": tool, "window_id": "w20", "outcome": "done" });
        let metadata = json!({ "trexA11yTiming": { "engineMs": 42, "roundTripMs": 48, "providerMs": 230, "readMs": 10, "actionMs": "private", "reuse": 1 },
            "trexA11yActivity": [event("toggle"), event("click"), { "tool": "click", "window_id": "ventana", "outcome": "done" }, { "tool": "click", "window_id": "w1", "outcome": "raro" }] });
        for input in [json!({ "structuredContent": metadata }), json!([{ "type": "text", "text": metadata.to_string() }])] {
            let events = a11y_result("mcp__trex_a11y__a11y_batch", &input).events.unwrap();
            assert_eq!(events.iter().map(|event| event.timing.as_deref()).collect::<Vec<_>>(),
                [Some("Motor 42 ms · lectura 10 ms · MCP fuera del motor ≈6 ms · proveedor (paso completo) 230 ms · reutilizaciones: 1"), None]);
        }
    }

    #[test]
    fn a_result_keeps_what_the_assistant_reads_and_drops_the_copy_for_the_window() {
        let data = json!({ "trexA11yActivity": [{ "tool": "click", "window_id": "w1", "outcome": "done", "title": "é".repeat(130) }] }).to_string();
        let (read, copy) = (json!({ "type": "text", "text": "Done" }), json!({ "type": "text", "text": data }));
        let blocks = json!([read, copy]);
        let result = a11y_result("a11y_click", &blocks);
        assert_eq!((result.content.as_ref(), result.text), (&json!([read]), None));
        assert_eq!(result.events.unwrap()[0].title, "é".repeat(120));
        // Trex CLI entrega el resultado entero escrito como texto.
        let written = Value::String(json!({ "text": "Done", "content": [read, copy] }).to_string());
        let result = a11y_result("a11y_click", &written);
        assert_eq!((result.content.as_ref(), result.text.as_deref()), (&json!([read]), Some("Done")));
        for raw in [json!("Done"), json!(null), json!({ "content": "Done" }), json!([read])] {
            let result = a11y_result("a11y_click", &raw);
            assert_eq!((result.content.as_ref(), result.events, result.text), (&raw, None, None));
        }
        assert_eq!(a11y_result("Bash", &blocks), A11yResult { content: Cow::Borrowed(&blocks), events: None, text: None }, "solo se lee lo del motor");
    }

    #[test]
    fn window_activity_keeps_the_capture_region_and_groups_actions_without_input_values() {
        let make = |tool: &str, input: Value, event: Value| {
            let mut event = event;
            event["tool"] = json!(tool);
            let raw = json!([{ "type": "text", "text": "Done" }, { "type": "text", "text": json!({ "trexA11yActivity": [event] }).to_string() }]);
            let mut item = a11y(tool, input, "");
            if let ChatItem::Tool(tool) = &mut item { tool.a11y_events = a11y_result(&tool.name, &raw).events; }
            item
        };
        let windows = a11y_window_history(&[
            make("set_value", json!({ "value": "private-field-value" }), json!({ "window_id": "w10", "title": "Formulario", "outcome": "verified", "reference": "@s1:e1" })),
            make("wait", json!({}), json!({ "window_id": "w20", "title": "Agenda", "outcome": "done" })),
            make("screenshot", json!({}), json!({ "window_id": "w10", "title": "Formulario", "outcome": "done", "area": "element x=10 y=2 width=80 height=30" })),
        ]);
        assert_eq!(windows.iter().map(|window| window.window_id.as_str()).collect::<Vec<_>>(), ["w10", "w20"]);
        assert_eq!(windows[0].events[0].area, "element x=10 y=2 width=80 height=30");
        assert_eq!(windows[0].events[1].outcome, A11yOutcome::Verified);
        assert!(!serde_json::to_string(&windows).unwrap().contains("private-field-value"));
    }
}
