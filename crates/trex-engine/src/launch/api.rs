//! Los comandos de Trex que usa el motor, con sus tipos. De `src/api.ts`.
//!
//! `formatError` no hace falta: [`Failure`] ya se escribe como el texto que enseñaba la ventana.
use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::apps::AppId;
use super::browser::{BrowserConfig, BrowserMode};
use crate::backend::{Backend, Failure};
use crate::json::Json;
use crate::session::TeamBinding;

/// Llama a un comando y lee su respuesta.
pub async fn call<T: DeserializeOwned>(backend: &dyn Backend, command: &str, args: Value) -> Result<T, Failure> {
    let answer = backend.call(command, args).await?;
    serde_json::from_value(answer).map_err(|error| Failure::from(format!("{command} respondió algo que no se entiende: {error}")))
}

/// Lanza un comando del que no se espera nada, ni siquiera saber si falló. Con el servidor ya cerrándose no
/// queda quien lo ejecute y no hace nada.
pub fn send(backend: &dyn Backend, command: &str, args: Value) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let task = backend.call(command, args);
    runtime.spawn(async move { let _ = task.await; });
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IntegrationDependencies { pub blender: bool, pub hyperframes: bool, pub hyperframes_local: bool, pub github_cli: bool, pub node: bool, pub ffmpeg: bool }

pub async fn integration_dependencies(backend: &dyn Backend, cwd: Option<&str>) -> Result<IntegrationDependencies, Failure> {
    call(backend, "integration_dependencies", json!({ "cwd": cwd })).await
}

/// El mensaje del historial de Claude hasta el que hay que volver para editar `message_id`.
pub async fn claude_rewind_point(backend: &dyn Backend, config_dir: &str, id: &str, message_id: &str) -> Result<Option<String>, Failure> {
    call(backend, "claude_rewind_point", json!({ "configDir": config_dir, "id": id, "messageId": message_id })).await
}

/// Ventana de contexto de cada modelo de Codex (de su caché local); vacío si no se sabe.
pub async fn codex_context_windows(backend: &dyn Backend, config_dir: &str) -> Result<BTreeMap<String, u64>, Failure> {
    call(backend, "codex_context_windows", json!({ "configDir": config_dir })).await
}

/// La sesión y el proyecto que reciben las herramientas de coordinación (trex_peers, trex_claim…).
/// `requests` es un chat normal, que también recibe las de otros proyectos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuePeer { pub session: String, pub project: String, pub requests: bool }

/// El servidor `trex_inbox` de una cola, como configuración de Codex. `peers_only` deja solo la coordinación,
/// para quien ya tiene su propia bandeja y su lista de tareas.
pub async fn message_queue_mcp_config(backend: &dyn Backend, queue_id: &str, tasks_only: bool, peer: Option<&QueuePeer>, peers_only: bool) -> Result<Json, Failure> {
    call(backend, "message_queue_mcp_config", json!({ "queueId": queue_id, "tasksOnly": tasks_only, "peer": peer, "peersOnly": peers_only })).await
}

pub async fn trex_desktop_mcp_config(backend: &dyn Backend, mode: BrowserMode, fast: bool, assist: bool) -> Result<BrowserConfig, Failure> {
    call(backend, "trex_desktop_mcp_config", json!({ "mode": mode, "fast": fast, "assist": assist })).await
}

pub async fn trex_apps_mcp_config(backend: &dyn Backend, mode: BrowserMode, cwd: &str, apps: &[AppId]) -> Result<BrowserConfig, Failure> {
    call(backend, "trex_apps_mcp_config", json!({ "mode": mode, "cwd": cwd, "apps": apps })).await
}

pub async fn trex_a11y_mcp_config(backend: &dyn Backend, mode: BrowserMode, session_id: Option<&str>) -> Result<BrowserConfig, Failure> {
    call(backend, "trex_a11y_mcp_config", json!({ "mode": mode, "sessionId": session_id })).await
}

/// Lo que importa de «Tu navegador» para abrir un chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BrowserBridgeStatus { pub enabled: bool, pub lab_enabled: bool, pub running: bool }

pub async fn browser_bridge_status(backend: &dyn Backend) -> Result<BrowserBridgeStatus, Failure> { call(backend, "browser_bridge_status", json!({})).await }

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserBridgeSession { pub url: String, pub token: String, pub mode: String, pub connected: bool }

/// Acceso de un chat al navegador de la persona; nada si la función está apagada. `label` da nombre a su
/// grupo de pestañas y `cwd` es la única carpeta desde la que puede subir archivos a una página.
pub async fn browser_bridge_mcp_session(backend: &dyn Backend, session: &str, mode: &str, label: Option<&str>, cwd: Option<&str>) -> Result<Option<BrowserBridgeSession>, Failure> {
    call(backend, "browser_bridge_mcp_session", json!({ "session": session, "mode": mode, "label": label, "cwd": cwd })).await
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserBridgeStdio { pub command: String, pub args: Vec<String>, pub token: String, pub mode: String }

/// Lo mismo para los asistentes que solo hablan MCP por stdio.
pub async fn browser_bridge_mcp_stdio(backend: &dyn Backend, session: &str, mode: &str, label: Option<&str>, cwd: Option<&str>) -> Result<Option<BrowserBridgeStdio>, Failure> {
    call(backend, "browser_bridge_mcp_stdio", json!({ "session": session, "mode": mode, "label": label, "cwd": cwd })).await
}

/// El servidor de herramientas de un equipo. `call_args` arranca el mismo servidor para una sola llamada.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamMcpConfig { pub command: String, pub args: Vec<String>, pub call_args: Vec<String> }

pub async fn agent_team_mcp_config(backend: &dyn Backend, binding: &TeamBinding) -> Result<TeamMcpConfig, Failure> {
    call(backend, "agent_team_mcp_config", json!(binding)).await
}

#[cfg(test)]
mod tests {
    use super::super::fake::{settle, FakeBackend};
    use super::*;

    #[tokio::test]
    async fn commands_keep_their_names_and_arguments() {
        let backend = FakeBackend::new(|command, _| Ok(match command {
            "claude_rewind_point" => json!("m-0"),
            "codex_context_windows" => json!({ "gpt-6.1": 272000 }),
            "message_queue_mcp_config" => json!({ "mcp_servers.trex_inbox.command": "trex" }),
            "browser_bridge_mcp_session" => Value::Null,
            "agent_team_mcp_config" => json!({ "command": "trex", "args": ["a"], "callArgs": ["b"] }),
            _ => json!({ "command": "trex", "args": [] }),
        }));
        assert_eq!(claude_rewind_point(&*backend, "/c", "id", "m-1").await.unwrap().as_deref(), Some("m-0"));
        assert_eq!(codex_context_windows(&*backend, "/c").await.unwrap()["gpt-6.1"], 272000);
        let peer = QueuePeer { session: "t-1".into(), project: "/p".into(), requests: true };
        message_queue_mcp_config(&*backend, "t-1", false, Some(&peer), false).await.unwrap();
        message_queue_mcp_config(&*backend, "t-1", true, Some(&QueuePeer { requests: false, ..peer }), false).await.unwrap();
        trex_desktop_mcp_config(&*backend, BrowserMode::Qa, true, false).await.unwrap();
        trex_apps_mcp_config(&*backend, BrowserMode::Observe, "/p", &[AppId::Blender, AppId::Github]).await.unwrap();
        trex_a11y_mcp_config(&*backend, BrowserMode::Full, Some("t-1")).await.unwrap();
        assert_eq!(browser_bridge_mcp_session(&*backend, "t-1", "full", None, Some("/p")).await.unwrap(), None);
        let team = agent_team_mcp_config(&*backend, &TeamBinding { id: "team-1".into(), epoch: "e".into() }).await.unwrap();
        assert_eq!(team, TeamMcpConfig { command: "trex".into(), args: vec!["a".into()], call_args: vec!["b".into()] });
        assert_eq!(backend.calls(), [
            ("claude_rewind_point", json!({ "configDir": "/c", "id": "id", "messageId": "m-1" })),
            ("codex_context_windows", json!({ "configDir": "/c" })),
            ("message_queue_mcp_config", json!({ "queueId": "t-1", "tasksOnly": false, "peer": { "session": "t-1", "project": "/p", "requests": true }, "peersOnly": false })),
            ("message_queue_mcp_config", json!({ "queueId": "t-1", "tasksOnly": true, "peer": { "session": "t-1", "project": "/p", "requests": false }, "peersOnly": false })),
            ("trex_desktop_mcp_config", json!({ "mode": "qa", "fast": true, "assist": false })),
            ("trex_apps_mcp_config", json!({ "mode": "observe", "cwd": "/p", "apps": ["blender", "github"] })),
            ("trex_a11y_mcp_config", json!({ "mode": "full", "sessionId": "t-1" })),
            ("browser_bridge_mcp_session", json!({ "session": "t-1", "mode": "full", "label": null, "cwd": "/p" })),
            ("agent_team_mcp_config", json!({ "id": "team-1", "epoch": "e" })),
        ].map(|(command, args)| (command.to_string(), args)));
    }

    #[tokio::test]
    async fn an_answer_that_is_not_understood_is_a_failure() {
        let backend = FakeBackend::new(|_, _| Ok(json!("texto")));
        let failure = trex_desktop_mcp_config(&*backend, BrowserMode::Qa, false, false).await.unwrap_err().to_string();
        assert!(failure.starts_with("trex_desktop_mcp_config respondió algo que no se entiende"), "{failure}");
        send(&*backend, "browser_bridge_set_mode", json!({}));
        settle().await;
        assert_eq!(backend.count("browser_bridge_set_mode"), 1);
    }
}
