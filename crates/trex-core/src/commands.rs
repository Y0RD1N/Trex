//! La tabla de comandos: qué se le puede pedir al núcleo desde fuera.
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{
    accounts, agent, agent_team, antigravity, app_info, attachments, browser_bridge, chat_workspace, cli_updates,
    codex_models, config, conversations, coordination, files, general, git, git_history, git_panel, github_panel,
    handoff, images, integrations, memory, message_queue, project_folders, project_icon, project_requests, pty,
    queue_mcp, remote, shared_files, trex_cli, voice_brain, worktrees, Core,
};

/// Los errores también viajan como JSON: casi siempre son texto, a veces un objeto con el motivo.
pub type CommandFuture = Pin<Box<dyn Future<Output = Result<Value, Value>> + Send>>;

/// Argumentos de una llamada, por nombre.
pub struct Args(Map<String, Value>);

impl Args {
    pub fn new(value: Value) -> Result<Self, Value> {
        match value {
            Value::Object(map) => Ok(Self(map)),
            Value::Null => Ok(Self(Map::new())),
            _ => Err(Value::String("Los argumentos de una orden son un objeto.".into())),
        }
    }

    /// Saca un argumento. Uno que falta cuenta como `null`: vale para los opcionales.
    pub fn take<T: DeserializeOwned>(&mut self, command: &str, key: &str) -> Result<T, Value> {
        serde_json::from_value(self.0.remove(key).unwrap_or(Value::Null))
            .map_err(|error| Value::String(format!("Argumento «{key}» no válido en {command}: {error}")))
    }
}

/// Lo escribe `#[command]`: el tipo que acompaña a cada función.
pub trait Command {
    const NAME: &'static str;
    fn run(core: Core, args: Args) -> CommandFuture;
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub name: &'static str,
    pub run: fn(Core, Args) -> CommandFuture,
}

impl Entry {
    pub const fn of<C: Command>() -> Self { Self { name: C::NAME, run: C::run } }
}

pub fn reply<T: Serialize, E: Serialize>(result: Result<T, E>) -> Result<Value, Value> {
    match result {
        Ok(answer) => value(answer),
        Err(error) => Err(serde_json::to_value(error).unwrap_or_else(|error| Value::String(error.to_string()))),
    }
}

pub fn value<T: Serialize>(answer: T) -> Result<Value, Value> {
    serde_json::to_value(answer).map_err(|error| Value::String(error.to_string()))
}

/// `commands![git::git_branch, …]`: una entrada por función con `#[command]`.
#[macro_export]
macro_rules! commands {
    ($($command:ty),* $(,)?) => { &[$($crate::commands::Entry::of::<$command>()),*] };
}

/// Todo lo que atiende el núcleo. Un comando que no esté aquí no existe para nadie.
pub static TABLE: &[Entry] = crate::commands![
    app_info::detect_claude, app_info::detect_codex, app_info::app_info,
    config::load_config, config::restore_config_backup, config::save_config,
    general::general_folder,
    project_folders::list_project_folders,
    project_icon::project_icon,
    project_requests::project_requests_snapshot, project_requests::project_request_prepare_project, project_requests::project_request_claim,
    project_requests::project_request_finish, project_requests::project_requests_recover, project_requests::project_request_cancel,
    project_requests::project_requests_delivered, project_requests::project_request_reassign, project_requests::project_request_retry,
    project_requests::project_request_assign, project_requests::project_request_workspace, project_requests::project_request_begin,
    project_requests::project_request_sent, project_requests::project_request_tools,
    agent::agent_spawn, agent::agent_write, agent::agent_kill, agent::agent_terminal_output,
    agent_team::agent_team_open, agent_team::agent_team_poll, agent_team::agent_team_snapshot, agent_team::agent_team_claim,
    agent_team::agent_team_finish, agent_team::agent_team_pause, agent_team::agent_team_mcp_config,
    pty::pty_write, pty::pty_ack, pty::pty_resize, pty::pty_kill, pty::pty_list, pty::pty_kill_all,
    accounts::detect_account_dir,
    antigravity::antigravity_runtime, antigravity::antigravity_install, antigravity::antigravity_update_status,
    codex_models::codex_context_windows,
    cli_updates::claude_update_channel, cli_updates::cli_latest, cli_updates::update_cli,
    integrations::integration_dependencies, integrations::github_connection_status,
    trex_cli::trex_cli_installed, trex_cli::trex_cli_status, trex_cli::trex_desktop_mcp_config, trex_cli::trex_apps_mcp_config,
    trex_cli::blender_bridge, trex_cli::hyperframes_admin, trex_cli::trex_desktop_status, trex_cli::trex_a11y_status,
    trex_cli::trex_a11y_mcp_config, trex_cli::trex_a11y_windows, trex_cli::trex_a11y_save_scope, trex_cli::trex_cli_profiles,
    trex_cli::trex_cli_models, trex_cli::trex_cli_save_profile, trex_cli::trex_cli_remove_profile, trex_cli::trex_cli_conversations,
    conversations::list_conversations, conversations::read_conversation, conversations::claude_rewind_point,
    chat_workspace::chat_workspace_index, chat_workspace::chat_workspace_search, chat_workspace::chat_workspace_history,
    chat_workspace::chat_workspace_files,
    handoff::prepare_handoff, handoff::load_handoff,
    message_queue::message_queue_list, message_queue::message_queue_enqueue, message_queue::message_queue_update,
    message_queue::message_queue_claim_direct, message_queue::message_queue_ack_direct, message_queue::message_queue_restore_direct,
    message_queue::message_queue_remove, message_queue::message_queue_read, message_queue::message_queue_ack,
    queue_mcp::message_queue_mcp_config,
    coordination::coordination_sync, coordination::coordination_leave, coordination::coordination_record_edits,
    coordination::coordination_ack_notes, coordination::coordination_claim_reply, coordination::coordination_finish_reply,
    coordination::coordination_release, coordination::coordination_tools, coordination::coordination_call,
    memory::memory_session, memory::memory_enabled, memory::memory_sync, memory::memory_list, memory::memory_tools, memory::memory_call,
    memory::memory_overview, memory::memory_set_enabled, memory::memory_read, memory::memory_write, memory::memory_forget, memory::memory_approve,
    memory::memory_move, memory::memory_restore,
    memory::skills::skill_overview, memory::skills::skill_set_mode, memory::skills::skill_change,
    images::images_bind, images::images_jobs, images::images_check, images::images_library, images::images_import, images::images_create,
    images::images_decide, images::images_native,
    images::bridge::images_mcp,
    attachments::read_image_file, attachments::read_file_part, attachments::attach_file_part,
    shared_files::file_info, shared_files::save_file_copy, shared_files::save_file_data,
    files::list_project_files,
    git::git_branch, git::git_turn_state, git::git_turn_committed, git::git_branches, git::git_switch_branch, git::git_create_branch,
    git_history::git_project_history,
    git_panel::git_project_status, git_panel::git_project_diff, git_panel::git_project_action,
    github_panel::github_pull_request, github_panel::github_branch_pull_requests,
    worktrees::worktree_list, worktrees::worktree_cleanup, worktrees::worktree_directory_available,
    remote::remote_status, remote::remote_configure, remote::remote_pairing_start, remote::remote_pairing_cancel, remote::remote_revoke,
    remote::remote_bridge_state, remote::remote_publish, remote::remote_publish_detail, remote::remote_publish_theme,
    remote::remote_publish_catalog, remote::remote_command_result, remote::remote_notify,
    browser_bridge::browser_bridge_status, browser_bridge::browser_bridge_configure, browser_bridge::browser_bridge_pairing_start,
    browser_bridge::browser_bridge_pairing_cancel, browser_bridge::browser_bridge_revoke, browser_bridge::browser_bridge_mcp_session,
    browser_bridge::browser_lab, browser_bridge::browser_bridge_set_mode, browser_bridge::browser_bridge_mcp_stdio,
    browser_bridge::browser_bridge_end_session,
    voice_brain::voice_think, voice_brain::voice_recent_commits,
];

pub fn find(name: &str) -> Option<&'static Entry> {
    static INDEX: OnceLock<HashMap<&'static str, &'static Entry>> = OnceLock::new();
    INDEX.get_or_init(|| TABLE.iter().map(|entry| (entry.name, entry)).collect()).get(name).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command, Host};
    use serde_json::json;
    use std::path::PathBuf;

    struct Nowhere;
    impl Host for Nowhere {
        fn data_dir(&self) -> Result<PathBuf, String> { Ok("datos".into()) }
        fn config_dir(&self) -> Result<PathBuf, String> { Ok("ajustes".into()) }
        fn emit(&self, _: &str, _: Value) {}
    }

    #[command]
    async fn greet(core: Core, first_name: String, times: Option<u8>) -> Result<String, String> {
        if first_name.is_empty() { return Err("Falta el nombre.".into()); }
        Ok(format!("{} {first_name} {}", core.data_dir()?.display(), times.unwrap_or(1)))
    }

    #[command]
    fn plain(core: &Core) -> usize { core.data_dir().map(|path| path.as_os_str().len()).unwrap_or(0) }

    #[command]
    fn quiet() {}

    async fn run(entry: Entry, args: Value) -> Result<Value, Value> { (entry.run)(Core::new(Nowhere), Args::new(args)?).await }

    #[tokio::test]
    async fn a_command_reads_camel_case_arguments_and_answers_in_json() {
        assert_eq!(run(Entry::of::<greet>(), json!({ "firstName": "Ana", "times": 2 })).await, Ok(json!("datos Ana 2")));
        assert_eq!(run(Entry::of::<greet>(), json!({ "firstName": "Ana" })).await, Ok(json!("datos Ana 1")), "un opcional puede faltar");
        assert_eq!(run(Entry::of::<greet>(), json!({ "firstName": "" })).await, Err(json!("Falta el nombre.")));
        assert_eq!(run(Entry::of::<plain>(), Value::Null).await, Ok(json!(5)));
        assert_eq!(run(Entry::of::<quiet>(), Value::Null).await, Ok(Value::Null));
    }

    static NOTES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    #[command]
    fn note(text: String) { NOTES.lock().unwrap().push(text); }

    #[command]
    async fn note_later(text: String) { NOTES.lock().unwrap().push(text); }

    /// La ventana manda novedades seguidas sin esperar respuesta: si cada una fuera una tarea, podrían
    /// llegar cambiadas de orden.
    #[tokio::test]
    async fn a_plain_command_runs_when_called_and_an_async_one_when_awaited() {
        let call = |entry: Entry, text: &str| (entry.run)(Core::new(Nowhere), Args::new(json!({ "text": text })).unwrap());
        let later = call(Entry::of::<note_later>(), "tercera");
        let (first, second) = (call(Entry::of::<note>(), "primera"), call(Entry::of::<note>(), "segunda"));
        assert_eq!(*NOTES.lock().unwrap(), ["primera", "segunda"]);
        for answer in [later, second, first] { assert_eq!(answer.await, Ok(Value::Null)); }
        assert_eq!(*NOTES.lock().unwrap(), ["primera", "segunda", "tercera"]);
    }

    #[tokio::test]
    async fn a_wrong_argument_names_the_command_and_the_field() {
        let error = run(Entry::of::<greet>(), json!({ "first_name": "Ana" })).await.unwrap_err();
        assert!(error.as_str().unwrap().contains("«firstName»") && error.as_str().unwrap().contains("greet"), "{error}");
        assert!(run(Entry::of::<greet>(), json!([1])).await.is_err());
    }

    #[test]
    fn every_command_has_its_own_name() {
        let mut names: Vec<_> = TABLE.iter().map(|entry| entry.name).collect();
        names.sort_unstable();
        let total = names.len();
        names.dedup();
        assert_eq!(names.len(), total);
    }
}
