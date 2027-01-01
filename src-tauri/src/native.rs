//! Comandos que necesitan la ventana o el escritorio: canales y cuerpos binarios de Tauri, abrir archivos
//! con el sistema y sus avisos. El trabajo de verdad está en el núcleo (`trex-core`).
use std::path::Path;

use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request, Response};
use tauri::{AppHandle, State};
use trex_core::pty::{SpawnRequest, SpawnResponse};
use trex_core::runtime::blocking;
use trex_core::{attachments, browser_bridge, shared_files, Core};

/// Abre una terminal. Su salida va en binario por un canal propio; si la ventana ya no está, se deja de leer.
#[tauri::command]
pub async fn pty_spawn(core: State<'_, Core>, request: SpawnRequest, on_data: Channel<InvokeResponseBody>) -> Result<SpawnResponse, String> {
    let core = core.inner().clone();
    blocking(move || core.ptys().spawn(core.clone(), request, move |bytes| on_data.send(InvokeResponseBody::Raw(bytes)).is_ok())).await
}

/// Un archivo arrastrado o pegado llega sin ruta: se guarda en la carpeta de la
/// app para que el asistente lo lea desde ahí y el historial lo siga encontrando.
#[tauri::command]
pub async fn save_attachment(core: State<'_, Core>, request: Request<'_>) -> Result<String, String> {
    let InvokeBody::Raw(bytes) = request.body() else { return Err("El archivo no llegó completo.".into()) };
    if bytes.len() > attachments::SAVED_MAX_BYTES { return Err("El archivo pesa más de 100 MB.".into()); }
    let bytes = bytes.clone();
    let name = request.headers().get("x-file-name").and_then(|value| value.to_str().ok()).map(attachments::percent_decode).unwrap_or_default();
    let root = attachments::attachments_dir(&core)?;
    blocking(move || attachments::store_attachment(&root, &name, &bytes).map(|path| path.to_string_lossy().into_owned())).await
}

/// Contenido de un archivo compartido para verlo en la app. Viaja en binario, sin base64.
#[tauri::command]
pub async fn read_file_preview(path: String, limit: u64, project: Option<String>) -> Result<Response, String> {
    blocking(move || shared_files::read_preview(&path, limit, project.as_deref()).map(Response::new)).await
}

fn reveal(path: &Path) -> Result<(), String> {
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(|e| format!("No se pudo mostrar «{}»: {e}", path.display()))
}

fn open(path: &Path) -> Result<(), String> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| format!("No se pudo abrir «{}»: {e}", path.display()))
}

// Un comando síncrono corre en el hilo de la ventana: abrir con el sistema
// puede tardar, así que estos van aparte.
#[tauri::command]
pub async fn open_file(path: String) -> Result<(), String> {
    blocking(move || {
        let path = shared_files::expand(&path);
        if !path.exists() { return Err(format!("«{}» ya no existe.", path.display())); }
        // Un programa o un guion se enseña en su carpeta: ejecutarlo lo decide la persona desde allí.
        if !path.is_dir() && shared_files::runs_when_opened(&path) { return reveal(&path); }
        open(&path)
    }).await
}

#[tauri::command]
pub async fn reveal_file(path: String) -> Result<(), String> { blocking(move || reveal(&shared_files::expand(&path))).await }

/// Abre la carpeta de la extensión en el explorador de archivos. La ruta la decide la app,
/// no la interfaz: así no hace falta dar a la ventana permiso para abrir rutas cualesquiera.
#[tauri::command]
pub fn browser_bridge_open_extension(core: State<'_, Core>) -> Result<(), String> {
    open(&browser_bridge::extension_dir(&core).ok_or("No se encontró la carpeta de la extensión.")?)
}

#[tauri::command]
pub async fn desktop_notification(app: AppHandle, title: String, body: String) -> Result<(), String> {
    use tauri_plugin_notification::NotificationExt;
    blocking(move || app.notification().builder().title(title).body(body).show()
        .map_err(|e| format!("No se pudo mostrar el aviso del escritorio: {e}"))).await
}
