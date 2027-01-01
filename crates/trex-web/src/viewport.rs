//! El tamaño del marco en un iPhone.
//!
//! Safari no encoge la página al abrir el teclado y, como app de la pantalla de inicio, mide mal la ventana: con la barra de
//! estado translúcida deja abajo una franja de unos 59 puntos que ningún elemento puede pintar, y al abrir el teclado encoge
//! la ventana, a veces sin devolverla al cerrarlo. Por eso aquí:
//!
//! - el marco mide lo que se ve de verdad, y la altura sin teclado se recuerda por orientación para no quedarse encogida;
//! - hay teclado si un campo tiene el foco y lo visible encogió, sin comparar con la ventana, que encoge con él;
//! - si existe la franja muerta, el margen del indicador de inicio sobra (la franja ya lo cubre) y toma el color de la barra
//!   que tiene encima (`.dead-band`).
//!
//! Fuera de iOS no se toca nada: basta el CSS.
use std::cell::{Cell, RefCell};

use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, HtmlInputElement};

use crate::page;

/// Si es un iPhone o un iPad, que se presenta como un Mac con pantalla táctil.
pub fn is_apple_phone() -> bool {
    let navigator = page::navigator();
    let agent = navigator.user_agent().unwrap_or_default();
    ["iPhone", "iPad", "iPod"].iter().any(|name| agent.contains(name)) || (navigator.platform().is_ok_and(|platform| platform == "MacIntel") && navigator.max_touch_points() > 1)
}

/// Si se abrió desde la pantalla de inicio.
pub fn is_installed() -> bool { page::is_true(&page::navigator(), "standalone") || page::matches("(display-mode: standalone)") }

#[derive(Clone, Copy, Default)]
struct Seen { height: f64, band: i32, /** Lo más alto que se ha visto en vertical y en horizontal. */ tallest: [f64; 2] }

thread_local! {
    static SEEN: RefCell<Seen> = RefCell::default();
    static WAITING: Cell<bool> = const { Cell::new(false) };
}

/// Lo que miden la pantalla y sus márgenes, para saber por qué algo se ve cortado en un móvil concreto.
pub fn report() -> String {
    let (window, document) = (page::window(), page::document());
    let mut margins = "0/0".to_string();
    if let Some((probe, body)) = document.create_element("div").ok().zip(document.body()) {
        let _ = probe.set_attribute("style", "position:fixed;visibility:hidden;padding:env(safe-area-inset-top) 0 env(safe-area-inset-bottom)");
        let _ = body.append_child(&probe);
        let side = |name: &str| window.get_computed_style(&probe).ok().flatten().and_then(|style| style.get_property_value(name).ok()).and_then(|value| value.trim_end_matches("px").parse::<f64>().ok()).unwrap_or(0.);
        margins = format!("{}/{}", side("padding-top"), side("padding-bottom"));
        probe.remove();
    }
    let frame = page::first(".r-app").map_or(0., |frame| frame.get_bounding_client_rect().height().round());
    let (screen, seen) = (window.screen().ok(), SEEN.with_borrow(|seen| *seen));
    let side = |side: Option<Result<i32, wasm_bindgen::JsValue>>| side.and_then(Result::ok).unwrap_or(0);
    let inner = window.inner_height().ok().and_then(|height| height.as_f64()).unwrap_or(0.);
    format!("{}×{} · ventana {inner} · visible {} · marco {frame} · márgenes {margins}{} · {}", side(screen.as_ref().map(|screen| screen.width())), side(screen.as_ref().map(|screen| screen.height())),
        if seen.height > 0. { seen.height.round() } else { window.visual_viewport().map_or(0., |view| view.height().round()) },
        if seen.band > 0 { format!(" · franja {}", seen.band) } else { String::new() }, if is_installed() { "app de inicio" } else { "navegador" })
}

/// Si se está escribiendo en algún campo.
fn typing() -> bool {
    let Some(element) = page::document().active_element() else { return false };
    if let Some(input) = element.dyn_ref::<HtmlInputElement>() { return !matches!(input.type_().as_str(), "button" | "checkbox" | "radio" | "file" | "submit" | "range" | "color"); }
    element.tag_name() == "TEXTAREA" || element.dyn_ref::<HtmlElement>().is_some_and(HtmlElement::is_content_editable)
}

/// Empieza a vigilar el tamaño. Solo hace falta en un iPhone.
pub fn watch() {
    let window = page::window();
    let Some(view) = window.visual_viewport() else { return };
    let keep = |target: &web_sys::EventTarget, name: &'static str, work: fn()| EventListener::new(target, name, move |_| work()).forget();
    keep(&view, "resize", soon);
    keep(&view, "scroll", soon);
    keep(&window, "resize", soon);
    keep(&window, "orientationchange", || { Timeout::new(300, soon).forget(); });
    keep(&page::document(), "focusin", soon);
    // Al cerrar el teclado, iOS tarda en devolver el tamaño: se vuelve a medir después y se obliga a recolocar el marco, que es
    // lo que le hace recalcular la ventana.
    keep(&page::document(), "focusout", || {
        soon();
        Timeout::new(160, || {
            if let Some(frame) = page::first(".r-app").and_then(|frame| frame.dyn_into::<HtmlElement>().ok()).filter(|_| !typing()) {
                page::set_style(&frame, "display", "none");
                let _ = frame.offset_height();
                page::set_style(&frame, "display", "");
            }
            soon();
        }).forget();
    });
    measure();
}

fn soon() { if !WAITING.replace(true) { page::next_frame(measure); } }

fn measure() {
    WAITING.set(false);
    let window = page::window();
    let (Some(view), Ok(screen)) = (window.visual_viewport(), window.screen()) else { return };
    let side = |side: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>| side.ok().and_then(|side| side.as_f64()).unwrap_or(0.);
    let wide = side(window.inner_width()) > side(window.inner_height()) && view.width() > view.height();
    let (height, typing, installed) = (view.height(), typing(), is_installed());
    let mut seen = SEEN.with_borrow(|seen| *seen);
    let best = &mut seen.tallest[wide as usize];
    // Sin teclado, lo visible es la altura buena. En la app de inicio se recuerda la mayor; en Safari manda la de ahora.
    if !typing { *best = if installed { best.max(height) } else { height }; }
    let full = if *best > 0. { *best } else { height };
    let keyboard = typing && full - height > 120.;
    seen.height = height;
    let root = page::root();
    page::toggle_class(&root, "kb-open", keyboard);
    page::set_style(&root, "--app-top", format!("{}px", if keyboard { view.offset_top().round() } else { 0. }));
    page::set_style(&root, "--app-h", format!("{}px", if keyboard { height } else { full }.round()));
    if !keyboard {
        let sides = [screen.width().unwrap_or(0), screen.height().unwrap_or(0)];
        let whole = if wide { sides[0].min(sides[1]) } else { sides[0].max(sides[1]) };
        let missing = (whole as f64 - full).round() as i32;
        seen.band = if installed && !wide && (5..140).contains(&missing) { missing } else { 0 };
        page::toggle_class(&root, "dead-band", seen.band > 0);
        let moved = window.scroll_y().is_ok_and(|at| at != 0.) || root.scroll_top() != 0 || page::document().body().is_some_and(|body| body.scroll_top() != 0);
        if moved { window.scroll_to_with_x_and_y(0., 0.); }
    }
    SEEN.set(seen);
}
