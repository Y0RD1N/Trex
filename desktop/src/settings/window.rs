//! Ventana, con el marco de los paneles, las transparencias y el movimiento, y Colores, con los del terminal. Comparten la vista
//! previa. De `src/components/WorkspaceAppearance.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::appearance::number;
use super::draft::Draft;
use super::pages::Page;
use super::parts::{self, Name, Rail, Slide};
use crate::look::{Look, MONO};
use crate::theme::{Design, Surfaces, BACKDROPS, FRAMES, SCHEMES};
use crate::ui::{off, u};

pub struct Workspace { draft: Entity<Draft>, page: Page }

impl Workspace {
    pub fn new(draft: Entity<Draft>, page: Page, cx: &mut Context<Self>) -> Self {
        parts::rehearse(&draft, cx);
        cx.observe(&draft, |_, _, cx| cx.notify()).detach();
        Self { draft, page }
    }

    fn preview(&self, design: &Design, look: Look, window: &mut Window, cx: &mut App) -> Div {
        let surfaces = Surfaces::toned(look.dark, design.hue, design.tint);
        let inks = design.scheme.inks(look.dark);
        let ansi = |at: usize| Hsla::from(rgb(inks[at]));
        let (radius, margin) = (f32::from(design.frame.radius), f32::from(design.frame.margin));
        let marked = if look.dark { white().opacity(0.19) } else { black().opacity(0.14) };
        let line = || div().flex().flex_wrap();
        let panel = div().min_w_0().flex().flex_col().gap(u(8.)).p(u((radius * 0.7).max(16.))).rounded(u(radius)).border_1().border_color(if design.frame.edge { surfaces.strong.into() } else { transparent_black() }).bg(Hsla::from(surfaces.app)).text_color(Hsla::from(surfaces.text))
            .font_family(MONO).text_size(u(11.)).line_height(relative(1.5))
            .child(div().mb(u(4.)).font_family(crate::look::SANS).opacity(0.65).child("trex · tu espacio de trabajo"))
            .child(line().gap(u(7.)).child(div().text_color(Hsla::from(design.accent)).child("❯")).child("npm run dev")).child(div().text_color(ansi(2)).child("✓ Proyecto listo para trabajar")).child(div().text_color(ansi(1)).child("Error: ejemplo de mensaje"))
            .child(line().items_center().gap(u(7.)).child(div().px(u(4.)).py(u(2.)).rounded(u(2.)).bg(marked).child("Texto seleccionado")).child(div().text_color(ansi(4)).child("src/App.tsx")));
        div().min_w_0().flex().flex_col().gap(u(12.)).child(parts::head("Vista previa", None, look, window, cx))
            .child(div().id("vista-previa").role(Role::Image).aria_label("Vista previa del marco y los colores").p(u(margin)).rounded(u(20.)).border_1().border_color(look.edge).bg(Hsla::from(surfaces.sidebar)).child(panel))
    }

    fn palettes(&self, design: &Design, look: Look, window: &mut Window, cx: &mut App) -> Div {
        let surfaces = Surfaces::toned(look.dark, design.hue, design.tint);
        let cards = SCHEMES.iter().map(|scheme| {
            let (on, draft) = (scheme.id == design.scheme.id, self.draft.clone());
            let inks = scheme.inks(look.dark);
            parts::card(scheme.id, format!("Paleta {}", scheme.name), on, look).child(parts::sample(&surfaces, (1..=6).map(|at| Hsla::from(rgb(inks[at]))))).child(parts::card_name(scheme.name, on, look)).child(parts::card_note(scheme.detail, look))
                .on_click(move |_, _, cx| draft.update(cx, |draft, cx| draft.set("colorScheme", scheme.id, cx)))
        }).collect::<Vec<_>>();
        parts::block(look).child(parts::head("Colores del terminal", None, look, window, cx)).child(parts::grid(if parts::wide(window) < 820. { 2 } else { 4 }).id("paletas").role(Role::RadioGroup).aria_label("Colores del terminal").children(cards))
    }

    fn frame(&self, design: &Design, look: Look, window: &mut Window, cx: &mut App) -> Div {
        let chosen = FRAMES.iter().find(|(_, _, _, frame)| *frame == design.frame).map(|(id, ..)| *id);
        let cards = FRAMES.iter().map(|(id, name, detail, frame)| {
            let (on, draft) = (chosen == Some(*id), self.draft.clone());
            let shown = div().h(u(44.)).p(u(f32::from(frame.margin) / 2. + 2.)).rounded(u(10.)).bg(look.inset).child(div().size_full().rounded(u(f32::from(frame.radius) / 2.)).border_1().border_color(if frame.edge { look.strong } else { transparent_black() }).bg(look.app));
            parts::card(*id, *name, on, look).child(shown).child(parts::card_name(*name, on, look)).child(parts::card_note(*detail, look))
                .on_click(move |_, _, cx| draft.update(cx, |draft, cx| { draft.set("terminalRadius", frame.radius, cx); draft.set("terminalMargin", frame.margin, cx); draft.set("terminalBorder", frame.edge, cx); }))
        }).collect::<Vec<_>>();
        let slide = |id, label, value: u16, most| Slide { id, label, value: value.into(), range: (0., most, 1.), unit: " px", rail: Rail::Plain, idle: false };
        let own = div().absolute().left(u(56.)).top(u(2.)).text_size(u(11.)).font_weight(FontWeight::NORMAL).text_color(look.dim).child("Personalizado");
        parts::block(look).child(parts::head("Marco", None, look, window, cx).relative().when(chosen.is_none(), |head| head.child(own)))
            .child(parts::grid(if parts::wide(window) < 440. { 1 } else { 3 }).id("marcos").role(Role::RadioGroup).aria_label("Marco").children(cards))
            .child(parts::slide(slide("terminalRadius", "Redondeado", design.frame.radius, 36.), look, window, cx, number("terminalRadius", &self.draft)))
            .child(parts::slide(slide("terminalMargin", "Margen", design.frame.margin, 24.), look, window, cx, number("terminalMargin", &self.draft)))
            .child(parts::flag("terminalBorder", "Borde", &self.draft, look, window, cx))
    }

    fn glass(&self, design: &Design, look: Look, window: &mut Window, cx: &mut App) -> Div {
        // Solo Windows sabe pintar algo detrás de esta ventana.
        let backdrops = cfg!(windows);
        let info = if backdrops { "Deja elegir un fondo translúcido para la ventana. Respeta la opción del sistema de reducir la transparencia." } else { "En este sistema la ventana sigue opaca." };
        let block = parts::block(look).child(parts::head("Transparencias", None, look, window, cx)).child(parts::flag("glass", Name::new("Efecto cristal").info(info), &self.draft, look, window, cx));
        if !backdrops { return block; }
        let now = self.draft.read(cx).text("windowBackdrop").to_string();
        let chosen = BACKDROPS.iter().find(|(id, ..)| *id == now).map_or("solid", |(id, ..)| *id);
        let cards = BACKDROPS.iter().map(|(id, name, detail)| {
            let (on, idle, draft) = (chosen == *id, !design.glass && *id != "solid", self.draft.clone());
            off(parts::card(SharedString::from(format!("fondo-{id}")), *name, on, look), idle).child(parts::card_name(*name, on, look)).child(parts::card_note(*detail, look))
                .when(!idle, |card| card.on_click(move |_, _, cx| draft.update(cx, |draft, cx| draft.set("windowBackdrop", *id, cx))))
        }).collect::<Vec<_>>();
        let opacity = Slide { id: "materialTint", label: "Opacidad", value: design.material.into(), range: (45., 90., 5.), unit: " %", rail: Rail::Plain, idle: !design.glass || chosen == "solid" };
        block.child(parts::head("Fondo de la ventana", Some("Mica y Acrílico los pinta Windows 11 detrás de la ventana. Baja la opacidad para ver más del fondo de escritorio. En Windows 10 la ventana sigue opaca."), look, window, cx))
            .child(parts::grid(if parts::wide(window) < 820. { 2 } else { 4 }).id("fondos").role(Role::RadioGroup).aria_label("Fondo de la ventana").mb(u(4.)).children(cards))
            .child(parts::slide(opacity, look, window, cx, number("materialTint", &self.draft)))
    }

    fn motion(&self, look: Look, window: &mut Window, cx: &mut App) -> Div {
        let (on, draft) = (self.draft.read(cx).text("motion") == "reduced", self.draft.clone());
        parts::block(look).child(parts::head("Movimiento", None, look, window, cx)).child(parts::toggle("motion", "Reducir animaciones", on, look, window, cx, move |on, _, cx| draft.update(cx, |draft, cx| draft.set("motion", if on { "reduced" } else { "system" }, cx))))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let design = Design::read(self.draft.read(cx).all());
        let page = div().flex().flex_col().gap(u(24.));
        let preview = self.preview(&design, look, window, cx);
        if self.page == Page::Palette { let palettes = self.palettes(&design, look, window, cx); return page.child(palettes).child(preview); }
        let (frame, glass, motion) = (self.frame(&design, look, window, cx), self.glass(&design, look, window, cx), self.motion(look, window, cx));
        page.child(preview).child(parts::spot("frame", &self.draft, look, frame, cx)).child(parts::spot("glass", &self.draft, look, glass, cx)).child(parts::spot("motion", &self.draft, look, motion, cx))
    }
}
