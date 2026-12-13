//! Combinaciones de teclas de `a11y_press` («ctrl+s», «alt+f», «enter»).
//!
//! Sin la tecla Windows: sus atajos abren partes del sistema, fuera de la app. En
//! macOS ⌘ es la tecla de los atajos de las apps y sí vale, salvo los del sistema.

/// Teclas virtuales de Windows (los mismos códigos sirven para validar en cualquier plataforma).
pub const SHIFT: u16 = 0x10;
pub const CONTROL: u16 = 0x11;
pub const ALT: u16 = 0x12;
/// ⌘ (solo en macOS).
pub const COMMAND: u16 = 0x5B;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    pub modifiers: Vec<u16>,
    pub key: u16,
    /// Forma legible: «Ctrl+S».
    pub label: String,
}

fn key_code(name: &str) -> Option<(u16, String)> {
    let named: &[(&[&str], u16, &str)] = &[
        (&["enter", "return"], 0x0D, "Enter"), (&["tab"], 0x09, "Tab"), (&["esc", "escape"], 0x1B, "Esc"),
        (&["space", "spacebar"], 0x20, "Space"), (&["backspace"], 0x08, "Backspace"), (&["delete", "del"], 0x2E, "Delete"),
        (&["insert", "ins"], 0x2D, "Insert"), (&["home"], 0x24, "Home"), (&["end"], 0x23, "End"),
        (&["pageup", "pgup"], 0x21, "PageUp"), (&["pagedown", "pgdn"], 0x22, "PageDown"), (&["up"], 0x26, "Up"),
        (&["down"], 0x28, "Down"), (&["left"], 0x25, "Left"), (&["right"], 0x27, "Right"),
    ];
    if let Some((_, code, label)) = named.iter().find(|(names, _, _)| names.contains(&name)) {
        return Some((*code, (*label).to_owned()));
    }
    let mut chars = name.chars();
    if let (Some(single), None) = (chars.next(), chars.next()) {
        if single.is_ascii_alphabetic() {
            return Some((single.to_ascii_uppercase() as u16, single.to_ascii_uppercase().to_string()));
        }
        if single.is_ascii_digit() {
            return Some((single as u16, single.to_string()));
        }
    }
    let number = name.strip_prefix('f').and_then(|digits| digits.parse::<u16>().ok()).filter(|n| (1..=24).contains(n))?;
    Some((0x70 + number - 1, format!("F{number}")))
}

/// Interpreta «ctrl+shift+s»; errores en inglés, para el agente.
pub fn parse(text: &str) -> Result<Combo, String> {
    parse_for(text, cfg!(target_os = "macos"))
}

/// `parse` para macOS o para las demás plataformas.
pub fn parse_for(text: &str, mac: bool) -> Result<Combo, String> {
    let parts: Vec<String> = text.split('+').map(|part| part.trim().to_lowercase()).collect();
    if parts.iter().any(String::is_empty) {
        return Err(format!("Invalid key combination {text:?}; use forms like {}+s, alt+f or enter.", if mac { "cmd" } else { "ctrl" }));
    }
    let (modifier_names, key_name) = parts.split_at(parts.len() - 1);
    let mut modifiers = Vec::new();
    let mut labels = Vec::new();
    for name in modifier_names {
        let (code, label) = match name.as_str() {
            "ctrl" | "control" => (CONTROL, "Ctrl"),
            "shift" => (SHIFT, "Shift"),
            "alt" | "option" | "opt" => (ALT, if mac { "Option" } else { "Alt" }),
            "cmd" | "command" | "meta" if mac => (COMMAND, "Cmd"),
            "win" | "windows" | "cmd" | "meta" | "super" => return Err("Windows-key shortcuts are not allowed: they act on the system, not on the app.".into()),
            other => return Err(format!("Unknown modifier {other}.")),
        };
        if !modifiers.contains(&code) {
            modifiers.push(code);
            labels.push(label.to_owned());
        }
    }
    let (key, label) = key_code(&key_name[0]).ok_or_else(|| format!("Unknown key {}.", key_name[0]))?;
    labels.push(label);
    let combo = Combo { modifiers, key, label: labels.join("+") };
    if mac && system_shortcut(&combo) {
        return Err(format!("{} is not allowed: it acts on the system, not on the app.", combo.label));
    }
    Ok(combo)
}

/// Atajos de macOS que no son de la app: cerrar la sesión, bloquear la pantalla, forzar
/// la salida, Spotlight, cambiar de app, capturas y Mission Control.
fn system_shortcut(combo: &Combo) -> bool {
    let has = |modifier| combo.modifiers.contains(&modifier);
    match combo.key {
        // Q: con ⌘ solo, cierra la app; con otra más, la sesión.
        0x51 => has(COMMAND) && (has(SHIFT) || has(CONTROL) || has(ALT)),
        0x1B => has(COMMAND),
        0x09 => has(COMMAND),
        0x20 => has(COMMAND) || has(CONTROL),
        0x33..=0x36 => has(COMMAND) && has(SHIFT),
        0x25..=0x28 => has(CONTROL) && !has(COMMAND) && !has(ALT) && !has(SHIFT),
        _ => false,
    }
}

/// Código de tecla de macOS (posición en un teclado QWERTY) de una tecla de `parse`.
pub fn mac_key(code: u16) -> Option<u16> {
    const LETTERS: [u16; 26] = [0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6];
    const DIGITS: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
    const FUNCTION: [u16; 20] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90];
    Some(match code {
        0x0D => 36,
        0x09 => 48,
        0x1B => 53,
        0x20 => 49,
        0x08 => 51,
        0x2E => 117,
        0x2D => 114,
        0x24 => 115,
        0x23 => 119,
        0x21 => 116,
        0x22 => 121,
        0x25 => 123,
        0x27 => 124,
        0x28 => 125,
        0x26 => 126,
        0x41..=0x5A => LETTERS[usize::from(code - 0x41)],
        0x30..=0x39 => DIGITS[usize::from(code - 0x30)],
        0x70..=0x83 => FUNCTION[usize::from(code - 0x70)],
        _ => return None,
    })
}

/// Marca de un modificador en un evento de teclado de macOS.
pub fn mac_flag(modifier: u16) -> Option<u64> {
    match modifier {
        SHIFT => Some(0x2_0000),
        CONTROL => Some(0x4_0000),
        ALT => Some(0x8_0000),
        COMMAND => Some(0x10_0000),
        _ => None,
    }
}

/// Modificadores tal como los guarda una entrada de menú de macOS: ⌘ va implícita, así
/// que lo que se marca es su ausencia.
pub fn menu_modifiers(modifiers: &[u16]) -> u32 {
    [(SHIFT, 1), (ALT, 2), (CONTROL, 4)].iter().filter(|(modifier, _)| modifiers.contains(modifier)).map(|(_, bit)| bit).sum::<u32>()
        + if modifiers.contains(&COMMAND) { 0 } else { 8 }
}

/// Si en esta distribución de teclado la tecla está en otro sitio que en QWERTY: los
/// eventos de macOS van por posición, así que se pulsaría otra.
pub fn moved_on_layout(key: u16, layout: &str) -> bool {
    let layout = layout.to_lowercase();
    let any = |names: &[&str]| names.iter().any(|name| layout.contains(name));
    let letter = u8::try_from(key).ok().filter(u8::is_ascii_uppercase);
    let digit = (0x30..=0x39).contains(&key);
    if any(&["dvorak", "colemak", "workman", "bepo", "bépo", "turkish-f", "neo2"]) {
        return letter.is_some() || digit;
    }
    if any(&["azerty", "belgian"]) || (layout.contains("french") && !any(&["canad", "swiss"])) {
        return digit || letter.is_some_and(|letter| b"AQZWM".contains(&letter));
    }
    if any(&["german", "austrian", "swiss", "czech", "slovak", "hungarian", "croatian", "slovenian", "serbian", "bosnian", "qwertz", "albanian"]) && !layout.contains("qwerty") {
        return letter.is_some_and(|letter| b"YZ".contains(&letter));
    }
    false
}

/// Keysym de X11 de una tecla de `parse` (para el teclado de Linux, que va por keysyms).
pub fn keysym(code: u16) -> Option<u32> {
    let symbol = match code {
        SHIFT => 0xffe1,
        CONTROL => 0xffe3,
        ALT => 0xffe9,
        0x0D => 0xff0d,
        0x09 => 0xff09,
        0x1B => 0xff1b,
        0x20 => 0x20,
        0x08 => 0xff08,
        0x2E => 0xffff,
        0x2D => 0xff63,
        0x24 => 0xff50,
        0x23 => 0xff57,
        0x21 => 0xff55,
        0x22 => 0xff56,
        0x25 => 0xff51,
        0x26 => 0xff52,
        0x27 => 0xff53,
        0x28 => 0xff54,
        // Letras: el keysym en minúscula (Mayús ya va como modificador).
        0x41..=0x5A => u32::from(code) + 0x20,
        0x30..=0x39 => u32::from(code),
        0x70..=0x87 => 0xffbe + u32::from(code - 0x70),
        _ => return None,
    };
    Some(symbol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parsed_key_has_a_keysym() {
        let ctrl_s = parse("ctrl+shift+s").unwrap();
        assert_eq!(ctrl_s.modifiers.iter().map(|code| keysym(*code).unwrap()).collect::<Vec<_>>(), [0xffe3, 0xffe1]);
        assert_eq!(keysym(ctrl_s.key), Some(u32::from(b's')));
        assert_eq!(keysym(parse("f5").unwrap().key), Some(0xffc2));
        assert_eq!(keysym(parse("f24").unwrap().key), Some(0xffd5));
        assert_eq!(keysym(parse("enter").unwrap().key), Some(0xff0d));
        assert_eq!(keysym(parse("7").unwrap().key), Some(u32::from(b'7')));
        for name in ["tab", "esc", "space", "backspace", "delete", "insert", "home", "end", "pageup", "pagedown", "up", "down", "left", "right", "alt+a"] {
            let combo = parse(name).unwrap();
            assert!(keysym(combo.key).is_some() && combo.modifiers.iter().all(|code| keysym(*code).is_some()), "{name}");
        }
    }

    #[test]
    fn mac_shortcuts_use_command_and_leave_the_system_alone() {
        let mac = |text| parse_for(text, true);
        let save = mac("cmd+shift+s").unwrap();
        assert_eq!((save.label.as_str(), save.modifiers.as_slice()), ("Cmd+Shift+S", [COMMAND, SHIFT].as_slice()));
        assert_eq!(mac("command+option+f").unwrap().label, "Cmd+Option+F");
        assert_eq!(mac("cmd+q").unwrap().label, "Cmd+Q", "closing the app is an action of the app");
        for system in ["cmd+shift+q", "ctrl+cmd+q", "cmd+option+esc", "cmd+space", "ctrl+space", "cmd+tab", "cmd+shift+4", "ctrl+left"] {
            assert!(mac(system).unwrap_err().contains("not allowed"), "{system}");
        }
        assert!(mac("option+left").is_ok() && mac("cmd+left").is_ok() && mac("ctrl+tab").is_ok());
        assert!(parse_for("cmd+s", false).unwrap_err().contains("not allowed"), "elsewhere it is the Windows key");
        assert!(mac("win+r").unwrap_err().contains("not allowed"));
        // Los mismos números que usa el sistema.
        assert_eq!((mac_key(0x41), mac_key(0x53), mac_key(0x5A), mac_key(0x30), mac_key(0x35), mac_key(0x0D)), (Some(0), Some(1), Some(6), Some(29), Some(23), Some(36)));
        assert_eq!((mac_key(0x70), mac_key(0x74), mac_key(0x7B), mac_key(0x84)), (Some(122), Some(96), Some(111), None));
        assert_eq!(mac_flag(COMMAND).unwrap() | mac_flag(SHIFT).unwrap(), 0x12_0000);
        assert_eq!((menu_modifiers(&[COMMAND]), menu_modifiers(&[COMMAND, SHIFT, ALT]), menu_modifiers(&[CONTROL])), (0, 3, 12));
    }

    #[test]
    fn letters_that_move_with_the_keyboard_layout_are_known() {
        let moved = |key: char, layout| moved_on_layout(key as u16, layout);
        assert!(moved('A', "com.apple.keylayout.French") && moved('Z', "French - Numerical") && !moved('S', "French"));
        assert!(moved('1', "com.apple.keylayout.ABC-AZERTY"));
        assert!(moved('Z', "com.apple.keylayout.German") && !moved('A', "German") && moved('Y', "com.apple.keylayout.SwissFrench"));
        assert!(moved('S', "com.apple.keylayout.Dvorak") && moved('S', "Colemak"));
        for layout in ["com.apple.keylayout.US", "com.apple.keylayout.Spanish-ISO", "LatinAmerican", "Canadian-CSA", "Czech-QWERTY", ""] {
            assert!(!moved('A', layout) && !moved('Z', layout), "{layout}");
        }
        assert!(!moved_on_layout(0x0D, "Dvorak"), "Enter never moves");
    }

    #[test]
    fn combinations_are_parsed_and_labelled() {
        let parse = |text| parse_for(text, false);
        assert_eq!(parse("ctrl+s").unwrap(), Combo { modifiers: vec![CONTROL], key: 0x53, label: "Ctrl+S".into() });
        assert_eq!(parse(" Ctrl + Shift + Z ").unwrap().label, "Ctrl+Shift+Z");
        assert_eq!(parse("alt+f4").unwrap(), Combo { modifiers: vec![ALT], key: 0x73, label: "Alt+F4".into() });
        assert_eq!(parse("enter").unwrap().key, 0x0D);
        assert_eq!(parse("ctrl+ctrl+1").unwrap().modifiers, vec![CONTROL]);
        assert!(parse("win+r").unwrap_err().contains("not allowed"));
        assert!(parse("ctrl+").is_err());
        assert!(parse("hyper+a").unwrap_err().contains("modifier"));
        assert!(parse("ctrl+f25").unwrap_err().contains("Unknown key"));
    }
}
