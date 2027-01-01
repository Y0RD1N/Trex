//! Dónde está este programa, para que los asistentes lo lancen como servidor MCP.
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static EXECUTABLE: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// La ruta de este programa, resuelta una sola vez al arrancar. En Linux, si se actualiza con el servidor
/// en marcha, preguntarla después da «… (deleted)», que ya no se puede lanzar; la del arranque lleva
/// al programa nuevo.
pub(crate) fn path() -> Result<&'static Path, String> {
    EXECUTABLE.get_or_init(|| std::env::current_exe().map_err(|error| error.to_string())).as_deref().map_err(Clone::clone)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_executable_is_this_program_and_is_resolved_once() {
        let first = super::path().unwrap();
        assert_eq!(first, std::env::current_exe().unwrap());
        assert!(std::ptr::eq(first, super::path().unwrap()));
    }
}
