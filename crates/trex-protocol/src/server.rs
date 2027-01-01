//! El lado del servidor: acepta conexiones, reparte sus peticiones y avisa de los cambios.
//!
//! Lo que hace cada petición no se sabe aquí: lo pone quien cumple [`Service`].
use std::future::Future;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Waker};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::io::ReadHalf;
use tokio::sync::{broadcast, mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

use crate::client::write_lines;
use crate::lines::{encode, Lines};
use crate::local::{Listener, Stream};
use crate::{Call, Hello, Notice, Reply, Request, Stop, Topic, Watch, Welcome, PROTOCOL};

/// Lo que puede ocupar una petición: un mensaje con varias fotos. Algo mayor es un error o un abuso.
const MAX_REQUEST: usize = 96 * 1024 * 1024;
/// Hasta que saluda, nadie necesita mandar nada largo.
const MAX_HELLO: usize = 64 * 1024;
/// Peticiones de una misma conexión que se atienden a la vez. Las demás esperan en su socket. Mandar un
/// mensaje puede tardar lo que tarde en arrancar su asistente, y mientras tanto hay que poder pararlo.
const AT_ONCE: usize = 256;
/// Mensajes que esperan a salir. Con más, quien los produce espera.
const OUTBOX: usize = 32;
/// Al parar, lo que se espera a que salgan las últimas respuestas.
const FAREWELL: Duration = Duration::from_secs(1);

/// Quien sabe contestar.
pub trait Service: Send + Sync + 'static {
    fn version(&self) -> String;
    /// Por aquí llega qué ha cambiado.
    fn notices(&self) -> broadcast::Receiver<Topic>;
    /// `link` es la conexión que lo pide, para lo que dura más que una respuesta.
    fn call(&self, link: Link, method: &str, params: Value) -> impl Future<Output = Result<Value, String>> + Send;
}

/// Una conexión abierta. Guardarla no la mantiene abierta.
#[derive(Clone)]
pub struct Link {
    id: u64,
    out: mpsc::WeakSender<Vec<u8>>,
    open: watch::Receiver<()>,
}

impl Link {
    /// Una conexión que ya se cerró, para llamar a un [`Service`] sin socket.
    pub fn nobody() -> Self { Self { id: 0, out: mpsc::channel(1).0.downgrade(), open: watch::channel(()).1 } }

    pub fn id(&self) -> u64 { self.id }

    /// Manda datos por su cuenta. Espera si la conexión no da abasto; `false` si ya se cerró.
    pub async fn push(&self, what: &str, data: impl Serialize) -> bool {
        #[derive(Serialize)]
        struct Push<'a, T> { push: &'a str, data: T }
        let Some(out) = self.out.upgrade() else { return false };
        let Ok(line) = encode(&Push { push: what, data }) else { return false };
        let mut open = self.open.clone();
        tokio::select! {
            sent = out.send(line) => sent.is_ok(),
            _ = open.changed() => false,
        }
    }

    pub fn is_open(&self) -> bool { self.open.has_changed().is_ok() }

    /// Espera a que se cierre, por lo que sea.
    pub async fn closed(&self) { let mut open = self.open.clone(); while open.changed().await.is_ok() {} }
}

/// Atiende hasta que alguien pide [`Stop`] y el servicio lo acepta. Abandonarlo cierra todas las conexiones.
pub async fn serve<S: Service>(mut listener: Listener, service: Arc<S>) {
    let (stop, mut stopped) = watch::channel(false);
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(stream) => { connections.spawn(attend(stream, service.clone(), stop.clone())); }
                // Suele ser que no quedan descriptores: se pasa solo cuando alguien se va.
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            },
            Some(_) = connections.join_next() => {}
            () = asked_to_stop(&mut stopped) => break,
        }
    }
    // Quien pregunte desde ahora sabe que ya no hay servidor.
    drop(listener);
    let _ = tokio::time::timeout(FAREWELL, async { while connections.join_next().await.is_some() {} }).await;
}

async fn asked_to_stop(stopped: &mut watch::Receiver<bool>) { let _ = stopped.wait_for(|stop| *stop).await; }

async fn attend<S: Service>(stream: Stream, service: Arc<S>, stop: watch::Sender<bool>) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let (read, write) = tokio::io::split(stream);
    let (out, queue) = mpsc::channel(OUTBOX);
    let writer = tokio::spawn(write_lines(write, queue));
    // Al soltar `alive`, quien guarde la conexión sabe que terminó.
    let (alive, open) = watch::channel(());
    let link = Link { id: NEXT.fetch_add(1, Ordering::Relaxed), out: out.downgrade(), open };
    // Un error aquí es una conexión cortada o un mensaje corrupto: en los dos casos se cierra y ya está.
    let _ = converse(Lines::new(read, MAX_HELLO), out, link, service, stop).await;
    drop(alive);
    let _ = writer.await;
}

async fn converse<S: Service>(
    mut lines: Lines<ReadHalf<Stream>>, out: mpsc::Sender<Vec<u8>>, link: Link, service: Arc<S>, stop: watch::Sender<bool>,
) -> io::Result<()> {
    let Some(line) = lines.next().await? else { return Ok(()) };
    let request = parse(&line, &out).await?;
    if request.method != Hello::METHOD {
        return send(&out, &Reply::Failed { id: request.id, error: "Falta el saludo.".into() }).await;
    }
    let welcome = Welcome { protocol: PROTOCOL, version: service.version() };
    send(&out, &Reply::Done { id: request.id, result: serde_json::to_value(welcome)? }).await?;
    lines.allow(MAX_REQUEST);

    let mut stopped = stop.subscribe();
    let mut notices = service.notices();
    let (mut watching, mut changed) = (Vec::<Topic>::new(), Vec::<Topic>::new());
    let room = Arc::new(Semaphore::new(AT_ONCE));
    // Si quien pidió parar se va antes de que ocurra, deja de esperarse.
    let mut stops = JoinSet::new();
    loop {
        tokio::select! {
            (permit, line) = next_request(&room, &mut lines) => {
                let Some(line) = line? else { return Ok(()) };
                let request = parse(&line, &out).await?;
                if request.method == Watch::METHOD {
                    let reply = match serde_json::from_value::<Watch>(request.params) {
                        Ok(call) => {
                            (watching, notices) = (call.topics, service.notices());
                            Reply::Done { id: request.id, result: Value::Null }
                        }
                        Err(error) => Reply::Failed { id: request.id, error: format!("Petición watch no válida: {error}") },
                    };
                    send(&out, &reply).await?;
                } else if request.method == Stop::METHOD {
                    stops.spawn(answer(request, service.clone(), link.clone(), out.clone(), permit, Some(stop.clone())));
                } else {
                    in_order(answer(request, service.clone(), link.clone(), out.clone(), permit, None));
                }
            }
            topic = notices.recv() => match topic {
                Ok(topic) => if watching.contains(&topic) && !changed.contains(&topic) { changed.push(topic) },
                // Se perdió alguno: puede haber cambiado cualquiera.
                Err(broadcast::error::RecvError::Lagged(_)) => changed.clone_from(&watching),
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            },
            // Una ráfaga de cambios del mismo tema, mientras el cliente no da abasto, es un solo aviso.
            slot = out.reserve(), if !changed.is_empty() => {
                slot.map_err(|_| io::ErrorKind::BrokenPipe)?.send(encode(&Notice { notice: changed.remove(0) })?);
            }
            () = asked_to_stop(&mut stopped) => return Ok(()),
        }
    }
}

/// Atiende sin hacer esperar a las siguientes. El primer paso se da aquí: lo que una petición hace antes de
/// esperar a nada ocurre en el orden en que llegaron, y así un mensaje no adelanta al cambio de permisos que se
/// pidió antes que él. Se termina aunque quien la pidió cierre su pantalla: activar algo no puede quedar a medias.
fn in_order(work: impl Future<Output = ()> + Send + 'static) {
    let mut work = Box::pin(work);
    // La tarea vuelve a preguntar nada más nacer: no hace falta que nadie la despierte de este primer paso.
    if work.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending() { tokio::spawn(work); }
}

/// Con sitio para atenderla, la petición siguiente. Se puede abandonar a medias.
async fn next_request(room: &Arc<Semaphore>, lines: &mut Lines<ReadHalf<Stream>>) -> (Option<OwnedSemaphorePermit>, io::Result<Option<Vec<u8>>>) {
    let permit = room.clone().acquire_owned().await.ok();
    (permit, lines.next().await)
}

async fn answer<S: Service>(
    request: Request, service: Arc<S>, link: Link, out: mpsc::Sender<Vec<u8>>, _permit: Option<OwnedSemaphorePermit>, stop: Option<watch::Sender<bool>>,
) {
    let id = request.id;
    let (reply, done) = match service.call(link, &request.method, request.params).await {
        Ok(result) => (Reply::Done { id, result }, true),
        Err(error) => (Reply::Failed { id, error }, false),
    };
    let _ = send(&out, &reply).await;
    if let Some(stop) = stop.filter(|_| done) { let _ = stop.send(true); }
}

/// Lo que no es una petición no tiene arreglo: se dice por qué y se cierra.
async fn parse(line: &[u8], out: &mpsc::Sender<Vec<u8>>) -> io::Result<Request> {
    match serde_json::from_slice(line) {
        Ok(request) => Ok(request),
        Err(error) => {
            send(out, &Reply::Failed { id: 0, error: format!("Mensaje no válido: {error}") }).await?;
            Err(error.into())
        }
    }
}

async fn send(out: &mpsc::Sender<Vec<u8>>, reply: &Reply) -> io::Result<()> {
    out.send(encode(reply)?).await.map_err(|_| io::ErrorKind::BrokenPipe.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, Error};
    use crate::{GetLog, GetStatus, Push, RevokeDevice, ServerStatus};
    use serde_json::json;
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Default)]
    struct Links(std::sync::Mutex<Vec<Link>>);
    struct Fake { topics: broadcast::Sender<Topic>, stops: AtomicU32, links: Links, order: std::sync::Mutex<Vec<u64>> }

    impl Service for Fake {
        fn version(&self) -> String { "9.9.9".into() }
        fn notices(&self) -> broadcast::Receiver<Topic> { self.topics.subscribe() }
        async fn call(&self, link: Link, method: &str, params: Value) -> Result<Value, String> {
            match method {
                "assistants" => { self.links.0.lock().unwrap().push(link); Ok(json!([])) }
                "status" => Ok(json!(ServerStatus { host: "pi".into(), ..Default::default() })),
                "device.revoke" => Err(format!("No existe {}.", params["id"])),
                "log" => std::future::pending().await,
                "chat.act" => {
                    self.order.lock().unwrap().push(params["n"].as_u64().unwrap());
                    tokio::task::yield_now().await;
                    Ok(params["n"].clone())
                }
                "stop" if params["wait"] == true => { self.stops.fetch_add(1, Ordering::SeqCst); std::future::pending().await }
                "stop" => Ok(Value::Null),
                other => Err(format!("¿{other}?")),
            }
        }
    }

    async fn start(dir: &Path) -> (Arc<Fake>, tokio::task::JoinHandle<()>) {
        let fake = Arc::new(Fake { topics: broadcast::channel(4).0, stops: AtomicU32::new(0), links: Links::default(), order: Default::default() });
        let listener = Listener::bind(dir).await.unwrap();
        (fake.clone(), tokio::spawn(serve(listener, fake)))
    }

    #[tokio::test]
    async fn typed_calls_get_typed_answers() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Client::connect(dir.path()).await.err(), Some(Error::NotRunning));
        let _server = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        assert_eq!((client.server().protocol, client.server().version.as_str()), (PROTOCOL, "9.9.9"));
        assert_eq!(client.call(GetStatus {}).await.unwrap().host, "pi");
        let refused = client.call(RevokeDevice { id: "x".into() }).await;
        assert_eq!(refused, Err(Error::Refused("No existe \"x\".".into())), "un no del servidor no corta la conexión");
        assert_eq!(client.call(GetStatus {}).await.unwrap().host, "pi");
    }

    #[tokio::test]
    async fn a_slow_request_times_out_without_holding_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let _server = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let slow = client.call_within(GetLog { lines: 1 }, Duration::from_millis(300));
        let (slow, quick) = tokio::join!(slow, client.call(GetStatus {}));
        assert_eq!(slow.err(), Some(Error::TimedOut));
        assert_eq!(quick.unwrap().host, "pi");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn requests_start_in_the_order_they_were_sent() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, _server) = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let mut answers = Vec::new();
        for n in 0..500_u64 { answers.push(client.post("chat.act", json!({ "n": n }), Duration::from_secs(10)).await.unwrap()); }
        for (n, answer) in answers.into_iter().enumerate() { assert_eq!(answer.await, Ok(json!(n))); }
        assert_eq!(*fake.order.lock().unwrap(), (0..500).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn notices_reach_only_who_asked_for_them() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, _server) = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let mut notices = client.watch(&[Topic::Remote, Topic::Log]).await.unwrap();
        fake.topics.send(Topic::Status).unwrap();
        fake.topics.send(Topic::Remote).unwrap();
        assert_eq!(notices.recv().await, Some(Notice { notice: Topic::Remote }));
        // Más avisos de los que caben: se pierden, pero no se pierde que algo cambió.
        for _ in 0..50 { fake.topics.send(Topic::Log).unwrap(); }
        let mut seen = notices.recv().await;
        while seen != Some(Notice { notice: Topic::Log }) { seen = notices.recv().await; }
    }

    #[tokio::test]
    async fn what_the_server_sends_on_its_own_arrives_in_order_until_the_connection_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, _server) = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let mut pushes = client.pushes();
        client.call(crate::GetAssistants {}).await.unwrap();
        let link = fake.links.0.lock().unwrap().pop().unwrap();
        // Más de los que caben a la vez: el que manda espera, no se pierde ninguno.
        let sending = tokio::spawn({ let link = link.clone(); async move { for n in 0..200 { assert!(link.push("chat", n).await); } } });
        for n in 0..200 { assert_eq!(pushes.recv().await, Some(Push { push: "chat".into(), data: json!(n) })); }
        sending.await.unwrap();
        assert!(link.is_open());
        drop(client);
        tokio::time::timeout(Duration::from_secs(5), link.closed()).await.expect("no se entera de que se cerró");
        assert!(!link.is_open() && !link.push("chat", 1).await);
        assert_eq!(pushes.recv().await, None);
    }

    #[tokio::test]
    async fn a_message_with_pictures_fits_in_a_request() {
        let dir = tempfile::tempdir().unwrap();
        let _server = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let refused = client.call(RevokeDevice { id: "x".repeat(20 * 1024 * 1024) }).await;
        assert!(matches!(refused, Err(Error::Refused(reason)) if reason.len() > 20 * 1024 * 1024));
    }

    #[tokio::test]
    async fn garbage_closes_that_connection_and_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let _server = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let huge = vec![b'a'; MAX_HELLO + 2];
        for message in [&b"esto no es JSON\n"[..], b"{\"id\":1,\"method\":\"status\"}\n", b"[1]\n", b"\xff\xfe\n", &huge] {
            let mut raw = crate::local::connect(dir.path()).await.unwrap();
            let _ = raw.write_all(message).await;
            let mut rest = Vec::new();
            // Se cierre con aviso o sin él, la lectura termina: el servidor no se queda esperando.
            let _ = tokio::time::timeout(Duration::from_secs(5), raw.read_to_end(&mut rest)).await.expect("la conexión sigue abierta");
            assert!(!String::from_utf8_lossy(&rest).contains("result"), "no se atiende sin saludar");
        }
        assert_eq!(client.call(GetStatus {}).await.unwrap().host, "pi");
    }

    #[tokio::test]
    async fn stopping_answers_first_and_then_nobody_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let (_, server) = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let mut notices = client.watch(&[Topic::Status]).await.unwrap();
        assert_eq!(client.call(Stop { wait: false }).await, Ok(()));
        server.await.unwrap();
        assert_eq!(notices.recv().await, None, "quien miraba se entera");
        assert_eq!(client.call(GetStatus {}).await.err(), Some(Error::Closed));
        assert_eq!(Client::connect(dir.path()).await.err(), Some(Error::NotRunning));
    }

    #[tokio::test]
    async fn a_stop_nobody_waits_for_does_not_happen_later() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, server) = start(dir.path()).await;
        let client = Client::connect(dir.path()).await.unwrap();
        let stopping = tokio::spawn({ let client = client.clone(); async move { client.call_within(Stop { wait: true }, Duration::MAX).await } });
        while fake.stops.load(Ordering::SeqCst) == 0 { tokio::time::sleep(Duration::from_millis(5)).await; }
        stopping.abort();
        drop(client);
        // El servidor sigue y ya nadie retiene esa petición.
        let other = Client::connect(dir.path()).await.unwrap();
        assert_eq!(other.call(GetStatus {}).await.unwrap().host, "pi");
        for _ in 0..200 { if Arc::strong_count(&fake) <= 3 { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
        assert!(Arc::strong_count(&fake) <= 3, "aquí, en serve y en la conexión que queda");
        assert!(!server.is_finished());
    }
}
