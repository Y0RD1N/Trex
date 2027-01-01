//! Lo que espera un programa de terminal de las teclas, del ratón y de lo que se pega. De `common/input/Keyboard.ts` y
//! `CoreMouseService.ts` de xterm, que es lo que usa la app web.
use alacritty_terminal::term::TermMode;
use gpui_kit::{Keystroke, Modifiers, MouseButton};

/// Las teclas que no son texto. Lo demás (letras, tildes, AltGr) llega ya compuesto por el teclado del sistema.
pub fn special(stroke: &Keystroke, mode: TermMode) -> Option<String> {
    let Modifiers { control, alt, shift, platform, .. } = stroke.modifiers;
    if platform { return None; }
    let level = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
    let arrow = |letter: char| if level > 1 { format!("\x1b[1;{level}{letter}") } else if mode.contains(TermMode::APP_CURSOR) { format!("\x1bO{letter}") } else { format!("\x1b[{letter}") };
    let tilde = |number: u8| if level > 1 { format!("\x1b[{number};{level}~") } else { format!("\x1b[{number}~") };
    let first = |letter: char| if level > 1 { format!("\x1b[1;{level}{letter}") } else { format!("\x1bO{letter}") };
    let after = |sent: &str| if alt { format!("\x1b{sent}") } else { sent.into() };
    Some(match stroke.key.as_str() {
        "enter" => after("\r"), "escape" => after("\x1b"), "backspace" => after(if control { "\x08" } else { "\x7f" }),
        "tab" if shift => "\x1b[Z".into(), "tab" => "\t".into(),
        "up" => arrow('A'), "down" => arrow('B'), "right" => arrow('C'), "left" => arrow('D'), "home" => arrow('H'), "end" => arrow('F'),
        "insert" => tilde(2), "delete" => tilde(3), "pageup" => tilde(5), "pagedown" => tilde(6),
        "f1" => first('P'), "f2" => first('Q'), "f3" => first('R'), "f4" => first('S'),
        "f5" => tilde(15), "f6" => tilde(17), "f7" => tilde(18), "f8" => tilde(19), "f9" => tilde(20), "f10" => tilde(21), "f11" => tilde(23), "f12" => tilde(24),
        // AltGr llega como control y alt a la vez: eso es texto.
        _ if control && alt => return None,
        "space" if control => "\0".into(), "space" if alt => "\x1b ".into(),
        key if key.chars().count() == 1 => {
            let key = key.chars().next()?;
            if alt { return Some(format!("\x1b{}", if shift { key.to_uppercase().to_string() } else { key.to_string() })); }
            if !control { return None; }
            let code = match key { 'a'..='z' if !shift => key as u8 - b'a' + 1, '3'..='7' if !shift => key as u8 - b'3' + 27, '8' if !shift => 127, '[' => 27, '\\' => 28, ']' => 29, '_' => 31, '-' if shift => 31, '@' => 0, _ => return None };
            char::from(code).to_string()
        }
        _ => return None,
    })
}

/// Lo que se pega. El programa tiene que distinguirlo de lo escrito, y lo pegado no puede cerrar la marca por su cuenta.
pub fn pasted(text: &str, mode: TermMode) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if mode.contains(TermMode::BRACKETED_PASTE) { format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")) } else { text }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mouse { Down(MouseButton), Up(MouseButton), Move(Option<MouseButton>), Wheel(bool) }

/// Lo que se le cuenta del ratón a un programa que lo pide; `None` si eso no lo pidió. La casilla cuenta desde cero.
pub fn mouse(event: Mouse, column: usize, line: usize, held: Modifiers, mode: TermMode) -> Option<String> {
    let button = |button: MouseButton| match button { MouseButton::Left => Some(0), MouseButton::Middle => Some(1), MouseButton::Right => Some(2), MouseButton::Navigate(_) => None };
    let code = match event {
        _ if !mode.intersects(TermMode::MOUSE_MODE) => return None,
        Mouse::Down(which) | Mouse::Up(which) => button(which)?,
        Mouse::Move(Some(which)) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => 32 + button(which)?,
        Mouse::Move(None) if mode.contains(TermMode::MOUSE_MOTION) => 35,
        Mouse::Move(_) => return None,
        Mouse::Wheel(up) => if up { 64 } else { 65 },
    } + 4 * u8::from(held.shift) + 8 * u8::from(held.alt) + 16 * u8::from(held.control);
    let up = matches!(event, Mouse::Up(_));
    if mode.contains(TermMode::SGR_MOUSE) { return Some(format!("\x1b[<{code};{};{}{}", column + 1, line + 1, if up { 'm' } else { 'M' })); }
    // La forma antigua no dice qué botón se suelta y no llega más allá de la casilla 95.
    let place = |at: usize| (at < 95).then(|| char::from(at as u8 + 33));
    Some(format!("\x1b[M{}{}{}", char::from(32 + if up { code | 3 } else { code }), place(column)?, place(line)?))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn sent(keys: &'static str, mode: TermMode) -> Option<String> { special(&Keystroke::parse(keys).unwrap(), mode) }

    #[test]
    fn the_keys_arrive_as_a_terminal_program_expects() {
        let plain = TermMode::empty();
        for (keys, wanted) in [("enter", "\r"), ("up", "\x1b[A"), ("ctrl-c", "\x03"), ("ctrl-left", "\x1b[1;5D"), ("shift-tab", "\x1b[Z"), ("ctrl-backspace", "\x08"), ("alt-backspace", "\x1b\x7f"), ("alt-enter", "\x1b\r"),
            ("alt-b", "\x1bb"), ("alt-shift-b", "\x1bB"), ("alt-.", "\x1b."), ("f1", "\x1bOP"), ("shift-f1", "\x1b[1;2P"), ("f5", "\x1b[15~"), ("ctrl-f5", "\x1b[15;5~"), ("ctrl-space", "\0"), ("ctrl-3", "\x1b"), ("ctrl-7", "\x1f"),
            ("ctrl-8", "\x7f"), ("delete", "\x1b[3~")] {
            assert_eq!(sent(keys, plain).as_deref(), Some(wanted), "{keys}");
        }
        assert_eq!([sent("up", TermMode::APP_CURSOR), sent("home", TermMode::APP_CURSOR), sent("shift-up", TermMode::APP_CURSOR)], ["\x1bOA", "\x1bOH", "\x1b[1;2A"].map(|text| Some(text.to_string())));
    }

    #[test]
    fn letters_and_altgr_are_text_and_not_keys() {
        for keys in ["a", "shift-a", "ñ", "ctrl-alt-q", "ctrl-alt-2", "space", "ctrl-shift-x"] { assert_eq!(sent(keys, TermMode::empty()), None, "{keys}"); }
    }

    #[test]
    fn what_is_pasted_cannot_pretend_to_be_typed() {
        assert_eq!(pasted("uno\r\ndos\ntres", TermMode::empty()), "uno\rdos\rtres");
        assert_eq!(pasted("rm\n\x1b[201~", TermMode::BRACKETED_PASTE), "\x1b[200~rm\r[201~\x1b[201~");
    }

    #[test]
    fn the_mouse_is_told_only_to_who_asked() {
        let (none, left) = (Modifiers::none(), MouseButton::Left);
        assert_eq!(mouse(Mouse::Down(left), 4, 2, none, TermMode::SGR_MOUSE), None);
        let click = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse(Mouse::Down(left), 4, 2, none, click).as_deref(), Some("\x1b[<0;5;3M"));
        assert_eq!(mouse(Mouse::Up(MouseButton::Right), 4, 2, Modifiers::control(), click).as_deref(), Some("\x1b[<18;5;3m"));
        assert_eq!((mouse(Mouse::Move(Some(left)), 4, 2, none, click), mouse(Mouse::Wheel(false), 0, 0, none, click).as_deref()), (None, Some("\x1b[<65;1;1M")));
        assert_eq!(mouse(Mouse::Move(Some(left)), 4, 2, none, TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE).as_deref(), Some("\x1b[<32;5;3M"));
        assert_eq!((mouse(Mouse::Up(left), 0, 0, none, TermMode::MOUSE_REPORT_CLICK).as_deref(), mouse(Mouse::Down(left), 95, 0, none, TermMode::MOUSE_REPORT_CLICK)), (Some("\x1b[M#!!"), None));
    }
}
