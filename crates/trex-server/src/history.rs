//! Lo último que escribió una terminal, para volver a ponerlo en una pantalla vacía.
//!
//! Son los bytes tal como salieron, con el tamaño que tenía entonces la pantalla. Los que ya no caben dejan lo que se
//! veía de ellos: así lo que queda empieza sobre la pantalla que tenía debajo, y no a mitad de un color o de un programa.
use std::collections::VecDeque;
use std::num::NonZeroU16;

/// Lo que se guarda de cada terminal: unas diez mil líneas.
const KEPT: usize = 1024 * 1024;
/// Lo más que se lee de una vez.
pub const CHUNK: usize = 64 * 1024;

/// Columnas y filas.
pub type Size = (u16, u16);

struct Piece { size: Size, bytes: Vec<u8> }

#[derive(Default)]
pub struct History {
    pieces: VecDeque<Piece>,
    kept: usize,
    /// Dónde empieza lo que queda, contando desde lo primero que escribió.
    start: u64,
    /// Lo que se veía justo antes.
    before: Option<(Size, vt100::Parser)>,
}

impl History {
    pub fn start(&self) -> u64 { self.start }
    pub fn end(&self) -> u64 { self.start + self.kept as u64 }

    pub fn add(&mut self, size: Size, bytes: &[u8]) {
        match self.pieces.back_mut() {
            Some(last) if last.size == size && last.bytes.len() < CHUNK => last.bytes.extend_from_slice(bytes),
            _ => self.pieces.push_back(Piece { size, bytes: bytes.to_vec() }),
        }
        self.kept += bytes.len();
        while self.kept > KEPT { self.forget(); }
    }

    /// Lo que hay desde ahí, todo del mismo tamaño; `None` si no hay más.
    pub fn read(&self, at: u64) -> Option<(Size, &[u8])> {
        let mut from = at.checked_sub(self.start)? as usize;
        for Piece { size, bytes } in &self.pieces {
            if let Some(left) = bytes.get(from..).filter(|left| !left.is_empty()) { return Some((*size, &left[..left.len().min(CHUNK)])); }
            from -= bytes.len();
        }
        None
    }

    /// Lo que hay que escribir antes que lo que queda, si ya se olvidó algo.
    pub fn before(&self) -> Option<(Size, Vec<u8>)> {
        let (size, parser) = self.before.as_ref()?;
        let screen = parser.screen();
        let mut bytes = if screen.alternate_screen() { b"\x1b[?1049h".to_vec() } else { Vec::new() };
        bytes.extend(screen.state_formatted().as_bytes());
        Some((*size, bytes))
    }

    fn forget(&mut self) {
        let Some(Piece { size, mut bytes }) = self.pieces.pop_front() else { return };
        let rest = bytes.split_off(cut(&bytes));
        self.start += bytes.len() as u64;
        self.kept -= bytes.len();
        let [cols, rows] = [size.0, size.1].map(|cells| NonZeroU16::new(cells).unwrap_or(NonZeroU16::MIN));
        let (last, before) = self.before.get_or_insert_with(|| (size, vt100::Parser::new(rows, cols, 0)));
        if *last != size { *last = size; before.set_size(rows, cols); }
        before.process(&bytes);
        if rest.is_empty() { return; }
        match self.pieces.front_mut() {
            Some(next) if next.size == size => { next.bytes.splice(0..0, rest); }
            _ => self.pieces.push_front(Piece { size, bytes: rest }),
        }
    }
}

/// El último sitio por donde se puede partir sin dejar una orden o un carácter a medias. Si no hay ninguno, entero.
fn cut(bytes: &[u8]) -> usize {
    let line = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    let order = bytes.windows(2).rposition(|pair| pair == b"\x1b[").unwrap_or(0);
    Some(line.max(order)).filter(|at| *at > 0).unwrap_or(bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La pantalla y lo que hay por encima de ella después de escribir lo guardado, como hace una ventana.
    fn replay(history: &History, scrollback: usize) -> vt100::Parser {
        let sized = |(cols, rows): Size| (NonZeroU16::new(rows).unwrap(), NonZeroU16::new(cols).unwrap());
        let mut screen = vt100::Parser::new(sized((80, 24)).0, sized((80, 24)).1, scrollback);
        let mut write = |size, bytes: &[u8]| { let (rows, cols) = sized(size); screen.set_size(rows, cols); screen.process(bytes); };
        if let Some((size, bytes)) = history.before() { write(size, &bytes); }
        let mut at = history.start();
        while let Some((size, bytes)) = history.read(at) { write(size, bytes); at += bytes.len() as u64; }
        assert_eq!(at, history.end());
        screen
    }

    #[test]
    fn what_fits_comes_back_byte_by_byte() {
        let mut history = History::default();
        for part in [&b"uno \xc3"[..], &b"\xb1\r\n"[..]] { history.add((80, 24), part); }
        history.add((40, 10), b"dos");
        assert_eq!((history.read(0), history.read(7)), (Some(((80, 24), &b"uno \xc3\xb1\r\n"[..])), Some(((80, 24), &b"\n"[..]))));
        assert_eq!((history.read(8), history.read(11), history.before()), (Some(((40, 10), &b"dos"[..])), None, None));
        assert_eq!(replay(&history, 0).screen().contents(), "uno ñ\ndos");
    }

    #[test]
    fn what_no_longer_fits_leaves_its_screen_behind() {
        let mut whole = vt100::Parser::new(NonZeroU16::new(24).unwrap(), NonZeroU16::new(80).unwrap(), 100);
        let mut history = History::default();
        // Los trozos parten las líneas, los colores y los caracteres por cualquier sitio.
        let text: Vec<u8> = (0..60_000).flat_map(|line| format!("\x1b[3{}mlínea {line} · ñandú\x1b[0m\r\n", line % 8).into_bytes()).collect();
        for part in text.chunks(1_021) { history.add((80, 24), part); whole.process(part); }
        assert!(history.start() > 0 && history.end() - history.start() <= KEPT as u64 && history.end() == text.len() as u64);
        let mut again = replay(&history, 100);
        assert_eq!(again.screen().contents_formatted(), whole.screen().contents_formatted());
        for screen in [&mut again, &mut whole] { screen.screen_mut().set_scrollback(100); }
        assert_eq!(again.screen().contents_formatted(), whole.screen().contents_formatted());
        assert!(!String::from_utf8_lossy(history.read(history.start()).unwrap().1).starts_with('\u{fffd}'));
    }

    #[test]
    fn a_program_that_fills_the_screen_is_still_there() {
        let mut history = History::default();
        history.add((80, 24), b"antes\r\n\x1b[?1049h\x1b[?2004h\x1b[Hcabecera");
        for turn in 0..40_000 { history.add((80, 24), format!("\x1b[5;1H\x1b[Kvuelta {turn} de muchas").as_bytes()); }
        assert!(history.start() > 0);
        let screen = replay(&history, 0);
        assert!(screen.screen().alternate_screen() && screen.screen().bracketed_paste());
        assert!(screen.screen().contents().starts_with("cabecera") && screen.screen().contents().contains("vuelta 39999 de muchas"));
    }

    #[test]
    fn a_cut_never_splits_an_order() {
        assert_eq!(cut(b"uno\r\ndos \x1b[3"), 9);
        assert_eq!(cut(b"\x1b[31muno\r\n"), 10);
        assert_eq!((cut(b"\x1b[31mtodo seguido"), cut(b"seguido")), (17, 7));
    }
}
