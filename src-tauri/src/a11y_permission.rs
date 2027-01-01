//! Permiso de Accesibilidad de macOS para el control por accesibilidad.
//!
//! macOS se lo pide a la app, no a cada proceso que abre: lo concede la persona a
//! «trex» una vez y vale para los `trex-agent` de todos sus chats. Por eso la petición
//! sale de aquí y no del motor, que solo comprueba si lo tiene (`a11y-doctor`).

/// Pide el permiso: trex aparece en la lista de Ajustes del Sistema y se abre ahí.
/// No espera a que se conceda.
#[tauri::command]
pub async fn trex_a11y_request_permission(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let identifier = app.config().identifier.clone();
        trex_core::runtime::blocking(move || mac::request(&identifier)).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err("Este sistema no pide ningún permiso para el control por accesibilidad.".into())
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::CFString;
    use std::path::Path;
    use std::process::{Command, Stdio};

    const PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    }

    /// Si tiene el permiso. Con `prompt`, macOS añade la app a la lista y avisa a la persona.
    fn trusted(prompt: bool) -> bool {
        let options = CFDictionary::from_CFType_pairs(&[(
            CFString::new("AXTrustedCheckOptionPrompt").as_CFType(),
            CFBoolean::from(prompt).as_CFType(),
        )]);
        unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) != 0 }
    }

    /// Si el ejecutable es el de una app instalada, y no el de una compilación suelta.
    pub(super) fn bundled(executable: &Path) -> bool {
        executable.to_string_lossy().contains(".app/Contents/MacOS/")
    }

    pub(super) fn request(identifier: &str) -> Result<(), String> {
        if trusted(false) {
            return Ok(());
        }
        // Un permiso dado a una versión firmada de otra forma sigue en la lista, incluso
        // encendido, pero no vale: se quita para que el nuevo quede ligado a esta. Solo se
        // toca el de trex, y solo cuando ya se sabe que no sirve.
        if std::env::current_exe().is_ok_and(|path| bundled(&path)) {
            let _ = Command::new("/usr/bin/tccutil")
                .args(["reset", "Accessibility", identifier])
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
                .status();
        }
        trusted(true);
        let opened = Command::new("/usr/bin/open").arg(PANE)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .status().is_ok_and(|status| status.success());
        if opened {
            Ok(())
        } else {
            Err("No se pudo abrir Ajustes del Sistema. Ábrelo y activa trex en Privacidad y seguridad → Accesibilidad.".into())
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::mac::bundled;
    use std::path::Path;

    #[test]
    fn only_the_installed_app_resets_its_old_permission() {
        assert!(bundled(Path::new("/Applications/trex.app/Contents/MacOS/trex")));
        assert!(!bundled(Path::new("/Users/ana/Trex/src-tauri/target/debug/trex")));
    }
}
