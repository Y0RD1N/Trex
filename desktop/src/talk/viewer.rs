//! El visor de imágenes, a ventana completa: se ajustan solas, la rueda acerca hacia el cursor, se arrastran cuando no caben
//! y las flechas pasan a la siguiente. Hay uno para toda la ventana: se abre con [`show`].
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::media::media_type_of;
use crate::{far, files};
use crate::look::{icon, Look};
use crate::ui::{off, press, tip, u, Pressable};
use trex_engine::chat::references::base_name;

/// Una imagen que se enseña. Con `path` se puede abrir y guardar el archivo tal cual.
#[derive(Clone)]
pub struct Seen { pub name: SharedString, pub image: Arc<Image>, pub path: Option<String> }

const LEAST: f32 = 0.05;
const MOST: f32 = 8.;
/// El aire alrededor de una imagen ajustada.
const MARGIN: f32 = 24.;
/// Lo que tarda en aparecer.
const FADE: Duration = Duration::from_millis(180);

#[derive(Clone, Copy)]
struct Drag { from: Point<Pixels>, start: (f32, f32), moved: bool }

pub struct Viewer {
    images: Vec<Seen>,
    at: usize,
    /// Respecto a los píxeles de la imagen; `None`: ajustada a la ventana.
    zoom: Option<f32>,
    offset: (f32, f32),
    drag: Option<Drag>,
    stage: Rc<Cell<Bounds<Pixels>>>,
    natural: Option<(f32, f32)>,
    error: Option<SharedString>,
    focus: FocusHandle,
    /// A quién se le devuelve el foco al cerrar.
    before: Option<FocusHandle>,
}

struct Shared(Entity<Viewer>);
impl Global for Shared {}

/// El visor de esta ventana.
pub fn install(cx: &mut App) -> Entity<Viewer> {
    let viewer = cx.new(|cx| Viewer { images: Vec::new(), at: 0, zoom: None, offset: (0., 0.), drag: None, stage: Rc::default(), natural: None, error: None, focus: cx.focus_handle(), before: None });
    cx.set_global(Shared(viewer.clone()));
    viewer
}

pub fn show(images: Vec<Seen>, at: usize, window: &mut Window, cx: &mut App) {
    if images.is_empty() { return; }
    let viewer = cx.global::<Shared>().0.clone();
    let before = window.focused(cx);
    viewer.update(cx, |viewer, cx| {
        viewer.at = at.min(images.len() - 1);
        (viewer.images, viewer.before) = (images, before);
        viewer.fresh();
        window.focus(&viewer.focus, cx);
        cx.notify();
    });
}

/// Cuánto se encoge una imagen para caber. Una pequeña no se agranda.
fn fitted(natural: (f32, f32), stage: (f32, f32)) -> f32 { ((stage.0 - MARGIN * 2.) / natural.0).min((stage.1 - MARGIN * 2.) / natural.1).clamp(0.01, 1.) }

/// Cuánto se puede mover una imagen de este largo sin que salga del todo de la vista.
fn held(offset: f32, long: f32, stage: f32) -> f32 { let most = ((long - stage) / 2. + MARGIN).max(0.); if long <= stage { 0. } else { offset.clamp(-most, most) } }

/// Dónde queda la imagen al pasar de `scale` a `next` sin que se mueva el punto `at`, contado desde el centro.
fn anchored_at(at: f32, offset: f32, scale: f32, next: f32) -> f32 { at - (at - offset) * next / scale }

/// Un botón de la barra. Sin imagen todavía, los del tamaño se ven apagados.
fn act(button: Pressable) -> Pressable {
    button.min_w(u(32.)).h(u(32.)).px(u(6.)).justify_center().rounded(u(10.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(rgba(0xffffffc7)).hover(|button| button.bg(white().opacity(0.09)).text_color(white())).focus_visible(|button| button.bg(white().opacity(0.09)).text_color(white()))
}

impl Viewer {
    fn fresh(&mut self) { (self.zoom, self.offset, self.drag, self.natural, self.error) = (None, (0., 0.), None, None, None); }

    fn stage(&self) -> (f32, f32) { let size = self.stage.get().size; (size.width.into(), size.height.into()) }
    fn fit(&self) -> f32 { self.natural.map_or(1., |natural| fitted(natural, self.stage())) }
    fn scale(&self) -> f32 { self.zoom.unwrap_or_else(|| self.fit()) }
    fn size(&self) -> (f32, f32) { let scale = self.scale(); self.natural.map_or((0., 0.), |(width, height)| (width * scale, height * scale)) }
    fn loose(&self) -> bool { let (size, stage) = (self.size(), self.stage()); size.0 > stage.0 || size.1 > stage.1 }

    fn hold(&mut self) { let (size, stage) = (self.size(), self.stage()); self.offset = (held(self.offset.0, size.0, stage.0), held(self.offset.1, size.1, stage.1)); }

    fn zoom_to(&mut self, next: f32, at: (f32, f32), cx: &mut Context<Self>) {
        if self.natural.is_none() { return; }
        let (fit, scale) = (self.fit(), self.scale());
        let next = next.clamp(LEAST.min(fit), MOST);
        self.offset = (anchored_at(at.0, self.offset.0, scale, next), anchored_at(at.1, self.offset.1, scale, next));
        self.zoom = ((next - fit).abs() >= 0.001).then_some(next);
        if self.zoom.is_none() { self.offset = (0., 0.); }
        self.hold();
        cx.notify();
    }

    fn fit_window(&mut self, cx: &mut Context<Self>) { (self.zoom, self.offset) = (None, (0., 0.)); cx.notify(); }
    /// Ajustada o a su tamaño real.
    fn swap(&mut self, at: (f32, f32), cx: &mut Context<Self>) { if self.zoom.is_none() && self.fit() < 1. { self.zoom_to(1., at, cx); } else { self.fit_window(cx); } }

    fn turn(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.images.len() < 2 { return; }
        self.at = (self.at as isize + by).rem_euclid(self.images.len() as isize) as usize;
        self.fresh();
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.images.clear();
        if let Some(before) = self.before.take() { window.focus(&before, cx); }
        cx.notify();
    }

    fn off_center(&self, at: Point<Pixels>) -> (f32, f32) { let center = self.stage.get().center(); ((at.x - center.x).into(), (at.y - center.y).into()) }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform { return; }
        let scale = self.scale();
        match event.keystroke.key.as_str() {
            "escape" => self.close(window, cx),
            "right" => self.turn(1, cx),
            "left" => self.turn(-1, cx),
            "+" | "=" => self.zoom_to(scale * 1.25, (0., 0.), cx),
            "-" => self.zoom_to(scale / 1.25, (0., 0.), cx),
            "0" => self.fit_window(cx),
            "1" => self.zoom_to(1., (0., 0.), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(seen) = self.images.get(self.at).cloned() else { return };
        let ending = match media_type_of(seen.image.format()) { "image/jpeg" => "jpg", "image/svg+xml" => "svg", other => other.trim_start_matches("image/") };
        let name = seen.name.rsplit_once('.').map_or(seen.name.as_ref(), |(name, _)| name).replace([':', '·', '/', '\\'], "").trim().to_string();
        let proposed = seen.path.as_deref().map_or_else(|| format!("{}.{ending}", if name.is_empty() { "imagen" } else { &name }), |path| base_name(far::bare(path)).replace(['<', '>', ':', '"', '|', '?', '*'], "_"));
        let chosen = cx.prompt_for_new_path(&files::downloads(), Some(&proposed));
        self.error = None;
        cx.spawn(async move |viewer, cx| {
            let Ok(Ok(Some(to))) = chosen.await else { return };
            // El archivo se copia tal cual desde el equipo del servidor; una imagen pegada solo está aquí.
            let saved = match seen.path {
                Some(path) => match viewer.update(cx, |_, cx| files::copy_to(&path, to, cx)) { Ok(saved) => saved.await, Err(_) => return },
                None => cx.background_executor().spawn(async move { std::fs::write(to, seen.image.bytes()) }).await.map_err(|error| format!("No se pudo guardar la imagen: {error}")),
            };
            if let Err(why) = saved { let _ = viewer.update(cx, |viewer, cx| { viewer.error = Some(why.into()); cx.notify(); }); }
        }).detach();
    }

    fn tool(&self, id: &'static str, mark: &'static str, label: &'static str, hint: &'static str, look: Look) -> Pressable {
        act(tip(press(id, label, look), hint)).child(icon(mark, 16.))
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let Some(seen) = self.images.get(self.at).cloned() else { return div().into_any_element() };
        // Un texto que se puede seleccionar se queda con el teclado después de pulsar en él, aunque eso haya abierto el visor.
        if !self.focus.contains_focused(window, cx) { cx.on_next_frame(window, |viewer, window, cx| if !viewer.images.is_empty() { window.focus(&viewer.focus, cx); }); }
        let ready = seen.image.clone().use_render_image(window, cx);
        if self.natural.is_none() { self.natural = ready.as_ref().map(|image| image.size(0)).filter(|size| size.width.0 > 0).map(|size| (size.width.0 as f32, size.height.0 as f32)); }
        let (natural, many) = (self.natural, self.images.len() > 1);
        let ((width, height), scale, zoomed) = (self.size(), self.scale(), self.zoom.is_some());
        let blind = natural.is_none();
        let detail = format!("{}{}", if many { format!("{} de {} · ", self.at + 1, self.images.len()) } else { String::new() }, natural.map_or("Cargando…".into(), |(width, height)| format!("{width} × {height}")));
        let (stage, loose, fits) = (self.stage.clone(), self.loose(), self.fit() < 1.);
        let path = seen.path.clone();
        let nav = |id: &'static str, label: &'static str, back: bool| press(id, label, look).absolute().top(relative(0.5)).mt(u(-20.)).map(|button| if back { button.left(u(16.)) } else { button.right(u(16.)) }).size(u(40.)).justify_center().rounded(u(16.)).border_color(white().opacity(0.1)).bg(rgba(0x141416b3)).text_color(white())
            .hover(|button| button.bg(rgba(0x28282ce6))).child(icon("arrow-right", 18.).when(back, |mark| mark.with_transformation(Transformation::rotate(percentage(0.5)))));
        let near = |button: Pressable| off(button, blind).when(blind, |button| button.opacity(0.4));
        let viewer = div().id("visor").role(Role::Dialog).aria_label(format!("Imagen: {}", seen.name)).capture_key_down(cx.listener(Self::key)).occlude().absolute().inset_0().flex().flex_col().bg(black().opacity(0.88)).text_color(rgb(0xececec))
            .child(div().flex_none().flex().items_center().justify_between().gap(u(16.)).mt(u(10.)).mx(u(12.)).px(u(14.)).py(u(10.)).rounded(u(16.)).border_1().border_color(white().opacity(0.09)).bg(rgba(0x19191cd1))
                .child(div().min_w_0().flex().flex_col().gap(px(1.)).child(div().truncate().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(seen.name.clone())).child(div().text_size(u(11.)).text_color(white().opacity(0.6)).child(detail)))
                .child(div().flex_none().flex().items_center().gap(u(2.))
                    .child(near(self.tool("alejar", "minus", "Alejar", "Alejar (−)", look)).on_click(cx.listener(move |viewer, _, _, cx| viewer.zoom_to(scale / 1.25, (0., 0.), cx))))
                    .child(near(act(tip(press("tamano", "Cambiar tamaño", look), if zoomed { "Ajustar a la ventana (0)" } else { "Tamaño real (1)" })).min_w(u(54.))).child(format!("{} %", (scale * 100.).round()))
                        .on_click(cx.listener(move |viewer, _, _, cx| if zoomed { viewer.fit_window(cx) } else { viewer.zoom_to(1., (0., 0.), cx) })))
                    .child(near(self.tool("acercar", "plus", "Acercar", "Acercar (+)", look)).on_click(cx.listener(move |viewer, _, _, cx| viewer.zoom_to(scale * 1.25, (0., 0.), cx))))
                    .child(div().w(px(1.)).h(u(18.)).mx(u(6.)).bg(white().opacity(0.12)))
                    .when_some(path, |tools, path| { let shown = path.clone(); tools.child(self.tool("abrir", "external", "Abrir", "Abrir con la aplicación del sistema", look).on_click(move |_, _, cx| files::open(&path, cx)))
                        // El explorador de aquí no llega a lo de otro equipo.
                        .when(far::server_of(&shown).is_none(), |tools| tools.child(self.tool("carpeta", "folder", "Mostrar en la carpeta", "Mostrar en la carpeta", look).on_click(move |_, _, cx| files::reveal(&shown, cx)))) })
                    .child(self.tool("guardar", "download", "Guardar como", "Guardar como…", look).on_click(cx.listener(|viewer, _, _, cx| viewer.save(cx))))
                    .child(self.tool("cerrar", "close", "Cerrar", "Cerrar (Esc)", look).on_click(cx.listener(|viewer, _, window, cx| viewer.close(window, cx))))))
            .child(div().id("escena").relative().flex_1().min_h_0().overflow_hidden()
                .child(canvas(move |bounds, window, _| if stage.replace(bounds) != bounds { window.refresh(); }, |_, _, _, _| {}).absolute().size_full())
                .on_scroll(cx.listener(|viewer, event: &ScrollEvent, _, cx| {
                    let step = match event.delta { ScrollDelta::Pixels(delta) => f32::from(delta.y) * 0.0025, ScrollDelta::Lines(delta) => delta.y * 0.12 };
                    let (scale, at) = (viewer.scale(), viewer.off_center(event.position));
                    viewer.zoom_to(scale * step.exp(), at, cx);
                }))
                // Fuera de la imagen, un clic cierra.
                .on_mouse_down(MouseButton::Left, cx.listener(|viewer, _, window, cx| viewer.close(window, cx)))
                .on_mouse_move(cx.listener(|viewer, event: &MouseMoveEvent, _, cx| {
                    let Some(mut drag) = viewer.drag else { return };
                    let by: (f32, f32) = ((event.position.x - drag.from.x).into(), (event.position.y - drag.from.y).into());
                    // Si cabe entera no hay nada que arrastrar: soltar sigue siendo un clic.
                    drag.moved |= viewer.loose() && by.0.abs() + by.1.abs() > 3.;
                    viewer.drag = Some(drag);
                    viewer.offset = (drag.start.0 + by.0, drag.start.1 + by.1);
                    viewer.hold();
                    cx.notify();
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|viewer, event: &MouseUpEvent, _, cx| if let Some(drag) = viewer.drag.take() { if !drag.moved { let at = viewer.off_center(event.position); viewer.swap(at, cx); } }))
                .when(!blind, |scene| scene.child(div().absolute().left(relative(0.5)).top(relative(0.5)).ml(px(self.offset.0 - width / 2.)).mt(px(self.offset.1 - height / 2.)).w(px(width)).h(px(height))
                    .map(|image| if loose { image.cursor_grab() } else if fits { image.cursor_pointer() } else { image })
                    .on_mouse_down(MouseButton::Left, cx.listener(|viewer, event: &MouseDownEvent, _, cx| { viewer.drag = Some(Drag { from: event.position, start: viewer.offset, moved: false }); cx.stop_propagation(); }))
                    .rounded(u(4.)).shadow(vec![BoxShadow { color: black().opacity(0.55), offset: point(px(0.), px(24.)), blur_radius: px(80.), spread_radius: px(0.), inset: false }])
                    .child(img(seen.image.clone()).size_full().rounded(u(4.)))))
                .when(many, |scene| scene.child(nav("anterior", "Imagen anterior", true).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|viewer, _, _, cx| viewer.turn(-1, cx)))).child(nav("siguiente", "Imagen siguiente", false).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|viewer, _, _, cx| viewer.turn(1, cx)))))
                .children(self.error.clone().map(|error| div().absolute().bottom(u(18.)).left_0().right_0().flex().justify_center().child(div().id("fallo-del-visor").role(Role::Alert).aria_label(error.clone()).px(u(12.)).py(u(7.)).rounded(u(10.)).bg(rgba(0xea7b7b29)).text_size(u(12.)).text_color(rgb(0xf5a8a8)).child(error)))))
            .focus_trap("visor", &self.focus);
        let viewer = if cx.reduce_motion() { viewer.into_any_element() } else { viewer.with_animation("aparece", Animation::new(FADE).with_easing(ease_out_quint()), |viewer, shown| viewer.opacity(shown)).into_any_element() };
        // También se abre desde una ventana grande: va por encima de todo.
        deferred(viewer).with_priority(9).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn an_image_fits_the_window_without_growing() {
        assert_eq!(fitted((100., 50.), (1000., 800.)), 1.);
        assert_eq!(fitted((2000., 500.), (1048., 800.)), 0.5);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_cursor() {
        // Un punto a 100 del centro, con la imagen en su sitio: al doblar el tamaño, la imagen se corre 100 hacia el otro lado.
        assert_eq!(anchored_at(100., 0., 1., 2.), -100.);
        assert_eq!(anchored_at(0., 0., 1., 4.), 0.);
    }

    #[test]
    fn an_image_never_leaves_the_view() {
        assert_eq!(held(500., 300., 400.), 0., "si cabe, se queda centrada");
        assert_eq!((held(500., 600., 400.), held(-30., 600., 400.)), (124., -30.));
    }
}
