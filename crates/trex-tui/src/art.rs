//! Los dibujos hechos con medios bloques: el cráneo de Trex, los códigos en grande y el QR. Una celda
//! de terminal es el doble de alta que de ancha, así que cada una lleva dos casillas cuadradas.
use qrcode::{Color, EcLevel, QrCode};

/// El cráneo de `scripts/make_logo.py`, de perfil. `o` es el ojo, lo único que lleva el acento.
const SKULL: [&str; 18] = [
    ".......####..................",
    ".....#######.................",
    "..#####ooo#########..........",
    ".######ooo##############.....",
    "##...##ooo##......##########.",
    "##...###.###.....#######...##",
    "###.####.####...###..###..###",
    "##...###.####..##############",
    "##...########################",
    "#############################",
    "####........################.",
    ".##..........#.#.#.#.#.#.#.#.",
    ".###.........#.#######.#.#...",
    ".########.....#######.#.#.#..",
    ".###########################.",
    ".##########################..",
    "....####################.....",
    "....###############..........",
];

/// Dónde va el acento en una celda del cráneo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eye { No, Ink, Paper }

/// El cráneo en 9 filas de 29 celdas. Sin color no se pinta el ojo y queda la cuenca vacía.
pub fn skull() -> impl Iterator<Item = Vec<(char, Eye)>> {
    SKULL.chunks(2).map(|pair| {
        pair[0].chars().zip(pair[1].chars()).map(|(above, below)| {
            let (bone, eye) = (half(above == '#', below == '#'), half(above == 'o', below == 'o'));
            match (bone, eye) {
                (_, ' ') => (bone, Eye::No),
                (' ', _) => (eye, Eye::Ink),
                // Media celda de cada uno: el hueso con tinta y el ojo detrás.
                _ => (bone, Eye::Paper),
            }
        }).collect()
    })
}

fn half(above: bool, below: bool) -> char {
    match (above, below) { (true, true) => '█', (true, false) => '▀', (false, true) => '▄', (false, false) => ' ' }
}

/// Letras y números de 5 × 7 casillas, los de los paneles de matriz de puntos: se distinguen bien
/// hasta los que se parecen. Cada fila son cinco bits.
const GLYPHS: [(char, [u8; 7]); 36] = [
    ('0', [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
    ('1', [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
    ('2', [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111]),
    ('3', [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110]),
    ('4', [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
    ('5', [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
    ('6', [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
    ('7', [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
    ('8', [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
    ('9', [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100]),
    ('A', [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
    ('B', [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110]),
    ('C', [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110]),
    ('D', [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110]),
    ('E', [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111]),
    ('F', [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000]),
    ('G', [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110]),
    ('H', [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
    ('I', [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
    ('J', [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100]),
    ('K', [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001]),
    ('L', [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
    ('M', [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001]),
    ('N', [0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001]),
    ('O', [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
    ('P', [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000]),
    ('Q', [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101]),
    ('R', [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001]),
    ('S', [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110]),
    ('T', [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100]),
    ('U', [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
    ('V', [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100]),
    ('W', [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010]),
    ('X', [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001]),
    ('Y', [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100]),
    ('Z', [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111]),
];

/// Un código en cuatro filas, partido por la mitad para leerlo de dos golpes. `None` si lleva algo
/// que no se sabe dibujar: entonces basta con escribirlo.
pub fn big(code: &str) -> Option<[String; 4]> {
    let glyphs: Vec<&[u8; 7]> = code.chars().map(|letter| GLYPHS.iter().find(|(known, _)| *known == letter).map(|(_, rows)| rows)).collect::<Option<_>>()?;
    Some(std::array::from_fn(|line| {
        let mut out = String::new();
        for (index, rows) in glyphs.iter().enumerate() {
            if index > 0 { out.push_str(if index * 2 == glyphs.len() { "   " } else { " " }); }
            let below = rows.get(line * 2 + 1).copied().unwrap_or(0);
            out.extend((0..5).rev().map(|bit| half(rows[line * 2] >> bit & 1 == 1, below >> bit & 1 == 1)));
        }
        out
    }))
}

/// Un código QR, casilla a casilla.
#[derive(Debug)]
pub struct Qr { side: usize, dark: Vec<bool> }

impl Qr {
    /// El más pequeño en el que cabe el texto y, de ese tamaño, el que mejor aguanta que se lea mal
    /// algún trozo.
    pub fn new(text: &str) -> Option<Self> {
        let codes = [EcLevel::H, EcLevel::Q, EcLevel::M, EcLevel::L].into_iter().filter_map(|level| QrCode::with_error_correction_level(text, level).ok());
        // `min_by_key` se queda con el primero de los iguales, que es el más resistente.
        let code = codes.min_by_key(QrCode::width)?;
        Some(Self { side: code.width(), dark: code.into_colors().into_iter().map(|color| color == Color::Dark).collect() })
    }

    /// Columnas y filas de terminal que ocupa con ese margen claro alrededor.
    pub fn size(&self, margin: usize) -> (usize, usize) { (self.side + margin * 2, (self.side + margin * 2).div_ceil(2)) }

    /// Lo claro va con tinta y lo oscuro es el fondo: en una terminal oscura se lee hasta sin color.
    pub fn lines(&self, margin: usize) -> Vec<String> {
        let light = |x: usize, y: usize| {
            let inside = x.checked_sub(margin).zip(y.checked_sub(margin)).filter(|(x, y)| *x < self.side && *y < self.side);
            inside.is_none_or(|(x, y)| !self.dark[y * self.side + x])
        };
        let side = self.side + margin * 2;
        (0..side).step_by(2).map(|y| (0..side).map(|x| half(light(x, y), light(x, y + 1))).collect()).collect()
    }
}

/// Tres zarpazos que van apareciendo: la señal de Trex de que algo está en marcha. El segundo valor
/// dice si ya se están borrando.
pub fn claw(now: u64) -> (&'static str, bool) {
    match now / 250 % 4 { 0 => ("/  ", false), 1 => ("// ", false), 2 => ("///", false), _ => ("///", true) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skull_is_whole_and_has_one_eye() {
        let rows: Vec<_> = skull().collect();
        assert_eq!((rows.len(), rows.iter().all(|row| row.len() == 29)), (9, true));
        // Tres casillas de ancho y tres de alto: tres celdas enteras y tres medias.
        let eye = |kind| rows.iter().flatten().filter(|cell| cell.1 == kind).count();
        assert_eq!((eye(Eye::Ink), eye(Eye::Paper)), (4, 2));
    }

    #[test]
    fn every_letter_of_a_code_has_its_own_shape() {
        // El alfabeto de los códigos de vinculación (`remote.rs`), que ya evita los parecidos.
        let alphabet = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
        let shapes: std::collections::HashSet<_> = alphabet.chars().map(|letter| big(&letter.to_string()).unwrap()).collect();
        assert_eq!(shapes.len(), alphabet.len());
        assert_eq!(big("K7Q4MX").unwrap().map(|line| line.chars().count()), [37; 4]);
        assert_eq!(big("H").unwrap(), ["█   █", "█▄▄▄█", "█   █", "▀   ▀"]);
        assert_eq!(big("ñ"), None);
    }

    #[test]
    fn the_smallest_code_is_chosen_and_has_its_margin() {
        let qr = Qr::new("http://10.8.0.1:7340/#pair=K7Q4MX").unwrap();
        assert_eq!((qr.size(4), qr.size(2)), ((37, 19), (33, 17)));
        for margin in [0, 2, 4] {
            let lines = qr.lines(margin);
            assert_eq!((lines.iter().map(|line| line.chars().count()).max(), lines.len()), (Some(qr.size(margin).0), qr.size(margin).1));
        }
        // Margen claro arriba y, dentro, la esquina de la marca: un cuadro oscuro de siete casillas.
        let lines = qr.lines(4);
        assert_eq!(lines[0], "█".repeat(37));
        assert!(lines[2].starts_with("████ ▄▄▄▄▄ █"), "{}", lines[2]);
        assert!(Qr::new(&"x".repeat(5000)).is_none(), "lo que no cabe en un QR no rompe nada");
    }
}
