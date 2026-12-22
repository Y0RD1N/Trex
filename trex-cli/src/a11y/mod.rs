//! Motor de accesibilidad propio de Trex (experimental).
//!
//! Lee y maneja las aplicaciones a través del árbol de accesibilidad del sistema
//! (UI Automation en Windows, AT-SPI en Linux, AXUIElement en macOS), sin mover el ratón ni escribir con el teclado de
//! la persona. Es independiente del control de computadora (capturas y
//! entrada real): la persona elige cuál usar.
//!
//! - va dentro de `trex-agent`: nada que instalar, ni Node ni npm;
//! - las acciones nunca traen la ventana al frente (`AutoSetFocus` desactivado)
//!   y se rechazan si la persona está usando esa misma ventana en ese momento;
//! - cada acción con estado se comprueba releyendo el control poco después, en
//!   vez de dar por bueno lo que el control acepta un instante;
//! - los campos de contraseña nunca se leen, los valores largos se recortan y no
//!   se escribe nada en disco: las referencias viven en memoria;
//! - el árbol se devuelve como texto compacto con referencias `@s1:e4`, mucho
//!   más corto que JSON, y cada acción dice qué cambió (elementos y ventanas
//!   nuevos, ya con referencia), sin tener que releer la ventana;
//! - un resaltado translúcido marca dónde actúa, sin bloquear el ratón (solo en
//!   Windows);
//! - varios agentes no actúan a la vez sobre la misma ventana (`locks`);
//! - los atajos de teclado solo existen si se permiten en Ajustes (`--keyboard`).
//!
//! Este archivo es común a todas las plataformas (catálogo, formato y servidor
//! MCP); el motor de Windows está en `uia.rs`, el de Linux en `atspi.rs` y el de
//! macOS en `ax.rs`.
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
mod highlight;
#[cfg(windows)]
mod capture;
pub mod keys;
pub mod locks;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
pub(crate) use uia::visible_process_windows;
#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "macos")]
mod ax;

/// Herramientas de lectura (todas, también al planificar).
pub const READ_TOOLS: [&str; 6] = ["snapshot", "find", "get", "list_windows", "wait", "status"];
pub const SCREENSHOT_TOOL: &str = "screenshot";
/// Acciones semánticas, sin ratón ni teclado físicos. Las variantes de una
/// misma acción van como argumento (`toggle` con `state`, `click` con `button`…):
/// menos herramientas que describir al modelo en cada sesión.
pub const ACTION_TOOLS: [&str; 10] = ["click", "set_value", "toggle", "expand", "select", "scroll", "scroll_to", "launch", "window", "batch"];

/// Lo que puede ir dentro de `a11y_batch` (además de `press` si el teclado está permitido).
pub const BATCH_STEPS: [&str; 10] = ["click", "set_value", "toggle", "expand", "select", "scroll", "scroll_to", "window", "wait", "find"];
pub const MAX_BATCH: usize = 12;

/// Teclado real: solo con el permiso de Ajustes y en modo completo.
pub const KEYBOARD_TOOLS: [&str; 1] = ["press"];

/// Error de una herramienta: un código estable para el agente y una explicación.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolError {
    pub code: &'static str,
    pub message: String,
}
impl ToolError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}
pub type ToolResult = std::result::Result<String, ToolError>;

/// Un motor de accesibilidad: recibe el nombre sin prefijo (`snapshot`) y sus
/// argumentos. `cancel` se activa si el agente cancela la llamada.
pub trait Engine {
    fn call(&mut self, tool: &str, args: &Value, cancel: &AtomicBool) -> ToolResult;

    fn screenshot(&mut self, _args: &Value, _cancel: &AtomicBool) -> std::result::Result<(String, Vec<u8>), ToolError> {
        Err(ToolError::new("UNAVAILABLE", "Window capture is unavailable on this platform."))
    }

    fn set_scope(&mut self, _scope: WindowScope) {}
    fn timing(&self) -> Option<Value> { None }
    fn activity_target(&mut self, _tool: &str, _args: &Value) -> Option<ActivityTarget> { None }
    fn take_batch_activity(&mut self) -> Vec<Activity> { Vec::new() }
}

#[derive(serde::Serialize)]
pub struct ActivityTarget {
    window_id: String,
    title: String,
    app: String,
    reference: Option<String>,
    control: Option<String>,
}

impl ActivityTarget {
    fn new(window: isize, title: &str, app: &str, reference: Option<&str>, control: Option<&str>) -> Self {
        let bounded = |value: &str| lines(value).chars().take(100).collect::<String>();
        Self {
            window_id: format!("w{window:X}"), title: bounded(title), app: bounded(app),
            reference: reference.filter(|value| value.starts_with("@s")).map(bounded), control: control.map(bounded),
        }
    }
}

#[derive(serde::Serialize)]
pub struct Activity {
    tool: String,
    #[serde(flatten)]
    target: ActivityTarget,
    outcome: &'static str,
    area: Option<String>,
}

impl Activity {
    fn new(tool: &str, target: ActivityTarget, args: &Value, message: Option<&str>) -> Self {
        let outcome = match message {
            None => "error",
            Some(text) if text.starts_with("Condition met") || text.starts_with("Value verified")
                || text.lines().next().is_some_and(|line| line.ends_with("(verified).") || line.contains(" (verified). ")) => "verified",
            Some(text) if text.lines().next().is_some_and(|line| line.contains("still handling") || line.contains("may still")) => "pending",
            Some(_) => "done",
        };
        let area = (tool == SCREENSHOT_TOOL).then(|| {
            let crop = message.and_then(|text| text.rsplit_once(" · crop ")).map(|(_, rect)| rect);
            match (args.get("ref_id"), args.get("region")) {
                (Some(_), _) => crop.map_or_else(|| "element".into(), |rect| format!("element {rect}")),
                (_, Some(_)) => crop.map_or_else(|| "region".into(), |rect| format!("region {rect}")),
                _ => "window".into(),
            }
        });
        Self { tool: tool.to_owned(), target, outcome, area }
    }
}

fn activity_reference(args: &Value) -> Option<&str> {
    ["ref_id", "root", "recover_ref"].into_iter().find_map(|key| args[key].as_str())
}

fn control_label<W>(locator: Option<&Locator<W>>) -> Option<&str> {
    locator.filter(|locator| matches!(locator.role, "button" | "splitbutton" | "checkbox" | "radiobutton" | "menuitem" | "tabitem"))
        .map(|locator| locator.name.as_str())
}

#[derive(Default)]
pub struct WindowScope(Option<HashSet<String>>);

impl WindowScope {
    fn load(path: Option<&Path>) -> Result<Self> {
        use std::io::Read;
        let Some(path) = path else { return Ok(Self::default()) };
        anyhow::ensure!(path.is_absolute() && path.parent().is_some_and(Path::is_dir), "invalid window scope path");
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error.into()),
        };
        let mut data = Vec::new();
        file.take(16_385).read_to_end(&mut data)?;
        anyhow::ensure!(data.len() <= 16_384, "window scope exceeds its size limit");
        let selected: Option<HashSet<String>> = serde_json::from_slice(&data)?;
        Ok(Self(selected))
    }

    fn restricted(&self) -> bool { self.0.is_some() }
    fn allows(&self, identity: &str) -> bool { self.0.as_ref().is_none_or(|selected| selected.contains(identity)) }
}

fn allowed(tool: &str, mode: &str, keyboard: bool) -> bool {
    READ_TOOLS.contains(&tool)
        || (mode == "full" && (ACTION_TOOLS.contains(&tool) || (keyboard && KEYBOARD_TOOLS.contains(&tool))))
}

/// Por qué no se puede correr un lote en esta sesión, o None si se puede.
pub fn batch_problem(args: &Value, mode: &str, keyboard: bool) -> Option<String> {
    let Some(steps) = args["steps"].as_array().filter(|steps| (1..=MAX_BATCH).contains(&steps.len())) else {
        return Some(format!("steps must list 1 to {MAX_BATCH} steps, each {{tool, ...its arguments}}."));
    };
    if args.get("guard_window").is_some() && args["guard_window"].as_str().is_none_or(str::is_empty) {
        return Some("guard_window must be a window ID.".into());
    }
    for (index, step) in steps.iter().enumerate() {
        let tool = step["tool"].as_str().unwrap_or("");
        let usable = (BATCH_STEPS.contains(&tool) || KEYBOARD_TOOLS.contains(&tool)) && allowed(tool, mode, keyboard);
        if !usable {
            return Some(format!("steps[{index}]: {tool:?} cannot run in a batch here. Use {}.", BATCH_STEPS.join(", ")));
        }
        for key in ["before", "after"] {
            if let Some(check) = step.get(key) {
                if let Err(error) = batch_check(check, key == "after") {
                    return Some(format!("steps[{index}].{key}: {}", error.message));
                }
            }
        }
    }
    None
}

fn batch_check(check: &Value, after: bool) -> Result<Value, ToolError> {
    let mut check = check.as_object().cloned().ok_or_else(|| ToolError::new("INVALID_ARGS", "Use an object with a11y_wait arguments."))?;
    let invalid = || ToolError::new("INVALID_ARGS", "Use a ref/state or ref/value condition, or a window/element presence check.");
    if check.keys().any(|key| !matches!(key.as_str(), "ref_id" | "state" | "value" | "window_id" | "app" | "role" | "name" | "gone" | "timeout_ms")) {
        return Err(invalid());
    }
    if check.get("timeout_ms").is_some_and(|value| value.as_u64().is_none_or(|n| n > 5_000)) {
        return Err(ToolError::new("INVALID_ARGS", "Batch check timeout_ms must be between 0 and 5000."));
    }
    check.entry("timeout_ms").or_insert(json!(if after { 2_000 } else { 0 }));
    let check = Value::Object(check);
    if WaitFor::from_args(&check)?.is_none() {
        let is_selector = |key: &str| check[key].as_str().is_some_and(|value| !value.trim().is_empty());
        if !(is_selector("window_id") ^ is_selector("app")) || check.get("gone").is_some_and(|value| !value.is_boolean()) {
            return Err(invalid());
        }
        if ["window_id", "app", "role", "name"].into_iter().any(|key| check.get(key).is_some() && !is_selector(key)) {
            return Err(invalid());
        }
    }
    Ok(check)
}

enum BatchEvent<'a> {
    Guard(Option<&'a Value>),
    Check(&'a Value, bool),
    Step(&'a str, &'a Value),
}

fn execute_batch(steps: &[Value], guarded: bool, cancel: &AtomicBool, mut run: impl FnMut(BatchEvent<'_>) -> ToolResult) -> (Vec<String>, Option<ToolError>) {
    let mut done = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let tool = step["tool"].as_str().unwrap_or_default();
        let action = !READ_TOOLS.contains(&tool);
        let (stage, result) = (|| {
            if cancel.load(Ordering::SeqCst) {
                return ("", Err(ToolError::new("CANCELLED", "Cancelled.")));
            }
            if let Some(check) = step.get("before") {
                if let Err(error) = batch_check(check, false).and_then(|args| run(BatchEvent::Check(&args, false))) {
                    return ("before check", Err(error));
                }
            }
            if guarded && action {
                if let Err(error) = run(BatchEvent::Guard(Some(step))) {
                    return ("before action", Err(error));
                }
            }
            let mut args = step.clone();
            if let Some(fields) = args.as_object_mut() {
                fields.remove("before");
                fields.remove("after");
            }
            match run(BatchEvent::Step(tool, &args)) {
                Ok(text) => done.push(format!("{}. {tool}: {}", index + 1, text.trim())),
                Err(error) => return ("", Err(error)),
            }
            if guarded && action {
                std::thread::sleep(Duration::from_millis(250));
                if let Err(error) = run(BatchEvent::Guard(None)) {
                    return ("after action", Err(error));
                }
            }
            if let Some(check) = step.get("after") {
                return ("after check", batch_check(check, true).and_then(|args| run(BatchEvent::Check(&args, true))).map(|summary| {
                    if let Some(line) = done.last_mut() {
                        line.push_str(&format!(" After check: {}", summary.lines().next().unwrap_or_default()));
                    }
                    String::new()
                }));
            }
            ("", Ok(String::new()))
        })();
        if let Err(error) = result {
            let stage = if stage.is_empty() { String::new() } else { format!(" {stage}") };
            return (done, Some(ToolError::new(error.code, format!("step {} ({tool}){stage} failed: {}", index + 1, error.message))));
        }
    }
    (done, None)
}

// --- Catálogo ----------------------------------------------------------------------

/// Ejemplos de apps de esta plataforma para las descripciones.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const APP_EXAMPLE: &str = "Process name (notepad)";
#[cfg(target_os = "linux")]
const APP_EXAMPLE: &str = "Process or app name (gnome-text-editor, nautilus)";
#[cfg(target_os = "macos")]
const APP_EXAMPLE: &str = "App name (safari, textedit)";
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const LAUNCH_DESCRIPTION: &str = "Open an application (notepad, calc, a path or a document) without activating it when the app allows, and report its new windows.";
#[cfg(target_os = "linux")]
const LAUNCH_DESCRIPTION: &str = "Open an application (a program such as gnome-text-editor, an installed app name such as Calculator, a path or a document) and report its new windows.";
#[cfg(target_os = "macos")]
const LAUNCH_DESCRIPTION: &str = "Open an application (an app name such as TextEdit or Calculator, a bundle path, a document or a link) without bringing it to the front, and report its new windows.";
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const PRESS_DESCRIPTION: &str = "Send a real key combination (ctrl+s, alt+f, enter) to a window or element. It briefly brings the window to the front and uses the keyboard, only while the user is not typing, then returns the focus. Use it only when no semantic action exists.";
#[cfg(target_os = "linux")]
const PRESS_DESCRIPTION: &str = "Send a real key combination (ctrl+s, alt+f, enter) to a window or element. Only into the window that is already active (Linux cannot bring windows to the front) and only while the user is not typing; the first time, the desktop asks the user for permission. Use it only when no semantic action exists.";
#[cfg(target_os = "macos")]
const PRESS_DESCRIPTION: &str = "Run a keyboard shortcut (cmd+s, cmd+shift+n, enter) in a window or element. When a menu item of the app has that shortcut, its menu item is used, without keyboard or focus; otherwise it briefly brings the window to the front and uses the keyboard, only while the user is not typing, then returns the focus. Use it only when no semantic action exists.";
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const SCROLL_DESCRIPTION: &str = "Scroll to read or reach more: pass ref_id to scroll its nearest scrollable container, or a window (window_id/app) to scroll its \
main content. Uses the app's own scrolling, or mouse-wheel messages sent to the window when it has none (the user's pointer never moves). The \
response lists what came into view, with refs.";
#[cfg(any(target_os = "linux", target_os = "macos"))]
const SCROLL_DESCRIPTION: &str = "Scroll to read or reach more: pass ref_id to scroll its nearest scrollable container, or a window (window_id/app) to scroll its \
main content. Uses the app's accessible scroll bars, or brings the next off-screen element into view when there are none (web pages); the user's \
pointer never moves. The response lists what came into view, with refs.";
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const SCROLL_TO_DESCRIPTION: &str = "Bring an element that is off screen into view (any ref; uses mouse-wheel messages when the app has no scroll support) and report \
what came into view.";
#[cfg(any(target_os = "linux", target_os = "macos"))]
const SCROLL_TO_DESCRIPTION: &str = "Bring an element that is off screen into view (any ref; uses the app's own scrolling or its panel's scroll bar) and report what \
came into view.";
#[cfg(not(target_os = "macos"))]
const KEYS_DESCRIPTION: &str = "For example ctrl+s, ctrl+shift+n, alt+f4, enter, f5. No Windows-key shortcuts.";
#[cfg(target_os = "macos")]
const KEYS_DESCRIPTION: &str = "For example cmd+s, cmd+shift+n, option+up, enter, f5. Use cmd, not ctrl, for the usual shortcuts. No system shortcuts (Spotlight, app switcher, log out).";

fn window_target() -> Value {
    json!({
        "window_id": {"type": "string", "description": "Window id from a11y_list_windows, e.g. w1A2B3C."},
        "app": {"type": "string", "description": format!("{APP_EXAMPLE} or part of the window title, when it matches one window.")}
    })
}

fn with(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            base.insert(key.clone(), value.clone());
        }
    }
    base
}

fn reference() -> Value {
    json!({"ref_id": {"type": "string", "description": "Element ref from the latest a11y_snapshot or a11y_find, e.g. @s3:e5."}})
}

fn definition(tool: &str) -> (&'static str, Value, Vec<&'static str>) {
    let ref_only = (reference(), vec!["ref_id"]);
    let (description, properties, required): (&'static str, Value, Vec<&'static str>) = match tool {
        "list_windows" => ("List visible top-level windows: id, process, title and state. Start here.", json!({"app": {"type": "string", "description": "Filter by process name or title text."}}), vec![]),
        SCREENSHOT_TOOL => ("Capture one selected window without activating it, only when the task needs visual information the accessibility tree cannot provide. Pass ref_id or region for the smallest useful area. For a browser tab, prefer the tab capture tool when available.",
            json!({
                "window_id": {"type": "string", "description": "Exact window id from a11y_list_windows, e.g. w1A2B3C."},
                "ref_id": {"type": "string", "description": "Optional fresh element ref from this window. Captures only its part inside the window."},
                "region": {
                    "type": "object", "description": "Optional rectangle in original physical pixels relative to the window's top-left corner. Use either region or ref_id.",
                    "properties": {"x": {"type": "integer", "minimum": 0}, "y": {"type": "integer", "minimum": 0},
                        "width": {"type": "integer", "minimum": 1}, "height": {"type": "integer", "minimum": 1}},
                    "required": ["x", "y", "width", "height"], "additionalProperties": false
                }
            }), vec!["window_id"]),
        "snapshot" => ("Accessibility tree of one window as compact text. Each actionable element has a @ref and its actions in brackets. Values are clipped; read a full one with a11y_get. format:\"text\" returns only the visible text, without refs: the cheapest way to read a page or document, including what is beyond the window.",
            with(window_target(), json!({
                "root": {"type": "string", "description": "Ref of a container to read only that part."},
                "interactive_only": {"type": "boolean", "description": "Only actionable or editable elements (default true). False also lists labels and text."},
                "format": {"type": "string", "enum": ["tree", "text", "collection"], "description": "tree (default), text, or collection (requires root, the ref of a table, grid, list or tree)."},
                "offset": {"type": "integer", "description": "Lines to skip with text, or exposed rows/items to skip with collection (starts at zero)."},
                "column_offset": {"type": "integer", "description": "First column in a grid page, zero-based."},
                "max_depth": {"type": "integer", "description": "Tree depth limit (default 25)."},
                "max_elements": {"type": "integer", "description": "Element or line limit (default 300); with collection, page size (default 20, max 50)."}
            })), vec![]),
        "find" => ("Find elements in one window by role and/or name (case-insensitive substring). Pass recover_ref alone to locate the control behind an expired ref. Inspect ambiguous candidates before acting.",
            with(window_target(), json!({
                "recover_ref": {"type": "string", "description": "Recent ref to recover within its original window. Pass without other search arguments."},
                "role": {"type": "string", "description": "button, edit, checkbox, combobox, listitem, menuitem, tabitem, hyperlink, document…"},
                "name": {"type": "string", "description": "Text contained in the element name."},
                "limit": {"type": "integer", "description": "Maximum results (default 20)."}
            })), vec![]),
        "get" => ("Read one element: its value, full text (documents), name, states or bounds. Password fields are never read.",
            with(reference(), json!({"property": {"type": "string", "enum": ["all", "value", "text", "name", "states", "bounds"], "description": "Default all."}})), vec!["ref_id"]),
        "wait" => ("Wait for a window or element to appear or disappear, or observe state/value with ref_id. If the control is recreated, follow its unique match in the same window and section and return a fresh ref.",
            with(window_target(), json!({
                "ms": {"type": "integer", "description": "Plain wait, at most 10000."},
                "role": {"type": "string"}, "name": {"type": "string"},
                "gone": {"type": "boolean", "description": "Wait until it disappears."},
                "ref_id": {"type": "string", "description": "Control to observe. Pair with exactly one of state, value or value_changed."},
                "state": {"type": "string", "enum": ["enabled", "disabled", "checked", "unchecked", "mixed", "selected", "expanded", "collapsed", "focused"]},
                "value": {"type": "string", "description": "Exact accessible value to wait for."},
                "value_changed": {"type": "boolean", "description": "true waits for the accessible value to change from its value at the start of this call."},
                "timeout_ms": {"type": "integer", "description": "Default 5000, at most 15000."}
            })), vec![]),
        "status" => ("Check engine status. With window_id or app, diagnose what the window exposes: readable elements, supported actions and possible accessibility gaps. Does not capture an image.", window_target(), vec![]),
        "click" => ("Activate an element semantically (invoke, toggle, select or expand) without moving the mouse. button:\"right\" opens its context menu instead.",
            with(reference(), json!({"button": {"type": "string", "enum": ["left", "right"]}})), vec!["ref_id"]),
        "set_value" => ("Write into an editable element and verify the application kept it: replaces the value, or appends with append:true; an empty value clears it. Fields that only accept real keystrokes are refused.",
            with(reference(), json!({"value": {"type": "string"}, "append": {"type": "boolean"}})), vec!["ref_id", "value"]),
        "toggle" => ("Flip a checkbox or switch, or set it with state (no change if it already is), and verify.",
            with(reference(), json!({"state": {"type": "string", "enum": ["on", "off"]}})), vec!["ref_id"]),
        "expand" => ("Expand a menu, tree item, combobox or disclosure (collapse:true collapses it) and verify.",
            with(reference(), json!({"collapse": {"type": "boolean"}})), vec!["ref_id"]),
        "select" => ("Select a list, tab or tree item ref, or pass value to choose an option of a list or combobox by its name.",
            with(reference(), json!({"value": {"type": "string", "description": "Option name inside the referenced list or combobox."}})), vec!["ref_id"]),
        "scroll" => (SCROLL_DESCRIPTION,
            with(with(window_target(), reference()), json!({
                "direction": {"type": "string", "enum": ["up", "down", "left", "right"]},
                "amount": {"type": "integer", "description": "Steps, 1 to 20 (default 3 small steps, or 1 page)."},
                "page": {"type": "boolean", "description": "Steps of about a screen instead of a few lines."},
                "to": {"type": "string", "enum": ["top", "bottom"], "description": "Jump to the top or the bottom instead of a direction."}
            })), vec![]),
        "scroll_to" => (SCROLL_TO_DESCRIPTION, ref_only.0, ref_only.1),
        "launch" => (LAUNCH_DESCRIPTION,
            json!({"app": {"type": "string"}, "args": {"type": "array", "items": {"type": "string"}}}), vec!["app"]),
        "window" => ("Minimize, maximize or restore a window, or close it as its close button would (it may show a save dialog).",
            with(window_target(), json!({"action": {"type": "string", "enum": ["minimize", "maximize", "restore", "close"]}})), vec!["action"]),
        "batch" => ("Run up to 12 steps with one change report. Each step is {tool, ...its arguments}, optionally with before and after conditions. Stops on the first failure and lists the steps already run.",
            json!({"guard_window": {"type": "string", "description": "Window ID required for each action; stop if it closes or an associated dialog blocks it."},
                "steps": {"type": "array", "minItems": 1, "maxItems": 12, "items": {"type": "object", "properties": {
                    "tool": {"type": "string"},
                    "before": {"type": "object", "description": "a11y_wait state, value or presence condition. Checked immediately by default."},
                    "after": {"type": "object", "description": "a11y_wait state, value or presence condition. Waits up to 2000 ms by default."}
                }, "required": ["tool"]}}}), vec!["steps"]),
        "press" => (PRESS_DESCRIPTION,
            with(with(window_target(), reference()), json!({"keys": {"type": "string", "description": KEYS_DESCRIPTION}})), vec!["keys"]),
        _ => ("", json!({}), vec![]),
    };
    let schema = json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false});
    (description, schema, required)
}

/// Herramientas publicadas en este modo, con el prefijo `a11y_`.
pub fn tools(mode: &str, keyboard: bool) -> Vec<Value> {
    tools_with_capture(mode, keyboard, false, false)
}

const DIRECT_ACTIONS: [&str; 6] = ["click", "toggle", "set_value", "expand", "select", "scroll_to"];

fn direct_properties() -> Value {
    json!({
        "window_id": {"type":"string","description":"Exact window ID; required with role and name instead of ref_id."},
        "role": {"type":"string","description":"Exact accessible role."},
        "name": {"type":"string","description":"Exact accessible name, case sensitive; must be unique for this role."}
    })
}

fn tools_with_capture(mode: &str, keyboard: bool, screenshot: bool, fast: bool) -> Vec<Value> {
    READ_TOOLS
        .iter()
        .chain(ACTION_TOOLS.iter())
        .chain(KEYBOARD_TOOLS.iter())
        .filter(|tool| allowed(tool, mode, keyboard))
        .chain(screenshot.then_some(&SCREENSHOT_TOOL))
        .map(|tool| {
            let (description, mut schema, mut required) = definition(tool);
            let mut description = description.to_owned();
            if fast && DIRECT_ACTIONS.contains(tool) {
                required.retain(|key| *key != "ref_id");
                schema["required"] = json!(required);
                schema["properties"] = with(schema["properties"].take(), direct_properties());
                description.push_str(" Use either ref_id or window_id + role + name (unique live match).");
            } else if fast && *tool == "batch" {
                let props = &mut schema["properties"]["steps"]["items"]["properties"];
                *props = with(props.take(), direct_properties());
                description.push_str(" With guard_window, use role + name instead of ref_id for click, toggle, set_value, expand, select or scroll_to. Resolved just before each step; use before/after for delayed UI. Never guess or retry uncertain actions.");
            } else if fast && *tool == "status" {
                description.push_str(" Shows performance counters and the latest timing breakdown; with window_id also shows learned role paths.");
            }
            let read_only = READ_TOOLS.contains(tool) || *tool == SCREENSHOT_TOOL;
            json!({"name": format!("{}{tool}", crate::a11y_mcp::PREFIX), "description": description, "inputSchema": schema,
                "annotations": {"readOnlyHint": read_only, "destructiveHint": !read_only, "idempotentHint": false, "openWorldHint": true}})
        })
        .collect()
}

pub fn instructions(mode: &str, keyboard: bool) -> String {
    let permissions = if mode == "plan" {
        "This process is read-only: only observation tools are available."
    } else if keyboard && cfg!(target_os = "macos") {
        "Actions follow the host agent's permission policy. a11y_press runs shortcuts such as cmd+s, through the app's menus when it can and with the real keyboard otherwise; prefer menus and buttons when they exist."
    } else if keyboard {
        "Actions follow the host agent's permission policy. a11y_press uses the real keyboard for shortcuts such as ctrl+s; prefer menus and buttons when they exist."
    } else {
        "Actions follow the host agent's permission policy. Keyboard shortcuts are disabled; use menus and buttons."
    };
    let platform = if cfg!(target_os = "macos") {
        " A snapshot ends with the titles of the app's menu bar: a11y_expand on one lists its items with refs without opening it on screen, and a11y_find \
finds an item by name."
    } else {
        ""
    };
    format!(
        "Trex accessibility engine (experimental) operates desktop apps through the operating system accessibility tree. It never moves the user's \
mouse, never types on their keyboard and never brings windows to the front, so the user can keep working. Loop: a11y_list_windows, then \
a11y_snapshot of one window (compact text; each line is `@ref role \"name\" states [actions]`; line breaks inside text appear as ⏎), act on a \
fresh @ref, and read the result in the tool response: state changes are verified, and it lists what changed (new elements with refs, new \
windows, changed values or focus), so use those refs directly instead of taking another snapshot.{platform} Several actions in a row (filling a form) \
go in one a11y_batch call. To read a page or document use a11y_snapshot with format:\"text\" (no refs, much shorter); to reach content beyond \
the window (long lists, hidden bars) use a11y_scroll or a11y_scroll_to: they report what came into view. Refs expire after a few snapshots. \
USER_ACTIVE means the user kept working in that window: wait (a11y_wait) and retry. WINDOW_BUSY means another Trex agent is using that window. NOT_KEPT means the app did not keep \
a value: do not claim success. NOT_EXPOSED means the app is open but hidden from accessibility: tell the user what the message says. Never repeat an uncertain action automatically. Snapshots include visible text: never repeat secrets. Never use \
the clipboard, shell commands or files as a workaround to put text into an app; if a field refuses text, explain it. {permissions}"
    )
}

// --- Formato -----------------------------------------------------------------------

/// Unos 10 000 tokens: lo que pase se recorta con un aviso para acotar la consulta.
const MAX_RESULT_CHARS: usize = 40_000;

/// Una respuesta enorme (un snapshot sin límites de una app gigante) se recorta.
pub fn clip_result(text: String) -> String {
    let total = text.chars().count();
    if total <= MAX_RESULT_CHARS {
        return text;
    }
    let kept: String = text.chars().take(MAX_RESULT_CHARS).collect();
    format!("{kept}
[Trex: result truncated from {total} to {MAX_RESULT_CHARS} characters. Narrow it with root, max_depth, max_elements or a11y_find.]")
}

/// Saltos de línea de cualquier sistema (`\r\n`, `\r` del Bloc de notas, `\n`) como `\n`.
pub fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Texto entre comillas, en una línea y recortado: `"Guardar…(1204 chars)"`.
/// Los saltos de línea se ven como ⏎ (no se borran: el agente creería que se perdieron).
pub fn quote(text: &str, max: usize) -> String {
    let flat = lines(text).replace('\n', "⏎");
    let total = flat.chars().count();
    let shown: String = flat.chars().take(max).collect();
    let mut quoted = serde_json::to_string(&shown).unwrap_or_default();
    if total > max {
        quoted.pop();
        quoted.push_str(&format!("…({total} chars)\""));
    }
    quoted
}

/// Un elemento del árbol, ya resuelto.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Node {
    pub depth: usize,
    pub reference: Option<String>,
    pub role: &'static str,
    pub name: String,
    pub value: Option<String>,
    pub states: Vec<&'static str>,
    pub actions: Vec<&'static str>,
}

fn window_diagnostics(window: String, nodes: impl Iterator<Item = Node>, partial: bool) -> String {
    let mut scanned = 0;
    let mut readable = 0;
    let mut actionable = 0;
    let mut visual_surfaces = 0;
    let mut actions = BTreeMap::<&str, usize>::new();
    let mut roles = BTreeMap::<&str, usize>::new();
    for node in nodes {
        scanned += 1;
        let has_text = !node.states.contains(&"password") && (!node.name.trim().is_empty() || node.value.is_some());
        readable += usize::from(has_text);
        actionable += usize::from(!node.actions.is_empty());
        visual_surfaces += usize::from(matches!(node.role, "image" | "canvas" | "custom") && !has_text && node.actions.is_empty());
        *roles.entry(node.role).or_default() += 1;
        for action in node.actions { *actions.entry(action).or_default() += 1; }
    }
    let state = if scanned == 0 { "empty" } else if partial { "partial_sample" } else if readable == 0 && actionable == 0 { "limited" } else { "exposed" };
    let next = if readable == 0 && actionable == 0 || visual_surfaces > 0 {
        "Use the exposed tree where possible. If a required visual question is still unanswered, request the smallest useful capture if enabled, or ask the user."
    } else {
        "Use a snapshot or a targeted search to work with the exposed controls."
    };
    format!("{window}\n{}", json!({"tree": state, "sample_limited": partial, "elements_sampled": scanned,
        "readable_elements": readable, "actionable_elements": actionable, "roles": roles, "actions": actions,
        "visual_surfaces_without_own_text_or_actions": visual_surfaces, "next_step": next}))
}

/// Bounded history of semantic locators. No values or native element handles are retained.
struct RefHistory<W>(VecDeque<(String, Locator<W>)>);

impl<W> Default for RefHistory<W> {
    fn default() -> Self { Self(VecDeque::new()) }
}

#[derive(Clone)]
struct Locator<W> {
    window: W,
    role: &'static str,
    name: String,
    path: Option<String>,
}

impl<W> RefHistory<W> {
    fn remember(&mut self, reference: &str, window: W, node: &Node, path: Option<&str>) {
        if node.name.trim().is_empty() || node.name.len() > 512 || node.states.contains(&"password") {
            return;
        }
        if self.0.len() == 4_096 {
            self.0.pop_front();
        }
        self.0.push_back((reference.to_owned(), Locator {
            window, role: node.role, name: node.name.clone(),
            path: path.filter(|path| path.len() <= 1024).map(str::to_owned),
        }));
    }

    fn get(&self, args: &Value) -> Result<Option<&Locator<W>>, ToolError> {
        let Some(reference) = args.get("recover_ref") else { return Ok(None) };
        if args.as_object().is_none_or(|args| args.keys().any(|key| !matches!(key.as_str(), "recover_ref" | "tool"))) || reference.as_str().is_none() {
            return Err(ToolError::new("INVALID_ARGS", "Pass recover_ref alone."));
        }
        self.locator(reference.as_str().unwrap_or_default()).map(Some)
            .ok_or_else(|| ToolError::new("STALE_REF", "This ref has no recent named locator. Take a new snapshot."))
    }

    fn locator(&self, reference: &str) -> Option<&Locator<W>> {
        self.0.iter().rev().find(|(id, _)| id == reference).map(|(_, locator)| locator)
    }
}

impl<W> Locator<W> {
    fn matches(&self, node: &Node) -> bool {
        self.role == node.role && self.name == node.name && !node.states.contains(&"password")
    }
}

fn locator_path(parent: &str, role: &str, name: &str) -> String {
    if parent.len() > 1024 {
        return parent.to_owned();
    }
    let label = if matches!(role, "window" | "document") { "" } else { name };
    format!("{parent}/{role}:{}", quote(label, 160))
}

fn recovery_candidates<T>(
    candidates: impl Iterator<Item = T>, path: Option<&str>, key: impl Fn(&T) -> &str, truncated: bool,
) -> Result<(Vec<T>, &'static str), ToolError> {
    if truncated {
        return Err(ToolError::new("TRUNCATED", "Recovery could not check the whole window. Inspect the relevant subtree."));
    }
    let mut entries: Vec<_> = candidates.collect();
    if entries.is_empty() {
        return Err(ToolError::new("NOT_FOUND", "The control is no longer present in its original window."));
    }
    let exact = path.filter(|path| entries.iter().any(|entry| key(entry) == *path));
    if let Some(path) = exact {
        entries.retain(|entry| key(entry) == path);
    }
    let notice = if entries.len() == 1 && (path.is_none() || exact.is_some()) {
        "Recovered one matching control"
    } else {
        REVIEW_RECOVERY
    };
    entries.truncate(20);
    Ok((entries, notice))
}

const REVIEW_RECOVERY: &str = "Review these candidates before acting (up to 20)";

fn unique_replacement<T>(result: Result<(Vec<T>, &'static str), ToolError>) -> Result<Option<T>, ToolError> {
    match result {
        Ok((mut candidates, notice)) if notice != REVIEW_RECOVERY && candidates.len() == 1 => Ok(candidates.pop()),
        Ok(_) => Err(ToolError::new("AMBIGUOUS", "The control changed section or has multiple matches. Use a11y_find with recover_ref to review candidates.")),
        Err(error) if error.code == "NOT_FOUND" => Ok(None),
        Err(error) => Err(error),
    }
}

fn recovery_contexts<T>(entries: &[T], notice: &str, key: impl Fn(&T) -> &str) -> Vec<String> {
    if notice != REVIEW_RECOVERY { return Vec::new(); }
    entries.iter().map(|entry| {
        let path = key(entry);
        let start = path.char_indices().rev().nth(199).map_or(0, |(i, _)| i);
        format!(" · context {}", &path[start..])
    }).collect()
}

fn recovery_report(notice: &str, window: isize, lines: Vec<String>, contexts: Vec<String>) -> ToolResult {
    let lines = lines.into_iter().enumerate().map(|(index, mut line)| {
        if let Some(context) = contexts.get(index) { line.push_str(context); }
        line
    }).collect::<Vec<_>>();
    Ok(format!("{notice} in w{window:X}\n{}", lines.join("\n")))
}

#[derive(Clone, Copy)]
enum WaitFor<'a> {
    State(&'a str),
    Value(&'a str),
    ValueChanged,
}

fn collection_role(role: &str) -> bool {
    matches!(role, "table" | "datagrid" | "list" | "tree")
}

fn collection_item(node: &Node, reference: String) -> Value {
    json!({
        "ref_id": reference, "role": node.role, "name": lines(&node.name).chars().take(120).collect::<String>(),
        "value": node.value.as_deref().map(|value| lines(value).chars().take(120).collect::<String>()),
        "selected": node.states.contains(&"selected")
    })
}

fn grid_page(
    role: &str, rows: i32, columns: i32, args: &Value, headers: Vec<Value>,
    mut cell: impl FnMut(i32, i32) -> Option<Value>,
) -> ToolResult {
    let from = args["offset"].as_u64().unwrap_or(0).min(rows as u64) as i32;
    let (first_col, last_col) = grid_columns(args, columns);
    let cols = last_col - first_col;
    let page_size = (args["max_elements"].as_u64().unwrap_or(20).clamp(1, 50) as i32)
        .min(64 / cols.max(1));
    let end = from.saturating_add(page_size).min(rows);
    let page: Vec<_> = (from..end).map(|row| {
        let cells: Vec<_> = (first_col..last_col).map(|col| cell(row, col)).collect();
        json!({"index": row, "cells": cells})
    }).collect();
    let result = json!({"role": role, "total_rows": rows, "total_columns": columns, "offset": from,
        "next_offset": (end < rows).then_some(end), "column_offset": first_col,
        "next_column_offset": (last_col < columns).then_some(last_col),
        "headers": headers, "rows": page}).to_string();
    if result.chars().count() > MAX_RESULT_CHARS {
        return Err(ToolError::new("PAGE_TOO_LARGE", "Use a smaller max_elements for this collection."));
    }
    Ok(result)
}

fn grid_columns(args: &Value, columns: i32) -> (i32, i32) {
    let start = args["column_offset"].as_u64().unwrap_or(0).min(columns as u64) as i32;
    (start, start.saturating_add(16).min(columns))
}

/// Summarize the rows the accessibility provider exposes. A virtualized
/// control may expose only part of its data, even when our walk is complete.
fn collection_page(
    nodes: &[Node], role: &str, args: &Value, truncated: bool,
    mut reference: impl FnMut(usize) -> String,
) -> ToolResult {
    let mut headers = Vec::new();
    let mut rows = Vec::<(usize, Vec<usize>)>::new();
    let mut row_depth = None;
    let mut nested = None;
    for (index, node) in nodes.iter().enumerate() {
        if nested.is_some_and(|depth| node.depth > depth) { continue; }
        nested = None;
        if collection_role(node.role) {
            nested = Some(node.depth);
            continue;
        }
        if row_depth.is_some_and(|depth| node.depth <= depth) { row_depth = None; }
        if node.role == "headeritem" && row_depth.is_none() {
            headers.push(index);
        } else if matches!(node.role, "row" | "listitem" | "treeitem") || (node.role == "dataitem" && row_depth.is_none()) {
            rows.push((index, Vec::new()));
            row_depth = Some(node.depth);
        } else if row_depth.is_some() && !matches!(node.role, "group" | "pane" | "header") {
            rows.last_mut().unwrap().1.push(index);
        }
    }
    let offset = args["offset"].as_u64().unwrap_or(0).min(rows.len() as u64) as usize;
    let limit = args["max_elements"].as_u64().unwrap_or(20).clamp(1, 50) as usize;
    let end = (offset + limit).min(rows.len());
    let headers: Vec<_> = headers.into_iter().take(24).map(|index| collection_item(&nodes[index], reference(index))).collect();
    let page: Vec<_> = rows[offset..end].iter().enumerate().map(|(position, (index, children))| {
        let mut row = collection_item(&nodes[*index], reference(*index));
        row["index"] = json!(offset + position);
        row["items_truncated"] = json!(children.len() > 16);
        row["items"] = json!(children.iter().take(16).map(|&child| collection_item(&nodes[child], reference(child))).collect::<Vec<_>>());
        row
    }).collect();
    let summary = json!({"role": role, "offset": offset, "next_offset": (end < rows.len()).then_some(end),
        "exposed_rows": rows.len(), "scan_truncated": truncated, "headers": headers, "rows": page});
    let result = summary.to_string();
    if result.chars().count() > MAX_RESULT_CHARS {
        return Err(ToolError::new("PAGE_TOO_LARGE", "Use a smaller max_elements for this collection."));
    }
    Ok(result)
}

impl<'a> WaitFor<'a> {
    fn from_args(args: &'a Value) -> Result<Option<Self>, ToolError> {
        let conditions = ["state", "value", "value_changed"].into_iter().filter(|key| args.get(*key).is_some()).count();
        if args.get("ref_id").is_none() && conditions == 0 {
            return Ok(None);
        }
        let invalid = || ToolError::new("INVALID_ARGS", "Pass ref_id with exactly one state, value or value_changed:true, and optionally timeout_ms.");
        if args["ref_id"].as_str().is_none() || conditions != 1 || args.as_object().is_none_or(|args| {
            args.keys().any(|key| !matches!(key.as_str(), "ref_id" | "state" | "value" | "value_changed" | "timeout_ms" | "tool"))
        }) {
            return Err(invalid());
        }
        let condition = if let Some(state) = args["state"].as_str() {
            if !matches!(state, "enabled" | "disabled" | "checked" | "unchecked" | "mixed" | "selected" | "expanded" | "collapsed" | "focused") {
                return Err(invalid());
            }
            Self::State(state)
        } else if let Some(value) = args["value"].as_str() {
            Self::Value(value)
        } else if args["value_changed"].as_bool() == Some(true) {
            Self::ValueChanged
        } else {
            return Err(invalid());
        };
        Ok(Some(condition))
    }

    #[cfg(any(test, not(windows)))]
    fn wait(self, args: &Value, cancel: &AtomicBool, read: impl FnMut() -> Result<Option<Node>, ToolError>) -> ToolResult {
        self.wait_with(args, cancel, read, std::thread::sleep)
    }

    fn wait_with(self, args: &Value, cancel: &AtomicBool, mut read: impl FnMut() -> Result<Option<Node>, ToolError>, mut pause: impl FnMut(Duration)) -> ToolResult {
        let timeout = Duration::from_millis(args["timeout_ms"].as_u64().unwrap_or(5_000).min(15_000));
        let deadline = Instant::now() + timeout;
        let mut baseline = None;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(ToolError::new("CANCELLED", "Cancelled."));
            }
            let matched = if let Some(node) = read()? { match self {
                Self::State("enabled") => !node.states.contains(&"disabled"),
                Self::State(state) => node.states.contains(&state),
                Self::Value(_) | Self::ValueChanged => {
                    if node.states.contains(&"password") {
                        return Err(ToolError::new("PASSWORD", "Trex never reads password field values."));
                    }
                    let value = node.value.ok_or_else(|| ToolError::new("NO_VALUE", "The control exposes no accessible value."))?;
                    match self {
                        Self::Value(expected) => value == expected,
                        _ => baseline.get_or_insert_with(|| value.clone()) != &value,
                    }
                }
            }} else { false };
            if matched {
                return Ok(format!("Condition met for {}.", args["ref_id"].as_str().unwrap_or("the control")));
            }
            if Instant::now() >= deadline {
                return Err(ToolError::new("TIMEOUT", "The control did not reach the requested condition."));
            }
            pause(Duration::from_millis(200).min(deadline.saturating_duration_since(Instant::now())));
        }
    }
}

/// `  - @s3:e5 edit "Texto" value="hola" focused [set_value]`
pub fn format_node(node: &Node) -> String {
    let mut line = format!("{}- ", "  ".repeat(node.depth));
    if let Some(reference) = &node.reference {
        line.push_str(reference);
        line.push(' ');
    }
    line.push_str(node.role);
    if !node.name.trim().is_empty() {
        line.push(' ');
        line.push_str(&quote(node.name.trim(), 80));
    }
    if let Some(value) = &node.value {
        line.push_str(" value=");
        line.push_str(&quote(value, 120));
    }
    for state in &node.states {
        line.push(' ');
        line.push_str(state);
    }
    if !node.actions.is_empty() {
        line.push_str(&format!(" [{}]", node.actions.join(",")));
    }
    line
}

// --- Servidor MCP ------------------------------------------------------------------

const PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

fn respond(output: &mut impl Write, message: &Value) -> Result<()> {
    serde_json::to_writer(&mut *output, message)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

/// Lo que está atendiendo el motor y lo que se canceló antes de empezar.
#[derive(Default)]
struct Flight {
    current: Option<String>,
    cancelled: HashSet<String>,
}

/// Atiende peticiones MCP por líneas hasta que se cierre la entrada.
///
/// El motor vive en su propio hilo (UI Automation es COM; AT-SPI, su propio
/// runtime de D-Bus): este hilo sigue
/// leyendo mientras una acción tarda, para atender `ping`, la lista de
/// herramientas y las cancelaciones. Una llamada cancelada no responde.
pub fn serve_with<E, F>(factory: F, mode: &str, keyboard: bool, input: impl BufRead, output: impl Write + Send + 'static) -> Result<()>
where
    E: Engine,
    F: FnOnce() -> Result<E> + Send + 'static,
{
    serve_with_grace(factory, mode, keyboard, false, false, None, input, output, SHUTDOWN_GRACE)
}

/// Lo que espera el servidor, al cerrarse la entrada, a que el hilo del motor termine lo pendiente.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

/// `serve_with` con la espera de cierre explícita. Solo dura tanto como haga falta: sale en cuanto
/// el hilo del motor termina; las pruebas la alargan para que una máquina saturada no les pierda respuestas.
fn serve_with_grace<E, F>(factory: F, mode: &str, keyboard: bool, screenshot: bool, fast: bool, scope_file: Option<PathBuf>, input: impl BufRead, output: impl Write + Send + 'static, grace: Duration) -> Result<()>
where
    E: Engine,
    F: FnOnce() -> Result<E> + Send + 'static,
{
    let output = Arc::new(Mutex::new(output));
    let flight = Arc::new(Mutex::new(Flight::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    // Trex CLI lee la actividad en structuredContent. Claude Code, si existe, solo enseña
    // al modelo ese bloque y pierde el texto: el árbol, las referencias y los cambios.
    let native = Arc::new(AtomicBool::new(false));
    let shareable = scope_file.is_some();
    let (jobs, receiver) = mpsc::channel::<(Value, String, Value, Instant)>();
    let worker = {
        let (output, flight, cancel, native) = (output.clone(), flight.clone(), cancel.clone(), native.clone());
        std::thread::spawn(move || {
            let mut engine = factory().map_err(|error| error.to_string());
            for (id, tool, args, received) in receiver {
                let queued = received.elapsed();
                let mut timing = None;
                let key = id.to_string();
                {
                    let mut flight = flight.lock().unwrap();
                    if flight.cancelled.remove(&key) {
                        continue;
                    }
                    flight.current = Some(key.clone());
                }
                cancel.store(false, Ordering::SeqCst);
                let mut activity = Vec::new();
                let result = match &mut engine {
                    Ok(engine) => WindowScope::load(scope_file.as_deref()).map_err(|_| {
                        ToolError::new("WINDOW_SCOPE", "The chat's shared-window settings could not be read.")
                    }).and_then(|scope| {
                        engine.set_scope(scope);
                        let target = engine.activity_target(&tool, &args);
                        if tool == SCREENSHOT_TOOL {
                            let result = engine.screenshot(&args, &cancel);
                            if let Some(target) = target {
                                activity.push(Activity::new(&tool, target, &args, result.as_ref().ok().map(|(text, _)| text.as_str())));
                            }
                            result.map(|(text, png)| {
                                use base64::Engine as _;
                                json!([{"type": "text", "text": clip_result(text)},
                                    {"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(png)}])
                            })
                        } else {
                            let result = engine.call(&tool, &args, &cancel);
                            if fast && tool != "status" { timing = engine.timing(); }
                            if tool == "batch" {
                                activity = engine.take_batch_activity();
                            } else if let Some(target) = target {
                                activity.push(Activity::new(&tool, target, &args, result.as_deref().ok()));
                            }
                            result.map(|text| json!([{"type": "text", "text": clip_result(text)}]))
                        }
                    }),
                    Err(error) => Err(ToolError::new("ENGINE_UNAVAILABLE", error.clone())),
                };
                let cancelled = {
                    let mut flight = flight.lock().unwrap();
                    flight.current = None;
                    flight.cancelled.remove(&key)
                };
                if cancelled {
                    continue;
                }
                let mut result = match result {
                    Ok(content) => json!({"content": content, "isError": false}),
                    Err(error) => json!({"content": [{"type": "text", "text": clip_result(format!("{}: {}", error.code, error.message))}], "isError": true}),
                };
                if !activity.is_empty() || timing.is_some() {
                    let mut metadata = json!({"trexA11yActivity": activity});
                    if let Some(mut timing) = timing {
                        timing["queueMs"] = json!(queued.as_millis());
                        metadata["trexA11yTiming"] = timing;
                    }
                    // The chat reads this copy for every other client.
                    if let Some(content) = result["content"].as_array_mut() {
                        content.push(json!({"type":"text", "text": metadata.to_string()}));
                    }
                    if native.load(Ordering::SeqCst) {
                        result["structuredContent"] = metadata;
                    }
                }
                let _ = respond(&mut *output.lock().unwrap(), &json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
        })
    };
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            respond(&mut *output.lock().unwrap(), &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Invalid JSON"}}))?;
            continue;
        };
        let method = message["method"].as_str().unwrap_or("");
        if method == "notifications/cancelled" {
            let request = message["params"]["requestId"].to_string();
            let mut flight = flight.lock().unwrap();
            if flight.current.as_deref() == Some(request.as_str()) {
                cancel.store(true, Ordering::SeqCst);
            }
            flight.cancelled.insert(request);
            continue;
        }
        // Las demás notificaciones (sin id) no tienen respuesta.
        let Some(id) = message.get("id").cloned() else { continue };
        let reply = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        let fail = |code: i32, text: String| json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}});
        let response = match method {
            "initialize" => {
                native.store(message["params"]["clientInfo"]["name"] == "trex-agent", Ordering::SeqCst);
                let asked = message["params"]["protocolVersion"].as_str().unwrap_or("");
                let protocol = if PROTOCOLS.contains(&asked) { asked } else { "2025-06-18" };
                let mut guidance = instructions(mode, keyboard);
                if fast && mode == "full" {
                    guidance.insert_str(0, "For known controls, prefer one guarded a11y_batch with exact role + name per step over repeated snapshots. Only combine intended steps; stop for decisions, navigation or dialogs. Use fresh refs for ambiguous controls. ");
                }
                if screenshot {
                    guidance.push_str(" Use the accessibility tree and action results for routine work. Use a11y_screenshot only when visual information is needed to complete the task and the tree or action result cannot answer the question. Capture the smallest useful area. Use accessibility refs for actions.");
                }
                if shareable {
                    guidance.push_str(" In a chat limited to shared windows, list only the available windows with a11y_list_windows. If you need another window, ask the user to share it.");
                }
                guidance.push_str(" Use a11y_status with a window target to diagnose an incomplete accessibility tree. Use guarded batches with state checks for sequences where the form must stay on the same window.");
                reply(json!({"protocolVersion": protocol, "capabilities": {"tools": {}},
                    "serverInfo": {"name": "trex-a11y", "version": format!("trex {}", env!("CARGO_PKG_VERSION"))},
                    "instructions": guidance}))
            }
            "ping" => reply(json!({})),
            "tools/list" => reply(json!({"tools": tools_with_capture(mode, keyboard, screenshot, fast)})),
            "tools/call" => {
                let name = message["params"]["name"].as_str().unwrap_or("");
                match name.strip_prefix(crate::a11y_mcp::PREFIX).filter(|tool| allowed(tool, mode, keyboard) || (screenshot && *tool == SCREENSHOT_TOOL)) {
                    None => fail(-32602, format!("Tool {name} is not available in this accessibility session.")),
                    Some(tool) => {
                        let args = message["params"].get("arguments").filter(|value| value.is_object()).cloned().unwrap_or_else(|| json!({}));
                        // Cada paso de un lote pasa el mismo filtro que una llamada suelta.
                        if let Some(problem) = (tool == "batch").then(|| batch_problem(&args, mode, keyboard)).flatten() {
                            reply(json!({"content": [{"type": "text", "text": format!("INVALID_ARGS: {problem}")}], "isError": true}))
                        } else {
                            let _ = jobs.send((id.clone(), tool.to_owned(), args, Instant::now()));
                            continue;
                        }
                    }
                }
            }
            other => fail(-32601, format!("Unknown method {other}")),
        };
        respond(&mut *output.lock().unwrap(), &response)?;
    }
    // Entrada cerrada: lo pendiente termina (o se abandona si sigue bloqueado al salir).
    drop(jobs);
    cancel.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + grace;
    while !worker.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// El motor de esta plataforma, si Trex lo tiene.
pub fn available() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

pub fn window_inventory() -> Result<Value> {
    #[cfg(windows)]
    return uia::UiaEngine::new(false)?.inventory().map_err(|error| anyhow::anyhow!(error.message));
    #[cfg(target_os = "linux")]
    return Ok(atspi::AtspiEngine::new(false)?.inventory());
    #[cfg(target_os = "macos")]
    {
        anyhow::ensure!(ax::probe().is_none(), "macOS has not granted trex the Accessibility permission");
        Ok(ax::AxEngine::new(false)?.inventory())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    anyhow::bail!("window inventory is not available on this system");
}

/// Por qué el motor no se puede usar ahora en este equipo, o None si se puede.
/// No abre aplicaciones ni lee la pantalla.
pub fn unavailable_reason() -> Option<&'static str> {
    #[cfg(windows)]
    return None;
    #[cfg(target_os = "linux")]
    return atspi::probe();
    #[cfg(target_os = "macos")]
    return ax::probe();
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    return Some("unsupportedPlatform");
}

/// El motor de macOS sin servidor, para la prueba que lo usa sobre su propia ventana.
#[cfg(target_os = "macos")]
#[doc(hidden)]
pub fn macos_engine(keyboard: bool) -> Result<impl Engine> {
    ax::AxEngine::new(keyboard)
}

pub fn serve(mode: &str, keyboard: bool, _screenshot: bool, _fast: bool, _scope: Option<PathBuf>) -> Result<()> {
    anyhow::ensure!(matches!(mode, "plan" | "full"), "accessibility MCP mode must be plan or full");
    #[cfg(windows)]
    {
        let stdin = std::io::stdin();
        serve_with_grace(move || uia::UiaEngine::configured(keyboard, _fast), mode, keyboard, _screenshot, _fast, _scope, stdin.lock(), std::io::stdout(), SHUTDOWN_GRACE)
    }
    #[cfg(target_os = "linux")]
    {
        let stdin = std::io::stdin();
        serve_with_grace(move || atspi::AtspiEngine::new(keyboard), mode, keyboard, false, false, _scope, stdin.lock(), std::io::stdout(), SHUTDOWN_GRACE)
    }
    #[cfg(target_os = "macos")]
    {
        let stdin = std::io::stdin();
        serve_with_grace(move || ax::AxEngine::new(keyboard), mode, keyboard, false, false, _scope, stdin.lock(), std::io::stdout(), SHUTDOWN_GRACE)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    anyhow::bail!("the Trex accessibility engine is not available on this system")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo(Arc<Mutex<Vec<String>>>);
    impl Engine for Echo {
        fn call(&mut self, tool: &str, args: &Value, cancel: &AtomicBool) -> ToolResult {
            self.0.lock().unwrap().push(tool.to_owned());
            if tool == "click" {
                return Err(ToolError::new("USER_ACTIVE", "the user is working in that window"));
            }
            if tool == "wait" {
                // Una espera larga que solo termina si se cancela.
                while !cancel.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return Err(ToolError::new("CANCELLED", "cancelled"));
            }
            Ok(format!("{tool} {args}"))
        }

        fn screenshot(&mut self, args: &Value, _cancel: &AtomicBool) -> std::result::Result<(String, Vec<u8>), ToolError> {
            let label = if args["window_id"] == "wA1" { "window wA1 · crop x=8 y=4 width=20 height=30" } else { "window w123" };
            Ok((label.into(), vec![1, 2, 3]))
        }

        fn activity_target(&mut self, _: &str, args: &Value) -> Option<ActivityTarget> {
            (args["window_id"] == "wA1").then(|| ActivityTarget::new(0xA1, "Fixture", "test.exe", args["ref_id"].as_str(), None))
        }
    }

    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);
    impl Write for Shared {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn run_with(mode: &str, keyboard: bool, requests: &[Value]) -> (Vec<Value>, Vec<String>) {
        let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let output = Shared::default();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine_calls = calls.clone();
        // The server stops waiting for its engine thread after a grace period; a CI runner that freezes
        // for seconds must not make it give up before the replies of the requests above are written.
        serve_with_grace(move || Ok(Echo(engine_calls)), mode, keyboard, false, false, None, input.as_bytes(), output.clone(), Duration::from_secs(60)).unwrap();
        let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        let mut replies: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        replies.sort_by_key(|reply| reply["id"].to_string());
        let calls = calls.lock().unwrap().clone();
        (replies, calls)
    }

    fn run(mode: &str, requests: &[Value]) -> (Vec<Value>, Vec<String>) {
        run_with(mode, false, requests)
    }

    #[test]
    fn long_accessibility_sessions_accept_reads_and_actions_without_a_call_quota() {
        // Echo is an in-memory engine. No OS window or keyboard is used.
        let requests: Vec<_> = (1..=2050).map(|id| {
            let name = if id % 2 == 0 { "a11y_toggle" } else { "a11y_list_windows" };
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":{}}})
        }).collect();
        let (replies, calls) = run("full", &requests);
        assert_eq!(calls.len(), requests.len());
        assert_eq!(replies.len(), requests.len());
        assert!(replies.iter().all(|reply| reply["result"]["isError"] == false));
        assert_eq!(calls.last().unwrap(), "toggle");
    }

    #[test]
    fn direct_actions_are_opt_in_and_never_available_in_plan() {
        let action = |fast| tools_with_capture("full", false, false, fast).into_iter().find(|tool| tool["name"] == "a11y_set_value").unwrap();
        assert_eq!(action(false)["inputSchema"]["required"], json!(["ref_id","value"]));
        assert_eq!(action(true)["inputSchema"]["required"], json!(["value"]));
        assert_eq!(action(true)["inputSchema"]["properties"]["role"]["type"], "string");
        assert!(tools_with_capture("plan", false, false, true).iter().all(|tool| tool["annotations"]["readOnlyHint"] == true));
    }

    #[test]
    fn plan_publishes_only_reads_and_shortcuts_need_the_setting() {
        assert!(READ_TOOLS.iter().all(|tool| !ACTION_TOOLS.contains(tool)));
        let huge = clip_result("é".repeat(MAX_RESULT_CHARS + 10));
        assert!(huge.starts_with(&"é".repeat(MAX_RESULT_CHARS)) && huge.contains("truncated"), "huge results are clipped");
        assert_eq!(clip_result("ok".into()), "ok");
        let plan: Vec<_> = tools("plan", true).iter().map(|tool| tool["name"].as_str().unwrap().to_owned()).collect();
        assert_eq!(plan.len(), READ_TOOLS.len(), "plan never gets actions, not even the keyboard");
        assert!(plan.iter().all(|name| name.starts_with("a11y_")));
        assert!(KEYBOARD_TOOLS.iter().all(|tool| !ACTION_TOOLS.contains(tool) && !READ_TOOLS.contains(tool)));
        assert!(!tools("full", false).iter().any(|tool| tool["name"] == "a11y_press"), "shortcuts need the setting");
        assert!(tools("full", true).iter().any(|tool| tool["name"] == "a11y_press"));
        let full = tools("full", false);
        assert_eq!(full.len(), READ_TOOLS.len() + ACTION_TOOLS.len());
        assert!(full.iter().all(|tool| !tool["description"].as_str().unwrap().is_empty()));
        assert!(full.iter().any(|tool| tool["name"] == "a11y_set_value" && tool["inputSchema"]["required"] == json!(["ref_id", "value"])));
        // Unos 3 500 tokens de esquemas en modo completo.
        let size = serde_json::to_string(&full).unwrap().len();
        assert!(size < 14_000, "catalog is {size} bytes");
    }

    #[test]
    fn the_server_answers_and_enforces_the_mode() {
        let (replies, calls) = run("plan", &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "a11y_snapshot", "arguments": {"app": "notepad"}}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "a11y_click", "arguments": {"ref_id": "@s1:e1"}}}),
        ]);
        assert_eq!(replies.len(), 4, "notifications get no reply");
        // Respuestas ordenadas por id: 1 initialize, 2 tools/list, 3 snapshot, 4 click rechazado.
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(replies[0]["result"]["serverInfo"]["name"], "trex-a11y");
        assert!(replies[0]["result"]["instructions"].as_str().unwrap().contains("read-only"));
        assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), READ_TOOLS.len());
        assert_eq!(replies[2]["result"]["content"][0]["text"], "snapshot {\"app\":\"notepad\"}");
        assert_eq!(replies[3]["error"]["code"], -32602, "plan never reaches an action");
        assert_eq!(calls, ["snapshot"]);
        let (replies, _) = run("full", &[json!({"jsonrpc": "2.0", "id": "x", "method": "tools/call", "params": {"name": "a11y_click", "arguments": {}}})]);
        assert_eq!(replies[0]["result"]["isError"], true);
        assert_eq!(replies[0]["result"]["content"][0]["text"], "USER_ACTIVE: the user is working in that window");
        let (replies, _) = run_with("full", false, &[json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "a11y_press", "arguments": {"keys": "ctrl+s"}}})]);
        assert_eq!(replies[0]["error"]["code"], -32602, "no keyboard without the setting");
    }

    #[test]
    fn window_capture_requires_permission_and_returns_mcp_image_content() {
        let requests = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "a11y_screenshot", "arguments": {"window_id": "w123"}}}),
        ];
        let (off, _) = run("plan", &requests);
        assert!(!off[0]["result"]["tools"].as_array().unwrap().iter().any(|tool| tool["name"] == "a11y_screenshot"));
        assert_eq!(off[1]["error"]["code"], -32602);
        let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let output = Shared::default();
        serve_with_grace(move || Ok(Echo(Arc::default())), "plan", false, true, false, None, input.as_bytes(), output.clone(), Duration::from_secs(60)).unwrap();
        let output = output.0.lock().unwrap();
        let mut messages = std::str::from_utf8(&output).unwrap().lines().map(|line| serde_json::from_str::<Value>(line).unwrap());
        let tools = messages.next().unwrap();
        assert!(tools["result"]["tools"].as_array().unwrap().iter().any(|tool| {
            tool["name"] == "a11y_screenshot" && tool["annotations"]["readOnlyHint"] == true
        }));
        let image = messages.next().unwrap();
        assert_eq!(image["result"]["content"], json!([
            {"type": "text", "text": "window w123"},
            {"type": "image", "mimeType": "image/png", "data": "AQID"},
        ]));
        assert!(batch_problem(&json!({"steps": [{"tool": "screenshot", "window_id": "w123"}]}), "full", true).is_some());
    }

    #[test]
    fn window_activity_reports_the_capture_area_without_copying_pixels_into_metadata() {
        let call = |client: &str| {
            let requests = [
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
                    "capabilities": {}, "clientInfo": {"name": client, "version": "1"}}}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                    "name": "a11y_screenshot", "arguments": {"window_id": "wA1", "ref_id": "@s1:e1"}}}),
            ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
            let output = Shared::default();
            serve_with_grace(move || Ok(Echo(Arc::default())), "plan", false, true, false, None, requests.as_bytes(), output.clone(), Duration::from_secs(60)).unwrap();
            let lines = output.0.lock().unwrap();
            let last = std::str::from_utf8(&lines).unwrap().lines().last().unwrap().to_string();
            serde_json::from_str::<Value>(&last).unwrap()["result"].clone()
        };
        let result = call("trex-agent");
        // Un cliente que prefiere structuredContent al texto tiene que recibir el texto.
        let other = call("claude-code");
        assert!(other.get("structuredContent").is_none());
        assert_eq!(other["content"], result["content"]);
        assert_eq!(result["content"][1]["data"], "AQID");
        let metadata = &result["structuredContent"];
        assert_eq!(metadata["trexA11yActivity"][0]["window_id"], "wA1");
        assert_eq!(metadata["trexA11yActivity"][0]["area"], "element x=8 y=4 width=20 height=30");
        assert_eq!(serde_json::from_str::<Value>(result["content"][2]["text"].as_str().unwrap()).unwrap(), *metadata);
        assert!(!metadata.to_string().contains("AQID"));
    }

    #[test]
    fn recovery_uses_the_original_section_and_flags_ambiguous_candidates() {
        let first = locator_path("", "group", "Facturación");
        let second = locator_path("", "group", "Envío");
        let billing = locator_path(&first, "button", "Guardar");
        let shipping = locator_path(&second, "button", "Guardar");
        let candidates = [billing.clone(), shipping.clone()];
        let (matches, notice) = recovery_candidates(candidates.clone().into_iter(), Some(&shipping), String::as_str, false).unwrap();
        assert_eq!(matches, [shipping]);
        assert!(notice.starts_with("Recovered"));
        let (matches, notice) = recovery_candidates(candidates.into_iter(), Some("/missing"), String::as_str, false).unwrap();
        assert_eq!(matches.len(), 2);
        assert!(notice.starts_with("Review"));
        assert!(recovery_candidates([billing].into_iter(), None, String::as_str, true).is_err());
    }

    #[test]
    fn state_and_value_waits_check_live_values_without_returning_them() {
        let args = json!({"ref_id": "@s1:e1", "state": "checked", "timeout_ms": 0});
        let cancel = AtomicBool::new(false);
        let condition = WaitFor::from_args(&args).unwrap().unwrap();
        assert!(condition.wait(&args, &cancel, || Ok(Some(Node { states: vec!["checked"], ..Default::default() }))).is_ok());
        assert_eq!(condition.wait(&args, &cancel, || Ok(Some(Node::default()))).unwrap_err().code, "TIMEOUT");
        let args = json!({"ref_id": "@s1:e2", "value_changed": true});
        let mut values = ["", "changed"].into_iter();
        let message = WaitFor::from_args(&args).unwrap().unwrap().wait(&args, &cancel, || {
            Ok(Some(Node { value: values.next().map(str::to_owned), ..Default::default() }))
        }).unwrap();
        assert!(!message.contains("changed"));
        let args = json!({"ref_id": "@s1:e2", "value": "secret"});
        let error = WaitFor::from_args(&args).unwrap().unwrap().wait(&args, &cancel, || {
            Ok(Some(Node { states: vec!["password"], ..Default::default() }))
        }).unwrap_err();
        assert_eq!(error.code, "PASSWORD");
    }

    #[test]
    fn collection_pages_keep_row_and_column_positions() {
        let nodes = [
            Node { role: "headeritem", name: "Producto".into(), ..Default::default() },
            Node { role: "row", ..Default::default() },
            Node { role: "dataitem", name: "A".into(), depth: 1, ..Default::default() },
            Node { role: "row", states: vec!["selected"], ..Default::default() },
            Node { role: "dataitem", name: "B".into(), depth: 1, ..Default::default() },
        ];
        let page = collection_page(&nodes, "table", &json!({"offset": 1, "max_elements": 1}), false, |i| format!("@s1:e{i}")).unwrap();
        let result: Value = serde_json::from_str(&page).unwrap();
        assert_eq!(result["headers"][0]["name"], "Producto");
        assert_eq!(result["rows"][0]["index"], 1);
        assert_eq!(result["rows"][0]["selected"], true);
        assert_eq!(result["rows"][0]["items"][0]["name"], "B");
        let page = grid_page("table", 3, 20, &json!({"offset": 1, "column_offset": 18, "max_elements": 1}), vec![], |r, c| Some(json!([r, c]))).unwrap();
        let result: Value = serde_json::from_str(&page).unwrap();
        assert_eq!(result["rows"][0]["cells"], json!([[1,18], [1,19]]));
        assert_eq!(result["next_offset"], 2);
    }

    #[test]
    fn shared_windows_settings_distinguish_all_from_empty_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scope");
        assert!(WindowScope::load(Some(&path)).unwrap().allows("w1"));
        std::fs::write(&path, br#"["w1"]"#).unwrap();
        let scope = WindowScope::load(Some(&path)).unwrap();
        assert!(scope.allows("w1") && !scope.allows("w10"));
        std::fs::write(&path, b"[]").unwrap();
        assert!(!WindowScope::load(Some(&path)).unwrap().allows("w1"));
        std::fs::write(&path, b"{").unwrap();
        assert!(WindowScope::load(Some(&path)).is_err());
    }

    #[test]
    fn a_slow_call_does_not_block_the_server_and_can_be_cancelled() {
        let (replies, calls) = run("plan", &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "a11y_wait", "arguments": {}}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "a11y_status", "arguments": {}}}),
        ]);
        let ids: Vec<String> = replies.iter().map(|reply| reply["id"].to_string()).collect();
        assert_eq!(ids, ["2", "3"], "the cancelled call gets no reply and the next one still runs");
        // Según cuándo llegue la cancelación, la espera ni empieza o se corta a mitad.
        assert!(calls == ["wait", "status"] || calls == ["status"], "{calls:?}");
    }

    #[test]
    fn nodes_are_compact_lines() {
        let node = Node { depth: 2, reference: Some("@s3:e5".into()), role: "edit", name: "Texto\nlargo".into(),
            value: Some("x".repeat(130)), states: vec!["focused"], actions: vec!["set_value"] };
        let line = format_node(&node);
        assert!(line.starts_with("    - @s3:e5 edit \"Texto⏎largo\" value=\""), "{line}");
        assert!(line.ends_with("…(130 chars)\" focused [set_value]"), "{line}");
        // Los saltos del Bloc de notas (\r) se ven, no desaparecen.
        assert_eq!(quote("Título\r\rVerso\r\nOtro\nFin", 80), "\"Título⏎⏎Verso⏎Otro⏎Fin\"");
        assert_eq!(lines("a\r\rb\r\nc"), "a\n\nb\nc");
        assert_eq!(format_node(&Node { role: "text", name: "Hola".into(), ..Node::default() }), "- text \"Hola\"");
        assert_eq!(quote("comillas \"y\" barra \\", 80), r#""comillas \"y\" barra \\""#);
    }
}
