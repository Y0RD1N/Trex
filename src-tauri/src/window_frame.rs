//! Marco nativo de la ventana principal en macOS.
//!
//! macOS solo redondea las ventanas con barra de título, así que ahí trex usa el
//! marco del sistema con la barra transparente sobre la interfaz (ver
//! `tauri.macos.conf.json`): las esquinas, el borde y la sombra son los de
//! cualquier otra app. Los controles de ventana siguen siendo los de trex, por lo
//! que se ocultan los tres botones del sistema, que taparían la barra lateral.
//!
//! La ventana se declara `closable: false` para que ⌘W no la cierre (terminaría
//! todas las sesiones) cuando el atajo no lo atiende la interfaz. La ✕ de trex y
//! «Salir» no dependen de esa opción.

/// Oculta cerrar, minimizar y ampliar. Se llama desde `setup`, en el hilo
/// principal y con la ventana ya creada.
#[cfg(target_os = "macos")]
pub fn init(app: &tauri::AppHandle) {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    use tauri::Manager;

    let Some(window) = app.get_webview_window("main") else { return };
    let Ok(handle) = window.ns_window() else { return };
    if handle.is_null() {
        return;
    }
    // SAFETY: Tauri entrega el NSWindow de `window`, que sigue viva en esta función,
    // y `setup` se ejecuta en el hilo principal.
    let native: &NSWindow = unsafe { &*handle.cast::<NSWindow>() };
    for kind in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
        if let Some(button) = native.standardWindowButton(kind) {
            button.setHidden(true);
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn init(_app: &tauri::AppHandle) {}
