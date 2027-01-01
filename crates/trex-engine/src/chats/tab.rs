//! Los datos de un chat abierto que se guardan para volver a abrirlo. De la parte de pestañas de `src/App.tsx`.
use serde_json::{Map, Value};

use crate::chat::describe::AgentActivity;
use crate::chat::normalize_model_choice;
use crate::config::{LauncherProfile, PersistedTab, SessionLaunch, Settings, TabKind, Ui};
use crate::launch::images::images_offered;
use crate::launch::profiles::{launch_for_profile, restore_launch, valid_conversation};
use crate::session::{Provider, SessionOptions};

/// El espacio de los chats que no pertenecen a un proyecto. Debe ser el mismo que `general::ID`.
pub const GENERAL_ID: &str = "trex-general";
pub const GENERAL_NAME: &str = "General";

pub fn is_general(project: &str) -> bool { project == GENERAL_ID }

/// Dónde guarda una pestaña su sala o su equipo.
const GROUPS: [&str; 2] = ["agentTeam", "agentRoom"];

/// Marca de un chat guardado mientras trabajaba.
const WORKING: &str = "working";

/// La sala o el equipo que guarda una pestaña, con su campo.
pub(super) fn group(rest: &Map<String, Value>) -> Option<(&'static str, &Value)> {
    GROUPS.into_iter().find_map(|field| rest.get(field).filter(|saved| saved.is_object()).map(|saved| (field, saved)))
}

/// El id de una pestaña guardada, si es de los que crea Trex.
fn known_id(saved: &PersistedTab) -> Option<String> {
    saved.id.clone().filter(|id| id.len() <= 128 && id.strip_prefix("t-").is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')))
}

fn known_workspace(saved: &PersistedTab) -> Option<String> { saved.workspace.clone().filter(|path| std::path::Path::new(path).is_absolute() && !path.contains('\0')) }

/// Una terminal limpia, con el shell de los ajustes.
pub(super) fn terminal(id: String, project: &str, title: String, settings: &Settings) -> PersistedTab {
    PersistedTab { id: Some(id), project_id: project.into(), kind: TabKind::Shell, subtitle: title, launch: Some(launch_for_profile(settings, None)), conversation_id: None,
        chat_mode: None, chat_model: None, chat_effort: None, workspace: None, rest: Map::new() }
}

/// Una terminal de la sesión anterior; `None` si era un chat. Vuelve en su sitio y con su nombre, con un shell nuevo.
pub(super) fn restored_terminal(saved: &PersistedTab, settings: &Settings, id: impl FnOnce() -> String) -> Option<PersistedTab> {
    if saved.kind != TabKind::Shell { return None; }
    let title = Some(saved.subtitle.trim()).filter(|title| !title.is_empty()).unwrap_or("shell").to_string();
    Some(PersistedTab { launch: Some(SessionLaunch { command: None, args: None, ..restore_launch(saved, settings) }), workspace: known_workspace(saved), rest: saved.rest.clone(),
        ..terminal(known_id(saved).unwrap_or_else(id), &saved.project_id, title, settings) })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: String,
    pub project_id: String,
    pub provider: Provider,
    /// Su nombre: el del perfil hasta el primer mensaje, y entonces el de la conversación.
    pub title: String,
    pub launch: SessionLaunch,
    pub conversation_id: Option<String>,
    pub mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Velocidad elegida al abrirlo; no se guarda.
    pub fast: Option<bool>,
    /// Carpeta del worktree de un encargo; si no, trabaja en la del proyecto.
    pub workspace: Option<String>,
    pub exited: bool,
    pub exit_code: Option<i32>,
    pub activity: AgentActivity,
    /// Estaba trabajando cuando el servidor se cerró: al volver a abrirlo se dice en su hilo.
    pub cut_short: bool,
    pub created_at: u64,
    /// Lo demás que guarda la ventana: su sala o su equipo ([`Tab::group`]) y lo que el motor no usa (traspasos, flujos).
    pub rest: Map<String, Value>,
}

impl Tab {
    pub fn new(id: String, project_id: &str, profile: &LauncherProfile, settings: &Settings, title: String, now: u64) -> Self {
        Self {
            id,
            project_id: project_id.into(),
            provider: profile.provider,
            title,
            launch: launch_for_profile(settings, Some(profile)),
            conversation_id: None,
            mode: None,
            model: None,
            effort: None,
            fast: None,
            workspace: None,
            exited: false,
            exit_code: None,
            activity: AgentActivity::Idle,
            cut_short: false,
            created_at: now,
            rest: Map::new(),
        }
    }

    /// Un chat de la sesión anterior; `None` si era una terminal o no se puede volver a abrir.
    pub fn restored(saved: &PersistedTab, settings: &Settings, id: impl FnOnce() -> String, now: u64) -> Option<Self> {
        let provider = saved.kind.provider()?;
        let launch = restore_launch(saved, settings);
        launch.command.as_ref()?;
        let mut rest = saved.rest.clone();
        let cut_short = rest.shift_remove(WORKING) == Some(Value::Bool(true));
        Some(Self {
            id: known_id(saved).unwrap_or_else(id),
            project_id: saved.project_id.clone(),
            provider,
            title: if saved.subtitle.trim().is_empty() { provider.name().into() } else { saved.subtitle.trim().into() },
            launch,
            workspace: known_workspace(saved),
            conversation_id: saved.conversation_id.clone().filter(|id| valid_conversation(provider, id)),
            mode: saved.chat_mode.clone(),
            model: normalize_model_choice(saved.chat_model.as_deref()),
            effort: saved.chat_effort.clone(),
            fast: None,
            exited: false,
            exit_code: None,
            activity: AgentActivity::Idle,
            cut_short,
            created_at: now,
            rest,
        })
    }

    pub fn persisted(&self) -> PersistedTab {
        let mut rest = self.rest.clone();
        if self.cut_short || self.activity != AgentActivity::Idle { rest.insert(WORKING.into(), Value::Bool(true)); }
        PersistedTab {
            id: Some(self.id.clone()),
            project_id: self.project_id.clone(),
            kind: TabKind::from(self.provider),
            subtitle: self.title.clone(),
            launch: Some(self.launch.clone()),
            conversation_id: self.conversation_id.clone(),
            chat_mode: self.mode.clone(),
            chat_model: self.model.clone(),
            chat_effort: self.effort.clone(),
            workspace: self.workspace.clone(),
            rest,
        }
    }

    /// Como lo guarda la ventana, que no apunta si estaba trabajando.
    pub fn for_window(&self) -> PersistedTab {
        let mut saved = self.persisted();
        saved.rest.shift_remove(WORKING);
        saved
    }

    /// Perfil, o el nombre del asistente si nació sin uno.
    pub fn agent(&self) -> &str {
        self.launch.profile_name.as_deref().filter(|name| !name.is_empty()).unwrap_or(match self.provider {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
            Provider::Trex => "Trex CLI",
            Provider::Antigravity => "Antigravity",
        })
    }

    /// Cómo se ve este chat desde fuera (otras sesiones, el navegador): cuenta y título.
    pub fn label(&self) -> String {
        if self.title.is_empty() { self.agent().into() } else { format!("{} · {}", self.agent(), self.title) }
    }

    /// El primer mensaje da nombre al chat si nadie se lo puso. `true` si cambió.
    pub fn name_automatically(&mut self, title: &str) -> bool {
        let name = self.launch.profile_name.as_deref().unwrap_or_default();
        let numbered = |rest: &str| rest.strip_prefix(' ').is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
        let automatic = !name.is_empty() && self.title.strip_prefix(name).is_some_and(|rest| rest.is_empty() || numbered(rest));
        if title.is_empty() || !automatic || self.title == title { return false; }
        self.title = title.into();
        true
    }

    /// La sala o el equipo que es este chat, con el campo donde se guarda.
    pub fn group(&self) -> Option<(&'static str, &Value)> { group(&self.rest) }

    /// Es el chat que planifica un flujo de trabajo: solo puede leer mientras exista.
    pub fn plans(&self) -> bool { self.rest.get("workflow").is_some_and(|workflow| workflow["role"] == "planner") }

    /// Una sala o un equipo que se recupera tras un reinicio no sigue solo: la persona lo revisa y lo reanuda.
    pub fn pause_group(&mut self) {
        let Some((field, saved)) = self.group() else { return };
        let paused = match field {
            "agentRoom" => crate::room::restore_agent_room(saved),
            "agentTeam" => crate::team::restore_agent_team(saved),
            _ => None,
        };
        // Lo que no se entiende se queda como estaba: se dirá al abrirlo.
        if let Some(paused) = paused { self.rest.insert(field.into(), paused); }
    }

    /// Con qué se abre su sesión.
    pub fn options(&self, project_path: &str, settings: &Settings, ui: &Ui) -> SessionOptions {
        let mut options = SessionOptions {
            session_id: self.id.clone(),
            cwd: self.workspace.clone().unwrap_or_else(|| project_path.into()),
            general: is_general(&self.project_id),
            command: self.launch.command.clone(),
            args: self.launch.args.clone(),
            shell: self.launch.shell.clone(),
            env: self.launch.env.clone(),
            conversation_id: self.conversation_id.clone(),
            mode: self.mode.clone().or_else(|| ui.chat_mode(self.provider).map(Into::into)),
            model: self.model.clone(),
            effort: self.effort.clone(),
            fast: self.fast,
            planning_only: self.plans(),
            ..SessionOptions::default()
        };
        self.share(settings, &mut options);
        options
    }

    /// Lo que se mira para dejarle crear imágenes.
    pub fn image_scope(&self, cwd: &str) -> SessionOptions {
        SessionOptions { cwd: cwd.into(), env: self.launch.env.clone(), planning_only: self.plans(), ..SessionOptions::default() }
    }

    /// Lo que sale de los ajustes y del nombre, que puede cambiar con el chat abierto.
    pub fn share(&self, settings: &Settings, options: &mut SessionOptions) {
        options.chat_label = Some(self.label());
        options.worktree_root = Some(settings.worktree_root.clone());
        options.desktop_enabled = settings.desktop_enabled;
        options.desktop_fast = settings.desktop_fast;
        options.desktop_assist = settings.desktop_assist;
        options.a11y_enabled = settings.a11y_enabled;
        options.integrations = Some(settings.integrations);
        options.auto_compact = Some(settings.auto_compact);
        // Los agentes de un grupo no reciben encargos de otros proyectos ni hacen imágenes.
        options.project_requests = self.group().is_none();
        options.images = options.project_requests && images_offered(settings, self.provider, options);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn profile() -> LauncherProfile {
        serde_json::from_value(json!({ "id": "claude-default", "name": "Claude Code", "provider": "claude", "command": "claude" })).unwrap()
    }

    fn tab(title: &str) -> Tab { Tab::new("t-1".into(), "p1", &profile(), &Settings::default(), title.into(), 1) }

    #[test]
    fn the_first_message_names_a_chat_nobody_named() {
        for automatic in ["Claude Code", "Claude Code 2", "Claude Code 13"] {
            let mut tab = tab(automatic);
            assert!(tab.name_automatically("Arreglar el menú"), "{automatic}");
            assert_eq!(tab.title, "Arreglar el menú");
            assert!(!tab.name_automatically("Otra cosa"));
        }
        for chosen in ["Mi chat", "Claude Code de prueba", "Claude Code2"] {
            assert!(!tab(chosen).name_automatically("Arreglar el menú"), "{chosen}");
        }
        assert!(!tab("Claude Code").name_automatically(""));
    }

    #[test]
    fn a_chat_comes_back_as_it_was_left() {
        let mut original = tab("Revisar la copia");
        original.conversation_id = Some("11111111-2222-4333-8444-555555555555".into());
        original.mode = Some("acceptEdits".into());
        original.model = Some("opus".into());
        original.rest.insert("handoff".into(), Value::Null);
        let saved = original.persisted();
        let restored = Tab::restored(&saved, &Settings::default(), || unreachable!("conserva su id"), 1).unwrap();
        assert_eq!(restored, original);
    }

    #[test]
    fn a_chat_that_was_working_remembers_it_until_someone_is_told() {
        let mut original = tab("Compilar");
        original.activity = AgentActivity::Working;
        let mut restored = Tab::restored(&original.persisted(), &Settings::default(), || unreachable!(), 1).unwrap();
        assert!(restored.cut_short && restored.rest.is_empty());
        assert_eq!(restored.persisted().rest["working"], json!(true), "un segundo reinicio no lo borra");
        restored.cut_short = false;
        assert!(restored.persisted().rest.is_empty());
    }

    #[test]
    fn what_cannot_be_trusted_from_disk_is_replaced() {
        let mut saved = tab("x").persisted();
        saved.id = Some("../fuera".into());
        saved.conversation_id = Some("no es un id".into());
        saved.workspace = Some("relativa/carpeta".into());
        let restored = Tab::restored(&saved, &Settings::default(), || "t-nuevo".into(), 1).unwrap();
        assert_eq!((restored.id.as_str(), restored.conversation_id, restored.workspace), ("t-nuevo", None, None));
        saved.kind = TabKind::Shell;
        assert_eq!(Tab::restored(&saved, &Settings::default(), || "t-nuevo".into(), 1), None);
    }

    #[test]
    fn a_planner_never_comes_back_with_more_permissions() {
        let mut planner = tab("Plan");
        planner.mode = Some("bypassPermissions".into());
        planner.rest.insert("workflow".into(), json!({ "role": "planner", "status": "planning" }));
        let restored = Tab::restored(&planner.persisted(), &Settings::default(), || unreachable!(), 1).unwrap();
        assert!(restored.options("/srv/web", &Settings::default(), &Ui::default()).planning_only);
        planner.rest.insert("workflow".into(), json!({ "role": "executor" }));
        assert!(!planner.options("/srv/web", &Settings::default(), &Ui::default()).planning_only);
    }

    #[test]
    fn a_new_chat_inherits_the_last_mode_of_its_assistant() {
        let ui: Ui = serde_json::from_value(json!({ "chatModes": { "claude": "acceptEdits" } })).unwrap();
        let mut tab = tab("Claude Code");
        let options = tab.options("/srv/web", &Settings::default(), &ui);
        assert_eq!(options.mode.as_deref(), Some("acceptEdits"));
        assert_eq!(options.cwd, "/srv/web");
        assert_eq!(options.chat_label.as_deref(), Some("Claude Code · Claude Code"));
        tab.mode = Some("plan".into());
        tab.workspace = Some("/srv/copias/web".into());
        let options = tab.options("/srv/web", &Settings::default(), &ui);
        assert_eq!((options.mode.as_deref(), options.cwd.as_str()), (Some("plan"), "/srv/copias/web"));
    }
}
