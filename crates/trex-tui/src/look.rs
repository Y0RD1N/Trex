//! Los colores.
//!
//! Se pinta sobre el fondo que tenga cada terminal, claro u oscuro, y el texto usa su color de
//! siempre: solo se añade el acento de Trex y los tres de los estados. Sin color no se pierde nada,
//! porque cada estado lleva además su palabra o su forma.
use ratatui::style::{Color, Modifier, Style};

/// El acento de Trex y el más parecido de los 256 colores que entiende casi cualquier terminal.
const ACCENT: Color = Color::Rgb(0xf0, 0x6a, 0x8d);
const ACCENT_256: Color = Color::Indexed(204);
/// En una de 16, el magenta: el amarillo y el rojo ya dicen otra cosa.
const ACCENT_16: Color = Color::Magenta;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    /// `None`: sin ningún color.
    accent: Option<Color>,
}

impl Look {
    pub const PLAIN: Self = Self { accent: None };
    pub const FULL: Self = Self { accent: Some(ACCENT) };

    /// Lo que admite esta terminal, según sus variables de entorno. `NO_COLOR` manda sobre todo.
    pub fn detect(env: impl Fn(&str) -> Option<String>) -> Self {
        let term = env("TERM");
        if env("NO_COLOR").is_some_and(|value| !value.is_empty()) || term.as_deref() == Some("dumb") { return Self::PLAIN; }
        let full = env("COLORTERM").is_some_and(|value| value == "truecolor" || value == "24bit");
        let accent = match term {
            _ if full => ACCENT,
            // Las consolas de Windows no ponen `TERM` y todas pintan cualquier color.
            None if cfg!(windows) => ACCENT,
            Some(term) if term.contains("256color") => ACCENT_256,
            _ => ACCENT_16,
        };
        Self { accent: Some(accent) }
    }

    pub fn accent(self) -> Style { self.or_bold(self.accent) }
    pub fn good(self) -> Style { self.accent.map_or(Style::new(), |_| Style::new().fg(Color::Green)) }
    pub fn warn(self) -> Style { self.or_bold(self.accent.map(|_| Color::Yellow)) }
    pub fn bad(self) -> Style { self.or_bold(self.accent.map(|_| Color::Red)) }
    pub fn strong(self) -> Style { Style::new().add_modifier(Modifier::BOLD) }
    /// Lo secundario: etiquetas, ayudas y lo que ya no está activo.
    pub fn faint(self) -> Style { Style::new().add_modifier(Modifier::DIM) }

    /// Blanco sobre negro de verdad, sea cual sea el tema: un QR necesita el contraste. Sin color se
    /// usa el de la terminal, que se supone oscura.
    pub fn code(self) -> Style {
        match self.accent {
            None => Style::new(),
            Some(ACCENT_16) => Style::new().fg(Color::White).bg(Color::Black),
            Some(_) => Style::new().fg(Color::Indexed(231)).bg(Color::Indexed(16)),
        }
    }

    pub fn has_color(self) -> bool { self.accent.is_some() }

    fn or_bold(self, color: Option<Color>) -> Style { color.map_or(self.strong(), |color| Style::new().fg(color)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect(set: &[(&str, &str)]) -> Look {
        Look::detect(|name| set.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string()))
    }

    #[test]
    fn each_terminal_gets_the_colors_it_can_show() {
        assert_eq!(detect(&[("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]), Look::FULL);
        assert_eq!(detect(&[("TERM", "xterm-256color")]).accent, Some(ACCENT_256));
        assert_eq!(detect(&[("TERM", "linux")]).accent, Some(ACCENT_16));
    }

    #[test]
    fn no_color_means_no_color_at_all() {
        let plain = detect(&[("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("NO_COLOR", "1")]);
        for style in [plain.accent(), plain.good(), plain.warn(), plain.bad(), plain.strong(), plain.faint(), plain.code()] {
            assert_eq!((style.fg, style.bg), (None, None));
        }
        assert!(detect(&[("TERM", "xterm"), ("NO_COLOR", "")]).has_color(), "vacía es como no ponerla");
        assert_eq!(detect(&[("TERM", "dumb")]), Look::PLAIN);
    }
}
