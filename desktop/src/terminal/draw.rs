//! De la rejilla que guarda `alacritty_terminal` a lo que se pinta: tramos de texto, fondos y marcos, cada cosa en su casilla.
use std::ops::Range;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::index::Point as Place;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{color::Colors, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui_kit::*;

use super::boxes;
use crate::look::Look;

/// Dónde se buscan los signos que la letra elegida no trae. Sin esto los de una casilla (✔, ⚠, ⏺) saldrían como emojis, que ocupan dos.
const SIGNS: [&str; 4] = ["Segoe UI Symbol", "Apple Symbols", "Noto Sans Symbols2", "DejaVu Sans"];

/// Cómo va una letra. `under` es el color de su subrayado y si es ondulado; `wide`, si ocupa dos casillas.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style { ink: Hsla, bold: bool, italic: bool, strike: bool, under: Option<(Hsla, bool)>, wide: bool }

/// Un tramo seguido de una fila, con cuántos bytes lleva cada estilo.
#[derive(PartialEq, Debug)]
pub struct Piece { pub line: usize, pub column: usize, pub text: String, pub styles: Vec<(usize, Style)> }

/// Unas casillas seguidas de una fila y su color.
pub type Strip = (usize, Range<usize>, Hsla);

#[derive(Default)]
pub struct Picture { pub pieces: Vec<Piece>, pub backs: Vec<Strip>, boxes: Vec<(usize, usize, char, Hsla)> }

/// Alarga la última tira si esta casilla la sigue.
pub fn extend(strips: &mut Vec<Strip>, line: usize, column: usize, color: Hsla) {
    match strips.last_mut() { Some((at, columns, last)) if *at == line && columns.end == column && *last == color => columns.end += 1, _ => strips.push((line, column..column + 1, color)) }
}

/// El color que ocupa ese sitio en la tabla: los dieciséis del esquema elegido, los 240 calculados y detrás los de la ventana.
pub fn tone(at: usize, look: Look) -> Hsla {
    let step = |level: usize| if level == 0 { 0 } else { 55 + 40 * level as u32 };
    match at {
        0..=15 => rgb(look.scheme.inks(look.dark)[at]).into(),
        16..=231 => { let at = at - 16; rgb(step(at / 36) << 16 | step(at / 6 % 6) << 8 | step(at % 6)).into() }
        232..=255 => rgb((8 + 10 * (at as u32 - 232)) * 0x010101).into(),
        _ if at == NamedColor::Background as usize => look.app,
        _ if at == NamedColor::Cursor as usize => caret(look),
        _ => look.text,
    }
}

pub fn caret(look: Look) -> Hsla { if look.dark { look.accent } else { look.accent_strong } }

/// El color tal como se le dice a un programa que pregunta por él.
pub fn told(at: usize, own: &Colors, look: Look) -> Rgb {
    own[at].unwrap_or_else(|| { let color = Rgba::from(tone(at, look)); let byte = |part: f32| (part * 255.).round() as u8; Rgb { r: byte(color.r), g: byte(color.g), b: byte(color.b) } })
}

/// La pantalla lista para pintar. `solid` es la casilla que tapa el cursor: su letra se ve en el color del fondo.
pub fn picture<T: EventListener>(term: &Term<T>, solid: Option<Place>, look: Look) -> Picture {
    let content = term.renderable_content();
    let (offset, own) = (content.display_offset as i32, content.colors);
    let color = |color: Color, bold: bool| -> Hsla {
        let at = match color { Color::Spec(own) => return plain(own), Color::Named(name) => name as usize, Color::Indexed(at) => at as usize };
        // Lo destacado en uno de los ocho primeros sale en su versión viva, como en xterm.
        let at = if bold && at < 8 { at + 8 } else { at };
        own[at].map_or_else(|| tone(at, look), plain)
    };
    let mut picture = Picture::default();
    // La casilla que seguiría al último tramo, si sigue abierto, y los huecos que van por delante.
    let mut next: Option<(usize, usize)> = None;
    for cell in content.display_iter {
        let (line, column, flags) = ((cell.point.line.0 + offset) as usize, cell.point.column.0, cell.flags);
        let (mut ink, mut back) = (color(cell.fg, flags.contains(Flags::BOLD)), color(cell.bg, false));
        if flags.contains(Flags::INVERSE) { std::mem::swap(&mut ink, &mut back); }
        if back != look.app { extend(&mut picture.backs, line, column, back); }
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER | Flags::HIDDEN) { continue; }
        if flags.contains(Flags::DIM) { ink = ink.opacity(0.5); }
        if solid == Some(cell.point) { ink = look.app; }
        if boxes::drawn(cell.c) { picture.boxes.push((line, column, cell.c, ink)); next = None; continue; }
        let under = flags.intersects(Flags::ALL_UNDERLINES).then(|| (cell.underline_color().map_or(ink, |own| color(own, false)), flags.contains(Flags::UNDERCURL)));
        let style = Style { ink, bold: flags.contains(Flags::BOLD), italic: flags.contains(Flags::ITALIC), strike: flags.contains(Flags::STRIKEOUT), under, wide: flags.contains(Flags::WIDE_CHAR) };
        let c = if cell.c < ' ' { ' ' } else { cell.c };
        if c == ' ' && under.is_none() && !style.strike { continue; }
        // Una de dos casillas va sola: cada letra del tramo ocupa una al repartirlo y todas se buscan en las mismas reservas.
        let gap = next.filter(|&(at, from)| !style.wide && at == line && from <= column).map(|(_, from)| column - from);
        if gap.is_none() { picture.pieces.push(Piece { line, column, text: String::new(), styles: Vec::new() }); }
        let piece = picture.pieces.last_mut().expect("hay un tramo abierto");
        let mut put = |text: &str, style: Style| {
            piece.text.push_str(text);
            match piece.styles.last_mut() { Some((len, last)) if *last == style => *len += text.len(), _ => piece.styles.push((text.len(), style)) }
        };
        // Los huecos de en medio no se subrayan ni se tachan.
        if let Some(gap @ 1..) = gap { put(&" ".repeat(gap), Style { under: None, strike: false, wide: false, ..style }); }
        let mut letter = String::from(c);
        letter.extend(cell.zerowidth().into_iter().flatten());
        put(&letter, style);
        next = (!style.wide).then_some((line, column + 1));
    }
    picture
}

fn plain(color: Rgb) -> Hsla { rgb(u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b)).into() }

/// Dónde y con qué letra se pinta.
#[derive(Clone)]
pub struct Sheet { pub origin: Point<Pixels>, pub cell: Size<Pixels>, pub font: Font, pub size: Pixels }

impl Sheet {
    pub fn cells(&self, line: usize, columns: Range<usize>) -> Bounds<Pixels> {
        Bounds::new(self.origin + point(self.cell.width * columns.start as f32, self.cell.height * line as f32), size(self.cell.width * columns.len() as f32, self.cell.height))
    }

    pub fn fill(&self, strips: Vec<Strip>, window: &mut Window) { for (line, columns, color) in strips { window.paint_quad(fill(self.cells(line, columns), color)); } }

    pub fn write(&self, piece: &Piece, window: &mut Window, cx: &mut App) {
        let signs = FontFallbacks::from_fonts(SIGNS.map(String::from).into());
        let mut runs = piece.styles.iter().map(|(len, style)| TextRun {
            len: *len, color: style.ink, background_color: None,
            font: Font { weight: if style.bold { FontWeight::BOLD } else { self.font.weight }, style: if style.italic { FontStyle::Italic } else { FontStyle::Normal }, fallbacks: (!style.wide).then(|| signs.clone()), ..self.font.clone() },
            underline: style.under.map(|(color, wavy)| UnderlineStyle { thickness: px(1.), color: Some(color), wavy }),
            strikethrough: style.strike.then_some(StrikethroughStyle { thickness: px(1.), color: Some(style.ink) }),
        }).collect::<Vec<_>>();
        // La biblioteca alarga el último subrayado hasta donde acabaría el texto sin repartir en casillas: un espacio detrás lo corta.
        let mut text = piece.text.clone();
        if let Some(last) = runs.last().filter(|run| run.underline.is_some() || run.strikethrough.is_some()) { text.push(' '); runs.push(TextRun { len: 1, underline: None, strikethrough: None, ..last.clone() }); }
        let line = window.text_system().shape_line(text.into(), self.size, &runs, Some(self.cell.width));
        let _ = line.paint(self.cells(piece.line, piece.column..piece.column).origin, self.cell.height, TextAlign::Left, None, window, cx);
    }

    /// Los marcos y el texto; los fondos van antes, con lo que haya entre medias.
    pub fn draw(&self, picture: Picture, window: &mut Window, cx: &mut App) {
        for (line, column, c, ink) in picture.boxes { boxes::paint(c, self.cells(line, column..column + 1), self.size, ink, window); }
        for piece in &picture.pieces { self.write(piece, window, cx); }
    }
}

/// Lo que se está componiendo en el teclado: una tilde a la espera de su vocal, por ejemplo.
pub fn composing(text: &str, line: usize, column: usize, look: Look) -> Piece {
    Piece { line, column, text: text.into(), styles: vec![(text.len(), Style { ink: look.text, bold: false, italic: false, strike: false, under: Some((look.text, false)), wide: false })] }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::super::tests::term;
    use super::*;

    fn pieces(text: &str) -> Vec<(usize, usize, String, usize)> { picture(&term(20, 4, text), None, look()).pieces.into_iter().map(|piece| (piece.line, piece.column, piece.text, piece.styles.len())).collect() }

    fn look() -> Look { Look::new(&crate::theme::Design::read(&Default::default()), true, false) }

    #[test]
    fn what_goes_together_is_drawn_together() {
        assert_eq!(pieces("hola mundo\r\n  \x1b[31mrojo\x1b[0m y no"), [(0, 0, "hola mundo".into(), 1), (1, 2, "rojo y no".into(), 2)]);
        // Una letra de dos casillas va aparte y un marco parte el tramo.
        assert_eq!(pieces("a漢b│c"), [(0, 0, "a".into(), 1), (0, 1, "漢".into(), 1), (0, 3, "b".into(), 1), (0, 5, "c".into(), 1)]);
        assert_eq!(pieces("e\u{301}s"), [(0, 0, "e\u{301}s".into(), 1)]);
        assert_eq!(pieces("\x1b[8mclave\x1b[0m"), []);
    }

    #[test]
    fn backgrounds_join_and_inverse_swaps() {
        let look = look();
        let picture = picture(&term(20, 4, "\x1b[41mab \x1b[42mc\x1b[0m\x1b[7md"), None, look);
        assert_eq!(picture.backs, [(0, 0..3, tone(1, look)), (0, 3..4, tone(2, look)), (0, 4..5, look.text)]);
    }

    #[test]
    fn the_table_has_its_usual_colours() {
        let look = look();
        assert_eq!([tone(16, look), tone(196, look), tone(255, look)], [0x000000, 0xff0000, 0xeeeeee].map(|color| Hsla::from(rgb(color))));
        assert_eq!((tone(NamedColor::Background as usize, look), tone(NamedColor::Foreground as usize, look)), (look.app, look.text));
        // Lo que un programa haya cambiado se le dice como lo dejó.
        let term = term(20, 4, "\x1b]4;1;rgb:12/34/56\x07");
        assert_eq!(told(1, term.colors(), look), Rgb { r: 0x12, g: 0x34, b: 0x56 });
    }
}
