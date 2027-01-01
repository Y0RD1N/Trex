//! La cola de mensajes de un chat y su entrega. De `src/messageQueue.ts` y `src/hooks/useMessageQueue.ts`.
pub mod delivery;
pub mod inbox;

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};

use crate::backend::{Backend, BoxFuture, Failure};
use crate::chat::references::image_reference;
use crate::chat::{OutgoingImage, QueuedRead};
use crate::json::{Fields, Json};
use crate::launch::{lock, wsl_path};
use crate::session::Delivery;

/// Cómo se entrega un mensaje de la cola; sin valor, espera a que alguien lo lea.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QueuedDelivery { Auto, After }

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueuedMessage {
    pub id: String,
    pub text: String,
    pub images: Vec<OutgoingImage>,
    pub previews: Vec<String>,
    pub created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<QueuedDelivery>,
}

impl From<&QueuedMessage> for QueuedRead {
    fn from(message: &QueuedMessage) -> Self { Self { id: message.id.clone(), text: message.text.clone(), previews: message.previews.clone() } }
}

/// Mensajes ya reservados para una lectura: siguen guardados hasta que se confirma el recibo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueReceipt { pub id: String, pub messages: Vec<QueuedMessage> }

/// Un envío directo reservado, pendiente de confirmar o de devolver a la cola.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueDispatch { pub id: String, pub message: QueuedMessage, pub predecessors: Vec<String> }

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueSnapshot {
    pub messages: Vec<QueuedMessage>,
    pub receipt: Option<QueueReceipt>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outbox: Vec<QueueDispatch>,
}

/// Las salas y los equipos también necesitan el espacio de nombres de las colas guardadas.
pub fn message_queue_id(id: &str) -> String { if id.starts_with("t-") { id.to_string() } else { format!("t-{id}") } }

pub const INBOX_TOOL: &str = "trex_read_messages";
pub const INBOX_SERVER: &str = "trex_inbox";
pub const INBOX_DESCRIPTION: &str = "Read user messages queued during this turn, in arrival order with images. Trex delivers them automatically when the turn ends, so call this only after a major step of long work; never poll. Apply each receipt once.";
/// Texto estable (sin datos de cada turno) para que el proveedor pueda guardar en caché el comienzo del prompt.
pub const INBOX_INSTRUCTIONS: &str = "Trex queues user messages and delivers them automatically as the next user turn. On long tasks, use trex_read_messages (trex_inbox) only after a major step if needed; never poll, recheck an empty inbox or interrupt work. Apply in arrival order, each receipt ID only once.";
/// Trex CLI ya explica trex_read_messages en su propio prompt de sistema: aquí solo lo que añade la app.
pub const TREX_INBOX_INSTRUCTIONS: &str = "Queued user messages arrive as your next turn; read them earlier only after a major step, never poll, and apply each receipt ID once.";
/// Texto que se pasa a `ChatSession::send` para seguir con la cola. Cada asistente lo cambia por los
/// mensajes reservados (una petición, sin llamar a ninguna herramienta); el texto solo se manda si no puede.
pub const INBOX_WAKE: &str = "Hay mensajes pendientes en la cola de trex. Consulta la herramienta trex_read_messages cuando estés listo para leerlos y continúa el trabajo con sus indicaciones.";

pub fn inbox_schema() -> Value { json!({ "type": "object", "properties": {}, "additionalProperties": false }) }
pub fn inbox_tool() -> Value { json!({ "name": INBOX_TOOL, "description": INBOX_DESCRIPTION, "inputSchema": inbox_schema() }) }

/// WSL arranca el puente de Windows con la interoperabilidad; sus argumentos siguen siendo rutas de Windows.
pub fn inbox_config_for_shell(config: &Json, shell: &str) -> Json {
    const COMMAND: &str = "mcp_servers.trex_inbox.command";
    let mut config = config.clone();
    if shell != "wsl" { return config; }
    if let Some(path) = wsl_path(config.text(COMMAND)) { config[COMMAND] = json!(path); }
    config
}

/// Quién lee durante un turno: el asistente con su herramienta (`Early`) o el proveedor (`Native`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadScope { Early, Native }

pub type QueueAnswer = BoxFuture<Result<QueueSnapshot, Failure>>;

/// Las colas que junta la de una sala. `command` y `args` son los de `message_queue_*`; la operación empieza al llamarla.
pub trait QueueParts: Send + Sync {
    fn run(&self, command: &'static str, args: Value) -> QueueAnswer;
}

/// La cola de un chat. Trex la guarda en disco; aquí están la última copia y el orden de las operaciones.
///
/// Cada operación empieza al llamarla, no al esperarla, y termina aunque nadie la espere: van en fila,
/// en el orden en que se pidieron, y una que falla ni borra lo que había ni detiene a las siguientes.
pub struct ChatQueue {
    backend: Arc<dyn Backend>,
    queue_id: String,
    /// Quién hace las operaciones si los mensajes no son suyos.
    parts: Option<Arc<dyn QueueParts>>,
    view: Mutex<View>,
    /// Se cierra cuando termina la última operación pedida.
    tail: Mutex<Option<oneshot::Receiver<()>>>,
    changes: watch::Sender<u64>,
}

#[derive(Default, PartialEq)]
struct View { snapshot: QueueSnapshot, ready: bool, error: Option<String> }

/// Lo que cambia entre operaciones, además del comando.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    /// Si falla, la cola no está disponible y hay que decirlo.
    Load,
    /// Quien lee no ve un recibo reservado para el turno siguiente.
    Scoped,
}

impl ChatQueue {
    pub fn new(backend: Arc<dyn Backend>, queue_id: impl Into<String>) -> Arc<Self> {
        Arc::new(Self { backend, queue_id: queue_id.into(), parts: None, view: Mutex::default(), tail: Mutex::default(), changes: watch::channel(0).0 })
    }

    /// Una cola sin mensajes propios: los de `parts`, que dice lo que hay con [`show`](Self::show).
    pub fn joined(backend: Arc<dyn Backend>, queue_id: impl Into<String>, parts: Arc<dyn QueueParts>) -> Arc<Self> {
        Arc::new(Self { backend, queue_id: queue_id.into(), parts: Some(parts), view: Mutex::default(), tail: Mutex::default(), changes: watch::channel(0).0 })
    }

    /// Lo que hay ahora en las colas que junta.
    pub fn show(&self, snapshot: QueueSnapshot, ready: bool, error: Option<String>) {
        let next = View { snapshot, ready, error };
        if *lock(&self.view) != next { self.publish(|view| *view = next); }
    }

    pub fn queue_id(&self) -> &str { &self.queue_id }
    pub fn snapshot(&self) -> QueueSnapshot { self.inspect(QueueSnapshot::clone) }
    /// Mira la cola sin copiarla, que puede llevar imágenes. `look` corre con el candado puesto: que sea breve y no use la cola.
    pub fn inspect<T>(&self, look: impl FnOnce(&QueueSnapshot) -> T) -> T { look(&lock(&self.view).snapshot) }
    /// Ya se leyó alguna vez.
    pub fn ready(&self) -> bool { lock(&self.view).ready }
    /// Espera a que se lea por primera vez: un chat recién abierto tarda un instante. `false` si falla o no llega a tiempo.
    pub async fn loaded(&self, patience: Duration) -> bool {
        let mut changes = self.changes();
        let read = async { while !self.ready() && self.error().is_none() { if changes.changed().await.is_err() { return; } } };
        let _ = tokio::time::timeout(patience, read).await;
        self.ready()
    }
    pub fn error(&self) -> Option<String> { lock(&self.view).error.clone() }
    /// Sube con cada cambio de la cola, de `ready` o de `error`.
    pub fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }

    /// Un mensaje nuevo, con su id y su hora, listo para `enqueue`.
    pub fn message(&self, text: impl Into<String>, images: Vec<OutgoingImage>, previews: Vec<String>, delivery: Option<QueuedDelivery>) -> QueuedMessage {
        QueuedMessage { id: self.backend.uuid(), text: text.into(), images, previews, created_at: self.backend.now(), delivery }
    }

    /// Lee la cola guardada. Un fallo queda en `error` hasta que otra operación salga bien.
    pub fn load(self: &Arc<Self>) -> QueueAnswer { self.run(Kind::Load, || ("list", json!({}))) }

    pub fn enqueue(self: &Arc<Self>, message: QueuedMessage) -> QueueAnswer { self.run(Kind::Plain, move || ("enqueue", json!({ "message": message }))) }

    pub fn remove(self: &Arc<Self>, id: &str) -> QueueAnswer { self.plain("remove", json!({ "messageId": id })) }

    /// Reserva los mensajes pendientes con un recibo; si ya había uno sin confirmar, devuelve ese mismo.
    pub fn read(self: &Arc<Self>, scope: Option<ReadScope>) -> QueueAnswer {
        let args = json!({ "duringTurn": scope.is_some(), "includeAuto": scope == Some(ReadScope::Native) });
        self.run(if scope.is_some() { Kind::Scoped } else { Kind::Plain }, move || ("read", args))
    }

    /// Confirma un recibo, salvo que al llegarle el turno `current` diga que quien lo pidió ya no está.
    pub fn ack(self: &Arc<Self>, id: &str, current: impl FnOnce() -> bool + Send + 'static) -> QueueAnswer {
        let args = json!({ "receiptId": id });
        self.run(Kind::Plain, move || if current() { ("ack", args) } else { ("list", json!({})) })
    }

    pub fn update(self: &Arc<Self>, id: &str, text: &str, expected_text: &str) -> QueueAnswer {
        self.plain("update", json!({ "messageId": id, "text": text, "expectedText": expected_text }))
    }

    /// Reserva un mensaje para mandarlo directamente; falla si ya no es igual que `expected`.
    pub fn claim_direct(self: &Arc<Self>, id: &str, expected: &QueuedMessage) -> QueueAnswer {
        self.plain("claim_direct", json!({ "messageId": id, "expected": expected }))
    }

    pub fn ack_direct(self: &Arc<Self>, id: &str) -> QueueAnswer { self.plain("ack_direct", json!({ "dispatchId": id })) }
    pub fn restore_direct(self: &Arc<Self>, id: &str) -> QueueAnswer { self.plain("restore_direct", json!({ "dispatchId": id })) }

    fn plain(self: &Arc<Self>, command: &'static str, args: Value) -> QueueAnswer { self.run(Kind::Plain, move || (command, args)) }

    fn run(self: &Arc<Self>, kind: Kind, operation: impl FnOnce() -> (&'static str, Value) + Send + 'static) -> QueueAnswer {
        if let Some(parts) = &self.parts { let (command, args) = operation(); return parts.run(command, args); }
        let (done, finished) = oneshot::channel::<()>();
        let previous = lock(&self.tail).replace(finished);
        let queue = self.clone();
        let task = tokio::spawn(async move {
            // Al soltarlo, termine como termine esta operación, empieza la siguiente.
            let _done = done;
            if let Some(previous) = previous { let _ = previous.await; }
            let (command, args) = operation();
            let result = queue.apply(kind, command, args).await;
            if let (Kind::Load, Err(reason)) = (kind, &result) { queue.publish(|view| view.error = Some(reason.to_string())); }
            result
        });
        Box::pin(async move { task.await.unwrap_or_else(|error| Err(Failure::from(error.to_string()))) })
    }

    async fn apply(&self, kind: Kind, command: &str, args: Value) -> Result<QueueSnapshot, Failure> {
        let snapshot = self.call(command, args).await?;
        // Una lectura durante el turno no ve el recibo reservado para el siguiente: se conserva aquí
        // el estado completo sin enseñárselo a quien lee.
        let hidden = kind == Kind::Scoped && snapshot.receipt.is_none() && lock(&self.view).snapshot.receipt.is_some();
        let visible = if hidden { self.call("list", json!({})).await? } else { snapshot.clone() };
        self.publish(|view| *view = View { snapshot: visible, ready: true, error: None });
        Ok(snapshot)
    }

    async fn call(&self, command: &str, args: Value) -> Result<QueueSnapshot, Failure> {
        let mut request = Json::from_iter([("queueId".to_string(), json!(self.queue_id))]);
        if let Value::Object(args) = args { request.extend(args); }
        let answer = self.backend.call(&format!("message_queue_{command}"), Value::Object(request)).await?;
        serde_json::from_value(answer).map_err(|error| Failure::from(error.to_string()))
    }

    fn publish(&self, change: impl FnOnce(&mut View)) {
        change(&mut lock(&self.view));
        self.changes.send_modify(|version| *version += 1);
    }
}

fn reserved(snapshot: QueueSnapshot, id: &str) -> Option<QueueDispatch> { snapshot.outbox.into_iter().find(|entry| entry.message.id == id) }

/// Manda un mensaje de la cola ahora. Se reserva antes para que una lectura no entregue lo mismo, y si no
/// se sabe si llegó se queda guardado para que alguien lo revise: nunca se repite solo.
pub async fn dispatch_queued_message<F>(queue: &Arc<ChatQueue>, message: &QueuedMessage, send: impl FnOnce(QueuedMessage) -> F,
    current: impl Fn() -> bool) -> Result<(), Failure> where F: Future<Output = Result<bool, Failure>> {
    if !current() { return Err("La conversación ya no está disponible.".into()); }
    let claimed = queue.claim_direct(&message.id, message).await?;
    let dispatch = reserved(claimed, &message.id).ok_or("El mensaje ya no está disponible para enviarlo directamente.")?;
    if !current() { return Err("El envío quedó pendiente de revisión al cerrar la conversación.".into()); }
    if !send(dispatch.message).await? {
        return Err("No se confirmó el envío directo. Revisa el historial antes de devolver el mensaje a la cola.".into());
    }
    if !current() { return Err("El envío aceptado quedó pendiente de confirmación al cerrar la conversación.".into()); }
    queue.ack_direct(&dispatch.id).await.map(|_| ())
}

/// Entrega un mensaje automático durante el turno. Solo vuelve a la cola si se rechazó claramente o el turno
/// acabó antes de escribirlo; si no se sabe, queda reservado para revisarlo a mano.
pub async fn deliver_during_turn<F>(queue: &Arc<ChatQueue>, message: &QueuedMessage, send: impl FnOnce(QueuedMessage) -> F,
    current: impl Fn() -> bool) -> Result<Delivery, Failure> where F: Future<Output = Result<Delivery, Failure>> {
    if message.delivery != Some(QueuedDelivery::Auto) || !current() { return Ok(Delivery::Defer); }
    let claimed = queue.claim_direct(&message.id, message).await?;
    let dispatch = reserved(claimed, &message.id).ok_or("No se pudo reservar el mensaje.")?;
    let result = if current() { send(dispatch.message).await? } else { Delivery::Defer };
    match result {
        Delivery::Defer => { queue.restore_direct(&dispatch.id).await?; }
        Delivery::Accepted => { queue.ack_direct(&dispatch.id).await?; }
        Delivery::Uncertain => {}
    }
    Ok(result)
}

type Shared = watch::Receiver<Option<Result<QueueSnapshot, Failure>>>;

/// Una petición que el asistente repite tiene que recibir su tanda original, nunca mensajes más nuevos.
#[derive(Default)]
pub struct InboxRequests { replies: Arc<Mutex<HashMap<String, Shared>>> }

impl InboxRequests {
    pub fn clear(&self) { lock(&self.replies).clear(); }

    /// La respuesta de la petición `key`. `work` solo se llama la primera vez, o si antes falló.
    pub fn read<F>(&self, key: &str, work: impl FnOnce() -> F) -> QueueAnswer where F: Future<Output = Result<QueueSnapshot, Failure>> + Send + 'static {
        let mut replies = lock(&self.replies);
        let mut reply = match replies.get(key) {
            Some(known) => known.clone(),
            None => {
                let (sender, reply) = watch::channel(None);
                let (work, forgotten, name) = (work(), self.replies.clone(), key.to_string());
                tokio::spawn(async move {
                    let result = work.await;
                    // Un fallo lo reciben quienes ya esperaban, pero no se recuerda.
                    if result.is_err() { lock(&forgotten).remove(&name); }
                    let _ = sender.send(Some(result));
                });
                replies.insert(key.to_string(), reply.clone());
                reply
            }
        };
        Box::pin(async move {
            let answer = reply.wait_for(Option::is_some).await.map(|answer| answer.clone());
            answer.ok().flatten().unwrap_or_else(|| Err("La lectura de la cola se interrumpió.".into()))
        })
    }
}

pub fn inbox_receipt_header(id: &str) -> String { format!("Mensajes del usuario en cola. Recibo: {id}. Procesa este recibo una sola vez.") }

/// El recibo como bloques de MCP, para Claude.
pub fn inbox_content(receipt: Option<&QueueReceipt>) -> Vec<Value> {
    let Some(receipt) = receipt.filter(|receipt| !receipt.messages.is_empty()) else {
        return vec![json!({ "type": "text", "text": "No hay mensajes pendientes en la cola." })];
    };
    let mut content = vec![json!({ "type": "text", "text": inbox_receipt_header(&receipt.id) })];
    for (index, message) in receipt.messages.iter().enumerate() {
        content.push(json!({ "type": "text", "text": format!("Mensaje {} ({}):\n{}", index + 1, message.id, message.text) }));
        content.extend(message.images.iter().map(|image| json!({ "type": "image", "data": image.data, "mimeType": image.media_type })));
    }
    content
}

/// Lo mismo con la forma de las herramientas dinámicas de Codex.
pub fn codex_inbox_content(receipt: Option<&QueueReceipt>) -> Vec<Value> {
    inbox_content(receipt).iter().map(|part| match part.text("type") {
        "text" => json!({ "type": "inputText", "text": part["text"] }),
        _ => json!({ "type": "inputImage", "imageUrl": format!("data:{};base64,{}", part.text("mimeType"), part.text("data")) }),
    }).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum InboxPart { Text { text: String }, Image { image: OutgoingImage } }

impl InboxPart { fn text(text: impl Into<String>) -> Self { Self::Text { text: text.into() } } }

/// Un recibo enviado como el siguiente turno, en vez de pedir al asistente que lo lea.
///
/// `parts` deja las imágenes de cada mensaje junto a su texto; `text` e `images` son la forma plana, para
/// quien solo admite un texto, con las imágenes numeradas de corrido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxDelivery {
    pub receipt_id: String,
    pub parts: Vec<InboxPart>,
    pub text: String,
    pub images: Vec<OutgoingImage>,
    pub display: String,
    pub previews: Vec<String>,
}

static IMAGE_REFERENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[Imagen ([0-9]{1,3})\]").expect("expresión fija"));

/// En la forma plana, «[Imagen 1]» del segundo mensaje es una imagen posterior de la tanda.
fn renumbered(text: &str, offset: usize, count: usize) -> String {
    IMAGE_REFERENCE.replace_all(text, |found: &Captures| match found[1].parse::<usize>() {
        Ok(number) if (1..=count).contains(&number) => image_reference(offset + number - 1),
        _ => found[0].to_string(),
    }).into_owned()
}

pub fn inbox_delivery(receipt: &QueueReceipt) -> InboxDelivery {
    let header = inbox_receipt_header(&receipt.id);
    let (mut parts, mut flat, mut images) = (vec![InboxPart::text(&header)], vec![header], Vec::new());
    for (index, message) in receipt.messages.iter().enumerate() {
        let (label, offset) = (format!("Mensaje {} ({}):", index + 1, message.id), images.len());
        parts.push(InboxPart::text(&label));
        for (at, image) in message.images.iter().enumerate() {
            parts.extend([InboxPart::text(image_reference(at)), InboxPart::Image { image: image.clone() }]);
        }
        if !message.text.is_empty() { parts.push(InboxPart::text(&message.text)); }
        let text = if offset > 0 { renumbered(&message.text, offset, message.images.len()) } else { message.text.clone() };
        flat.push(format!("{label}\n{text}"));
        images.extend(message.images.iter().cloned());
    }
    let shown: Vec<&str> = receipt.messages.iter().map(|message| message.text.as_str()).filter(|text| !text.is_empty()).collect();
    InboxDelivery {
        receipt_id: receipt.id.clone(),
        parts,
        text: flat.join("\n\n"),
        images,
        display: if shown.is_empty() { "Mensajes en cola".into() } else { shown.join("\n\n") },
        previews: receipt.messages.iter().flat_map(|message| message.previews.iter().cloned()).collect(),
    }
}

/// Entrega la cola pendiente como un turno. El recibo sigue guardado hasta que el asistente acepta el turno:
/// un fallo repite el mismo recibo en vez de perderlo, y una sesión sustituida no puede confirmarlo.
pub async fn deliver_inbox<F>(queue: &Arc<ChatQueue>, send: impl FnOnce(InboxDelivery) -> F, current: impl Fn() -> bool + Send + 'static,
    warn: impl FnOnce(String)) -> Result<bool, Failure> where F: Future<Output = Result<bool, Failure>> {
    let Some(receipt) = queue.read(None).await?.receipt.filter(|receipt| !receipt.messages.is_empty()) else { return Ok(true) };
    if !current() || !send(inbox_delivery(&receipt)).await? { return Ok(false); }
    if let Err(reason) = queue.ack(&receipt.id, current).await {
        warn(format!("Los mensajes se entregaron, pero la confirmación de la cola sigue pendiente: {reason}"));
    }
    Ok(true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::launch::fake::{settle, FakeBackend};
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::Notify;

    /// La cola que guarda Trex, con sus reglas: un recibo sigue vivo hasta que se confirma el suyo.
    pub(crate) struct Store { pub backend: Arc<FakeBackend>, saved: Arc<Mutex<Saved>> }

    #[derive(Default)]
    struct Saved {
        queue: QueueSnapshot, receipts: usize, dispatches: usize, active: usize, most: usize,
        failures: HashMap<String, String>, held: Option<(String, Arc<Notify>)>,
    }

    fn label(command: &str, args: &Value) -> String {
        match command {
            "enqueue" => format!("enqueue:{}", args["message"].text("id")),
            "remove" => format!("remove:{}", args.text("messageId")),
            "ack" => format!("ack:{}", args.text("receiptId")),
            _ => command.to_string(),
        }
    }

    impl Saved {
        fn apply(&mut self, command: &str, args: &Value) -> Result<(), String> {
            if let Some(reason) = self.failures.remove(command) { return Err(reason); }
            let queue = &mut self.queue;
            match command {
                "enqueue" => {
                    let message: QueuedMessage = serde_json::from_value(args["message"].clone()).unwrap();
                    if !queue.messages.iter().any(|old| old.id == message.id) { queue.messages.push(message); }
                }
                "remove" => queue.messages.retain(|message| message.id != args.text("messageId")),
                "read" => {
                    let early = args.flag("duringTurn");
                    let held = queue.receipt.as_ref().is_some_and(|receipt| receipt.messages.iter().any(|message| message.delivery == Some(QueuedDelivery::After)));
                    if queue.receipt.is_none() && !queue.messages.is_empty() {
                        self.receipts += 1;
                        queue.receipt = Some(QueueReceipt { id: format!("receipt-{}", self.receipts), messages: std::mem::take(&mut queue.messages) });
                    } else if early && held { return Err("reserved".into()); }
                }
                "ack" => if queue.receipt.as_ref().is_some_and(|receipt| receipt.id == args.text("receiptId")) { queue.receipt = None },
                "update" => {
                    let message = queue.messages.iter_mut().find(|message| message.id == args.text("messageId"));
                    message.filter(|message| message.text == args.text("expectedText")).ok_or("stale edit")?.text = args.text("text").into();
                }
                "claim_direct" => {
                    let expected: QueuedMessage = serde_json::from_value(args["expected"].clone()).unwrap();
                    let index = queue.messages.iter().position(|message| *message == expected).filter(|_| queue.outbox.is_empty());
                    let index = index.ok_or("already read or changed")?;
                    self.dispatches += 1;
                    let predecessors = queue.messages[..index].iter().map(|message| message.id.clone()).collect();
                    queue.outbox.push(QueueDispatch { id: format!("direct-{}", self.dispatches), message: queue.messages.remove(index), predecessors });
                }
                "ack_direct" => queue.outbox.retain(|entry| entry.id != args.text("dispatchId")),
                "restore_direct" => if let Some(at) = queue.outbox.iter().position(|entry| entry.id == args.text("dispatchId")) {
                    let entry = queue.outbox.remove(at);
                    let position = queue.messages.iter().rposition(|message| entry.predecessors.contains(&message.id)).map_or(0, |last| last + 1);
                    queue.messages.insert(position, entry.message);
                },
                _ => {}
            }
            Ok(())
        }
    }

    impl Store {
        pub fn new(messages: &[QueuedMessage]) -> Self {
            let saved = Arc::new(Mutex::new(Saved { queue: QueueSnapshot { messages: messages.to_vec(), ..Default::default() }, ..Default::default() }));
            let shared = saved.clone();
            let backend = FakeBackend::slow(move |command, args| {
                let (saved, command) = (shared.clone(), command.strip_prefix("message_queue_").unwrap_or(command).to_string());
                Box::pin(async move {
                    assert_eq!(args["queueId"], "t-chat");
                    let gate = {
                        let mut saved = lock(&saved);
                        saved.active += 1;
                        saved.most = saved.most.max(saved.active);
                        saved.held.take_if(|(name, _)| *name == label(&command, &args)).map(|(_, gate)| gate)
                    };
                    if let Some(gate) = gate { gate.notified().await; }
                    let mut saved = lock(&saved);
                    saved.active -= 1;
                    saved.apply(&command, &args)?;
                    Ok(json!(saved.queue))
                })
            });
            Self { backend, saved }
        }
        pub fn queue(&self) -> Arc<ChatQueue> { ChatQueue::new(self.backend.clone(), "t-chat") }
        pub fn saved(&self) -> QueueSnapshot { lock(&self.saved).queue.clone() }
        pub fn fail(&self, command: &str, reason: &str) { lock(&self.saved).failures.insert(command.into(), reason.into()); }
        /// Detiene la próxima operación `label` hasta que se avise.
        fn hold(&self, label: &str) -> Arc<Notify> {
            let gate = Arc::new(Notify::new());
            lock(&self.saved).held = Some((label.into(), gate.clone()));
            gate
        }
        pub fn calls(&self) -> Vec<String> {
            self.backend.calls().iter().map(|(command, args)| label(command.trim_start_matches("message_queue_"), args)).collect()
        }
    }

    pub(crate) fn message(id: &str) -> QueuedMessage {
        QueuedMessage { id: id.into(), text: format!("instrucción {id}"), created_at: 100, ..Default::default() }
    }
    fn png(data: &str) -> OutgoingImage { OutgoingImage { media_type: "image/png".into(), data: data.into() } }
    fn item(id: &str) -> QueuedMessage { QueuedMessage { images: vec![png("aW1hZ2U=")], previews: vec!["data:image/png;base64,aW1hZ2U=".into()], ..message(id) } }
    fn auto(id: &str) -> QueuedMessage { QueuedMessage { delivery: Some(QueuedDelivery::Auto), ..item(id) } }
    fn ids(messages: &[QueuedMessage]) -> Vec<&str> { messages.iter().map(|message| message.id.as_str()).collect() }
    fn receipt_ids(snapshot: &QueueSnapshot) -> Vec<&str> { snapshot.receipt.as_ref().map(|receipt| ids(&receipt.messages)).unwrap_or_default() }
    fn batch(id: &str, messages: Vec<QueuedMessage>) -> QueueSnapshot {
        QueueSnapshot { receipt: Some(QueueReceipt { id: id.into(), messages }), ..Default::default() }
    }
    fn failure<T: std::fmt::Debug>(result: Result<T, Failure>) -> String { result.unwrap_err().to_string() }

    #[test]
    fn room_and_team_inboxes_use_stable_queue_ids() {
        assert_eq!(message_queue_id("room-123-planner"), "t-room-123-planner");
        assert_eq!(message_queue_id("team-123-builder"), "t-team-123-builder");
        assert_eq!(message_queue_id("t-session"), "t-session");
    }

    #[test]
    fn the_wsl_bridge_starts_through_interop_with_its_windows_arguments() {
        let args = json!(["--trex-inbox-mcp", r"C:\Users\Mi PC\AppData\Local\trex", "t-queue"]);
        for command in [r"C:\Users\Mi PC\trex.exe", "C:/Users/Mi PC/trex.exe", r"\\?\C:\Users\Mi PC\trex.exe"] {
            let config = json!({ "mcp_servers.trex_inbox.command": command, "mcp_servers.trex_inbox.args": args }).as_object().unwrap().clone();
            let converted = inbox_config_for_shell(&config, "wsl");
            assert_eq!(converted["mcp_servers.trex_inbox.command"], "/mnt/c/Users/Mi PC/trex.exe");
            assert_eq!(converted["mcp_servers.trex_inbox.args"], args);
            assert_eq!(inbox_config_for_shell(&config, "pwsh"), config);
        }
        let linux = json!({ "mcp_servers.trex_inbox.command": "/opt/trex/bin/trex" }).as_object().unwrap().clone();
        assert_eq!(inbox_config_for_shell(&linux, "bash"), linux);
        assert_eq!(inbox_config_for_shell(&linux, "wsl"), linux);
    }

    #[test]
    fn a_queue_is_written_as_the_window_expects_it() {
        assert_eq!(json!(QueueSnapshot::default()), json!({ "messages": [], "receipt": null }));
        let snapshot: QueueSnapshot = serde_json::from_value(json!({ "messages": [{ "id": "a", "text": "x", "images": [], "previews": [], "createdAt": 3 }],
            "receipt": null, "outbox": [{ "id": "d", "message": { "id": "b", "text": "y", "createdAt": 4, "delivery": "auto" }, "predecessors": ["a"] }] })).unwrap();
        assert_eq!(snapshot.outbox[0].message.delivery, Some(QueuedDelivery::Auto));
        assert_eq!(json!(snapshot.messages[0]), json!({ "id": "a", "text": "x", "images": [], "previews": [], "createdAt": 3 }));
    }

    #[tokio::test]
    async fn operations_reach_the_backend_one_at_a_time_in_the_order_they_were_asked() {
        let store = Store::new(&[]);
        let (queue, gate) = (store.queue(), store.hold("enqueue:first"));
        assert!(!queue.ready() && queue.snapshot() == QueueSnapshot::default());
        let pending = [queue.enqueue(message("first")), queue.enqueue(message("second")), queue.remove("first"), queue.enqueue(message("third")), queue.read(None)];
        settle().await;
        assert_eq!(store.calls(), ["enqueue:first"]);
        assert!(!queue.ready(), "una escritura sin terminar no se publica");
        gate.notify_one();
        let mut last = QueueSnapshot::default();
        for answer in pending { last = answer.await.unwrap(); }
        assert_eq!(lock(&store.saved).most, 1);
        assert_eq!(store.calls(), ["enqueue:first", "enqueue:second", "remove:first", "enqueue:third", "read"]);
        assert_eq!(receipt_ids(&last), ["second", "third"]);
        assert_eq!(queue.snapshot(), last);
        assert_eq!(*queue.changes().borrow(), 5);
    }

    #[tokio::test]
    async fn an_operation_nobody_waits_for_still_finishes() {
        let store = Store::new(&[]);
        let queue = store.queue();
        drop(queue.enqueue(message("saved")));
        settle().await;
        assert_eq!(ids(&queue.snapshot().messages), ["saved"]);
    }

    #[tokio::test]
    async fn an_acknowledgement_cancelled_while_waiting_keeps_its_receipt() {
        let store = Store::new(&[]);
        let queue = store.queue();
        queue.enqueue(message("claimed")).await.unwrap();
        let receipt = queue.read(None).await.unwrap().receipt.unwrap();
        let gate = store.hold("enqueue:later");
        let (waiting, current) = (queue.enqueue(message("later")), Arc::new(AtomicBool::new(true)));
        let acknowledgement = queue.ack(&receipt.id, { let current = current.clone(); move || current.load(Ordering::Relaxed) });
        current.store(false, Ordering::Relaxed);
        gate.notify_one();
        waiting.await.unwrap();
        let after = acknowledgement.await.unwrap();
        assert_eq!(after.receipt, Some(receipt));
        assert_eq!(ids(&after.messages), ["later"]);
        assert!(!store.calls().iter().any(|call| call.starts_with("ack:")));
    }

    #[tokio::test]
    async fn reads_share_an_unacknowledged_receipt() {
        let queue = Store::new(&[]).queue();
        let pending = [queue.enqueue(message("first")), queue.read(None), queue.enqueue(message("later")), queue.read(None), queue.remove("later")];
        let mut answers = Vec::new();
        for answer in pending { answers.push(answer.await.unwrap()); }
        assert_eq!(receipt_ids(&answers[1]), ["first"]);
        assert_eq!(answers[3].receipt, answers[1].receipt);
        assert_eq!(ids(&answers[3].messages), ["later"]);
        assert_eq!(answers[4], answers[1]);
        queue.ack(&answers[1].receipt.as_ref().unwrap().id, || true).await.unwrap();
        assert_eq!(queue.load().await.unwrap(), QueueSnapshot::default());
    }

    #[tokio::test]
    async fn a_failed_operation_neither_publishes_nor_blocks_the_next_ones() {
        let store = Store::new(&[]);
        let queue = store.queue();
        store.fail("enqueue", "disk full");
        let (failed, retried, read) = (queue.enqueue(message("draft")), queue.enqueue(message("draft")), queue.read(None));
        assert_eq!(failure(failed.await), "disk full");
        assert_eq!(ids(&retried.await.unwrap().messages), ["draft"]);
        assert_eq!(receipt_ids(&read.await.unwrap()), ["draft"]);
        assert_eq!(*queue.changes().borrow(), 2, "una operación que falla no publica nada");

        let store = Store::new(&[message("kept")]);
        let queue = store.queue();
        let previous = queue.load().await.unwrap();
        store.fail("read", "cannot persist receipt");
        assert_eq!(failure(queue.read(None).await), "cannot persist receipt");
        assert_eq!(queue.snapshot(), previous);
        store.fail("remove", "remove failed");
        let (rejected, added) = (queue.remove("kept"), queue.enqueue(message("next")));
        assert_eq!(failure(rejected.await), "remove failed");
        added.await.unwrap();
        assert_eq!(receipt_ids(&queue.read(None).await.unwrap()), ["kept", "next"]);
        assert_eq!(queue.error(), None, "solo la carga deja la cola con error");
    }

    #[tokio::test]
    async fn a_failed_acknowledgement_keeps_its_receipt_and_an_old_one_cannot_clear_a_newer_batch() {
        let store = Store::new(&[message("first")]);
        let queue = store.queue();
        let first = queue.read(None).await.unwrap().receipt.unwrap();
        queue.enqueue(message("later")).await.unwrap();
        store.fail("ack", "ack failed");
        assert_eq!(failure(queue.ack(&first.id, || true).await), "ack failed");
        assert_eq!(queue.read(None).await.unwrap().receipt.as_ref(), Some(&first));
        queue.ack(&first.id, || true).await.unwrap();
        let next = queue.read(None).await.unwrap();
        assert_eq!(receipt_ids(&next), ["later"]);
        assert_eq!(queue.ack(&first.id, || true).await.unwrap().receipt, next.receipt);
    }

    #[tokio::test]
    async fn a_failed_load_is_reported_until_something_works() {
        let store = Store::new(&[]);
        let queue = store.queue();
        store.fail("list", "temporarily unavailable");
        assert_eq!(failure(queue.load().await), "temporarily unavailable");
        assert_eq!((queue.ready(), queue.error().as_deref()), (false, Some("temporarily unavailable")));
        queue.enqueue(message("saved")).await.unwrap();
        assert_eq!((queue.ready(), queue.error()), (true, None));
        assert_eq!(ids(&queue.load().await.unwrap().messages), ["saved"]);
    }

    #[tokio::test]
    async fn a_read_during_the_turn_neither_sees_nor_hides_the_receipt_of_the_next_one() {
        let full = batch("next", vec![QueuedMessage { delivery: Some(QueuedDelivery::After), ..item("later") }]);
        let (answer, scopes) = (full.clone(), Arc::new(Mutex::new(Vec::new())));
        let seen = scopes.clone();
        let backend = FakeBackend::new(move |command, args| {
            let scoped = args.flag("duringTurn");
            if command.ends_with("read") { lock(&seen).push((scoped, args.flag("includeAuto"))); }
            Ok(json!(if scoped { QueueSnapshot::default() } else { answer.clone() }))
        });
        let queue = ChatQueue::new(backend.clone(), "t-chat");
        queue.load().await.unwrap();
        assert_eq!(queue.read(Some(ReadScope::Early)).await.unwrap().receipt, None);
        assert_eq!(queue.snapshot(), full);
        assert_eq!(queue.read(None).await.unwrap(), full);
        queue.read(Some(ReadScope::Native)).await.unwrap();
        assert_eq!(*lock(&scopes), [(true, false), (false, false), (true, true)]);
        assert_eq!(backend.count("message_queue_list"), 3);
    }

    #[tokio::test]
    async fn new_messages_take_their_id_and_time_from_the_backend() {
        let store = Store::new(&[]);
        store.backend.advance(42);
        let queue = store.queue();
        let message = queue.message("hola", vec![], vec![], None);
        assert_eq!(json!(message), json!({ "id": "uuid-1", "text": "hola", "images": [], "previews": [], "createdAt": 42 }));
    }

    #[tokio::test]
    async fn repeated_requests_share_the_answer_in_flight() {
        let (requests, gate, calls) = (InboxRequests::default(), Arc::new(Notify::new()), Arc::new(AtomicUsize::new(0)));
        let work = |answer: QueueSnapshot| { let (gate, calls) = (gate.clone(), calls.clone()); move || { calls.fetch_add(1, Ordering::Relaxed); async move { gate.notified().await; Ok(answer) } } };
        let original = batch("receipt-a", vec![message("a")]);
        let (first, duplicate) = (requests.read("process:request", work(original.clone())), requests.read("process:request", work(QueueSnapshot::default())));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        settle().await;
        gate.notify_one();
        assert_eq!((first.await.unwrap(), duplicate.await.unwrap()), (original.clone(), original.clone()));
        assert_eq!(requests.read("process:request", work(QueueSnapshot::default())).await.unwrap(), original);
        requests.clear();
        gate.notify_one();
        assert_eq!(requests.read("process:request", work(QueueSnapshot::default())).await.unwrap(), QueueSnapshot::default());
    }

    #[tokio::test]
    async fn a_repeated_request_never_takes_a_later_batch() {
        let (queue, requests) = (Store::new(&[message("first")]).queue(), InboxRequests::default());
        let read = |key: &str| { let queue = queue.clone(); requests.read(key, move || queue.read(None)) };
        let first = read("p:one").await.unwrap();
        assert_eq!(read("p:two").await.unwrap().receipt, first.receipt, "dos peticiones distintas ven el mismo recibo");
        queue.ack(&first.receipt.as_ref().unwrap().id, || true).await.unwrap();
        assert_eq!(read("p:empty").await.unwrap(), QueueSnapshot::default());
        for index in 0..129 { read(&format!("p:other-{index}")).await.unwrap(); }
        queue.enqueue(message("later")).await.unwrap();
        assert_eq!(read("p:one").await.unwrap(), first);
        assert_eq!(read("p:empty").await.unwrap(), QueueSnapshot::default());
        assert_eq!(ids(&queue.snapshot().messages), ["later"]);
        assert_eq!(receipt_ids(&read("other-process:one").await.unwrap()), ["later"]);
    }

    #[tokio::test]
    async fn a_failed_request_reaches_everyone_waiting_and_can_be_retried() {
        let requests = InboxRequests::default();
        let failed = || async { Err::<QueueSnapshot, _>(Failure::from("storage failed")) };
        let (one, two) = (requests.read("p:retry", failed), requests.read("p:retry", || async { panic!("no se vuelve a leer") }));
        assert_eq!((failure(one.await), failure(two.await)), ("storage failed".into(), "storage failed".into()));
        let recovered = batch("retry", vec![message("kept")]);
        let answer = recovered.clone();
        assert_eq!(requests.read("p:retry", || async move { Ok(answer) }).await.unwrap(), recovered);
        assert_eq!(requests.read("p:retry", failed).await.unwrap(), recovered);
    }

    fn illustrated() -> QueueReceipt {
        let image = |kind: &str, data: &str| OutgoingImage { media_type: format!("image/{kind}"), data: data.into() };
        QueueReceipt { id: "image-receipt".into(), messages: vec![
            QueuedMessage { text: "primero\ncon salto 🦖".into(), images: vec![image("png", "cG5n"), image("jpeg", "anBlZw==")], previews: vec!["DO_NOT_SEND_PREVIEW".into()], ..message("first") },
            QueuedMessage { text: String::new(), images: vec![image("webp", "d2VicA==")], previews: vec!["DO_NOT_SEND_PREVIEW".into()], ..message("image-only") },
        ] }
    }

    #[test]
    fn inbox_content_keeps_the_order_of_messages_and_images() {
        let content = inbox_content(Some(&illustrated()));
        assert_eq!(json!(content), json!([
            { "type": "text", "text": "Mensajes del usuario en cola. Recibo: image-receipt. Procesa este recibo una sola vez." },
            { "type": "text", "text": "Mensaje 1 (first):\nprimero\ncon salto 🦖" },
            { "type": "image", "data": "cG5n", "mimeType": "image/png" }, { "type": "image", "data": "anBlZw==", "mimeType": "image/jpeg" },
            { "type": "text", "text": "Mensaje 2 (image-only):\n" }, { "type": "image", "data": "d2VicA==", "mimeType": "image/webp" },
        ]));
        assert_eq!(json!(codex_inbox_content(Some(&illustrated()))[1..4]), json!([
            { "type": "inputText", "text": "Mensaje 1 (first):\nprimero\ncon salto 🦖" },
            { "type": "inputImage", "imageUrl": "data:image/png;base64,cG5n" }, { "type": "inputImage", "imageUrl": "data:image/jpeg;base64,anBlZw==" },
        ]));
        let empty = QueueReceipt { id: "empty".into(), messages: vec![] };
        assert_eq!(inbox_content(Some(&empty)), inbox_content(None));
        assert_eq!(json!(codex_inbox_content(None)), json!([{ "type": "inputText", "text": "No hay mensajes pendientes en la cola." }]));
    }

    #[test]
    fn an_inline_delivery_keeps_images_next_to_their_text_and_renumbers_the_flat_form() {
        let receipt = QueueReceipt { id: "receipt-inline".into(), messages: vec![
            QueuedMessage { text: "Mira [Imagen 1]".into(), images: vec![png("b25l")], previews: vec!["p1".into()], ..message("first") },
            QueuedMessage { text: "Compara [Imagen 1] y [Imagen 2], no [Imagen 3] ni [Imagen 0]\n[Archivo 1]: C:/b.txt".into(), images: vec![png("dHdv"), png("dGhyZWU=")],
                previews: vec!["p2".into(), "p3".into()], ..message("second") },
        ] };
        let delivery = inbox_delivery(&receipt);
        let parts: Vec<String> = delivery.parts.iter().map(|part| match part { InboxPart::Text { text } => text.clone(), InboxPart::Image { image } => format!("<{}>", image.data) }).collect();
        assert_eq!(parts, ["Mensajes del usuario en cola. Recibo: receipt-inline. Procesa este recibo una sola vez.", "Mensaje 1 (first):", "[Imagen 1]", "<b25l>", "Mira [Imagen 1]",
            "Mensaje 2 (second):", "[Imagen 1]", "<dHdv>", "[Imagen 2]", "<dGhyZWU=>", "Compara [Imagen 1] y [Imagen 2], no [Imagen 3] ni [Imagen 0]\n[Archivo 1]: C:/b.txt"]);
        assert_eq!(delivery.images, [png("b25l"), png("dHdv"), png("dGhyZWU=")]);
        assert!(delivery.text.contains("Mensaje 1 (first):\nMira [Imagen 1]\n\nMensaje 2 (second):\nCompara [Imagen 2] y [Imagen 3], no [Imagen 3] ni [Imagen 0]\n[Archivo 1]: C:/b.txt"));
        assert_eq!(delivery.display, "Mira [Imagen 1]\n\nCompara [Imagen 1] y [Imagen 2], no [Imagen 3] ni [Imagen 0]\n[Archivo 1]: C:/b.txt");
        assert_eq!(delivery.previews, ["p1", "p2", "p3"]);
        assert_eq!(inbox_delivery(&QueueReceipt { id: "r".into(), messages: vec![QueuedMessage { text: String::new(), ..item("a") }] }).display, "Mensajes en cola");
    }

    fn never(_: String) { panic!("no tenía que avisar") }

    #[tokio::test]
    async fn an_inline_delivery_is_acknowledged_only_once_the_assistant_accepts_it() {
        let store = Store::new(&[message("a"), message("b")]);
        let queue = store.queue();
        let sent = Mutex::new(Vec::new());
        let accept = |delivery: InboxDelivery| { lock(&sent).push(delivery.receipt_id); async { Ok(true) } };
        assert!(deliver_inbox(&queue, accept, || true, never).await.unwrap());
        assert_eq!(store.calls(), ["read".to_string(), format!("ack:{}", lock(&sent)[0])]);
        assert_eq!(store.saved(), QueueSnapshot::default());
        assert!(deliver_inbox(&queue, accept, || true, never).await.unwrap(), "una cola vacía no manda nada");
        assert_eq!(lock(&sent).len(), 1);
    }

    #[tokio::test]
    async fn a_refused_or_failed_turn_keeps_the_receipt_and_the_retry_repeats_it() {
        let store = Store::new(&[message("kept")]);
        let (queue, ids_sent) = (store.queue(), Mutex::new(HashSet::new()));
        let answer = |result: Result<bool, Failure>| { let ids_sent = &ids_sent; move |delivery: InboxDelivery| { lock(ids_sent).insert(delivery.receipt_id); async move { result } } };
        assert!(!deliver_inbox(&queue, answer(Ok(false)), || true, never).await.unwrap());
        assert_eq!(failure(deliver_inbox(&queue, answer(Err("pipe closed".into())), || true, never).await), "pipe closed");
        queue.enqueue(message("later")).await.unwrap();
        assert!(deliver_inbox(&queue, answer(Ok(true)), || true, never).await.unwrap());
        assert_eq!(lock(&ids_sent).len(), 1, "cada intento lleva el mismo recibo");
        assert_eq!((ids(&store.saved().messages), store.saved().receipt), (vec!["later"], None));
    }

    #[tokio::test]
    async fn a_replaced_session_cannot_acknowledge_what_it_delivered() {
        let store = Store::new(&[message("x")]);
        let (queue, current) = (store.queue(), Arc::new(AtomicBool::new(true)));
        let check = || { let current = current.clone(); move || current.load(Ordering::Relaxed) };
        assert!(deliver_inbox(&queue, |_| { current.store(false, Ordering::Relaxed); async { Ok(true) } }, check(), never).await.unwrap());
        assert_eq!(receipt_ids(&store.saved()), ["x"]);
        assert!(!deliver_inbox(&queue, |_| async { panic!("ya no es la sesión") }, check(), never).await.unwrap());
        current.store(true, Ordering::Relaxed);
        store.fail("ack", "disk full");
        let warnings = Mutex::new(Vec::new());
        assert!(deliver_inbox(&queue, |_| async { Ok(true) }, check(), |text| lock(&warnings).push(text)).await.unwrap());
        assert_eq!(*lock(&warnings), ["Los mensajes se entregaron, pero la confirmación de la cola sigue pendiente: disk full"]);
    }

    #[tokio::test]
    async fn only_new_automatic_messages_steer_and_each_outcome_is_saved() {
        let (next, correction) = (QueuedMessage { delivery: Some(QueuedDelivery::After), ..item("after") }, auto("now"));
        for status in [Delivery::Accepted, Delivery::Defer, Delivery::Uncertain] {
            let store = Store::new(&[next.clone(), correction.clone()]);
            let queue = store.queue();
            assert_eq!(deliver_during_turn(&queue, &next, |_| async { panic!("espera al turno siguiente") }, || true).await.unwrap(), Delivery::Defer);
            assert!(store.calls().is_empty());
            let send = |message: QueuedMessage| { assert_eq!((&message, store.saved().messages), (&correction, vec![next.clone()])); async move { Ok(status) } };
            assert_eq!(deliver_during_turn(&queue, &correction, send, || true).await.unwrap(), status);
            let reserved: Vec<QueuedMessage> = store.saved().outbox.into_iter().map(|entry| entry.message).collect();
            assert_eq!(reserved, if status == Delivery::Uncertain { vec![correction.clone()] } else { vec![] });
            assert_eq!(store.saved().messages, if status == Delivery::Defer { vec![next.clone(), correction.clone()] } else { vec![next.clone()] });
        }
    }

    #[tokio::test]
    async fn a_stopped_turn_returns_the_message_and_an_uncertain_write_is_never_repeated() {
        let store = Store::new(&[auto("a")]);
        let (queue, checks) = (store.queue(), AtomicUsize::new(0));
        let unused = |_| async { panic!("no se llegó a mandar") };
        assert_eq!(deliver_during_turn(&queue, &auto("a"), unused, || checks.fetch_add(1, Ordering::Relaxed) == 0).await.unwrap(), Delivery::Defer);
        assert_eq!(store.saved().messages, [auto("a")]);
        assert_eq!(failure(deliver_during_turn(&queue, &auto("a"), |_| async { Err("connection lost".into()) }, || true).await), "connection lost");
        assert_eq!(store.saved().outbox[0].message, auto("a"));
        assert_eq!(failure(deliver_during_turn(&store.queue(), &auto("a"), unused, || true).await), "already read or changed");
    }

    #[tokio::test]
    async fn a_direct_send_is_reserved_first_and_confirmed_only_if_accepted() {
        let store = Store::new(&[item("first"), item("second")]);
        let queue = store.queue();
        let send = |message: QueuedMessage| {
            assert_eq!(message, item("first"));
            let queue = queue.clone();
            async move {
                let read = queue.read(None).await?;
                assert_eq!((receipt_ids(&read), read.outbox[0].message.id.as_str()), (vec!["second"], "first"), "la lectura no entrega lo reservado");
                Ok(true)
            }
        };
        dispatch_queued_message(&queue, &item("first"), send, || true).await.unwrap();
        assert_eq!(store.calls(), ["claim_direct", "read", "ack_direct"]);
        assert!(store.saved().outbox.is_empty());
    }

    #[tokio::test]
    async fn a_direct_send_that_was_not_confirmed_stays_for_review() {
        for (outcome, reason) in [(Ok(false), "No se confirmó el envío directo. Revisa el historial antes de devolver el mensaje a la cola."), (Err("transport disconnected".into()), "transport disconnected")] {
            let store = Store::new(&[item("first")]);
            assert_eq!(failure(dispatch_queued_message(&store.queue(), &item("first"), |_| async { outcome }, || true).await), reason);
            assert_eq!(store.queue().load().await.unwrap().outbox[0].message, item("first"));
            assert_eq!(store.calls(), ["claim_direct", "list"]);
        }
        let store = Store::new(&[item("first")]);
        store.fail("ack_direct", "failed ackDirect");
        assert_eq!(failure(dispatch_queued_message(&store.queue(), &item("first"), |_| async { Ok(true) }, || true).await), "failed ackDirect");
        assert_eq!(store.saved().outbox[0].message, item("first"));
    }

    #[tokio::test]
    async fn closing_the_chat_never_removes_a_message_that_may_have_been_sent() {
        for (limit, sends_expected, reason) in [(0, 0, "La conversación ya no está disponible."), (1, 0, "El envío quedó pendiente de revisión al cerrar la conversación."),
            (2, 1, "El envío aceptado quedó pendiente de confirmación al cerrar la conversación.")] {
            let (store, checks, sends) = (Store::new(&[item("first")]), AtomicUsize::new(0), AtomicUsize::new(0));
            let send = |_| { sends.fetch_add(1, Ordering::Relaxed); async { Ok(true) } };
            assert_eq!(failure(dispatch_queued_message(&store.queue(), &item("first"), send, || checks.fetch_add(1, Ordering::Relaxed) < limit).await), reason);
            assert_eq!(sends.load(Ordering::Relaxed), sends_expected);
            assert_eq!(store.saved().outbox.len(), usize::from(limit > 0));
            assert!(!store.calls().contains(&"ack_direct".to_string()));
        }
    }

    #[tokio::test]
    async fn a_stale_edit_or_send_is_refused_and_a_reviewed_message_returns_to_its_place() {
        let store = Store::new(&[item("first"), item("second")]);
        let queue = store.queue();
        queue.update("first", "Texto corregido", &item("first").text).await.unwrap();
        assert_eq!(failure(dispatch_queued_message(&queue, &item("first"), |_| async { panic!("ha cambiado") }, || true).await), "already read or changed");
        assert_eq!(failure(queue.update("first", "Edición antigua", &item("first").text).await), "stale edit");
        dispatch_queued_message(&queue, &item("second"), |_| async { Ok(false) }, || true).await.unwrap_err();
        queue.enqueue(item("third")).await.unwrap();
        queue.restore_direct(&store.saved().outbox[0].id).await.unwrap();
        assert_eq!(ids(&store.saved().messages), ["first", "second", "third"]);
        assert_eq!(store.saved().messages[0], QueuedMessage { text: "Texto corregido".into(), ..item("first") });
    }

    #[test]
    fn the_instructions_never_ask_to_poll_and_carry_no_dates() {
        assert!(INBOX_INSTRUCTIONS.contains("delivers them automatically as the next user turn") && INBOX_INSTRUCTIONS.contains("never poll"));
        assert!(!INBOX_INSTRUCTIONS.contains("before your final answer") && !INBOX_DESCRIPTION.contains("final answer"));
        assert!(!INBOX_INSTRUCTIONS.contains(|letter: char| letter.is_ascii_digit()), "un texto estable aprovecha la caché del proveedor");
    }
}
