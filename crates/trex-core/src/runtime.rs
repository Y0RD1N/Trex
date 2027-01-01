//! El Tokio que usa el núcleo.
//!
//! El escritorio presta el suyo (el de Tauri) y el servidor el de su `main`. Si nadie presta uno,
//! se crea al primer uso: así las pruebas y los hilos normales pueden lanzar tareas sin más.
use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

static HANDLE: OnceLock<Handle> = OnceLock::new();

/// Presta el Tokio de quien aloja el núcleo. Solo cuenta la primera vez.
pub fn use_handle(handle: Handle) { let _ = HANDLE.set(handle); }

fn handle() -> Handle {
    // Dentro de una tarea manda su propio Tokio: en las pruebas hay uno por prueba.
    Handle::try_current().unwrap_or_else(|_| HANDLE.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("trex").build().expect("no se pudo crear Tokio");
        let handle = runtime.handle().clone();
        // Vive lo que el proceso.
        std::mem::forget(runtime);
        handle
    }).clone())
}

pub fn spawn<F>(task: F) -> JoinHandle<F::Output> where F: Future + Send + 'static, F::Output: Send + 'static {
    handle().spawn(task)
}

/// Para lo que bloquea el hilo: disco, Git, procesos.
pub fn spawn_blocking<T: Send + 'static>(task: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    handle().spawn_blocking(task)
}

/// `spawn_blocking` para comandos: un fallo de la propia tarea también llega como texto.
pub async fn blocking<T: Send + 'static>(task: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    spawn_blocking(task).await.map_err(|error| error.to_string())?
}

/// Espera una tarea desde un hilo normal. No se puede llamar dentro de otra tarea.
pub fn block_on<F: Future>(task: F) -> F::Output { handle().block_on(task) }
