//! Lo que piden los chats y tiene que hacer la ventana de Trex mientras está abierta.
//!
//! El navegador y los móviles son de quien está a cargo: solo uno puede escuchar en cada puerto.
//! [`Relay`] es el [`Backend`] del motor: casi todo se lo pide al núcleo de este programa y eso otro, a la
//! ventana si la hay. Si se cierra a media petición, contesta el núcleo de aquí.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;
use trex_core::browser_bridge::BridgeGrant;
use trex_core::Core;
use trex_engine::backend::BoxFuture;
use trex_engine::{AgentEvent, Backend, Failure};
use trex_protocol::server::Link;
use trex_protocol::{Ask, ASK};

use crate::host::CoreBackend;

/// Lo que se espera a la ventana. Lo que se le pide no depende de la persona ni de la red.
const PATIENCE: Duration = Duration::from_secs(30);

const WINDOW: [&str; 11] = [
    "browser_bridge_status", "browser_bridge_mcp_session", "browser_bridge_mcp_stdio", "browser_bridge_end_session", "browser_bridge_set_mode",
    "remote_status", "remote_configure", "remote_pairing_start", "remote_pairing_cancel", "remote_revoke", "remote_notify",
];

type Reply = Result<Value, Value>;

pub struct Relay(Arc<Inner>);

struct Inner {
    own: CoreBackend,
    window: Mutex<Option<Link>>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    next: AtomicU64,
    /// El acceso al navegador de cada chat, para que siga valiendo cuando cambie quién lo atiende.
    grants: Mutex<HashMap<String, BridgeGrant>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

impl Relay {
    pub fn new(core: Core) -> Arc<Self> {
        Arc::new(Self(Arc::new(Inner { own: CoreBackend(core), window: Mutex::default(), waiting: Mutex::default(), next: AtomicU64::new(1), grants: Mutex::default() })))
    }

    pub fn attach(&self, window: Link) { *lock(&self.0.window) = Some(window); }
    pub fn detach(&self) { *lock(&self.0.window) = None; }

    pub fn grants(&self) -> Vec<BridgeGrant> { lock(&self.0.grants).values().cloned().collect() }

    /// La ventana contestó a un [`Ask`].
    pub fn answered(&self, id: u64, reply: Reply) { if let Some(waiting) = lock(&self.0.waiting).remove(&id) { let _ = waiting.send(reply); } }
}

impl Inner {
    async fn call(&self, command: String, args: Value) -> Result<Value, Failure> {
        let window = if WINDOW.contains(&&*command) { lock(&self.window).clone() } else { None };
        let answer = match window {
            Some(window) => match self.ask(&window, &command, &args).await {
                Some(answer) => answer.map_err(Failure),
                None => self.own.call(&command, args.clone()).await,
            },
            None => self.own.call(&command, args.clone()).await,
        };
        if let Ok(answer) = &answer { self.remember(&command, &args, answer); }
        answer
    }

    /// `None` si la ventana se fue sin contestar.
    async fn ask(&self, window: &Link, command: &str, args: &Value) -> Option<Reply> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = oneshot::channel();
        lock(&self.waiting).insert(id, reply);
        let answer = async {
            if !window.push(ASK, Ask { id, command: command.into(), args: args.clone() }).await { return None; }
            tokio::select! { answer = answer => answer.ok(), () = window.closed() => None }
        };
        let answer = tokio::time::timeout(PATIENCE, answer).await.unwrap_or_else(|_| Some(Err(json!("Trex no contestó a tiempo."))));
        lock(&self.waiting).remove(&id);
        answer
    }

    fn remember(&self, command: &str, args: &Value, answer: &Value) {
        let text = |value: &Value| value.as_str().map(String::from);
        let Some(session) = text(&args["session"]) else { return };
        let mut grants = lock(&self.grants);
        match command {
            "browser_bridge_mcp_session" | "browser_bridge_mcp_stdio" => if let (Some(token), Some(mode)) = (text(&answer["token"]), text(&args["mode"])) {
                grants.insert(session.clone(), BridgeGrant { session, token, mode, label: text(&args["label"]), cwd: text(&args["cwd"]) });
            },
            "browser_bridge_set_mode" => if let (Some(grant), Some(mode)) = (grants.get_mut(&session), text(&args["mode"])) { grant.mode = mode; },
            "browser_bridge_end_session" => { grants.remove(&session); }
            _ => {}
        }
    }
}

impl Backend for Relay {
    fn call(&self, command: &str, args: Value) -> BoxFuture<Result<Value, Failure>> {
        // Lo que es de aquí empieza al llamarlo y no al esperarlo: el orden es el de las llamadas.
        if !WINDOW.contains(&command) { return self.0.own.call(command, args); }
        let (inner, command) = (self.0.clone(), command.to_string());
        Box::pin(async move { inner.call(command, args).await })
    }

    fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> { self.0.own.spawn_agent(request, events) }
    fn now(&self) -> u64 { self.0.own.now() }
    fn uuid(&self) -> String { self.0.own.uuid() }
}
