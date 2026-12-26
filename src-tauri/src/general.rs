//! El espacio «General»: chats que no pertenecen a ningún proyecto (limpiar el equipo, una duda suelta…).
//!
//! Tiene una carpeta propia dentro de los datos de trex, porque todo asistente necesita una carpeta de
//! trabajo. No se guarda en la configuración ni se publica como un proyecto más: la ventana lo añade al
//! cargar, así que los demás agentes no lo ven en su lista y una versión anterior de trex lo ignora.
use std::fs;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::blocking;
use crate::coordination;

/// Debe ser el mismo que `GENERAL_ID` en `src/general.ts`.
pub const ID: &str = "trex-general";
pub const NAME: &str = "General";
const FOLDER: &str = "general";

/// En lugar de la guía de fichas de proyecto: aquí no hay proyecto que resumir.
pub const MEMORY_GUIDANCE: &str = "This chat belongs to Trex's General space, not to a project: keep what you learn about this computer and its upkeep in scope project (it is shared by the General chats) and never save a project overview for it.";

pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join(FOLDER)
}

pub fn is_general(data_dir: &Path, project: &str) -> bool {
    coordination::project_root(&folder(data_dir).to_string_lossy())
        .is_some_and(|general| coordination::same_project(&general, project))
}

/// Crea la carpeta si falta y devuelve su ruta.
#[tauri::command]
pub async fn general_folder(app: AppHandle) -> Result<String, String> {
    let root = app.path().app_data_dir().map_err(|e| format!("No se encontró la carpeta de datos de trex: {e}"))?;
    blocking(move || {
        let path = folder(&root);
        fs::create_dir_all(&path).map_err(|e| format!("No se pudo preparar la carpeta de General: {e}"))?;
        Ok(path.to_string_lossy().into_owned())
    }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_folder_is_general() {
        let root = std::env::temp_dir().join("trex-general-test");
        let general = folder(&root).to_string_lossy().into_owned();
        assert!(is_general(&root, &general));
        assert!(is_general(&root, &general.replace('\\', "/")));
        assert!(!is_general(&root, &root.to_string_lossy()));
        assert!(!is_general(&root, &folder(&root).join("dentro").to_string_lossy()));
        assert!(!is_general(&root, ""));
    }
}
