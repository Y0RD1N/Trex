//! La página del móvil: los chats de un equipo con Trex desde cualquier navegador. La sirve el propio equipo
//! (`crates/trex-core/src/remote.rs`) y usa los mismos tipos que él, los del motor.
//!
//! El programa de este paquete (`main.rs`) la compila para el navegador y la deja lista para el servidor.
mod art;
mod chat;
mod client;
mod composer;
mod markdown;
mod notices;
mod page;
mod pair;
mod photo;
mod plan;
mod sessions;
mod sheets;
mod viewport;

use std::collections::HashSet;
use std::rc::Rc;

use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use js_sys::{Promise, Reflect};
use trex_engine::chat::remote::{RemoteDetail, RemoteSession, THEME_COLORS};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::MessageEvent;
use yew::prelude::*;

use crate::chat::{Chat, Desk};
use crate::client::{Client, Device, Event as Told, Link, Theme};
use crate::notices::{Notices, Status};
use crate::pair::Pair;
use crate::sessions::{waiting, SessionList};

/// Cuánto se ve un aviso flotante.
const TOAST: u32 = 4200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab { Sessions, Waiting, Device }

enum Msg {
    Told(Told),
    Open(String),
    /// Alguien tocó un aviso: se abre su chat, si no está ya abierto.
    Noticed(String),
    Back,
    /// El navegador volvió atrás.
    Left,
    Tab(Tab),
    Toggle(String),
    Toast(String),
    Hush,
    Notices(Result<Status, String>),
    NoticesDone(Result<Status, String>),
    NoticesStart(Result<Promise, JsValue>),
    NoticesStop,
    Forget,
}

struct App {
    client: Client,
    link: Link,
    reason: Option<String>,
    host: String,
    device: Option<Device>,
    latency: Option<u32>,
    sessions: Rc<Vec<RemoteSession>>,
    open: Option<String>,
    detail: Option<Rc<RemoteDetail>>,
    tab: Tab,
    toast: Option<(String, Timeout)>,
    expanded: Rc<HashSet<String>>,
    notices: Notices,
    _ears: Vec<EventListener>,
}

impl App {
    fn open(&mut self, id: String) {
        self.detail = None;
        self.client.watch(Some(&id));
        // Para que «atrás» en Android vuelva a la lista en vez de salir.
        let state = js_sys::Object::new();
        let _ = Reflect::set(&state, &"session".into(), &id.as_str().into());
        if let Ok(history) = page::window().history() { let _ = history.push_state(&state, ""); }
        self.open = Some(id);
    }

    fn leave(&mut self) { self.open = None; self.detail = None; self.client.watch(None); }

    fn wear(theme: &Theme) {
        let root = page::root();
        let _ = root.dataset().set("theme", if theme.mode == "light" { "light" } else { "dark" });
        for (name, variable) in THEME_COLORS {
            let color = theme.colors.get(name).filter(|color| color.len() == 7 && color.strip_prefix('#').is_some_and(|digits| digits.chars().all(|digit| digit.is_ascii_hexdigit())));
            if let Some(color) = color { page::set_style(&root, variable, color); }
        }
        if let Some(bar) = page::first("meta[name=\"theme-color\"]") { let _ = bar.set_attribute("content", theme.colors.get("sidebar").map_or("#110f0b", String::as_str)); }
    }

    fn told(&mut self, ctx: &Context<Self>, event: Told) -> bool {
        match event {
            Told::Link(link, reason) => {
                // Cada vez que se conecta se mira si los avisos siguen en su sitio.
                if link == Link::Online && self.link != Link::Online && !matches!(self.notices.status, Status::Missing(_)) { yew::platform::spawn_local(notices::check(ctx.link().callback(Msg::Notices))); }
                self.link = link;
                if reason.is_some() { self.reason = reason; }
            }
            Told::Ready { host, device } => { self.host = host; self.device = Some(device); }
            Told::Sessions(sessions) => self.sessions = Rc::new(sessions),
            Told::Detail(id, detail) => { if self.open.as_deref() != Some(&id) { return false; } self.detail = Some(Rc::from(detail)); }
            Told::Theme(theme) => { Self::wear(&theme); return false; }
            Told::Latency(latency) => self.latency = Some(latency),
        }
        true
    }

    fn header(&self) -> Html {
        let online = self.link == Link::Online;
        let host = if self.host.is_empty() { "PC" } else { &self.host };
        let text = match self.link { Link::Online => format!("{host}{}", self.latency.map(|ms| format!(" · {ms} ms")).unwrap_or_default()), Link::Connecting => "conectando…".into(), _ => "sin conexión".into() };
        html! {
            <header class="r-top">{ art::brand(18) }<span class="r-wordmark">{ "trex" }</span>
                <span class={classes!("r-link", (!online).then_some("is-off"))} role="status"><span class="r-bars" aria-hidden="true"><i /><i /><i /></span>{ text }</span>
            </header>
        }
    }

    fn device(&self, ctx: &Context<Self>) -> Html {
        let (start, stop) = (ctx.link().callback(|_| Msg::NoticesStart(notices::ask())), ctx.link().callback(|_| Msg::NoticesStop));
        let host = if self.host.is_empty() { "PC" } else { &self.host };
        html! {
            <div class="r-scroll">
                <div class="r-rule r-sec"><span>{ "Este dispositivo" }</span></div>
                <div class="r-card r-device">
                    <div><span class="r-meta">{ "nombre" }</span><b>{ self.device.as_ref().map_or("—", |device| device.name.as_str()) }</b></div>
                    <div><span class="r-meta">{ "conectado a" }</span><b>{ format!("{host} · {}", page::window().location().host().unwrap_or_default()) }</b></div>
                    <Screen />
                </div>
                <div class="r-rule r-sec"><span>{ "Avisos" }</span></div>
                <div class="r-card r-device"><notices::Card notices={self.notices.clone()} {start} {stop} /></div>
                <div class="r-rule r-sec"><span>{ "Seguridad" }</span></div>
                <div class="r-card r-device">
                    <p class="r-note">{ "Para quitarle el acceso a este dispositivo, desvincúlalo aquí o en Ajustes › Acceso remoto del PC." }</p>
                    <button type="button" class="r-btn is-danger" onclick={ctx.link().callback(|_| Msg::Forget)}>{ "Olvidar este dispositivo" }</button>
                </div>
            </div>
        }
    }

    fn dock(&self, ctx: &Context<Self>) -> Html {
        let waiting = waiting(&self.sessions);
        let tab = |tab: Tab, icon: &str, name: Html| html! {
            <button type="button" class={classes!("r-tab", (self.tab == tab).then_some("is-on"))} aria-current={(self.tab == tab).then_some("page")} onclick={ctx.link().callback(move |_| Msg::Tab(tab))}>{ art::icon(icon, 23) }{ name }</button>
        };
        html! {
            <nav class="r-dock" aria-label="Secciones">
                { tab(Tab::Sessions, art::LINES, "Sesiones".into()) }
                { tab(Tab::Waiting, art::ALERT, html! { <span>{ "Esperan" }if waiting > 0 { <span class="r-badge">{ waiting }</span> }</span> }) }
                { tab(Tab::Device, art::PHONE, "Este móvil".into()) }
            </nav>
        }
    }
}

impl Component for App {
    type Message = Msg;
    type Properties = ();

    fn create(ctx: &Context<Self>) -> Self {
        let link = ctx.link();
        let client = Client::new(link.callback(Msg::Told));
        let mut ears = vec![{ let link = link.clone(); EventListener::new(&page::window(), "popstate", move |_| link.send_message(Msg::Left)) }];
        if page::has(&page::navigator(), "serviceWorker") {
            let link = link.clone();
            ears.push(EventListener::new(&page::navigator().service_worker(), "message", move |event| {
                let chat = event.dyn_ref::<MessageEvent>().and_then(|event| Reflect::get(&event.data(), &"open".into()).ok()).and_then(|chat| chat.as_string());
                if let Some(chat) = chat { link.send_message(Msg::Noticed(chat)); }
            }));
        }
        // Con la app cerrada, el aviso la abre y dice en la dirección qué chat es.
        if let Some(chat) = page::from_hash(&page::window().location().hash().unwrap_or_default(), "chat") {
            page::clean_address();
            if let Ok(chat) = js_sys::decode_uri_component(&chat) { link.send_message(Msg::Noticed(chat.into())); }
        }
        let paired = client::token().is_some();
        if paired { client.connect(); }
        Self { client, link: if paired { Link::Connecting } else { Link::Denied }, reason: None, host: String::new(), device: None, latency: None, sessions: Rc::default(), open: None, detail: None, tab: Tab::Sessions,
            toast: None, expanded: Rc::default(), notices: Notices::new(), _ears: ears }
    }

    fn update(&mut self, ctx: &Context<Self>, msg: Msg) -> bool {
        match msg {
            Msg::Told(event) => return self.told(ctx, event),
            Msg::Open(id) => self.open(id),
            Msg::Noticed(id) => { if self.open.as_deref() == Some(&id) { return false; } self.open(id); }
            Msg::Back => {
                let history = page::window().history().ok().filter(|history| history.state().is_ok_and(|state| state.is_object() && page::has(&state, "session")));
                match history { Some(history) => { let _ = history.back(); return false; } None => self.leave() }
            }
            Msg::Left => self.leave(),
            Msg::Tab(tab) => self.tab = tab,
            Msg::Toggle(project) => { let open = Rc::make_mut(&mut self.expanded); if !open.remove(&project) { open.insert(project); } }
            Msg::Toast(text) => { let link = ctx.link().clone(); self.toast = Some((text, Timeout::new(TOAST, move || link.send_message(Msg::Hush)))); }
            Msg::Hush => self.toast = None,
            Msg::Notices(Ok(status)) => self.notices.status = status,
            Msg::Notices(Err(error)) => self.notices.error = Some(error),
            Msg::NoticesDone(done) => { self.notices.busy = false; match done { Ok(status) => self.notices.status = status, Err(error) => self.notices.error = Some(error) } }
            Msg::NoticesStart(asked) => { self.notices.busy = true; self.notices.error = None; ctx.link().send_future(async move { Msg::NoticesDone(notices::start(asked).await) }); }
            Msg::NoticesStop => { self.notices.busy = true; self.notices.error = None; ctx.link().send_future(async { Msg::NoticesDone(notices::stop().await) }); }
            Msg::Forget => {
                // Los avisos se apagan antes: sin la clave, el equipo ya no aceptaría la petición.
                let on = self.notices.status == Status::On;
                let client = self.client.clone();
                yew::platform::spawn_local(async move { if on { let _ = notices::stop().await; } client::forget_token(); client.stop(); });
                (self.link, self.reason) = (Link::Denied, None);
            }
        }
        true
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let link = ctx.link();
        if self.link == Link::Denied { return html! { <div class="r-app"><Pair reason={self.reason.clone()} /></div> }; }
        let toast = link.callback(Msg::Toast);
        let page = match &self.open {
            Some(id) => html! {
                <Chat key={id.clone()} session={self.sessions.iter().find(|session| session.id == *id).cloned()} detail={self.detail.clone()}
                    desk={Desk { client: self.client.clone(), session: id.clone().into(), toast }} back={link.callback(|_| Msg::Back)} />
            },
            None => html! {
                <div class="r-screen">
                    { self.header() }
                    if self.tab == Tab::Device { { self.device(ctx) } } else if self.link == Link::Connecting && self.sessions.is_empty() {
                        <div class="r-empty">{ art::loader(22) }<span>{ "Conectando con tu PC…" }</span></div>
                    } else {
                        <SessionList sessions={self.sessions.clone()} only_waiting={self.tab == Tab::Waiting} expanded={self.expanded.clone()} toggle={link.callback(Msg::Toggle)}
                            show_waiting={link.callback(|_| Msg::Tab(Tab::Waiting))} open={link.callback(Msg::Open)} client={self.client.clone()} {toast} />
                    }
                    { self.dock(ctx) }
                </div>
            },
        };
        html! {
            <div class="r-app">
                { page }
                if self.link != Link::Online && self.open.is_some() { <div class="r-offline" role="status">{ if self.link == Link::Connecting { "Reconectando…" } else { "Sin conexión con el PC. Reintentando…" } }</div> }
                if let Some((text, _)) = &self.toast { <div class="r-toast" role="alert" onclick={link.callback(|_| Msg::Hush)}>{ text }</div> }
            </div>
        }
    }
}

/// Lo que mide la pantalla, para diagnosticar huecos o recortes en un móvil concreto.
#[component]
fn Screen() -> Html {
    let redraw = use_force_update();
    use_effect_with((), move |()| {
        let mut ears = vec![{ let redraw = redraw.clone(); EventListener::new(&page::window(), "resize", move |_| redraw.force_update()) }];
        if let Some(view) = page::window().visual_viewport() { ears.push(EventListener::new(&view, "resize", move |_| redraw.force_update())); }
        move || drop(ears)
    });
    html! { <div><span class="r-meta">{ "pantalla" }</span><b class="r-mono">{ viewport::report() }</b></div> }
}

/// Un fallo de la página no la deja en blanco y muda: se dice y se ofrece abrirla otra vez.
fn on_failure(failure: &std::panic::PanicHookInfo) {
    console_error_panic_hook::hook(failure);
    if let Some(root) = page::first("#root") { root.set_inner_html("<div class=\"r-app\"><div class=\"r-empty\"><span>La página de trex ha fallado.</span><a class=\"r-btn\" href=\"/\">Abrir otra vez</a></div></div>"); }
}

/// Lo llama el navegador en cuanto la página está cargada.
#[cfg_attr(target_family = "wasm", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    let apple = viewport::is_apple_phone();
    if apple {
        // Safari amplía la página al tocar un campo y no la devuelve a su tamaño. Con `maximum-scale=1` deja de hacerlo, y en
        // iOS el pellizco para ampliar sigue funcionando.
        if let Some(meta) = page::first("meta[name=\"viewport\"]") { let _ = meta.set_attribute("content", &format!("{}, maximum-scale=1", meta.get_attribute("content").unwrap_or_default())); }
        page::toggle_class(&page::root(), "is-ios", true);
        viewport::watch();
    }
    let Some(root) = page::first("#root") else { return };
    yew::set_custom_panic_hook(Box::new(on_failure));
    yew::Renderer::<App>::with_root(root).render();
}
