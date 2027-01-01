//! Una imagen de la biblioteca: la miniatura, lo que se puede hacer con ella y cómo fue. Medidas de `ImageStudio.css`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Act, Photo, Studio};
use crate::look::{icon, Look};
use crate::talk::media::{Media, Picture};
use crate::ui::{icon_button, off, press, tip, u, Pressable};

/// Lo que mide una tarjeta como poco, y lo que se separan.
const LEAST: f32 = 196.;
pub const GAP: f32 = 12.;
/// La forma de la miniatura: ancho entre alto.
const SHAPE: f32 = 1.25;

/// Cuántas caben en un ancho.
pub fn columns(wide: f32) -> usize { (((wide + GAP) / (LEAST + GAP)) as usize).max(1) }

/// Una fila de tarjetas del mismo ancho. Si sobran sitios se quedan vacíos.
pub fn shelf(cards: Vec<AnyElement>, columns: usize) -> Div {
    let empty = columns.saturating_sub(cards.len());
    div().w_full().flex().items_start().gap(u(GAP)).children(cards.into_iter().map(|card| div().flex_1().min_w_0().child(card))).children((0..empty).map(|_| div().flex_1().min_w_0()))
}

/// Si la imagen llega a las esquinas de arriba, que son redondas. Una de otra forma queda centrada y no las toca.
fn corners(photo: &Photo) -> bool { let shape = photo.width as f32 / photo.height.max(1) as f32 / SHAPE; (0.96..1.04).contains(&shape) }

/// La cuadrícula que se ve detrás de una imagen transparente.
fn checkers(look: Look, window: &Window) -> Background { checkerboard(look.hover, f32::from(u(9.).to_pixels(window.rem_size())) * window.scale_factor()) }

/// `place` distingue dos tarjetas de la misma imagen: la del trabajo y la de la biblioteca.
pub fn card(studio: &Entity<Studio>, photo: &Photo, place: &str, look: Look, window: &Window, cx: &mut App) -> AnyElement {
    let key = SharedString::from(format!("{place}-{}", photo.id));
    let name = SharedString::from(photo.name());
    let (room, note) = { let studio = studio.read(cx); (studio.room(cx), studio.notes.get(&key).cloned()) };
    let picture = Media::of(cx).update(cx, |media, cx| media.picture(&photo.preview, cx));
    let id = |part: &str| SharedString::from(format!("{part}-{key}"));
    let (seen, shown, back) = (studio.clone(), photo.clone(), key.clone());
    let thumb = div().size_full().flex().items_center().justify_center().rounded_t(u(11.)).bg(checkers(look, window)).text_size(u(13.)).text_color(look.muted).child(match picture {
        Picture::Ready(image) => img(image).size_full().when(corners(photo), |image| image.rounded_t(u(11.))).object_fit(ObjectFit::Contain).into_any_element(),
        Picture::Failed => div().child("Sin vista previa").into_any_element(),
        Picture::Loading => icon("image", 16.).text_color(look.muted).into_any_element(),
    });
    let view = tip(press(id("ampliar"), "Ampliar imagen", look), if photo.prompt.is_empty() { name.clone() } else { short(&photo.prompt) }).relative().w_full().aspect_ratio(SHAPE).rounded_t(u(11.)).bg(look.inset)
        .child(thumb).child(div().absolute().bottom(u(7.)).left(u(7.)).px(u(6.)).py(u(2.)).rounded(u(6.)).bg(black().opacity(2. / 3.)).text_color(white()).text_size(u(11.)).line_height(relative(1.5)).child(format!("{} × {}", photo.width, photo.height)))
        .on_click(move |_, window, cx| Studio::view(&seen, &shown, back.clone(), window, cx));
    let tools = Act::of(photo).into_iter().chain([Act::Save]).map(|act| {
        let (studio, photo, name, key) = (studio.clone(), photo.clone(), name.clone(), key.clone());
        let stuck = act == Act::Attach && !room;
        off(tip(press(id(act.mark()), act.label().trim_end_matches('…'), look), act.label()), stuck).size(u(31.)).justify_center().rounded(u(8.)).text_color(look.muted).child(icon(act.mark(), 16.))
            .when(stuck, |button| button.opacity(0.4)).when(!stuck, |button| button.hover(move |button| button.text_color(look.text).bg(look.text.opacity(0.08))).on_click(move |_, window, cx| Studio::act(&studio, act, &photo, name.clone(), Some(key.clone()), window, cx)))
    });
    div().min_w_0().flex().flex_col().rounded(u(12.)).border_1().border_color(look.border).bg(look.elevated).child(view)
        .child(div().flex().flex_wrap().items_center().justify_around().px(u(5.)).py(u(3.)).children(tools))
        .children(note.map(|note| div().id(id("nota")).role(Role::Status).aria_label(note.clone()).mx(u(10.)).mb(u(8.)).text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).child(note)))
        .into_any_element()
}

/// Unas instrucciones largas no llenan la pantalla al pasar el ratón.
pub fn short(text: &str) -> SharedString {
    const MOST: usize = 320;
    if text.chars().count() <= MOST { return text.to_string().into(); }
    format!("{}…", text.chars().take(MOST).collect::<String>().trim_end()).into()
}

/// Los botones de la tarjeta de un archivo, si es una imagen de la biblioteca. También al reabrir el chat.
pub fn file_acts(studio: &Entity<Studio>, path: &str, label: &str, look: Look, cx: &mut App) -> Vec<Pressable> {
    let Some(photo) = trex_engine::launch::images::library_photo_id(path).and_then(|id| studio.update(cx, |studio, cx| studio.find(&id, cx))) else { return Vec::new() };
    let room = studio.read(cx).room(cx);
    Act::of(&photo).into_iter().map(|act| {
        let done = studio.read(cx).done.contains(&(photo.id.clone(), act.label()));
        let (studio, stuck, photo, name) = (studio.clone(), act == Act::Attach && !room, photo.clone(), SharedString::from(label.to_string()));
        let button = icon_button(SharedString::from(format!("{}-{path}", act.mark())), if done { "check" } else { act.mark() }, if done { "Imagen copiada".to_string() } else { format!("{}: {label}", act.label()) }, 28., look);
        off(button, stuck).when(!stuck, |button| button.on_click(move |_, window, cx| Studio::act(&studio, act, &photo, name.clone(), None, window, cx)))
    }).collect()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_images_share_the_width_there_is() {
        assert_eq!([150., 196., 403., 404., 678., 724.].map(columns), [1, 1, 1, 2, 3, 3]);
    }

    #[test]
    fn long_instructions_are_cut_when_hovering() {
        assert_eq!(short("Un faro"), "Un faro");
        assert_eq!(short(&"á".repeat(400)).chars().count(), 321);
    }
}
