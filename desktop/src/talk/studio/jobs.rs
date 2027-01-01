//! Lo que se pidió en un punto del chat, el permiso antes de crear nada y la imagen que Codex hace con su propia herramienta.
use std::collections::{BTreeMap, HashSet};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::state::ToolItem;

use super::card::{card, columns, shelf, short, GAP};
use super::{Job, Native, Photo, Stage};
use crate::look::{icon, Look};
use crate::talk::composer::Composer;
use crate::talk::rows::{Row, What};
use crate::talk::thread::{Thread, Wish};
use crate::ui::{button, u, Kind, Pressable};

/// Un trabajo con las imágenes que aún no enseña ninguna respuesta.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown { pub id: String, pub prompt: SharedString, pub status: Stage, pub error: Option<SharedString>, pub photos: Vec<Photo>, pub made: Option<String> }

impl Shown {
    /// `None` si la respuesta ya enseña todo lo que hizo.
    pub fn of(job: &Job, seen: &HashSet<String>) -> Option<Self> {
        let photos: Vec<Photo> = job.photos.iter().filter(|photo| !seen.contains(&photo.id)).cloned().collect();
        if job.status == Stage::Completed && !job.photos.is_empty() && photos.is_empty() { return None; }
        let made = (job.count > 1 && photos.len() == job.photos.len()).then(|| format!("{} de {}", photos.len(), job.count));
        Some(Self { id: job.id.clone(), prompt: job.prompt.clone().into(), status: job.status, error: job.error.clone().map(Into::into), photos, made })
    }
}

/// Pone cada trabajo tras la fila de lo que había al pedirlo, o al principio si no había nada.
pub fn weave(rows: &mut Vec<Row>, placed: Vec<(Option<usize>, Shown)>) {
    let mut spots: BTreeMap<usize, Vec<Shown>> = BTreeMap::new();
    for (spot, job) in placed {
        let after = spot.and_then(|item| rows.iter().rposition(|row| !row.items.is_empty() && row.items.start <= item));
        spots.entry(after.map_or(0, |row| row + 1)).or_default().push(job);
    }
    // Desde el final: así los sitios de antes siguen valiendo.
    for (at, jobs) in spots.into_iter().rev() {
        let under = at > 0 && matches!(rows[at - 1].what, What::Tool { .. });
        if at > 0 { rows[at - 1].closes = true; }
        rows.insert(at, Row { key: format!("imagenes-{}", jobs[0].id).into(), items: 0..0, what: What::Images { jobs, under }, closes: true });
    }
}

fn small(text: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).child(text.into()) }

impl Thread {
    /// Varias imágenes en columnas, según lo ancho que sea el hilo. `less`: lo que le quita el sangrado.
    fn results(&self, photos: &[Photo], less: f32, look: Look, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(studio) = self.studio.clone() else { return div() };
        let wide = studio.read(cx).wide.clone();
        let columns = columns(wide.get() - less);
        let cards: Vec<AnyElement> = photos.iter().map(|photo| card(&studio, photo, "trabajo", look, window, cx)).collect();
        let mut rows = Vec::new();
        let mut cards = cards.into_iter().peekable();
        while cards.peek().is_some() { rows.push(shelf(cards.by_ref().take(columns).collect(), columns)); }
        div().relative().my(u(8.)).flex().flex_col().gap(u(GAP)).children(rows).child(canvas(move |bounds, window, cx| {
            let now = f32::from(bounds.size.width) / f32::from(u(1.).to_pixels(window.rem_size())) + less;
            if self::columns(wide.replace(now) - less) != self::columns(now - less) { let studio = studio.clone(); cx.defer(move |cx| studio.update(cx, |_, cx| cx.notify())); }
        }, |_, _, _, _| {}).absolute().size_full())
    }

    pub(in crate::talk) fn images(&self, jobs: &[Shown], under: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let less = if under { 30. } else { 0. };
        div().flex().flex_col().children(jobs.iter().map(|job| {
            let (id, stop) = (|part: &str| SharedString::from(format!("{part}-{}", job.id)), job.id.clone());
            let told = format!("{} · Codex", job.status.label());
            div().py(u(2.)).pl(u(less)).flex().flex_col()
                .child(div().id(id("estado")).role(Role::Status).aria_label(told.clone()).flex().items_center().gap(u(9.)).min_h(u(23.)).text_size(u(12.)).text_color(look.muted).child(icon("image", 15.)).child(told).children(job.made.clone())
                    .when(job.status.active(), |title| title.child(div().flex_1()).child(button(id("parar"), "Cancelar", Kind::Plain, look).on_click(cx.listener(move |thread, _, _, cx| {
                        if let Some(studio) = &thread.studio { studio.update(cx, |studio, cx| studio.decide(&stop, false, cx)); }
                        cx.emit(Wish::Answered);
                    })))))
                .child(div().id(id("pedido")).mt(u(4.)).text_size(u(self.size)).line_height(relative(1.5)).line_clamp(3).child(job.prompt.clone()).tooltip({ let whole = short(&job.prompt); move |window, cx| Tooltip::new(whole.clone()).build(window, cx) }))
                .children(job.error.clone().map(|error| div().id(id("fallo")).role(Role::Alert).mt(u(6.)).text_size(u(13.)).text_color(look.danger).child(error)))
                .when(!job.photos.is_empty(), |row| row.child(self.results(&job.photos, less, look, window, cx)))
        })).into_any_element()
    }

    /// Lo que va bajo la herramienta con la que Codex crea una imagen.
    pub(in crate::talk) fn native(&self, tool: &ToolItem, look: Look, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let native = self.studio.clone()?.update(cx, |studio, cx| studio.native(tool, cx))?;
        let told = |text: SharedString| div().my(u(8.)).py(u(8.)).child(small(text, look)).into_any_element();
        match native {
            Native::Asked => Some(told("Preparando imagen…".into())),
            Native::Failed(why) => Some(told(why)),
            Native::Missing => None,
            Native::Ready(photo) => Some(self.results(&[photo], 0., look, window, cx).into_any_element()),
        }
    }
}

impl Composer {
    /// Antes de gastar la cuota de la persona se le pregunta, encima de lo que esté escribiendo.
    pub(in crate::talk) fn consent(&self, look: Look, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let studio = self.studio.clone()?;
        let (error, asked, account, for_all) = { let studio = studio.read(cx); (studio.error.clone(), studio.jobs.iter().find(|job| job.status == Stage::Approval).cloned(), studio.account(cx), studio.for_all(cx)) };
        let card = || div().id("permiso-de-imagenes").px(u(16.)).py(u(14.)).border_b_1().border_color(look.border).flex().flex_col();
        if let Some(error) = error {
            return Some(card().role(Role::Alert).aria_label(error.clone()).items_start().child(small(error, look)).child(button("cerrar-fallo-de-imagenes", "Cerrar", Kind::Plain, look).on_click(cx.listener(move |composer, _, window, cx| {
                studio.update(cx, |studio, cx| studio.clear_error(cx));
                composer.focus(window, cx);
            }))).into_any_element());
        }
        let job = asked.filter(|_| studio.read(cx).enabled())?;
        // El botón pulsado desaparece con la tarjeta: se sigue escribiendo.
        let decides = |button: Pressable, approve: bool, cx: &mut Context<Self>| { let (studio, id) = (studio.clone(), job.id.clone()); button.on_click(cx.listener(move |composer, _, window, cx| { studio.update(cx, |studio, cx| studio.decide(&id, approve, cx)); composer.focus(window, cx); })) };
        let what = if job.count == 1 { "una imagen".to_string() } else { format!("{} imágenes", job.count) };
        let warning = format!("Envía la solicitud a OpenAI y consume cuota o créditos de Codex.{}", if for_all { " También autoriza las siguientes solicitudes de este chat." } else { "" });
        Some(card().role(Role::Group).aria_label("Autorizar imágenes").text_size(u(13.))
            .child(div().font_weight(FontWeight(560.)).child(format!("Generar {what} con {account}")))
            .child(div().id("pedido-de-imagen").max_h(window.viewport_size().height * 0.2).overflow_y_scroll().child(div().my(u(7.)).child(job.prompt.clone())).children(job.reference.as_ref().map(|reference| div().my(u(7.)).child(format!("Referencia · {reference}")))))
            .child(small(warning, look))
            .child(div().mt(u(10.)).flex().flex_wrap().justify_end().gap(u(8.)).child(decides(button("rechazar-imagen", "Rechazar", Kind::Plain, look), false, cx))
                .child(decides(button("permitir-imagen", if for_all { "Permitir en este chat" } else { "Generar" }, Kind::Primary, look), true, cx))).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn photo(id: &str) -> Photo { Photo { id: id.into(), path: String::new(), preview: String::new(), prompt: String::new(), transparent: false, width: 1, height: 1, source: None } }
    fn job(status: Stage, count: usize, photos: &[&str]) -> Job { Job { id: "j".into(), request_id: "r".into(), prompt: "Un faro".into(), reference: None, count, status, photos: photos.iter().map(|id| photo(id)).collect(), error: None } }
    fn row(key: &str, items: std::ops::Range<usize>, what: What) -> Row { Row { key: key.to_string().into(), items, what, closes: false } }

    #[test]
    fn what_a_reply_shows_is_not_repeated() {
        let seen = HashSet::from(["a".to_string()]);
        assert_eq!(Shown::of(&job(Stage::Completed, 1, &["a"]), &seen), None);
        let some = Shown::of(&job(Stage::Completed, 2, &["a", "b"]), &seen).unwrap();
        assert_eq!((some.photos.len(), some.made), (1, None));
        assert_eq!(Shown::of(&job(Stage::Running, 2, &["b"]), &seen).unwrap().made.as_deref(), Some("1 de 2"));
        assert!(Shown::of(&job(Stage::Completed, 1, &[]), &seen).is_some(), "sin imágenes se sigue viendo cómo acabó");
    }

    #[test]
    fn each_job_goes_after_what_was_there_when_it_was_asked() {
        let shown = |id: &str| { let mut job = job(Stage::Running, 1, &[]); job.id = id.into(); Shown::of(&job, &HashSet::new()).unwrap() };
        let mut rows = vec![row("u", 0..1, What::Thinking), row("h", 1..2, What::Tool { whole: false, implement: false }), row("v", 3..6, What::Commands), row("trabajando", 6..6, What::Working)];
        // El elemento 2 no tiene fila propia: va con la anterior.
        weave(&mut rows, vec![(None, shown("z")), (Some(2), shown("a")), (Some(5), shown("b")), (Some(1), shown("c"))]);
        assert_eq!(rows.iter().map(|row| row.key.as_ref()).collect::<Vec<_>>(), ["imagenes-z", "u", "h", "imagenes-a", "v", "imagenes-b", "trabajando"]);
        assert!(rows[2].closes, "el árbol de herramientas acaba donde empieza la imagen");
        assert!(matches!(&rows[3].what, What::Images { jobs, under: true } if jobs.len() == 2));
        assert!(matches!(&rows[5].what, What::Images { jobs, under: false } if jobs.len() == 1));
    }
}
