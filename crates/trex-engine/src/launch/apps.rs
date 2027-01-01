//! Blender, HyperFrames y GitHub. De `src/apps.ts`.
//!
//! Los asistentes ven y manejan estas aplicaciones con un servidor MCP por sesión (`trex_apps`). El modo, la
//! carpeta del proyecto y qué aplicaciones se anuncian se fijan al arrancarlo. Los nombres deben coincidir
//! con los de `trex-cli/src/blender_live.rs`, `hyperframes.rs` y `github.rs`.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::api::trex_apps_mcp_config;
use super::browser::{BrowserConfig, BrowserMode};
use crate::backend::Backend;
use crate::session::ApplicationIntegrations;

pub const APPS_SERVER: &str = "trex_apps";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppId { Blender, Hyperframes, Github }

pub const BLENDER_READ_TOOLS: [&str; 3] = ["blender_scene", "blender_view", "blender_render"];
pub const BLENDER_ACTION_TOOLS: [&str; 3] = ["blender_open", "blender_exec", "blender_undo"];
pub const HYPERFRAMES_READ_TOOLS: [&str; 4] = ["hyperframes_project", "hyperframes_docs", "hyperframes_doctor", "hyperframes_check"];
pub const HYPERFRAMES_ACTION_TOOLS: [&str; 4] = ["hyperframes_snapshot", "hyperframes_render", "hyperframes_preview", "hyperframes_init"];
pub const GITHUB_READ_TOOLS: [&str; 7] = ["github_repos", "github_prs", "github_pr_view", "github_pr_checks", "github_issues", "github_runs", "github_api"];
pub const GITHUB_ACTION_TOOLS: [&str; 3] = ["github_pr_create", "github_pr_merge", "github_comment"];

impl AppId {
    /// En el orden en que se anuncian.
    pub const ALL: [Self; 3] = [Self::Blender, Self::Hyperframes, Self::Github];

    pub fn id(self) -> &'static str { match self { Self::Blender => "blender", Self::Hyperframes => "hyperframes", Self::Github => "github" } }
    /// Su nombre para la persona.
    pub fn label(self) -> &'static str { match self { Self::Blender => "Blender", Self::Hyperframes => "HyperFrames", Self::Github => "GitHub" } }
    pub fn enabled(self, flags: ApplicationIntegrations) -> bool {
        match self { Self::Blender => flags.blender, Self::Hyperframes => flags.hyperframes, Self::Github => flags.github }
    }
    fn read_tools(self) -> &'static [&'static str] {
        match self { Self::Blender => &BLENDER_READ_TOOLS, Self::Hyperframes => &HYPERFRAMES_READ_TOOLS, Self::Github => &GITHUB_READ_TOOLS }
    }
    fn action_tools(self) -> &'static [&'static str] {
        match self { Self::Blender => &BLENDER_ACTION_TOOLS, Self::Hyperframes => &HYPERFRAMES_ACTION_TOOLS, Self::Github => &GITHUB_ACTION_TOOLS }
    }
}

/// Las herramientas que solo miran y las que cambian algo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppTools { pub read: Vec<&'static str>, pub action: Vec<&'static str> }

/// Las que ofrece un servidor con estas aplicaciones.
pub fn app_tools_for(apps: &[AppId]) -> AppTools {
    let listed = |tools: fn(AppId) -> &'static [&'static str]| AppId::ALL.into_iter().filter(|app| apps.contains(app)).flat_map(|app| tools(app).iter().copied()).collect();
    AppTools { read: listed(AppId::read_tools), action: listed(AppId::action_tools) }
}

/// Todas las de solo lectura: lo que queda al planificar.
pub fn apps_read_tools() -> Vec<&'static str> { app_tools_for(&AppId::ALL).read }
/// Las que cambian algo (abrir, ejecutar, renderizar, crear, fusionar, comentar).
pub fn apps_action_tools() -> Vec<&'static str> { app_tools_for(&AppId::ALL).action }

/// Qué aplicaciones debe recibir esta sesión: las activadas que no se detectaron como ausentes. Sin detección
/// se dan por presentes: las herramientas explican cómo instalarlas si faltan.
pub fn apps_wanted(integrations: Option<ApplicationIntegrations>, available: Option<ApplicationIntegrations>) -> Vec<AppId> {
    let (enabled, installed) = (integrations.unwrap_or_default(), available.unwrap_or_default());
    AppId::ALL.into_iter().filter(|app| app.enabled(enabled) && app.enabled(installed)).collect()
}

/// Las aplicaciones con las que arrancó un servidor, leídas de sus argumentos (`--apps blender,hyperframes`).
pub fn apps_from_args(args: &Value) -> Vec<AppId> {
    let args = crate::json::list(args);
    let list = args.iter().position(|arg| arg == "--apps").and_then(|at| args.get(at + 1)?.as_str()).unwrap_or("");
    AppId::ALL.into_iter().filter(|app| list.split(',').any(|name| name == app.id())).collect()
}

/// El servidor para esta sesión, o el aviso de por qué no se puede usar (Trex CLI antiguo, carpeta no válida):
/// el chat sigue sin él en vez de fallar al arrancar.
pub async fn apps_server(backend: &dyn Backend, mode: BrowserMode, cwd: &str, apps: &[AppId]) -> Result<BrowserConfig, String> {
    trex_apps_mcp_config(backend, mode, cwd, apps).await.map_err(|reason| {
        let names: Vec<&str> = apps.iter().map(|app| app.label()).collect();
        format!("Las aplicaciones ({}) no se activaron en este chat: {reason}", names.join(", "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::fake::FakeBackend;
    use serde_json::json;

    const ON: ApplicationIntegrations = ApplicationIntegrations { github: true, blender: true, hyperframes: true };

    #[test]
    fn a_server_only_offers_the_tools_of_its_applications() {
        let tools = app_tools_for(&[AppId::Github, AppId::Blender]);
        assert_eq!(tools.read, [&BLENDER_READ_TOOLS[..], &GITHUB_READ_TOOLS[..]].concat());
        assert_eq!(tools.action, [&BLENDER_ACTION_TOOLS[..], &GITHUB_ACTION_TOOLS[..]].concat());
        assert_eq!(app_tools_for(&[]), AppTools::default());
        let (read, action) = (apps_read_tools(), apps_action_tools());
        assert_eq!((read.len(), action.len()), (14, 10));
        assert!(!read.iter().any(|tool| action.contains(tool)));
    }

    #[test]
    fn enabled_applications_are_offered_unless_they_are_known_to_be_missing() {
        assert_eq!(apps_wanted(None, None), AppId::ALL);
        assert_eq!(apps_wanted(Some(ApplicationIntegrations { blender: false, ..ON }), None), [AppId::Hyperframes, AppId::Github]);
        assert_eq!(apps_wanted(Some(ON), Some(ApplicationIntegrations { github: false, ..ON })), [AppId::Blender, AppId::Hyperframes]);
    }

    #[test]
    fn the_applications_of_a_server_are_read_from_its_arguments() {
        assert_eq!(apps_from_args(&json!(["apps-mcp", "--mode", "qa", "--apps", "github,blender"])), [AppId::Blender, AppId::Github]);
        for args in [json!(["--apps"]), json!(["--apps", 3]), json!(["blender"]), json!("--apps blender"), Value::Null] { assert!(apps_from_args(&args).is_empty(), "{args}"); }
    }

    #[tokio::test]
    async fn a_server_that_cannot_start_leaves_a_warning_instead_of_stopping_the_chat() {
        let backend = FakeBackend::new(|_, args| if args["cwd"] == "/ok" { Ok(json!({ "command": "trex", "args": ["apps-mcp"] })) } else { Err("carpeta no válida".into()) });
        assert_eq!(apps_server(&*backend, BrowserMode::Qa, "/ok", &[AppId::Blender]).await.unwrap().args, ["apps-mcp"]);
        let warning = apps_server(&*backend, BrowserMode::Qa, "/no", &AppId::ALL).await.unwrap_err();
        assert_eq!(warning, "Las aplicaciones (Blender, HyperFrames, GitHub) no se activaron en este chat: carpeta no válida");
    }
}
