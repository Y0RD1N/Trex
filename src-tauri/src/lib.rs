//! trex — la app de escritorio.
//!
//! El trabajo (asistentes, terminales, Git, memoria, móviles…) lo hace `trex-core`, que no sabe nada de
//! ventanas y también se aloja en el servidor. Aquí queda lo que sí necesita una: voz, bandeja,
//! portapapeles, material de la ventana y permisos del sistema.
mod a11y_permission;
mod clipboard;
mod engine;
mod host;
mod legacy_browser;
mod native;
mod tray;
mod voice;
mod window_frame;
mod window_material;

use tauri::ipc::Invoke;
use tauri::{AppHandle, Manager, WindowEvent};

/// Termina las sesiones antes de salir: terminales, asistentes y la esfera de voz.
pub(crate) fn shutdown_sessions(app: &AppHandle) {
    // La esfera, aunque esté oculta, no debe mantener viva la app.
    app.state::<trex_voice::Voice>().shutdown();
    engine::closing(app);
    host::core(app).shutdown();
}

/// Una sola copia de trex: abrirlo otra vez muestra la ventana que ya hay (también
/// si vive en la bandeja). En desarrollo no, salvo que se pida con
/// `TREX_SINGLE_INSTANCE=1`: la app de prueba comparte identificador con la
/// instalada y, si no, se cerraría nada más abrir para mostrar la otra.
#[cfg(windows)]
fn single_instance() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("TREX_SINGLE_INSTANCE").is_some()
}

fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    // Solo la ventana principal: la de la esfera de voz se crea y se destruye sola.
    if window.label() != "main" { return; }
    let WindowEvent::CloseRequested { api, .. } = event else { return };
    // Con la bandeja activa la ventana solo se oculta y todo sigue en marcha.
    if tray::keeps_running_on_close(window.app_handle()) {
        api.prevent_close();
        tray::hide_to_tray(window);
        return;
    }
    // Si no, al cerrarse la ventana principal se terminan todas las sesiones.
    shutdown_sessions(window.app_handle());
}

/// Los comandos que necesitan la ventana. Los demás están en `trex_core::commands::TABLE`.
fn window_commands() -> fn(Invoke) -> bool {
    tauri::generate_handler![
        native::pty_spawn,
        native::save_attachment,
        native::read_file_preview,
        native::open_file,
        native::reveal_file,
        native::browser_bridge_open_extension,
        native::desktop_notification,
        clipboard::read_clipboard,
        clipboard::write_clipboard,
        clipboard::paste_clipboard_image,
        clipboard::read_clipboard_image,
        a11y_permission::trex_a11y_request_permission,
        window_material::set_window_material,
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
        voice::voice_speak,
        voice::voice_hush,
        voice::voice_orb_ready,
        voice::voice_orb_test,
        voice::voice_conversation_end,
        voice::voice_key_set,
        voice::voice_key_clear,
        voice::voice_live_tool_result,
        voice::voice_live_progress,
        voice::voice_live_hangup,
        voice::voice_live_screen,
        tray::tray_activity,
        tray::app_quit,
        engine::server_status,
        engine::server_ready,
        engine::server_retry,
        engine::server_listen,
    ]
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Lanzado por un asistente, este ejecutable hace de servidor MCP y no abre ninguna ventana.
    if trex_core::run_stdio_if_requested() { return; }
    // Las tareas del núcleo van al mismo Tokio que las de la ventana.
    trex_core::runtime::use_handle(tauri::async_runtime::handle().inner().clone());

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    // Debe ser el primer plugin: la segunda copia sale antes de preparar nada más.
    #[cfg(windows)]
    if single_instance() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_main(app)));
    }
    let app = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .manage(tray::TrayState::default())
        .setup(|app| {
            window_frame::init(app.handle());
            engine::init(app.handle());
            app.state::<trex_voice::Voice>().begin();
            tray::init(app.handle());
            Ok(())
        })
        .invoke_handler(|invoke| host::answer(invoke, window_commands()))
        .on_window_event(on_window_event)
        .build(tauri::generate_context!())
        .expect("error while running tauri application");
    // Antes de `run`, que es cuando se crean las ventanas: ninguna puede pedir algo sin núcleo.
    host::install(app.handle());
    engine::install(app.handle());
    voice::install(app.handle());
    app.run(|_, _| {});
}
