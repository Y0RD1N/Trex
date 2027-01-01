//! Los archivos que Git vio cambiar durante cada respuesta. El asistente cuenta los que edita con sus herramientas; los que cambia
//! desde la consola solo se saben comparando la carpeta de antes con la de después. De `src/hooks/useChatGitChanges.ts`.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::json;
use tokio::sync::OnceCell;

use super::Chat;
use crate::launch::lock;
use crate::Backend;

/// Archivos por respuesta y respuestas que se recuerdan por chat.
const MAX_FILES: usize = 160;
const MAX_TURNS: usize = 60;

/// Las rutas que cambiaron en cada respuesta, por el id de su cierre en el hilo.
pub type Turns = BTreeMap<String, Vec<String>>;

#[derive(Default)]
pub(super) struct Observed(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// Cómo estaba la carpeta al empezar la respuesta en curso.
    before: Option<Arc<Folder>>,
    /// La última respuesta que ya se miró.
    completed: Option<String>,
    turns: Turns,
    /// Sus ids, por orden de llegada.
    order: Vec<String>,
}

/// El estado de Git de una carpeta en un momento. Se pide una vez, aunque lo esperen varios.
#[derive(Default)]
struct Folder(OnceCell<Option<State>>);

#[derive(Deserialize)]
struct State { head: Option<String>, files: BTreeMap<String, String> }

/// Cómo acabó la última respuesta: su id, si terminó bien y el id de su cierre, si es lo último del hilo.
pub(super) struct Outcome { pub id: String, pub completed: bool, pub turn: Option<String> }

impl Folder {
    /// Se empieza a leer ya: lo que cuenta es cómo está ahora.
    fn read(backend: &Arc<dyn Backend>, cwd: &str) -> Arc<Self> {
        let folder = Arc::new(Self::default());
        let (reading, backend, cwd) = (folder.clone(), backend.clone(), cwd.to_string());
        tokio::spawn(async move { reading.state(&*backend, &cwd).await; });
        folder
    }

    /// `None` si no es un repositorio o Git no contestó.
    async fn state(&self, backend: &dyn Backend, cwd: &str) -> Option<&State> {
        self.0.get_or_init(|| async { serde_json::from_value(backend.call("git_turn_state", json!({ "cwd": cwd })).await.ok()?).ok()? }).await.as_ref()
    }
}

/// Lo que cambió entre dos estados, también lo que se confirmó por el camino.
async fn changed(backend: &dyn Backend, cwd: &str, before: &State, after: &State) -> Vec<String> {
    let mut paths: BTreeSet<String> = before.files.keys().chain(after.files.keys()).filter(|path| before.files.get(*path) != after.files.get(*path)).cloned().collect();
    if let (Some(old), Some(new)) = (&before.head, &after.head) {
        if old != new {
            let committed = backend.call("git_turn_committed", json!({ "cwd": cwd, "before": old, "after": new })).await;
            paths.extend(committed.ok().and_then(|paths| serde_json::from_value::<Vec<String>>(paths).ok()).unwrap_or_default());
        }
    }
    paths.into_iter().take(MAX_FILES).collect()
}

impl Chat {
    /// Las rutas que Git vio cambiar en cada respuesta. Otros chats pueden haber trabajado a la vez en la misma carpeta.
    pub fn observed(&self) -> Turns { lock(&self.observed.0).turns.clone() }

    /// Las de la respuesta que cierra `turn`.
    pub(super) fn observed_in(&self, turn: &str) -> Vec<String> { lock(&self.observed.0).turns.get(turn).cloned().unwrap_or_default() }

    pub(super) fn follow_folder(self: &Arc<Self>, running: bool, outcome: Option<Outcome>) {
        let Some(backend) = self.backend() else { return };
        let mut inner = lock(&self.observed.0);
        if let Some(outcome) = outcome.filter(|outcome| inner.completed.as_ref() != Some(&outcome.id)) {
            inner.completed = Some(outcome.id);
            if let (Some(before), true, Some(turn)) = (inner.before.take(), outcome.completed, outcome.turn) {
                let after = Folder::read(&backend, self.cwd());
                // La siguiente ya está en marcha: empieza donde acabó esta.
                if running { inner.before = Some(after.clone()); }
                let (chat, backend) = (self.clone(), backend.clone());
                tokio::spawn(async move {
                    let (Some(before), Some(after)) = (before.state(&*backend, chat.cwd()).await, after.state(&*backend, chat.cwd()).await) else { return };
                    let files = changed(&*backend, chat.cwd(), before, after).await;
                    if !files.is_empty() { chat.saw(turn, files); }
                });
            }
        }
        if running && inner.before.is_none() { inner.before = Some(Folder::read(&backend, self.cwd())); }
    }

    fn saw(&self, turn: String, files: Vec<String>) {
        {
            let mut inner = lock(&self.observed.0);
            if inner.turns.insert(turn.clone(), files).is_none() { inner.order.push(turn); }
            if inner.order.len() > MAX_TURNS { let oldest = inner.order.remove(0); inner.turns.remove(&oldest); }
        }
        self.notes.send_modify(|version| *version += 1);
    }
}
