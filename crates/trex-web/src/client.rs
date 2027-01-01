//! La conexión con el equipo: el emparejado y los adjuntos van por HTTP; lo demás, por un WebSocket que se reconecta solo.
//!
//! La clave del móvil vive en este navegador. Si el equipo la retira, se borra y se vuelve a la pantalla de emparejar.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gloo_events::EventListener;
use gloo_timers::callback::{Interval, Timeout};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::oneshot;
use trex_engine::chat::remote::{RemoteDetail, RemoteSession};
use trex_engine::chat::QuestionChoice;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Headers, MessageEvent, RequestCache, RequestCredentials, RequestInit, Response, WebSocket};
use yew::Callback;

use crate::page;

const TOKEN: &str = "trex-remote-token";
const DEVICE: &str = "trex-remote-device";

pub fn token() -> Option<String> { page::recall(TOKEN).filter(|token| !token.is_empty()) }

pub fn forget_token() { page::forget(TOKEN); page::forget(DEVICE); }

/// Este móvil, como lo llama el equipo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device { pub id: String, pub name: String }

/// Los colores de la ventana del equipo.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Theme { pub mode: String, pub colors: HashMap<String, String> }

/// Lo que se le pide a un chat. Los adjuntos van con el nombre que dio el equipo al recibirlos; él pone sus rutas.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    Send { text: String, attachments: Vec<String> },
    Answer { item: String, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>> },
    Interrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link { Connecting, Online, Offline, Denied }

/// Lo que cuenta la conexión a la página.
pub enum Event {
    /// Cómo está y, si el equipo no la quiere, por qué.
    Link(Link, Option<String>),
    Ready { host: String, device: Device },
    Sessions(Vec<RemoteSession>),
    Detail(String, Box<RemoteDetail>),
    Theme(Theme),
    Latency(u32),
}

/// Lo que manda el equipo. Lo que aún no exista en esta versión de la página se deja pasar.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Incoming {
    Ready { #[serde(default)] host: String, device: Device },
    Denied { #[serde(default)] error: Option<String> },
    Sessions { sessions: Vec<RemoteSession> },
    Detail { session: String, detail: Box<RemoteDetail> },
    Theme { theme: Theme },
    Pong,
    Result { req: u64, ok: bool, #[serde(default)] error: Option<String> },
    #[serde(other)]
    Other,
}

// --- HTTP ----------------------------------------------------------------------------

pub fn bearer() -> String { format!("Bearer {}", token().unwrap_or_default()) }

/// Una petición al equipo: si la aceptó y lo que contestó. Falla solo si no hubo respuesta.
async fn ask(method: &str, path: &str, signed: bool, body: Option<Value>) -> Result<(bool, Value), String> {
    let headers = Headers::new().map_err(page::reason)?;
    if signed { headers.set("authorization", &bearer()).map_err(page::reason)?; }
    let options = RequestInit::new();
    options.set_method(method);
    options.set_cache(RequestCache::NoStore);
    options.set_credentials(RequestCredentials::Omit);
    if let Some(body) = body {
        headers.set("content-type", "application/json").map_err(page::reason)?;
        options.set_body(&JsValue::from_str(&body.to_string()));
    }
    options.set_headers(&headers);
    let response: Response = page::done(Ok(page::window().fetch_with_str_and_init(path, &options))).await?.unchecked_into();
    let text = page::done(response.text()).await.ok().and_then(|text| text.as_string()).unwrap_or_default();
    Ok((response.ok(), serde_json::from_str(&text).unwrap_or(Value::Null)))
}

fn or<'a>(body: &'a Value, other: &'a str) -> String { body["error"].as_str().unwrap_or(other).to_string() }

pub async fn pair(code: &str, name: &str) -> Result<(), String> {
    let (ok, body) = ask("POST", "/api/pair", false, Some(json!({ "code": code, "name": name }))).await?;
    let Some(token) = body["token"].as_str().filter(|_| ok) else { return Err(or(&body, "No se pudo emparejar. Comprueba la conexión con el PC.")) };
    if !page::remember(TOKEN, token) { return Err("Este navegador no deja guardar la vinculación. Abre la página fuera del modo privado.".into()); }
    if body["device"].is_object() { page::remember(DEVICE, &body["device"].to_string()); }
    Ok(())
}

/// Con qué clave se suscribe este móvil a los avisos y a qué dirección se le mandan ahora, si los pidió.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Mailbox { pub key: String, pub endpoint: Option<String> }

/// Qué se hace con los avisos de este móvil en el equipo.
pub enum Post { Ask, /** `greet`: el equipo manda uno ahora mismo para ver que llegan. */ Start { subscription: Value, greet: bool }, Stop }

pub async fn mailbox(post: Post) -> Result<Mailbox, String> {
    let (method, body) = match post {
        Post::Ask => ("GET", None),
        Post::Start { subscription, greet } => ("POST", Some(json!({ "subscription": subscription, "greet": greet }))),
        Post::Stop => ("DELETE", None),
    };
    let (ok, body) = ask(method, "/api/notices", true, body).await?;
    if !ok { return Err(or(&body, "El equipo no pudo cambiar los avisos.")); }
    Ok(serde_json::from_value(body).unwrap_or_default())
}

thread_local! { static ICONS: RefCell<HashMap<String, Option<String>>> = RefCell::default(); }

/// El logo de un proyecto si ya se sabe: dentro, `None` cuando no tiene.
pub fn known_icon(project: &str) -> Option<Option<String>> { ICONS.with_borrow(|icons| icons.get(project).cloned()) }

/// El logo de un proyecto, el mismo que en la barra lateral del equipo. Se pide una vez.
pub async fn icon(project: &str) -> Option<String> {
    if let Some(known) = known_icon(project) { return known; }
    let path = format!("/api/icon?project={}", js_sys::encode_uri_component(project));
    // Sin respuesta no se recuerda: la próxima vez se vuelve a pedir.
    let (_, body) = ask("GET", &path, true, None).await.ok()?;
    let url = body["url"].as_str().filter(|url| url.starts_with("data:image/")).map(str::to_string);
    ICONS.with_borrow_mut(|icons| icons.insert(project.into(), url.clone()));
    url
}

/// El nombre con el que se presenta este móvil, a partir de lo que dice el navegador.
pub fn usual_name(agent: &str) -> String {
    for (mark, name) in [("iPhone", "iPhone"), ("iPad", "iPad")] { if agent.contains(mark) { return name.into(); } }
    if let Some((_, rest)) = agent.split_once("Android") {
        // «Android 15; Pixel 9 Build/…)» o «Android 15; Pixel 9)». Chrome ya solo dice «K».
        let model = rest.split_once(';').and_then(|(_, rest)| {
            let end = rest.find([';', ')'])?;
            let model = &rest[..end];
            model.split_once(" Build").map(|(model, _)| model).or_else(|| rest[end..].starts_with(')').then_some(model))
        }).map(str::trim).filter(|model| !matches!(*model, "" | "K" | "wv"));
        return model.map_or_else(|| "Android".into(), |model| model.chars().take(40).collect());
    }
    if agent.contains("Windows") { "PC con Windows" } else if agent.contains("Mac OS X") { "Mac" } else { "Navegador" }.into()
}

// --- WebSocket -----------------------------------------------------------------------

/// Cuánto se espera a que el equipo cumpla una orden.
const PATIENCE: u32 = 25_000;
const HEARTBEAT: u32 = 15_000;

type Answer = Result<(), String>;

/// Una conexión y quien la escucha: al soltarla, lo que llegue tarde ya no se oye.
struct Wire { socket: WebSocket, _ears: [EventListener; 3] }

struct Inside {
    wire: Option<Wire>,
    link: Link,
    /// Intentos seguidos sin conseguirlo: cada vez se espera más.
    tries: u32,
    again: Option<Timeout>,
    beat: Option<Interval>,
    asked: f64,
    waiting: HashMap<u64, (oneshot::Sender<Answer>, Timeout)>,
    next: u64,
    watching: Option<String>,
    stopped: bool,
    _ears: Vec<EventListener>,
}

struct Shared { tell: Callback<Event>, inside: RefCell<Inside> }

#[derive(Clone)]
pub struct Client(Rc<Shared>);

impl PartialEq for Client { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }

impl Client {
    pub fn new(tell: Callback<Event>) -> Self {
        let client = Self(Rc::new(Shared { tell, inside: RefCell::new(Inside {
            wire: None, link: Link::Connecting, tries: 0, again: None, beat: None, asked: 0., waiting: HashMap::new(), next: 1, watching: None, stopped: false, _ears: Vec::new(),
        }) }));
        let seen = { let client = client.clone(); EventListener::new(&page::document(), "visibilitychange", move |_| {
            let hidden = page::document().hidden();
            // Con la app a la vista no hace falta avisar; el equipo no puede saberlo de otra manera.
            client.send(&json!({ "type": "hidden", "hidden": hidden }));
            if !hidden { client.hurry(); }
        }) };
        let online = { let client = client.clone(); EventListener::new(&page::window(), "online", move |_| client.hurry()) };
        client.0.inside.borrow_mut()._ears = vec![seen, online];
        client
    }

    /// Al volver a la app o a tener red no se espera al siguiente intento.
    fn hurry(&self) {
        let idle = { let inside = self.0.inside.borrow(); !inside.stopped && inside.link == Link::Offline };
        if idle { self.connect(); }
    }

    pub fn connect(&self) {
        let Some(token) = token() else { return self.become_(Link::Denied, None) };
        let old = { let mut inside = self.0.inside.borrow_mut(); inside.again = None; inside.wire.take() };
        if let Some(old) = old { let _ = old.socket.close(); }
        self.become_(Link::Connecting, None);
        let place = page::window().location();
        let scheme = if place.protocol().is_ok_and(|protocol| protocol == "https:") { "wss" } else { "ws" };
        let Ok(socket) = WebSocket::new(&format!("{scheme}://{}/api/ws", place.host().unwrap_or_default())) else { return self.lost() };
        let open = { let socket = socket.clone(); EventListener::once(&socket.clone(), "open", move |_| { let _ = socket.send_with_str(&json!({ "type": "hello", "token": token }).to_string()); }) };
        let heard = { let client = self.clone(); EventListener::new(&socket, "message", move |event| {
            if let Some(text) = event.dyn_ref::<MessageEvent>().and_then(|event| event.data().as_string()) { client.receive(&text); }
        }) };
        let closed = { let client = self.clone(); EventListener::new(&socket, "close", move |_| client.lost()) };
        self.0.inside.borrow_mut().wire = Some(Wire { socket, _ears: [open, heard, closed] });
    }

    fn lost(&self) {
        let (wire, waiting, again) = {
            let mut inside = self.0.inside.borrow_mut();
            inside.beat = None;
            (inside.wire.take(), std::mem::take(&mut inside.waiting), inside.link != Link::Denied && !inside.stopped)
        };
        drop(wire);
        for (_, (answer, _)) in waiting { let _ = answer.send(Err("Se perdió la conexión con el PC.".into())); }
        if !again { return; }
        self.become_(Link::Offline, None);
        let client = self.clone();
        let mut inside = self.0.inside.borrow_mut();
        let delay = 800u32.saturating_mul(1 << inside.tries.min(5)).min(15_000);
        inside.tries += 1;
        inside.again = Some(Timeout::new(delay, move || client.connect()));
    }

    pub fn stop(&self) {
        let wire = { let mut inside = self.0.inside.borrow_mut(); inside.stopped = true; inside.beat = None; inside.again = None; inside.wire.take() };
        if let Some(wire) = wire { let _ = wire.socket.close(); }
    }

    /// Qué chat se está mirando: el equipo manda su contenido mientras dure.
    pub fn watch(&self, session: Option<&str>) {
        self.0.inside.borrow_mut().watching = session.map(str::to_string);
        self.send(&json!({ "type": "watch", "session": session }));
    }

    /// Una orden para un chat. Termina cuando el equipo la cumplió o dice por qué no.
    pub async fn command(&self, session: &str, action: Action) -> Answer {
        let (answer, done) = oneshot::channel();
        let order = {
            let mut inside = self.0.inside.borrow_mut();
            if inside.wire.is_none() || inside.link != Link::Online { return Err("Sin conexión con el PC.".into()); }
            let order = inside.next;
            inside.next += 1;
            let client = self.clone();
            let late = Timeout::new(PATIENCE, move || {
                let late = client.0.inside.borrow_mut().waiting.remove(&order);
                if let Some((answer, _)) = late { let _ = answer.send(Err("El PC no respondió a tiempo.".into())); }
            });
            inside.waiting.insert(order, (answer, late));
            order
        };
        self.send(&json!({ "type": "command", "req": order, "session": session, "action": action }));
        done.await.unwrap_or_else(|_| Err("Sin conexión.".into()))
    }

    fn send(&self, value: &Value) {
        let socket = self.0.inside.borrow().wire.as_ref().map(|wire| wire.socket.clone());
        if let Some(socket) = socket.filter(|socket| socket.ready_state() == WebSocket::OPEN) { let _ = socket.send_with_str(&value.to_string()); }
    }

    fn become_(&self, link: Link, reason: Option<String>) {
        self.0.inside.borrow_mut().link = link;
        self.0.tell.emit(Event::Link(link, reason));
    }

    fn beat(&self) {
        self.0.inside.borrow_mut().asked = page::clock();
        self.send(&json!({ "type": "ping" }));
    }

    fn receive(&self, text: &str) {
        let Ok(message) = serde_json::from_str(text) else { return };
        match message {
            Incoming::Ready { host, device } => {
                self.0.inside.borrow_mut().tries = 0;
                self.become_(Link::Online, None);
                self.0.tell.emit(Event::Ready { host, device });
                let watching = self.0.inside.borrow().watching.clone();
                if let Some(session) = watching { self.send(&json!({ "type": "watch", "session": session })); }
                if page::document().hidden() { self.send(&json!({ "type": "hidden", "hidden": true })); }
                self.beat();
                let client = self.clone();
                self.0.inside.borrow_mut().beat = Some(Interval::new(HEARTBEAT, move || client.beat()));
            }
            Incoming::Denied { error } => {
                forget_token();
                self.become_(Link::Denied, error);
                let socket = self.0.inside.borrow().wire.as_ref().map(|wire| wire.socket.clone());
                if let Some(socket) = socket { let _ = socket.close(); }
            }
            Incoming::Sessions { sessions } => self.0.tell.emit(Event::Sessions(sessions)),
            Incoming::Detail { session, detail } => self.0.tell.emit(Event::Detail(session, detail)),
            Incoming::Theme { theme } => self.0.tell.emit(Event::Theme(theme)),
            Incoming::Pong => {
                let asked = self.0.inside.borrow().asked;
                if asked > 0. { self.0.tell.emit(Event::Latency((page::clock() - asked).round() as u32)); }
            }
            Incoming::Result { req, ok, error } => {
                let waited = self.0.inside.borrow_mut().waiting.remove(&req);
                if let Some((answer, _)) = waited { let _ = answer.send(if ok { Ok(()) } else { Err(error.unwrap_or_else(|| "El PC no pudo hacerlo.".into())) }); }
            }
            Incoming::Other => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_introduces_itself() {
        let name = |agent: &str| usual_name(agent);
        assert_eq!(name("Mozilla/5.0 (iPhone; CPU iPhone OS 19_0 like Mac OS X) Safari/604.1"), "iPhone");
        assert_eq!(name("Mozilla/5.0 (Linux; Android 15; Pixel 9 Build/AP4A.250105.002; wv) Chrome/131"), "Pixel 9");
        assert_eq!(name("Mozilla/5.0 (Linux; Android 15; SM-S928B) Chrome/131"), "SM-S928B");
        assert_eq!(name("Mozilla/5.0 (Linux; Android 10; K) Chrome/131"), "Android");
        assert_eq!(name("Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0"), "Android");
        assert_eq!(name("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131"), "PC con Windows");
        assert_eq!(name("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605.1.15"), "Mac");
        assert_eq!(name("curl/8"), "Navegador");
    }

    #[test]
    fn orders_travel_as_the_computer_reads_them() {
        let sent = |action: Action| serde_json::to_value(action).unwrap();
        assert_eq!(sent(Action::Interrupt), json!({ "kind": "interrupt" }));
        assert_eq!(sent(Action::Send { text: "hola".into(), attachments: vec!["ab".into()] }), json!({ "kind": "send", "text": "hola", "attachments": ["ab"] }));
        assert_eq!(sent(Action::Answer { item: "p1".into(), allowed: true, remember: false, choices: None }), json!({ "kind": "answer", "item": "p1", "allowed": true, "remember": false, "choices": null }));
    }

    #[test]
    fn what_is_still_unknown_is_let_through() {
        assert!(matches!(serde_json::from_str(r#"{"type":"catalog","catalog":{}}"#).unwrap(), Incoming::Other));
        let detail = json!({ "type": "detail", "session": "s", "detail": { "id": "s", "items": [
            { "kind": "hologram", "id": "x" }, { "kind": "text", "id": "t", "text": "hola", "final": true }],
            "hidden": 0, "tasks": { "done": 0, "total": 0, "current": null }, "pending": null, "running": false, "turnStartedAt": null,
            "queues": false, "queued": 0, "dormant": false, "locked": null, "later": 1 } });
        let Incoming::Detail { detail, .. } = serde_json::from_value(detail).unwrap() else { panic!("no es un chat") };
        assert_eq!(detail.items.len(), 1);
    }
}
