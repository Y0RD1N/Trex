//! Control por accesibilidad (experimental). De `src/accessibility.ts`.
//!
//! Los asistentes manejan las aplicaciones por el árbol de accesibilidad del sistema, sin mover el ratón ni
//! usar el teclado de la persona. Es independiente del control del escritorio: la persona elige cuál activar.
//! Cada chat arranca su propio servidor con el modo fijado. Los nombres deben coincidir con los de
//! `trex-cli/src/a11y/mod.rs`.
use serde_json::Value;

use super::api::trex_a11y_mcp_config;
use super::browser::{BrowserConfig, BrowserMode};
use crate::backend::Backend;

pub const A11Y_SERVER: &str = "trex_a11y";
pub const A11Y_READ_TOOLS: [&str; 6] = ["a11y_snapshot", "a11y_find", "a11y_get", "a11y_list_windows", "a11y_wait", "a11y_status"];
pub const A11Y_SCREENSHOT_TOOL: &str = "a11y_screenshot";
pub const A11Y_ACTION_TOOLS: [&str; 10] = ["a11y_click", "a11y_set_value", "a11y_toggle", "a11y_expand", "a11y_select", "a11y_scroll",
    "a11y_scroll_to", "a11y_launch", "a11y_window", "a11y_batch"];
/// Atajos de teclado reales: solo con el permiso de Ajustes.
pub const A11Y_KEYBOARD_TOOLS: [&str; 1] = ["a11y_press"];

/// Si la pasarela lleva el permiso de atajos de teclado.
pub fn accessibility_keyboard(config: &BrowserConfig) -> bool { config.args.iter().any(|arg| arg == "--keyboard") }

pub fn accessibility_window_capture(args: &Value) -> bool { crate::json::list(args).iter().any(|arg| arg == "--window-capture") }

/// El servidor para este chat, o el aviso de por qué no se puede usar (un sistema sin motor o sin bus de
/// accesibilidad, Trex CLI antiguo): el chat sigue sin él en vez de fallar al arrancar.
pub async fn accessibility_server(backend: &dyn Backend, mode: BrowserMode, session_id: Option<&str>) -> Result<BrowserConfig, String> {
    trex_a11y_mcp_config(backend, mode, session_id).await
        .map_err(|reason| format!("El control por accesibilidad (experimental) no se activó en este chat: {reason}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::fake::FakeBackend;
    use serde_json::json;

    #[test]
    fn permissions_are_read_from_the_arguments_of_the_server() {
        let config = |args: &[&str]| BrowserConfig { command: "trex-agent".into(), args: args.iter().map(|arg| arg.to_string()).collect() };
        assert!(accessibility_keyboard(&config(&["a11y-mcp", "--keyboard"])) && !accessibility_keyboard(&config(&["a11y-mcp"])));
        assert!(accessibility_window_capture(&json!(["a11y-mcp", "--window-capture"])));
        for args in [json!(["a11y-mcp"]), json!("--window-capture"), Value::Null] { assert!(!accessibility_window_capture(&args)); }
        assert!(!A11Y_READ_TOOLS.iter().any(|tool| A11Y_ACTION_TOOLS.contains(tool) || A11Y_KEYBOARD_TOOLS.contains(tool)));
    }

    #[tokio::test]
    async fn a_system_without_accessibility_leaves_a_warning_instead_of_stopping_the_chat() {
        let backend = FakeBackend::new(|_, args| if args["mode"] == "observe" { Ok(json!({ "command": "trex-agent", "args": ["a11y-mcp"] })) } else { Err("no hay bus de accesibilidad".into()) });
        assert_eq!(accessibility_server(&*backend, BrowserMode::Observe, Some("t-1")).await.unwrap().command, "trex-agent");
        assert_eq!(accessibility_server(&*backend, BrowserMode::Full, None).await.unwrap_err(),
            "El control por accesibilidad (experimental) no se activó en este chat: no hay bus de accesibilidad");
    }
}
