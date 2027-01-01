//! La terminal: el texto, el shell y el portapapeles, y su cursor. De `SettingsPanel.tsx` y `src/components/CursorSettings.tsx`.
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use super::draft::Draft;
use super::pages::Page;
use super::parts::{self, Name};
use crate::console::{family, Caret};
use crate::link;
use crate::look::{icon, Look, MONO};
use crate::ui::{field, u, Choice};

/// Cuántas líneas se pueden guardar.
const LEAST: u64 = 200;
const MOST: u64 = 200_000;

fn lines(text: &str) -> Option<u64> { text.trim().parse().ok().filter(|lines| (LEAST..=MOST).contains(lines)) }

/// Un trozo de terminal con la letra elegida.
fn preview(label: &'static str, draft: &Entity<Draft>, look: Look, cx: &App) -> Stateful<Div> {
    let draft = draft.read(cx);
    div().id("vista-previa-terminal").role(Role::Image).aria_label(label).min_w_0().min_h(u(112.)).p(u(16.)).flex().flex_col().gap(u(6.)).rounded(u(20.)).border_1().border_color(look.edge).bg(look.sidebar).text_color(look.text)
        .font_family(family(draft.text("fontFamily"), cx)).text_size(u(draft.number("fontSize") as f32)).line_height(relative(1.5))
}

/// Un campo con su nombre encima, sin el aire de una fila.
fn tight(name: Name, control: impl IntoElement, look: Look, window: &mut Window, cx: &mut App) -> Div { parts::stacked(name, control, look, window, cx).py_0() }

pub struct Terminal { draft: Entity<Draft>, font: Entity<InputState>, history: Entity<InputState>, shells: Vec<Value> }

impl Terminal {
    pub fn new(draft: Entity<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (typed, kept) = { let draft = draft.read(cx); (draft.text("fontFamily").to_string(), draft.number("scrollback").to_string()) };
        let font = cx.new(|cx| InputState::new(window, cx).placeholder("Fuente predeterminada de trex").default_value(typed));
        let history = cx.new(|cx| InputState::new(window, cx).default_value(kept));
        cx.subscribe(&font, |page, field, event: &InputEvent, cx| if let InputEvent::Change = event {
            let text = field.read(cx).value().to_string();
            page.draft.update(cx, |draft, cx| draft.set("fontFamily", text, cx));
        }).detach();
        cx.subscribe(&history, |page, field, event: &InputEvent, cx| if let InputEvent::Change = event {
            let text = field.read(cx).value();
            page.draft.update(cx, |draft, cx| {
                if let Some(lines) = lines(&text) { draft.set("scrollback", lines, cx); }
                draft.fault(Page::Terminal, lines(&text).is_none().then_some("Revisa el historial del terminal"), cx);
            });
            cx.notify();
        }).detach();
        // Al descartar, o si cambia en otra ventana, los campos siguen al borrador.
        cx.observe_in(&draft, window, |page, draft, window, cx| {
            let draft = draft.read(cx);
            let (font, kept, wrong) = (draft.text("fontFamily").to_string(), draft.number("scrollback").to_string(), draft.faulty(Page::Terminal));
            page.font.update(cx, |field, cx| if field.value() != font { field.set_value(font, window, cx); });
            page.history.update(cx, |field, cx| if !wrong && field.value().trim() != kept { field.set_value(kept, window, cx); });
            cx.notify();
        }).detach();
        let info = link::run("app_info", json!({}), cx);
        cx.spawn(async move |page, cx| {
            let Ok(Ok(info)) = info.await else { return };
            let _ = page.update(cx, |page, cx| { page.shells = info["shellOptions"].as_array().cloned().unwrap_or_default(); cx.notify(); });
        }).detach();
        Self { draft, font, history, shells: Vec::new() }
    }

    fn step(&mut self, by: i64, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.draft.read(cx).number("scrollback") as u64;
        let to = now.saturating_add_signed(by).clamp(LEAST, MOST).to_string();
        self.history.update(cx, |field, cx| field.set_value(to.clone(), window, cx));
        self.draft.update(cx, |draft, cx| { draft.set("scrollback", lines(&to).unwrap_or(LEAST), cx); draft.fault(Page::Terminal, None::<&str>, cx); });
        cx.stop_propagation();
    }

    fn shell(&self, look: Look, cx: &App) -> impl IntoElement {
        let now = self.draft.read(cx).text("shell").to_string();
        let mut choices: Vec<Choice> = self.shells.iter().map(|shell| {
            let text = |name: &str| shell[name].as_str().unwrap_or_default().to_string();
            let there = shell["available"] == true;
            let choice = Choice::new(text("id"), text("label")).off(!there);
            if there { choice } else { choice.detail("No disponible") }
        }).collect();
        if !choices.iter().any(|choice| choice.value == now) { choices.insert(0, Choice::new(now.clone(), if self.shells.is_empty() { "Predeterminado".into() } else { format!("{now} (actual)") })); }
        parts::pick("shell", "Shell", choices, 210., &self.draft, look, cx)
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let draft = self.draft.clone();
        let shown = preview("Vista previa del terminal", &draft, look, cx)
            .child(div().flex().flex_wrap().child(div().text_color(look.accent_strong).child("❯")).child(" Tu próximo proyecto empieza aquí.")).child(div().text_color(look.dim).child("Un espacio para crear, a tu ritmo."));
        let to = draft.clone();
        let sizes = parts::stepper("fontSize", "tamaño del texto", draft.read(cx).number("fontSize"), "px", (10., 24., 1.), look, move |size, _, cx| to.update(cx, |draft, cx| draft.set("fontSize", size as i64, cx)));
        let sizes = parts::row("Tamaño del texto", sizes, look, window, cx);
        let shell = parts::row("Shell", self.shell(look, cx), look, window, cx);
        // Lo que se busca, o lo que está mal, puede estar plegado.
        if draft.read(cx).faulty(Page::Terminal) || parts::sought("font", &draft, cx) || parts::sought("history", &draft, cx) { window.use_keyed_state("terminal-avanzado", cx, |_, _| false).update(cx, |open, _| *open = true); }
        let page = cx.entity();
        let (font, history, marks) = (self.font.clone(), self.history.clone(), draft.clone());
        let more = parts::folded("terminal-avanzado", "Avanzado", move |window, cx| {
            let wrong = lines(&history.read(cx).value()).is_none();
            let (up, down) = (page.clone(), page);
            let family = tight(Name::new("Fuente").hint("vacío: la de trex"), field(&font, "Fuente", look, window, cx).min_h(u(38.)).font_family(MONO), look, window, cx);
            let kept = div().capture_action(move |_: &MoveUp, window, cx| up.update(cx, |page, cx| page.step(1, window, cx))).capture_action(move |_: &MoveDown, window, cx| down.update(cx, |page, cx| page.step(-1, window, cx)))
                .child(field(&history, "Historial", look, window, cx).min_h(u(38.)).when(wrong, |field| field.border_color(look.danger)));
            let kept = tight(Name::new("Historial").hint("líneas, de 200 a 200.000"), kept, look, window, cx);
            div().flex().flex_col().gap(u(20.)).child(parts::spot("font", &marks, look, family, cx)).child(parts::spot("history", &marks, look, kept, cx)).into_any_element()
        }, look, window, cx);
        let paste = [parts::flag("copyOnSelect", "Copiar al seleccionar", &draft, look, window, cx).into_any_element(), parts::flag("imagePastePreview", "Revisar capturas antes de pegarlas", &draft, look, window, cx).into_any_element()];
        let text = [parts::spot("size", &draft, look, sizes, cx).into_any_element(), parts::spot("shell", &draft, look, shell, cx).into_any_element(), more.into_any_element()];
        div().mt(u(-8.)).flex().flex_col().gap(u(16.)).child(shown).child(parts::rows(text, look)).child(parts::title("Portapapeles", look)).child(parts::spot("clipboard", &draft, look, parts::rows(paste, look), cx))
    }
}

// --- El cursor -------------------------------------------------------------------------------

/// Un estilo con su nombre, su explicación, su forma y su grosor.
const PRESETS: [(&str, &str, &str, u8); 6] = [
    ("Automático", "Según la aplicación", "auto", 1), ("Fino", "Barra de 1 px", "bar", 1), ("Medio", "Barra de 2 px", "bar", 2),
    ("Grueso", "Barra de 4 px", "bar", 4), ("Bloque", "Un carácter completo", "block", 1), ("Subrayado", "Una línea inferior", "underline", 1),
];

/// Cada cuánto aparece y desaparece un cursor que parpadea.
const BLINK: Duration = Duration::from_millis(600);

pub struct Cursor(Entity<Draft>);

impl Cursor {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self { cx.observe(&draft, |_, _, cx| cx.notify()).detach(); Self(draft) }

    fn choose(&self, at: usize, cx: &mut App) { let (_, _, shape, width) = PRESETS[at]; self.0.update(cx, |draft, cx| { draft.set("cursorStyle", shape, cx); draft.set("cursorWidth", width, cx); }); }
}

/// El cursor como se verá, del alto de una letra de `size`.
fn sample(caret: Caret, size: f32, look: Look) -> Div {
    let (wide, high) = (size * 0.6, size * 1.12);
    let place = div().flex_none().w(u(wide)).h(u(high)).flex();
    match caret { Caret::Block => place.bg(look.accent_strong), Caret::Bar(width) => place.w(u(width.into())).bg(look.accent_strong), Caret::Underline => place.items_end().child(div().w_full().h(u(2.)).bg(look.accent_strong)) }
}

/// Si toca verlo, mientras parpadea. Con menos movimiento se queda quieto.
fn lit(blink: bool, window: &mut Window, cx: &mut App) -> bool {
    let beat = window.use_keyed_state("parpadeo", cx, |_, cx: &mut Context<bool>| {
        cx.spawn(async move |beat, cx| loop {
            cx.background_executor().timer(BLINK).await;
            if beat.update(cx, |lit, cx| { *lit = !*lit; cx.notify(); }).is_err() { return; }
        }).detach();
        true
    });
    !blink || cx.reduce_motion() || *beat.read(cx)
}

impl Render for Cursor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let draft = self.0.clone();
        let (shape, width, blink, size) = { let draft = draft.read(cx); (draft.text("cursorStyle").to_string(), draft.number("cursorWidth"), draft.flag("cursorBlink"), draft.number("fontSize") as f32) };
        let shape = ["bar", "block", "underline"].into_iter().find(|known| *known == shape).unwrap_or("auto");
        let shown = lit(blink, window, cx);
        let idea = preview("Vista previa del cursor", &draft, look, cx).child(div().flex().flex_wrap().items_center().child(div().text_color(look.accent_strong).child("❯")).child(" Escribe tu próxima idea ").child(sample(Caret::of(shape, width as u8), size, look).when(!shown, |caret| caret.invisible())));
        let chosen = PRESETS.iter().position(|(_, _, of, wide)| *of == shape && (shape != "bar" || f64::from(*wide) == width));
        let cards: Vec<_> = PRESETS.iter().enumerate().map(|(at, (name, detail, of, wide))| {
            let on = chosen == Some(at);
            parts::card(SharedString::from(format!("cursor-{name}")), *name, on, look).tab_stop(at == chosen.unwrap_or(0)).flex_row().items_center().min_h(u(68.)).px(u(10.)).py(u(12.)).text_color(if on { look.text } else { look.muted })
                .child(div().flex_none().w(u(12.)).h(u(23.)).flex().items_center().justify_center().child(sample(Caret::of(of, *wide), 16., look)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(3.)).line_height(relative(1.4)).child(div().font_weight(FontWeight::MEDIUM).child(*name)).child(div().text_color(look.dim).child(*detail)))
                .when(on, |card| card.child(icon("check", 13.).text_color(look.accent_strong))).on_click(cx.listener(move |page, _, _, cx| page.choose(at, cx)))
        }).collect();
        let presets = parts::grid(if parts::wide(window) < 680. { 2 } else { 3 }).gap(u(8.)).id("estilos-de-cursor").role(Role::RadioGroup).aria_label("Estilos predefinidos").on_key_down(cx.listener(move |page, event: &KeyDownEvent, window, cx| {
            let (now, all) = (chosen.unwrap_or(0), PRESETS.len());
            let to = match event.keystroke.key.as_str() { "right" | "down" => (now + 1) % all, "left" | "up" => (now + all - 1) % all, "home" => 0, "end" => all - 1, _ => return };
            page.choose(to, cx);
            window.prevent_default();
            cx.stop_propagation();
        })).children(cards);
        let shapes = vec![Choice::new("auto", "Automático"), Choice::new("bar", "Barra vertical"), Choice::new("block", "Bloque"), Choice::new("underline", "Subrayado")];
        let name = Name::new("Forma");
        let form = parts::row(if shape == "auto" { name.hint("la elige cada aplicación") } else { name }, parts::pick("cursorStyle", "Forma", shapes, 210., &draft, look, cx), look, window, cx).min_h(u(38.)).py_0();
        let to = draft.clone();
        let thick = (shape == "bar").then(|| {
            let steps = parts::stepper("cursorWidth", "grosor del cursor", width, "px", (1., 6., 1.), look, move |width, _, cx| to.update(cx, |draft, cx| draft.set("cursorWidth", width as i64, cx)));
            parts::row("Grosor", steps, look, window, cx).min_h(u(38.)).py_0()
        });
        let blinks = parts::slim("cursorBlink", "Parpadeo", &draft, look, window, cx);
        div().mt(u(-8.)).flex().flex_col().gap(u(16.)).child(idea).child(div().flex().flex_col().gap(u(12.)).child(parts::head("Estilos predefinidos", None, look, window, cx)).child(presets))
            .child(form).children(thick).child(parts::spot("blink", &draft, look, blinks, cx))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_history_out_of_range_is_not_taken() { assert_eq!(["200", " 5000 ", "200000", "199", "200001", "", "-5", "1e4"].map(lines), [Some(200), Some(5000), Some(200_000), None, None, None, None, None]); }
}
