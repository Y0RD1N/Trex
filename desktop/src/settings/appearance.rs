//! Apariencia: el tema, el acento, el tono, la bienvenida del chat y cómo se ve la interfaz. De `SettingsPanel.tsx`, `TonePicker.tsx` y
//! `ChatGreetingPicker`. Lo que se cambia se ve en la ventana al momento.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::accent::Accent;
use super::draft::Draft;
use super::parts::{self, Name, Rail, Slide};
use crate::art::{self, WELCOMES};
use crate::look::{self, icon, Look, ZOOMS};
use crate::theme::{Design, Surfaces, TONES};
use crate::ui::{u, Choice};

pub struct Appearance { draft: Entity<Draft>, accent: Entity<Accent> }

impl Appearance {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self {
        parts::rehearse(&draft, cx);
        cx.observe(&draft, |_, _, cx| cx.notify()).detach();
        Self { accent: cx.new(|cx| Accent::new(draft.clone(), cx)), draft }
    }

    fn tone(&self, look: Look, window: &mut Window, cx: &mut App) -> Div {
        let design = Design::read(self.draft.read(cx).all());
        let chosen = TONES.iter().find(|tone| (tone.hue, tone.tint) == (design.hue, design.tint)).map(|tone| tone.id);
        let name = TONES.iter().find(|tone| Some(tone.id) == chosen).map_or("Personalizado", |tone| tone.name);
        let draft = self.draft.clone();
        parts::drawer("tone", "Tono", name, &self.draft, look, window, cx, move |window, cx| {
            let cards = TONES.iter().map(|tone| {
                let (surfaces, on, draft) = (Surfaces::toned(look.dark, tone.hue, tone.tint), chosen == Some(tone.id), draft.clone());
                parts::card(tone.id, format!("Combinación {}: {}", tone.name, tone.detail), on, look)
                    .child(parts::sample(&surfaces, [tone.accent, surfaces.muted, surfaces.strong].map(Hsla::from))).child(parts::card_name(tone.name, on, look)).child(parts::card_note(tone.detail, look))
                    .on_click(move |_, _, cx| draft.update(cx, |draft, cx| { draft.set("surfaceHue", tone.hue, cx); draft.set("surfaceTint", tone.tint, cx); draft.set("theme", tone.accent.name(), cx); }))
            }).collect::<Vec<_>>();
            // El recorrido enseña cada matiz como se verá en las superficies: oscuro y apagado.
            let shade = |hue: f32, strength: f32| hsla(hue / 360., strength, 0.34, 1.);
            let hue = Slide { id: "surfaceHue", label: "Tono", value: design.hue.into(), range: (0., 360., 1.), unit: "°", rail: Rail::Tones((0..=9).map(|at| shade((at * 40) as f32, 0.45)).collect()), idle: false };
            let tint = Slide { id: "surfaceTint", label: "Intensidad", value: design.tint.into(), range: (0., 100., 1.), unit: " %", rail: Rail::Tones(vec![shade(design.hue.into(), 0.), shade(design.hue.into(), 0.55)]), idle: false };
            let columns = if parts::wide(window) < 820. { 2 } else { 3 };
            div().flex().flex_col().gap(u(12.)).child(parts::grid(columns).id("tonos").role(Role::RadioGroup).aria_label("Tono").children(cards))
                .child(parts::slide(hue, look, window, cx, number("surfaceHue", &draft))).child(parts::slide(tint, look, window, cx, number("surfaceTint", &draft))).into_any_element()
        })
    }

    fn greeting(&self, look: Look, window: &mut Window, cx: &mut App) -> Div {
        let value = self.draft.read(cx).text("chatWelcome");
        let (value, name) = WELCOMES.iter().find(|(id, _)| *id == value).copied().unwrap_or(WELCOMES[0]);
        let draft = self.draft.clone();
        parts::drawer("greeting", "Bienvenida del chat", name, &self.draft, look, window, cx, move |window, cx| {
            let cards = WELCOMES.iter().map(|(id, name)| {
                let (on, draft) = (*id == value, draft.clone());
                let shown = art::welcome(id, 170., look, window, cx).map_or_else(|| icon("code", 22.).text_color(look.accent_strong).into_any_element(), IntoElement::into_any_element);
                parts::card(SharedString::from(format!("bienvenida-{id}")), *name, on, look)
                    .child(div().h(u(68.)).flex().items_center().justify_center().overflow_hidden().rounded(u(10.)).bg(look.app).child(shown)).child(parts::card_name(*name, on, look).text_size(u(13.)))
                    .on_click(move |_, _, cx| draft.update(cx, |draft, cx| draft.set("chatWelcome", *id, cx)))
            }).collect::<Vec<_>>();
            parts::grid(if parts::wide(window) < 820. { 2 } else { 4 }).id("bienvenidas").role(Role::RadioGroup).aria_label("Bienvenida del chat").children(cards).into_any_element()
        })
    }
}

/// Lleva el valor de un deslizador al borrador.
pub(super) fn number(setting: &'static str, draft: &Entity<Draft>) -> impl Fn(f64, &mut Window, &mut App) + 'static {
    let draft = draft.clone();
    move |value, _, cx| draft.update(cx, |draft, cx| draft.set(setting, value as i64, cx))
}

impl Render for Appearance {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let draft = self.draft.clone();
        let spot = |target: &'static str, content: Div, cx: &App| parts::spot(target, &draft, look, content, cx).into_any_element();
        let to = draft.clone();
        let modes = vec![Choice::new("system", "Sistema").mark("system"), Choice::new("light", "Claro").mark("sun"), Choice::new("dark", "Oscuro").mark("moon")];
        let theme = parts::segments("appearance", "Tema", modes, draft.read(cx).text("appearance"), look, move |mode, _, cx| to.update(cx, |draft, cx| draft.set("appearance", mode.to_string(), cx)));
        let theme = parts::inline("Tema", None, theme, look, window, cx);
        let accent = parts::inline("Color de acento", Some("Colorea la bienvenida del chat, los controles y el cursor del terminal. Si se confunde con el fondo, trex lo aclara u oscurece lo justo para que se lea."), self.accent.clone(), look, window, cx);
        let (tone, greeting) = (self.tone(look, window, cx), self.greeting(look, window, cx));
        let sizes = ZOOMS.iter().map(|zoom| Choice::new(zoom.to_string(), format!("{zoom} %"))).collect();
        let zoom = parts::select("zoom", "Zoom de la interfaz", sizes, &look::zoom(cx).to_string(), 210., look, |zoom, _, cx| if let Ok(zoom) = zoom.parse() { look::set_zoom(zoom, cx); });
        let zoom = parts::row(Name::new("Zoom de la interfaz").info("También puedes usar Ctrl + rueda del ratón."), zoom, look, window, cx).min_h(u(68.));
        let clock = parts::pick("timeFormat", "Formato de hora", vec![Choice::new("24h", "24 horas · 17:40"), Choice::new("12h", "12 horas · 05:40 p. m.")], 210., &draft, look, cx);
        let clock = parts::row("Formato de hora", clock, look, window, cx).min_h(u(68.));
        let bars = parts::flag("autoHideScrollbars", Name::new("Ocultar barras de desplazamiento automáticamente").info("Aparecen al desplazarte o acercar el puntero al borde. Se ocultan tras 1,5 segundos de inactividad."), &draft, look, window, cx).py(u(12.));
        let first = [spot("theme", theme, cx), spot("accent", accent, cx), spot("tone", tone, cx)];
        let second = [spot("greeting", greeting, cx), spot("zoom", zoom, cx), spot("clock", clock, cx), spot("scrollbars", bars, cx)];
        div().flex().flex_col().gap(u(24.)).map(|page| page.child(parts::rows(first, look)).child(parts::title("Interfaz", look)).child(parts::rows(second, look)))
    }
}
