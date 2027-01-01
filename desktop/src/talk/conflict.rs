//! Un parche que no se pudo aplicar: qué archivos cambiaron por su cuenta y cómo pedir que se resuelva.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::repository::{conflict_preview, EditConflict};

use super::items::plain;
use super::thread::{Thread, Wish};
use crate::look::{icon, Look, MONO};
use crate::ui::{button, chevron, press, u, Kind};

/// Lo que se propone escribir al asistente.
fn request(files: &[EditConflict]) -> String {
    let paths = files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>().join(", ");
    format!("Revisa el parche pendiente en {paths}. Vuelve a leer los archivos, conserva los cambios existentes y resuelve los bloques de conflicto antes de intentar aplicar el parche de nuevo.")
}

impl Thread {
    pub(super) fn conflict(&self, at: usize, id: &str, files: &[EditConflict], look: Look, cx: &mut Context<Self>) -> AnyElement {
        let key = SharedString::from(format!("parche-{id}"));
        let (open, one) = (self.is_open(&key), files.len() == 1);
        let label = format!("Parche pendiente · {}", if one { "1 conflicto".to_string() } else { format!("{} conflictos", files.len()) });
        let small = move |text: &'static str| div().mb(u(4.)).ml(u(24.)).text_size(u(12.)).text_color(look.muted).child(text);
        let rows = files.iter().enumerate().map(|(place, file)| {
            let key = SharedString::from(format!("parche-{id}-{place}"));
            let open = self.is_open(&key);
            div().border_t_1().border_color(look.subtle).flex().flex_col()
                .child(press(SharedString::from(format!("ver-{key}")), file.path.clone(), look).aria_expanded(open).w_full().gap(u(6.)).py(u(8.)).font_family(MONO).text_size(u(12.)).child(chevron(open, 11., look.dim)).child(div().min_w_0().child(file.path.clone())).on_click(self.toggler(key.clone(), at, cx)))
                .when(open, |row| row.child(div().id(SharedString::from(format!("texto-{key}"))).max_h(u(260.)).overflow_y_scroll().mb(u(8.)).p(u(8.)).rounded(u(8.)).bg(look.code).font_family(MONO).text_size(u(11.)).line_height(relative(1.6)).text_color(look.text.opacity(0.94)).child(plain(format!("bloque-{key}"), conflict_preview(&file.preview))))
                    .when(file.truncated, |row| row.child(small("Vista previa abreviada."))))
        }).collect::<Vec<_>>();
        let wanted = request(files);
        div().id(SharedString::from(format!("conflicto-{id}"))).role(Role::Region).aria_label("Parche pendiente").w_full().flex().flex_wrap().items_start().gap_x(u(8.)).gap_y(u(4.)).px(u(8.)).py(u(4.)).text_size(u(13.))
            .child(div().flex_1().min_w(u(230.)).flex().flex_col()
                .child(press(SharedString::from(format!("ver-{key}")), label.clone(), look).aria_expanded(open).w_full().min_h(u(32.)).gap(u(8.)).rounded(u(8.)).hover(move |row| row.bg(look.hover)).child(icon("branch", 16.).text_color(look.warn)).child(div().min_w_0().child(label)).child(chevron(open, 13., look.dim)).on_click(self.toggler(key, at, cx)))
                .when(open, |all| all.child(small(if one { "El archivo conserva su versión actual." } else { "Los archivos conservan su versión actual." })).children(rows)))
            .when(!self.read_only, |all| all.child(button(SharedString::from(format!("resolver-{id}")), "Preparar resolución", Kind::Plain, look).on_click(cx.listener(move |_, _, _, cx| cx.emit(Wish::Draft(wanted.clone()))))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_request_names_every_file() {
        let file = |path: &str| EditConflict { path: path.into(), preview: String::new(), truncated: false };
        assert!(request(&[file("src/a.rs"), file("b.md")]).starts_with("Revisa el parche pendiente en src/a.rs, b.md. Vuelve a leer"));
    }
}
