//! Cómo se ve una terminal según los ajustes: la letra, el cursor y cuántas líneas guarda. De `src/cursor.ts` y de lo que
//! `src/components/TerminalView.tsx` le pasa a xterm. Los colores de los comandos están en [`crate::look::Look::scheme`].
use std::sync::OnceLock;

use gpui_kit::*;
use serde_json::{Map, Value};

use crate::look::TERM;
use crate::nav;
use crate::settings::draft::whole;

/// La forma del cursor. La barra lleva su grosor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Caret { Block, Bar(u8), Underline }

impl Caret {
    pub fn of(shape: &str, width: u8) -> Self { match shape { "bar" => Self::Bar(width), "underline" => Self::Underline, _ => Self::Block } }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Console {
    pub font: SharedString,
    pub size: Pixels,
    /// `None` deja elegir a cada programa.
    pub caret: Option<Caret>,
    pub blink: bool,
    pub history: usize,
    pub shell: SharedString,
}

impl Console {
    /// Lo que está guardado en los ajustes.
    pub fn of(cx: &App) -> Self { Self::read(&nav::home(cx).map(whole).unwrap_or_default(), cx) }

    fn read(settings: &Map<String, Value>, cx: &App) -> Self {
        let text = |name: &str| settings.get(name).and_then(Value::as_str).unwrap_or_default();
        let number = |name: &str, usual: f64, least: f64, most: f64| settings.get(name).and_then(Value::as_f64).unwrap_or(usual).round().clamp(least, most);
        let shape = text("cursorStyle");
        Self {
            font: family(text("fontFamily"), cx), size: px(number("fontSize", 14., 10., 24.) as f32),
            caret: ["block", "bar", "underline"].contains(&shape).then(|| Caret::of(shape, number("cursorWidth", 1., 1., 6.) as u8)),
            blink: settings.get("cursorBlink").and_then(Value::as_bool).unwrap_or(true),
            history: number("scrollback", 10_000., 200., 200_000.) as usize, shell: SharedString::from(text("shell").to_string()),
        }
    }

    /// Lo que mide una casilla, con el mismo aire entre líneas que en la web.
    pub fn cell(&self, cx: &App) -> Size<Pixels> {
        let texts = cx.text_system();
        let face = texts.resolve_font(&font(self.font.clone()));
        let high = f32::from(texts.ascent(face, self.size) + texts.descent(face, self.size).abs()).ceil();
        size(texts.ch_advance(face, self.size).unwrap_or(self.size * 0.6), px((high * 1.12).floor()))
    }
}

/// La primera letra instalada de una lista como la de CSS; si no hay ninguna, la de Trex.
pub fn family(list: &str, cx: &App) -> SharedString {
    static INSTALLED: OnceLock<Vec<String>> = OnceLock::new();
    if list.trim().is_empty() { return TERM.into(); }
    first(list, INSTALLED.get_or_init(|| cx.text_system().all_font_names())).map_or_else(|| TERM.into(), |name| name.to_string().into())
}

fn first<'a>(list: &str, installed: &'a [String]) -> Option<&'a str> {
    list.split(',').map(|name| name.trim().trim_matches(['"', '\'']).trim()).find_map(|name| installed.iter().find(|known| known.eq_ignore_ascii_case(name))).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_first_installed_font_of_the_list_is_used() {
        let installed = ["Consolas", "Cascadia Mono"].map(String::from);
        assert_eq!(first(r#""Hack Nerd Font Mono", 'cascadia mono', Consolas, monospace"#, &installed), Some("Cascadia Mono"));
        assert_eq!((first("monospace", &installed), first(" , ", &installed)), (None, None));
    }
}
