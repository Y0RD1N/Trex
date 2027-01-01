//! Dictar en el cuadro de texto: el botón, lo que se oye mezclado con lo que se escribe y enviar al terminar. De `src/hooks/useDictation.ts`
//! y lo del dictado en `src/components/ChatView.tsx`. El micrófono es de `voice/dictation.rs` y la mezcla, de `trex_engine::voice::draft`.
use std::time::Duration;

use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::voice::draft::{edited, hear, Draft, Heard, Live};

use super::composer::Composer;
use crate::look::{icon, Look};
use crate::ui::{off, press, tip, u, Pressable};
use crate::voice::{self, Dictation, Phase, Told, What};

/// Lo que se queda a la vista por qué falló.
const TROUBLE: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct Dictating {
    /// El trozo del texto que aún puede cambiar.
    live: Option<Live>,
    /// El último texto que se vio aquí: lo que difiera de él lo escribió la persona.
    known: String,
    /// Lo que se oye mientras el teclado compone una letra espera a que termine.
    held: Vec<What>,
    trouble: Option<(SharedString, Task<()>)>,
    /// Se envía en cuanto esté escrito lo último que se dijo.
    pub(super) flushing: bool,
}

/// Junta con la anterior lo que solo la corrige.
fn hold(held: &mut Vec<What>, what: What) {
    if let (Some(What::Words { segment, done: false, .. }), What::Words { segment: next, .. }) = (held.last(), &what) { if segment == next { held.pop(); } }
    held.push(what);
}

impl Composer {
    /// El nombre de este cuadro de texto para el micrófono.
    fn mouth(&self, cx: &Context<Self>) -> String { format!("cuadro-{}", cx.entity_id()) }

    fn dictation(cx: &App) -> Option<Entity<Dictation>> { voice::whole(cx).map(|voice| voice.read(cx).dictation.clone()) }

    fn dictates(&self, cx: &Context<Self>) -> Option<Phase> { Self::dictation(cx)?.read(cx).phase(&self.mouth(cx)) }

    pub(super) fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dictation) = Self::dictation(cx) else { return };
        cx.observe(&dictation, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&dictation, window, |composer, _, told: &Told, window, cx| if told.to == composer.mouth(cx) { composer.hear_voice(told.what.clone(), window, cx); }).detach();
        cx.observe_in(&self.field, window, |composer, field, window, cx| {
            if composer.voice.held.is_empty() || field.read(cx).is_composing() { return; }
            for what in std::mem::take(&mut composer.voice.held) { composer.put_voice(what, window, cx); }
        }).detach();
        // Al cerrar el chat el micrófono no se queda abierto.
        let mouth = self.mouth(cx);
        cx.on_release(move |_, cx| dictation.update(cx, |dictation, cx| dictation.cancel(&mouth, cx))).detach();
    }

    fn hear_voice(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        if let What::Ended(Some(why)) = &what {
            let gone = cx.spawn(async move |composer, cx| { cx.background_executor().timer(TROUBLE).await; let _ = composer.update(cx, |composer, cx| { composer.voice.trouble = None; cx.notify(); }); });
            self.voice.trouble = Some((why.clone().into(), gone));
        }
        if self.field.read(cx).is_composing() { hold(&mut self.voice.held, what); } else { self.put_voice(what, window, cx); }
        cx.notify();
    }

    fn put_voice(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        let What::Words { segment, text, done } = what else { self.voice.live = None; return };
        let (before, selection) = (self.text(cx), self.field.read(cx).selected_range());
        let next = hear(Draft { text: before.clone(), live: self.voice.live.take(), selection }, Heard { segment, text: &text, done });
        self.voice.live = next.live;
        if next.text == before { return; }
        self.voice.known = next.text.clone();
        self.write(&next.text, next.selection, window, cx);
    }

    /// La persona cambió el texto: lo que se dicta sigue en su sitio y lo que corrigió no se vuelve a tocar.
    pub(super) fn typed(&mut self, text: &str) {
        if self.voice.live.is_none() || self.voice.known == text { return; }
        self.voice.live = self.voice.live.take().map(|live| edited(live, &self.voice.known, text));
        self.voice.known = text.into();
    }

    pub(super) fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dictation) = Self::dictation(cx) else { return };
        let mouth = self.mouth(cx);
        self.voice.trouble = None;
        if self.dictates(cx).is_none() {
            self.voice.known = self.text(cx);
            self.voice.live = Some(Live::at(self.field.read(cx).selected_range()));
            self.focus(window, cx);
        }
        dictation.update(cx, |dictation, cx| dictation.toggle(&mouth, cx));
    }

    /// Lo que se oiga ya no va a este texto: se cambió por otro.
    pub(super) fn stop_dictating(&mut self, cx: &mut Context<Self>) {
        let mouth = self.mouth(cx);
        if let Some(dictation) = Self::dictation(cx).filter(|_| self.dictates(cx).is_some()) { dictation.update(cx, |dictation, cx| dictation.cancel(&mouth, cx)); }
        (self.voice.live, self.voice.flushing) = (None, false);
        self.voice.held.clear();
    }

    /// Enviar mientras se dicta: espera a lo último que se dijo y solo entonces envía. `true` si hay que esperar.
    pub(super) fn flush(&mut self, text: &Option<String>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.voice.flushing || self.field.read(cx).is_composing() { return true; }
        let mouth = self.mouth(cx);
        let Some(ended) = Self::dictation(cx).and_then(|dictation| dictation.update(cx, |dictation, cx| dictation.stop(&mouth, cx))) else { return false };
        self.voice.flushing = true;
        let text = text.clone();
        cx.spawn_in(window, async move |composer, cx| {
            let fine = ended.await == Ok(true);
            let _ = composer.update_in(cx, |composer, window, cx| {
                // Si mientras tanto se cambió el texto por otro, ya no hay nada que enviar.
                if std::mem::take(&mut composer.voice.flushing) && fine { composer.send(text, window, cx); }
                cx.notify();
            });
        }).detach();
        cx.notify();
        true
    }

    // --- Cómo se ve ----------------------------------------------------------------------------------

    /// Ya se está dictando aquí, aunque sea abriendo el micrófono o terminando.
    pub(super) fn is_dictating(&self, cx: &Context<Self>) -> bool { self.dictates(cx).is_some() }

    /// El micrófono. Con algo escrito deja su sitio al botón de enviar y se dicta desde «Más acciones».
    pub(super) fn microphone(&self, empty: bool, locked: bool, look: Look, cx: &mut Context<Self>) -> Option<Pressable> {
        let phase = self.dictates(cx);
        Self::dictation(cx).filter(|_| empty || phase.is_some())?;
        let active = matches!(phase, Some(Phase::Listening | Phase::Finishing));
        let label = if active { "Dejar de dictar" } else { "Dictar por voz" };
        let stuck = locked || matches!(phase, Some(Phase::Starting | Phase::Finishing));
        let button = tip(press("dictar", label, look), self.voice.trouble.as_ref().map_or(label.into(), |(why, _)| why.clone())).aria_toggled(if active { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .size(u(36.)).mr(u(if self.wide.get() < super::composer::TIGHT { 2. } else { 6. })).justify_center().rounded_full().text_color(look.text.blend(look.muted.opacity(0.5))).child(icon("mic", 20.))
            .when(active, |button| button.text_color(look.accent_strong).bg(look.accent.opacity(0.14)).border_color(look.border.blend(look.accent.opacity(0.55))))
            .hover(move |button| if active { button.bg(look.accent.opacity(0.22)) } else { button.bg(look.hover).text_color(look.text) });
        Some(off(button, stuck).when(!stuck, |button| button.on_click(cx.listener(|composer, _, window, cx| composer.dictate(window, cx)))))
    }

    /// Encima del texto: qué hace el micrófono o por qué falló.
    pub(super) fn dictation_line(&self, look: Look, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let (text, failed): (SharedString, bool) = match (&self.voice.trouble, self.dictates(cx)) {
            (Some((why, _)), _) => (why.clone(), true),
            (None, Some(Phase::Starting)) => ("Abriendo micrófono…".into(), false),
            (None, Some(Phase::Listening)) => ("Dictando".into(), false),
            (None, Some(Phase::Finishing)) => ("Finalizando dictado…".into(), false),
            (None, None) => return None,
        };
        Some(div().id("dictado").role(if failed { Role::Alert } else { Role::Status }).aria_label(text.clone()).my(u(4.)).text_size(u(11.)).text_color(if failed { look.danger } else { look.muted }).child(text))
    }

    /// Un punteado bajo lo que todavía puede cambiar. Se pinta encima del campo y no toca el texto.
    pub(super) fn provisional(&self, look: Look, cx: &App) -> Option<impl IntoElement> {
        let live = self.voice.live.as_ref().filter(|live| live.preview)?;
        let (field, range, text) = (self.field.clone(), live.start..live.end, self.text(cx));
        let words: Vec<_> = pieces(text.get(range.clone())?).into_iter().map(|piece| range.start + piece.start..range.start + piece.end).collect();
        Some(canvas(|_, _, _| (), move |_, (), window, cx| for line in underlines(&field, &words, window, cx) { window.paint_quad(fill(line, look.accent_strong).corner_radii(px(1.))); }).absolute().size_full())
    }
}

/// Las palabras de un texto: cada una cae entera en un renglón.
fn pieces(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found: Vec<std::ops::Range<usize>> = Vec::new();
    for (at, letter) in text.char_indices() {
        let end = at + letter.len_utf8();
        match found.last_mut() { _ if letter.is_whitespace() => {} Some(last) if last.end == at => last.end = end, _ => found.push(at..end) }
    }
    found
}

/// Los puntos que van debajo de unas palabras, también en el espacio que separa dos del mismo renglón.
fn underlines(field: &Entity<TextareaState>, words: &[std::ops::Range<usize>], window: &Window, cx: &App) -> Vec<Bounds<Pixels>> {
    let field = field.read(cx);
    let dot = window.rem_size() * (1.5 / 14.);
    let mut dots = Vec::new();
    let mut last: Option<Bounds<Pixels>> = None;
    for now in words.iter().filter_map(|word| field.range_to_bounds(word)) {
        let from = last.filter(|last| last.top() == now.top()).map_or(now.left(), |last| last.right());
        let y = now.top() + (now.bottom() - now.top()) * 0.86;
        let mut x = from;
        while x + dot <= now.right() { dots.push(Bounds::new(point(x, y), size(dot, dot))); x += dot * 2.; }
        last = Some(now);
    }
    dots
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn words(segment: u64, text: &str, done: bool) -> What { What::Words { segment, text: text.into(), done } }

    #[test]
    fn only_the_last_version_of_a_phrase_waits() {
        let mut held = Vec::new();
        for what in [words(0, "abre", false), words(0, "abre el", false), words(0, "abre el archivo", true), words(1, "y", false), What::Ended(None)] { hold(&mut held, what); }
        assert_eq!(held, [words(0, "abre el archivo", true), words(1, "y", false), What::Ended(None)]);
    }

    #[test]
    fn each_word_is_underlined_apart() {
        let text = "abre el\ncamión  ya";
        assert_eq!(pieces(text).into_iter().map(|piece| &text[piece]).collect::<Vec<_>>(), ["abre", "el", "camión", "ya"]);
        assert!(pieces("  ").is_empty());
    }
}
