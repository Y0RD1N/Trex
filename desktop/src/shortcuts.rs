//! Los atajos del teclado: qué hacen, cómo se escriben, cuál se pulsó y cuáles no se pueden elegir. De `src/shortcuts.ts` y `src/paste.ts`.
use gpui_kit::Keystroke;
use serde_json::{Map, Value};

/// Lo que se puede hacer con el teclado desde cualquier sitio. `key` es el de fábrica.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action { pub id: &'static str, pub label: &'static str, pub key: &'static str }

macro_rules! actions { ($($id:literal, $label:literal, $key:literal;)*) => { &[$(Action { id: $id, label: $label, key: $key }),*] }; }

pub const ACTIONS: &[Action] = actions! {
    "commandPalette", "Paleta de comandos", "Ctrl+K";
    "focusSearch", "Buscar proyectos", "Ctrl+Shift+K";
    "openProject", "Abrir un proyecto con un agente", "Ctrl+Space";
    "newClaudeTab", "Nueva sesión del perfil predeterminado", "Ctrl+T";
    "newGeneralChat", "Nuevo chat en General", "Ctrl+Shift+N";
    "newShellTab", "Nueva terminal", "Ctrl+Shift+T";
    "closeTab", "Cerrar sesión", "Ctrl+W";
    "nextTab", "Siguiente sesión", "Ctrl+Tab";
    "prevTab", "Sesión anterior", "Ctrl+Shift+Tab";
    "toggleSplit", "Dividir o unir terminales", "Ctrl+Shift+S";
    "focusOtherPane", "Enfocar el otro panel", "Ctrl+Alt+O";
    "recoverSessions", "Recuperar una conversación", "Ctrl+Shift+R";
    "toggleOffice", "Abrir o cerrar la oficina", "Ctrl+Shift+O";
    "toggleSettings", "Abrir ajustes", "Ctrl+,";
    "toggleSidebar", "Mostrar u ocultar barra lateral", "Ctrl+B";
    "toggleTopBar", "Ocultado automático de la cabecera", "Ctrl+Shift+B";
    "toggleTheme", "Cambiar tema claro / oscuro", "Ctrl+Shift+L";
    "openInExplorer", "Abrir carpeta del proyecto", "Ctrl+Shift+E";
    "increaseFont", "Aumentar tamaño de texto", "Ctrl+Equal";
    "decreaseFont", "Reducir tamaño de texto", "Ctrl+Minus";
    "resetFont", "Restablecer tamaño de texto", "Ctrl+0";
    "terminalSearch", "Buscar en el terminal", "Ctrl+F";
    "copySelection", "Copiar selección del terminal", "Ctrl+Shift+C";
};

/// El de fábrica para pegar.
pub const PASTE: &str = "Ctrl+V";

/// Alternativas para una acción nueva cuyo atajo de fábrica ya usa la persona en otra.
fn others(id: &str) -> &'static [&'static str] {
    match id {
        "openProject" => &["Ctrl+Shift+Space", "Ctrl+Alt+Space", "Ctrl+Alt+P"],
        "newGeneralChat" => &["Ctrl+Alt+N", "Ctrl+Alt+G", "Ctrl+Alt+Shift+N"],
        "toggleOffice" => &["Ctrl+Alt+Shift+O", "Ctrl+Alt+U", "Ctrl+Alt+Shift+U"],
        _ => &[],
    }
}

const MODIFIERS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Meta"];
const NAMED: [&str; 24] = ["Insert", "Delete", "Home", "End", "PageUp", "PageDown", "Space", "Tab", ",", "Equal", "Minus", "Slash", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];

/// Un atajo escrito, ordenado y con sus nombres; `None` si no se puede usar.
pub fn parse(value: &str) -> Option<String> {
    let mut parts: Vec<&str> = value.split('+').map(str::trim).collect();
    let raw = parts.pop()?;
    let key = if raw.len() == 1 && raw.as_bytes()[0].is_ascii_alphanumeric() { raw.to_uppercase() } else { NAMED.iter().find(|name| name.eq_ignore_ascii_case(raw))?.to_string() };
    let held: Vec<&str> = parts.iter().map(|part| MODIFIERS.iter().find(|name| name.eq_ignore_ascii_case(part)).copied()).collect::<Option<_>>()?;
    let ordered: Vec<&str> = MODIFIERS.into_iter().filter(|name| held.contains(name)).collect();
    let enough = held.iter().any(|name| *name != "Shift") || (held.contains(&"Shift") && key == "Insert");
    (!held.is_empty() && ordered.len() == held.len() && enough).then(|| [ordered, vec![&*key]].concat().join("+"))
}

/// El atajo que se acaba de pulsar; `None` si no puede serlo.
pub fn pressed(keystroke: &Keystroke) -> Option<String> {
    let held = &keystroke.modifiers;
    let key = match keystroke.key.as_str() { "=" | "+" => "Equal", "-" | "_" => "Minus", "/" | "?" => "Slash", other => other };
    let names = [(held.control, "Ctrl"), (held.alt, "Alt"), (held.shift, "Shift"), (held.platform, "Meta")].into_iter().filter(|(on, _)| *on).map(|(_, name)| name);
    parse(&names.chain([key]).collect::<Vec<_>>().join("+"))
}

/// En un Mac, ⌘ hace de Ctrl.
fn plain(key: &str) -> String { key.strip_prefix("Meta+").map_or_else(|| key.into(), |rest| format!("Ctrl+{rest}")) }

/// Cómo se enseña.
pub fn label(key: &str) -> String { key.replace("Equal", "+").replace("Minus", "−").replace("Slash", "/") }

/// Por qué no se puede usar un atajo.
pub fn key_error(value: &str, paste: bool) -> Option<&'static str> {
    let Some(key) = parse(value) else { return Some("Usa una combinación con Ctrl, Alt o Meta.") };
    let usual = plain(&key);
    if ["Ctrl+C", "Ctrl+D", "Ctrl+Z", "Alt+F4"].contains(&&*usual) || key == "Meta+Q" || (!paste && usual == "Ctrl+Shift+V") { return Some("Ese atajo se reserva para el sistema o la terminal."); }
    let numbered = usual.strip_prefix("Ctrl+").is_some_and(|rest| rest.len() == 1 && ('1'..='9').contains(&rest.chars().next().unwrap_or('0')));
    numbered.then_some("Ctrl+1…9 se reserva para seleccionar sesiones.")
}

/// Qué atajo hace cada cosa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcuts { keys: Vec<String>, pub paste: String }

impl Default for Shortcuts { fn default() -> Self { Self { keys: ACTIONS.iter().map(|action| action.key.into()).collect(), paste: PASTE.into() } } }

impl Shortcuts {
    /// Los de los ajustes (`shortcuts` y `pasteShortcut`). Una acción nueva no le quita su combinación a otra que ya se eligió.
    pub fn read(settings: &Map<String, Value>) -> Self {
        let paste = settings.get("pasteShortcut").and_then(Value::as_str).filter(|key| key_error(key, true).is_none()).and_then(parse).unwrap_or_else(|| PASTE.into());
        let read = |paste: &str| {
            let saved: Vec<Option<String>> = ACTIONS.iter().map(|action| parse(settings.get("shortcuts")?.get(action.id)?.as_str()?)).collect();
            let mut taken: Vec<String> = saved.iter().flatten().map(|key| plain(key)).chain([plain(paste)]).collect();
            let keys = ACTIONS.iter().zip(saved).map(|(action, saved)| {
                let key = saved.unwrap_or_else(|| [action.key].iter().chain(others(action.id)).find(|key| !taken.iter().any(|used| used == *key)).unwrap_or(&action.key).to_string());
                taken.push(plain(&key));
                key
            }).collect();
            Self { keys, paste: paste.into() }
        };
        let own = read(&paste);
        if own.error().is_none() { return own; }
        let usual = read(PASTE);
        if usual.error().is_none() { usual } else { Self::default() }
    }

    pub fn get(&self, id: &str) -> &str { ACTIONS.iter().position(|action| action.id == id).map_or("", |at| &self.keys[at]) }

    pub fn set(&mut self, id: &str, key: String) { if let Some(at) = ACTIONS.iter().position(|action| action.id == id) { self.keys[at] = key; } }

    /// Para guardarlos.
    pub fn value(&self) -> Value { Value::Object(ACTIONS.iter().zip(&self.keys).map(|(action, key)| (action.id.into(), key.clone().into())).collect()) }

    /// Lo que hace la tecla que se acaba de pulsar.
    pub fn action(&self, keystroke: &Keystroke) -> Option<&'static str> {
        let key = pressed(keystroke)?;
        let usual = if keystroke.modifiers.platform && !keystroke.modifiers.control { plain(&key) } else { key.clone() };
        ACTIONS.iter().zip(&self.keys).find(|(_, bound)| **bound == key || **bound == usual).map(|(action, _)| action.id)
    }

    /// El primer problema: un atajo que no vale o dos acciones con el mismo.
    pub fn error(&self) -> Option<String> {
        let mut used: Vec<(String, &str)> = Vec::new();
        for (label, value) in [("Pegar", &self.paste)].into_iter().chain(ACTIONS.iter().map(|action| action.label).zip(&self.keys)) {
            if let Some(why) = key_error(value, label == "Pegar") { return Some(format!("{label}: {why}")); }
            let key = plain(&parse(value)?);
            if let Some((_, other)) = used.iter().find(|(used, _)| *used == key) { return Some(format!("{label} y {other} usan {key}. Elige atajos distintos.")); }
            used.push((key, label));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn settings(value: Value) -> Map<String, Value> { value.as_object().cloned().unwrap_or_default() }

    #[test]
    fn a_shortcut_is_written_always_the_same_way() {
        assert_eq!(["shift+ctrl+k", "ctrl+space", "Shift+Insert", "ctrl+,", "alt+f4"].map(|key| parse(key).unwrap_or_default()), ["Ctrl+Shift+K", "Ctrl+Space", "Shift+Insert", "Ctrl+,", "Alt+F4"]);
        assert!(["k", "Shift+K", "Ctrl", "Ctrl+Ctrl+K", "Hola+K", "Ctrl+ñ", ""].iter().all(|key| parse(key).is_none()));
        assert_eq!([label("Ctrl+Equal"), label("Ctrl+Minus")], ["Ctrl++", "Ctrl+−"]);
    }

    #[test]
    fn what_is_pressed_finds_its_action() {
        let keys = Shortcuts::default();
        let of = |key: &'static str| keys.action(&Keystroke::parse(key).expect(key));
        assert_eq!([of("ctrl-k"), of("ctrl-shift-k"), of("ctrl-space"), of("ctrl-tab"), of("ctrl-,"), of("ctrl-=")], ["commandPalette", "focusSearch", "openProject", "nextTab", "toggleSettings", "increaseFont"].map(Some));
        assert_eq!([of("k"), of("ctrl-j"), of("ctrl-1")], [None; 3]);
        assert_eq!(of("cmd-k"), Some("commandPalette"));
    }

    #[test]
    fn a_new_action_does_not_take_a_key_that_was_chosen() {
        let keys = Shortcuts::read(&settings(json!({ "shortcuts": { "closeTab": "Ctrl+Space" } })));
        assert_eq!((keys.get("closeTab"), keys.get("openProject")), ("Ctrl+Space", "Ctrl+Shift+Space"));
    }

    #[test]
    fn repeated_or_reserved_keys_go_back_to_the_usual_ones() {
        assert_eq!(Shortcuts::read(&settings(json!({ "shortcuts": { "closeTab": "Ctrl+K", "commandPalette": "Ctrl+K" } }))), Shortcuts::default());
        assert_eq!(key_error("Ctrl+3", false), Some("Ctrl+1…9 se reserva para seleccionar sesiones."));
        assert_eq!((key_error("Ctrl+Shift+V", true), key_error("Ctrl+Shift+V", false).is_some()), (None, true));
        let mut keys = Shortcuts::default();
        keys.set("closeTab", "Ctrl+K".into());
        assert_eq!(keys.error().as_deref(), Some("Cerrar sesión y Paleta de comandos usan Ctrl+K. Elige atajos distintos."));
        assert_eq!(keys.value()["closeTab"], "Ctrl+K");
    }
}
