//! Una línea que se escribe a mano: la ruta de un proyecto o el puerto.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug)]
pub struct Field {
    text: String,
    /// El cursor, en bytes. Siempre al principio de una letra o al final.
    at: usize,
}

impl Field {
    pub fn new(text: &str) -> Self { Self { text: text.into(), at: text.len() } }

    pub fn text(&self) -> &str { &self.text }

    /// Lo que hay antes y después del cursor.
    pub fn parts(&self) -> (&str, &str) { self.text.split_at(self.at) }

    pub fn key(&mut self, key: KeyEvent, accepts: fn(char) -> bool) {
        let (before, after) = self.parts();
        let before = before.chars().next_back().map_or(0, char::len_utf8);
        let after = after.chars().next().map_or(0, char::len_utf8);
        // En Windows, AltGr llega como Ctrl y Alt a la vez: con él se escriben «\», «~» o «@».
        let order = key.modifiers.contains(KeyModifiers::CONTROL) != key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Left => self.at -= before,
            KeyCode::Right => self.at += after,
            KeyCode::Home => self.at = 0,
            KeyCode::End => self.at = self.text.len(),
            KeyCode::Backspace => {
                self.at -= before;
                self.text.replace_range(self.at..self.at + before, "");
            }
            KeyCode::Delete => self.text.replace_range(self.at..self.at + after, ""),
            // Borrar todo lo anterior, como en cualquier consola.
            KeyCode::Char('u') if order => {
                self.text.replace_range(..self.at, "");
                self.at = 0;
            }
            KeyCode::Char(letter) if !order && accepts(letter) => {
                self.text.insert(self.at, letter);
                self.at += letter.len_utf8();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_in(field: &mut Field, keys: &[KeyCode]) { for key in keys { field.key(KeyEvent::from(*key), |letter| !letter.is_control()); } }

    #[test]
    fn letters_go_where_the_cursor_is() {
        let mut field = Field::new("~/añ");
        type_in(&mut field, &[KeyCode::Char('o'), KeyCode::Home, KeyCode::Right, KeyCode::Right, KeyCode::Char('é')]);
        assert_eq!((field.text(), field.parts()), ("~/éaño", ("~/é", "año")));
        type_in(&mut field, &[KeyCode::Backspace, KeyCode::Delete, KeyCode::End, KeyCode::Left, KeyCode::Left, KeyCode::Delete]);
        assert_eq!(field.text(), "~/o");
        type_in(&mut field, &[KeyCode::Home, KeyCode::Backspace, KeyCode::Left, KeyCode::End, KeyCode::Delete, KeyCode::Right]);
        assert_eq!(field.parts(), ("~/o", ""), "en los extremos no pasa nada");
    }

    #[test]
    fn shortcuts_are_not_letters_but_altgr_is() {
        let mut field = Field::new("abc");
        let press = |field: &mut Field, letter, modifiers| field.key(KeyEvent::new(KeyCode::Char(letter), modifiers), |_| true);
        press(&mut field, 'x', KeyModifiers::ALT);
        press(&mut field, '\\', KeyModifiers::CONTROL | KeyModifiers::ALT);
        assert_eq!(field.text(), "abc\\");
        press(&mut field, 'u', KeyModifiers::CONTROL);
        assert_eq!(field.text(), "");
    }

    #[test]
    fn only_what_is_asked_for_gets_in() {
        let mut field = Field::new("73");
        for letter in "4a 0".chars() { field.key(KeyEvent::from(KeyCode::Char(letter)), |letter| letter.is_ascii_digit()); }
        assert_eq!(field.text(), "7340");
    }
}
