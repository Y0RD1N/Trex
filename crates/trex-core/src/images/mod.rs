//! Opt-in image jobs. Only the UI can bind a session, set access or approve a request.
//! The MCP adapters have no account, executable, destination or approval parameters.
pub(crate) mod bridge;
mod codex;
mod library;
#[cfg(test)]
mod tests;
pub use bridge::run_if_requested;
use library::Photo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use crate::{command, core::WeakCore, Core};
use tokio::sync::{mpsc, watch, OnceCell};
type Result<T, E = String> = std::result::Result<T, E>;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn random() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| "No se pudo crear un identificador seguro.")?;
    Ok(bytes.iter().map(|n| format!("{n:02x}")).collect())
}
fn base(core: &Core) -> Result<PathBuf> {
    Ok(core.data_dir()?.join("images"))
}
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    id: String,
    program: String,
    config_dir: String,
}
impl Profile {
    fn home(&self) -> Result<PathBuf> {
        let path = if self.config_dir.trim().is_empty() {
            std::env::var_os("CODEX_HOME")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| crate::pty::home_dir().map(|home| Path::new(&home).join(".codex")))
                .ok_or("No se encontró la carpeta de Codex.")?
        } else {
            PathBuf::from(crate::pty::expand_config_dir(self.config_dir.trim()))
        };
        if !path.is_absolute() {
            return Err("La carpeta de Codex debe ser absoluta.".into());
        }
        Ok(path)
    }
}
#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    cwd: PathBuf,
    provider: String,
    profile: Profile,
    limit: u8,
    confirm: String,
    #[serde(default)]
    native_home: String,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    prompt: String,
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    transparent: bool,
    #[serde(default = "one")]
    count: u8,
    request_id: String,
}
fn one() -> u8 {
    1
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    id: String,
    prompt: String,
    reference: Option<String>,
    transparent: bool,
    count: u8,
    status: &'static str,
    photos: Vec<Photo>,
    error: Option<String>,
    // The chat places the card under the tool call that carries the same value.
    request_id: String,
    #[serde(skip)]
    cancel: watch::Sender<bool>,
    #[serde(skip)]
    inline: Option<String>,
}
impl Job {
    fn pending(&self) -> bool {
        matches!(self.status, "approval" | "queued" | "running")
    }
    fn stop(&mut self) {
        if self.pending() {
            self.status = "cancelled";
            self.cancel.send_replace(true);
            self.inline = None;
        }
    }
}
struct Chat {
    scope: Scope,
    access: Access,
    jobs: VecDeque<Job>,
    retired: HashSet<String>,
}
#[derive(PartialEq, Eq)]
enum Access {
    Confirm,
    ApprovedForChat,
    Full,
}
impl Chat {
    // A mode change affects new requests only. Keep running jobs and deduplication
    // IDs, and never carry full access back into a restricted mode.
    fn set_full_access(&mut self, full: bool) {
        if full {
            self.access = Access::Full;
        } else if self.access == Access::Full {
            self.access = Access::Confirm;
        }
    }
    fn remember_approval(&mut self) {
        if self.scope.confirm == "session" && self.access == Access::Confirm {
            self.access = Access::ApprovedForChat;
        }
    }
}
impl Drop for Chat {
    fn drop(&mut self) {
        for job in &mut self.jobs {
            job.stop()
        }
    }
}
struct Work {
    session: String,
    id: String,
    scope: Scope,
    cancel: watch::Receiver<bool>,
}
#[derive(Default)]
struct Inner {
    chats: HashMap<String, Chat>,
    tokens: HashMap<String, String>,
    worker: Option<mpsc::Sender<Work>>,
}
#[derive(Default)]
pub struct Images {
    inner: Mutex<Inner>,
    port: OnceCell<u16>,
}
impl Images {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Inner>> {
        self.inner
            .lock()
            .map_err(|_| "Servicio de imágenes no disponible.".into())
    }
    pub fn shutdown(&self) {
        if let Ok(mut inner) = self.lock() {
            *inner = Inner::default()
        }
    }
}
fn changed(core: &Core, session: &str) {
    core.emit("images-changed", session);
}
#[command]
pub fn images_bind(
    core: &Core,
    session: String,
    scope: Option<Scope>,
    release: Option<bool>,
    full_access: Option<bool>,
) -> Result<()> {
    let mut inner = core.images().lock()?;
    let Some(mut scope) = scope else {
        inner.chats.remove(&session);
        if release == Some(true) {
            inner.tokens.remove(&session);
        }
        return Ok(());
    };
    let validated = scope
        .cwd
        .canonicalize()
        .map_err(|_| "No se encontró el proyecto.");
    if validated.is_err() {
        inner.chats.remove(&session);
    }
    scope.cwd = validated?;
    if !scope.cwd.is_dir()
        || !(1..=4).contains(&scope.limit)
        || !matches!(scope.confirm.as_str(), "session" | "always")
    {
        inner.chats.remove(&session);
        return Err("Configuración de imágenes inválida.".into());
    }
    if inner.chats.get(&session).is_some_and(|c| c.scope != scope) {
        inner.chats.remove(&session);
    }
    let chat = inner.chats.entry(session).or_insert_with(|| Chat {
        scope,
        access: Access::Confirm,
        jobs: VecDeque::new(),
        retired: HashSet::new(),
    });
    chat.set_full_access(full_access.unwrap_or(false));
    Ok(())
}
fn scope_for(core: &Core, session: &str) -> Result<Scope> {
    core.images()
        .lock()?
        .chats
        .get(session)
        .map(|c| c.scope.clone())
        .ok_or("Imágenes desactivadas o en modo de solo lectura.".into())
}
#[command]
pub async fn images_check(core: Core, profile: Profile) -> Result<Value> {
    let root = base(&core)?;
    tokio::time::timeout(Duration::from_secs(30), async {
        codex::Client::launch(&profile, &root, &core.host().version()).await?.check().await
    })
    .await
    .map_err(|_| "Codex no respondió a la comprobación.")?
}
#[command]
pub fn images_jobs(core: &Core, session: String) -> Result<Vec<Job>> {
    Ok(core
        .images()
        .lock()?
        .chats
        .get(&session)
        .map(|c| c.jobs.iter().cloned().collect())
        .unwrap_or_default())
}
#[command]
pub async fn images_library(core: Core, session: String) -> Result<Vec<Photo>> {
    let dir = library::project_dir(&base(&core)?, &scope_for(&core, &session)?.cwd);
    crate::runtime::blocking(move || library::list(&dir)).await
}
#[command]
pub async fn images_import(core: Core, session: String, item: Value) -> Result<Photo> {
    let mut scope = scope_for(&core, &session)?;
    if scope.provider != "codex" {
        return Err("Solo Codex entrega imágenes nativas.".into());
    }
    let dir = library::project_dir(&base(&core)?, &scope.cwd);
    scope.profile.config_dir = scope.native_home;
    let (photo, fresh) = crate::runtime::blocking(move || {
        let id = native(item["id"].as_str().ok_or("Imagen sin identificador.")?);
        if let Some(photo) = library::get(&dir, &id) {
            return Ok((photo, false));
        }
        let data = library::extract(&item, &scope.profile, &scope.cwd)?;
        library::store(
            &dir,
            &id,
            item["revisedPrompt"].as_str().unwrap_or_default(),
            item["transparentBackground"] == true,
            None,
            &data,
        )
        .map(|photo| (photo, true))
    })
    .await?;
    if fresh {
        changed(&core, &session);
    }
    Ok(photo)
}
fn native(item: &str) -> String {
    library::key(&format!("native:{item}"))
}
// The engine imports a native image when it arrives. The window only looks for it.
#[command]
pub async fn images_native(core: Core, session: String, id: String) -> Result<Option<Photo>> {
    let dir = library::project_dir(&base(&core)?, &scope_for(&core, &session)?.cwd);
    crate::runtime::blocking(move || Ok(library::get(&dir, &native(&id)))).await
}
fn queue(core: &Core, inner: &mut Inner, session: &str, id: &str) -> Result<()> {
    let chat = inner.chats.get_mut(session).ok_or("Chat cerrado.")?;
    let job = chat
        .jobs
        .iter_mut()
        .find(|j| j.id == id)
        .ok_or("Solicitud desconocida.")?;
    if job.status != "approval" {
        return Err("La solicitud ya fue atendida.".into());
    }
    let worker = inner.worker.get_or_insert_with(|| {
        let (tx, rx) = mpsc::channel(24);
        crate::runtime::spawn(run(core.downgrade(), rx));
        tx
    });
    if worker
        .try_send(Work {
            session: session.into(),
            id: id.into(),
            scope: chat.scope.clone(),
            cancel: job.cancel.subscribe(),
        })
        .is_err()
    {
        job.status = "failed";
        job.inline = None;
        job.error = Some("La cola de imágenes está llena.".into());
        return Err("La cola de imágenes está llena.".into());
    }
    job.status = "queued";
    Ok(())
}
fn submit(core: &Core, session: &str, req: Request, direct: bool) -> Result<String> {
    let state = core.images();
    let mut inner = state.lock()?;
    let chat = inner
        .chats
        .get_mut(session)
        .ok_or("Imágenes desactivadas en este chat.")?;
    let (id, enqueue) = prepare(chat, req, direct)?;
    let queued = if enqueue {
        queue(core, &mut inner, session, &id)
    } else {
        Ok(())
    };
    drop(inner);
    changed(core, session);
    queued?;
    Ok(id)
}
// Agent requests never carry approval. A retransmission only reads its original ID.
fn prepare(chat: &mut Chat, req: Request, direct: bool) -> Result<(String, bool)> {
    if let Some(job) = chat.jobs.iter().find(|j| j.request_id == req.request_id) {
        return Ok((job.id.clone(), false));
    }
    if chat.retired.contains(&req.request_id) {
        return Err("Esta solicitud ya se atendió. Consulta la biblioteca del proyecto.".into());
    }
    let prompt = req.prompt.trim();
    if prompt.is_empty()
        || prompt.chars().count() > 6000
        || req.request_id.is_empty()
        || req.request_id.len() > 120
        || !(1..=chat.scope.limit).contains(&req.count)
    {
        return Err(format!(
            "Escribe un prompt de hasta 6000 caracteres y pide de 1 a {} imágenes.",
            chat.scope.limit
        ));
    }
    if chat.jobs.iter().filter(|j| j.pending()).count() >= 4 {
        return Err("Hay cuatro solicitudes pendientes en este chat.".into());
    }
    let id = random()?;
    let (cancel, _) = watch::channel(false);
    let (reference, inline) = match req.reference {
        Some(s) if direct && s.starts_with("data:image/") && s.len() < 28 * 1024 * 1024 => {
            (None, Some(s))
        }
        Some(s) if s.len() <= 4096 && !s.starts_with("data:") => (Some(s), None),
        Some(_) => return Err("Referencia de imagen inválida.".into()),
        None => (None, None),
    };
    if chat.jobs.len() >= 32 {
        if let Some(index) = chat.jobs.iter().position(|j| !j.pending()) {
            if let Some(old) = chat.jobs.remove(index) {
                chat.retired.insert(old.request_id);
            }
        }
    }
    chat.jobs.push_back(Job {
        id: id.clone(),
        prompt: prompt.into(),
        count: req.count,
        reference,
        inline,
        request_id: req.request_id,
        transparent: req.transparent,
        photos: vec![],
        status: "approval",
        error: None,
        cancel,
    });
    Ok((id, direct || chat.access != Access::Confirm))
}
#[command]
pub fn images_create(core: Core, session: String, request: Request) -> Result<String> {
    submit(&core, &session, request, true)
}
#[command]
pub fn images_decide(core: Core, session: String, id: String, approve: bool) -> Result<()> {
    let state = core.images();
    let mut inner = state.lock()?;
    if approve {
        if let Err(error) = queue(&core, &mut inner, &session, &id) {
            drop(inner);
            changed(&core, &session);
            return Err(error);
        }
        if let Some(chat) = inner.chats.get_mut(&session) {
            chat.remember_approval();
        }
    } else {
        inner
            .chats
            .get_mut(&session)
            .and_then(|c| c.jobs.iter_mut().find(|j| j.id == id))
            .ok_or("Solicitud desconocida.")?
            .stop();
    }
    drop(inner);
    changed(&core, &session);
    Ok(())
}
fn update<T>(core: &Core, work: &Work, f: impl FnOnce(&mut Job) -> T) -> Option<T> {
    let state = core.images();
    let mut inner = state.lock().ok()?;
    let job = inner
        .chats
        .get_mut(&work.session)?
        .jobs
        .iter_mut()
        .find(|j| j.id == work.id && j.pending())?;
    let output = f(job);
    drop(inner);
    changed(core, &work.session);
    Some(output)
}
async fn run(core: WeakCore, mut queue: mpsc::Receiver<Work>) {
    let mut client: Option<codex::Client> = None;
    loop {
        let work = match tokio::time::timeout(Duration::from_secs(120), queue.recv()).await {
            Ok(Some(work)) => work,
            Ok(None) => return,
            Err(_) => {
                client = None;
                continue;
            }
        };
        let Some(core) = core.upgrade() else { return };
        let Some(job) = update(&core, &work, |j| {
            j.status = "running";
            let job = j.clone();
            j.inline = None;
            job
        }) else {
            continue;
        };
        let mut cancel = work.cancel.clone();
        let result = tokio::select! {
            biased;
            _=cancel.wait_for(|v|*v)=>Err("Generación cancelada.".into()),
            result=tokio::time::timeout(Duration::from_secs(600*job.count as u64),process(&core,&work,job,&mut client))=>result.unwrap_or(Err("Codex tardó demasiado. No se repetirá automáticamente.".into()))
        };
        if result.is_err() {
            if let Some(mut old) = client.take() {
                old.interrupt().await;
            }
        }
        update(&core, &work, |j| {
            j.status = if result.is_ok() {
                "completed"
            } else {
                "failed"
            };
            j.error = result.err();
        });
    }
}
async fn process(
    core: &Core,
    work: &Work,
    job: Job,
    client: &mut Option<codex::Client>,
) -> Result<()> {
    let root = base(core)?;
    let cwd = work.scope.cwd.clone();
    let dir = library::project_dir(&root, &cwd);
    let reference = if let Some(source) = job.inline.or(job.reference.clone()) {
        let folder = dir.clone();
        Some(crate::runtime::blocking(move || library::reference(&source, &cwd, &folder, true)).await?)
    } else {
        None
    };
    if client
        .as_ref()
        .is_none_or(|c| c.profile != work.scope.profile)
    {
        *client = Some(codex::Client::launch(&work.scope.profile, &root, &core.host().version()).await?);
    }
    let client = client.as_mut().ok_or("No se pudo iniciar Codex.")?;
    for index in 0..job.count {
        if *work.cancel.borrow() {
            return Err("Solicitud cancelada.".into());
        }
        let bytes = client
            .generate(&job.prompt, reference.as_deref(), job.transparent)
            .await?;
        let id = library::key(&format!("{}:{index}", job.id));
        let folder = dir.clone();
        let prompt = job.prompt.clone();
        let source = job.reference.clone();
        let photo = crate::runtime::blocking(move || {
            library::store(&folder, &id, &prompt, job.transparent, source, &bytes)
        })
        .await?;
        update(core, work, |j| j.photos.push(photo)).ok_or("Se cerró el chat.")?;
    }
    Ok(())
}
