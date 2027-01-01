//! El cliente: `client.call(GetStatus {}).await` devuelve un `ServerStatus`.
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use tokio::io::{AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::timeout;

use crate::lines::{encode, Lines};
use crate::local::{self, Stream};
use crate::{Call, Hello, Notice, Push, Reply, Request, Topic, Watch, Welcome, PROTOCOL};

/// Lo que se espera por una respuesta si no se dice otra cosa.
pub const LIMIT: Duration = Duration::from_secs(10);
const HELLO_LIMIT: Duration = Duration::from_secs(5);
/// Lo que puede ocupar un mensaje del servidor: una conversación larga entera, con sus imágenes.
const MAX_REPLY: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotRunning,
    /// El servidor habla otra versión del protocolo; lleva la del programa.
    Version(String),
    /// El servidor contestó que no, y por qué.
    Refused(String),
    TimedOut,
    Closed,
    Broken(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str("No hay ningún servidor de Trex en marcha."),
            Self::Version(server) => write!(f, "El servidor en marcha es la versión {server} y no se entiende con esta, la {}.", env!("CARGO_PKG_VERSION")),
            Self::Refused(reason) => f.write_str(reason),
            Self::TimedOut => f.write_str("El servidor no ha contestado a tiempo."),
            Self::Closed => f.write_str("Se ha cortado la conexión con el servidor."),
            Self::Broken(detail) => write!(f, "No se pudo hablar con el servidor: {detail}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Self::NotRunning,
            io::ErrorKind::PermissionDenied => Self::Broken("lo arrancó otra persona o con más permisos.".into()),
            _ => Self::Broken(error.to_string()),
        }
    }
}

type Answer = Result<Value, String>;

/// Una conexión con el servidor. Copiarla es barato y todas las copias la comparten; se cierra con la última.
#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    welcome: Welcome,
    next: AtomicU64,
    out: mpsc::Sender<Vec<u8>>,
    shared: Arc<Shared>,
    reader: AbortHandle,
}

impl Drop for Inner {
    fn drop(&mut self) { self.reader.abort(); }
}

/// Lo que comparten quien pide y quien lee.
struct Shared {
    /// Quién espera cada respuesta. `None` cuando la conexión ya se cortó.
    waiting: Mutex<Option<HashMap<u64, oneshot::Sender<Answer>>>>,
    notices: Mutex<Option<mpsc::UnboundedSender<Notice>>>,
    pushes: Mutex<Option<mpsc::UnboundedSender<Push>>>,
    /// La conexión se cortó.
    ended: watch::Sender<bool>,
}

impl Client {
    /// Conecta con el servidor de esa carpeta de datos.
    pub async fn connect(data_dir: &Path) -> Result<Self, Error> {
        let client = Self::connect_any(data_dir).await?;
        if client.0.welcome.protocol == PROTOCOL { Ok(client) } else { Err(Error::Version(client.0.welcome.version.clone())) }
    }

    /// Como [`Client::connect`], pero también con un servidor de otra versión. Sirve para pararlo
    /// después de actualizar el programa.
    pub async fn connect_any(data_dir: &Path) -> Result<Self, Error> {
        let stream = timeout(HELLO_LIMIT, local::connect(data_dir)).await.map_err(|_| Error::TimedOut)??;
        Self::over(stream).await
    }

    /// Un cliente sobre cualquier conexión, por ejemplo un túnel de SSH.
    pub async fn over(stream: Stream) -> Result<Self, Error> {
        let (read, write) = tokio::io::split(stream);
        let (out, queue) = mpsc::channel(16);
        let shared = Arc::new(Shared { waiting: Mutex::new(Some(HashMap::new())), notices: Mutex::new(None), pushes: Mutex::new(None), ended: watch::channel(false).0 });
        tokio::spawn(write_lines(write, queue));
        let reader = tokio::spawn(read_lines(Lines::new(read, MAX_REPLY), shared.clone())).abort_handle();
        let mut inner = Inner { welcome: Welcome { protocol: 0, version: String::new() }, next: AtomicU64::new(1), out, shared, reader };
        let hello = Hello { protocol: PROTOCOL, client: concat!("trex ", env!("CARGO_PKG_VERSION")).into() };
        inner.welcome = inner.call(hello, HELLO_LIMIT).await?;
        Ok(Self(Arc::new(inner)))
    }

    pub fn server(&self) -> &Welcome { &self.0.welcome }

    pub async fn call<C: Call>(&self, call: C) -> Result<C::Answer, Error> { self.0.call(call, LIMIT).await }

    /// Con otro límite, para lo que tarda más.
    pub async fn call_within<C: Call>(&self, call: C, limit: Duration) -> Result<C::Answer, Error> { self.0.call(call, limit).await }

    /// La misma petición sin su tipo, para quien solo la reenvía.
    pub async fn forward(&self, method: &str, params: Value, limit: Duration) -> Result<Value, Error> { self.0.request(method, params, limit).await }

    /// Como [`Client::forward`] en dos pasos: al volver ya está de camino, y lo que devuelve espera la respuesta.
    /// Así quien manda varias seguidas conserva su orden sin esperar a cada una.
    pub async fn post(&self, method: &str, params: Value, limit: Duration) -> Result<impl Future<Output = Result<Value, Error>> + Send + 'static, Error> {
        self.0.post(method, params, limit).await
    }

    /// Lo que el servidor mande por su cuenta desde ahora ([`Push`]), en orden. Solo lo recibe el último que
    /// lo pide. El canal se cierra cuando se corta la conexión.
    pub fn pushes(&self) -> mpsc::UnboundedReceiver<Push> {
        let (to, pushes) = mpsc::unbounded_channel();
        // Con la conexión ya cortada nadie va a cerrarlo: nace cerrado.
        if lock(&self.0.shared.waiting).is_some() { *lock(&self.0.shared.pushes) = Some(to); }
        pushes
    }

    /// Espera a que se corte la conexión.
    pub async fn closed(&self) { let _ = self.0.shared.ended.subscribe().wait_for(|ended| *ended).await; }

    /// Se apunta a los avisos de esos temas. El canal se cierra cuando se corta la conexión.
    pub async fn watch(&self, topics: &[Topic]) -> Result<mpsc::UnboundedReceiver<Notice>, Error> {
        let (to, notices) = mpsc::unbounded_channel();
        *lock(&self.0.shared.notices) = Some(to);
        self.call(Watch { topics: topics.to_vec() }).await?;
        Ok(notices)
    }
}

impl Inner {
    async fn call<C: Call>(&self, call: C, limit: Duration) -> Result<C::Answer, Error> {
        let broken = |error: serde_json::Error| Error::Broken(format!("{}: {error}", C::METHOD));
        let answer = self.request(C::METHOD, serde_json::to_value(call).map_err(broken)?, limit).await?;
        serde_json::from_value(answer).map_err(broken)
    }

    async fn request(&self, method: &str, params: Value, limit: Duration) -> Result<Value, Error> {
        self.post(method, params, limit).await?.await
    }

    async fn post(&self, method: &str, params: Value, limit: Duration) -> Result<impl Future<Output = Result<Value, Error>> + Send + 'static, Error> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let line = encode(&Request { id, method: method.into(), params }).map_err(|error| Error::Broken(format!("{method}: {error}")))?;
        let (reply, answer) = oneshot::channel();
        lock(&self.shared.waiting).as_mut().ok_or(Error::Closed)?.insert(id, reply);
        // Una respuesta que ya nadie espera (se agotó el tiempo o se abandonó la llamada) no se guarda.
        let forget = Forget(self.shared.clone(), id);
        timeout(limit, self.out.send(line)).await.map_err(|_| Error::TimedOut)?.map_err(|_| Error::Closed)?;
        Ok(async move {
            let _forget = forget;
            timeout(limit, answer).await.map_err(|_| Error::TimedOut)?.map_err(|_| Error::Closed)?.map_err(Error::Refused)
        })
    }
}

struct Forget(Arc<Shared>, u64);

impl Drop for Forget {
    fn drop(&mut self) {
        if let Some(waiting) = lock(&self.0.waiting).as_mut() { waiting.remove(&self.1); }
    }
}

pub(crate) async fn write_lines(mut to: WriteHalf<Stream>, mut queue: mpsc::Receiver<Vec<u8>>) {
    while let Some(line) = queue.recv().await {
        if to.write_all(&line).await.is_err() { return; }
    }
    let _ = to.shutdown().await;
}

async fn read_lines(mut lines: Lines<ReadHalf<Stream>>, shared: Arc<Shared>) {
    while let Ok(Some(line)) = lines.next().await {
        let Ok(message) = serde_json::from_slice::<Value>(&line) else { break };
        if let Ok(notice) = Notice::deserialize(&message) {
            if let Some(to) = lock(&shared.notices).as_ref() { let _ = to.send(notice); }
            continue;
        }
        if message.get("push").is_some() {
            if let (Ok(push), Some(to)) = (Push::deserialize(message), lock(&shared.pushes).as_ref()) { let _ = to.send(push); }
            continue;
        }
        // Lo que no se reconoce lo manda un servidor más nuevo: no es para este cliente.
        let Ok(reply) = Reply::deserialize(message) else { continue };
        let (id, answer) = match reply {
            Reply::Done { id, result } => (id, Ok(result)),
            Reply::Failed { id, error } => (id, Err(error)),
        };
        let waiting = lock(&shared.waiting).as_mut().and_then(|waiting| waiting.remove(&id));
        if let Some(waiting) = waiting { let _ = waiting.send(answer); }
    }
    // Al soltar los canales, quien esperaba sabe que se cortó.
    *lock(&shared.waiting) = None;
    *lock(&shared.notices) = None;
    *lock(&shared.pushes) = None;
    shared.ended.send_replace(true);
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }
