//! El saludo de un chat recién abierto: el dibujo elegido en Apariencia, el proyecto y su carpeta. De `src/components/chat/ChatGreeting.tsx`.
use std::time::Duration;

use gpui_kit::*;

use crate::chat::Chat;
use crate::home::{emblem, Home};
use crate::look::{icon, Look, MONO};
use crate::shelf::is_general;
use crate::ui::{hint, u, BASE};
use crate::{art, far};

/// Lo que ocupan el título, la carpeta y el aire de alrededor.
const WORDS: f32 = 146.;

/// Qué se pregunta con cada dibujo, y lo ancho que llega a ser.
fn manner(welcome: &str) -> (&'static str, f32) {
    match welcome { "horizon" => ("¿Qué creamos en", 560.), "fossil" => ("¿Qué exploramos en", 462.), "emblem" => ("¿En qué trabajamos en", 424.), _ => ("¿En qué trabajamos en", 0.) }
}

/// El dibujo cede sitio a las palabras: en un chat bajo encoge y, si no cabe, no está.
fn drawn([wide, high]: [f32; 2], most: f32) -> f32 { (((high - WORDS) * 2.7).min(wide).min(most) / 8.).floor().max(0.) * 8. }

pub fn hello(home: &Entity<Home>, chat: &Entity<Chat>, look: Look, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let (id, provider) = { let chat = chat.read(cx); (chat.id.clone(), chat.provider) };
    let (welcome, name, folder, general) = {
        let home = home.read(cx);
        let project = home.chat(&id).and_then(|chat| home.project_of(chat));
        (home.settings.rest.get("chatWelcome").and_then(|value| value.as_str()).unwrap_or("horizon").to_string(), project.map(|project| project.name.clone()).unwrap_or_default(), far::bare(&home.folder(&id).to_string_lossy()).to_string(), project.is_some_and(|project| is_general(&project.id)))
    };
    // El sitio se sabe al colocarlo; si cambia, se vuelve a dibujar.
    let room = window.use_keyed_state("sitio-del-saludo", cx, |_, _| [0_f32; 2]);
    let [wide, high] = *room.read(cx);
    let measure = canvas(move |bounds, window, cx| {
        let unit = window.rem_size().as_f32() / BASE;
        let now = [bounds.size.width, bounds.size.height].map(|side| (side.as_f32() / unit).round());
        if *room.read(cx) != now { cx.defer(move |cx| room.update(cx, |room, cx| { *room = now; cx.notify(); })); }
    }, |_, _, _, _| {}).absolute().inset_0();

    let (asks, most) = manner(&welcome);
    let (asks, whom, place) = if general { ("¿Qué resolvemos", "hoy".into(), "General · fuera de tus proyectos".to_string()) } else { (asks, name, folder) };
    let classic = most == 0.;
    let width = drawn([wide - 40., high], most);
    let art = if classic { Some(icon(emblem(provider), 30.).text_color(look.accent_strong).into_any_element()) } else if width < 96. { None } else { art::welcome(&welcome, width, look, window, cx).map(IntoElement::into_any_element) };
    let title = format!("{asks} {whom}?");
    let strong = asks.len() + 1..title.len() - 1;
    let size = if classic { 24. } else if high < 320. { 20. } else { (wide * 0.032).clamp(22., 31.) };
    let words = StyledText::new(title.clone()).with_highlights([(strong, HighlightStyle { color: Some(look.accent_strong), font_weight: Some(FontWeight::SEMIBOLD), ..HighlightStyle::default() })]);
    let mark = if general { Some("camp") } else if classic { None } else { Some("folder") };
    let hello = div().w_full().flex().flex_col().items_center().gap(u(if high < 320. { 8. } else { 12. })).px(u(20.)).children(art)
        .child(div().id("saludo").role(Role::Heading).aria_label(title).max_w_full().text_center().text_size(u(size)).line_height(relative(1.2)).font_weight(FontWeight::MEDIUM).child(words))
        .child(hint(div().id("carpeta-del-chat"), place.clone()).max_w_full().flex().items_center().gap(u(8.)).font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(u(12.)).text_color(if classic { look.dim } else { look.muted })
            .children(mark.map(|mark| icon(mark, 15.).text_color(look.dim))).child(div().min_w_0().truncate().child(place)));
    // Hasta saber el sitio no se enseña: entraría con un tamaño y cambiaría a otro.
    let hello = if high == 0. { div().into_any_element() } else if cx.reduce_motion() { hello.into_any_element() } else {
        hello.with_animation("llega", Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()), |hello, shown| hello.opacity(shown).top(u(8. * (1. - shown)))).into_any_element()
    };
    div().id("chat-vacio").relative().size_full().flex().items_center().justify_center().overflow_hidden().child(measure).child(hello)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_drawing_gives_way_to_the_words() {
        assert_eq!(drawn([1200., 800.], 560.), 560.);
        assert_eq!(drawn([300., 800.], 560.), 296., "no pasa del ancho del chat");
        assert_eq!(drawn([1200., 246.], 560.), 264., "en uno bajo encoge");
        assert_eq!(drawn([1200., 100.], 560.), 0.);
    }
}
