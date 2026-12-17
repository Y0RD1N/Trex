//! Control por accesibilidad: el motor propio de Trex (`crate::a11y`) como
//! servidor MCP (`trex-agent a11y-mcp`).
//!
//! Opera las aplicaciones mediante el árbol de accesibilidad del sistema (UI
//! Automation en Windows, AT-SPI en Linux, AXUIElement en macOS), sin mover el ratón ni escribir con el teclado de la
//! persona. Es una integración independiente del control de computadora
//! (`trex_desktop`): la persona elige cuál usar.
//!
//! Antes había un motor externo (agent-desktop). Las configuraciones antiguas
//! que lo piden siguen funcionando con el motor propio.
use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};

pub const PREFIX: &str = "a11y_";

/// Motores que aceptan las configuraciones guardadas: todos usan el propio.
pub fn known_engine(engine: &str) -> Result<()> {
    if !matches!(engine, "auto" | "trex" | "agent-desktop") {
        bail!("unknown accessibility engine {engine}");
    }
    Ok(())
}

/// Disponibilidad para Ajustes: no abre aplicaciones ni lee la pantalla.
pub fn doctor() -> Value {
    let reason = if crate::a11y::available() { crate::a11y::unavailable_reason() } else { Some("unsupportedPlatform") };
    json!({"available": reason.is_none(), "engine": "trex", "platform": std::env::consts::OS, "reason": reason, "windowCapture": cfg!(windows), "fast": cfg!(windows), "windowScope": reason.is_none()})
}

pub fn serve(mode: &str, keyboard: bool, screenshot: bool, scope: Option<std::path::PathBuf>) -> Result<()> {
    serve_configured(mode, keyboard, screenshot, false, scope)
}

pub fn serve_configured(mode: &str, keyboard: bool, screenshot: bool, fast: bool, scope: Option<std::path::PathBuf>) -> Result<()> {
    ensure!(!fast || cfg!(windows), "fast accessibility requires Windows");
    ensure!(matches!(mode, "plan" | "full"), "accessibility MCP mode must be plan or full");
    ensure!(crate::a11y::available(), "the accessibility engine is not available on this system");
    // Sin bus de accesibilidad (Linux sin escritorio) o sin el permiso de
    // Accesibilidad (macOS) el servidor no arranca: la sesión lo marca como no disponible en vez de fallar en cada llamada.
    if let Some(reason) = crate::a11y::unavailable_reason() {
        anyhow::bail!("the accessibility engine cannot run here ({reason})");
    }
    crate::a11y::serve(mode, keyboard, screenshot, fast, scope)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_configurations_keep_working_with_the_builtin_engine() {
        for engine in ["auto", "trex", "agent-desktop"] {
            assert!(known_engine(engine).is_ok(), "{engine}");
        }
        assert!(known_engine("other").is_err());
        let status = doctor();
        assert_eq!(status["engine"], "trex");
        assert_eq!(status["platform"], std::env::consts::OS);
        // macOS: hay motor, pero puede faltar el permiso; entonces no se presenta como otro sistema.
        if cfg!(target_os = "macos") {
            assert!(status["available"] == true || status["reason"] == "a11yPermissionMissing", "{status}");
        }
        if !crate::a11y::available() {
            assert_eq!(status["available"], false);
            assert_eq!(status["reason"], "unsupportedPlatform");
        }
        assert_eq!(status["available"], status["reason"].is_null(), "available exactly when there is no reason");
        assert!(serve("observe", false, false, None).is_err(), "only plan or full");
    }
}
