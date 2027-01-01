//! Las líneas y los bloques con los que los programas dibujan marcos y barras. Se pintan a la medida de la casilla: con la letra
//! quedaría un hueco entre una fila y la siguiente. xterm hace lo mismo (`customGlyphs`), también con las puntas de Powerline.
use gpui_kit::*;

/// Los cuatro brazos de cada línea desde U+2500, dos bits cada uno: izquierda, derecha, arriba y abajo. 1 es fina, 2 gruesa y 3 doble.
const ARMS: [u8; 128] = [
    0x05, 0x0a, 0x50, 0xa0, 0x05, 0x0a, 0x50, 0xa0, 0x05, 0x0a, 0x50, 0xa0, 0x44, 0x48, 0x84, 0x88,
    0x41, 0x42, 0x81, 0x82, 0x14, 0x18, 0x24, 0x28, 0x11, 0x12, 0x21, 0x22, 0x54, 0x58, 0x64, 0x94,
    0xa4, 0x68, 0x98, 0xa8, 0x51, 0x52, 0x61, 0x91, 0xa1, 0x62, 0x92, 0xa2, 0x45, 0x46, 0x49, 0x4a,
    0x85, 0x86, 0x89, 0x8a, 0x15, 0x16, 0x19, 0x1a, 0x25, 0x26, 0x29, 0x2a, 0x55, 0x56, 0x59, 0x5a,
    0x65, 0x95, 0xa5, 0x66, 0x69, 0x96, 0x99, 0x6a, 0x9a, 0xa6, 0xa9, 0xaa, 0x05, 0x0a, 0x50, 0xa0,
    0x0f, 0xf0, 0x4c, 0xc4, 0xcc, 0x43, 0xc1, 0xc3, 0x1c, 0x34, 0x3c, 0x13, 0x31, 0x33, 0x5c, 0xf4,
    0xfc, 0x53, 0xf1, 0xf3, 0x4f, 0xc5, 0xcf, 0x1f, 0x35, 0x3f, 0x5f, 0xf5, 0xff, 0x44, 0x41, 0x11,
    0x14, 0x00, 0x00, 0x00, 0x01, 0x10, 0x04, 0x40, 0x02, 0x20, 0x08, 0x80, 0x09, 0x90, 0x06, 0x60,
];

/// Se dibuja aquí y no con la letra.
pub fn drawn(c: char) -> bool { matches!(c, '\u{2500}'..='\u{259f}' | '\u{e0b0}'..='\u{e0b7}') }

/// Un trozo relleno (izquierda, arriba, ancho y alto, en píxeles del equipo) y cuánto tapa, o una curva o una diagonal.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part { Fill([f32; 4], f32), Curve { from: [f32; 2], to: [f32; 2], by: Option<[f32; 2]> } }

/// Las piezas de un carácter en una casilla de ese tamaño. `line` es el grosor de una línea fina. Todo en píxeles enteros del equipo.
fn parts(c: char, wide: f32, high: f32, line: f32) -> Vec<Part> {
    let code = c as u32;
    if code >= 0x2580 { return blocks(code, wide, high); }
    let (middle, center) = (((wide - line) / 2.).floor(), ((high - line) / 2.).floor());
    match code {
        0x256d..=0x2570 => {
            let (x, y) = (middle + line / 2., center + line / 2.);
            let side = [if matches!(code, 0x256d | 0x2570) { wide } else { 0. }, y];
            let end = [x, if code < 0x256f { high } else { 0. }];
            return vec![Part::Curve { from: side, to: end, by: Some([x, y]) }];
        }
        0x2571..=0x2573 => {
            let (rise, fall) = (Part::Curve { from: [0., high], to: [wide, 0.], by: None }, Part::Curve { from: [0., 0.], to: [wide, high], by: None });
            return match code { 0x2571 => vec![rise], 0x2572 => vec![fall], _ => vec![rise, fall] };
        }
        _ => {}
    }
    let arms = ARMS[(code - 0x2500) as usize];
    let arm = |at: u8| arms >> (2 * at) & 3;
    let dashes = match code { 0x2504..=0x2507 => 3, 0x2508..=0x250b => 4, 0x254c..=0x254f => 2, _ => 1 };
    let mut parts = Vec::new();
    for at in 0..4 {
        let weight = arm(at);
        if weight == 0 { continue; }
        // A lo largo del brazo se va del borde al centro; a lo ancho, a los lados de su eje.
        let level = at < 2;
        let (long, axis, half) = if level { (wide, center, middle) } else { (high, middle, center) };
        let near = at % 2 == 0;
        let (before, behind) = if level { (arm(2), arm(3)) } else { (arm(0), arm(1)) };
        let across = before.max(behind);
        let mut add = |shift: f32, thick: f32, reach: f32| {
            // `reach` es cuánto pasa del centro (o cuánto le falta, si es negativo).
            let (start, end) = if near { (0., half + line + reach) } else { (half - reach, long) };
            let fill = |from: f32, to: f32| Part::Fill(if level { [from, axis + shift, to - from, thick] } else { [axis + shift, from, thick, to - from] }, 1.);
            if dashes == 1 { parts.push(fill(start, end)); return; }
            let step = long / dashes as f32;
            for dash in 0..dashes { let (from, to) = ((dash as f32 * step + step / 4.).round(), ((dash + 1) as f32 * step - step / 4.).round()); if (from < long / 2.) == near { parts.push(fill(from, to)); } }
        };
        match weight {
            // Una línea doble que cruza a otra se para en la que tiene de su lado; si no hay, llega hasta la de enfrente y cierra la esquina.
            3 => for (shift, own, other) in [(-line, before, behind), (line, behind, before)] {
                add(shift, line, match (own, other) { (3, _) => -line, (_, 3) => line, _ => 0. });
            },
            _ => {
                let thick = if weight == 2 { line * 2. } else { line };
                let shift = -((thick - line) / 2.).floor();
                let through = arm(at ^ 1) != 0;
                // Contra una gruesa se llega a su borde de fuera, para que la esquina quede llena.
                let spare = (line / 2.).floor();
                add(shift, thick, match across { 3 if through => 0., 3 if before == 3 && behind == 3 => -line, 3 => line, 2 if near => line - spare, 2 => spare, _ => 0. });
            }
        }
    }
    parts
}

fn blocks(code: u32, wide: f32, high: f32) -> Vec<Part> {
    let (half, middle) = ((wide / 2.).round(), (high / 2.).round());
    let eighth = |of: f32, count: u32| (of * count as f32 / 8.).round().max(1.);
    let one = |left: f32, top: f32, wide: f32, high: f32| vec![Part::Fill([left, top, wide, high], 1.)];
    match code {
        0x2580 => one(0., 0., wide, middle),
        0x2581..=0x2588 => { let tall = eighth(high, code - 0x2580); one(0., high - tall, wide, tall) }
        0x2589..=0x258f => one(0., 0., eighth(wide, 0x2590 - code), high),
        0x2590 => one(half, 0., wide - half, high),
        0x2591..=0x2593 => vec![Part::Fill([0., 0., wide, high], (code - 0x2590) as f32 * 0.25)],
        0x2594 => one(0., 0., wide, eighth(high, 1)),
        0x2595 => { let thin = eighth(wide, 1); one(wide - thin, 0., thin, high) }
        _ => {
            // Cuatro cuartos: arriba a la izquierda, arriba a la derecha, abajo a la izquierda y abajo a la derecha.
            let quarters = [0b0010u8, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111][(code - 0x2596) as usize];
            let places = [(0b1000, 0., 0., half, middle), (0b0100, half, 0., wide - half, middle), (0b0010, 0., middle, half, high - middle), (0b0001, half, middle, wide - half, high - middle)];
            places.into_iter().filter(|(bit, ..)| quarters & bit != 0).map(|(_, left, top, wide, high)| Part::Fill([left, top, wide, high], 1.)).collect()
        }
    }
}

/// Pinta el carácter en su casilla.
pub fn paint(c: char, cell: Bounds<Pixels>, size_of_letter: Pixels, ink: Hsla, window: &mut Window) {
    let scale = window.scale_factor();
    let device = |length: Pixels| (f32::from(length) * scale).round();
    let line = (f32::from(size_of_letter) * scale / 14.).round().max(1.);
    let place = |[x, y]: [f32; 2]| cell.origin + point(px(x / scale), px(y / scale));
    if c >= '\u{e0b0}' { return tip(c as u32 - 0xe0b0, device(cell.size.width), device(cell.size.height), line, place, scale, ink, window); }
    for part in parts(c, device(cell.size.width), device(cell.size.height), line) {
        match part {
            Part::Fill([left, top, wide, high], cover) => window.paint_quad(fill(Bounds::new(place([left, top]), size(px(wide / scale), px(high / scale))), ink.opacity(cover))),
            Part::Curve { from, to, by } => {
                let mut path = PathBuilder::stroke(px(line / scale));
                path.move_to(place(from));
                match by {
                    // Recta hasta donde empieza la esquina y luego la curva: las de al lado siguen rectas.
                    Some([x, y]) => {
                        let round = (device(cell.size.width) / 2.).min(device(cell.size.height) / 2.);
                        let [enter, leave] = [[x + (from[0] - x).signum() * round, y], [x, y + (to[1] - y).signum() * round]];
                        path.line_to(place(enter));
                        path.curve_to(place(leave), place([x, y]));
                        path.line_to(place(to));
                    }
                    None => path.line_to(place(to)),
                }
                if let Ok(path) = path.build() { window.paint_path(path, ink); }
            }
        }
    }
}

/// Las puntas de Powerline: en pico o redondas, hacia la derecha o hacia la izquierda, y llenas o solo el borde.
#[allow(clippy::too_many_arguments)]
fn tip(which: u32, wide: f32, high: f32, line: f32, place: impl Fn([f32; 2]) -> Point<Pixels>, scale: f32, ink: Hsla, window: &mut Window) {
    let (solid, left, round) = (which % 2 == 0, which & 2 != 0, which >= 4);
    let at = |x: f32, y: f32| place([if left { wide - x } else { x }, y]);
    let mut path = if solid { PathBuilder::fill() } else { PathBuilder::stroke(px(line / scale)) };
    path.move_to(at(0., 0.));
    if round { path.curve_to(at(wide, high / 2.), at(wide, 0.)); path.curve_to(at(0., high), at(wide, high)); } else { path.line_to(at(wide, high / 2.)); path.line_to(at(0., high)); }
    if solid { path.close(); }
    if let Ok(path) = path.build() { window.paint_path(path, ink); }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    /// Lo que queda pintado en una casilla de 9 por 11 con líneas de un píxel.
    fn picture(c: char) -> Vec<String> {
        let mut dots = vec![vec!['.'; 9]; 11];
        for part in parts(c, 9., 11., 1.) {
            let Part::Fill([left, top, wide, high], _) = part else { panic!("no es recta") };
            for row in dots.iter_mut().skip(top as usize).take(high as usize) { for dot in row.iter_mut().skip(left as usize).take(wide as usize) { *dot = '#'; } }
        }
        dots.into_iter().map(|row| row.into_iter().collect()).collect()
    }

    #[test]
    fn frames_have_no_gaps_between_cells() {
        for (c, row, column) in [('─', "#########", ""), ('│', "", "###########"), ('┼', "#########", "###########"), ('┌', "....#####", ".....######"), ('┘', "#####....", "######.....")] {
            let picture = picture(c);
            if !row.is_empty() { assert_eq!(picture[5], row, "{c}"); }
            if !column.is_empty() { assert_eq!(picture.iter().map(|row| row.as_bytes()[4] as char).collect::<String>(), column, "{c}"); }
        }
    }

    #[test]
    fn double_lines_close_their_corners() {
        assert_eq!(picture('╔')[4..8], ["...######", "...#.....", "...#.####", "...#.#..."]);
        assert_eq!(picture('╬')[3..8], ["...#.#...", "####.####", ".........", "####.####", "...#.#..."]);
        assert_eq!((picture('═')[4].as_str(), picture('═')[5].as_str(), picture('║')[0].as_str()), ("#########", ".........", "...#.#..."));
        assert_eq!(picture('╟')[5], "...#.####");
    }

    #[test]
    fn thick_corners_are_full_and_do_not_stick_out() {
        assert_eq!(picture('┏')[4..8], [".........", "....#####", "....#####", "....##..."]);
        assert_eq!(picture('┛')[4..8], ["....##...", "######...", "######...", "........."]);
    }

    #[test]
    fn blocks_fill_their_share() {
        let full = |c: char| picture(c).concat().matches('#').count();
        assert_eq!((full('█'), full('▀') + full('▄'), full('▌') + full('▐'), full('▙') + full('▝')), (99, 99 + 9 * usize::from(picture('▀')[5] == picture('▄')[5]), 99, 99));
        assert_eq!(parts('▒', 9., 11., 1.), [Part::Fill([0., 0., 9., 11.], 0.5)]);
    }
}
