//! Motor de macOS: la API de accesibilidad del sistema (AXUIElement), desde un
//! proceso sin ventana.
//!
//! - Las acciones usan lo que ofrece cada control (`AXPress`, `AXValue`,
//!   `AXSelected`…), nunca el ratón, y se rechazan si la persona está usando esa
//!   misma ventana justo ahora o si la usa otro agente de Trex.
//! - Cada acción con estado se comprueba releyendo el control, y cada acción que
//!   puede cambiar la ventana dice qué apareció, igual que en Windows y Linux.
//! - Los menús de la app se leen y se usan sin abrirlos en pantalla. Por eso un
//!   atajo con ⌘ (`press`) se busca primero en los menús: así no hace falta ni el
//!   teclado ni traer la app al frente.
//! - macOS exige el permiso de Accesibilidad, que se concede a la app que abrió este
//!   proceso (trex). Sin él no hay motor: `probe` lo dice.
//! - Las ventanas de otros escritorios (Spaces) no aparecen: el sistema solo da las
//!   del escritorio actual y las minimizadas.
//! - Chromium y Electron publican sus páginas solo si se les pide: se activa la
//!   primera vez que se lee una de sus ventanas y se apaga al terminar.
mod sys;

use super::locks::Locks;
use super::{format_node, keys, lines, quote, Engine, Node, ToolError, ToolResult};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};
use sys::{Element, Fetch, Reader, Tree};

/// Snapshots (y listas de cambios) cuyas referencias siguen valiendo.
const KEEP_SNAPSHOTS: usize = 8;
/// Elementos nuevos que se listan tras una acción, y de cada ventana nueva.
const CHANGE_LINES: usize = 40;
const NEW_WINDOW_LINES: usize = 25;
/// Un atajo de teclado real solo si la persona lleva este tiempo sin tocar nada.
const KEYBOARD_IDLE_MS: u32 = 3_000;
/// Si la persona usó ratón o teclado hace menos de esto en la ventana destino, no se actúa.
const USER_ACTIVE_MS: u32 = 2_000;
/// Si la persona está usando la ventana, se espera hasta esto a que haga una pausa.
const PAUSE_WAIT: Duration = Duration::from_millis(4_000);
/// Elementos que cambiaron de valor o de estado que se listan tras una acción.
const CHANGED_LINES: usize = 12;
/// Textos nuevos (mensajes de la app) que se listan tras una acción.
const NEW_TEXT_LINES: usize = 8;
/// Lo más que se lee de un valor o del texto de un documento.
const MAX_TEXT: usize = 20_000;
/// Plazo de una consulta, y de una acción (una que abre un menú no vuelve hasta cerrarlo).
const READ_TIMEOUT: f32 = 2.0;
const ACTION_TIMEOUT: f32 = 1.5;
/// Lo más que se tarda en leer un árbol.
const TREE_TIMEOUT: Duration = Duration::from_secs(8);

/// Por qué no se puede usar el motor, o None si se puede.
pub fn probe() -> Option<&'static str> {
    (!sys::trusted()).then_some("a11yPermissionMissing")
}

// --- Datos leídos y funciones puras (probadas sin escritorio) -------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn intersect(self, other: Rect) -> Rect {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Rect { x, y, width: ((self.x + self.width).min(other.x + other.width) - x).max(0.0), height: ((self.y + self.height).min(other.y + other.height) - y).max(0.0) }
    }

    fn empty(self) -> bool {
        self.width < 1.0 || self.height < 1.0
    }

    /// Si cae fuera de lo que se ve. Chromium deja lo que está fuera en una raya de un punto
    /// pegada al borde, no en su sitio.
    fn out_of(self, visible: Rect) -> bool {
        let edge = |start: f64, length: f64, from: f64, size: f64| length <= 1.0 && (start <= from + 0.5 || start + length >= from + size - 0.5);
        visible.intersect(self).empty() || edge(self.x, self.width, visible.x, visible.width) || edge(self.y, self.height, visible.y, visible.height)
    }

    fn area(self) -> f64 {
        self.width * self.height
    }

    fn close_to(self, other: Rect) -> bool {
        [(self.x, other.x), (self.y, other.y), (self.width, other.width), (self.height, other.height)].iter().all(|(a, b)| (a - b).abs() < 2.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Text(String),
    Number(f64),
}

/// Un elemento tal como lo da el sistema.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    role: String,
    subrole: String,
    title: Option<String>,
    description: Option<String>,
    /// Texto del elemento que lo rotula.
    label: Option<String>,
    help: Option<String>,
    placeholder: Option<String>,
    value: Option<Val>,
    /// Su valor se puede escribir.
    writable: bool,
    enabled: Option<bool>,
    focused: bool,
    selected: Option<bool>,
    expanded: Option<bool>,
    /// Entrada de menú con marca (✓).
    marked: bool,
    hidden: bool,
    offscreen: bool,
    frame: Option<Rect>,
    range: Option<(f64, f64)>,
    actions: Vec<String>,
    parent: Option<usize>,
    kids: Vec<usize>,
}

impl Raw {
    fn can(&self, action: &str) -> bool {
        self.actions.iter().any(|name| name == action)
    }

    fn text(&self) -> Option<String> {
        match self.value.as_ref()? {
            Val::Text(text) => Some(clip(lines(text))),
            Val::Number(number) => Some(number.to_string()),
        }
    }

    /// 0 sin marcar, 1 marcado, 2 mixto.
    fn check(&self) -> Option<u8> {
        match self.value.as_ref()? {
            Val::Number(number) => Some(*number as u8),
            Val::Text(text) => match text.trim() {
                "0" | "false" | "off" => Some(0),
                "1" | "true" | "on" => Some(1),
                "2" | "mixed" => Some(2),
                _ => None,
            },
        }
    }

    fn is_menu(&self) -> bool {
        matches!(self.role.as_str(), "AXMenu" | "AXMenuItem" | "AXMenuBar" | "AXMenuBarItem")
    }
}

fn clip(text: String) -> String {
    let total = text.chars().count();
    if total > MAX_TEXT { format!("{}…({total} chars)", text.chars().take(MAX_TEXT).collect::<String>()) } else { text }
}

/// Grupos que solo ordenan la página: no cuentan como profundidad.
fn is_layout(role: &str) -> bool {
    matches!(role, "" | "AXGroup" | "AXScrollArea" | "AXSplitGroup" | "AXUnknown")
}

/// Marca si un elemento queda fuera de lo visible y devuelve la zona visible para sus hijos.
/// macOS no dice qué se ve: se sabe por la posición. `around` es el marco de su contenedor.
fn place(raw: &mut Raw, visible: Option<Rect>, around: Option<Rect>) -> Option<Rect> {
    // Los menús y lo que flota no están dentro del marco de la ventana.
    if raw.is_menu() {
        return None;
    }
    if matches!(raw.role.as_str(), "AXWindow" | "AXSheet" | "AXPopover" | "AXDrawer") {
        return raw.frame.or(visible);
    }
    let (Some(area), Some(frame)) = (visible, raw.frame) else { return visible };
    raw.offscreen = frame.out_of(area);
    match raw.role.as_str() {
        "AXScrollArea" => Some(area.intersect(frame)),
        // Una página mide lo que todo su contenido: lo que se ve es el hueco que la contiene.
        "AXWebArea" => Some(around.map_or(area, |around| area.intersect(around))),
        _ => Some(area),
    }
}

/// Rol con los nombres del motor (los mismos que en Windows y Linux).
fn role_name(raw: &Raw, parent: Option<&Raw>) -> &'static str {
    let within = parent.map_or("", |parent| parent.role.as_str());
    match raw.role.as_str() {
        "AXWindow" | "AXSheet" => "window",
        "AXButton" if raw.subrole == "AXSortButton" => "headeritem",
        "AXButton" | "AXMenuButton" | "AXDisclosureTriangle" | "AXColorWell" => "button",
        "AXCheckBox" => "checkbox",
        "AXRadioButton" if raw.subrole == "AXTabButton" || within == "AXTabGroup" => "tabitem",
        "AXRadioButton" => "radiobutton",
        "AXPopUpButton" | "AXComboBox" => "combobox",
        // Un campo que no se puede escribir solo muestra texto (los nombres del Finder).
        "AXTextField" if !raw.writable && raw.enabled != Some(false) && raw.subrole != "AXSecureTextField" => "text",
        "AXTextField" | "AXDateTimeArea" => "edit",
        "AXTextArea" if raw.writable => "edit",
        "AXTextArea" | "AXWebArea" => "document",
        "AXStaticText" if within == "AXList" && (raw.selected.is_some() || click_action(raw).is_some()) => "listitem",
        "AXStaticText" => "text",
        "AXHeading" => "heading",
        "AXLink" => "hyperlink",
        "AXImage" => "image",
        "AXList" => "list",
        "AXTable" | "AXGrid" => "table",
        "AXOutline" => "tree",
        "AXRow" if raw.subrole == "AXOutlineRow" || within == "AXOutline" => "treeitem",
        "AXRow" => "row",
        "AXCell" | "AXGroup" if within == "AXList" => "listitem",
        "AXCell" => "dataitem",
        "AXSlider" => "slider",
        "AXIncrementor" => "spinner",
        "AXProgressIndicator" | "AXBusyIndicator" | "AXLevelIndicator" | "AXRelevanceIndicator" => "progressbar",
        "AXScrollBar" => "scrollbar",
        "AXSplitter" => "separator",
        "AXScrollArea" | "AXSplitGroup" | "AXPopover" | "AXDrawer" | "AXBrowser" => "pane",
        "AXTabGroup" => "tab",
        "AXToolbar" => "toolbar",
        "AXMenuBar" => "menubar",
        "AXMenu" => "menu",
        "AXMenuItem" | "AXMenuBarItem" => "menuitem",
        "AXGroup" | "AXRadioGroup" | "AXLayoutArea" => "group",
        "AXHelpTag" => "tooltip",
        "AXApplication" => "application",
        _ => "element",
    }
}

/// Contenedores: su «foco» o «fuera de pantalla» es ruido, y su nombre no identifica lo que contienen.
fn is_container(role: &str) -> bool {
    matches!(role, "window" | "pane" | "group" | "menu" | "menubar" | "list" | "tree" | "toolbar" | "tab" | "table" | "application" | "row")
}

/// Roles cuyo nombre suele ser un título que cambia solo (la ventana, la página). Una fila se
/// llama como su contenido: es lo que la distingue de las demás.
fn titled(role: &str) -> bool {
    role == "document" || (is_container(role) && role != "row")
}

/// La barra de título: sus botones tienen herramienta propia (`window`) y su texto ya es el
/// título de la ventana.
fn title_bar(raw: &Raw, parent: Option<&Raw>) -> bool {
    matches!(raw.subrole.as_str(), "AXCloseButton" | "AXMinimizeButton" | "AXZoomButton" | "AXFullScreenButton")
        || (raw.role == "AXStaticText" && parent.is_some_and(|parent| parent.role == "AXWindow" && parent.title.is_some() && parent.title == raw.text()))
}

fn checkable(raw: &Raw, role: &str) -> bool {
    matches!(role, "checkbox" | "radiobutton") || matches!(raw.subrole.as_str(), "AXSwitch" | "AXToggle")
}

/// Si activarlo es abrirlo, como un doble clic. Una fila solo se elige: la abre su celda.
fn opens(raw: &Raw, selectable: bool) -> bool {
    raw.can("AXOpen") && (!selectable || raw.role == "AXImage")
}

/// La acción de clic. En un campo, `AXConfirm` es pulsar Intro (enviar): no cuenta.
fn click_action(raw: &Raw) -> Option<&'static str> {
    ["AXPress", "AXPick"].into_iter().find(|action| raw.can(action))
}

/// Texto tapado: un campo de contraseña que no se declara como tal.
fn obscured(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| matches!(ch, '•' | '●' | '∙' | '*' | '\u{f79a}'))
}

/// Un campo de contraseña: por su tipo, por el texto tapado o por su nombre.
fn is_password(raw: &Raw, name: &str) -> bool {
    if raw.subrole == "AXSecureTextField" || matches!(&raw.value, Some(Val::Text(text)) if obscured(text)) {
        return true;
    }
    let name = name.trim().to_lowercase();
    const EXACT: [&str; 8] = ["pin", "clave", "clave de acceso", "palavra-passe", "wachtwoord", "hasło", "пароль", "密码"];
    const PARTS: [&str; 7] = ["password", "contraseña", "contrasena", "passwort", "mot de passe", "senha", "passphrase"];
    EXACT.contains(&name.as_str()) || PARTS.iter().any(|part| name.contains(part)) || name.contains("パスワード")
}

/// El nombre que da el propio elemento.
fn own_name(raw: &Raw, role: &str) -> String {
    // El valor de un título puede ser su nivel (un número), no su texto.
    let shown = (matches!(role, "text" | "listitem") || (role == "heading" && matches!(raw.value, Some(Val::Text(_))))).then(|| raw.text()).flatten()
        .filter(|text| !text.trim().is_empty());
    shown.or_else(|| raw.title.clone()).or_else(|| raw.description.clone()).or_else(|| raw.label.clone())
        .or_else(|| raw.placeholder.clone().filter(|_| role == "edit"))
        .or_else(|| raw.help.clone().filter(|_| matches!(role, "button" | "image" | "checkbox" | "combobox")))
        .map(|name| lines(&name)).unwrap_or_default()
}

/// Una fila, un enlace o un botón sin nombre se llaman como el texto que contienen.
fn inner_name(raws: &[Raw], index: usize) -> String {
    fn collect(raws: &[Raw], index: usize, level: usize, pieces: &mut Vec<String>) {
        for kid in &raws[index].kids {
            if pieces.len() >= 3 || level > 12 {
                return;
            }
            let raw = &raws[*kid];
            let role = role_name(raw, Some(&raws[index]));
            let name = own_name(raw, role);
            let piece = if role == "edit" && !is_password(raw, &name) { raw.text().unwrap_or(name) } else { name };
            let piece = piece.trim();
            if matches!(role, "text" | "heading" | "edit" | "image" | "hyperlink" | "button" | "listitem") && !piece.is_empty() {
                if !pieces.iter().any(|old| old == piece) {
                    pieces.push(piece.chars().take(80).collect());
                }
            } else {
                collect(raws, *kid, level + 1, pieces);
            }
        }
    }
    let mut pieces = Vec::new();
    collect(raws, index, 0, &mut pieces);
    pieces.join(" · ")
}

/// Tiene dentro (cerca) un elemento con ese rol.
fn holds(raws: &[Raw], index: usize, role: &str, levels: usize) -> bool {
    raws[index].kids.iter().any(|kid| raws[*kid].role == role || (levels > 0 && holds(raws, *kid, role, levels - 1)))
}

/// Lo que se sabe de un elemento, y si se le da referencia.
struct Described {
    node: Node,
    referenced: bool,
}

/// Un elemento de un árbol leído, como línea del snapshot.
fn describe(raws: &[Raw], index: usize, parent: Option<&Raw>) -> Described {
    let raw = &raws[index];
    let role = role_name(raw, parent);
    let within = parent.map_or("", |parent| parent.role.as_str());
    let container = is_container(role);
    let mut name = own_name(raw, role);
    let click = click_action(raw).is_some();
    let nameable = click || matches!(role, "row" | "treeitem" | "listitem" | "dataitem" | "tabitem" | "heading" | "hyperlink");
    if name.trim().is_empty() && nameable {
        name = inner_name(raws, index);
    }
    // Un diálogo dentro de la ventana bloquea el resto: se dice siempre, aunque no tenga nombre.
    let overlay = matches!(raw.role.as_str(), "AXSheet" | "AXPopover");
    if overlay && name.trim().is_empty() {
        name = if raw.role == "AXSheet" { "dialog" } else { "popover" }.into();
    }
    let password = matches!(role, "edit" | "document") && is_password(raw, &name);
    let can_check = checkable(raw, role);
    let mut states = Vec::new();
    if !container && raw.enabled == Some(false) {
        states.push("disabled");
    }
    if !container && raw.focused {
        states.push("focused");
    }
    if !container && raw.offscreen {
        states.push("offscreen");
    }
    if password {
        states.push("password");
    }
    if can_check {
        states.push(match raw.check() { Some(2) => "mixed", Some(1) => "checked", _ => "unchecked" });
    } else if raw.marked {
        states.push("checked");
    }
    // Todas las filas de una lista jerárquica dicen si están desplegadas, también las que no
    // tienen nada dentro: cuenta solo la que lleva su triángulo.
    let expanded = match raw.role.as_str() {
        "AXRow" => raw.expanded.filter(|_| holds(raws, index, "AXDisclosureTriangle", 2)),
        "AXDisclosureTriangle" => raw.check().map(|value| value == 1),
        // Un menú abierto en pantalla (contextual o de un desplegable) se cierra con expand collapse:true.
        "AXMenu" if !matches!(within, "AXMenuItem" | "AXMenuBarItem") => Some(true),
        _ if raw.is_menu() => None,
        _ => raw.expanded,
    };
    if let Some(expanded) = expanded {
        states.push(if expanded { "expanded" } else { "collapsed" });
    }
    let tab = role == "tabitem";
    // En una tabla se elige la fila, no cada celda.
    let selectable = raw.selected.is_some() && !can_check && !raw.is_menu() && !matches!(role, "combobox" | "list")
        && (matches!(role, "row" | "treeitem" | "listitem") || raw.role == "AXImage" || (role == "dataitem" && within != "AXRow")
            || matches!(within, "AXList" | "AXTable" | "AXOutline"));
    if (selectable && raw.selected == Some(true)) || (tab && (raw.check() == Some(1) || raw.selected == Some(true))) {
        states.push("selected");
    }
    if matches!(role, "edit" | "document") && raw.role == "AXTextArea" && !raw.writable {
        states.push("readonly");
    }
    let mut actions = Vec::new();
    if role == "radiobutton" || tab {
        // Un botón de opción o una pestaña se eligen: select lo hace y lo comprueba.
        actions.push("select");
    } else if can_check {
        if click {
            actions.push("toggle");
        }
    } else if role == "combobox" {
        actions.extend(["expand", "select"]);
    } else if raw.role == "AXMenuBarItem" || (raw.role == "AXMenuItem" && holds(raws, index, "AXMenuItem", 1)) {
        actions.push("expand");
    } else if (click && role != "edit") || opens(raw, selectable) {
        actions.push("click");
    }
    // El título de un desplegable web dice su estado, pero quien se despliega es el grupo que lo contiene.
    let told = raw.role == "AXDisclosureTriangle" && !click;
    if raw.role == "AXMenuButton" || (expanded.is_some() && role != "combobox" && !told) {
        actions.push("expand");
    }
    if selectable {
        actions.push("select");
    }
    let ranged = matches!(role, "slider" | "spinner");
    if !password && ((raw.writable && (ranged || matches!(role, "edit" | "combobox"))) || (ranged && raw.can("AXIncrement"))) {
        actions.push("set_value");
    }
    if raw.role == "AXScrollArea" && holds(raws, index, "AXScrollBar", 0) {
        actions.push("scroll");
    }
    if raw.offscreen && !container && !actions.is_empty() {
        actions.push("scroll_to");
    }
    let value = if password { None } else if matches!(role, "edit" | "document" | "combobox" | "slider" | "spinner" | "progressbar") { raw.text() } else { None }
        .filter(|text| !text.is_empty() && *text != name);
    let focused = states.contains(&"focused");
    Described {
        referenced: !actions.is_empty() || focused || overlay || role == "edit" || (role == "document" && raw.role == "AXTextArea") || super::collection_role(role),
        node: Node { depth: 0, reference: None, role, name, value, states, actions },
    }
}

/// Una línea del snapshot: la clave (ruta de rol y nombre desde la ventana) sirve para
/// saber qué es nuevo tras una acción.
struct Line {
    key: String,
    locator_path: String,
    node: Node,
    index: usize,
    referenced: bool,
}

/// Convierte un árbol leído en líneas. `whole`: incluye también la raíz.
fn build(raws: &[Raw], interactive_only: bool, max_elements: usize, all_nodes: bool, whole: bool) -> (Vec<Line>, bool) {
    struct Builder<'a> {
        raws: &'a [Raw],
        interactive_only: bool,
        all_nodes: bool,
        max_elements: usize,
        lines: Vec<Line>,
        truncated: bool,
    }
    impl Builder<'_> {
        fn visit(&mut self, index: usize, indent: usize, path: &str, locator_parent: &str) {
            if self.truncated {
                return;
            }
            let raw = &self.raws[index];
            let parent = raw.parent.map(|parent| &self.raws[parent]);
            if title_bar(raw, parent) {
                return;
            }
            let Described { mut node, referenced } = describe(self.raws, index, parent);
            let role = node.role;
            // Barras y separadores: ruido para el agente (hay herramientas propias). Igual que
            // las entradas de menú sin nombre, que son las líneas que separan grupos.
            if (self.interactive_only && matches!(role, "scrollbar" | "separator")) || (role == "menuitem" && node.name.trim().is_empty()) {
                return;
            }
            let key = if titled(role) { format!("{path}/{role}") } else { format!("{path}/{role}:{}", node.name) };
            let locator_path = super::locator_path(locator_parent, role, &node.name);
            let include = self.all_nodes || referenced
                || (!self.interactive_only && (matches!(role, "row" | "dataitem" | "headeritem" | "listitem" | "treeitem") || !node.name.trim().is_empty() || node.value.is_some()));
            let mut next_indent = indent;
            if include {
                if self.lines.len() >= self.max_elements {
                    self.truncated = true;
                    return;
                }
                node.depth = indent;
                self.lines.push(Line { key: key.clone(), locator_path: locator_path.clone(), node, index, referenced });
                next_indent += 1;
            }
            for kid in &raw.kids {
                self.visit(*kid, next_indent, &key, &locator_path);
            }
        }
    }
    let mut builder = Builder { raws, interactive_only, all_nodes, max_elements, lines: Vec::new(), truncated: false };
    if whole && !raws.is_empty() {
        builder.visit(0, 0, "", "");
    } else if let Some(root) = raws.first() {
        for kid in &root.kids {
            builder.visit(*kid, 0, "", "");
        }
    }
    (builder.lines, builder.truncated)
}

/// El texto de un elemento de texto estático (no de un control), si tiene.
fn static_text(node: &Node) -> Option<String> {
    matches!(node.role, "text" | "heading").then(|| node.name.trim().to_owned()).filter(|name| !name.is_empty())
}

fn user_active(window_active: bool, idle: u32) -> bool {
    window_active && idle < USER_ACTIVE_MS
}

fn parse_window_id(id: &str) -> Option<isize> {
    isize::from_str_radix(id.trim().trim_start_matches(['w', 'W']), 16).ok()
}

/// Nombre de archivo sin carpeta ni extensión, en minúsculas.
fn stem(text: &str) -> String {
    let file = text.trim().trim_end_matches('/').rsplit('/').next().unwrap_or("");
    file.rsplit_once('.').map_or(file, |(base, _)| base).trim().to_lowercase()
}

/// La carpeta `.app` de fuera que contiene un ejecutable (no la de un proceso auxiliar suyo).
/// Chrome se ejecuta desde una copia temporal suya llamada `Google Chrome.app.bundle`.
fn bundle(executable: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in Path::new(executable).components() {
        path.push(part);
        let name = part.as_os_str().to_string_lossy();
        if name.ends_with(".app") || name.ends_with(".app.bundle") {
            return Some(path);
        }
    }
    None
}

/// Nombre de una app por su ejecutable: el de su carpeta («Visual Studio Code», cuyo
/// programa se llama «Electron»).
fn app_name(executable: &str) -> String {
    let name = bundle(executable).and_then(|path| path.file_name().map(|name| name.to_string_lossy().trim_end_matches(".bundle").trim_end_matches(".app").to_owned()));
    name.unwrap_or_else(|| executable.rsplit('/').next().unwrap_or("").to_owned())
}

/// Chromium, Electron y CEF llevan su framework con el mismo auxiliar dentro.
fn chromium(pid: i32) -> bool {
    sys::executable(pid).and_then(|path| bundle(&path)).is_some_and(|path| chromium_based(&path))
}

fn chromium_based(bundle: &Path) -> bool {
    std::fs::read_dir(bundle.join("Contents/Frameworks")).into_iter().flatten().flatten().any(|entry| {
        let path = entry.path();
        path.extension().is_some_and(|extension| extension == "framework")
            && (path.join("Helpers/chrome_crashpad_handler").exists() || path.join("Libraries/libGLESv2.dylib").exists())
    })
}

/// Valor y estados de un elemento, para saber si cambió tras una acción.
#[derive(Clone, Debug, PartialEq)]
struct Signature {
    value: Option<String>,
    states: Vec<&'static str>,
}
impl Signature {
    fn of(node: &Node) -> Self {
        Self { value: node.value.clone(), states: node.states.clone() }
    }
}

#[derive(Debug, PartialEq)]
enum Change {
    Same,
    Changed,
    Shown,
}

/// Qué le pasó a un elemento que ya estaba. Perder el foco o la selección, o salir de la
/// vista, no cuenta: ya lo dice el elemento que los ganó.
fn change(before: &Signature, after: &Signature) -> Change {
    let gained = after.states.iter().any(|state| *state != "offscreen" && !before.states.contains(state));
    let lost = before.states.iter().any(|state| !matches!(*state, "focused" | "selected" | "offscreen") && !after.states.contains(state));
    if before.value != after.value || gained || lost {
        Change::Changed
    } else if before.states.contains(&"offscreen") && !after.states.contains(&"offscreen") {
        Change::Shown
    } else {
        Change::Same
    }
}

/// La opción que se pidió: la que se llama igual o, si no, la que contiene ese texto.
fn pick<T>(options: &[(T, String)], wanted: &str) -> Option<usize> {
    let wanted = wanted.trim().to_lowercase();
    options.iter().position(|(_, name)| name.trim().to_lowercase() == wanted)
        .or_else(|| options.iter().position(|(_, name)| !wanted.is_empty() && name.to_lowercase().contains(&wanted)))
}

// --- Motor ---------------------------------------------------------------------------

/// Una ventana: su identificador, su proceso y su elemento.
#[derive(Clone, Debug)]
struct WindowRef {
    key: isize,
    pid: i32,
    app: String,
    element: Element,
}

#[derive(Clone, Debug)]
struct WindowInfo {
    window: WindowRef,
    title: String,
    /// Nombre de la app en el idioma del sistema («Vista Previa»).
    local_name: String,
    minimized: bool,
    active: bool,
    modal: bool,
}

impl WindowInfo {
    /// Si la app se llama así (en minúsculas), en su nombre propio o en el del sistema.
    fn is_app(&self, name: &str) -> bool {
        self.window.app.to_lowercase() == name || self.local_name.to_lowercase() == name
    }

    fn mentions(&self, text: &str) -> bool {
        [&self.window.app, &self.local_name, &self.title].iter().any(|field| field.to_lowercase().contains(text))
    }

    fn line(&self) -> String {
        let mut line = format!("w{:X} {} {}", self.window.key, self.window.app, quote(&self.title, 100));
        if self.minimized {
            line.push_str(" minimized");
        }
        if self.active {
            line.push_str(" foreground");
        }
        line
    }
}

#[derive(Clone, Debug)]
struct Target {
    element: Element,
    parent: Option<Element>,
    window: WindowRef,
}

struct Entry {
    key: String,
    locator_path: String,
    node: Node,
    element: Element,
    parent: Option<Element>,
    referenced: bool,
}

struct Walk {
    entries: Vec<Entry>,
    truncated: bool,
}

/// Qué parte de los menús de la app acompaña a su ventana.
#[derive(Clone, Copy, PartialEq)]
enum Menus {
    /// Solo los que estén abiertos en pantalla.
    Open,
    /// Además, los títulos de la barra de menús.
    Titles,
    /// Además, todas sus entradas.
    Full,
}

/// Lo que había antes de una acción, para decir después qué cambió.
struct Before {
    window: WindowRef,
    title: Option<String>,
    entries: HashMap<String, VecDeque<Signature>>,
    texts: HashMap<String, usize>,
    windows: HashSet<isize>,
}

/// Quién estaba al frente antes de actuar.
struct Front {
    pid: Option<i32>,
    since: Instant,
}

enum Outcome {
    Done,
    Refused,
    Pending,
}

pub struct AxEngine {
    reader: Reader,
    refs: HashMap<String, Target>,
    history: super::RefHistory<WindowRef>,
    scope: super::WindowScope,
    batch_activity: Vec<super::Activity>,
    kept: VecDeque<u32>,
    next: u32,
    keyboard: bool,
    locks: Locks,
    /// Apps a las que ya se pidió publicar sus páginas, y el atributo que encendió Trex.
    exposed: HashMap<i32, Option<&'static str>>,
    /// Ventanas en las que ya se esperó a que sus páginas aparecieran.
    awaited: HashSet<isize>,
    /// Tamaño de antes de maximizar cada ventana, y el de maximizada.
    maximized: HashMap<isize, (Rect, Rect)>,
    /// Dentro de un lote: cada paso no informa cambios (lo hace el lote al final).
    quiet: bool,
}

impl AxEngine {
    pub fn new(keyboard: bool) -> anyhow::Result<Self> {
        sys::set_default_timeout(READ_TIMEOUT);
        Ok(Self { reader: Reader::default(), refs: HashMap::new(), history: Default::default(), scope: Default::default(), batch_activity: Vec::new(), kept: VecDeque::new(),
            next: 0, keyboard, locks: Locks::default(), exposed: HashMap::new(), awaited: HashSet::new(), maximized: HashMap::new(), quiet: false })
    }

    fn begin_snapshot(&mut self) -> u32 {
        self.next += 1;
        self.kept.push_back(self.next);
        while self.kept.len() > KEEP_SNAPSHOTS {
            if let Some(old) = self.kept.pop_front() {
                let prefix = format!("@s{old}:");
                self.refs.retain(|reference, _| !reference.starts_with(&prefix));
            }
        }
        self.next
    }

    fn target(&self, args: &Value) -> Result<Target, ToolError> {
        let reference = args["ref_id"].as_str().ok_or_else(|| ToolError::new("INVALID_ARGS", "ref_id is required."))?;
        let target = self.refs.get(reference).cloned().ok_or_else(|| ToolError::new("STALE_REF", format!("Unknown or expired ref {reference}. Try a11y_find with recover_ref, or take a new snapshot.")))?;
        self.require_shared(&target.window)?;
        Ok(target)
    }

    fn window_token(&self, window: &WindowRef) -> String {
        format!("w{:X}:{}:{}", window.key, window.pid, sys::started(window.pid))
    }

    fn require_shared(&self, window: &WindowRef) -> Result<(), ToolError> {
        if self.scope.restricted() && !self.scope.allows(&self.window_token(window)) {
            return Err(ToolError::new("WINDOW_SCOPE", "This window is not shared with this chat."));
        }
        Ok(())
    }

    pub(super) fn inventory(&mut self) -> Value {
        json!(self.windows().into_iter().map(|info| json!({"token": self.window_token(&info.window), "app": info.window.app, "title": info.title})).collect::<Vec<_>>())
    }

    /// La app que está al frente.
    fn frontmost(&self) -> Option<i32> {
        sys::frontmost()
    }

    /// Ventanas normales y diálogos de todas las apps, de delante a atrás.
    fn windows(&self) -> Vec<WindowInfo> {
        let front = self.frontmost();
        let mut windows = Vec::new();
        for owner in sys::window_owners() {
            let app = Element::application(owner.pid);
            app.timeout(0.7);
            let elements = app.elements("AXWindows");
            if elements.is_empty() {
                continue;
            }
            let name = sys::executable(owner.pid).map(|path| app_name(&path)).filter(|name| !name.is_empty()).unwrap_or_else(|| owner.name.clone());
            let focused = (front == Some(owner.pid)).then(|| app.element("AXFocusedWindow")).flatten();
            for element in elements {
                // El escritorio del Finder también sale en la lista, pero no es una ventana.
                if element.string("AXRole").as_deref() != Some("AXWindow") {
                    continue;
                }
                let title = element.string("AXTitle").unwrap_or_default().trim().to_owned();
                let standard = matches!(element.string("AXSubrole").as_deref(), Some("AXStandardWindow" | "AXDialog" | "AXFloatingWindow" | "AXSystemDialog"));
                if title.is_empty() && !standard {
                    continue;
                }
                let window = WindowRef { key: element.window_number(), pid: owner.pid, app: name.clone(), element: element.clone() };
                if self.require_shared(&window).is_err() || windows.iter().any(|known: &WindowInfo| known.window.key == window.key) {
                    continue;
                }
                windows.push(WindowInfo {
                    window,
                    title: if title.is_empty() { "(untitled)".into() } else { title },
                    local_name: owner.name.clone(),
                    minimized: element.boolean("AXMinimized") == Some(true),
                    active: focused.as_ref() == Some(&element),
                    modal: element.boolean("AXModal") == Some(true),
                });
            }
        }
        windows
    }

    fn active_window(&self) -> Option<isize> {
        self.windows().into_iter().find(|info| info.active).map(|info| info.window.key)
    }

    /// Ventana por `window_id` o por `app` (nombre de la app o parte del título, si solo coincide una).
    fn resolve_window(&self, args: &Value) -> Result<WindowInfo, ToolError> {
        let windows = self.windows();
        if windows.is_empty() && !sys::trusted() {
            return Err(sys::error(-25211));
        }
        if let Some(id) = args["window_id"].as_str() {
            let key = parse_window_id(id).ok_or_else(|| ToolError::new("INVALID_ARGS", format!("Invalid window_id {id}.")))?;
            return windows.into_iter().find(|info| info.window.key == key)
                .ok_or_else(|| ToolError::new("NOT_FOUND", format!("Window {id} is no longer open on this desktop. Use a11y_list_windows.")));
        }
        let Some(app) = args["app"].as_str().map(|app| app.trim().to_lowercase()).filter(|app| !app.is_empty()) else {
            return Err(ToolError::new("INVALID_ARGS", "Pass window_id or app (see a11y_list_windows)."));
        };
        let name = app.strip_suffix(".app").unwrap_or(&app);
        let mut matches: Vec<_> = windows.into_iter().filter(|info| info.is_app(name) || info.title.to_lowercase().contains(name)).collect();
        match matches.len() {
            0 if self.scope.restricted() => Err(ToolError::new("NOT_FOUND", "No shared window matches this app.")),
            0 => {
                let running = sys::window_owners().into_iter().any(|owner| {
                    owner.name.to_lowercase() == name || sys::executable(owner.pid).is_some_and(|path| app_name(&path).to_lowercase() == name)
                });
                Err(if running {
                    ToolError::new("NOT_EXPOSED", format!("{name} is running but has no window on the current desktop: it may be in full screen or in another Space, \
which macOS does not expose. Ask the user to bring it here, or open a window with a11y_launch."))
                } else {
                    ToolError::new("NOT_FOUND", format!("No open window matches {name}. Use a11y_list_windows or a11y_launch."))
                })
            }
            1 => Ok(matches.remove(0)),
            _ => {
                let list = matches.iter().take(8).map(WindowInfo::line).collect::<Vec<_>>().join("\n");
                Err(ToolError::new("AMBIGUOUS", format!("Several windows match {name}; pass window_id:\n{list}")))
            }
        }
    }

    fn window_active(&self, window: &WindowRef) -> bool {
        self.frontmost() == Some(window.pid) && Element::application(window.pid).element("AXFocusedWindow").as_ref() == Some(&window.element)
    }

    /// El elemento releído. Un control desactivado no se toca (la app ignoraría la acción).
    fn usable(&self, target: &Target) -> Result<Raw, ToolError> {
        let raw = self.reader.read(&target.element)?.0;
        if raw.enabled == Some(false) {
            return Err(ToolError::new("DISABLED", if raw.is_menu() {
                "This menu item is disabled. Some apps enable their menus only while they are in front: if the item has a keyboard shortcut, a11y_press can run it; otherwise look for the same action in the window."
            } else {
                "The element is disabled."
            }));
        }
        Ok(raw)
    }

    /// No actuar sobre la ventana que la persona está usando ahora mismo (se espera un poco a
    /// que haga una pausa), ni sobre la que usa otro agente de Trex.
    fn guard(&mut self, window: &WindowRef) -> Result<Front, ToolError> {
        self.require_shared(window)?;
        let deadline = Instant::now() + PAUSE_WAIT;
        while user_active(self.window_active(window), sys::idle_ms()) && Instant::now() < deadline {
            sleep(Duration::from_millis(100));
        }
        let idle = sys::idle_ms();
        if user_active(self.window_active(window), idle) {
            return Err(ToolError::new("USER_ACTIVE", format!(
                "The user kept working in this window for {} s (last input {idle} ms ago). Nothing was done; wait a few seconds with a11y_wait and retry.",
                PAUSE_WAIT.as_secs())));
        }
        self.claim(window.key)?;
        Ok(Front { pid: self.frontmost(), since: Instant::now() })
    }

    fn claim(&mut self, window: isize) -> Result<(), ToolError> {
        self.locks.claim(window).map_err(|owner| ToolError::new("WINDOW_BUSY", format!(
            "Another Trex agent (process {owner}) is working in this window. Nothing was done; use another window or try again in a minute.")))
    }

    /// Tras una acción: si la app se puso al frente por su cuenta y la persona no tocó nada,
    /// el foco vuelve a la app que estaba usando.
    fn focus_note(&self, before: Front) -> String {
        let (Some(previous), Some(now)) = (before.pid, self.frontmost()) else { return String::new() };
        if previous == now || u128::from(sys::idle_ms()) < before.since.elapsed().as_millis() {
            return String::new();
        }
        if Element::application(previous).set_boolean("AXFrontmost", true).is_ok() {
            " Note: the application came to the front by itself; Trex returned the focus to the one the user had.".into()
        } else {
            " Note: the application came to the front by itself.".into()
        }
    }

    /// Las páginas web publican su contenido cuando se les pide: la primera vez se espera un
    /// poco a que esté.
    fn expose(&mut self, window: &WindowRef) {
        if !self.exposed.contains_key(&window.pid) {
            self.expose_chromium(window);
        }
        if !self.awaited.insert(window.key) || chromium(window.pid) {
            return;
        }
        // Una página de WebKit (Safari y muchas apps) es un hueco vacío hasta que su proceso contesta.
        let deadline = Instant::now() + Duration::from_millis(1_500);
        while Instant::now() < deadline {
            let fetch = Fetch { max_depth: 40, max_nodes: 600, all_rows: false, menus: false, deadline };
            let Ok(tree) = self.reader.tree(&window.element, None, fetch) else { return };
            if !tree.raws.iter().any(|raw| blank_page(raw) && raw.parent.is_none_or(|parent| tree.raws[parent].role != "AXList")) {
                return;
            }
            sleep(Duration::from_millis(100));
        }
    }

    /// Chromium y Electron construyen el árbol de sus páginas cuando se enciende su interruptor.
    fn expose_chromium(&mut self, window: &WindowRef) {
        let mut enabled = None;
        if chromium(window.pid) {
            let app = Element::application(window.pid);
            // Electron tiene su propio interruptor; Chrome usa el mismo que los lectores de pantalla.
            for name in ["AXManualAccessibility", "AXEnhancedUserInterface"] {
                if app.boolean(name) == Some(true) {
                    break;
                }
                // Chrome lo enciende y aun así contesta con un error: vale lo que diga después.
                if app.set_boolean(name, true).is_ok() || app.boolean(name) == Some(true) {
                    enabled = Some(name);
                    break;
                }
            }
        }
        self.exposed.insert(window.pid, enabled);
        if enabled.is_some() {
            // Chrome tarda 2 segundos en pasar al modo completo: antes, la página se lee pero no
            // dice qué se puede pulsar, y pulsar no hace nada.
            let deadline = Instant::now() + Duration::from_millis(3_500);
            while Instant::now() < deadline {
                sleep(Duration::from_millis(200));
                let fetch = Fetch { max_depth: 60, max_nodes: 600, all_rows: false, menus: false, deadline };
                if self.reader.tree(&window.element, None, fetch).is_ok_and(|tree| page_acts(&tree.raws)) {
                    break;
                }
            }
        }
    }

    /// La zona en la que un elemento se ve: su ventana, recortada por los paneles que lo contienen.
    fn viewport(&self, element: &Element, window: &WindowRef) -> Option<Rect> {
        let mut visible = window.element.frame()?;
        let mut current = element.element("AXParent");
        let mut page = element.string("AXRole").as_deref() == Some("AXWebArea");
        for _ in 0..60 {
            let Some(item) = current else { break };
            let role = item.string("AXRole").unwrap_or_default();
            match role.as_str() {
                "AXWindow" | "AXApplication" => break,
                // Lo que flota sobre la ventana no está limitado por ella.
                "AXSheet" | "AXPopover" | "AXDrawer" => return item.frame(),
                "AXMenu" | "AXMenuBar" => return None,
                _ if page || role == "AXScrollArea" => {
                    if let Some(frame) = item.frame() {
                        visible = visible.intersect(frame);
                    }
                }
                _ => {}
            }
            page = role == "AXWebArea";
            current = item.element("AXParent");
        }
        Some(visible)
    }

    fn fetch(max_depth: usize, max_nodes: usize) -> Fetch {
        Fetch { max_depth, max_nodes, all_rows: false, menus: false, deadline: Instant::now() + TREE_TIMEOUT }
    }

    fn collect(entries: &mut Vec<Entry>, tree: &Tree, lines: Vec<Line>) {
        entries.extend(lines.into_iter().map(|line| Entry {
            key: line.key, locator_path: line.locator_path, node: line.node, referenced: line.referenced,
            element: tree.elements[line.index].clone(),
            parent: tree.raws[line.index].parent.map(|parent| tree.elements[parent].clone()),
        }));
    }

    /// Recorre una parte de una ventana (sin la raíz).
    fn walk(&self, root: &Element, window: &WindowRef, interactive_only: bool, max_elements: usize, fetch: Fetch) -> Result<Walk, ToolError> {
        let tree = self.reader.tree(root, self.viewport(root, window), fetch)?;
        let (lines, cut) = build(&tree.raws, interactive_only, max_elements, false, false);
        let mut entries = Vec::new();
        Self::collect(&mut entries, &tree, lines);
        Ok(Walk { entries, truncated: cut || tree.truncated })
    }

    /// Recorre una ventana entera y los menús de su app.
    fn walk_window(&mut self, window: &WindowRef, interactive_only: bool, max_elements: usize, fetch: Fetch, menus: Menus) -> Result<Walk, ToolError> {
        self.expose(window);
        let mut walk = self.walk(&window.element, window, interactive_only, max_elements, fetch)?;
        let app = Element::application(window.pid);
        // Un menú abierto puede colgar de la app, y no de la ventana, o de nada.
        let mut extra: Vec<(Element, bool, bool)> = self.open_menus(window).into_iter().filter(|menu| walk.entries.iter().all(|entry| entry.element != *menu))
            .map(|menu| (menu, true, true)).collect();
        if menus != Menus::Open {
            extra.extend(app.element("AXMenuBar").map(|bar| (bar, menus == Menus::Full, false)));
        }
        for (root, full, whole) in extra {
            let left = max_elements.saturating_sub(walk.entries.len());
            let fetch = Fetch { max_depth: 12, max_nodes: 2_500, all_rows: false, menus: full, deadline: Instant::now() + Duration::from_secs(4) };
            let Ok(tree) = self.reader.tree(&root, None, fetch) else { continue };
            let (lines, cut) = build(&tree.raws, interactive_only, left, false, whole);
            walk.truncated |= cut;
            Self::collect(&mut walk.entries, &tree, lines);
        }
        Ok(walk)
    }

    /// Da referencia a lo que tiene acciones y lo convierte en líneas.
    fn render(&mut self, entries: Vec<Entry>, window: &WindowRef, id: u32, base_depth: usize, counter: &mut usize) -> Vec<String> {
        let mut lines = Vec::new();
        for entry in entries {
            *counter += 1;
            let mut node = entry.node;
            node.depth = node.depth.saturating_sub(base_depth);
            if entry.referenced {
                let reference = format!("@s{id}:e{counter}");
                node.reference = Some(reference.clone());
                self.history.remember(&reference, window.clone(), &node, Some(&entry.locator_path));
                self.refs.insert(reference, Target { element: entry.element, parent: entry.parent, window: window.clone() });
            }
            lines.push(format_node(&node));
        }
        lines
    }

    fn title(&self, window: &WindowRef) -> Option<String> {
        window.element.string("AXTitle")
    }

    fn before(&mut self, window: &WindowRef) -> Before {
        let mut before = Before { window: window.clone(), title: None, entries: HashMap::new(), texts: HashMap::new(), windows: HashSet::new() };
        if self.quiet {
            return before;
        }
        for entry in self.walk_window(window, false, 1_500, Self::fetch(25, 4_000), Menus::Open).map(|walk| walk.entries).unwrap_or_default() {
            if entry.referenced {
                before.entries.entry(entry.key).or_default().push_back(Signature::of(&entry.node));
            } else if let Some(name) = static_text(&entry.node) {
                *before.texts.entry(name).or_insert(0) += 1;
            }
        }
        before.windows = self.windows().into_iter().map(|info| info.window.key).collect();
        before.title = self.title(window);
        before
    }

    /// Ventanas que no estaban, con sus elementos (y referencias).
    fn new_windows(&mut self, known: &HashSet<isize>, slot: &mut Option<u32>, counter: &mut usize) -> String {
        let mut text = String::new();
        let fresh: Vec<_> = self.windows().into_iter().filter(|info| !known.contains(&info.window.key)).take(3).collect();
        for info in fresh {
            text.push_str(&format!("\nNew window {}", info.line()));
            let Ok(walk) = self.walk_window(&info.window, true, NEW_WINDOW_LINES, Self::fetch(25, 1_500), Menus::Open) else { continue };
            if walk.entries.is_empty() {
                continue;
            }
            let id = *slot.get_or_insert_with(|| self.begin_snapshot());
            let lines = self.render(walk.entries, &info.window, id, 0, counter);
            text.push_str(&format!(" (snapshot s{id}):\n{}", lines.join("\n")));
        }
        text
    }

    fn changes(&mut self, before: Before, acted: &[Element]) -> String {
        if self.quiet {
            return String::new();
        }
        sleep(Duration::from_millis(250));
        let mut slot = None;
        let mut counter = 0;
        let mut text = String::new();
        let window = before.window.clone();
        if self.windows().iter().any(|info| info.window.key == window.key) {
            let title = self.title(&window);
            let retitled = matches!((&before.title, &title), (Some(old), Some(new)) if old != new);
            if retitled {
                text.push_str(&format!("\nWindow title is now {}.", quote(title.as_deref().unwrap_or(""), 100)));
            }
            if let Ok(walk) = self.walk_window(&window, false, 1_500, Self::fetch(25, 4_000), Menus::Open) {
                let mut remaining = before.entries;
                let mut texts = before.texts;
                let (mut fresh, mut changed, mut shown) = (Vec::new(), Vec::new(), Vec::new());
                let mut new_texts: Vec<String> = Vec::new();
                for entry in walk.entries {
                    if !entry.referenced {
                        if let Some(name) = static_text(&entry.node) {
                            match texts.get_mut(&name) {
                                Some(count) if *count > 0 => *count -= 1,
                                _ if !new_texts.contains(&name) => new_texts.push(name),
                                _ => {}
                            }
                        }
                        continue;
                    }
                    match remaining.get_mut(&entry.key).and_then(VecDeque::pop_front) {
                        None => fresh.push(entry),
                        Some(old) => match change(&old, &Signature::of(&entry.node)) {
                            Change::Changed => changed.push(entry),
                            Change::Shown => shown.push(entry),
                            Change::Same => {}
                        },
                    }
                }
                changed.retain(|entry| !acted.contains(&entry.element));
                let gone: usize = remaining.values().map(VecDeque::len).sum();
                let quiet = fresh.is_empty() && changed.is_empty() && shown.is_empty() && new_texts.is_empty() && gone == 0 && !retitled;
                self.section(&mut text, "New in the window", fresh, CHANGE_LINES, true, &window, &mut slot, &mut counter);
                self.section(&mut text, "Changed", changed, CHANGED_LINES, false, &window, &mut slot, &mut counter);
                self.section(&mut text, "Now visible", shown, CHANGE_LINES, true, &window, &mut slot, &mut counter);
                if !new_texts.is_empty() {
                    text.push_str("\nNew text:");
                    for line in new_texts.iter().take(NEW_TEXT_LINES) {
                        text.push_str(&format!("\n- {}", quote(line, 160)));
                    }
                    if new_texts.len() > NEW_TEXT_LINES {
                        text.push_str(&format!("\n…and {} more (read them with a11y_snapshot format:\"text\").", new_texts.len() - NEW_TEXT_LINES));
                    }
                }
                if quiet {
                    text.push_str("\nNo visible change in the window.");
                }
                if gone > 0 {
                    text.push_str(&format!("\n{gone} elements disappeared."));
                }
            }
        } else {
            text.push_str("\nThe window closed.");
        }
        text + &self.new_windows(&before.windows, &mut slot, &mut counter)
    }

    #[allow(clippy::too_many_arguments)]
    fn section(&mut self, text: &mut String, title: &str, entries: Vec<Entry>, limit: usize, tree: bool, window: &WindowRef, slot: &mut Option<u32>,
        counter: &mut usize) {
        if entries.is_empty() {
            return;
        }
        let total = entries.len();
        let base = if tree { entries.iter().map(|entry| entry.node.depth).min().unwrap_or(0) } else { usize::MAX };
        let id = *slot.get_or_insert_with(|| self.begin_snapshot());
        let lines = self.render(entries.into_iter().take(limit).collect(), window, id, base, counter);
        let more = if total > limit { format!(", first {limit} of {total}") } else { String::new() };
        text.push_str(&format!("\n{title} (snapshot s{id}{more}):\n{}", lines.join("\n")));
    }

    /// Hace una acción con plazo: si la app no vuelve a tiempo (abrió un menú o un diálogo
    /// modal, por ejemplo) se da por pendiente.
    fn act(&self, element: &Element, action: &str) -> Result<Outcome, ToolError> {
        element.timeout(ACTION_TIMEOUT);
        let result = element.perform(action);
        element.timeout(0.0);
        match result {
            Ok(()) => Ok(Outcome::Done),
            Err(sys::CANNOT_COMPLETE) => Ok(Outcome::Pending),
            Err(code) => match sys::error(code) {
                error if error.code == "REFUSED" => Ok(Outcome::Refused),
                error => Err(error),
            },
        }
    }

    /// Espera a que un elemento cumpla algo (hasta `ms`).
    fn settle(&self, element: &Element, ms: u64, done: impl Fn(&Raw) -> bool) -> Option<Raw> {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            let raw = self.reader.read(element).ok().map(|read| read.0);
            if raw.as_ref().is_some_and(&done) || Instant::now() >= deadline {
                return raw;
            }
            sleep(Duration::from_millis(50));
        }
    }

    // --- Lectura -------------------------------------------------------------------

    fn list_windows(&self, args: &Value) -> ToolResult {
        let filter = args["app"].as_str().map(str::to_lowercase).filter(|text| !text.is_empty());
        let windows = self.windows();
        if windows.is_empty() && !sys::trusted() {
            return Err(sys::error(-25211));
        }
        let lines: Vec<String> = windows.iter()
            .filter(|info| filter.as_ref().is_none_or(|text| info.mentions(text)))
            .map(WindowInfo::line)
            .collect();
        Ok(if lines.is_empty() {
            "No matching windows on the current desktop. (Windows in full screen or in another Space are not listed.)".to_owned()
        } else {
            format!("{} windows (id app \"title\" state):\n{}", lines.len(), lines.join("\n"))
        })
    }

    fn snapshot(&mut self, args: &Value) -> ToolResult {
        if args["format"] == "collection" {
            return self.read_collection(args);
        }
        let interactive_only = args["interactive_only"].as_bool().unwrap_or(true);
        let max_depth = args["max_depth"].as_u64().unwrap_or(25).min(60) as usize;
        let max_elements = args["max_elements"].as_u64().unwrap_or(300).clamp(1, 1000) as usize;
        let page = args["format"].as_str() == Some("text");
        let started = Instant::now();
        let fetch = if page { Self::fetch(max_depth, 8_000) } else { Self::fetch(max_depth, (max_elements * 12).clamp(1_500, 8_000)) };
        let (interactive, limit) = if page { (false, 5_000) } else { (interactive_only, max_elements) };
        let (window, header, walk) = if args["root"].is_string() {
            let target = self.target(&json!({"ref_id": args["root"]}))?;
            let walk = self.walk(&target.element, &target.window, interactive, limit, Fetch { menus: true, ..fetch })?;
            (target.window, format!("subtree of {}", args["root"].as_str().unwrap_or("")), walk)
        } else {
            let info = self.resolve_window(args)?;
            let walk = self.walk_window(&info.window, interactive, limit, fetch, if page { Menus::Open } else { Menus::Titles })?;
            let header = format!("window w{:X} {} ({})", info.window.key, quote(&info.title, 100), info.window.app);
            (info.window, header, walk)
        };
        if page {
            return Ok(Self::page(&header, walk, args));
        }
        let id = self.begin_snapshot();
        let (count, truncated) = (walk.entries.len(), walk.truncated);
        let lines = self.render(walk.entries, &window, id, 0, &mut 0);
        let mut text = format!("{header} · snapshot s{id} · {count} elements · {} ms", started.elapsed().as_millis());
        if truncated {
            text.push_str(&format!(" · truncated at {max_elements}: narrow it with root or raise max_elements"));
        }
        if lines.is_empty() {
            text.push_str(if interactive_only {
                "\n(no actionable elements; try interactive_only:false, or the app may not expose accessibility data)"
            } else {
                "\n(empty)"
            });
        } else {
            text.push('\n');
            text.push_str(&lines.join("\n"));
        }
        Ok(text)
    }

    /// El texto de una ventana o de una parte, sin referencias, por páginas de líneas.
    fn page(header: &str, walk: Walk, args: &Value) -> String {
        let limit = args["max_elements"].as_u64().unwrap_or(300).clamp(1, 1000) as usize;
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let mut text: Vec<String> = Vec::new();
        for entry in &walk.entries {
            let node = &entry.node;
            // Su nombre es el texto que llevan dentro, que ya sale por su cuenta.
            let name = if matches!(node.role, "row" | "treeitem" | "dataitem") { "" } else { node.name.trim() };
            let value = node.value.as_deref().map(str::trim).filter(|value| !value.is_empty() && *value != name && !value.contains("://"));
            let piece = match (name.is_empty(), value) {
                (false, Some(value)) => format!("{name}: {value}"),
                (false, None) => name.to_owned(),
                (true, Some(value)) => value.to_owned(),
                (true, None) => continue,
            };
            for line in lines(&piece).lines().map(str::trim).filter(|line| !line.is_empty()) {
                if text.last().is_none_or(|last| last != line) {
                    text.push(line.to_owned());
                }
            }
        }
        let total = text.len();
        let from = offset.min(total);
        let to = (from + limit).min(total);
        let mut result = format!("{header} · text · lines {}-{to} of {total}", from + usize::from(to > from));
        if walk.truncated {
            result.push_str(" · the window has more elements than were read: narrow it with root");
        }
        if to < total {
            result.push_str(&format!(" · more with offset={to}"));
        }
        result.push('\n');
        result.push_str(&text[from..to].join("\n"));
        result
    }

    /// Una página de una tabla, una lista o un árbol.
    fn read_collection(&mut self, args: &Value) -> ToolResult {
        let target = self.target(&json!({"ref_id": args["root"]}))?;
        let described = self.describe_now(&target)?;
        let role = described.node.role;
        if !super::collection_role(role) {
            return Err(ToolError::new("INVALID_ARGS", "Use root with a table, grid, list or tree ref."));
        }
        // Una tabla con miles de filas: solo se leen las de la página pedida.
        let rows = target.element.count("AXRows");
        let columns = target.element.count("AXColumns");
        if rows > 0 && columns > 0 && role == "table" {
            return self.read_grid(&target, role, rows as i32, columns as i32, args);
        }
        let walk = self.walk(&target.element, &target.window, false, 5_000, Fetch { all_rows: true, ..Self::fetch(40, 8_000) })?;
        let nodes: Vec<_> = walk.entries.iter().map(|entry| entry.node.clone()).collect();
        let id = self.begin_snapshot();
        super::collection_page(&nodes, role, args, walk.truncated, |index| {
            let entry = &walk.entries[index];
            let reference = format!("@s{id}:e{}", index + 1);
            self.history.remember(&reference, target.window.clone(), &entry.node, None);
            self.refs.insert(reference.clone(), Target { element: entry.element.clone(), parent: entry.parent.clone(), window: target.window.clone() });
            reference
        })
    }

    fn read_grid(&mut self, target: &Target, role: &str, rows: i32, columns: i32, args: &Value) -> ToolResult {
        let (first, end) = super::grid_columns(args, columns);
        let id = self.begin_snapshot();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut next = 0;
        let mut item = |engine: &mut Self, element: Element, parent: Element| {
            if Instant::now() >= deadline {
                return Value::Null;
            }
            let entry = Target { element, parent: Some(parent), window: target.window.clone() };
            let Ok(described) = engine.describe_now(&entry) else { return Value::Null };
            next += 1;
            let reference = format!("@s{id}:e{next}");
            engine.history.remember(&reference, target.window.clone(), &described.node, None);
            engine.refs.insert(reference.clone(), entry);
            super::collection_item(&described.node, reference)
        };
        let titles = target.element.element("AXHeader").map(|header| header.elements("AXChildren")).unwrap_or_default();
        let headers = (first..end).map(|column| titles.get(column as usize).cloned().map_or(Value::Null, |title| item(self, title, target.element.clone()))).collect();
        let mut current: Option<(i32, Element, Vec<Element>)> = None;
        super::grid_page(role, rows, columns, args, headers, |row, column| {
            if current.as_ref().is_none_or(|(known, ..)| *known != row) {
                let element = target.element.slice("AXRows", row as usize, 1).into_iter().next()?;
                let cells = element.elements("AXChildren");
                current = Some((row, element, cells));
            }
            let (_, element, cells) = current.as_ref()?;
            let cell = cells.get(column as usize)?.clone();
            let parent = element.clone();
            Some(item(self, cell, parent))
        })
    }

    /// Elementos de una ventana que coinciden con un rol y/o un nombre.
    fn matches(&mut self, args: &Value) -> Result<(WindowInfo, Vec<Entry>), ToolError> {
        let info = self.resolve_window(args)?;
        let role = args["role"].as_str().map(str::to_lowercase).filter(|text| !text.is_empty());
        let name = args["name"].as_str().map(str::to_lowercase).filter(|text| !text.is_empty());
        // Buscar por nombre incluye las entradas de los menús («Guardar como…»).
        let menus = if role.as_deref().is_none_or(|role| role == "menuitem") { Menus::Full } else { Menus::Open };
        let fetch = Fetch { all_rows: true, ..Self::fetch(40, 8_000) };
        let walk = self.walk_window(&info.window, false, 5_000, fetch, menus)?;
        let found = walk.entries.into_iter().filter(|entry| {
            role.as_ref().is_none_or(|role| entry.node.role == role) && name.as_ref().is_none_or(|name| entry.node.name.to_lowercase().contains(name))
        }).collect();
        Ok((info, found))
    }

    fn recovery_entries(&mut self, locator: &super::Locator<WindowRef>) -> Result<(Vec<Entry>, &'static str), ToolError> {
        let window = locator.window.key;
        let info = self.resolve_window(&json!({"window_id": format!("w{window:X}")}))?;
        if info.window.pid != locator.window.pid {
            return Err(ToolError::new("STALE_REF", "The original window has closed."));
        }
        let menus = if locator.role == "menuitem" { Menus::Full } else { Menus::Open };
        let walk = self.walk_window(&info.window, false, 5_000, Self::fetch(60, 8_000), menus)?;
        let candidates = walk.entries.into_iter().filter(|entry| locator.matches(&entry.node));
        super::recovery_candidates(candidates, locator.path.as_deref(), |entry| &entry.locator_path, walk.truncated)
    }

    fn recover_ref(&mut self, locator: super::Locator<WindowRef>) -> ToolResult {
        let window = locator.window.key;
        let (mut entries, notice) = self.recovery_entries(&locator)?;
        for entry in &mut entries {
            entry.referenced = true;
        }
        let id = self.begin_snapshot();
        let contexts = super::recovery_contexts(&entries, notice, |entry| &entry.locator_path);
        let lines = self.render(entries, &locator.window, id, 0, &mut 0);
        super::recovery_report(notice, window, lines, contexts)
    }

    fn find(&mut self, args: &Value) -> ToolResult {
        if let Some(locator) = self.history.get(args)?.cloned() {
            return self.recover_ref(locator);
        }
        if args["role"].as_str().unwrap_or("").is_empty() && args["name"].as_str().unwrap_or("").is_empty() {
            return Err(ToolError::new("INVALID_ARGS", "Pass role and/or name."));
        }
        let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize;
        let (info, found) = self.matches(args)?;
        let total = found.len();
        let id = self.begin_snapshot();
        let entries: Vec<Entry> = found.into_iter().take(limit).map(|mut entry| {
            entry.node.depth = 0;
            entry.referenced = true;
            entry
        }).collect();
        let lines = self.render(entries, &info.window, id, 0, &mut 0);
        Ok(format!("find s{id} in w{:X} · {total} matches{}\n{}", info.window.key,
            if total > limit { format!(", first {limit}") } else { String::new() },
            if lines.is_empty() { "(none)".into() } else { lines.join("\n") }))
    }

    /// Un elemento leído de nuevo, como en el árbol.
    fn describe_now(&self, target: &Target) -> Result<Described, ToolError> {
        // Basta con lo más cercano: su nombre puede estar en el texto que contiene.
        let fetch = Fetch { max_depth: 4, max_nodes: 40, all_rows: false, menus: true, deadline: Instant::now() + Duration::from_secs(3) };
        let tree = self.reader.tree(&target.element, self.viewport(&target.element, &target.window), fetch)?;
        if tree.raws.is_empty() {
            return Err(ToolError::new("STALE_REF", "The element is hidden now. Take a new snapshot."));
        }
        let parent = target.parent.as_ref().map(|parent| Raw { role: parent.string("AXRole").unwrap_or_default(), ..Raw::default() });
        Ok(describe(&tree.raws, 0, parent.as_ref()))
    }

    fn get(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let property = args["property"].as_str().unwrap_or("all");
        let described = self.describe_now(&target)?;
        let mut node = described.node;
        if node.states.contains(&"password") && matches!(property, "value" | "text") {
            return Err(ToolError::new("PASSWORD", "Trex never reads password fields."));
        }
        match property {
            "value" => node.value.ok_or_else(|| ToolError::new("NO_VALUE", "The element has no value.")),
            "text" => {
                if let Some(value) = node.value.filter(|value| !value.is_empty()) {
                    return Ok(value);
                }
                // Un contenedor (una página, una fila): el texto de lo que tiene dentro.
                let walk = self.walk(&target.element, &target.window, false, 5_000, Self::fetch(40, 8_000))?;
                let mut pieces: Vec<String> = Vec::new();
                for entry in walk.entries.iter().filter(|entry| !matches!(entry.node.role, "row" | "treeitem" | "dataitem")) {
                    let name = entry.node.name.trim();
                    if !name.is_empty() && pieces.last().is_none_or(|last| last != name) {
                        pieces.push(name.to_owned());
                    }
                }
                Ok(if pieces.is_empty() { node.name } else { clip(pieces.join("\n")) })
            }
            "name" => Ok(node.name),
            "bounds" => target.element.frame()
                .map(|frame| format!("x={:.0} y={:.0} width={:.0} height={:.0} (screen points)", frame.x, frame.y, frame.width, frame.height))
                .ok_or_else(|| ToolError::new("NO_VALUE", "The element has no position on screen.")),
            "states" => Ok(if node.states.is_empty() { "enabled".into() } else { node.states.join(" ") }),
            "all" => {
                node.reference = args["ref_id"].as_str().map(str::to_owned);
                Ok(format_node(&node))
            }
            other => Err(ToolError::new("INVALID_ARGS", format!("Unknown property {other}."))),
        }
    }

    fn wait_node(&self, target: &Target, condition: super::WaitFor<'_>) -> Result<Node, ToolError> {
        self.require_shared(&target.window)?;
        let mut node = self.describe_now(target)?.node;
        if node.value.is_none() && matches!(condition, super::WaitFor::Value(_) | super::WaitFor::ValueChanged) && !node.states.contains(&"password") {
            // En el árbol no se repite un valor vacío o igual al nombre; aquí sí cuenta.
            node.value = self.reader.read(&target.element)?.0.text();
        }
        Ok(node)
    }

    fn wait(&mut self, args: &Value, cancel: &AtomicBool) -> ToolResult {
        if let Some(condition) = super::WaitFor::from_args(args)? {
            let reference = args["ref_id"].as_str().unwrap_or_default();
            let locator = self.history.locator(reference).cloned();
            let mut target = match self.target(args) {
                Ok(target) => Some(target),
                Err(error) if error.code == "STALE_REF" && locator.is_some() => None,
                Err(error) => return Err(error),
            };
            let mut replacement = None;
            let outcome = condition.wait(args, cancel, || {
                if let Some(current) = &target {
                    match self.wait_node(current, condition) {
                        Ok(node) => return Ok(Some(node)),
                        Err(error) if error.code == "STALE_REF" && locator.is_some() => target = None,
                        Err(error) => return Err(error),
                    }
                }
                let locator = locator.as_ref().expect("retry requires a locator");
                let Some(entry) = super::unique_replacement(self.recovery_entries(locator))? else { return Ok(None) };
                let found = Target { element: entry.element, parent: entry.parent, window: locator.window.clone() };
                match self.wait_node(&found, condition) {
                    Ok(node) => {
                        replacement = Some((entry.locator_path, entry.node));
                        target = Some(found);
                        Ok(Some(node))
                    }
                    Err(error) if error.code == "STALE_REF" => Ok(None),
                    Err(error) => Err(error),
                }
            })?;
            if let (Some((path, node)), Some(target)) = (replacement, target) {
                let id = self.begin_snapshot();
                let fresh = format!("@s{id}:e1");
                self.history.remember(&fresh, target.window.clone(), &node, Some(&path));
                self.refs.insert(fresh.clone(), target);
                return Ok(format!("Condition met for {fresh} (recovered replacement)."));
            }
            return Ok(outcome);
        }
        if let Some(ms) = args["ms"].as_u64() {
            let ms = ms.min(10_000);
            let deadline = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < deadline {
                if cancel.load(Ordering::SeqCst) {
                    return Err(ToolError::new("CANCELLED", "Cancelled."));
                }
                sleep(Duration::from_millis(50).min(deadline.saturating_duration_since(Instant::now())));
            }
            return Ok(format!("Waited {ms} ms."));
        }
        let timeout = Duration::from_millis(args["timeout_ms"].as_u64().unwrap_or(5_000).min(15_000));
        let gone = args["gone"].as_bool().unwrap_or(false);
        let element = args["role"].is_string() || args["name"].is_string();
        if !element && !args["window_id"].is_string() && !args["app"].is_string() {
            return Err(ToolError::new("INVALID_ARGS", "Pass ms, or a window (window_id/app) with optional role/name."));
        }
        let absent = |error: &ToolError| matches!(error.code, "NOT_FOUND" | "NOT_EXPOSED");
        let deadline = Instant::now() + timeout;
        loop {
            let present = if element {
                match self.matches(args) {
                    Ok((_, found)) => !found.is_empty(),
                    Err(error) if absent(&error) => false,
                    Err(error) => return Err(error),
                }
            } else {
                match self.resolve_window(args) {
                    Ok(_) => true,
                    Err(error) if absent(&error) => false,
                    Err(error) => return Err(error),
                }
            };
            if present != gone {
                return if element && !gone { self.find(args) } else { Ok(if gone { "It is gone.".into() } else { "The window is open.".into() }) };
            }
            if Instant::now() >= deadline {
                return Err(ToolError::new("TIMEOUT", format!("Still {} after {} ms.", if gone { "present" } else { "absent" }, timeout.as_millis())));
            }
            if cancel.load(Ordering::SeqCst) {
                return Err(ToolError::new("CANCELLED", "Cancelled."));
            }
            sleep(Duration::from_millis(300));
        }
    }

    fn status(&mut self, args: &Value) -> ToolResult {
        if args.get("window_id").is_some() || args.get("app").is_some() {
            let info = self.resolve_window(args)?;
            self.expose(&info.window);
            let tree = self.reader.tree(&info.window.element, info.window.element.frame(), Self::fetch(12, 301))?;
            let (found, cut) = build(&tree.raws, false, 300, true, false);
            let label = format!("Diagnostic for window w{:X} {} ({})", info.window.key, quote(&info.title, 100), info.window.app);
            return Ok(super::window_diagnostics(label, found.into_iter().map(|line| line.node), tree.truncated || cut));
        }
        let active = self.active_window().map_or("none".to_owned(), |key| format!("w{key:X}"));
        Ok(format!(
            "engine: trex (macOS Accessibility)\npermission: {}\nactions keep the user's focus: yes (if an app comes to the front by itself, Trex returns the focus)\n\
keyboard shortcuts: {}\nuser last input: {} ms ago\nforeground window: {active}\nlive refs: {}\n\
limits: no on-screen highlight; windows in full screen or in another Space are not visible",
            if sys::trusted() { "granted" } else { "missing (System Settings, Privacy & Security, Accessibility)" },
            if self.keyboard { "allowed (a11y_press)" } else { "disabled in Trex settings" },
            sys::idle_ms(), self.refs.len()
        ))
    }

    // --- Acciones ------------------------------------------------------------------

    fn click(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let raw = self.usable(&target)?;
        let described = self.describe_now(&target)?;
        if raw.is_menu() && described.node.actions.contains(&"expand") {
            return self.open_menu(&target, &described.node.name);
        }
        let action = click_action(&raw);
        let selectable = described.node.actions.contains(&"select");
        let Some(action) = action.or_else(|| opens(&raw, selectable).then_some("AXOpen")) else {
            if selectable {
                return self.select(&json!({"ref_id": args["ref_id"]}));
            }
            return Err(ToolError::new("NOT_ACTIONABLE", "The element cannot be activated semantically."));
        };
        let front = self.guard(&target.window)?;
        let seen = self.before(&target.window);
        let head = match self.act(&target.element, action)? {
            Outcome::Done => format!("Clicked ({action})."),
            Outcome::Refused => return Err(ToolError::new("NOT_ACTIONABLE", "The application refused the action.")),
            Outcome::Pending => "Clicked; the application is still handling it (for example, a menu or a modal dialog opened).".into(),
        };
        let mut changes = self.changes(seen, &[target.element.clone()]);
        if described.node.states.contains(&"offscreen") && changes.contains("No visible change in the window.") {
            changes.push_str("\nThe element is off screen (hidden or scrolled away) and the app did not react; many apps ignore hidden controls. \
Bring it into view with a11y_scroll_to (or a11y_scroll) and click it again.");
        }
        Ok(format!("{head}{}{changes}", self.focus_note(front)))
    }

    fn right_click(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let raw = self.usable(&target)?;
        let shows = |element: &Element| element.actions().iter().any(|action| action == "AXShowMenu");
        // El menú de una fila lo abre su celda o lo que hay dentro.
        let element = if raw.can("AXShowMenu") {
            Some(target.element.clone())
        } else if raw.role == "AXRow" {
            let cells = target.element.elements("AXChildren");
            let inside: Vec<Element> = cells.iter().take(3).flat_map(|cell| cell.elements("AXChildren")).take(8).collect();
            cells.into_iter().take(3).chain(inside).find(shows)
        } else {
            None
        };
        let Some(element) = element else {
            return Err(ToolError::new("NOT_SUPPORTED", "This element has no context-menu action."));
        };
        let front = self.guard(&target.window)?;
        let seen = self.before(&target.window);
        // La app no contesta hasta que el menú se cierra: «pendiente» es lo normal.
        if let Outcome::Refused = self.act(&element, "AXShowMenu")? {
            return Err(ToolError::new("NOT_SUPPORTED", "The application refused to open the context menu."));
        }
        let changes = self.changes(seen, &[target.element.clone()]);
        let head = if changes.contains("menuitem") {
            "Context menu opened; click one of its items, or close it with a11y_expand collapse:true on the menu."
        } else {
            "Context menu requested; the application may still be opening it."
        };
        Ok(format!("{head}{}{changes}", self.focus_note(front)))
    }

    /// Lee un menú (de la barra o un submenú) sin abrirlo en pantalla.
    fn open_menu(&mut self, target: &Target, name: &str) -> ToolResult {
        // La entrada, su menú, sus elementos y si alguno tiene a su vez un submenú.
        let fetch = Fetch { max_depth: 4, max_nodes: 2_000, all_rows: false, menus: true, deadline: Instant::now() + Duration::from_secs(5) };
        let tree = self.reader.tree(&target.element, None, fetch)?;
        let items: Vec<usize> = tree.raws[0].kids.iter().filter(|menu| tree.raws[**menu].role == "AXMenu").flat_map(|menu| tree.raws[*menu].kids.clone()).collect();
        let mut entries = Vec::new();
        for index in items {
            let parent = tree.raws[index].parent;
            let Described { node, referenced } = describe(&tree.raws, index, parent.map(|parent| &tree.raws[parent]));
            if node.name.trim().is_empty() {
                continue;
            }
            let path = super::locator_path(&super::locator_path("", "menuitem", name), "menu", "");
            entries.push(Entry { key: String::new(), locator_path: super::locator_path(&path, node.role, &node.name), node, referenced,
                element: tree.elements[index].clone(), parent: parent.map(|parent| tree.elements[parent].clone()) });
        }
        if entries.is_empty() {
            return Err(ToolError::new("NOT_SUPPORTED", "The application exposes no items in this menu until it is opened on screen."));
        }
        let id = self.begin_snapshot();
        let lines = self.render(entries, &target.window, id, 0, &mut 0);
        Ok(format!("Menu {} read without opening it on screen; click an item by its ref (snapshot s{id}):\n{}", quote(name, 80), lines.join("\n")))
    }

    /// Cierra el menú abierto de un control, si lo hay.
    fn close_menu(&self, target: &Target) -> bool {
        self.open_popup(target).is_some_and(|menu| !matches!(self.act(&menu, "AXCancel"), Ok(Outcome::Refused) | Err(_)))
    }

    /// El menú que un control tiene abierto en pantalla.
    fn open_popup(&self, target: &Target) -> Option<Element> {
        // Chrome cuelga del control una copia del menú que no se puede usar: antes va el de pantalla.
        self.open_menus(&target.window).into_iter().next().or_else(|| menus_of(&target.element).into_iter().next())
    }

    /// Los menús abiertos de una app que no están dentro de su ventana.
    fn open_menus(&self, window: &WindowRef) -> Vec<Element> {
        let mut menus = menus_of(&Element::application(window.pid));
        for menu in sys::floating_menus(window.pid) {
            // Los de la barra de menús los abrió la persona.
            let parent = menu.element("AXParent").and_then(|parent| parent.string("AXRole"));
            if !menus.contains(&menu) && !matches!(parent.as_deref(), Some("AXMenuBarItem" | "AXMenuItem")) {
                menus.push(menu);
            }
        }
        menus
    }

    fn write_value(&mut self, args: &Value, append: bool) -> ToolResult {
        let target = self.target(args)?;
        let raw = self.usable(&target)?;
        let wanted = args["value"].as_str().ok_or_else(|| ToolError::new("INVALID_ARGS", "value is required."))?.to_owned();
        let node = self.describe_now(&target)?.node;
        if node.states.contains(&"password") {
            return Err(ToolError::new("PASSWORD", "Trex never writes into password fields; ask the user to do it."));
        }
        if matches!(node.role, "slider" | "spinner") {
            let number: f64 = wanted.trim().parse().map_err(|_| ToolError::new("INVALID_ARGS", "This element takes a number."))?;
            return self.write_number(&target, &raw, number);
        }
        if !raw.writable {
            return Err(match raw.role.as_str() {
                "AXTextArea" => ToolError::new("READ_ONLY", "The field is read-only."),
                "AXTextField" | "AXComboBox" | "AXDateTimeArea" => ToolError::new("KEYBOARD_ONLY",
                    "This field only accepts real keystrokes; Trex never types with the user's keyboard. Explain it or ask the user."),
                _ => ToolError::new("NOT_EDITABLE", "The element has no editable value."),
            });
        }
        let read = |element: &Element| element.string("AXValue").map(|text| lines(&text)).unwrap_or_default();
        let old = read(&target.element);
        let expected = if append { old.clone() + &wanted } else { wanted.clone() };
        let front = self.guard(&target.window)?;
        let seen = self.before(&target.window);
        let focused = self.focus_field(&target)?;
        // Añadir al final con el cursor conserva el formato de lo que ya había.
        let inserted = append && target.element.settable("AXSelectedText") && target.element.set_caret(old.encode_utf16().count()).is_ok()
            && target.element.set_string("AXSelectedText", &wanted).is_ok() && {
                sleep(Duration::from_millis(80));
                read(&target.element) == lines(&expected)
            };
        let put = || match target.element.set_string("AXValue", &expected).map_err(sys::error) {
            Err(error) if error.code == "REFUSED" => Err(ToolError::new("NOT_KEPT", "The application refused the text.")),
            result => result,
        };
        // Releer un poco después: algunos controles aceptan el valor y luego lo descartan.
        let settled = || {
            sleep(Duration::from_millis(150));
            read(&target.element)
        };
        if !inserted {
            put()?;
        }
        let actual = settled();
        if obscured(&actual) && !obscured(&expected) {
            // Era un campo de contraseña sin marcar: se deshace lo escrito.
            let _ = target.element.set_string("AXValue", &old);
            return Err(ToolError::new("PASSWORD", "This turned out to be a password field; Trex removed what it wrote. Ask the user to fill it."));
        }
        if actual == lines(&expected) {
            // En la celda de una tabla, Intro guarda; en un campo suelto podría enviar un formulario.
            if focused && raw.can("AXConfirm") && !target.element.in_page() && target.parent.as_ref().is_some_and(|parent| parent.string("AXRole").as_deref() == Some("AXCell")) {
                self.act(&target.element, "AXConfirm")?;
            }
            let doubt = if focused { "" } else { " The field did not take the focus, so the application may not have noticed the new text: check the result before relying on it." };
            let changes = self.changes(seen, &[target.element.clone()]);
            Ok(format!("Value verified: {}.{doubt}{}{changes}", quote(&actual, 200), self.focus_note(front)))
        } else {
            Err(ToolError::new("NOT_KEPT", format!(
                "The control accepted the value but now reports {}; the application did not keep it. Do not claim it was written.", quote(&actual, 200))))
        }
    }

    /// Da a un campo el foco de su ventana, sin traerla al frente. Sin él, AppKit cambia el
    /// texto y no avisa a la app (un buscador no busca, una celda no se guarda), y una página
    /// de WebKit lo escribe en el campo que sí lo tiene. Devuelve si lo tomó.
    fn focus_field(&self, target: &Target) -> Result<bool, ToolError> {
        let focused = || target.element.boolean("AXFocused") == Some(true);
        if focused() {
            return Ok(true);
        }
        let asked = target.element.set_boolean("AXFocused", true).is_ok();
        let deadline = Instant::now() + Duration::from_millis(600);
        while asked && Instant::now() < deadline {
            sleep(Duration::from_millis(40));
            if focused() {
                return Ok(true);
            }
        }
        if !target.element.in_page() || chromium(target.window.pid) {
            return Ok(false);
        }
        Err(ToolError::new("NOT_KEPT", "The page did not give the focus to this field, so nothing was written."))
    }

    /// Un deslizador o un contador: se escribe su número o, si no se deja, se avanza paso a paso.
    fn write_number(&mut self, target: &Target, raw: &Raw, number: f64) -> ToolResult {
        if raw.range.is_some_and(|(min, max)| max > min && !(min..=max).contains(&number)) {
            let (min, max) = raw.range.unwrap_or_default();
            return Err(ToolError::new("INVALID_ARGS", format!("The value must be between {min} and {max}.")));
        }
        let front = self.guard(&target.window)?;
        let read = |element: &Element| element.number("AXValue").or_else(|| element.string("AXValue").and_then(|text| text.trim().replace(',', ".").parse().ok()));
        if raw.writable {
            let _ = target.element.set_number("AXValue", number);
            sleep(Duration::from_millis(150));
        }
        let mut actual = read(&target.element);
        let close = |value: Option<f64>| value.is_some_and(|value| (value - number).abs() < 1e-6);
        for _ in 0..200 {
            let Some(value) = actual.filter(|_| !close(actual)) else { break };
            let action = if value < number { "AXIncrement" } else { "AXDecrement" };
            if !raw.can(action) || !matches!(self.act(&target.element, action)?, Outcome::Done) {
                break;
            }
            let next = read(&target.element);
            // Se pasó o no se mueve: ese número no está entre sus pasos.
            if next == Some(value) || next.is_some_and(|next| (next < number) != (value < number) && !close(Some(next))) {
                actual = next;
                break;
            }
            actual = next;
        }
        match actual {
            Some(value) if close(actual) => Ok(format!("Value set and verified: {value}.{}", self.focus_note(front))),
            Some(value) => Err(ToolError::new("NOT_KEPT", format!("The control now reports {value} instead of {number}."))),
            None => Err(ToolError::new("UNCERTAIN", "The control does not report its value. Take a snapshot.")),
        }
    }

    fn toggle(&mut self, args: &Value, wanted: Option<bool>) -> ToolResult {
        let target = self.target(args)?;
        let raw = self.usable(&target)?;
        let role = role_name(&raw, None);
        if !checkable(&raw, role) || click_action(&raw).is_none() {
            return Err(ToolError::new("NOT_TOGGLEABLE", "The element is not a checkbox or switch."));
        }
        let label = |value: Option<u8>| match value { Some(2) => "mixed", Some(1) => "checked", _ => "unchecked" };
        let start = raw.check();
        let goal = wanted.map(u8::from);
        if goal.is_some() && start == goal {
            return Ok(format!("Already {}; nothing changed.", label(start)));
        }
        let front = self.guard(&target.window)?;
        let seen = self.before(&target.window);
        let reached = |raw: &Raw| match goal { Some(goal) => raw.check() == Some(goal), None => raw.check() != start };
        let mut after = None;
        // Una casilla de tres estados puede necesitar una segunda vuelta.
        for _ in 0..2 {
            if let Outcome::Refused = self.act(&target.element, click_action(&raw).unwrap_or("AXPress"))? {
                return Err(ToolError::new("NOT_KEPT", "The application refused the action."));
            }
            after = self.settle(&target.element, 700, reached);
            if after.as_ref().is_none_or(reached) {
                break;
            }
        }
        let after = after.ok_or_else(|| ToolError::new("UNCERTAIN", "Could not read the control after the action. Take a snapshot."))?;
        if !reached(&after) {
            return Err(ToolError::new("NOT_KEPT", format!("The control is still {}.", label(after.check()))));
        }
        let changes = self.changes(seen, &[target.element.clone()]);
        Ok(format!("Now {} (verified).{}{changes}", label(after.check()), self.focus_note(front)))
    }

    fn expand(&mut self, args: &Value, expand: bool) -> ToolResult {
        let target = self.target(args)?;
        let raw = self.usable(&target)?;
        let node = self.describe_now(&target)?.node;
        if raw.is_menu() {
            if expand && raw.role != "AXMenu" {
                return self.open_menu(&target, &node.name);
            }
            if raw.role == "AXMenu" && !expand {
                return match self.act(&target.element, "AXCancel")? {
                    Outcome::Refused => Err(ToolError::new("NOT_KEPT", "The application refused to close the menu.")),
                    _ => Ok("Menu closed.".into()),
                };
            }
            return Ok("Already collapsed; menus are read without opening them on screen.".into());
        }
        // Estos abren un menú del sistema: lo que cuenta es si el menú está abierto.
        let menu_button = matches!(raw.role.as_str(), "AXPopUpButton" | "AXMenuButton");
        let state = if node.states.contains(&"expanded") { Some(true) } else if node.states.contains(&"collapsed") { Some(false) } else { None };
        if state.is_none() && !menu_button && raw.role != "AXComboBox" {
            return Err(ToolError::new("NOT_EXPANDABLE", "The element cannot be expanded or collapsed."));
        }
        if state == Some(expand) && !(menu_button && !expand) {
            return Ok(format!("Already {}; nothing changed.", if expand { "expanded" } else { "collapsed" }));
        }
        let front = self.guard(&target.window)?;
        let word = if expand { "Expanded" } else { "Collapsed" };
        if menu_button || state.is_none() {
            if !expand {
                return Ok(if self.close_menu(&target) { "Menu closed.".into() } else { "It was not open; nothing changed.".into() });
            }
            // Un cuadro combinado se despliega con el botón que lleva dentro.
            let inner = || target.element.elements("AXChildren").into_iter().find(|child| child.string("AXRole").as_deref() == Some("AXButton"));
            let (element, action) = click_action(&raw).or_else(|| raw.can("AXShowMenu").then_some("AXShowMenu")).map(|action| (target.element.clone(), action))
                .or_else(|| inner().map(|button| (button, "AXPress")))
                .ok_or_else(|| ToolError::new("NOT_EXPANDABLE", "The element has no action to expand it."))?;
            let seen = self.before(&target.window);
            if let Outcome::Refused = self.act(&element, action)? {
                return Err(ToolError::new("NOT_KEPT", "The application refused the action."));
            }
            let changes = self.changes(seen, &[target.element.clone()]);
            return Ok(format!("Expand requested; click one of its options, or close it with collapse:true.{}{changes}", self.focus_note(front)));
        }
        let seen = self.before(&target.window);
        let attribute = if raw.role == "AXRow" { "AXDisclosing" } else { "AXExpanded" };
        if !(target.element.settable(attribute) && target.element.set_boolean(attribute, expand).is_ok()) {
            let triangle = target.element.elements("AXChildren").into_iter().flat_map(|child| std::iter::once(child.clone()).chain(child.elements("AXChildren")).collect::<Vec<_>>())
                .find(|child| child.string("AXRole").as_deref() == Some("AXDisclosureTriangle"));
            let (element, action) = match (click_action(&raw), triangle) {
                (Some(action), _) => (target.element.clone(), action),
                (None, Some(triangle)) => (triangle, "AXPress"),
                (None, None) => return Err(ToolError::new("NOT_EXPANDABLE", "The element has no action to expand or collapse it.")),
            };
            if let Outcome::Refused = self.act(&element, action)? {
                return Err(ToolError::new("NOT_KEPT", "The application refused the action."));
            }
        }
        let open = |raw: &Raw| if raw.role == "AXDisclosureTriangle" { raw.check() == Some(1) } else { raw.expanded == Some(true) };
        if self.settle(&target.element, 700, |raw| open(raw) == expand).is_some_and(|raw| open(&raw) == expand) {
            let changes = self.changes(seen, &[target.element.clone()]);
            Ok(format!("{word} (verified).{}{changes}", self.focus_note(front)))
        } else {
            Err(ToolError::new("NOT_KEPT", "The element did not change state."))
        }
    }

    /// Elige un elemento de una lista, una tabla o un grupo, y comprueba que quedó elegido.
    fn select_item(&self, element: &Element, parent: Option<&Element>) -> Result<(), ToolError> {
        let (raw, _) = self.reader.read(element)?;
        let chosen = |raw: &Raw| raw.selected == Some(true) || (raw.role == "AXRadioButton" && raw.check() == Some(1));
        if chosen(&raw) {
            return Ok(());
        }
        if raw.role == "AXRadioButton" {
            self.act(element, "AXPress")?;
            return if self.settle(element, 800, chosen).is_some_and(|raw| chosen(&raw)) { Ok(()) } else { Err(ToolError::new("NOT_KEPT", "The item is not selected.")) };
        }
        // Por el contenedor queda solo esta; marcar la fila podría sumarla a las ya elegidas.
        let container = parent.cloned().or_else(|| element.element("AXParent"));
        let attribute = if raw.role == "AXRow" { "AXSelectedRows" } else { "AXSelectedChildren" };
        let mut tried = false;
        if let Some(container) = container.filter(|container| container.settable(attribute)) {
            tried = container.set_elements(attribute, std::slice::from_ref(element)).is_ok();
        }
        if tried && self.settle(element, 500, chosen).is_some_and(|raw| chosen(&raw)) {
            return Ok(());
        }
        // En una colección (los iconos del Finder) se elige el hueco que contiene el icono.
        let mut slot = element.element("AXParent");
        for _ in 0..4 {
            let Some(item) = slot.filter(|_| raw.role == "AXImage") else { break };
            let holder = item.element("AXParent");
            let collection = std::iter::successors(holder.clone(), |parent| parent.element("AXParent")).take(2).find(|parent| parent.settable(attribute));
            if collection.is_some_and(|collection| collection.set_elements(attribute, std::slice::from_ref(&item)).is_ok()) {
                tried = true;
                if self.settle(element, 500, chosen).is_some_and(|raw| chosen(&raw)) {
                    return Ok(());
                }
            }
            slot = holder.filter(|holder| holder.string("AXRole").as_deref() != Some("AXList"));
        }
        if element.settable("AXSelected") {
            tried |= element.set_boolean("AXSelected", true).is_ok();
        } else if let Some(action) = click_action(&raw) {
            tried |= !matches!(self.act(element, action)?, Outcome::Refused);
        }
        if !tried {
            return Err(ToolError::new("NOT_SELECTABLE", "The element is not a selectable item; pass value to pick an option inside it."));
        }
        if self.settle(element, 700, chosen).is_some_and(|raw| chosen(&raw)) { Ok(()) } else { Err(ToolError::new("NOT_KEPT", "The item is not selected.")) }
    }

    fn select(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let raw = self.usable(&target)?;
        let Some(wanted) = args["value"].as_str().map(str::to_owned) else {
            if raw.selected == Some(true) || (raw.role == "AXRadioButton" && raw.check() == Some(1)) {
                return Ok("Already selected; nothing changed.".into());
            }
            if matches!(raw.role.as_str(), "AXPopUpButton" | "AXMenuButton" | "AXComboBox") {
                return Err(ToolError::new("INVALID_ARGS", "Pass value with the name of the option to choose."));
            }
            let front = self.guard(&target.window)?;
            let seen = self.before(&target.window);
            self.select_item(&target.element, target.parent.as_ref())?;
            let changes = self.changes(seen, &[target.element.clone()]);
            return Ok(format!("Selected (verified).{}{changes}", self.focus_note(front)));
        };
        if raw.text().is_some_and(|shown| shown.trim().to_lowercase() == wanted.trim().to_lowercase()) && role_name(&raw, None) == "combobox" {
            return Ok(format!("{} is already selected; nothing changed.", quote(&wanted, 80)));
        }
        let missing = |names: Vec<String>| ToolError::new("NOT_FOUND", format!("No option named {} inside the element. Options: {}.", quote(&wanted, 80),
            if names.is_empty() { "none exposed".into() } else { names.iter().take(20).map(|name| quote(name, 60)).collect::<Vec<_>>().join(", ") }));
        if raw.role == "AXPopUpButton" || raw.role == "AXMenuButton" {
            return self.select_in_popup(&target, &raw, &wanted, missing);
        }
        if raw.role == "AXComboBox" && raw.writable {
            // Un cuadro combinado acepta su valor escrito, sin desplegar la lista.
            return self.write_value(&json!({"ref_id": args["ref_id"], "value": wanted}), false).map(|text| text.replacen("Value verified:", "Selected (verified):", 1));
        }
        let tree = self.reader.tree(&target.element, None, Fetch { all_rows: true, ..Self::fetch(20, 5_000) })?;
        let (found, _) = build(&tree.raws, false, 5_000, false, false);
        let options: Vec<(usize, String)> = found.into_iter().filter(|line| line.node.actions.contains(&"select") && !line.node.name.trim().is_empty())
            .map(|line| (line.index, line.node.name)).collect();
        let Some(choice) = pick(&options, &wanted) else {
            return Err(missing(options.into_iter().map(|option| option.1).collect()));
        };
        let (index, name) = &options[choice];
        let front = self.guard(&target.window)?;
        let seen = self.before(&target.window);
        self.select_item(&tree.elements[*index], tree.raws[*index].parent.map(|parent| &tree.elements[parent]))?;
        let changes = self.changes(seen, &[target.element.clone()]);
        Ok(format!("Selected {} (verified).{}{changes}", quote(name, 80), self.focus_note(front)))
    }

    /// Las opciones de un menú desplegable solo existen con el menú abierto: se abre, se
    /// elige y se comprueba lo que el control muestra. Si algo falla, se cierra.
    fn select_in_popup(&mut self, target: &Target, raw: &Raw, wanted: &str, missing: impl Fn(Vec<String>) -> ToolError) -> ToolResult {
        let action = click_action(raw).or_else(|| raw.can("AXShowMenu").then_some("AXShowMenu"))
            .ok_or_else(|| ToolError::new("NOT_SELECTABLE", "The element has no action to open its options."))?;
        let front = self.guard(&target.window)?;
        let seen = self.before(&target.window);
        if self.open_popup(target).is_none() {
            if let Outcome::Refused = self.act(&target.element, action)? {
                return Err(ToolError::new("NOT_KEPT", "The application refused to open the options."));
            }
        }
        let deadline = Instant::now() + Duration::from_millis(1_500);
        let (menu, options) = loop {
            let menu = self.open_popup(target);
            let options: Vec<(Element, String)> = menu.iter().flat_map(|menu| menu.elements("AXChildren")).take(500)
                .filter_map(|item| item.string("AXTitle").filter(|title| !title.trim().is_empty()).map(|title| (item, title))).collect();
            match menu {
                Some(menu) if !options.is_empty() || Instant::now() >= deadline => break (menu, options),
                None if Instant::now() >= deadline => return Err(ToolError::new("NOT_SELECTABLE", "The control did not expose its options. Expand it and click the option.")),
                _ => sleep(Duration::from_millis(80)),
            }
        };
        let Some(choice) = pick(&options, wanted) else {
            let _ = self.act(&menu, "AXCancel");
            return Err(missing(options.into_iter().map(|option| option.1).collect()));
        };
        let (item, name) = &options[choice];
        if item.boolean("AXEnabled") == Some(false) {
            let _ = self.act(&menu, "AXCancel");
            return Err(ToolError::new("DISABLED", format!("The option {} is disabled.", quote(name, 80))));
        }
        if let Outcome::Refused = self.act(item, "AXPress")? {
            let _ = self.act(&menu, "AXCancel");
            return Err(ToolError::new("NOT_KEPT", "The application refused the option."));
        }
        let shows = |raw: &Raw| [raw.text(), raw.title.clone()].into_iter().flatten().any(|shown| shown.trim() == name.trim());
        let after = self.settle(&target.element, 1_200, shows);
        let verified = after.as_ref().is_some_and(shows);
        // Un botón con menú («Acciones») hace algo, pero no pasa a mostrar la opción.
        if !verified && raw.role == "AXPopUpButton" && raw.value.is_some() {
            self.close_menu(target);
            return Err(ToolError::new("NOT_KEPT", format!("{} is not selected: the control still shows {}.", quote(name, 80),
                quote(&after.and_then(|raw| raw.text()).unwrap_or_default(), 80))));
        }
        let changes = self.changes(seen, &[target.element.clone()]);
        Ok(format!("{} {}{}.{}{changes}", if verified { "Selected" } else { "Chose" }, quote(name, 80), if verified { " (verified)" } else { "" }, self.focus_note(front)))
    }

    /// El panel con barra de desplazamiento de un elemento o de su antepasado más cercano.
    fn scroll_area(&self, element: &Element, bar: &str) -> Option<(Element, Element)> {
        let mut current = Some(element.clone());
        for _ in 0..40 {
            let item = current?;
            if let Some(found) = item.element(bar) {
                return Some((item, found));
            }
            current = item.element("AXParent").filter(|parent| parent.string("AXRole").as_deref() != Some("AXApplication"));
        }
        None
    }

    /// El panel más grande de una ventana que se puede desplazar.
    fn main_scroll_area(&mut self, window: &WindowRef, bar: &str) -> Option<(Element, Element)> {
        self.expose(window);
        let tree = self.reader.tree(&window.element, window.element.frame(), Self::fetch(30, 4_000)).ok()?;
        let mut areas: Vec<(f64, &Element)> = tree.raws.iter().zip(&tree.elements).filter(|(raw, _)| raw.role == "AXScrollArea")
            .map(|(raw, element)| (raw.frame.map_or(0.0, Rect::area), element)).collect();
        areas.sort_by(|a, b| b.0.total_cmp(&a.0));
        areas.into_iter().find_map(|(_, area)| area.element(bar).map(|found| (area.clone(), found)))
    }

    /// Cuánto mide lo que se ve de un panel y cuánto queda fuera, en puntos.
    fn scroll_extent(&self, area: &Element, horizontal: bool) -> Option<(f64, f64)> {
        let length = |frame: Rect| if horizontal { frame.width } else { frame.height };
        let visible = length(area.frame()?);
        let content = area.elements("AXContents").into_iter().chain(area.elements("AXChildren"))
            .filter(|child| child.string("AXRole").as_deref() != Some("AXScrollBar")).filter_map(|child| child.frame()).map(length).fold(0.0, f64::max);
        Some((visible, content - visible)).filter(|(_, hidden)| *hidden > 1.0)
    }

    /// Mueve una barra a una posición (de 0 a 1) y devuelve dónde quedó.
    fn move_bar(&self, bar: &Element, wanted: f64) -> Option<f64> {
        let start = bar.number("AXValue")?;
        let wanted = wanted.clamp(0.0, 1.0);
        bar.set_number("AXValue", wanted).ok()?;
        for _ in 0..7 {
            sleep(Duration::from_millis(80));
            let now = bar.number("AXValue")?;
            if (now - start).abs() > 1e-4 || (wanted - start).abs() < 1e-4 {
                return Some(now);
            }
        }
        bar.number("AXValue")
    }

    /// Desplaza con las barras del panel y, si no hay (páginas en Chrome), trayendo a la
    /// vista el siguiente elemento que queda fuera.
    fn scroll(&mut self, args: &Value) -> ToolResult {
        let to = args["to"].as_str();
        let (horizontal, forward) = match (to, args["direction"].as_str()) {
            (Some("top"), _) => (false, false),
            (Some("bottom"), _) => (false, true),
            (Some(_), _) => return Err(ToolError::new("INVALID_ARGS", "to must be top or bottom.")),
            (None, Some("down")) => (false, true),
            (None, Some("up")) => (false, false),
            (None, Some("right")) => (true, true),
            (None, Some("left")) => (true, false),
            _ => return Err(ToolError::new("INVALID_ARGS", "Pass direction (up, down, left or right) or to (top or bottom).")),
        };
        let page = args["page"].as_bool().unwrap_or(false);
        let amount = args["amount"].as_u64().unwrap_or(if page { 1 } else { 3 }).clamp(1, 20) as f64;
        let name = if horizontal { "AXHorizontalScrollBar" } else { "AXVerticalScrollBar" };
        let (root, window, area) = if args["ref_id"].is_string() {
            let target = self.target(args)?;
            let area = self.scroll_area(&target.element, name);
            (target.element, target.window, area)
        } else {
            let window = self.resolve_window(args)?.window;
            let area = self.main_scroll_area(&window, name);
            (window.element.clone(), window, area)
        };
        let front = self.guard(&window)?;
        let seen = self.before(&window);
        let bar = area.filter(|(_, bar)| bar.number("AXValue").is_some() && bar.settable("AXValue"));
        let head = if let Some((area, bar)) = bar {
            let start = bar.number("AXValue").unwrap_or(0.0);
            let wanted = match to {
                Some(to) => f64::from(u8::from(to == "bottom")),
                None => {
                    let sign = if forward { 1.0 } else { -1.0 };
                    let step = self.scroll_extent(&area, horizontal).map_or(if page { 0.2 } else { 0.03 }, |(visible, hidden)| if page { visible * 0.9 } else { 40.0 } / hidden);
                    start + sign * amount * step
                }
            };
            let end = self.move_bar(&bar, wanted).ok_or_else(|| ToolError::new("NOT_SCROLLABLE", "The application did not accept the scroll position."))?;
            if (end - start).abs() < 1e-4 {
                let edge = if forward { "end" } else { "start" };
                if (if forward { 1.0 - start } else { start }) < 1e-3 { format!("Nothing moved: it is already at the {edge}.") } else { "Nothing moved: the app ignored the scroll.".into() }
            } else {
                format!("Scrolled; position now {:.0}%.", end * 100.0)
            }
        } else {
            match self.reveal_next(&root, &window, forward, to.is_some())? {
                Some(name) => format!("Scrolled by bringing the next off-screen element into view ({}).", quote(&name, 60)),
                None => "Nothing scrolled: there is nothing readable out of view in that direction (or the app exposes no scrolling).".into(),
            }
        };
        let changes = self.changes(seen, &[]).replace("\nNo visible change in the window.", "\nNothing new came into view.");
        Ok(format!("{head}{}{changes}", self.focus_note(front)))
    }

    /// Trae a la vista el primer elemento que queda fuera después de lo visible (o antes,
    /// hacia atrás; o el último o el primero con `jump`).
    fn reveal_next(&self, root: &Element, window: &WindowRef, forward: bool, jump: bool) -> Result<Option<String>, ToolError> {
        let tree = self.reader.tree(root, self.viewport(root, window), Self::fetch(40, 5_000))?;
        let candidates: Vec<usize> = (1..tree.raws.len()).filter(|index| tree.raws[*index].can("AXScrollToVisible") && !is_layout(&tree.raws[*index].role)).collect();
        let hidden = |position: &usize| tree.raws[candidates[*position]].offscreen;
        let first = (0..candidates.len()).find(|position| !hidden(position));
        let last = (0..candidates.len()).rev().find(|position| !hidden(position));
        let choice = match (forward, jump, first, last) {
            (true, true, ..) => (0..candidates.len()).rev().find(hidden),
            (false, true, ..) => (0..candidates.len()).find(hidden),
            (true, false, _, Some(last)) => (last + 1..candidates.len()).find(hidden),
            (false, false, Some(first), _) => (0..first).rev().find(hidden),
            _ => None,
        };
        let Some(index) = choice.map(|position| candidates[position]) else { return Ok(None) };
        if let Outcome::Refused = self.act(&tree.elements[index], "AXScrollToVisible")? {
            return Err(ToolError::new("NOT_SCROLLABLE", "The application does not support scrolling through accessibility here."));
        }
        let node = describe(&tree.raws, index, tree.raws[index].parent.map(|parent| &tree.raws[parent])).node;
        Ok(Some(if node.name.trim().is_empty() { node.role.to_owned() } else { node.name }))
    }

    fn in_view(&self, target: &Target) -> bool {
        match (target.element.frame(), self.viewport(&target.element, &target.window)) {
            (Some(frame), Some(visible)) => !frame.out_of(visible),
            _ => false,
        }
    }

    /// Trae un elemento a la vista: con su propia acción si la app la tiene y, si no,
    /// moviendo la barra de su panel hasta donde está.
    fn scroll_to(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let (raw, _) = self.reader.read(&target.element)?;
        let front = self.guard(&target.window)?;
        let seen = self.before(&target.window);
        let head = if self.in_view(&target) {
            "Already in view.".to_owned()
        } else {
            if raw.can("AXScrollToVisible") {
                self.act(&target.element, "AXScrollToVisible")?;
                sleep(Duration::from_millis(250));
            }
            if self.in_view(&target) {
                "Scrolled into view (verified).".to_owned()
            } else {
                self.scroll_bar_to(&target)?
            }
        };
        let changes = self.changes(seen, &[]).replace("\nNo visible change in the window.", "\nNothing new came into view.");
        Ok(format!("{head}{}{changes}", self.focus_note(front)))
    }

    fn scroll_bar_to(&self, target: &Target) -> Result<String, ToolError> {
        let unsupported = || ToolError::new("NOT_SCROLLABLE", "Could not bring it into view: the app exposes no scrolling for this part.");
        let (area, bar) = self.scroll_area(&target.element, "AXVerticalScrollBar").ok_or_else(unsupported)?;
        for _ in 0..4 {
            let (Some(frame), Some(pane), Some((visible, hidden)), Some(value)) = (target.element.frame(), area.frame(), self.scroll_extent(&area, false), bar.number("AXValue")) else {
                return Err(unsupported());
            };
            if frame.empty() {
                return Err(ToolError::new("NOT_SCROLLABLE", "The element has no place on screen: it is hidden, not scrolled away."));
            }
            let wanted = value + (frame.y - pane.y - visible / 3.0) / hidden;
            let moved = self.move_bar(&bar, wanted).is_some_and(|now| (now - value).abs() > 1e-4);
            if self.in_view(target) {
                return Ok("Scrolled into view with the panel's scroll bar (verified).".into());
            }
            if !moved {
                break;
            }
        }
        Err(ToolError::new("NOT_SCROLLABLE", "Could not bring it into view: the panel did not scroll any further."))
    }

    fn launch(&mut self, args: &Value, cancel: &AtomicBool) -> ToolResult {
        if self.scope.restricted() {
            return Err(ToolError::new("WINDOW_SCOPE", "Open the application and share its window in Trex."));
        }
        let app = args["app"].as_str().map(str::trim).filter(|app| !app.is_empty()).ok_or_else(|| ToolError::new("INVALID_ARGS", "app is required."))?.to_owned();
        let extra: Vec<String> = args["args"].as_array().map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
        // Una ventana nueva podría llevarse lo que la persona teclea: se espera una pausa.
        let deadline = Instant::now() + PAUSE_WAIT;
        while sys::idle_ms() < USER_ACTIVE_MS && Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return Err(ToolError::new("CANCELLED", "Cancelled."));
            }
            sleep(Duration::from_millis(100));
        }
        let idle = sys::idle_ms();
        if idle < USER_ACTIVE_MS {
            return Err(ToolError::new("USER_ACTIVE", format!(
                "The user kept typing or moving the mouse for {} s (last input {idle} ms ago); a new window now could take their keystrokes. Wait with a11y_wait and retry.",
                PAUSE_WAIT.as_secs())));
        }
        let front = Front { pid: self.frontmost(), since: Instant::now() };
        let titles: HashMap<isize, String> = self.windows().into_iter().map(|info| (info.window.key, info.title)).collect();
        let known: HashSet<isize> = titles.keys().copied().collect();
        let names: Vec<String> = std::iter::once(app.as_str()).chain(extra.iter().map(String::as_str)).map(stem).filter(|name| name.chars().count() >= 3).collect();
        open(&app, &extra).map_err(|error| ToolError::new("LAUNCH_FAILED", format!("Could not open {app}: {error}")))?;
        let opened_at = Instant::now();
        let deadline = opened_at + Duration::from_secs(12);
        while Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return Err(ToolError::new("CANCELLED", "Cancelled after starting the application."));
            }
            sleep(Duration::from_millis(300));
            let now = self.windows();
            if now.iter().any(|info| !known.contains(&info.window.key)) {
                // Dejar que termine de construirse antes de leerla.
                sleep(Duration::from_millis(400));
                let opened = self.new_windows(&known, &mut None, &mut 0);
                return Ok(format!("Opened {app}.{}{opened}", self.focus_note(front)));
            }
            // Las apps con pestañas abren en la ventana que ya estaba: cambia su título.
            let reused = now.into_iter().find(|info| {
                titles.get(&info.window.key).is_some_and(|title| *title != info.title)
                    && names.iter().any(|name| info.mentions(name))
            });
            // Una app ya abierta y con ventanas no abre otra: no hay nada más que esperar.
            if reused.is_none() && extra.is_empty() && opened_at.elapsed() > Duration::from_millis(2_500) {
                let open: Vec<String> = self.windows().iter().filter(|info| names.first().is_some_and(|name| info.is_app(name))).map(WindowInfo::line).collect();
                if !open.is_empty() {
                    return Ok(format!("{app} was already open; no new window appeared. Its windows:\n{}", open.join("\n")));
                }
            }
            if let Some(info) = reused {
                return Ok(format!("Started {app}; it opened in a window that was already open (its title changed):\n{}{}", info.line(), self.focus_note(front)));
            }
        }
        Ok(format!("Started {app}, but no new window appeared within 12 s (it was already open, it may still be starting, or its window is in another Space). \
Use a11y_list_windows or a11y_wait."))
    }

    fn window_action(&mut self, args: &Value, operation: &str) -> ToolResult {
        let info = self.resolve_window(args)?;
        let window = info.window.clone();
        let key = window.key;
        let front = self.guard(&window)?;
        let minimized = |element: &Element| element.boolean("AXMinimized") == Some(true);
        match operation {
            "close" => {
                let button = window.element.element("AXCloseButton").ok_or_else(|| ToolError::new("NOT_SUPPORTED", "This window has no close button."))?;
                if let Outcome::Refused = self.act(&button, "AXPress")? {
                    return Err(ToolError::new("NOT_KEPT", "The application refused to close the window."));
                }
                let open = || self.windows().iter().any(|info| info.window.key == key);
                let deadline = Instant::now() + Duration::from_millis(1_500);
                while open() && Instant::now() < deadline {
                    sleep(Duration::from_millis(100));
                }
                Ok(if open() {
                    format!("Close requested, but w{key:X} is still open (it may be asking to save). Take a snapshot of it.{}", self.focus_note(front))
                } else {
                    format!("Closed w{key:X} {}.{}", quote(&info.title, 80), self.focus_note(front))
                })
            }
            "minimize" | "restore" if operation == "minimize" || info.minimized => {
                let wanted = operation == "minimize";
                if info.minimized == wanted {
                    return Ok(format!("Window w{key:X} is already minimized; nothing changed."));
                }
                window.element.set_boolean("AXMinimized", wanted).map_err(|_| ToolError::new("NOT_SUPPORTED", "This window cannot be minimized or restored."))?;
                let deadline = Instant::now() + Duration::from_millis(1_500);
                while minimized(&window.element) != wanted && Instant::now() < deadline {
                    sleep(Duration::from_millis(80));
                }
                if minimized(&window.element) == wanted {
                    Ok(format!("Window w{key:X} is now {} (verified).{}", if wanted { "minimized" } else { "restored" }, self.focus_note(front)))
                } else {
                    Err(ToolError::new("NOT_KEPT", "The window did not change."))
                }
            }
            "restore" => {
                let now = window.element.frame();
                let Some((normal, _)) = self.maximized.get(&key).copied().filter(|(_, full)| now.is_some_and(|now| now.close_to(*full))) else {
                    return Ok(format!("Window w{key:X} is not minimized, and Trex did not maximize it; nothing changed."));
                };
                window.element.set_frame(normal).map_err(|_| ToolError::new("NOT_KEPT", "The application refused the new size."))?;
                sleep(Duration::from_millis(250));
                self.maximized.remove(&key);
                Ok(if window.element.frame().is_some_and(|now| now.close_to(normal)) {
                    format!("Window w{key:X} is now restored (verified).{}", self.focus_note(front))
                } else {
                    format!("Window w{key:X} changed size, but not to exactly the one it had.{}", self.focus_note(front))
                })
            }
            _ => {
                if info.minimized {
                    return Err(ToolError::new("NOT_SUPPORTED", "The window is minimized; restore it first."));
                }
                let start = window.element.frame().ok_or_else(|| ToolError::new("NOT_SUPPORTED", "The window does not report its size."))?;
                if self.maximized.get(&key).is_some_and(|(_, full)| full.close_to(start)) {
                    return Ok(format!("Window w{key:X} is already maximized; nothing changed."));
                }
                // Ampliar, no pantalla completa: esa la llevaría a otro escritorio, fuera del alcance de todos.
                let button = window.element.element("AXZoomButton").or_else(|| window.element.element("AXFullScreenButton"))
                    .ok_or_else(|| ToolError::new("NOT_SUPPORTED", "This window cannot be maximized."))?;
                let actions = button.actions();
                let action = if actions.iter().any(|action| action == "AXZoomWindow") {
                    "AXZoomWindow"
                } else if button.string("AXSubrole").as_deref() == Some("AXZoomButton") {
                    "AXPress"
                } else {
                    return Err(ToolError::new("NOT_SUPPORTED", "This window only offers full screen, which would move it to another Space."));
                };
                let zoom = |engine: &Self| -> Result<Rect, ToolError> {
                    let before = window.element.frame().unwrap_or_default();
                    engine.act(&button, action)?;
                    let deadline = Instant::now() + Duration::from_millis(1_200);
                    while window.element.frame().is_some_and(|now| now.close_to(before)) && Instant::now() < deadline {
                        sleep(Duration::from_millis(80));
                    }
                    sleep(Duration::from_millis(200));
                    Ok(window.element.frame().unwrap_or_default())
                };
                let mut end = zoom(self)?;
                if end.close_to(start) {
                    return Err(ToolError::new("NOT_KEPT", "The window did not change size."));
                }
                let mut normal = start;
                if end.area() < start.area() {
                    // Ya estaba ampliada y el botón la devolvió a su tamaño: se deja como estaba.
                    normal = end;
                    end = zoom(self)?;
                }
                self.maximized.insert(key, (normal, end));
                Ok(format!("Window w{key:X} is now maximized (verified): {:.0}×{:.0}.{}", end.width, end.height, self.focus_note(front)))
            }
        }
    }

    /// Atajo de teclado (solo con el permiso de Ajustes). Si un menú de la app lo tiene, se usa
    /// el menú, sin teclado ni foco; si no, la ventana pasa al frente un instante.
    fn press(&mut self, args: &Value) -> ToolResult {
        if !self.keyboard {
            return Err(ToolError::new("NOT_ALLOWED", "Keyboard shortcuts are disabled in Trex settings."));
        }
        let combo = keys::parse(args["keys"].as_str().unwrap_or("")).map_err(|message| ToolError::new("INVALID_ARGS", message))?;
        let (element, window) = if args["ref_id"].is_string() {
            let target = self.target(args)?;
            (Some(target.element), target.window)
        } else {
            (None, self.resolve_window(args)?.window)
        };
        if let Some((item, name)) = self.menu_shortcut(&window, &combo) {
            let front = self.guard(&window)?;
            if let Some(element) = &element {
                let _ = element.set_boolean("AXFocused", true);
            }
            let seen = self.before(&window);
            match self.act(&item, "AXPress")? {
                Outcome::Refused => {}
                outcome => {
                    let pending = if matches!(outcome, Outcome::Pending) { " The application is still handling it." } else { "" };
                    let changes = self.changes(seen, &[]);
                    return Ok(format!("Pressed {} in w{:X} through its menu item {} (no keyboard used).{pending}{}{changes}", combo.label, window.key, quote(&name, 80), self.focus_note(front)));
                }
            }
        }
        let code = keys::mac_key(combo.key).ok_or_else(|| ToolError::new("INVALID_ARGS", format!("Unsupported key {}.", combo.label)))?;
        let flags = combo.modifiers.iter().filter_map(|modifier| keys::mac_flag(*modifier)).fold(0, |flags, flag| flags | flag);
        let idle = sys::idle_ms();
        if idle < KEYBOARD_IDLE_MS {
            return Err(ToolError::new("USER_ACTIVE", format!(
                "The user is using the mouse or keyboard (last input {idle} ms ago); a shortcut now would mix with their typing. Nothing was done; wait and retry.")));
        }
        self.require_shared(&window)?;
        self.claim(window.key)?;
        let previous = self.frontmost();
        let restore = |engine: &Self| {
            if let Some(previous) = previous.filter(|previous| *previous != window.pid && engine.frontmost() == Some(window.pid)) {
                let _ = Element::application(previous).set_boolean("AXFrontmost", true);
            }
        };
        let seen = self.before(&window);
        if !self.window_active(&window) {
            let _ = window.element.perform("AXRaise");
            let _ = window.element.set_boolean("AXMain", true);
            let _ = Element::application(window.pid).set_boolean("AXFrontmost", true);
            let deadline = Instant::now() + Duration::from_millis(1_200);
            while !self.window_active(&window) && Instant::now() < deadline {
                sleep(Duration::from_millis(60));
            }
        }
        if !self.window_active(&window) {
            restore(self);
            return Err(ToolError::new("FOCUS_FAILED", "The window did not come to the front. Nothing was typed."));
        }
        if let Some(element) = &element {
            let _ = element.set_boolean("AXFocused", true);
            let _ = self.settle(element, 400, |raw| raw.focused);
        }
        // Última comprobación justo antes de actuar.
        if sys::idle_ms() < 300 {
            restore(self);
            return Err(ToolError::new("USER_ACTIVE", "The user started using the keyboard or mouse; nothing was sent."));
        }
        // Muchas apps desactivan sus menús mientras no están delante: ahora ya pueden valer.
        if let Some((item, name)) = self.menu_shortcut(&window, &combo) {
            if !matches!(self.act(&item, "AXPress"), Ok(Outcome::Refused) | Err(_)) {
                sleep(Duration::from_millis(200));
                restore(self);
                return Ok(format!("Pressed {} in w{:X} through its menu item {} (no keyboard used).{}", combo.label, window.key, quote(&name, 80), self.changes(seen, &[])));
            }
        }
        if keys::moved_on_layout(combo.key, &sys::keyboard_layout().unwrap_or_default()) {
            restore(self);
            return Err(ToolError::new("NOT_SUPPORTED", format!("{} sits on a different key in the user's keyboard layout, and no menu item has this shortcut. Use the menus instead.", combo.label)));
        }
        if !sys::key(window.pid, code, flags) {
            restore(self);
            return Err(ToolError::new("NOT_KEPT", "macOS did not accept the key press. Nothing was typed."));
        }
        sleep(Duration::from_millis(200));
        restore(self);
        Ok(format!("Pressed {} in w{:X}.{}", combo.label, window.key, self.changes(seen, &[])))
    }

    /// La entrada de menú (activa) que tiene este atajo.
    fn menu_shortcut(&self, window: &WindowRef, combo: &keys::Combo) -> Option<(Element, String)> {
        let modifiers = keys::menu_modifiers(&combo.modifiers);
        let letter = char::from_u32(u32::from(combo.key)).filter(char::is_ascii_alphanumeric)?.to_string();
        let mut pending: VecDeque<Element> = Element::application(window.pid).element("AXMenuBar")?.elements("AXChildren").into_iter().enumerate()
            .filter(|(index, item)| !sys::system_menu(*index, item)).map(|(_, item)| item).collect();
        let deadline = Instant::now() + Duration::from_secs(3);
        while let Some(item) = pending.pop_front().filter(|_| Instant::now() < deadline) {
            let shortcut = item.string("AXMenuItemCmdChar").is_some_and(|text| text.eq_ignore_ascii_case(&letter));
            if shortcut && item.number("AXMenuItemCmdModifiers").unwrap_or(0.0) as u32 == modifiers {
                // Desactivada puede ser solo porque la app no está al frente: entonces, con el teclado.
                return (item.boolean("AXEnabled") != Some(false)).then(|| (item.clone(), item.string("AXTitle").unwrap_or_default()));
            }
            for menu in item.elements("AXChildren") {
                pending.extend(menu.elements("AXChildren"));
            }
        }
        None
    }

    /// Comprueba la ventana vigilada antes de un paso (`step`) o después de él. `dialog`: ya
    /// tenía un diálogo dentro al empezar el lote.
    fn check_guard_window(&mut self, bound: &WindowInfo, step: Option<&Value>, dialog: bool) -> ToolResult {
        self.require_shared(&bound.window)?;
        let windows = self.windows();
        let same = |window: &WindowRef| window.key == bound.window.key && window.pid == bound.window.pid;
        if !windows.iter().any(|info| same(&info.window)) {
            return Err(ToolError::new("WINDOW_CHANGED", "The guarded window is closed or changed identity."));
        }
        if let Some(step) = step {
            let destination = if step["ref_id"].is_string() { self.target(step)?.window } else { self.resolve_window(step)?.window };
            if !same(&destination) {
                return Err(ToolError::new("WINDOW_CHANGED", "This action points outside the guarded window."));
            }
        }
        // macOS no dice de qué ventana es un diálogo, pero uno modal bloquea a todas las de su app.
        if let Some(dialog) = windows.iter().find(|info| info.modal && info.window.pid == bound.window.pid && !same(&info.window)) {
            return Err(ToolError::new("DIALOG_OPEN", format!("An associated window is open: {}. Inspect it before continuing.", dialog.line())));
        }
        if has_sheet(&bound.window.element) {
            let blocked = match step {
                None => !dialog,
                Some(step) => step["ref_id"].is_string() && !in_sheet(&self.target(step)?.element),
            };
            if blocked {
                return Err(ToolError::new("DIALOG_OPEN", "A dialog is open inside the guarded window. Inspect it with a snapshot before continuing."));
            }
        }
        Ok(String::new())
    }

    /// Varias acciones seguidas en una llamada, con un solo informe de cambios al final.
    fn batch(&mut self, args: &Value, cancel: &AtomicBool) -> ToolResult {
        self.batch_activity.clear();
        if let Some(problem) = super::batch_problem(args, "full", self.keyboard) {
            return Err(ToolError::new("INVALID_ARGS", problem));
        }
        let steps = args["steps"].as_array().unwrap();
        let guarded = args["guard_window"].as_str().map(|id| self.resolve_window(&json!({"window_id": id}))).transpose()?;
        let window = guarded.as_ref().map(|info| info.window.clone()).or_else(|| steps.iter().find_map(|step| {
            if step["ref_id"].is_string() {
                self.target(step).ok().map(|target| target.window)
            } else if step["window_id"].is_string() || step["app"].is_string() {
                self.resolve_window(step).ok().map(|info| info.window)
            } else {
                None
            }
        }));
        let dialog = guarded.as_ref().is_some_and(|info| has_sheet(&info.window.element));
        let seen = window.map(|window| self.before(&window));
        let acted: Vec<Element> = steps.iter().filter_map(|step| self.target(step).ok()).map(|target| target.element).collect();
        self.quiet = true;
        let mut activity = Vec::<super::Activity>::new();
        let mut last_action = None::<usize>;
        let (done, failure) = super::execute_batch(steps, guarded.is_some(), cancel, |event| match event {
            super::BatchEvent::Guard(step) => self.check_guard_window(guarded.as_ref().unwrap(), step, dialog),
            super::BatchEvent::Check(check, after) => {
                let result = self.wait(check, cancel);
                if after && result.is_ok() {
                    if let Some(index) = last_action {
                        activity[index].outcome = "verified";
                    }
                }
                result
            }
            super::BatchEvent::Step(tool, step) => {
                last_action = None;
                let target = self.activity_target(tool, step);
                let result = self.call(tool, step, cancel);
                if let Some(target) = target {
                    last_action = Some(activity.len());
                    activity.push(super::Activity::new(tool, target, step, result.as_deref().ok()));
                }
                result
            }
        });
        self.quiet = false;
        self.batch_activity = activity;
        let report = seen.map(|seen| self.changes(seen, &acted)).unwrap_or_default();
        let completed = if done.is_empty() { "none".to_owned() } else { format!("\n{}", done.join("\n")) };
        match failure {
            None => Ok(format!("Batch completed ({} steps):{completed}{report}", steps.len())),
            Some(error) => Err(ToolError::new(error.code, format!("{}\nCompleted, do not repeat: {completed}{report}", error.message))),
        }
    }
}

/// Si algo de dentro de una página ya dice que se puede pulsar.
fn page_acts(raws: &[Raw]) -> bool {
    raws.iter().filter(|raw| raw.can("AXPress")).any(|raw| {
        std::iter::successors(raw.parent, |parent| raws[*parent].parent).any(|parent| raws[parent].role == "AXWebArea")
    })
}

/// Un grupo grande sin nada dentro: lo que se ve de una página que todavía no contestó (dentro
/// de una lista es solo un hueco).
fn blank_page(raw: &Raw) -> bool {
    raw.role == "AXGroup" && raw.kids.is_empty() && !raw.hidden && raw.frame.is_some_and(|area| area.width >= 200.0 && area.height >= 200.0)
}

/// Los menús que cuelgan directamente de un elemento.
fn menus_of(element: &Element) -> Vec<Element> {
    element.elements("AXChildren").into_iter().take(40).filter(|child| child.string("AXRole").as_deref() == Some("AXMenu")).collect()
}

/// Si una ventana tiene un diálogo dentro (los que bajan de su barra de título).
fn has_sheet(window: &Element) -> bool {
    window.elements("AXChildren").iter().any(|child| child.string("AXRole").as_deref() == Some("AXSheet"))
}

/// Si un elemento está dentro de un diálogo de su ventana.
fn in_sheet(element: &Element) -> bool {
    let mut current = Some(element.clone());
    for _ in 0..120 {
        let Some(item) = current else { return false };
        match item.string("AXRole").as_deref() {
            Some("AXSheet") => return true,
            Some("AXWindow" | "AXApplication") => return false,
            _ => current = item.element("AXParent"),
        }
    }
    false
}

/// Qué argumentos necesita `open` para abrir lo pedido sin traerlo al frente (`-g`).
fn open_arguments(app: &str, extra: &[String], exists: impl Fn(&str) -> bool) -> Vec<String> {
    let mut args = vec!["-g".to_owned()];
    let link = |text: &str| text.split_once("://").is_some_and(|(scheme, _)| !scheme.is_empty() && scheme.chars().all(|ch| ch.is_ascii_alphanumeric() || "+-.".contains(ch)));
    if link(app) || (app.contains('/') && exists(app) && !app.trim_end_matches('/').ends_with(".app")) {
        args.push(app.to_owned());
        return args;
    }
    args.extend(["-a".to_owned(), app.to_owned()]);
    // Los documentos y enlaces se abren con la app; lo demás son opciones suyas.
    let (documents, options): (Vec<_>, Vec<_>) = extra.iter().cloned().partition(|item| link(item) || (!item.starts_with('-') && exists(item)));
    args.extend(documents);
    if !options.is_empty() {
        args.push("--args".to_owned());
        args.extend(options);
    }
    args
}

/// Abre una app, un documento o un enlace. El nombre puede estar en el idioma del sistema
/// («Calculadora»), que `open` no conoce: entonces se busca con Spotlight.
fn open(app: &str, extra: &[String]) -> Result<(), String> {
    let home = |text: &str| match (text.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => text.to_owned(),
    };
    let app = home(app);
    let extra: Vec<String> = extra.iter().map(|item| home(item)).collect();
    let run = |app: &str| -> Result<(), String> {
        let output = std::process::Command::new("/usr/bin/open").args(open_arguments(app, &extra, |path| Path::new(path).exists()))
            .stdin(std::process::Stdio::null()).output().map_err(|error| error.to_string())?;
        if output.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()) }
    };
    let error = match run(&app) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    if app.contains(['/', '\'', '"', '\\', '*']) {
        return Err(error);
    }
    let query = format!("kMDItemContentType == 'com.apple.application-bundle' && kMDItemDisplayName == '{app}'cd");
    let found = std::process::Command::new("/usr/bin/mdfind").arg(query).stdin(std::process::Stdio::null()).output().ok()
        .and_then(|output| String::from_utf8_lossy(&output.stdout).lines().next().map(str::to_owned));
    found.map_or(Err(error), |path| run(&path))
}

impl Engine for AxEngine {
    fn take_batch_activity(&mut self) -> Vec<super::Activity> {
        std::mem::take(&mut self.batch_activity)
    }

    fn activity_target(&mut self, tool: &str, args: &Value) -> Option<super::ActivityTarget> {
        let reference = super::activity_reference(args);
        if tool == "batch" || tool == "launch" || tool == "list_windows" || (reference.is_none() && args.get("window_id").is_none() && args.get("app").is_none()) {
            return None;
        }
        let locator = reference.and_then(|id| self.history.locator(id)).cloned();
        if let Some(id) = reference {
            let window = self.refs.get(id).map(|target| target.window.clone()).or_else(|| locator.as_ref().map(|locator| locator.window.clone()))?;
            self.require_shared(&window).ok()?;
            if args["window_id"].as_str().is_some_and(|id| parse_window_id(id) != Some(window.key)) {
                return None;
            }
            let title = self.title(&window)?;
            return Some(super::ActivityTarget::new(window.key, &title, &window.app, reference, super::control_label(locator.as_ref())));
        }
        let info = self.resolve_window(args).ok()?;
        Some(super::ActivityTarget::new(info.window.key, &info.title, &info.window.app, None, None))
    }

    fn set_scope(&mut self, scope: super::WindowScope) {
        self.scope = scope;
    }

    fn call(&mut self, tool: &str, args: &Value, cancel: &AtomicBool) -> ToolResult {
        match tool {
            "list_windows" => self.list_windows(args),
            "snapshot" => self.snapshot(args),
            "find" => self.find(args),
            "get" => self.get(args),
            "wait" => self.wait(args, cancel),
            "status" => self.status(args),
            "click" if args["button"].as_str() == Some("right") => self.right_click(args),
            "click" => self.click(args),
            "set_value" => self.write_value(args, args["append"].as_bool() == Some(true)),
            "toggle" => self.toggle(args, match args["state"].as_str() {
                Some("on") => Some(true),
                Some("off") => Some(false),
                None => None,
                Some(_) => return Err(ToolError::new("INVALID_ARGS", "state must be on or off.")),
            }),
            "expand" => self.expand(args, args["collapse"].as_bool() != Some(true)),
            "select" => self.select(args),
            "scroll" => self.scroll(args),
            "scroll_to" => self.scroll_to(args),
            "launch" => self.launch(args, cancel),
            "press" => self.press(args),
            "window" => match args["action"].as_str() {
                Some(action @ ("close" | "minimize" | "maximize" | "restore")) => self.window_action(args, action),
                _ => Err(ToolError::new("INVALID_ARGS", "action must be minimize, maximize, restore or close.")),
            },
            "batch" => self.batch(args, cancel),
            other => Err(ToolError::new("INVALID_ARGS", format!("Unknown tool {other}."))),
        }
    }
}

impl Drop for AxEngine {
    fn drop(&mut self) {
        for (pid, attribute) in self.exposed.drain() {
            if let Some(attribute) = attribute {
                let _ = Element::application(pid).set_boolean(attribute, false);
            }
        }
    }
}

#[cfg(test)]
mod tests;
