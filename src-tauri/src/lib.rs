// trex — terminal de escritorio con proyectos que lanzan Claude Code.
//
// El backend expone comandos Tauri para gestionar sesiones PTY, detectar
// Claude Code en el sistema y persistir la configuración del usuario.
mod a11y_permission;
mod accounts;
mod antigravity;
mod agent;
mod images;
mod agent_terminal;
mod agent_team;
mod attachments;
mod config;
mod pty;
mod output_flow;
mod cli_updates;
mod clipboard;
mod conversations;
mod chat_workspace;
mod coordination;
mod codex_models;
mod files;
mod general;
mod git;
mod git_history;
mod git_panel;
mod github_panel;
mod worktrees;
mod handoff;
mod integrations;
mod legacy_browser;
mod output_batch;
mod message_queue;
mod queue_mcp;
mod lab;
mod remote;
mod browser_bridge;
mod browser_bridge_stdio;
mod process_lifetime;
mod project_folders;
mod project_icon;
mod project_requests;
mod shared_files;
mod terminal_env;
mod tray;
mod trex_cli;
mod voice;
mod voice_brain;
#[cfg(windows)]
mod voice_capture;
mod voice_chime;
mod voice_cloud;
mod voice_dictation;
mod voice_keys;
mod voice_live;
#[cfg(windows)]
mod voice_desktop;
mod voice_orb;
#[cfg(windows)]
mod voice_playback;
#[cfg(windows)]
mod voice_speech;
mod voice_wake;
mod window_frame;
mod window_material;
mod memory;

use agent::{AgentSpawnRequest, AgentSpawnResponse, AgentState};
use config::AppConfig;
use pty::{ClaudeInfo, PtyState, SessionInfo, SpawnRequest, SpawnResponse};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, WindowEvent};

// --- Utilidades -------------------------------------------------------------

fn is_windows() -> bool {
    cfg!(windows)
}

/// Comprueba si un ejecutable existe en el PATH (con extensiones en Windows).
fn exists_in_path(program: &str) -> bool {
    let path = match std::env::var_os("PATH") {
        Some(p) => p,
        None => return false,
    };
    let exts: Vec<String> = if is_windows() {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .map(|s| s.trim().to_ascii_lowercase())
            .collect()
    } else {
        vec![]
    };
    for dir in std::env::split_paths(&path) {
        if dir.join(program).is_file() {
            return true;
        }
        if is_windows() {
            for ext in &exts {
                if dir.join(format!("{program}{ext}")).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

fn file_exists(p: &str) -> bool {
    std::path::Path::new(p).is_file()
}

fn home_dir() -> String {
    let var = if is_windows() { "USERPROFILE" } else { "HOME" };
    std::env::var(var)
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default()
}

// --- Información de la aplicación -------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShellOption {
    id: String,
    label: String,
    available: bool,
    program: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    platform: String,
    home_dir: String,
    config_path: String,
    default_shell_name: String,
    shell_options: Vec<ShellOption>,
    version: String,
}

fn shell_options() -> (String, Vec<ShellOption>) {
    let mut options: Vec<ShellOption> = Vec::new();

    if is_windows() {
        let pwsh7 = r"C:\Program Files\PowerShell\7\pwsh.exe";
        let has_pwsh = exists_in_path("pwsh") || file_exists(pwsh7);
        let git_bash = [r"C:\Program Files\Git\bin\bash.exe", r"C:\Program Files (x86)\Git\bin\bash.exe"]
            .iter()
            .find(|p| file_exists(p))
            .map(|p| p.to_string())
            .unwrap_or_default();
        let wsl = r"C:\Windows\System32\wsl.exe";

        let default_label = if has_pwsh {
            "Predeterminado (PowerShell 7)".to_string()
        } else {
            "Predeterminado (Windows PowerShell)".to_string()
        };
        options.push(ShellOption {
            id: "default".into(),
            label: default_label.clone(),
            available: true,
            program: if has_pwsh {
                "pwsh.exe".into()
            } else {
                "powershell.exe".into()
            },
        });
        options.push(ShellOption {
            id: "powershell".into(),
            label: "Windows PowerShell".into(),
            available: true,
            program: "powershell.exe".into(),
        });
        options.push(ShellOption {
            id: "pwsh".into(),
            label: "PowerShell 7".into(),
            available: has_pwsh,
            program: if has_pwsh { "pwsh.exe".into() } else { String::new() },
        });
        options.push(ShellOption {
            id: "cmd".into(),
            label: "Símbolo del sistema (cmd)".into(),
            available: true,
            program: "cmd.exe".into(),
        });
        options.push(ShellOption {
            id: "gitbash".into(),
            label: "Git Bash".into(),
            available: !git_bash.is_empty(),
            program: git_bash,
        });
        options.push(ShellOption {
            id: "wsl".into(),
            label: "WSL".into(),
            available: file_exists(wsl),
            program: if file_exists(wsl) { wsl.into() } else { String::new() },
        });

        (default_label, options)
    } else {
        let shell_env = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        let base = std::path::Path::new(&shell_env)
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| "shell".into());

        options.push(ShellOption {
            id: "default".into(),
            label: format!("Predeterminado ({base})"),
            available: true,
            program: shell_env.clone(),
        });
        for (id, label, program) in [
            ("bash", "Bash", "/bin/bash"),
            ("zsh", "Zsh", "/bin/zsh"),
            ("fish", "Fish", "/bin/fish"),
            ("sh", "sh", "/bin/sh"),
        ] {
            let available = file_exists(program) || exists_in_path(id);
            options.push(ShellOption {
                id: id.into(),
                label: label.into(),
                available,
                program: if available { program.into() } else { String::new() },
            });
        }

        (format!("Predeterminado ({base})"), options)
    }
}

// --- Comandos ---------------------------------------------------------------
//
// Abrir o cerrar un PTY, lanzar un proceso o leer la versión de un CLI bloquea
// el hilo. Esas tareas van a `blocking` para no frenar las demás llamadas de
// la ventana (escritura en terminales, mensajes del chat…).

async fn blocking<T: Send + 'static>(task: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pty_spawn(
    app: AppHandle,
    state: State<'_, PtyState>,
    request: SpawnRequest,
    // Salida de la terminal en binario (ver `pty.rs`).
    on_data: tauri::ipc::Channel<tauri::ipc::InvokeResponseBody>,
) -> Result<SpawnResponse, String> {
    let state = state.inner().clone();
    blocking(move || state.spawn(app, request, on_data)).await
}

#[tauri::command]
async fn pty_write(state: State<'_, PtyState>, id: String, data: String) -> Result<(), String> {
    state.write(&id, &data)
}

#[tauri::command]
async fn pty_ack(state: State<'_, PtyState>, id: String, bytes: usize) -> Result<(), String> {
    state.acknowledge(&id, bytes)
}

#[tauri::command]
async fn pty_resize(
    state: State<'_, PtyState>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.resize(&id, cols, rows)
}

#[tauri::command]
async fn pty_kill(state: State<'_, PtyState>, id: String) -> Result<Option<i64>, String> {
    let state = state.inner().clone();
    blocking(move || state.kill(&id)).await
}

#[tauri::command]
async fn pty_list(state: State<'_, PtyState>) -> Result<Vec<SessionInfo>, String> {
    Ok(state.list())
}

#[tauri::command]
async fn pty_kill_all(state: State<'_, PtyState>) -> Result<(), String> {
    let state = state.inner().clone();
    blocking(move || { state.kill_all(); Ok(()) }).await
}

#[tauri::command]
async fn agent_spawn(
    app: AppHandle,
    state: State<'_, AgentState>,
    request: AgentSpawnRequest,
) -> Result<AgentSpawnResponse, String> {
    let emit = agent::tauri_emitter(app, request.id.clone());
    let state = state.inner().clone();
    blocking(move || state.spawn(request, emit)).await
}

#[tauri::command]
async fn agent_write(state: State<'_, AgentState>, id: String, line: String) -> Result<(), String> {
    state.write_line(&id, &line)
}

#[tauri::command]
async fn agent_kill(state: State<'_, AgentState>, id: String) -> Result<(), String> {
    let state = state.inner().clone();
    blocking(move || state.kill(&id)).await
}

#[tauri::command]
async fn agent_terminal_output(state: State<'_, AgentState>, id: String, task_id: String) -> Result<agent_terminal::Output, String> {
    let state = state.inner().clone();
    blocking(move || state.terminal_output(&id, &task_id)).await
}

#[tauri::command]
async fn detect_claude() -> Result<ClaudeInfo, String> {
    blocking(|| Ok(pty::detect_claude())).await
}

#[tauri::command]
async fn detect_codex() -> Result<ClaudeInfo, String> {
    blocking(|| Ok(pty::detect_codex())).await
}

#[tauri::command]
async fn app_info(app: AppHandle) -> Result<AppInfo, String> {
    let (default_shell_name, options) = blocking(|| Ok(shell_options())).await?;
    Ok(AppInfo {
        platform: if is_windows() {
            "windows".into()
        } else if cfg!(target_os = "macos") {
            "macos".into()
        } else {
            "linux".into()
        },
        home_dir: home_dir(),
        config_path: config::config_path(&app)?.to_string_lossy().to_string(),
        default_shell_name,
        shell_options: options,
        version: app.package_info().version.to_string(),
    })
}

#[tauri::command]
async fn load_config(app: AppHandle) -> Result<AppConfig, config::LoadFailure> {
    // Un fallo de lectura llega al frontend tal cual: no se sustituye por los valores por defecto.
    tauri::async_runtime::spawn_blocking(move || {
        let config = config::load(&app)?;
        publish_project_directory(&app, &config);
        Ok(config)
    }).await.unwrap_or_else(|error| Err(config::LoadFailure {
        kind: "unreadable", message: format!("No se pudo cargar la configuración: {error}"), backup: None, previous: false,
    }))
}

/// Los chats leen de disco la lista de proyectos (todos atienden a los demás): se publica al cargar y al
/// guardar, así que un proyecto nuevo entra en cuanto se añade.
/// Un fallo solo deja la lista anterior; la configuración se guardó igual.
fn publish_project_directory(app: &AppHandle, config: &AppConfig) {
    if let Ok(root) = app.path().app_data_dir() {
        if let Err(error) = project_requests::publish_directory(&root, config) {
            eprintln!("trex: {error}");
        }
    }
}

/// La copia del último arranque correcto, cuando el archivo actual está dañado. No escribe nada.
#[tauri::command]
async fn restore_config_backup(app: AppHandle) -> Result<AppConfig, String> {
    blocking(move || config::restore_previous(&app)).await
}

#[tauri::command]
async fn save_config(app: AppHandle, config: AppConfig) -> Result<AppConfig, String> {
    blocking(move || {
        config::save(&app, &config)?;
        publish_project_directory(&app, &config);
        tray::apply(&app, config.settings.close_to_tray);
        Ok(config)
    })
    .await
}

// --- Arranque ---------------------------------------------------------------

#[tauri::command]
async fn desktop_notification(app: AppHandle, title: String, body: String) -> Result<(),String> {
    use tauri_plugin_notification::NotificationExt;
    tauri::async_runtime::spawn_blocking(move || app.notification().builder().title(title).body(body).show().map_err(|e| format!("No se pudo mostrar el aviso del escritorio: {e}"))).await.map_err(|e| e.to_string())?
}

/// Termina las sesiones antes de salir: terminales, asistentes y la esfera de voz.
pub(crate) fn shutdown_sessions(app: &AppHandle) {
    app.state::<browser_bridge::BridgeState>().close_labs();
    app.state::<images::Images>().shutdown();
    // La esfera, aunque esté oculta, no debe mantener viva la app.
    if let Some(state) = app.try_state::<voice::VoiceState>() {
        state.shutdown_orb();
    }
    if let Some(state) = app.try_state::<PtyState>() {
        state.kill_all();
    }
    if let Some(state) = app.try_state::<AgentState>() {
        state.kill_all();
    }
}

/// Una sola copia de trex: abrirlo otra vez muestra la ventana que ya hay (también
/// si vive en la bandeja). En desarrollo no, salvo que se pida con
/// `TREX_SINGLE_INSTANCE=1`: la app de prueba comparte identificador con la
/// instalada y, si no, se cerraría nada más abrir para mostrar la otra.
#[cfg(windows)]
fn single_instance() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("TREX_SINGLE_INSTANCE").is_some()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if images::run_if_requested() || agent_team::run_if_requested() || queue_mcp::run_if_requested() || browser_bridge_stdio::run_if_requested() {
        return;
    }
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    // Debe ser el primer plugin: la segunda copia sale antes de preparar nada más.
    #[cfg(windows)]
    if single_instance() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_main(app)));
    }
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .manage(PtyState::default())
        .manage(AgentState::default())
        .manage(images::Images::default())
        .manage(remote::RemoteState::default())
        .manage(browser_bridge::BridgeState::default())
        .manage(voice::VoiceState::default())
        .manage(voice_live::LiveState::default())
        .manage(tray::TrayState::default())
        .setup(|app| {
            window_frame::init(app.handle());
            remote::init(app.handle());
            browser_bridge::init(app.handle());
            voice::init(app.handle());
            tray::init(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            images::images_bind,
            images::images_jobs,
            images::images_check,
            images::images_library,
            images::images_import,
            images::images_create,
            images::images_decide,
            images::bridge::images_mcp,
            agent_team::agent_team_open,
            agent_team::agent_team_poll,
            agent_team::agent_team_snapshot,
            agent_team::agent_team_claim,
            agent_team::agent_team_finish,
            agent_team::agent_team_pause,
            agent_team::agent_team_mcp_config,
            window_material::set_window_material,
            pty_spawn,
            pty_write,
            pty_ack,
            pty_resize,
            pty_kill,
            pty_list,
            pty_kill_all,
            agent_spawn,
            agent_write,
            agent_kill,
            agent_terminal_output,
            detect_claude,
            detect_codex,
            antigravity::antigravity_runtime,
            antigravity::antigravity_install,
            antigravity::antigravity_update_status,
            integrations::integration_dependencies,
            integrations::github_connection_status,
            trex_cli::trex_cli_installed,
            trex_cli::trex_cli_status,
            trex_cli::trex_desktop_mcp_config,
            trex_cli::trex_apps_mcp_config,
            trex_cli::blender_bridge,
            trex_cli::hyperframes_admin,
            trex_cli::trex_desktop_status,
            trex_cli::trex_a11y_status,
            a11y_permission::trex_a11y_request_permission,
            trex_cli::trex_a11y_mcp_config,
            trex_cli::trex_a11y_windows,
            trex_cli::trex_a11y_save_scope,
            trex_cli::trex_cli_profiles,
            trex_cli::trex_cli_models,
            trex_cli::trex_cli_save_profile,
            trex_cli::trex_cli_remove_profile,
            trex_cli::trex_cli_conversations,
            app_info,
            general::general_folder,
            load_config,
            restore_config_backup,
            save_config,
            clipboard::read_clipboard,
            clipboard::write_clipboard,
            clipboard::paste_clipboard_image,
            conversations::list_conversations,
            chat_workspace::chat_workspace_index,
            chat_workspace::chat_workspace_search,
            chat_workspace::chat_workspace_history,
            chat_workspace::chat_workspace_files,
            conversations::read_conversation,
            conversations::claude_rewind_point,
            handoff::prepare_handoff,
            handoff::load_handoff,
            message_queue::message_queue_list,
            message_queue::message_queue_enqueue,
            message_queue::message_queue_update,
            message_queue::message_queue_claim_direct,
            message_queue::message_queue_ack_direct,
            message_queue::message_queue_restore_direct,
            message_queue::message_queue_remove,
            message_queue::message_queue_read,
            message_queue::message_queue_ack,
            queue_mcp::message_queue_mcp_config,
            coordination::coordination_sync,
            coordination::coordination_leave,
            coordination::coordination_record_edits,
            coordination::coordination_ack_notes,
            coordination::coordination_claim_reply,
            coordination::coordination_finish_reply,
            coordination::coordination_release,
            coordination::coordination_tools,
            coordination::coordination_call,
            project_requests::project_requests_snapshot,
            project_requests::project_request_prepare_project,
            project_requests::project_request_claim,
            project_requests::project_request_finish,
            project_requests::project_requests_recover,
            project_requests::project_request_cancel,
            project_requests::project_requests_delivered,
            project_requests::project_request_reassign,
            project_requests::project_request_retry,
            project_requests::project_request_assign,
            project_requests::project_request_workspace,
            project_requests::project_request_begin,
            project_requests::project_request_sent,
            project_requests::project_request_tools,
            attachments::read_image_file,
            attachments::read_clipboard_image,
            attachments::save_attachment,
            shared_files::file_info,
            shared_files::open_file,
            shared_files::reveal_file,
            shared_files::save_file_copy,
            shared_files::save_file_data,
            shared_files::read_file_preview,
            project_icon::project_icon,
            cli_updates::claude_update_channel,
            cli_updates::update_cli,
            git::git_branch,
            git::git_turn_state,
            git::git_turn_committed,
            git_panel::git_project_status,
            git_history::git_project_history,
            github_panel::github_pull_request,
            github_panel::github_branch_pull_requests,
            worktrees::worktree_list,
            worktrees::worktree_cleanup,
            worktrees::worktree_directory_available,
            git_panel::git_project_diff,
            git_panel::git_project_action,
            git::git_branches,
            git::git_switch_branch,
            git::git_create_branch,
            files::list_project_files,
            project_folders::list_project_folders,
            codex_models::codex_context_windows,
            accounts::detect_account_dir,
            desktop_notification,
            memory::memory_session,
            memory::skills::skill_overview,
            memory::skills::skill_set_mode,
            memory::skills::skill_change,
            memory::memory_enabled,
            memory::memory_sync,
            memory::memory_list,
            memory::memory_tools,
            memory::memory_call,
            memory::memory_overview,
            memory::memory_set_enabled,
            memory::memory_read,
            memory::memory_write,
            memory::memory_forget,
            memory::memory_approve,
            memory::memory_move,
            memory::memory_restore,
            remote::remote_status,
            remote::remote_configure,
            remote::remote_pairing_start,
            remote::remote_pairing_cancel,
            remote::remote_revoke,
            remote::remote_bridge_state,
            remote::remote_publish,
            remote::remote_publish_detail,
            remote::remote_publish_theme,
            remote::remote_publish_catalog,
            remote::remote_command_result,
            browser_bridge::browser_bridge_status,
            browser_bridge::browser_bridge_configure,
            browser_bridge::browser_bridge_pairing_start,
            browser_bridge::browser_bridge_pairing_cancel,
            browser_bridge::browser_bridge_revoke,
            browser_bridge::browser_bridge_open_extension,
            browser_bridge::browser_bridge_mcp_session,
            browser_bridge::browser_lab,
            browser_bridge::browser_bridge_set_mode,
            browser_bridge::browser_bridge_mcp_stdio,
            browser_bridge::browser_bridge_end_session,
            legacy_browser::legacy_browser_status,
            legacy_browser::legacy_browser_remove,
            legacy_browser::legacy_browser_uninstall_standalone,
            voice::voice_status,
            voice::voice_configure,
            voice::voice_download_models,
            voice::voice_microphones,
            voice::voice_cloud_voices,
            voice::voice_dictation_start,
            voice::voice_dictation_stop,
            voice::voice_download_dictation,
            voice_keys::voice_key_set,
            voice_keys::voice_key_clear,
            voice_live::voice_live_tool_result,
            voice_live::voice_live_progress,
            voice_live::voice_live_hangup,
            voice_live::voice_live_screen,
            voice::voice_speak,
            voice::voice_hush,
            voice::voice_orb_ready,
            voice::voice_orb_test,
            voice::voice_conversation_end,
            voice_brain::voice_think,
            voice_brain::voice_recent_commits,
            tray::tray_activity,
            tray::app_quit,
        ])
        .on_window_event(|window, event| {
            // Solo la ventana principal: la de la esfera de voz se crea y se destruye sola.
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Con la bandeja activa la ventana solo se oculta y todo sigue en marcha.
                if tray::keeps_running_on_close(window.app_handle()) {
                    api.prevent_close();
                    tray::hide_to_tray(window);
                    return;
                }
                // Si no, al cerrarse la ventana principal se terminan todas las sesiones.
                shutdown_sessions(window.app_handle());
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
