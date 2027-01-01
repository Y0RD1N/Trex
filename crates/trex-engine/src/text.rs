//! Texto como lo cuenta JavaScript.
//!
//! La ventana mide y corta en unidades UTF-16. El motor hace lo mismo para que un mensaje recortado
//! aquí sea idéntico al que recortaba ella; un corte que partiría un emoji lo deja fuera entero.

use regex::Regex;

/// Lo que en JavaScript es `value.length`.
pub fn len16(value: &str) -> usize {
    if value.is_ascii() { value.len() } else { value.encode_utf16().count() }
}

/// Posición en bytes de la unidad UTF-16 `index` (el final, si no llega).
pub fn byte_at(value: &str, index: usize) -> usize {
    if value.is_ascii() { return index.min(value.len()); }
    let mut units = 0;
    for (position, letter) in value.char_indices() {
        units += letter.len_utf16();
        if units > index { return position; }
    }
    value.len()
}

/// Las primeras `count` unidades: `value.slice(0, count)`.
pub fn head(value: &str, count: usize) -> &str { &value[..byte_at(value, count)] }

/// Corta a `limit` y lo señala con puntos suspensivos.
pub fn clip(value: &str, limit: usize) -> String {
    if len16(value) > limit { format!("{}…", head(value, limit)) } else { value.to_string() }
}

/// Límite habitual para lo que devuelve una herramienta.
pub const OUTPUT_LIMIT: usize = 20_000;

/// Un espacio para JavaScript (`\s`, `trim`): los de Rust más la marca de orden (U+FEFF) y sin U+0085.
pub fn is_space(letter: char) -> bool { letter == '\u{feff}' || (letter != '\u{85}' && letter.is_whitespace()) }

/// Los mismos espacios para una expresión regular.
pub const SPACE: &str = r"[\s\x{feff}--\x{85}]";

/// Una expresión fija escrita como en JavaScript, donde `\s` y el punto no abarcan lo mismo que aquí. Las letras y las
/// cifras hay que ponerlas a mano (`[0-9]`, `(?-u:\b)`).
pub fn script_regex(pattern: &str) -> Regex {
    let (mut text, mut letters, mut class) = (String::new(), pattern.chars(), false);
    while let Some(letter) = letters.next() {
        match letter {
            '\\' => match letters.next() {
                Some('s') => text.push_str(SPACE),
                next => text.extend([letter].into_iter().chain(next)),
            },
            '.' if !class => text.push_str(r"[^\n\r\x{2028}\x{2029}]"),
            _ => {
                class = letter == '[' || class && letter != ']';
                text.push(letter);
            }
        }
    }
    Regex::new(&text).expect("expresión fija")
}

/// `value.trim()`.
pub fn trim(value: &str) -> &str { value.trim_matches(is_space) }

/// Líneas sin contar el salto final.
pub fn split_lines(value: &str) -> Vec<&str> { value.strip_suffix('\n').unwrap_or(value).split('\n').collect() }

/// La primera línea, sin espacios alrededor y como mucho con `max` unidades.
pub fn first_line(value: &str, max: usize) -> String { shorten(trim(value.split('\n').next().unwrap_or("")), max) }

/// Como mucho `max` unidades contando los puntos suspensivos.
pub fn shorten(value: &str, max: usize) -> String {
    if len16(value) > max { format!("{}…", head(value, max.saturating_sub(1))) } else { value.to_string() }
}

/// Todo en una línea, con un solo espacio entre palabras.
pub fn one_line(value: &str) -> String { value.split(is_space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ") }

/// Milisegundos desde epoch de una fecha ISO 8601 («2026-12-30T16:47:00.123Z», «…+01:00»), que es como escriben las
/// fechas los asistentes. Es lo que hace falta de `Date.parse`; sin zona horaria cuenta como UTC.
pub fn parse_date(value: &str) -> Option<u64> {
    let number = |from: usize, to: usize| value.get(from..to).filter(|digits| digits.bytes().all(|b| b.is_ascii_digit())).and_then(|digits| digits.parse::<i64>().ok());
    let mark = |at: usize, allowed: &str| value.get(at..at + 1).is_some_and(|found| allowed.contains(found));
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    if !mark(4, "-") || !mark(7, "-") || !(1..=12).contains(&month) || !(1..=31).contains(&day) { return None; }
    let mut milliseconds = 0;
    if value.len() > 10 {
        let (hour, minute) = (number(11, 13)?, number(14, 16)?);
        if !mark(10, "T ") || !mark(13, ":") || hour > 23 || minute > 59 { return None; }
        milliseconds = (hour * 60 + minute) * 60_000;
        let mut end = 16;
        if mark(16, ":") {
            (milliseconds, end) = (milliseconds + number(17, 19).filter(|second| *second < 60)? * 1000, 19);
            if mark(19, ".") {
                let fraction = value[20..].bytes().take_while(u8::is_ascii_digit).count();
                milliseconds += format!("{:0<3}", &value[20..20 + fraction])[..3].parse::<i64>().ok()?;
                end = 20 + fraction;
            }
        }
        match value.get(end..)? {
            "" | "Z" => {}
            zone => {
                let sign = if zone.starts_with('+') { 1 } else if zone.starts_with('-') { -1 } else { return None };
                let digits = zone[1..].replace(':', "");
                if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
                milliseconds -= sign * (digits[..2].parse::<i64>().ok()? * 60 + digits[2..].parse::<i64>().ok()?) * 60_000;
            }
        }
    }
    // Días desde epoch, contando los años desde marzo para que el de más de los bisiestos quede al final.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + (153 * month + 2) / 5 + day - 1 - 719_468;
    u64::try_from(days * 86_400_000 + milliseconds).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_and_cuts_count_utf16_units() {
        assert_eq!((len16("año"), len16("😀a")), (3, 3));
        assert_eq!((head("😀a", 2), head("😀a", 1), head("año", 2)), ("😀", "", "añ"));
        assert_eq!(clip("abcdef", 3), "abc…");
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(shorten("abcdef", 4), "abc…");
    }

    #[test]
    fn spaces_are_the_ones_of_javascript() {
        assert_eq!(trim("\u{feff}\u{a0} a b\u{2028}\n"), "a b");
        assert_eq!(trim("\u{85}a"), "\u{85}a");
        assert_eq!(one_line(" a\u{feff}\tb\u{85}c \n"), "a b\u{85}c");
        assert_eq!(first_line("\u{feff} uno \ndos", 10), "uno");
        let space = Regex::new(&format!("^{SPACE}$")).unwrap();
        assert!((0..0x3100).chain(0xfe00..0x10000).filter_map(char::from_u32).all(|letter| space.is_match(&letter.to_string()) == is_space(letter)));
    }

    #[test]
    fn fixed_expressions_read_spaces_and_dots_as_javascript() {
        let found = |pattern: &str, value: &str| script_regex(pattern).find(value).map(|found| found.as_str().to_string());
        assert_eq!(found(r"a.*", "xa\u{feff}b\rc").as_deref(), Some("a\u{feff}b"));
        assert_eq!(found(r"\s+[^\s.]+[.]$", "a\u{feff} b\u{85}.").as_deref(), Some("\u{feff} b\u{85}."));
        assert_eq!(found(r"\.\[.\]", "a[b].[c]").as_deref(), Some(".[c]"));
    }

    #[test]
    fn dates_are_read_as_the_assistants_write_them() {
        // Los valores son los de `Date.parse`.
        for (date, expected) in [("1970-01-01T00:00:00.000Z", 0), ("2026-12-30T16:47:00.123Z", 1_798_649_220_123), ("2026-12-30T16:47:00Z", 1_798_649_220_000),
            ("2026-12-30T17:47:00.123456+01:00", 1_798_649_220_123), ("2024-02-29T23:59:59.9-0530", 1_709_270_999_900), ("2024-03-01", 1_709_251_200_000)] {
            assert_eq!(parse_date(date), Some(expected), "{date}");
        }
        for wrong in ["", "ayer", "2026-13-01", "2026-12-30T", "2026-12-30T16:47:00.123Zz", "2026-12-30T16:47:00 +01:00", "2026-12-30T16:47:0é", "1960-01-01"] {
            assert_eq!(parse_date(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn only_the_last_newline_is_dropped() {
        assert_eq!(split_lines("a\nb\n"), ["a", "b"]);
        assert_eq!(split_lines("a\n\n"), ["a", ""]);
        assert_eq!(split_lines(""), [""]);
    }
}
