//! El estudio: lo que se le pide a Codex y, debajo, las imágenes del proyecto. Medidas de `ImageStudio.css`.
use std::sync::Arc;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{IndentInline, Input, InputEvent, InputState, OutdentInline, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use super::card::{card, columns, shelf, GAP};
use super::{ask, inline, told, Photo, Studio};
use crate::clock::now;
use crate::look::{icon, Look};
use crate::over;
use crate::settings::parts::check;
use crate::talk::media::{Media, Picture};
use crate::ui::{button, off, press, scratch, select, tip, u, Choice, Kind, Pressable};

/// Lo más largo que pueden ser unas instrucciones.
const MOST: usize = 6000;
/// El ancho del estudio y el aire que deja a los lados, el de la ventana y el suyo.
const WIDTH: f32 = 720.;
const AROUND: f32 = 48.;
const INSIDE: f32 = 42.;

/// La imagen de la que se parte: una de la biblioteca, por su nombre, o una de fuera entera.
#[derive(Clone)]
pub struct Reference { source: String, label: SharedString, preview: Option<Preview> }

#[derive(Clone)]
enum Preview { Path(String), Image(Arc<Image>) }

impl Reference {
    pub fn photo(photo: &Photo, label: SharedString) -> Self { Self { source: photo.id.clone(), label, preview: Some(Preview::Path(photo.preview.clone())) } }
    /// De la que salió otra: puede no estar ya en la biblioteca, así que no se enseña.
    pub fn original(source: String) -> Self { Self { source, label: "Referencia original".into(), preview: None } }
    fn outside(image: Arc<Image>, label: SharedString) -> Self { Self { source: inline(&image), label, preview: Some(Preview::Image(image)) } }
}

/// Con qué se empieza una petición.
#[derive(Clone, Default)]
pub struct Start { pub prompt: String, pub transparent: bool, pub reference: Option<Reference> }

pub struct Panel {
    studio: Entity<Studio>,
    prompt: Entity<TextareaState>,
    query: Entity<InputState>,
    reference: Option<Reference>,
    transparent: bool,
    count: usize,
    /// Se está enviando o eligiendo un archivo.
    sending: bool,
    choosing: bool,
    error: Option<SharedString>,
    /// Una petición tiene un solo identificador: si se reintenta no se crea dos veces.
    request: String,
    /// Las que se ven, y en filas de cuántas.
    photos: Vec<Photo>,
    columns: usize,
    rows: ListState,
    /// El formulario entero, para saber si el teclado está en alguno de sus controles.
    within: FocusHandle,
}

impl Focusable for Panel { fn focus_handle(&self, cx: &App) -> FocusHandle { self.prompt.focus_handle(cx) } }

/// Las de una búsqueda, por sus instrucciones.
fn found(photos: &[Photo], query: &str) -> Vec<Photo> { let query = query.trim().to_lowercase(); photos.iter().filter(|photo| photo.prompt.to_lowercase().contains(&query)).cloned().collect() }

impl Panel {
    pub fn new(studio: Entity<Studio>, start: Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prompt = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 11));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar"));
        cx.subscribe_in(&prompt, window, |_, prompt, event: &InputEvent, window, cx| if matches!(event, InputEvent::Change) {
            let text = prompt.read(cx).value();
            if text.chars().count() > MOST { let cut: String = text.chars().take(MOST).collect(); prompt.update(cx, |prompt, cx| prompt.set_value(cut, window, cx)); }
            cx.notify();
        }).detach();
        cx.subscribe(&query, |panel, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { panel.sift(true, cx); }).detach();
        cx.observe(&studio, |panel, _, cx| panel.sift(false, cx)).detach();
        let mut panel = Self { studio, prompt, query, reference: None, transparent: false, count: 1, sending: false, choosing: false, error: None, request: String::new(), photos: Vec::new(), columns: 3, rows: ListState::new(0, ListAlignment::Top, px(400.)), within: cx.focus_handle() };
        // El teclado se lo da quien la abre, que antes apunta a dónde tiene que volver.
        panel.fill(start, window, cx);
        panel.sift(false, cx);
        panel
    }

    /// Empieza otra petición, con el teclado en las instrucciones.
    pub fn start(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        self.fill(start, window, cx);
        let field = self.prompt.focus_handle(cx);
        window.focus(&field, cx);
    }

    fn fill(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        (self.reference, self.transparent, self.count, self.sending, self.error) = (start.reference, start.transparent, 1, false, None);
        self.request = format!("ventana-{}-{}", now(), cx.entity_id().as_u64());
        self.prompt.update(cx, |prompt, cx| prompt.set_value(start.prompt, window, cx));
        cx.notify();
    }

    /// Vuelve a elegir las imágenes que se ven. `top`: cambió la búsqueda y se empieza por arriba.
    fn sift(&mut self, top: bool, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value();
        self.photos = match &self.studio.read(cx).library { Some(Ok(library)) => found(library, &query), _ => Vec::new() };
        self.lay(top);
        cx.notify();
    }

    fn lay(&mut self, top: bool) {
        let (before, after) = (self.rows.item_count(), self.photos.len().div_ceil(self.columns));
        if top { self.rows.reset(after); return; }
        // Por el final: quien miraba más abajo no pierde su sitio.
        if after > before { self.rows.splice(before..before, after - before); } else if after < before { self.rows.splice(after..before, 0); }
        self.rows.remeasure();
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = true;
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Usar como referencia".into()) });
        cx.spawn_in(window, async move |panel, cx| {
            let path = match chosen.await { Ok(Ok(Some(paths))) => paths.into_iter().next(), _ => None };
            let read = match path { Some(path) => Some(cx.background_executor().spawn(async move { outside(&path) }).await), None => None };
            let _ = panel.update(cx, |panel, cx| {
                panel.choosing = false;
                match read { Some(Ok(reference)) => (panel.reference, panel.error) = (Some(reference), None), Some(Err(why)) => panel.error = Some(why), None => {} }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let prompt = self.prompt.read(cx).value().trim().to_string();
        if prompt.is_empty() || self.sending || !self.studio.read(cx).enabled() { return; }
        (self.sending, self.error) = (true, None);
        let mut request = json!({ "prompt": prompt, "count": self.count, "transparent": self.transparent, "requestId": self.request });
        if let Some(reference) = &self.reference { request["reference"] = json!(reference.source); }
        let session = self.studio.read(cx).session(cx);
        let (answer, sent) = (ask("images_create", json!({ "session": session, "request": request }), cx), self.request.clone());
        cx.spawn(async move |panel, cx| {
            let answer = told::<Value>(answer).await;
            let _ = panel.update(cx, |panel, cx| {
                // Mientras tanto se pudo empezar otra.
                if panel.request != sent { return; }
                match answer { Ok(_) => { let studio = panel.studio.clone(); cx.defer(move |cx| Studio::close(&studio, cx)); } Err(why) => (panel.sending, panel.error) = (false, Some(why)) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    // --- Cómo se ve ---------------------------------------------------------------------------

    /// La miniatura de 32 de una referencia.
    fn stamp(image: Arc<Image>) -> Img { img(image).size(u(32.)).rounded(u(4.)).object_fit(ObjectFit::Cover) }

    /// De qué imagen se parte, o de cuáles se puede: un archivo o lo que hay adjunto en el chat.
    fn source(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let chip = |id: SharedString, label: SharedString, hint: SharedString| tip(press(id, label, look), hint).max_w_full().rounded(u(10.)).border_color(look.border).bg(look.elevated).text_color(look.text).hover(move |chip| chip.bg(look.elevated.blend(look.text.opacity(0.08))));
        if let Some(reference) = &self.reference {
            let image = match &reference.preview { Some(Preview::Image(image)) => Some(image.clone()), Some(Preview::Path(path)) => match Media::of(cx).update(cx, |media, cx| media.picture(path, cx)) { Picture::Ready(image) => Some(image), _ => None }, None => None };
            return vec![chip("referencia".into(), format!("Quitar referencia: {}", reference.label).into(), "Quitar referencia".into()).gap(u(9.)).px(u(7.)).py(u(3.)).min_w_0().min_h(u(28.)).flex_initial()
                .children(image.map(Self::stamp)).child(div().min_w_0().truncate().child(reference.label.clone())).child(icon("close", 13.))
                .on_click(cx.listener(|panel, _, window, cx| { panel.reference = None; let field = panel.prompt.focus_handle(cx); window.focus(&field, cx); cx.notify(); })).into_any_element()];
        }
        let attached = self.studio.read(cx).composer.as_ref().and_then(WeakEntity::upgrade).map(|composer| composer.read(cx).pictures()).unwrap_or_default();
        let choosing = self.choosing;
        let pick = off(button("elegir-referencia", "Referencia", Kind::Plain, look), choosing).flex_row_reverse().child(if choosing { scratch("eligiendo", 14., look.muted, window, cx).into_any_element() } else { icon("image", 14.).into_any_element() })
            .when(!choosing, |button| button.on_click(cx.listener(|panel, _, window, cx| panel.choose(window, cx))));
        std::iter::once(pick.into_any_element()).chain(attached.into_iter().enumerate().map(|(at, (name, image))| {
            let label = SharedString::from(format!("Usar {name}"));
            chip(format!("adjunta-{at}").into(), label.clone(), label).p(u(2.)).child(Self::stamp(image.clone()))
                .on_click(cx.listener(move |panel, _, _, cx| { panel.reference = Some(Reference::outside(image.clone(), name.clone())); cx.notify(); })).into_any_element()
        })).collect()
    }

    fn form(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (limit, account) = { let studio = self.studio.read(cx); (usize::from(studio.prefs(cx).limit), studio.account(cx)) };
        let field = self.prompt.focus_handle(cx);
        let here = self.within.contains_focused(window, cx);
        let stuck = self.prompt.read(cx).value().trim().is_empty() || self.sending || !self.studio.read(cx).enabled();
        let most = window.viewport_size().height * 0.3;
        let transparent = self.transparent;
        div().track_focus(&self.within).flex_none().mx(u(20.)).p(u(12.)).flex().flex_col().rounded(u(12.)).border_1().border_color(if here { look.border.blend(look.text.opacity(0.38)) } else { look.strong }).bg(look.app)
            .child(div().id("instrucciones").min_h(u(90.)).max_h(most.max(u(90.).to_pixels(window.rem_size()))).py(u(4.)).cursor_text().on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&field, cx))
                // El tabulador pasa al siguiente control: aquí no se sangra nada.
                .capture_action(|_: &IndentInline, window, cx| { window.focus_next(cx); cx.stop_propagation(); }).capture_action(|_: &OutdentInline, window, cx| { window.focus_prev(cx); cx.stop_propagation(); })
                .child(Textarea::new(&self.prompt).xsmall().appearance(false).bordered(false).p_0().text_size(u(14.)).line_height(relative(1.6)).aria_label("Instrucciones de imagen")))
            .child(div().flex().flex_wrap().items_center().gap(u(9.)).my(u(12.)).text_size(u(12.)).text_color(look.muted).children(self.source(look, window, cx))
                .child(div().flex_1().flex().justify_end().child(check("transparente", "Fondo transparente", transparent, None, look).on_click(cx.listener(move |panel, _, _, cx| { panel.transparent = !transparent; cx.notify(); })))))
            .child(div().flex().flex_wrap().items_center().gap(u(9.)).pt(u(12.)).border_t_1().border_color(look.border)
                .child(div().flex_1().min_w_0().text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).child(format!("{account} · Usa cuota o créditos de Codex")))
                .when(limit > 1, |row| {
                    let (panel, choices) = (cx.entity(), (1..=limit).map(|count| Choice::new(count.to_string(), count.to_string())).collect());
                    row.child(select("cantidad", "Cantidad de imágenes", choices, &self.count.min(limit).to_string(), 58., look, move |count, _, cx| panel.update(cx, |panel, cx| { panel.count = count.parse().unwrap_or(1); cx.notify(); })))
                })
                .child(off(button("crear-imagen", if self.sending { "Enviando…" } else if self.reference.is_some() { "Crear versión" } else { "Generar" }, Kind::Primary, look), stuck).h(u(34.)).px(u(14.)).text_size(u(13.)).when(!stuck, |button| button.on_click(cx.listener(|panel, _, _, cx| panel.submit(cx))))))
            .children(self.error.clone().map(|error| div().id("fallo-de-imagen").role(Role::Alert).aria_label(error.clone()).mt(u(6.)).text_size(u(13.)).line_height(relative(1.5)).text_color(look.danger).child(error)))
    }

    /// Una fila de la biblioteca.
    fn row(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (look, first) = (Look::of(cx), at * self.columns);
        let cards = self.photos.iter().skip(first).take(self.columns).map(|photo| card(&self.studio, photo, "biblioteca", look, window, cx)).collect();
        let last = first + self.columns >= self.photos.len();
        div().w_full().px(u(20.)).pb(u(if last { 20. } else { GAP })).child(shelf(cards, self.columns)).into_any_element()
    }

    fn library(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: SharedString| div().id("aviso-de-biblioteca").role(Role::Status).aria_label(text.clone()).flex_none().min_h(u(100.)).px(u(20.)).pb(u(20.)).child(text);
        let small = |text: &'static str| note(text.into()).pt(u(8.)).text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).into_any_element();
        match &self.studio.read(cx).library {
            None => note("Cargando…".into()).into_any_element(),
            Some(Err(why)) => note(why.clone()).role(Role::Alert).into_any_element(),
            Some(Ok(_)) if self.photos.is_empty() => small(if self.query.read(cx).value().is_empty() { "Aquí aparecerán las imágenes y sus versiones. Los originales se conservan en este equipo." } else { "No hay coincidencias." }),
            Some(Ok(_)) => list(self.rows.clone(), cx.processor(|panel, at, window, cx| panel.row(at, window, cx))).with_sizing_behavior(ListSizingBehavior::Infer).flex_initial().min_h(u(100.)).w_full().into_any_element(),
        }
    }
}

/// Un archivo del equipo como referencia. El servidor solo admite estas dos clases.
fn outside(path: &std::path::Path) -> Result<Reference, SharedString> {
    let bytes = std::fs::read(path).map_err(|error| format!("No se pudo leer el archivo: {error}"))?;
    let format = match image::guess_format(&bytes) { Ok(image::ImageFormat::Png) => ImageFormat::Png, Ok(image::ImageFormat::Jpeg) => ImageFormat::Jpeg, _ => return Err("Elige una imagen PNG o JPEG.".into()) };
    Ok(Reference::outside(Arc::new(Image::from_bytes(format, bytes)), path.file_name().unwrap_or_default().to_string_lossy().into_owned().into()))
}

fn close_button(look: Look) -> Pressable {
    press("cerrar-imagenes", "Cerrar", look).size(u(31.)).justify_center().rounded(u(8.)).text_color(look.muted).hover(move |button| button.text_color(look.text).bg(look.text.opacity(0.08))).child(icon("close", 16.)).on_click(|_, _, cx| over::close(cx))
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let hint = if self.reference.is_some() { "¿Qué quieres cambiar y qué debe conservarse?" } else { "Describe la imagen, su composición y el estilo que buscas…" };
        if self.prompt.read(cx).presentation().placeholder() != hint { self.prompt.update(cx, |prompt, cx| prompt.set_placeholder(hint, window, cx)); }
        let room = (f32::from(window.viewport_size().width) / f32::from(u(1.).to_pixels(window.rem_size())) - AROUND).min(WIDTH) - INSIDE;
        let columns = columns(room);
        if columns != self.columns { self.columns = columns; self.lay(true); }
        let any = matches!(&self.studio.read(cx).library, Some(Ok(library)) if !library.is_empty());
        div().flex().flex_col().min_h_0().max_h(u(820.)).rounded(u(15.)).text_size(u(13.)).text_color(look.text)
            .child(div().flex_none().flex().items_center().gap(u(9.)).px(u(22.)).pt(u(18.)).pb(u(14.)).text_size(u(15.)).child(icon("image", 20.).text_color(look.accent)).child(div().flex_1().font_weight(FontWeight(570.)).child("Imágenes con Codex")).child(close_button(look)))
            .child(self.form(look, window, cx))
            .child(div().flex_none().flex().flex_wrap().items_center().gap(u(9.)).mt(u(18.)).mx(u(22.)).mb(u(12.)).child(div().flex_1().font_weight(FontWeight(570.)).child("Biblioteca del proyecto"))
                .when(any, |row| row.child(div().flex().items_center().gap(u(9.)).px(u(10.)).py(u(6.)).rounded(u(10.)).border_1().border_color(if self.query.focus_handle(cx).contains_focused(window, cx) { look.accent_strong } else { look.border }).text_color(look.dim).child(icon("search", 14.))
                    .child(div().w(u(130.)).text_color(look.text).child(Input::new(&self.query).xsmall().appearance(false).bordered(false).p_0().h(u(18.)).text_size(u(13.)).aria_label("Buscar imágenes"))))))
            .child(self.library(look, cx))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_library_is_searched_by_what_was_asked() {
        let photo = |prompt: &str| Photo { id: prompt.into(), path: String::new(), preview: String::new(), prompt: prompt.into(), transparent: false, width: 1, height: 1, source: None };
        let all = [photo("Un Faro al atardecer"), photo("Una tienda")];
        assert_eq!(found(&all, "  faro ").len(), 1);
        assert_eq!(found(&all, "").len(), 2);
        assert!(found(&all, "barco").is_empty());
    }

    #[test]
    fn only_png_and_jpeg_are_references() {
        let folder = std::env::temp_dir().join(format!("trex-referencia-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let made = |name: &str, bytes: &[u8]| { let path = folder.join(name); std::fs::write(&path, bytes).unwrap(); outside(&path) };
        let good = made("a.png", b"\x89PNG\r\n\x1a\n").unwrap();
        assert_eq!((good.label.as_ref(), good.source.starts_with("data:image/png;base64,")), ("a.png", true));
        // Manda lo que es, no cómo se llama.
        assert!(made("b.png", b"GIF89a").is_err_and(|why| why.contains("PNG o JPEG")));
        assert!(outside(&folder.join("nada.png")).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
