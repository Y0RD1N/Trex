//! El navegador de pruebas: un Chromium aparte de las cuentas de la persona, que manejan los agentes del chat. Aquí se mira lo que
//! hacen, se toma el control y se revisan pruebas, consola, red, capturas y calidad.
use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use trex_engine::Provider;

use super::items::plain;
use crate::chat::Chat;
use crate::git::{answer, Seen};
use crate::home::{emblem, product, Home};
use crate::link::run;
use crate::look::{icon, Icon, Look, MONO};
use crate::ui::{low_shadow, off, picker, press, scratch, tip, u, Choice, Pressable};

/// Con menos alto que esto se aprieta todo para que la página tenga sitio.
const LOW: f32 = 500.;
/// Con menos ancho que esto se quitan etiquetas; con menos aún, también botones.
const SNUG: f32 = 560.;
const TIGHT: f32 = 395.;
/// Lo más que se pega de una vez, en bytes.
const PASTE: usize = 16_000;
/// Cuánto se espera entre dos movimientos del ratón.
const STEP: Duration = Duration::from_millis(25);

/// Pidió, o dejó, todo el ancho del chat.
pub struct Widened;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status { enabled: bool, lab_enabled: bool, port: u16, error: Option<String> }

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Page { id: String, url: String, title: String }

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Step { id: u64, op: String, label: String, ms: u64, ok: bool, error: Option<String> }

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Dialog { r#type: String, message: String, default: String }

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Line { r#type: String, text: String, at: Option<String> }

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Call { method: String, url: String, status: Option<u16>, error: Option<String>, canceled: Option<String>, body: Option<String>, ms: Option<f64>, bytes: Option<f64> }

/// Lo que se sabe de una sesión en marcha.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Frame {
    stamp: String, image: Option<String>, tabs: Vec<Page>, target: String, manual: bool, mobile: bool, width: f32, height: f32, dark: bool, stalled: bool,
    cursor: Option<(f32, f32)>, dialog: Option<Dialog>, steps: Vec<Step>, shots: Vec<u64>, console: Vec<Line>, network: Vec<Call>,
}

/// Lo que contesta el servidor al preguntar por la pantalla.
#[derive(Debug, PartialEq)]
enum News { Same, Stopped, Live(Box<Frame>) }

fn news(value: Value) -> Result<News, String> {
    if value["unchanged"] == true { return Ok(News::Same); }
    if value["running"] != true { return Ok(News::Stopped); }
    serde_json::from_value(value).map(|frame| News::Live(Box::new(frame))).map_err(|_| "No se entendió la respuesta del navegador.".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section { Tests, Console, Network, Shots, Quality }

const SECTIONS: [(Section, &str); 5] = [(Section::Tests, "Pruebas"), (Section::Console, "Consola"), (Section::Network, "Red"), (Section::Shots, "Capturas"), (Section::Quality, "Calidad")];
/// Los tamaños de pantalla que se prueban.
const SIZES: [(&str, &str, u16, u16, &str); 4] = [("mobile", "Móvil", 390, 844, "mobile"), ("tablet", "Tableta", 820, 1180, "tablet"), ("desktop", "Escritorio", 1280, 800, "desktop"), ("wide", "Pantalla ancha", 1920, 1080, "desktop")];

/// Lo que se escribe en la barra, como dirección. Sin protocolo, se prueba con `http`.
fn address(raw: &str) -> Result<Option<String>, &'static str> {
    let raw = raw.trim();
    let scheme = raw.split_once(':').filter(|(name, rest)| name.starts_with(|letter: char| letter.is_ascii_alphabetic()) && name.chars().all(|letter| letter.is_ascii_alphanumeric() || "_+.-".contains(letter)) && !rest.starts_with(|letter: char| letter.is_ascii_digit()));
    let web = ["http://", "https://"].iter().any(|start| raw.get(..start.len()).is_some_and(|head| head.eq_ignore_ascii_case(start)));
    match scheme { _ if raw.is_empty() => Ok(None), Some(_) if !web => Err("Usa una dirección HTTP o HTTPS."), _ if web => Ok(Some(raw.into())), _ => Ok(Some(format!("http://{raw}"))) }
}

/// Lo que hace una tecla en la página: una orden o un texto. Copiar, cortar y pegar siguen siendo del equipo.
fn typed(stroke: &Keystroke) -> Option<Value> {
    let held = stroke.modifiers;
    // AltGr llega como Ctrl+Alt, pero escribe: así se teclean @, # o [ en un teclado español.
    let writes = stroke.key_char.as_ref().filter(|text| !text.is_empty() && !text.chars().any(char::is_control) && !held.platform && held.control == held.alt);
    let name = match stroke.key.as_str() { "enter" => "Enter", "backspace" => "Backspace", "delete" => "Delete", "tab" => "Tab", "left" => "ArrowLeft", "right" => "ArrowRight", "up" => "ArrowUp", "down" => "ArrowDown", "home" => "Home", "end" => "End", "pageup" => "PageUp", "pagedown" => "PageDown", _ => "" };
    if name.is_empty() { if let Some(text) = writes { return Some(json!({ "action": "type", "text": text })); } }
    let letter = if stroke.key == "space" { "Space".to_string() } else if stroke.key.chars().count() == 1 { stroke.key.clone() } else { String::new() };
    let shortcut = held.control || held.platform || held.alt;
    if name.is_empty() && (!shortcut || letter.is_empty() || (held.control || held.platform) && ["c", "x", "v"].contains(&letter.as_str())) { return None; }
    let key = if name.is_empty() { letter } else { name.into() };
    let parts = [(held.control, "Control"), (held.platform, "Meta"), (held.alt, "Alt"), (held.shift, "Shift")].into_iter().filter(|(on, _)| *on).map(|(_, name)| name.to_string()).chain([key]);
    Some(json!({ "action": "key", "key": parts.collect::<Vec<_>>().join("+") }))
}

/// De la ventana a un punto de la página que se prueba.
fn spot(at: Point<Pixels>, shown: Bounds<Pixels>, page: (f32, f32)) -> (f32, f32) { ((at.x - shown.origin.x) / shown.size.width * page.0, (at.y - shown.origin.y) / shown.size.height * page.1) }

/// El porcentaje con el que cambió una captura.
fn changed(percent: f64) -> String { if percent == 0. { "Sin diferencias".into() } else { format!("Cambió el {} %", trex_engine::chat::format::format_number_up_to(percent, 2)) } }

struct Preview { id: u64, image: Arc<Image>, bytes: Arc<Vec<u8>> }
struct Difference { percent: f64, image: Option<Arc<Image>>, note: Option<String> }

pub struct Lab {
    chat: Entity<Chat>,
    home: Entity<Home>,
    /// De qué chat se miran las pruebas: el propio u otro del proyecto.
    session: String,
    pub wide: bool,
    seen: Seen,
    status: Option<Status>,
    frame: Option<Box<Frame>>,
    picture: Option<Arc<RenderImage>>,
    address: Entity<InputState>,
    /// Se está escribiendo una dirección: la de la página no la pisa.
    writing: bool,
    /// La dirección que se escriba se abre en otra pestaña.
    fresh: bool,
    reply: Entity<InputState>,
    section: Section,
    fold: bool,
    trouble: Option<SharedString>,
    busy: bool,
    inspect: bool,
    selection: Option<String>,
    previews: Vec<Preview>,
    difference: Option<Difference>,
    marked: bool,
    review: Option<Vec<SharedString>>,
    confirm: bool,
    open: HashSet<SharedString>,
    /// Cada repaso de la pantalla anula el anterior.
    round: u64,
    queue: VecDeque<Map<String, Value>>,
    sending: bool,
    dragging: bool,
    wheel: Option<std::time::Instant>,
    /// Dónde se ve la página, y lo que ocupa el panel.
    shown: Rc<Cell<Bounds<Pixels>>>,
    room: Rc<Cell<f32>>,
    /// El hueco en el que ha de caber la página entera.
    space: Rc<Cell<Size<Pixels>>>,
    /// Lo alto que es el panel: con la ventana dividida, mucho menos que ella.
    deep: Rc<Cell<f32>>,
    focus: FocusHandle,
}

impl EventEmitter<Widened> for Lab {}

fn decoded(data: &str) -> Option<Vec<u8>> { base64::engine::general_purpose::STANDARD.decode(data).ok() }

impl Lab {
    pub fn new(chat: Entity<Chat>, home: Entity<Home>, seen: Seen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("http://localhost:5173"));
        let reply = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&address, window, |lab, field, event: &InputEvent, window, cx| match event {
            InputEvent::Change => { let page = lab.url(); if field.read(cx).value() != page { lab.writing = true; } cx.notify(); }
            InputEvent::PressEnter { .. } => lab.go(window, cx),
            _ => {}
        }).detach();
        cx.subscribe_in(&reply, window, |lab, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { lab.reply(true, window, cx); }).detach();
        let session = chat.read(cx).id.clone();
        let mut lab = Self { chat, home, session, wide: false, seen, status: None, frame: None, picture: None, address, writing: false, fresh: false, reply, section: Section::Tests, fold: false, trouble: None, busy: false, inspect: false, selection: None,
            previews: Vec::new(), difference: None, marked: false, review: None, confirm: false, open: HashSet::new(), round: 0, queue: VecDeque::new(), sending: false, dragging: false, wheel: None, shown: Rc::default(), room: Rc::new(Cell::new(600.)), space: Rc::default(), deep: Rc::new(Cell::new(800.)), focus: cx.focus_handle() };
        lab.watch(window, cx);
        lab
    }

    fn enabled(&self) -> bool { self.status.as_ref().is_some_and(|status| status.lab_enabled) }
    fn manual(&self) -> bool { self.frame.as_ref().is_some_and(|frame| frame.manual) }
    fn low(&self) -> bool { self.deep.get() < LOW }
    fn url(&self) -> String { self.frame.as_ref().and_then(|frame| frame.tabs.iter().find(|tab| tab.id == frame.target)).map(|tab| tab.url.clone()).filter(|url| url != "about:blank").unwrap_or_default() }

    // --- La pantalla ------------------------------------------------------------------------

    /// Mira la pantalla mientras el panel está a la vista, sin acumular imágenes. En segundo plano el agente sigue sin que se capture.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.round += 1;
        let round = self.round;
        cx.spawn_in(window, async move |lab, cx| {
            let (mut stamp, mut idle, mut pace, mut checked) = (String::new(), 0, 275, 0u8);
            loop {
                let Ok(Some((looking, read, session))) = lab.update(cx, |lab, cx| (lab.round == round).then(|| ((lab.seen)(cx), lab.enabled() && lab.previews.is_empty(), lab.session.clone()))) else { return };
                let mut wait = 300;
                // Si se activa desde Ajustes o desde otra ventana se nota aquí.
                if looking && checked == 0 {
                    let Ok(asked) = cx.update(|_, cx| run("browser_bridge_status", json!({}), cx)) else { return };
                    let status = answer::<Status>(asked).await;
                    if lab.update_in(cx, |lab, window, cx| lab.know(status, window, cx)).is_err() { return; }
                }
                if looking { checked = (checked + 1) % if read { 20 } else { 10 }; }
                if looking && read {
                    let Ok(asked) = cx.update(|_, cx| run("browser_lab", json!({ "session": session, "op": "frame", "args": { "stamp": stamp } }), cx)) else { return };
                    let read = answer::<Value>(asked).await.and_then(news);
                    let picture = match &read {
                        Ok(News::Live(frame)) => match &frame.image {
                            Some(data) => {
                                let (data, Ok(drawing)) = (data.clone(), cx.update(|_, cx| cx.svg_renderer())) else { return };
                                cx.background_executor().spawn(async move { Image::from_bytes(ImageFormat::Jpeg, decoded(&data)?).to_image_data(drawing).ok() }).await
                            }
                            None => None,
                        },
                        _ => None,
                    };
                    wait = match &read {
                        Ok(News::Same) => { idle += 1; if idle > 8 { 800 } else { pace } }
                        Ok(News::Stopped) => { (idle, stamp) = (0, String::new()); 1200 }
                        Ok(News::Live(frame)) => { idle = 0; stamp.clone_from(&frame.stamp); pace = if frame.manual { 115 } else { 275 }; pace }
                        Err(_) => 3000,
                    };
                    if lab.update_in(cx, |lab, window, cx| if lab.round == round { lab.see(read, picture, window, cx); }).is_err() { return; }
                }
                cx.background_executor().timer(Duration::from_millis(wait)).await;
            }
        }).detach();
    }

    fn know(&mut self, status: Result<Status, String>, window: &mut Window, cx: &mut Context<Self>) {
        match status {
            Ok(status) => {
                if self.status.as_ref() == Some(&status) { return; }
                if !status.lab_enabled { self.stop(window, cx); self.previews.clear(); }
                self.status = Some(status);
            }
            Err(why) => self.trouble = Some(why.into()),
        }
        cx.notify();
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame = None;
        if let Some(gone) = self.picture.take() { cx.drop_image(gone, Some(window)); }
        self.name(window, cx);
    }

    fn see(&mut self, read: Result<News, String>, picture: Option<Arc<RenderImage>>, window: &mut Window, cx: &mut Context<Self>) {
        match read {
            Ok(News::Same) => return,
            Ok(News::Stopped) => { if self.frame.is_none() { return; } self.stop(window, cx); }
            Ok(News::Live(frame)) => {
                let asked = |frame: &Option<Box<Frame>>| frame.as_ref().and_then(|frame| frame.dialog.clone());
                let before = asked(&self.frame);
                self.frame = Some(frame);
                if let Some(dialog) = asked(&self.frame).filter(|dialog| before.as_ref() != Some(dialog)) {
                    self.reply.update(cx, |reply, cx| reply.set_value(dialog.default.clone(), window, cx));
                    if dialog.r#type == "prompt" { let focus = self.reply.focus_handle(cx); window.focus(&focus, cx); }
                }
                // La anterior se suelta: si no, cada imagen se quedaría en la tarjeta gráfica.
                if let Some(gone) = std::mem::replace(&mut self.picture, picture) { cx.drop_image(gone, Some(window)); }
                self.name(window, cx);
            }
            Err(why) => self.trouble = Some(why.into()),
        }
        cx.notify();
    }

    /// La dirección de la página, si no se está escribiendo otra.
    fn name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url();
        if !self.writing && self.address.read(cx).value() != url { self.address.update(cx, |field, cx| field.set_value(url, window, cx)); }
    }

    // --- Lo que se pide ---------------------------------------------------------------------

    fn act(&mut self, op: &'static str, args: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return; }
        (self.busy, self.trouble, self.selection) = (true, None, None);
        let asked = match (&self.status, op) {
            (Some(status), "enable") => run("browser_bridge_configure", json!({ "settings": { "enabled": status.enabled, "port": status.port, "labEnabled": true } }), cx),
            _ => run("browser_lab", json!({ "session": self.session, "op": op, "args": args }), cx),
        };
        let session = self.session.clone();
        cx.spawn_in(window, async move |lab, cx| {
            let answered = answer::<Value>(asked).await;
            let _ = lab.update_in(cx, |lab, window, cx| {
                lab.busy = false;
                match answered {
                    _ if lab.session != session => {}
                    Err(why) => lab.trouble = Some(why.into()),
                    Ok(value) => lab.done(op, value, window, cx),
                }
                lab.watch(window, cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn done(&mut self, op: &str, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        match op {
            "enable" => self.know(serde_json::from_value(value).map_err(|_| "No se entendió la respuesta del servidor.".into()), window, cx),
            "open" | "switch" | "close" => { (self.writing, self.confirm) = (false, false); if op == "close" { self.stop(window, cx); } self.name(window, cx); }
            "screenshot" => (self.section, self.fold) = (Section::Shots, false),
            "audit" => self.review = Some(value["text"].as_str().unwrap_or_default().lines().skip(1).map(|line| line.to_string().into()).collect()),
            "inspect" => (self.inspect, self.selection) = (false, value["selector"].as_str().filter(|text| !text.is_empty()).map(String::from)),
            _ => {}
        }
    }

    fn dispatch(&mut self, action: &'static str, window: &mut Window, cx: &mut Context<Self>) { self.act("act", json!({ "action": action }), window, cx); }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match address(&self.address.read(cx).value()) {
            Err(why) => { self.trouble = Some(why.into()); cx.notify(); }
            Ok(None) => {}
            Ok(Some(url)) => {
                self.previews.clear();
                let fresh = std::mem::take(&mut self.fresh) && self.frame.is_some();
                self.act("open", json!({ "url": url, "newTab": fresh }), window, cx);
            }
        }
    }

    fn reply(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.frame.as_ref().and_then(|frame| frame.dialog.clone()) else { return };
        let args = if !yes { json!({ "action": "dismiss" }) } else if dialog.r#type == "prompt" { json!({ "action": "accept", "text": self.reply.read(cx).value() }) } else { json!({ "action": "accept" }) };
        self.act("act", args, window, cx);
    }

    /// Enseña una captura o compara dos.
    fn show(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        (self.trouble, self.difference, self.marked) = (None, None, false);
        let ask = |op: &str, args: Value, cx: &App| run("browser_lab", json!({ "session": self.session, "op": op, "args": args }), cx);
        let saved: Vec<_> = ids.iter().map(|id| (*id, ask("saved", json!({ "id": id }), cx))).collect();
        let compared = (ids.len() == 2).then(|| ask("compare", json!({ "before": ids[0], "after": ids[1] }), cx));
        cx.spawn_in(window, async move |lab, cx| {
            let mut previews = Vec::new();
            for (id, asked) in saved {
                let read = answer::<String>(asked).await.and_then(|data| decoded(&data).ok_or_else(|| "La captura no se pudo leer.".to_string()));
                match read {
                    Ok(bytes) => previews.push(Preview { id, image: Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone())), bytes: Arc::new(bytes) }),
                    Err(why) => { let _ = lab.update(cx, |lab, cx| { lab.trouble = Some(why.into()); cx.notify(); }); return; }
                }
            }
            if lab.update(cx, |lab, cx| { lab.previews = previews; cx.notify(); }).is_err() { return; }
            let Some(compared) = compared else { return };
            let compared = answer::<Value>(compared).await;
            let _ = lab.update(cx, |lab, cx| {
                match compared {
                    Ok(value) => lab.difference = Some(Difference { percent: value["percent"].as_f64().unwrap_or_default(), image: value["image"]["data"].as_str().and_then(decoded).map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes))), note: value["note"].as_str().filter(|note| !note.is_empty()).map(String::from) }),
                    Err(why) => lab.trouble = Some(why.into()),
                }
                cx.notify();
            });
        }).detach();
    }

    fn keep(&self, preview: &Preview, cx: &mut Context<Self>) {
        let (chosen, bytes) = (cx.prompt_for_new_path(&crate::files::downloads(), Some(&format!("trex-{}.png", preview.id))), preview.bytes.clone());
        cx.spawn(async move |lab, cx| {
            let Ok(Ok(Some(to))) = chosen.await else { return };
            if let Err(why) = cx.background_executor().spawn(async move { std::fs::write(to, bytes.as_slice()) }).await { let _ = lab.update(cx, |lab, cx| { lab.trouble = Some(format!("No se pudo guardar la captura: {why}").into()); cx.notify(); }); }
        }).detach();
    }

    fn look_at(&mut self, session: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.session == session { return; }
        self.stop(window, cx);
        (self.session, self.writing, self.fresh, self.trouble, self.busy, self.inspect, self.selection, self.confirm, self.review) = (session, false, false, None, false, false, None, false, None);
        self.previews.clear();
        self.queue.clear();
        self.name(window, cx);
        self.watch(window, cx);
        cx.notify();
    }

    // --- Tomar el control -------------------------------------------------------------------

    /// Lo que hace la persona llega a la página en orden y de uno en uno. Si va más lenta que el ratón, de dos movimientos seguidos
    /// solo cuenta el último.
    fn send(&mut self, args: Value, window: &mut Window, cx: &mut Context<Self>) {
        let (Value::Object(mut args), Some(frame)) = (args, &self.frame) else { return };
        args.extend([("manualInput".into(), json!(true)), ("target".into(), json!(frame.target))]);
        let moves = |args: &Map<String, Value>| args.get("action").is_some_and(|action| action == "move");
        if moves(&args) && self.queue.back().is_some_and(moves) { self.queue.pop_back(); }
        self.queue.push_back(args);
        if std::mem::replace(&mut self.sending, true) { return; }
        cx.spawn_in(window, async move |lab, cx| loop {
            let next = lab.update(cx, |lab, cx| {
                let next = lab.queue.pop_front();
                lab.sending = next.is_some();
                next.map(|args| (moves(&args), run("browser_lab", json!({ "session": lab.session, "op": "act", "args": args }), cx)))
            });
            let Ok(Some((moving, asked))) = next else { return };
            if let Err(why) = answer::<Value>(asked).await { if lab.update(cx, |lab, cx| { lab.trouble = Some(why.into()); cx.notify(); }).is_err() { return; } }
            if moving { cx.background_executor().timer(STEP).await; }
        }).detach();
    }

    fn point(&self, action: &str, at: Point<Pixels>, more: Value, window: &mut Window, cx: &mut Context<Self>) -> Option<Value> {
        let _ = (window, cx);
        let frame = self.frame.as_ref()?;
        let (x, y) = spot(at, self.shown.get(), (frame.width, frame.height));
        let mut all = json!({ "action": action, "x": x, "y": y });
        if let (Some(all), Value::Object(more)) = (all.as_object_mut(), more) { all.extend(more); }
        Some(all)
    }

    fn mouse(&mut self, action: &str, at: Point<Pixels>, more: Value, window: &mut Window, cx: &mut Context<Self>) { if let Some(args) = self.point(action, at, more, window, cx) { self.send(args, window, cx); } }

    fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.manual() || !self.focus.is_focused(window) { return; }
        let stroke = &event.keystroke;
        if stroke.key == "escape" { window.blur(cx); cx.stop_propagation(); return; }
        if stroke.key == "v" && (stroke.modifiers.control || stroke.modifiers.platform) && !stroke.modifiers.alt {
            let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()).filter(|text| !text.is_empty()) else { return };
            cx.stop_propagation();
            if text.len() > PASTE { self.trouble = Some("El texto pegado supera 16 KB.".into()); cx.notify(); } else { self.send(json!({ "action": "paste", "text": text }), window, cx); }
            return;
        }
        if let Some(args) = typed(stroke) { self.send(args, window, cx); cx.stop_propagation(); }
    }

    // --- Lo que se ve -----------------------------------------------------------------------

    /// Un botón del panel: gris, y con el acento si está puesto.
    fn control(&self, id: impl Into<ElementId>, label: impl Into<SharedString>, on: Option<bool>, idle: bool, look: Look) -> Pressable {
        let button = press(id, label, look).flex_none().h(u(29.)).px(u(if self.room.get() < TIGHT { 3. } else if self.room.get() < SNUG { 5. } else { 7. })).gap(u(6.)).rounded(u(7.)).justify_center().text_color(look.muted)
            .when_some(on, |button, on| button.aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })).when(on == Some(true), |button| button.bg(look.accent.opacity(0.12)).text_color(look.accent_strong));
        off(button, idle).when(!idle, |button| button.hover(move |button| button.bg(look.hover).text_color(look.text)))
    }

    fn strip(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let (snug, tight) = (self.room.get() < SNUG, self.room.get() < TIGHT);
        let tabs = match &self.frame {
            None => div().flex().items_center().gap(u(6.)).when(!tight, |row| row.child(icon("globe", 16.)).child("Sesión aislada")).text_color(look.muted).whitespace_nowrap().into_any_element(),
            Some(frame) => div().flex().items_center().gap(u(4.)).min_w_0().children(frame.tabs.iter().map(|tab| {
                let (on, one, id, gone) = (tab.id == frame.target && self.previews.is_empty(), frame.tabs.len() == 1, tab.id.clone(), tab.id.clone());
                let title = if tab.title.is_empty() { &tab.url } else { &tab.title };
                div().flex().items_center().gap(px(1.)).min_w(u(72.)).max_w(u(185.)).flex_shrink_1().rounded(u(8.)).when(on, |tab| tab.bg(look.hover).text_color(look.text))
                    .child(tip(self.control(SharedString::from(format!("pagina-{id}")), title.clone(), None, false, look), tab.url.clone()).flex_1().min_w_0().justify_start().when(on, |tab| tab.text_color(look.text)).child(icon("globe", 14.)).child(div().min_w_0().truncate().child(title.clone()))
                        .on_click(cx.listener(move |lab, _, window, cx| { lab.previews.clear(); if lab.frame.as_ref().is_some_and(|frame| frame.target != id) { lab.act("switch", json!({ "id": id }), window, cx); } cx.notify(); })))
                    .when(!one, |tab| tab.child(tip(self.control(SharedString::from(format!("cerrar-pagina-{gone}")), "Cerrar pestaña", None, false, look), "Cerrar pestaña").px(u(4.)).child(icon("close", 12.)).on_click(cx.listener(move |lab, _, window, cx| lab.act("close_tab", json!({ "id": gone }), window, cx)))))
            })).child(tip(self.control("otra-pagina", "Nueva pestaña", None, false, look), "Abrir una URL en otra pestaña").child(icon("plus", 16.)).on_click(cx.listener(|lab, _, window, cx| {
                lab.previews.clear();
                (lab.fresh, lab.writing) = (true, true);
                lab.address.update(cx, |field, cx| field.set_value("", window, cx));
                let focus = lab.address.focus_handle(cx);
                window.focus(&focus, cx);
                cx.notify();
            }))).into_any_element(),
        };
        let manual = self.manual();
        let say = if manual { "Devolver el control al agente" } else { "Pausar al agente y tomar el control" };
        let live = self.frame.is_some().then(|| tip(self.control("control-del-navegador", say, Some(manual), self.busy, look), say).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(look.accent_strong)
            .child(div().size(u(6.)).rounded_full().bg(look.accent_strong).shadow(vec![BoxShadow { color: look.accent.opacity(0.12), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(3.), inset: false }])).child(if manual { "Tu control ▶" } else { "En vivo Ⅱ" })
            .when(!self.busy, |button| button.on_click(cx.listener(move |lab, _, window, cx| lab.act("manual", json!({ "value": !manual }), window, cx)))));
        div().flex_none().flex().items_center().min_w_0().gap(u(if snug { 2. } else { 4. })).px(u(if snug { 5. } else { 10. })).py(u(if self.low() { 3. } else { 7. })).border_b_1().border_color(look.subtle).when(snug, |row| row.text_size(u(if tight { 11. } else { 12. })))
            .child(div().id("paginas-de-prueba").flex_1().min_w_0().overflow_x_scroll().child(tabs)).children(live).child(self.sessions(tight, look, cx))
            .child({ let (mark, say) = if self.wide { ("minimize", "Volver al chat") } else { ("maximize", "Ampliar navegador") }; tip(self.control("ampliar-navegador", say, None, false, look), say).child(icon(mark, 16.)).on_click(cx.listener(|lab, _, _, cx| { lab.wide = !lab.wide; cx.emit(Widened); cx.notify(); })) })
    }

    /// De qué chat se miran las pruebas.
    fn sessions(&self, tight: bool, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let (home, own) = (self.home.read(cx), self.chat.read(cx));
        let named = |id: &str, provider: Provider, title: &str| {
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            Choice::new(id.to_string(), if title.is_empty() { "Chat sin título".to_string() } else { title }).detail(product(provider)).mark(emblem(provider))
        };
        let project = home.chat(&own.id).map(|open| open.tab.project_id.clone());
        let choices: Vec<Choice> = std::iter::once(named(&own.id, own.provider, "Este chat")).chain(project.iter().flat_map(|project| home.of_project(project)).filter(|open| open.id() != own.id).map(|open| named(open.id(), open.provider, &open.title))).collect();
        let now = choices.iter().find(|choice| choice.value == self.session).unwrap_or(&choices[0]);
        let trigger = tip(press("sesion-de-pruebas", format!("Sesión de pruebas: {}", now.label), look), format!("{} · {}", now.detail.clone().unwrap_or_default(), now.label)).flex_none().max_w(u(if tight { 115. } else { (self.room.get() * 0.32).clamp(125., 200.) })).h(u(29.)).px(u(if tight { 4. } else { 7. })).gap(u(if tight { 4. } else { 6. })).rounded(u(7.)).text_size(u(12.)).hover(move |button| button.bg(look.hover))
            .children(now.mark.map(|mark| icon(mark, 15.).text_color(look.muted))).child(div().min_w_0().truncate().child(now.label.clone())).child(down(12., look.dim));
        let lab = cx.entity();
        picker("sesion-de-pruebas", "Sesión de pruebas", choices, &self.session, 328., trigger, look, move |session, window, cx| lab.update(cx, |lab, cx| lab.look_at(session.to_string(), window, cx)))
    }

    fn bar(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (snug, tight, live, away) = (self.room.get() < SNUG, self.room.get() < TIGHT, self.frame.is_some(), !self.previews.is_empty());
        let here = self.address.focus_handle(cx).contains_focused(window, cx);
        let nothing = self.address.read(cx).value().trim().is_empty() || self.busy;
        let nav = |id: &'static str, say: &'static str, mark: Icon, action: &'static str, cx: &mut Context<Self>| { let idle = !live || self.busy || away; tip(self.control(id, say, None, idle, look), say).child(mark).when(!idle, |button| button.on_click(cx.listener(move |lab, _, window, cx| lab.dispatch(action, window, cx)))) };
        let field = div().flex_1().min_w_0().mx(u(if snug { 0. } else { 3. })).pl(u(if snug { 5. } else { 10. })).pr(u(3.)).py(u(2.)).flex().items_center().gap(u(6.)).rounded(u(9.)).border_1().border_color(if here { look.accent_strong } else { look.subtle }).bg(look.app)
            // Con Escape se vuelve a la dirección de la página, sin cerrar el panel.
            .capture_key_down(cx.listener(|lab, event: &KeyDownEvent, window, cx| if event.keystroke.key == "escape" { (lab.writing, lab.fresh) = (false, false); lab.name(window, cx); cx.stop_propagation(); cx.notify(); }))
            .when(!tight, |field| field.child(icon("shield", 14.).text_color(look.accent_strong)))
            .child(div().flex_1().min_w_0().child(Input::new(&self.address).appearance(false).bordered(false).p_0().h(u(25.)).font_family(MONO).text_size(u(if snug { 11. } else { 12. })).aria_label("Dirección de prueba")))
            .child(self.control("abrir-direccion", "Abrir dirección", None, nothing, look).child(icon("arrow-right", 14.)).when(!nothing, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.go(window, cx)))));
        let back = icon("arrow-right", 16.).with_transformation(Transformation::rotate(percentage(0.5)));
        div().flex_none().flex().items_center().min_w_0().gap(u(if snug { 2. } else { 4. })).px(u(if snug { 5. } else { 10. })).py(u(if self.low() { 3. } else { 7. }))
            .child(nav("pagina-atras", "Atrás", back, "back", cx)).when(!snug, |bar| bar.child(nav("pagina-adelante", "Adelante", icon("arrow-right", 16.), "forward", cx))).when(!tight, |bar| bar.child(nav("recargar-pagina", "Recargar", icon("refresh", 16.), "reload", cx)))
            .child(field).when_some(self.frame.as_ref(), |bar, frame| {
                let (idle, dark) = (self.busy || away, frame.dark);
                let now = SIZES.iter().find(|(.., width, height, _)| (f32::from(*width), f32::from(*height)) == (frame.width, frame.height));
                let (about, own) = (format!("{} × {}", frame.width, frame.height), if frame.mobile { "mobile" } else { "desktop" });
                let mut choices: Vec<Choice> = SIZES.iter().map(|(value, label, width, height, mark)| Choice::new(*value, *label).detail(format!("{width} × {height}")).mark(mark)).collect();
                if now.is_none() { choices.push(Choice::new("custom", "A medida").detail(about.clone()).mark(own)); }
                let trigger = tip(self.control("tamano-de-pantalla", format!("Tamaño de pantalla · {about}"), None, idle, look), format!("{} · {about}", now.map_or("A medida", |(_, label, ..)| label))).px(u(5.)).gap(u(2.)).child(icon(now.map_or(own, |(.., mark)| mark), 16.)).child(down(12., look.dim));
                let lab = cx.entity();
                let sizes = if idle { trigger.into_any_element() } else { picker("tamano-de-pantalla", "Tamaño de pantalla", choices, now.map_or("custom", |(value, ..)| value), 240., trigger, look, move |preset, window, cx| if preset != "custom" { lab.update(cx, |lab, cx| lab.act("device", json!({ "preset": preset }), window, cx)); }).into_any_element() };
                bar.child(sizes)
                    .child(tip(self.control("tema-de-la-pagina", "Tema oscuro de la página", Some(dark), idle, look), if dark { "Probar en tema claro" } else { "Probar en tema oscuro" }).child(icon(if dark { "sun" } else { "moon" }, 16.)).when(!idle, |button| button.on_click(cx.listener(move |lab, _, window, cx| lab.act("device", json!({ "dark": !dark }), window, cx)))))
                    .child(tip(self.control("inspeccionar", "Inspeccionar elemento", Some(self.inspect), away, look), "Inspeccionar elemento").child(icon("inspect", 16.)).when(!away, |button| button.on_click(cx.listener(|lab, _, _, cx| { lab.inspect = !lab.inspect; cx.notify(); }))))
                    .child(tip(self.control("guardar-captura", "Guardar captura", None, idle, look), "Guardar captura").child(icon("camera", 16.)).when(!idle, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.act("screenshot", json!({}), window, cx)))))
                    .child(tip(self.control("cerrar-prueba", "Cerrar sesión de prueba", None, false, look), "Cerrar sesión de prueba").child(icon("stop", 14.)).on_click(cx.listener(|lab, _, _, cx| { lab.confirm = !lab.confirm; cx.notify(); })))
            })
    }

    fn notice(&self, look: Look) -> Div { div().flex_none().flex().items_center().gap(u(6.)).min_w_0().px(u(12.)).py(u(4.)).border_b_1().border_color(look.subtle).text_size(u(12.)) }

    fn primary(&self, id: &'static str, label: &'static str, look: Look) -> Pressable {
        off(press(id, label, look), self.busy).justify_center().px(u(14.)).py(u(8.)).rounded(u(7.)).bg(look.accent.opacity(0.12)).text_color(look.accent_strong).font_weight(FontWeight::SEMIBOLD).when(!self.busy, |button| button.hover(move |button| button.bg(look.hover).text_color(look.text))).child(label)
    }

    /// El centro del panel cuando no hay página que ver.
    fn welcome(&self, inside: Vec<AnyElement>) -> Div { div().size_full().flex().items_center().justify_center().child(div().id("aviso-del-navegador").max_w(u(410.)).max_h_full().overflow_y_scroll().p(u(if self.low() { 8. } else { 20. })).flex().flex_col().items_center().gap(u(if self.low() { 6. } else { 12. })).text_center().children(inside)) }

    fn viewport(&self, frame: &Frame, picture: Arc<RenderImage>, look: Look, cx: &mut Context<Self>) -> Div {
        let (manual, inspect, ratio, space) = (frame.manual, self.inspect, frame.width / frame.height, self.space.get());
        let wide = space.width.min(space.height * ratio);
        let (shown, lab, dragging) = (self.shown.clone(), cx.entity(), self.dragging);
        // El gesto sigue aunque el ratón salga de la página, como en cualquier navegador.
        let follow = canvas(move |bounds, _, _| shown.set(bounds), move |_, _, window, _| {
            if !dragging { return; }
            let end = lab.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| if phase == DispatchPhase::Capture { lab.update(cx, |lab, cx| lab.mouse("move", event.position, json!({}), window, cx)); });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| if phase == DispatchPhase::Capture && event.button == MouseButton::Left { end.update(cx, |lab, cx| { lab.dragging = false; lab.mouse("up", event.position, json!({ "count": event.click_count.clamp(1, 3) }), window, cx); cx.notify(); }); });
        }).absolute().inset_0();
        let page = div().id("pagina-de-prueba").role(Role::Image).aria_label(format!("Página de prueba de {}", self.owner(cx))).track_focus(&self.focus.clone().tab_stop(manual || inspect)).relative().size_full().rounded(u(if frame.mobile { 14. } else { 6. })).overflow_hidden()
            .focus_visible(move |page| page.border_2().border_color(look.accent_strong)).when(inspect, |page| page.cursor_crosshair()).when(!inspect, |page| page.cursor_default())
            .capture_key_down(cx.listener(Self::keys)).child(img(picture).size_full().rounded(u(if frame.mobile { 14. } else { 6. })).object_fit(ObjectFit::Fill)).child(follow)
            .when(inspect, |page| page.on_click(cx.listener(|lab, event: &ClickEvent, window, cx| if let Some(mut args) = lab.point("", event.position(), json!({}), window, cx) { args.as_object_mut().map(|args| args.remove("action")); lab.act("inspect", args, window, cx); })))
            .when(manual && !inspect, |page| page
                .on_mouse_down(MouseButton::Left, cx.listener(|lab, event: &MouseDownEvent, window, cx| { window.focus(&lab.focus, cx); lab.dragging = true; lab.mouse("down", event.position, json!({ "count": event.click_count.clamp(1, 3) }), window, cx); cx.notify(); cx.stop_propagation(); }))
                .on_mouse_down(MouseButton::Right, cx.listener(|lab, event: &MouseDownEvent, window, cx| { lab.mouse("context", event.position, json!({}), window, cx); cx.stop_propagation(); }))
                .on_mouse_move(cx.listener(|lab, event: &MouseMoveEvent, window, cx| if event.pressed_button.is_none() { lab.mouse("move", event.position, json!({}), window, cx); }))
                .on_scroll(cx.listener(|lab, event: &ScrollEvent, window, cx| {
                    cx.stop_propagation();
                    let now = std::time::Instant::now();
                    if lab.wheel.is_some_and(|last| now.duration_since(last) < Duration::from_millis(40)) { return; }
                    lab.wheel = Some(now);
                    let by = event.delta.pixel_delta(px(40.));
                    lab.mouse("scroll", event.position, json!({ "dx": -f32::from(by.x), "dy": -f32::from(by.y) }), window, cx);
                })));
        let pointer = frame.cursor.filter(|_| !manual).map(|(x, y)| div().absolute().left(relative(x / frame.width)).top(relative(y / frame.height)).flex().items_start().gap(u(6.)).text_color(rgb(0x72dec6)).child(icon("pointer", 16.).text_color(rgb(0x72dec6)))
            .child(div().mt(u(13.)).px(u(7.)).py(u(3.)).rounded_tl(u(1.)).rounded_tr(u(6.)).rounded_b(u(6.)).bg(rgb(0x72dec6)).text_color(rgb(0x13342d)).text_size(u(11.)).font_weight(FontWeight::BOLD).child(self.owner(cx))));
        div().relative().flex_none().w(wide).h(wide / ratio).child(page).children(pointer)
    }

    fn owner(&self, cx: &App) -> &'static str {
        let own = self.chat.read(cx);
        product(if self.session == own.id { own.provider } else { self.home.read(cx).chat(&self.session).map_or(own.provider, |open| open.provider) })
    }

    fn compare(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let two = self.previews.len() == 2;
        let differs = self.difference.as_ref().filter(|difference| difference.percent != 0.);
        let head = div().flex_none().flex().items_center().gap(u(6.)).font_weight(FontWeight::SEMIBOLD).child(icon("compare", 16.)).child(if two { "Comparación visual" } else { "Captura de prueba" })
            .children(self.difference.as_ref().map(|difference| div().font_weight(FontWeight::NORMAL).text_size(u(11.)).text_color(look.muted).child(format!("{}{}", changed(difference.percent), if difference.note.is_some() { " · distinto tamaño" } else { "" }))))
            .when(differs.is_some(), |head| head.child(self.control("senalar-cambios", "Señalar cambios", Some(self.marked), false, look).text_size(u(12.)).child("Señalar cambios").on_click(cx.listener(|lab, _, _, cx| { lab.marked = !lab.marked; cx.notify(); }))))
            .child(self.control("volver-a-la-pagina", "Volver", None, false, look).ml_auto().text_size(u(12.)).child("Volver").child(icon("close", 16.)).on_click(cx.listener(|lab, _, _, cx| { lab.previews.clear(); cx.notify(); })));
        div().size_full().flex().flex_col().gap(u(8.)).p(u(10.)).child(head).child(div().flex_1().min_h_0().flex().gap(u(12.)).children(self.previews.iter().enumerate().map(|(at, preview)| {
            let mark = differs.filter(|_| self.marked && at > 0).and_then(|difference| difference.image.clone());
            div().flex_1().min_w_0().flex().flex_col().gap(u(6.))
                .child(div().flex_none().flex().flex_wrap().child(format!("{} · #{}", if !two { "Captura" } else if at > 0 { "Después" } else { "Antes" }, preview.id))
                    .child(press(("guardar-png", at), format!("Guardar la captura {} como PNG", preview.id), look).ml_auto().rounded(u(4.)).text_size(u(12.)).text_color(look.accent_strong).underline().child("Guardar PNG").on_click(cx.listener(move |lab, _, _, cx| if let Some(preview) = lab.previews.get(at) { lab.keep(preview, cx); }))))
                .child(div().id(("captura", at)).role(Role::Image).aria_label(if mark.is_some() { format!("Cambios de la captura {}", preview.id) } else { format!("Captura {}", preview.id) }).flex_1().min_h_0().w_full().child(img(mark.unwrap_or_else(|| preview.image.clone())).size_full().object_fit(ObjectFit::Contain)))
        })))
    }

    fn stage(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let quiet = move |text: String| div().line_height(relative(1.55)).text_color(look.muted).child(text).into_any_element();
        let small = move |text: &'static str| div().text_size(u(11.)).line_height(relative(1.55)).text_color(look.muted).child(text).into_any_element();
        let inside = match (&self.frame, &self.picture) {
            _ if !self.previews.is_empty() => self.compare(look, cx),
            (None, _) => self.welcome(vec![if self.busy { scratch("abriendo-chromium", 32., look.accent_strong, window, cx).into_any_element() } else { icon("globe", 32.).text_color(look.accent_strong).into_any_element() },
                div().text_size(u(18.)).font_weight(FontWeight::SEMIBOLD).child(if self.busy { "Abriendo Chromium…" } else { "Listo para probar" }).into_any_element(),
                quiet(format!("Escribe una dirección arriba o pide a {} que pruebe tu proyecto. Si acabas de activarlo, abre un chat nuevo para conectar las herramientas.", self.owner(cx))), small("Perfil temporal · Se cierra tras 15 minutos sin uso")]),
            (Some(frame), _) if frame.dialog.is_some() => {
                let dialog = frame.dialog.as_ref().expect("se acaba de mirar");
                let text = if !dialog.message.is_empty() { dialog.message.clone() } else if dialog.r#type == "beforeunload" { "¿Salir de la página? Los cambios sin guardar se perderán.".into() } else { "Sin texto".into() };
                let mut rows = vec![small("La página pregunta"), quiet(text)];
                if dialog.r#type == "prompt" { rows.push(div().w_full().px(u(10.)).py(u(7.)).rounded(u(9.)).border_1().border_color(look.subtle).bg(look.app).child(Input::new(&self.reply).appearance(false).bordered(false).p_0().h(u(20.)).text_size(u(13.)).aria_label("Respuesta")).into_any_element()); }
                rows.push(div().flex().items_center().gap(u(8.)).when(dialog.r#type != "alert", |row| row.child(self.control("cancelar-pregunta", "Cancelar", None, self.busy, look).child("Cancelar").when(!self.busy, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.reply(false, window, cx))))))
                    .child(self.primary("aceptar-pregunta", "Aceptar", look).when(!self.busy, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.reply(true, window, cx))))).into_any_element());
                self.welcome(rows)
            }
            (Some(frame), Some(picture)) if frame.image.is_some() => {
                let (space, lab) = (self.space.clone(), cx.entity_id());
                let measure = canvas(move |bounds, window, _| if space.replace(bounds.size) != bounds.size { window.on_next_frame(move |_, cx| cx.notify(lab)); }, |_, _, _, _| {}).absolute().inset_0();
                div().relative().size_full().flex().items_center().justify_center().child(measure).child(self.viewport(frame, picture.clone(), look, cx))
            }
            (Some(frame), _) if frame.stalled => self.welcome(vec![quiet("La página no responde. Puede estar en un bucle o cargando algo muy pesado.".into()), self.control("recargar-parada", "Recargar", None, self.busy, look).child("Recargar").when(!self.busy, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.dispatch("reload", window, cx)))).into_any_element()]),
            _ => div(),
        };
        let (manual, asks) = (self.manual(), self.frame.as_ref().is_some_and(|frame| frame.dialog.is_some()));
        let float = (self.previews.is_empty() && self.frame.is_some() && !asks && (manual || self.inspect)).then(|| {
            let (inspect, label) = (self.inspect, if self.inspect { "Cancelar" } else { "Devolver control" });
            div().absolute().bottom(u(6.)).left_0().right_0().flex().justify_center().child(div().occlude().max_w_full().flex().items_center().gap(u(6.)).min_w_0().px(u(7.)).py(u(2.)).rounded(u(9.)).border_1().border_color(look.subtle).bg(look.elevated).shadow(low_shadow(look)).text_size(u(if self.room.get() < TIGHT { 11. } else { 12. }))
                .child(div().min_w_0().truncate().child(if inspect { "Toca un elemento para ver su selector" } else { "Tienes el control · Ctrl+V pega · Esc libera el teclado" }))
                .child(self.control("soltar-control", label, None, false, look).text_color(look.accent_strong).child(label).on_click(cx.listener(move |lab, _, window, cx| if inspect { lab.inspect = false; cx.notify(); } else { lab.act("manual", json!({ "value": false }), window, cx); }))))
        });
        let dots = canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let (gap, dot) = (u(14.).to_pixels(window.rem_size()), px(1.5));
            let middle = bounds.center();
            let (left, top) = ((bounds.size.width / 2. / gap).floor() as i32, (bounds.size.height / 2. / gap).floor() as i32);
            for row in -top..=top { for column in -left..=left { window.paint_quad(fill(Bounds::new(point(middle.x + gap * column as f32, middle.y + gap * row as f32), size(dot, dot)), look.subtle)); } }
        }).absolute().inset_0();
        div().relative().flex_1().min_h_0().mt(u(2.)).mx(u(if self.room.get() < SNUG { 6. } else { 10. })).rounded(u(12.)).overflow_hidden().bg(look.app).when(self.picture.is_none() || !self.previews.is_empty(), |stage| stage.child(dots)).child(div().relative().size_full().child(inside)).children(float)
    }

    fn dock(&self, frame: &Frame, look: Look, cx: &mut Context<Self>) -> Div {
        let (snug, tight, asks) = (self.room.get() < SNUG, self.room.get() < TIGHT, frame.dialog.is_some());
        let checks: Vec<&Step> = frame.steps.iter().filter(|step| step.op == "check").collect();
        let noisy = frame.console.iter().any(|line| ["error", "warning", "warn"].contains(&line.r#type.as_str()));
        let action = |id: &'static str, mark: &'static str, label: &'static str, help: &'static str, idle: bool| tip(self.control(id, label, None, idle, look), help).h(u(if self.low() { 29. } else { 39. })).px(u(4.)).text_color(look.accent_strong).child(icon(mark, if mark == "compare" { 16. } else { 13. })).when(!snug, |button| button.child(label));
        let extra = match self.section {
            Section::Tests => checks.last().map(|last| last.id).map(|id| action("repetir-prueba", "refresh", "Repetir", "Repetir la última comprobación", self.busy).when(!self.busy, |button| button.on_click(cx.listener(move |lab, _, window, cx| lab.act("repeat", json!({ "id": id }), window, cx))))),
            Section::Quality => { let idle = self.busy || asks; Some(action("revisar-calidad", "refresh", if self.review.is_some() { "Repetir" } else { "Revisar" }, "Contraste, etiquetas y desbordes, también en móvil", idle).when(!idle, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.act("audit", json!({ "mobile": true }), window, cx))))) }
            Section::Shots if frame.shots.len() > 1 => { let ids = frame.shots[frame.shots.len() - 2..].to_vec(); Some(action("comparar-ultimas", "compare", "Comparar", "Comparar las dos últimas capturas", false).on_click(cx.listener(move |lab, _, window, cx| lab.show(ids.clone(), window, cx)))) }
            _ => None,
        };
        let fold = if self.fold { "Desplegar herramientas" } else { "Contraer herramientas" };
        div().flex_none().flex().items_center().min_w_0().gap(u(if tight { 2. } else if snug { 5. } else { 12. })).px(u(if snug { 5. } else { 10. })).pt(u(2.)).border_b_1().border_color(look.subtle).when(tight, |dock| dock.text_size(u(11.)))
            .children(SECTIONS.map(|(section, label)| {
                let on = self.section == section && !self.fold;
                press(label, label, look).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).relative().flex_none().h(u(if self.low() { 29. } else { 39. })).px(u(4.)).gap(u(6.)).text_color(if on { look.text } else { look.muted }).when(on, |tab| tab.font_weight(FontWeight::SEMIBOLD).child(div().absolute().bottom_0().left_0().right_0().h(u(2.)).bg(look.accent_strong)))
                    .hover(move |tab| tab.text_color(look.text)).child(label)
                    .when(section == Section::Tests && !checks.is_empty() && !tight, |tab| tab.child(div().font_family(MONO).font_weight(FontWeight::NORMAL).text_size(u(11.)).text_color(look.muted).child(format!("{}/{}", checks.iter().filter(|step| step.ok).count(), checks.len()))))
                    .when(section == Section::Console && noisy, |tab| tab.child(div().size(u(6.)).rounded_full().bg(look.warn)))
                    .on_click(cx.listener(move |lab, _, _, cx| { (lab.section, lab.fold) = (section, false); cx.notify(); }))
            })).child(div().flex_1()).children(extra)
            .child(tip(self.control("plegar-herramientas", fold, None, false, look), fold).h(u(if self.low() { 29. } else { 39. })).px(u(4.)).child(icon("chevron", 13.).with_transformation(Transformation::rotate(percentage(if self.fold { 0.75 } else { 0.25 })))).on_click(cx.listener(|lab, _, _, cx| { lab.fold = !lab.fold; cx.notify(); })))
    }

    /// Una línea de una lista que se abre para leerla entera.
    fn fold_row(&self, key: String, head: Div, label: String, text: Option<String>, look: Look, cx: &mut Context<Self>) -> Div {
        let key = SharedString::from(key);
        let (open, toggled) = (self.open.contains(&key), key.clone());
        let head = head.w_full().min_h(u(29.)).border_b_1().border_color(look.subtle);
        let Some(text) = text else { return head };
        div().flex().flex_col().child(press(key.clone(), label, look).aria_expanded(open).w_full().child(head).on_click(cx.listener(move |lab, _, _, cx| { if !lab.open.remove(&toggled) { lab.open.insert(toggled.clone()); } cx.notify(); })))
            .when(open, |row| row.child(div().py(u(8.)).font_family(MONO).text_size(u(12.)).child(plain(format!("texto-{key}"), text))))
    }

    fn list(&self, frame: &Frame, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let note = move |text: &'static str| div().p(u(8.)).line_height(relative(1.55)).text_color(look.muted).child(text).into_any_element();
        let line = || div().flex().items_center().gap(u(6.)).min_w_0();
        let small = move |text: String, bad: bool| div().flex_none().text_size(u(11.)).text_color(if bad { look.danger } else { look.muted }).child(text);
        let time = move |text: String| div().flex_none().min_w(u(60.)).text_right().font_family(MONO).text_size(u(11.)).text_color(look.muted).child(text);
        let rows: Vec<AnyElement> = match self.section {
            Section::Tests => frame.steps.iter().rev().map(|step| {
                let (id, check, ink) = (step.id, step.op == "check", if step.ok { look.accent_strong } else { look.danger });
                let row = line().id(SharedString::from(format!("paso-{id}"))).min_h(u(29.)).border_b_1().border_color(look.subtle).child(icon(if !step.ok { "close" } else if check { "check" } else { "arrow-right" }, 14.).text_color(ink))
                    .child(div().flex_1().min_w_0().truncate().when(!step.ok, |text| text.text_color(look.danger)).child(step.label.clone())).child(small(if !step.ok { "Falló" } else if check { "Verificado" } else { "Ejecutado" }.into(), !step.ok)).child(time(format!("{} ms", step.ms)))
                    .when(check, |row| row.child(tip(self.control(SharedString::from(format!("repetir-{id}")), "Repetir comprobación", None, self.busy, look), "Repetir comprobación").child(icon("refresh", 13.)).when(!self.busy, |button| button.on_click(cx.listener(move |lab, _, window, cx| lab.act("repeat", json!({ "id": id }), window, cx))))));
                let help = SharedString::from(step.error.clone().unwrap_or_else(|| step.label.clone()));
                row.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(help.clone()).build(window, cx)).into_any_element()
            }).collect(),
            Section::Console if frame.console.is_empty() => vec![note("Sin mensajes en la consola.")],
            Section::Console => frame.console.iter().rev().enumerate().map(|(at, said)| {
                let text = format!("{} · {}", said.r#type, said.text.lines().next().unwrap_or_default());
                let whole = said.at.as_ref().map_or_else(|| said.text.clone(), |at| format!("{}\n{at}", said.text));
                self.fold_row(format!("consola-{at}"), line().when(said.r#type == "error", |row| row.text_color(look.danger)).child(crate::ui::chevron(self.open.contains(format!("consola-{at}").as_str()), 10., look.dim)).child(div().min_w_0().truncate().child(text.clone())), text, Some(whole), look, cx).into_any_element()
            }).collect(),
            Section::Network if frame.network.is_empty() => vec![note("Sin solicitudes registradas.")],
            Section::Network => frame.network.iter().rev().enumerate().map(|(at, call)| {
                let bad = call.error.is_some() || call.status.is_some_and(|status| status >= 400);
                let state = call.error.clone().or_else(|| call.status.map(|status| status.to_string())).unwrap_or_else(|| if call.canceled.is_some() { "cancelada".into() } else { "…".into() });
                let row = line().child(div().max_w(relative(0.24)).truncate().font_weight(FontWeight::BOLD).text_color(if bad { look.danger } else { look.accent_strong }).child(state.clone())).child(small(call.method.clone(), bad)).child(div().flex_1().min_w_0().truncate().when(bad, |text| text.text_color(look.danger)).child(call.url.clone()))
                    .child(small(call.bytes.map_or(String::new(), |bytes| format!("{} kB", (bytes / 1024.).round())), bad)).child(time(call.ms.map_or("…".into(), |ms| format!("{ms} ms"))));
                self.fold_row(format!("red-{at}"), row, format!("{state} {} {}", call.method, call.url), call.body.clone().filter(|body| !body.is_empty()), look, cx).into_any_element()
            }).collect(),
            Section::Shots => {
                let shot = |id: u64, before: Option<u64>, cx: &mut Context<Self>| div().flex_none().p(u(6.)).rounded(u(10.)).bg(look.hover).flex().flex_col().child(self.control(SharedString::from(format!("ver-captura-{id}")), format!("Captura #{id}"), None, false, look).child(icon("camera", 16.)).child(format!("Captura #{id}")).on_click(cx.listener(move |lab, _, window, cx| lab.show(vec![id], window, cx))))
                    .children(before.map(|before| self.control(SharedString::from(format!("comparar-{id}")), format!("Comparar con #{before}"), None, false, look).text_color(look.accent_strong).child(format!("Comparar con #{before}")).on_click(cx.listener(move |lab, _, window, cx| lab.show(vec![before, id], window, cx)))));
                let shots: Vec<_> = frame.shots.iter().enumerate().map(|(at, id)| shot(*id, at.checked_sub(1).map(|at| frame.shots[at]), cx)).collect();
                let row = div().id("capturas").flex().items_center().gap(u(10.)).py(u(8.)).overflow_x_scroll().child(self.control("pagina-completa", "Página completa", None, self.busy, look).child(icon("camera", 16.)).child("Página completa").when(!self.busy, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.act("screenshot", json!({ "fullPage": true }), window, cx))))).children(shots);
                std::iter::once(row.into_any_element()).chain(frame.shots.is_empty().then(|| note("Usa la cámara para guardar hasta cinco capturas por sesión."))).collect()
            }
            Section::Quality => match &self.review {
                None => vec![note("Mide el contraste, busca campos y botones sin nombre, imágenes rotas y contenido que se sale en escritorio y en móvil.")],
                Some(lines) => lines.iter().enumerate().map(|(at, text)| {
                    let head = match text.chars().next() { Some('✗') => Some(look.danger), Some('✓') => Some(look.text), _ => None };
                    div().when_some(head, |line, ink| line.pt(u(8.)).pb(u(3.)).font_weight(FontWeight::SEMIBOLD).text_color(ink)).when(head.is_none(), |line| line.pl(u(14.)).py(u(3.)).text_color(look.muted)).child(plain(format!("revision-{at}"), text.clone())).into_any_element()
                }).collect(),
            },
        };
        let tall = (f32::from(window.viewport_size().height) / f32::from(u(1.).to_pixels(window.rem_size())) * 0.19).clamp(100., 196.).min(if self.low() { 78. } else { self.deep.get() * 0.3 });
        div().id("lista-del-navegador").flex_none().h(u(tall)).overflow_y_scroll().px(u(12.)).pt(u(4.)).pb(u(10.)).text_size(u(12.)).flex().flex_col().children(rows.into_iter().map(|row| div().flex_none().child(row)))
    }
}

fn down(size: f32, color: Hsla) -> Icon { icon("chevron", size).text_color(color).with_transformation(Transformation::rotate(percentage(0.25))) }

impl Render for Lab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (room, deep, lab) = (self.room.clone(), self.deep.clone(), cx.entity_id());
        let measure = canvas(move |bounds, window, _| {
            let unit = f32::from(u(1.).to_pixels(window.rem_size()));
            let (wide, tall) = (f32::from(bounds.size.width) / unit, f32::from(bounds.size.height) / unit);
            let step = |wide: f32, tall: f32| (wide < SNUG, wide < TIGHT, (wide * 0.32).clamp(125., 200.) as u32, tall < LOW, (tall * 0.3).min(196.) as u32);
            if step(room.replace(wide), deep.replace(tall)) != step(wide, tall) { window.on_next_frame(move |_, cx| cx.notify(lab)); }
        }, |_, _, _, _| {}).absolute().inset_0();
        let strip = self.strip(look, cx);
        let panel = div().id("navegador-de-pruebas").role(Role::Region).aria_label("Navegador de pruebas").relative().flex_1().min_h_0().min_w_0().flex().flex_col().text_size(u(13.)).line_height(relative(1.45)).text_color(look.text).child(measure).child(strip);
        let panel = if self.enabled() {
            let frame = self.frame.clone();
            let accent = move |id: &'static str, label: &'static str, lab: &Self| lab.control(id, label, None, false, look).text_color(look.accent_strong).child(label);
            let confirm = self.confirm.then(|| self.notice(look).child(div().flex_1().min_w_0().child("¿Cerrar Chromium y descartar este perfil y sus capturas?")).child(accent("cerrar-chromium", "Cerrar sesión", self).on_click(cx.listener(|lab, _, window, cx| { lab.previews.clear(); lab.act("close", json!({}), window, cx); })))
                .child(self.control("no-cerrar-chromium", "Cancelar", None, false, look).child("Cancelar").on_click(cx.listener(|lab, _, _, cx| { lab.confirm = false; cx.notify(); }))));
            let selection = self.selection.clone().map(|selector| {
                let args = json!({ "selector": selector, "label": format!("Elemento visible · {selector}") });
                self.notice(look).child(div().flex_1().min_w_0().font_family(MONO).child(plain("selector-elegido", selector))).child(accent("comprobar-elemento", "Comprobar", self).on_click(cx.listener(move |lab, _, window, cx| lab.act("check", args.clone(), window, cx))))
                    .child(self.control("olvidar-elemento", "Descartar", None, false, look).child(icon("close", 16.)).on_click(cx.listener(|lab, _, _, cx| { lab.selection = None; cx.notify(); })))
            });
            let broken = self.status.as_ref().and_then(|status| status.error.clone()).map(|why| self.notice(look).id("fallo-del-puente").role(Role::Alert).aria_label(why.clone()).text_color(look.danger).child(format!("Conexión de los agentes · {why}")));
            let bar = self.bar(look, window, cx);
            let stage = self.stage(look, window, cx);
            let dock = frame.as_ref().map(|frame| self.dock(frame, look, cx));
            let list = frame.as_ref().filter(|_| !self.fold).map(|frame| self.list(frame, look, window, cx));
            panel.child(bar).children(confirm).children(selection).children(broken).child(stage).children(dock).children(list).when(frame.is_none() || self.fold, |panel| panel.pb(u(10.)))
        } else {
            let idle = self.status.is_none();
            let quiet = |text: &'static str, size: f32| div().text_size(u(size)).line_height(relative(1.55)).text_color(look.muted).child(text).into_any_element();
            panel.child(div().flex_1().min_h_0().child(self.welcome(vec![icon("globe", 32.).text_color(look.accent_strong).into_any_element(), div().text_size(u(18.)).font_weight(FontWeight::SEMIBOLD).child("Un navegador para probar tu trabajo").into_any_element(),
                quiet("Codex, Claude Code, Antigravity y Trex CLI podrán probar páginas y consultar capturas y registros. Cada chat tendrá un perfil temporal separado de tus cuentas.", 13.),
                off(self.primary("activar-navegador", "Activar navegador de pruebas", look), idle && !self.busy).when(!idle && !self.busy, |button| button.on_click(cx.listener(|lab, _, window, cx| lab.act("enable", json!({}), window, cx)))).into_any_element(), quiet("También en Ajustes › Conexiones › Navegador", 11.)])))
        };
        panel.children(self.trouble.clone().map(|why| self.notice(look).id("fallo-del-navegador").role(Role::Alert).aria_label(why.clone()).text_color(look.danger).child(div().flex_1().min_w_0().child(why)).child(self.control("descartar-aviso", "Descartar aviso", None, false, look).child(icon("close", 16.)).on_click(cx.listener(|lab, _, _, cx| { lab.trouble = None; cx.notify(); })))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn an_address_without_a_scheme_is_tried_over_http() {
        assert_eq!(["localhost:5173", " example.com ", "HTTPS://example.com", ""].map(address), [Ok(Some("http://localhost:5173".into())), Ok(Some("http://example.com".into())), Ok(Some("HTTPS://example.com".into())), Ok(None)]);
        for raw in ["file:///C:/secreto", "javascript:alert(1)", "chrome://settings"] { assert!(address(raw).is_err(), "{raw}"); }
    }

    #[test]
    fn keys_write_or_act_and_the_clipboard_stays_with_the_system() {
        let stroke = |text: &'static str, char: Option<&str>| { let mut stroke = Keystroke::parse(text).unwrap(); stroke.key_char = char.map(String::from); stroke };
        assert_eq!(typed(&stroke("a", Some("a"))), Some(json!({ "action": "type", "text": "a" })));
        assert_eq!(typed(&stroke("ctrl-alt-2", Some("@"))), Some(json!({ "action": "type", "text": "@" })));
        assert_eq!(typed(&stroke("enter", Some("\n"))), Some(json!({ "action": "key", "key": "Enter" })));
        assert_eq!(typed(&stroke("shift-tab", None)), Some(json!({ "action": "key", "key": "Shift+Tab" })));
        assert_eq!(typed(&stroke("ctrl-a", None)), Some(json!({ "action": "key", "key": "Control+a" })));
        assert_eq!([stroke("ctrl-c", None), stroke("ctrl-x", None), stroke("f5", None)].map(|stroke| typed(&stroke)), [None, None, None]);
    }

    #[test]
    fn a_point_of_the_window_lands_on_the_page() {
        let shown = Bounds::new(point(px(100.), px(50.)), size(px(640.), px(400.)));
        assert_eq!(spot(point(px(420.), px(250.)), shown, (1280., 800.)), (640., 400.));
    }

    #[test]
    fn a_screen_is_new_the_same_or_gone() {
        assert_eq!(news(json!({ "unchanged": true })), Ok(News::Same));
        assert_eq!(news(json!({ "running": false })), Ok(News::Stopped));
        let live = json!({ "running": true, "stamp": "1", "image": null, "tabs": [], "target": "", "manual": false, "mobile": false, "width": 1280, "height": 800, "dark": false, "stalled": false, "cursor": [1, 2], "dialog": null, "steps": [], "shots": [], "console": [], "network": [] });
        assert!(matches!(news(live), Ok(News::Live(frame)) if frame.cursor == Some((1., 2.))));
        assert!(news(json!({ "running": true })).is_err());
    }
}
