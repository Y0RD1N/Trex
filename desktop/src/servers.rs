//! Los servidores de otros equipos, desde el lado de la persona: añadir uno, entrar, instalarlo si falta y quitarlo. La visita la lleva
//! [`crate::visit`]; aquí se guarda la lista y se pregunta lo que haga falta, siempre en la misma ventana y solo cuando ella lo pidió.
use std::collections::HashSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_ssh::{Host, Kind as Asked, Question, Trouble};

use crate::home::{Far, Home, State};
use crate::link::{ask_near, Link};
use crate::look::{icon, Look, MONO};
use crate::memo::Memo;
use crate::over::{self, confirm, say, Ask, Sheet};
use crate::settings::parts::{input, labelled, trouble};
use crate::ui::{button, off, scratch, u, Kind};
use crate::visit::{Call, Visit};

/// Donde la ventana apunta la lista.
const LIST: &str = "servidores";
const WIDTH: f32 = 480.;

pub struct Servers {
    link: Link,
    home: Entity<Home>,
    /// Los que se están añadiendo: si no se llega a entrar, no se quedan.
    fresh: HashSet<String>,
    dialog: WeakEntity<Visitor>,
}

struct Shared(Entity<Servers>);
impl Global for Shared {}

/// Empieza a visitar los que ya se añadieron.
pub fn install(link: Link, home: Entity<Home>, cx: &mut App) {
    for one in Memo::get(LIST, cx).as_ref().and_then(Value::as_array).into_iter().flatten() {
        let (Some(key), Ok(host)) = (one["key"].as_str(), serde_json::from_value::<Host>(one.clone())) else { continue };
        let name = one["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(host.name()).to_string();
        home.update(cx, |home, _| home.join(Far::new(key.into(), name, host.clone())));
        link.visit(key, host, false);
    }
    let servers = cx.new(|_| Servers { link, home, fresh: HashSet::new(), dialog: WeakEntity::new_invalid() });
    cx.set_global(Shared(servers));
}

fn with<R>(cx: &mut App, run: impl FnOnce(&mut Servers, &mut Context<Servers>) -> R) -> Option<R> { let servers = cx.try_global::<Shared>()?.0.clone(); Some(servers.update(cx, run)) }

/// La clave con la que se marca todo lo suyo.
fn new_key() -> String {
    use std::hash::{BuildHasher, RandomState};
    format!("{:08x}", RandomState::new().hash_one(std::time::SystemTime::now()) as u32)
}

impl Servers {
    fn keep(&self, cx: &mut App) {
        let list = self.home.read(cx).far.iter().filter(|far| !self.fresh.contains(&far.key)).map(|far| json!({ "key": far.key, "name": far.name, "target": far.host.target, "port": far.host.port })).collect();
        Memo::set(LIST, Value::Array(list), cx);
    }

    fn set(&self, key: &str, state: State, cx: &mut Context<Self>) { self.home.update(cx, |home, cx| { home.change(key, |far| far.state = state); cx.notify(); }); }

    /// Ya se llegó hasta él: se queda en la lista.
    fn settle(&mut self, key: &str, cx: &mut Context<Self>) { if self.fresh.remove(key) { self.keep(cx); } }

    fn part(&mut self, key: &str, cx: &mut Context<Self>) {
        self.link.leave(key);
        self.fresh.remove(key);
        self.home.update(cx, |home, cx| { home.part(key); cx.notify(); });
        self.keep(cx);
    }

    fn has(&self, key: &str, cx: &App) -> bool { self.home.read(cx).far.iter().any(|far| far.key == key) }
}

/// Lo que pasa en una visita. Contesta si se acaba de conectar: lo que se veía de ese equipo hay que volver a seguirlo.
pub fn hear(key: &str, what: Visit, window: &mut Window, cx: &mut App) -> bool {
    let Some(shared) = cx.try_global::<Shared>().map(|shared| shared.0.clone()) else { return false };
    if !shared.read(cx).has(key, cx) { return false; }
    let dialog = shared.read(cx).dialog.upgrade().filter(|dialog| dialog.read(cx).key.as_deref() == Some(key));
    let state = match what {
        Visit::Home(news) => { shared.update(cx, |servers, cx| servers.home.update(cx, |home, cx| { home.change(key, |far| far.update(*news)); cx.notify(); })); return false; }
        // Sin la ventana abierta nadie puede contestar: soltarla es decir que no.
        Visit::Asks(question) => { if let Some(dialog) = dialog { dialog.update(cx, |dialog, cx| dialog.put(question, window, cx)); } return false; }
        Visit::Admitted(done) => {
            if let Some(dialog) = dialog { dialog.update(cx, |dialog, cx| { dialog.admitting = Some(done.map_err(|trouble| trouble.to_string().into())); dialog.hold(window, cx); cx.notify(); }); } else if let Err(why) = done { say(format!("No se pudo preparar la entrada sin contraseña. {why}"), cx); }
            return false;
        }
        Visit::Entering => State::Entering,
        Visit::Installing => State::Installing,
        Visit::On => State::On,
        Visit::Locked => State::Locked,
        Visit::Off(why, again) => State::Off { why, again },
    };
    let on = state == State::On;
    shared.update(cx, |servers, cx| {
        if on || matches!(state, State::Off { why: Trouble::Missing { .. } | Trouble::Old(_), .. }) { servers.settle(key, cx); }
        servers.set(key, state, cx);
    });
    if let Some(dialog) = dialog { dialog.update(cx, |dialog, cx| dialog.moved(window, cx)); }
    if on { detect(key, cx); }
    on
}

/// Qué asistentes hay en ese equipo.
fn detect(key: &str, cx: &mut App) {
    let (answer, key) = (ask_near(&crate::far::tag(Some(key), ""), "assistants", json!({}), cx), key.to_string());
    let Some(home) = cx.try_global::<Shared>().map(|shared| shared.0.read(cx).home.clone()) else { return };
    cx.spawn(async move |cx| if let Ok(Ok(found)) = answer.await { home.update(cx, |home, cx| { home.change(&key, |far| far.assistants = serde_json::from_value(found).ok()); cx.notify(); }); }).detach();
}

/// Cómo va, en pocas palabras.
pub fn told(state: &State) -> SharedString {
    match state {
        State::Entering => "Entrando…".into(),
        State::Installing => "Instalando el servidor…".into(),
        State::On => "Conectado".into(),
        State::Locked => "Pide la contraseña".into(),
        State::Off { why: Trouble::Missing { .. }, .. } => "Falta el servidor de Trex".into(),
        State::Off { why: Trouble::Old(_), .. } => "El servidor es de otra versión".into(),
        State::Off { why: Trouble::Cancelled, .. } => "Sin conexión".into(),
        State::Off { why, .. } => why.to_string().into(),
    }
}

/// Lo que puede hacer la persona para que funcione.
pub fn remedy(state: &State) -> Option<&'static str> {
    match state {
        State::Entering | State::Installing | State::On => None,
        State::Locked => Some("Entrar"),
        State::Off { why: Trouble::Missing { .. }, .. } => Some("Instalar"),
        State::Off { why: Trouble::Old(_), .. } => Some("Actualizar"),
        State::Off { .. } => Some("Reintentar"),
    }
}

/// Abre la ventana para añadir uno.
pub fn add(window: &mut Window, cx: &mut App) { open(None, window, cx); }

/// Abre la ventana de uno que ya está, con lo que le pase. Si solo falta entrar, lo intenta.
pub fn visit(key: &str, window: &mut Window, cx: &mut App) {
    let state = with(cx, |servers, cx| servers.home.read(cx).far.iter().find(|far| far.key == key).map(|far| far.state.clone())).flatten();
    let Some(state) = state else { return };
    open(Some(key.into()), window, cx);
    if remedy(&state).is_some() && !matches!(state, State::Off { why: Trouble::Missing { .. } | Trouble::Old(_), .. }) { call(key, Call::Enter, cx); }
}

fn call(key: &str, what: Call, cx: &mut App) { with(cx, |servers, _| servers.link.call(key, what)); }

pub fn rename(key: &str, name: &str, cx: &mut App) {
    with(cx, |servers, cx| { servers.home.update(cx, |home, cx| { home.change(key, |far| far.name = match name.trim() { "" => far.host.name().into(), name => name.into() }); cx.notify(); }); servers.keep(cx); });
}

/// Pone al día el servidor de un equipo: lo que esté trabajando allí se para, así que antes se pregunta.
pub fn update(key: &str, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut App) {
    let Some((name, working)) = with(cx, |servers, cx| { let home = servers.home.read(cx); home.far.iter().find(|far| far.key == key).map(|far| (far.name.clone(), home.chats.iter().filter(|chat| crate::far::server_of(chat.id()) == Some(key) && chat.status == trex_protocol::SessionStatus::Working).count())) }).flatten() else { return };
    let detail = match working { 0 => "Los chats siguen donde estaban al volver a abrirse.".into(), 1 => "Hay un chat trabajando allí y se parará.".into(), many => format!("Hay {many} chats trabajando allí y se pararán.") };
    let (answer, key) = (confirm(Ask::new(format!("Actualizar el servidor de «{name}»")).message("Se instalará la misma versión que tiene este Trex y el servidor volverá a arrancar.").detail(detail).confirm("Actualizar"), at, cx), key.to_string());
    window.spawn(cx, async move |cx| if answer.await == Ok(true) { let _ = cx.update(|window, cx| { open(Some(key.clone()), window, cx); call(&key, Call::Install, cx); }); }).detach();
}

/// Lo quita de esta ventana. En el otro equipo no cambia nada.
pub fn remove(key: &str, at: Option<Point<Pixels>>, cx: &mut App) {
    let Some(name) = with(cx, |servers, cx| servers.home.read(cx).far.iter().find(|far| far.key == key).map(|far| far.name.clone())).flatten() else { return };
    let (answer, key) = (confirm(Ask::new(format!("Quitar «{name}»")).message("Sus proyectos y sus chats dejarán de verse aquí. En ese equipo no cambia nada: el servidor y los chats siguen.").confirm("Quitar").danger(), at, cx), key.to_string());
    cx.spawn(async move |cx| if answer.await == Ok(true) { cx.update(|cx| with(cx, |servers, cx| servers.part(&key, cx))); }).detach();
}

// --- La ventana ------------------------------------------------------------------------------

struct Visitor {
    home: Entity<Home>,
    /// A cuál se entra. Ninguno mientras se escribe.
    key: Option<String>,
    place: Entity<InputState>,
    name: Entity<InputState>,
    secret: Entity<InputState>,
    /// Lo que `ssh` pregunta ahora.
    question: Option<Question>,
    /// Ya se contestó una contraseña en este intento: si vuelve a preguntar, no valía.
    tried: bool,
    /// Se entró escribiendo la contraseña: se puede ofrecer no volver a hacerlo.
    typed: bool,
    /// La entrada sin contraseña: en marcha, hecha o por qué no.
    admitting: Option<Result<(), SharedString>>,
    asked: bool,
    /// Se acaba de instalar o de poner al día.
    installed: bool,
    /// Lo que está mal escrito.
    wrong: Option<SharedString>,
    focus: FocusHandle,
}

fn open(key: Option<String>, window: &mut Window, cx: &mut App) {
    let Some(shared) = cx.try_global::<Shared>().map(|shared| shared.0.clone()) else { return };
    if let (Some(dialog), Some(_)) = (shared.read(cx).dialog.upgrade(), &key) { if dialog.read(cx).key == key { return; } }
    let (home, title) = { let home = shared.read(cx).home.clone(); let title = key.as_ref().and_then(|key| home.read(cx).far.iter().find(|far| far.key == *key)).map_or_else(|| "Añadir servidor".into(), |far| far.name.clone()); (home, title) };
    let view = cx.new(|cx| {
        let place = cx.new(|cx| InputState::new(window, cx).placeholder("pi@raspberrypi.local"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("raspberrypi"));
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        for field in [&place, &name] {
            cx.subscribe_in(field, window, |visitor: &mut Visitor, field, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    visitor.wrong = None;
                    // El nombre que tendrá si no se escribe otro.
                    if *field == visitor.place { let usual = Host::parse(&visitor.place.read(cx).value()).map_or_else(|_| "raspberrypi".into(), |host| host.name().to_string()); visitor.name.update(cx, |name, cx| name.set_placeholder(usual, window, cx)); }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => visitor.start(window, cx),
                _ => {}
            }).detach();
        }
        cx.subscribe_in(&secret, window, |visitor: &mut Visitor, _, event: &InputEvent, _, cx| if matches!(event, InputEvent::PressEnter { .. }) { visitor.answer(cx) }).detach();
        cx.observe(&home, |_, _, cx| cx.notify()).detach();
        // Al cerrarla se deja de intentar lo que no llegó a entrar.
        cx.on_release(|visitor: &mut Visitor, cx| if let Some(key) = visitor.key.take() { visitor.question = None; with(cx, |servers, cx| if servers.fresh.contains(&key) { servers.part(&key, cx); }); }).detach();
        Visitor { home, key, place, name, secret, question: None, tried: false, typed: false, admitting: None, asked: false, installed: false, wrong: None, focus: cx.focus_handle().tab_stop(true) }
    });
    let first = if view.read(cx).key.is_some() { view.read(cx).focus.clone() } else { view.read(cx).place.focus_handle(cx) };
    shared.update(cx, |servers, _| servers.dialog = view.downgrade());
    over::open(Sheet::titled(title, WIDTH), view, Some(first), cx);
}

impl Visitor {
    fn far<'a>(&self, cx: &'a App) -> Option<&'a Far> { let key = self.key.as_ref()?; self.home.read(cx).far.iter().find(|far| far.key == *key) }

    /// Empieza a entrar en el equipo que se escribió.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key.is_some() { return; }
        let host = match Host::parse(&self.place.read(cx).value()) { Ok(host) => host, Err(why) => { self.wrong = Some(why.into()); cx.notify(); return; } };
        if let Some(known) = self.home.read(cx).far.iter().find(|far| far.host == host) { self.wrong = Some(format!("Ese equipo ya está en la lista: {}.", known.name).into()); cx.notify(); return; }
        let (key, name) = (new_key(), match self.name.read(cx).value().trim() { "" => host.name().to_string(), name => name.to_string() });
        self.home.update(cx, |home, cx| { home.join(Far::new(key.clone(), name.clone(), host.clone())); cx.notify(); });
        self.key = Some(key.clone());
        window.focus(&self.focus, cx);
        cx.defer(move |cx| { with(cx, |servers, _| { servers.fresh.insert(key.clone()); servers.link.visit(&key, host, true); }); over::retitle(name, cx); });
        cx.notify();
    }

    /// Vuelve a los datos de uno al que no se llegó a entrar.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.key.take() else { return };
        self.question = None;
        window.focus(&self.place.focus_handle(cx), cx);
        cx.defer(move |cx| { with(cx, |servers, cx| servers.part(&key, cx)); over::retitle("Añadir servidor", cx); });
        cx.notify();
    }

    fn put(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        self.secret.update(cx, |secret, cx| secret.set_value("", window, cx));
        let first = if question.kind == Asked::Secret { self.secret.focus_handle(cx) } else { self.focus.clone() };
        self.question = Some(question);
        window.defer(cx, move |window, cx| window.focus(&first, cx));
        cx.notify();
    }

    fn answer(&mut self, cx: &mut Context<Self>) {
        let Some(question) = self.question.take() else { return };
        match question.kind {
            Asked::Trust => question.answer("yes".into()),
            Asked::Secret => { let secret = self.secret.read(cx).value().to_string(); (self.tried, self.typed) = (true, true); question.answer(secret); }
        }
        cx.notify();
    }

    /// Lo que se pulsó ya no está: el teclado se queda en la ventana, para que Esc la cierre.
    fn hold(&self, window: &mut Window, cx: &mut Context<Self>) { let focus = self.focus.clone(); window.defer(cx, move |window, cx| window.focus(&focus, cx)); }

    /// Cambió cómo va la visita.
    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.far(cx).map(|far| far.state.clone()) else { return };
        self.question = None;
        if matches!(state, State::Entering | State::Installing) { self.tried = false; }
        if state != State::On { self.hold(window, cx); }
        self.installed |= state == State::Installing;
        if state == State::On {
            self.secret.update(cx, |secret, cx| secret.set_value("", window, cx));
            // Con una clave no hay nada más que preguntar.
            if self.typed { self.hold(window, cx); } else { let (name, installed) = (self.far(cx).map(|far| far.name.clone()).unwrap_or_default(), self.installed); cx.defer(move |cx| { over::close(cx); say(if installed { format!("El servidor de {name} está al día.") } else { format!("Conectado con {name}. Sus proyectos están en la barra lateral.") }, cx); }); }
        }
        cx.notify();
    }

    fn form(&self, look: Look, window: &Window, cx: &mut Context<Self>) -> Div {
        let (place, name) = (input(&self.place, "Equipo", true, self.wrong.is_some(), look, window, cx), input(&self.name, "Nombre", false, false, look, window, cx));
        div().flex().flex_col().gap(u(18.))
            .child(text("Trex entra por SSH, como cuando abres una terminal allí. Ese equipo no abre ningún puerto nuevo, y sus chats siguen aunque cierres esta ventana.", look))
            .child(labelled("Equipo", "Lo mismo que escribes detrás de «ssh». También vale un nombre de tu ~/.ssh/config.", place, look))
            .child(labelled("Nombre", "Cómo se verá en la barra lateral.", name, look))
            .children(self.wrong.clone().map(|why| trouble("equipo-mal", why, look)))
            .child(buttons().child(leave("Cancelar", look)).child(button("conectar", "Conectar", Kind::Primary, look).on_click(cx.listener(|visitor, _, window, cx| visitor.start(window, cx)))))
    }

    fn asking(&self, question: &Question, look: Look, window: &Window, cx: &mut Context<Self>) -> Div {
        let no = button("no-entrar", "Cancelar", Kind::Plain, look).on_click(cx.listener(|visitor, _, window, cx| { visitor.question = None; visitor.hold(window, cx); cx.notify(); }));
        let yes = |label: &'static str, cx: &mut Context<Self>| button("si-entrar", label, Kind::Primary, look).on_click(cx.listener(|visitor, _, _, cx| visitor.answer(cx)));
        match question.kind {
            Asked::Trust => div().flex().flex_col().gap(u(14.))
                .child(text("Es la primera vez que entras en este equipo desde aquí. Esta es su huella:", look))
                .child(div().id("huella").role(Role::Status).aria_label("Huella del equipo").px(u(12.)).py(u(10.)).rounded(u(12.)).border_1().border_color(look.edge).bg(look.inset).font_family(MONO).text_size(u(12.)).line_height(relative(1.5)).text_color(look.text).child(print(&question.prompt)))
                .child(text("Si es tu equipo y estás en tu red, puedes seguir. Para comprobarla, compárala con la que da allí «ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub».", look))
                .child(buttons().child(no).child(yes("Confiar y entrar", cx))),
            Asked::Secret => {
                let (label, hint) = secret_of(&question.prompt, &question.host);
                div().flex().flex_col().gap(u(16.)).child(labelled(label, hint, input(&self.secret, "Contraseña", false, self.tried, look, window, cx), look))
                    .when_some(self.tried.then_some("No es esa. Escríbela otra vez."), |all, why| all.child(trouble("contrasena-mal", why, look)))
                    .child(buttons().child(no).child(yes("Entrar", cx)))
            }
        }
    }
}

fn text(said: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(13.)).line_height(relative(1.55)).text_color(look.muted).child(said.into()) }
fn buttons() -> Div { div().flex().flex_wrap().justify_end().gap(u(8.)).pt(u(4.)) }
fn leave(label: &'static str, look: Look) -> crate::ui::Pressable { button("cerrar-servidor", label, Kind::Plain, look).on_click(|_, _, cx| over::close(cx)) }

/// La huella, de toda la pregunta de `ssh`.
fn print(prompt: &str) -> SharedString { prompt.split_whitespace().find(|word| word.starts_with("SHA256:") || word.starts_with("MD5:")).map_or_else(|| prompt.trim().to_string(), |print| print.trim_end_matches('.').to_string()).into() }

/// Qué hay que escribir. `ssh` también puede pedir la frase de una clave o un código.
fn secret_of(prompt: &str, host: &Host) -> (SharedString, SharedString) {
    let kept = "Trex la recuerda mientras está abierto y no la guarda en el disco.";
    if prompt.contains("passphrase") { return ("Frase de tu clave SSH".into(), kept.into()); }
    if prompt.contains("assword:") { return (format!("Contraseña de {}", host.target).into(), kept.into()); }
    (prompt.trim().trim_end_matches(':').to_string().into(), "Lo pide ese equipo para entrar.".into())
}

impl Render for Visitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let inside = match (&self.question, self.far(cx).map(|far| (far.key.clone(), far.name.clone(), far.host.clone(), far.state.clone()))) {
            (_, None) => self.form(look, window, cx),
            (Some(question), Some(_)) => self.asking(question, look, window, cx),
            (None, Some((key, name, host, state))) => {
                let act = |id: &'static str, label: &'static str, what: Call| { let key = key.clone(); button(id, label, Kind::Primary, look).on_click(move |_, _, cx| call(&key, what, cx)) };
                let body = div().flex().flex_col().gap(u(16.));
                let fresh = cx.try_global::<Shared>().is_some_and(|shared| shared.0.read(cx).fresh.contains(&key));
                match state {
                    State::Entering => body.child(busy(format!("Entrando en {host}…"), look, window, cx)).child(buttons().child(leave("Cancelar", look))),
                    State::Installing => body.child(busy(format!("Instalando el servidor en {name}…"), look, window, cx)).child(text("Puede tardar un par de minutos. Puedes cerrar esto: seguirá sin ti.", look)).child(buttons().child(leave("Cerrar", look))),
                    State::On => {
                        let done = div().flex().items_center().gap(u(10.)).text_size(u(13.)).text_color(look.text).child(icon("check", 16.).text_color(look.ok)).child(format!("Conectado con {name}. Sus proyectos están en la barra lateral."));
                        match &self.admitting {
                            // Se abrió para mirar cómo va: no hizo falta escribir nada.
                            None if !self.typed => body.child(done).child(text(format!("Entra en {host} por SSH."), look)).child(buttons().child(leave("Cerrar", look))
                                .child(button("anadir-proyecto-alli", "Añadir proyecto…", Kind::Primary, look).on_click(move |_, window, cx| { let key = key.clone(); over::then(window, cx, move |window, cx| crate::explore::open(&key, window, cx)); }))),
                            Some(Ok(())) => body.child(done).child(text("La próxima vez entrará sin contraseña.", look)).child(buttons().child(leave("Listo", look))),
                            failed => body.child(done).child(text("Puedes entrar sin contraseña a partir de ahora: ese equipo apuntará la clave SSH de este. Si no tienes ninguna, Trex te hace una en tu carpeta .ssh.", look))
                                .children(failed.as_ref().and_then(|failed| failed.as_ref().err()).map(|why| trouble("sin-clave", why.clone(), look)))
                                .child(buttons().child(leave("Ahora no", look)).child(off(button("sin-contrasena", if self.asked && failed.is_none() { "Preparando…" } else { "Entrar sin contraseña" }, Kind::Primary, look), self.asked && failed.is_none()).on_click(cx.listener(move |visitor, _, _, cx| {
                                    (visitor.asked, visitor.admitting) = (true, None);
                                    with(cx, |servers, _| servers.link.admit(&key));
                                    cx.notify();
                                })))),
                        }
                    }
                    State::Off { why: Trouble::Missing { .. }, .. } => body.child(text(format!("{name} todavía no tiene el servidor de Trex. Se instala en la carpeta de tu usuario, sin permisos de administrador, y arranca solo al encender el equipo."), look))
                        .child(buttons().child(leave("Ahora no", look)).child(act("instalar-servidor", "Instalar", Call::Install))),
                    State::Off { why: why @ Trouble::Old(_), .. } => body.child(text(why.to_string(), look)).child(text("Al actualizarlo, los chats que estén trabajando allí se paran.", look))
                        .child(buttons().child(leave("Ahora no", look)).child(act("actualizar-servidor", "Actualizar", Call::Install))),
                    State::Locked => body.child(text(format!("Hace falta tu contraseña para entrar en {host}."), look)).child(buttons().child(leave("Ahora no", look)).child(act("entrar-servidor", "Entrar", Call::Enter))),
                    State::Off { why, .. } => body.child(trouble("sin-entrar", why.to_string(), look)).child(buttons()
                        .child(if fresh { button("cambiar-datos", "Cambiar los datos", Kind::Plain, look).on_click(cx.listener(|visitor, _, window, cx| visitor.back(window, cx))) } else { leave("Cerrar", look) })
                        .child(act("reintentar-servidor", "Reintentar", Call::Enter))),
                }
            }
        };
        div().id("servidor").track_focus(&self.focus).p(u(20.)).pt(u(16.)).child(inside)
    }
}

fn busy(said: String, look: Look, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    div().id("entrando").role(Role::Status).aria_label(said.clone()).flex().items_center().gap(u(10.)).py(u(6.)).text_size(u(13.)).text_color(look.text).child(scratch("entrando", 14., look.accent_strong, window, cx)).child(said)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn what_ssh_asks_is_put_in_plain_words() {
        let host = Host::parse("pi@casa").unwrap();
        assert_eq!(print("The authenticity of host 'casa' can't be established.\nED25519 key fingerprint is SHA256:abc+/1.\nAre you sure (yes/no)? "), "SHA256:abc+/1");
        assert_eq!(secret_of("pi@casa's password: ", &host).0, "Contraseña de pi@casa");
        assert_eq!(secret_of("Enter passphrase for key '/home/yo/.ssh/id_ed25519': ", &host).0, "Frase de tu clave SSH");
        assert_eq!(secret_of("Verification code: ", &host).0, "Verification code");
    }

    #[test]
    fn each_state_says_what_to_do_about_it() {
        let off = |why| State::Off { why, again: false };
        for (state, what) in [(State::On, None), (State::Entering, None), (State::Locked, Some("Entrar")), (off(Trouble::Missing { system: "Linux".into(), machine: "aarch64".into() }), Some("Instalar")), (off(Trouble::Old("0.20.0".into())), Some("Actualizar")), (off(Trouble::Denied), Some("Reintentar"))] { assert_eq!(remedy(&state), what, "{state:?}"); }
        assert_eq!(new_key().len(), 8);
    }
}
