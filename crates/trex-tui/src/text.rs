//! Cómo se escriben las cosas en una terminal: lo que no cabe, lo que viene de fuera y las cantidades.
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Un texto que no es de Trex (el título de un chat, una línea del registro), listo para la
/// terminal: en una sola línea y sin nada que cambie sus colores, la mueva o se lea al revés.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            // Una orden de color o de cursor: «ESC [ … letra».
            '\u{1b}' if letters.peek() == Some(&'[') => {
                letters.next();
                while letters.next().is_some_and(|part| !('@'..='~').contains(&part)) {}
            }
            // Marcas invisibles: uniones de emojis, sentido de escritura, variantes.
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' => {}
            _ if letter.is_control() => out.push(' '),
            _ => out.push(letter),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn width(text: &str) -> usize { UnicodeWidthStr::width(text) }

/// Recorta por el final lo que no cabe y lo marca con «…».
pub fn fit(text: &str, room: usize) -> String {
    if width(text) <= room { return text.into(); }
    if room == 0 { return String::new(); }
    head(text, room - 1).to_string() + "…"
}

/// Recorta por el principio: de una ruta larga importa el final.
pub fn fit_end(text: &str, room: usize) -> String {
    if width(text) <= room { return text.into(); }
    if room == 0 { return String::new(); }
    let (mut from, mut used) = (text.len(), 0);
    for (at, letter) in text.char_indices().rev() {
        used += letter.width().unwrap_or(0);
        if used >= room { break; }
        from = at;
    }
    format!("…{}", &text[from..])
}

/// Lo que cabe del principio.
fn head(text: &str, room: usize) -> &str {
    let mut used = 0;
    for (at, letter) in text.char_indices() {
        used += letter.width().unwrap_or(0);
        if used > room { return &text[..at]; }
    }
    text
}

/// Parte en líneas por los espacios. Una palabra más ancha que el hueco (una dirección, una ruta)
/// se corta donde toque.
pub fn wrap(text: &str, room: usize) -> Vec<String> {
    if room == 0 { return Vec::new(); }
    let mut lines = vec![String::new()];
    for mut word in text.split_whitespace() {
        loop {
            let line = lines.last_mut().expect("siempre hay una línea");
            let free = room - width(line).min(room);
            let gap = usize::from(!line.is_empty());
            if width(word) + gap <= free {
                if gap == 1 { line.push(' '); }
                line.push_str(word);
                break;
            }
            if line.is_empty() {
                // Al menos una letra, aunque sea más ancha que el hueco: si no, no se acabaría nunca.
                let first = word.chars().next().map_or(0, char::len_utf8);
                let cut = head(word, room).len().max(first);
                line.push_str(&word[..cut]);
                word = &word[cut..];
                if word.is_empty() { break; }
            }
            lines.push(String::new());
        }
    }
    lines
}

/// `1 chat`, `3 chats`.
pub fn count(total: usize, one: &str, many: &str) -> String { format!("{total} {}", if total == 1 { one } else { many }) }

/// Memoria: `48 MB`, `1,9 GB`.
pub fn bytes(total: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let megas = total as f64 / MB;
    if megas < 1000.0 { format!("{megas:.0} MB") } else { format!("{:.1} GB", megas / 1024.0).replace('.', ",") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_text_cannot_move_or_disguise_anything() {
        assert_eq!(clean("  uno\r\n\tdos  "), "uno dos");
        assert_eq!(clean("\u{1b}[31mrojo\u{1b}[0m \u{1b}]0;título\u{7}"), "rojo ]0;título");
        assert_eq!(clean("pago_\u{202e}fdp.exe"), "pago_fdp.exe");
        assert_eq!(clean("cafe\u{301}"), "cafe\u{301}", "un acento suelto sí es texto");
    }

    #[test]
    fn what_does_not_fit_is_cut_where_it_matters_least() {
        assert_eq!(fit("Arregla el visor", 9), "Arregla …");
        assert_eq!(fit("justo", 5), "justo");
        assert_eq!(fit("日本語", 5), "日本…", "una letra puede ocupar dos columnas");
        assert_eq!(fit_end("/home/pi/proyectos/mangi", 16), "…proyectos/mangi");
        assert_eq!(fit_end("日本語", 4), "…語");
        for room in 0..3 { assert!(width(&fit("largo", room)) <= room && width(&fit_end("largo", room)) <= room); }
    }

    #[test]
    fn paragraphs_break_at_spaces_and_long_words_anywhere() {
        assert_eq!(wrap("uno dos tres", 7), ["uno dos", "tres"]);
        assert_eq!(wrap("ver http://10.8.0.1/", 8), ["ver", "http://1", "0.8.0.1/"]);
        assert_eq!(wrap("語語", 1), ["語", "語"], "aunque no quepa, avanza");
        assert_eq!(wrap("", 5), [""]);
        assert!(wrap("algo", 0).is_empty());
    }

    #[test]
    fn amounts_read_like_a_person_would_say_them() {
        assert_eq!((count(1, "chat", "chats"), count(0, "chat", "chats")), ("1 chat".into(), "0 chats".into()));
        assert_eq!(bytes(48 << 20), "48 MB");
        assert_eq!(bytes(1946 << 20), "1,9 GB");
        assert_eq!(bytes(8 << 30), "8,0 GB");
    }
}
