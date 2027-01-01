//! La configuración que comparten el motor y la ventana (`config.json`): proyectos, perfiles, ajustes
//! y los chats que estaban abiertos. De `src/types.ts`.
//!
//! Aquí solo tienen nombre los campos que usa el motor. Los demás (letra, colores, atajos, paneles…)
//! son de la ventana: viajan en `rest` y se guardan tal como llegaron.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::session::{ApplicationIntegrations, AutoCompactSettings, Provider};

/// Cómo se lanza un asistente dentro de una terminal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchMode {
    #[default]
    Arg,
    Inject,
}

/// Lo que hay en una pestaña: un asistente o una terminal limpia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabKind { Claude, Codex, Trex, Antigravity, Shell }

impl TabKind {
    pub fn provider(self) -> Option<Provider> {
        match self {
            Self::Claude => Some(Provider::Claude),
            Self::Codex => Some(Provider::Codex),
            Self::Trex => Some(Provider::Trex),
            Self::Antigravity => Some(Provider::Antigravity),
            Self::Shell => None,
        }
    }
}

impl From<Provider> for TabKind {
    fn from(provider: Provider) -> Self {
        match provider {
            Provider::Claude => Self::Claude,
            Provider::Codex => Self::Codex,
            Provider::Trex => Self::Trex,
            Provider::Antigravity => Self::Antigravity,
        }
    }
}

/// Una cuenta o una forma de lanzar un asistente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherProfile {
    pub id: String,
    pub name: String,
    pub provider: Provider,
    pub command: String,
    #[serde(default)]
    pub args: String,
    /// Vacío: el shell de los ajustes.
    #[serde(default)]
    pub shell: String,
    #[serde(default, deserialize_with = "launch_mode")]
    pub launch_mode: LaunchMode,
    /// `CLAUDE_CONFIG_DIR`, `CODEX_HOME`… según el asistente; vacío: la de siempre.
    #[serde(default)]
    pub config_dir: String,
}

/// Copia de los ajustes con los que nació una sesión: no cambia al editar un perfil.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionLaunch {
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub command: Option<String>,
    pub args: Option<String>,
    pub shell: String,
    #[serde(deserialize_with = "launch_mode")]
    pub launch_mode: LaunchMode,
    pub env: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub color: Option<String>,
    pub favorite: bool,
    pub created_at: u64,
    pub last_opened_at: Option<u64>,
    pub default_command: Option<String>,
    pub default_args: Option<String>,
}

/// Los ajustes que usa el motor o que dependen del equipo donde corre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub worktree_root: String,
    pub integrations: ApplicationIntegrations,
    pub auto_compact: AutoCompactSettings,
    pub auto_deliver_messages: bool,
    /// Se lee con `launch::images::image_preferences`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_generation: Option<Value>,
    pub desktop_enabled: bool,
    pub desktop_fast: bool,
    pub desktop_assist: bool,
    pub a11y_enabled: bool,
    pub profiles: Vec<LauncherProfile>,
    pub default_profile_id: String,
    pub shell: String,
    pub claude_command: String,
    pub claude_args: String,
    pub auto_run_claude: bool,
    #[serde(deserialize_with = "launch_mode")]
    pub launch_mode: LaunchMode,
    /// Lo que es de la ventana.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            worktree_root: String::new(),
            integrations: ApplicationIntegrations::default(),
            auto_compact: AutoCompactSettings::default(),
            auto_deliver_messages: true,
            image_generation: None,
            desktop_enabled: false,
            desktop_fast: false,
            desktop_assist: false,
            a11y_enabled: false,
            profiles: Vec::new(),
            default_profile_id: "claude-default".into(),
            shell: "default".into(),
            claude_command: "claude".into(),
            claude_args: String::new(),
            auto_run_claude: true,
            launch_mode: LaunchMode::Arg,
            rest: Map::new(),
        }
    }
}

/// Un chat o una terminal tal como se guarda para volver a abrirlo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedTab {
    #[serde(default)]
    pub id: Option<String>,
    pub project_id: String,
    pub kind: TabKind,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub launch: Option<SessionLaunch>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Modo de permisos elegido en el chat.
    #[serde(default)]
    pub chat_mode: Option<String>,
    #[serde(default)]
    pub chat_model: Option<String>,
    #[serde(default)]
    pub chat_effort: Option<String>,
    /// Carpeta del worktree de un encargo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Traspasos, flujos, salas y equipos: los lleva quien los conoce.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// Estado propio de la interfaz. El motor solo usa los chats abiertos y el último modo de cada asistente.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Ui {
    #[serde(deserialize_with = "valid_entries")]
    pub last_tabs: Vec<PersistedTab>,
    /// Último modo de permisos elegido en un chat de cada asistente: lo heredan los chats nuevos.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub chat_modes: Map<String, Value>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Ui {
    pub fn chat_mode(&self, provider: Provider) -> Option<&str> {
        self.chat_modes.get(provider.name()).and_then(Value::as_str)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: u64,
    #[serde(deserialize_with = "valid_entries")]
    pub projects: Vec<Project>,
    pub settings: Settings,
    pub ui: Ui,
}

/// Una conversación guardada por un asistente.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub provider: Provider,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub updated_at: f64,
}

/// Cualquier valor que no sea «inject» es el modo normal, también uno vacío de una versión anterior.
fn launch_mode<'de, D: Deserializer<'de>>(input: D) -> Result<LaunchMode, D::Error> {
    Ok(match Value::deserialize(input)? {
        Value::String(mode) if mode == "inject" => LaunchMode::Inject,
        _ => LaunchMode::Arg,
    })
}

/// Una lista en la que un elemento estropeado se descarta sin perder los demás.
fn valid_entries<'de, D, T>(input: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let Value::Array(entries) = Value::deserialize(input)? else { return Ok(Vec::new()) };
    Ok(entries.into_iter().filter_map(|entry| serde_json::from_value(entry).ok()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stored() -> Value {
        json!({
            "version": 1,
            "projects": [{ "id": "p1", "name": "Web", "path": "/srv/web", "color": null, "favorite": true, "createdAt": 5,
                "lastOpenedAt": 9, "defaultCommand": null, "defaultArgs": null }],
            "settings": {
                "worktreeRoot": "", "integrations": { "github": true, "blender": false, "hyperframes": true },
                "autoCompact": { "claude": { "enabled": true, "tokens": 120000 }, "codex": { "enabled": false, "tokens": 0 }, "trex": { "enabled": false, "tokens": 0 } },
                "autoDeliverMessages": true, "desktopEnabled": false, "desktopFast": false, "desktopAssist": false, "a11yEnabled": false,
                "profiles": [{ "id": "claude-default", "name": "Claude Code", "provider": "claude", "command": "claude", "args": "", "shell": "",
                    "launchMode": "arg", "configDir": "" }],
                "defaultProfileId": "claude-default", "shell": "default", "claudeCommand": "claude", "claudeArgs": "", "autoRunClaude": true,
                "launchMode": "arg", "fontSize": 14, "theme": "#e8834a", "shortcuts": { "toggleSplit": "Ctrl+D" },
            },
            "ui": {
                "lastTabs": [{ "id": "t-1", "projectId": "p1", "kind": "claude", "subtitle": "Arreglar el menú",
                    "launch": { "profileId": "claude-default", "profileName": "Claude Code", "command": "claude", "args": null, "shell": "default",
                        "launchMode": "arg", "env": { "CLAUDE_CONFIG_DIR": "/home/pi/.claude2" } },
                    "conversationId": "11111111-2222-4333-8444-555555555555", "chatMode": "acceptEdits", "chatModel": "opus", "chatEffort": null,
                    "handoff": null, "workflow": null }],
                "chatModes": { "claude": "acceptEdits" }, "sidebarWidth": 260, "designRev": 3,
            },
        })
    }

    #[test]
    fn what_belongs_to_the_window_survives_a_round_trip() {
        let config: Config = serde_json::from_value(stored()).unwrap();
        assert_eq!(config.projects[0].name, "Web");
        assert!(config.settings.auto_compact.claude.enabled);
        assert_eq!(config.settings.rest["fontSize"], json!(14));
        assert_eq!(config.ui.last_tabs[0].kind.provider(), Some(Provider::Claude));
        assert_eq!(config.ui.chat_mode(Provider::Claude), Some("acceptEdits"));
        assert_eq!(config.ui.chat_mode(Provider::Codex), None);
        assert_eq!(serde_json::to_value(&config).unwrap(), stored());
    }

    #[test]
    fn a_broken_entry_does_not_take_the_others_with_it() {
        let mut stored = stored();
        stored["ui"]["lastTabs"].as_array_mut().unwrap().insert(0, json!({ "kind": "otro" }));
        stored["projects"].as_array_mut().unwrap().push(json!("nada"));
        let config: Config = serde_json::from_value(stored).unwrap();
        assert_eq!(config.ui.last_tabs.len(), 1);
        assert_eq!(config.projects.len(), 1);
        let empty: Config = serde_json::from_value(json!({})).unwrap();
        assert!(empty.settings.auto_deliver_messages);
        assert_eq!(empty.settings.shell, "default");
    }

    #[test]
    fn an_unknown_launch_mode_is_the_normal_one() {
        let launch: SessionLaunch = serde_json::from_value(json!({ "shell": "bash", "launchMode": "" })).unwrap();
        assert_eq!(launch.launch_mode, LaunchMode::Arg);
        let launch: SessionLaunch = serde_json::from_value(json!({ "shell": "bash", "launchMode": "inject" })).unwrap();
        assert_eq!(launch.launch_mode, LaunchMode::Inject);
    }
}
