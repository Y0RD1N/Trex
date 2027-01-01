//! Rótulos con la letra de píxeles: qué se puede escribir y cuánto cabe. De `src/office/lettering.ts`.
use std::collections::HashMap;

/// Dónde empieza cada letra en su tira y cuánto mide.
pub type Glyphs = HashMap<char, (i32, i32)>;

/// La letra sin su tilde, con la mayúscula o minúscula que tenía.
fn plain(letter: char) -> char {
    let bare = crate::shelf::fold(&letter.to_lowercase().to_string()).chars().next().unwrap_or(letter);
    if letter.is_uppercase() { bare.to_uppercase().next().unwrap_or(bare) } else { bare }
}

/// Cambia lo que la letra no tiene por lo más parecido («Ó» por «O»). Lo que no se puede escribir se omite.
pub fn writable(text: &str, glyphs: &Glyphs) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let out: String = words.chars().filter_map(|letter| {
        let plain = plain(letter);
        [Some(letter), Some(plain), plain.to_uppercase().next()].into_iter().flatten().find(|letter| glyphs.contains_key(letter))
    }).collect();
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn text_width(text: &str, glyphs: &Glyphs) -> i32 { (text.chars().map(|letter| glyphs.get(&letter).map_or(0, |(_, w)| *w) + 1).sum::<i32>() - 1).max(0) }

/// Recorta con puntos suspensivos hasta que quepa en `max` píxeles.
pub fn fit_text(text: &str, glyphs: &Glyphs, max: i32) -> String {
    let mut line = writable(text, glyphs);
    if text_width(&line, glyphs) <= max { return line; }
    while !line.is_empty() && text_width(&format!("{line}…"), glyphs) > max { line.pop(); line.truncate(line.trim_end().len()); }
    format!("{line}…")
}
