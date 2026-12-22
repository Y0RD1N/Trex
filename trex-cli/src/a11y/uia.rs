//! Motor de Windows: UI Automation desde un proceso sin ventana.
//!
//! - `AutoSetFocus` desactivado (IUIAutomation6): las acciones no traen la
//!   ventana al frente.
//! - Un snapshot es una sola llamada entre procesos (`BuildUpdatedCache` con el
//!   subárbol) y se recorre en memoria; las referencias apuntan a esos elementos.
//! - Las acciones usan los patrones de cada control (Invoke, Value, Toggle,
//!   ExpandCollapse, SelectionItem, Scroll, Window…), nunca ratón ni teclado, y
//!   se rechazan si la persona está usando esa misma ventana justo ahora, o si
//!   otro agente de Trex la está usando.
//! - Cada acción que puede cambiar la ventana dice qué apareció (elementos y
//!   ventanas nuevos, ya con referencia), y se marca en pantalla dónde actúa.
//! - Lo que podría quedarse esperando (un botón que abre un diálogo modal) corre
//!   en otro hilo: la respuesta llega igual a los 2,5 s.
use super::highlight::{Highlighter, CLASS as HIGHLIGHT_CLASS};
use super::locks::Locks;
use super::{format_node, keys, lines, quote, Engine, Node, ToolError, ToolResult};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::core::{AgileReference, Interface, BOOL, BSTR, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, FILETIME, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, LASTINPUTINFO, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowDisplayAffinity, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    GetWindow, GW_OWNER, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW, SendMessageTimeoutW, BM_CLICK, SMTO_ABORTIFHUNG, SW_SHOWNOACTIVATE, WM_GETOBJECT,
    WM_MOUSEHWHEEL, WM_MOUSEWHEEL,
};

/// Snapshots (y listas de cambios) cuyas referencias siguen valiendo.
const KEEP_SNAPSHOTS: usize = 8;
/// Elementos nuevos que se listan tras una acción, y de cada ventana nueva.
const CHANGE_LINES: usize = 40;
const NEW_WINDOW_LINES: usize = 25;
/// Un atajo de teclado solo si la persona lleva este tiempo sin tocar nada.
const KEYBOARD_IDLE_MS: u32 = 3_000;
/// Si la persona usó ratón o teclado hace menos de esto en la ventana destino, no se actúa.
const USER_ACTIVE_MS: u32 = 2_000;
/// Si la persona está usando la ventana (o el equipo, al abrir una app), se
/// espera hasta esto a que haga una pausa antes de devolver USER_ACTIVE.
const PAUSE_WAIT: Duration = Duration::from_millis(4_000);
const CHROMIUM_WARMUP: Duration = Duration::from_millis(1_200);
/// Elementos que cambiaron de valor o de estado que se listan tras una acción.
const CHANGED_LINES: usize = 12;
/// Textos nuevos (mensajes de la app) que se listan tras una acción.
const NEW_TEXT_LINES: usize = 8;
const NO_CHANGE: &str = "\nNo visible change in the window.";
/// Una muesca de la rueda del ratón, y cuántas forman una «página».
const WHEEL_NOTCH: i32 = 120;
const NOTCHES_PER_PAGE: i32 = 5;
/// Lo más que se lee de un valor o del texto de un documento.
const MAX_TEXT: i32 = 20_000;

const TREE_PROPERTIES: [UIA_PROPERTY_ID; 25] = [
    UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId,
    UIA_HasKeyboardFocusPropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_IsPasswordPropertyId,
    UIA_NativeWindowHandlePropertyId, UIA_IsInvokePatternAvailablePropertyId, UIA_IsValuePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId, UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId, UIA_IsScrollPatternAvailablePropertyId,
    UIA_IsScrollItemPatternAvailablePropertyId, UIA_IsRangeValuePatternAvailablePropertyId,
    UIA_IsTextPatternAvailablePropertyId, UIA_IsLegacyIAccessiblePatternAvailablePropertyId, UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId, UIA_ToggleToggleStatePropertyId, UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId, UIA_RangeValueValuePropertyId, UIA_LegacyIAccessibleDefaultActionPropertyId,
];

mod fast;
mod events;

const ROLES: [(UIA_CONTROLTYPE_ID, &str); 41] = [
        (UIA_ButtonControlTypeId, "button"), (UIA_CalendarControlTypeId, "calendar"), (UIA_CheckBoxControlTypeId, "checkbox"),
        (UIA_ComboBoxControlTypeId, "combobox"), (UIA_EditControlTypeId, "edit"), (UIA_HyperlinkControlTypeId, "hyperlink"),
        (UIA_ImageControlTypeId, "image"), (UIA_ListItemControlTypeId, "listitem"), (UIA_ListControlTypeId, "list"),
        (UIA_MenuControlTypeId, "menu"), (UIA_MenuBarControlTypeId, "menubar"), (UIA_MenuItemControlTypeId, "menuitem"),
        (UIA_ProgressBarControlTypeId, "progressbar"), (UIA_RadioButtonControlTypeId, "radiobutton"),
        (UIA_ScrollBarControlTypeId, "scrollbar"), (UIA_SliderControlTypeId, "slider"), (UIA_SpinnerControlTypeId, "spinner"),
        (UIA_StatusBarControlTypeId, "statusbar"), (UIA_TabControlTypeId, "tab"), (UIA_TabItemControlTypeId, "tabitem"),
        (UIA_TextControlTypeId, "text"), (UIA_ToolBarControlTypeId, "toolbar"), (UIA_ToolTipControlTypeId, "tooltip"),
        (UIA_TreeControlTypeId, "tree"), (UIA_TreeItemControlTypeId, "treeitem"), (UIA_CustomControlTypeId, "custom"),
        (UIA_GroupControlTypeId, "group"), (UIA_ThumbControlTypeId, "thumb"), (UIA_DataGridControlTypeId, "datagrid"),
        (UIA_DataItemControlTypeId, "dataitem"), (UIA_DocumentControlTypeId, "document"),
        (UIA_SplitButtonControlTypeId, "splitbutton"), (UIA_WindowControlTypeId, "window"), (UIA_PaneControlTypeId, "pane"),
        (UIA_HeaderControlTypeId, "header"), (UIA_HeaderItemControlTypeId, "headeritem"), (UIA_TableControlTypeId, "table"),
        (UIA_TitleBarControlTypeId, "titlebar"), (UIA_SeparatorControlTypeId, "separator"),
        (UIA_SemanticZoomControlTypeId, "semanticzoom"), (UIA_AppBarControlTypeId, "appbar"),
    ];
fn role(kind: UIA_CONTROLTYPE_ID) -> &'static str {
    ROLES.iter().find(|(id, _)| *id == kind).map_or("element", |(_, name)| name)
}

/// Error de UI Automation para el agente.
fn failure(error: windows::core::Error) -> ToolError {
    match error.code().0 as u32 {
        UIA_E_ELEMENTNOTAVAILABLE => ToolError::new("STALE_REF", "The element no longer exists. Take a new snapshot."),
        UIA_E_ELEMENTNOTENABLED => ToolError::new("DISABLED", "The element is disabled."),
        UIA_E_TIMEOUT => ToolError::new("UNCERTAIN", "The application did not answer in time; it may still be processing (for example, a dialog opened). Take a snapshot before retrying."),
        code if code == E_ACCESSDENIED.0 as u32 => ToolError::new("ACCESS_DENIED", "Windows denied access; the application may run as administrator."),
        _ => ToolError::new("ACTION_FAILED", error.message()),
    }
}

/// Momento (en ticks) de la última entrada de ratón o teclado del sistema.
fn last_input_tick() -> Option<u32> {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut info) }.as_bool().then_some(info.dwTime)
}

/// Milisegundos desde la última entrada de la persona. Si la última fue un atajo
/// que envió Trex (entre `own.0` y `own.1`), la de la persona es anterior.
pub(super) fn user_idle(now: u32, last: Option<u32>, own: Option<(u32, u32)>) -> u32 {
    let Some(last) = last else { return u32::MAX };
    match own {
        Some((from, until)) if last.wrapping_sub(from) <= until.wrapping_sub(from).wrapping_add(100) => now.wrapping_sub(from),
        _ => now.wrapping_sub(last),
    }
}

fn same_process(first: isize, second: isize) -> bool {
    let pid = |window: isize| {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(HWND(window as _), Some(&mut pid)) };
        pid
    };
    first != 0 && second != 0 && pid(first) == pid(second)
}

fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// La persona está usando la ventana destino ahora mismo.
pub(super) fn user_active(foreground: isize, window: isize, idle: u32) -> bool {
    window != 0 && foreground == window && idle < USER_ACTIVE_MS
}

fn cached(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<windows::Win32::System::Variant::VARIANT> {
    unsafe { element.GetCachedPropertyValue(id) }.ok()
}
fn cached_bool(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> bool {
    cached(element, id).and_then(|value| bool::try_from(&value).ok()).unwrap_or(false)
}
fn cached_i32(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<i32> {
    cached(element, id).and_then(|value| i32::try_from(&value).ok())
}
fn cached_text(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<String> {
    cached(element, id).and_then(|value| BSTR::try_from(&value).ok()).map(|text| text.to_string())
}

fn pattern<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Option<T> {
    unsafe { element.GetCurrentPatternAs::<T>(id) }.ok()
}

/// Se puede desplazar en ese eje.
fn scrollable(pattern: &IUIAutomationScrollPattern, horizontal: bool) -> bool {
    unsafe { if horizontal { pattern.CurrentHorizontallyScrollable() } else { pattern.CurrentVerticallyScrollable() } }.is_ok_and(|value| value.as_bool())
}

/// Lo que se sabe de un elemento ya cacheado, y si se le da referencia.
struct Described {
    node: Node,
    referenced: bool,
}

/// Contenedores: su «foco» o «fuera de pantalla» es ruido, y su nombre (a veces
/// el título de la ventana) no identifica lo que contienen.
fn is_container(role: &str) -> bool {
    matches!(role, "window" | "pane" | "group" | "menu" | "menubar" | "list" | "tree" | "toolbar" | "tab" | "table" | "datagrid"
        | "header" | "statusbar" | "titlebar" | "appbar")
}

/// Roles cuyo nombre suele ser un título que cambia solo (la ventana, la página):
/// no sirve para reconocerlos ni a lo que contienen tras una acción.
fn titled(role: &str) -> bool {
    is_container(role) || role == "document"
}

/// Roles que de verdad reciben texto. Qt anuncia un valor editable en casi todo
/// (contenedores, enlaces, imágenes): sin esto, cada línea ofrecería escribir.
pub(super) fn takes_text(role: &str) -> bool {
    matches!(role, "edit" | "document" | "combobox" | "spinner" | "dataitem")
}

fn describe(element: &IUIAutomationElement) -> Described {
    let role = cached_role(element);
    let name = unsafe { element.CachedName() }.map(|name| name.to_string()).unwrap_or_default();
    let password = cached_bool(element, UIA_IsPasswordPropertyId);
    let has = |id| cached_bool(element, id);
    let (invoke, value, toggle, expand, select) = (has(UIA_IsInvokePatternAvailablePropertyId), has(UIA_IsValuePatternAvailablePropertyId),
        has(UIA_IsTogglePatternAvailablePropertyId), has(UIA_IsExpandCollapsePatternAvailablePropertyId), has(UIA_IsSelectionItemPatternAvailablePropertyId));
    let (scroll, scroll_item, range) = (has(UIA_IsScrollPatternAvailablePropertyId), has(UIA_IsScrollItemPatternAvailablePropertyId), has(UIA_IsRangeValuePatternAvailablePropertyId));
    let legacy = has(UIA_IsLegacyIAccessiblePatternAvailablePropertyId)
        && cached_text(element, UIA_LegacyIAccessibleDefaultActionPropertyId).is_some_and(|action| !action.trim().is_empty());
    let read_only = has(UIA_ValueIsReadOnlyPropertyId);
    let offscreen = has(UIA_IsOffscreenPropertyId);
    let focused = has(UIA_HasKeyboardFocusPropertyId);
    // En un contenedor, «tiene el foco» (porque lo tiene un hijo) o «fuera de
    // pantalla» (un menú emergente) son ruido: lo que importa es el control.
    let container = is_container(role);
    let focused = focused && !container;
    let offscreen = offscreen && !container;
    let mut states = Vec::new();
    if !has(UIA_IsEnabledPropertyId) {
        states.push("disabled");
    }
    if focused {
        states.push("focused");
    }
    if offscreen {
        states.push("offscreen");
    }
    if password {
        states.push("password");
    }
    if toggle {
        states.push(match cached_i32(element, UIA_ToggleToggleStatePropertyId) {
            Some(1) => "checked",
            Some(2) => "mixed",
            _ => "unchecked",
        });
    }
    let expanded = cached_i32(element, UIA_ExpandCollapseExpandCollapseStatePropertyId);
    if expand {
        match expanded {
            Some(0) => states.push("collapsed"),
            Some(1 | 2) => states.push("expanded"),
            _ => {}
        }
    }
    if select && has(UIA_SelectionItemIsSelectedPropertyId) {
        states.push("selected");
    }
    if value && read_only {
        states.push("readonly");
    }
    let mut actions = Vec::new();
    if invoke || (legacy && !toggle && !select && !expand) {
        actions.push("click");
    }
    if toggle {
        actions.push("toggle");
    }
    // Las acciones son nombres de herramientas: plegar es expand con collapse:true
    // (el estado expanded/collapsed ya va en la línea).
    if expand && expanded != Some(3) {
        actions.push("expand");
    }
    if select {
        actions.push("select");
    }
    let writable = value && !read_only && !password && takes_text(role);
    // Añadir texto es set_value con append:true.
    if writable || range {
        actions.push("set_value");
    }
    if scroll {
        actions.push("scroll");
    }
    if scroll_item && offscreen {
        actions.push("scroll_to");
    }
    let value_text = if password || role == "hyperlink" {
        None
    } else if value {
        cached_text(element, UIA_ValueValuePropertyId).filter(|text| !text.is_empty() && text != &name)
    } else if range {
        cached(element, UIA_RangeValueValuePropertyId).and_then(|value| f64::try_from(&value).ok()).map(|number| number.to_string())
    } else {
        None
    };
    let editable = matches!(role, "edit" | "document") && has(UIA_IsKeyboardFocusablePropertyId);
    Described {
        referenced: !actions.is_empty() || editable || focused || super::collection_role(role),
        node: Node { depth: 0, reference: None, role, name, value: value_text, states, actions },
    }
}

fn cached_role(element: &IUIAutomationElement) -> &'static str {
    role(unsafe { element.CachedControlType() }.unwrap_or(UIA_CustomControlTypeId))
}

fn class_name(window: isize) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(HWND(window as _), &mut buffer) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

/// Ventanas de contenido de Chromium y Electron dentro de una ventana.
fn render_hosts(window: isize) -> Vec<isize> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<isize>)).push(hwnd.0 as isize) };
        true.into()
    }
    let mut children: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(HWND(window as _)), Some(collect), LPARAM(&mut children as *mut Vec<isize> as isize));
    }
    children.into_iter().filter(|child| class_name(*child) == "Chrome_RenderWidgetHostHWND").collect()
}

enum Outcome {
    Done(&'static str),
    Unsupported,
    /// Sigue en curso (p. ej. un botón que abrió un diálogo modal y espera a que se cierre).
    Pending,
}

/// Corre una acción en otro hilo y espera como mucho 2,5 s: la llamada de UI
/// Automation puede quedarse esperando a la aplicación.
fn bounded(element: &IUIAutomationElement, action: fn(&IUIAutomationElement) -> windows::core::Result<Option<&'static str>>) -> Result<Outcome, ToolError> {
    let agile = AgileReference::new(element).map_err(failure)?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let _ = sender.send(agile.resolve().and_then(|element| action(&element)));
    });
    match receiver.recv_timeout(Duration::from_millis(2_500)) {
        Ok(Ok(Some(method))) => Ok(Outcome::Done(method)),
        Ok(Ok(None)) => Ok(Outcome::Unsupported),
        Ok(Err(error)) => Err(failure(error)),
        Err(_) => Ok(Outcome::Pending),
    }
}

/// Botón clásico (Win32 o WinForms): su propia ventana, de clase BUTTON.
fn classic_button(element: &IUIAutomationElement) -> Option<HWND> {
    let handle = unsafe { element.CurrentNativeWindowHandle() }.ok().filter(|handle| !handle.is_invalid())?;
    let kind = unsafe { element.CurrentControlType() }.ok()?;
    (kind == UIA_ButtonControlTypeId && class_name(handle.0 as isize).to_ascii_uppercase().contains("BUTTON")).then_some(handle)
}

/// Lo que haría un clic, con el primer patrón que tenga el elemento.
fn activate(element: &IUIAutomationElement) -> windows::core::Result<Option<&'static str>> {
    unsafe {
        // Un botón clásico recibe el clic como mensaje encolado, igual que el de un
        // ratón: si abre un diálogo modal, la aplicación sigue atendiendo a UI
        // Automation (con Invoke se quedaba esperando a que se cerrara el diálogo).
        if let Some(button) = classic_button(element) {
            PostMessageW(Some(button), BM_CLICK, WPARAM(0), LPARAM(0))?;
            return Ok(Some("button message"));
        }
        if let Some(pattern) = pattern::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId) {
            pattern.Invoke()?;
            Ok(Some("invoked"))
        } else if let Some(pattern) = pattern::<IUIAutomationTogglePattern>(element, UIA_TogglePatternId) {
            pattern.Toggle()?;
            Ok(Some("toggled"))
        } else if let Some(pattern) = pattern::<IUIAutomationSelectionItemPattern>(element, UIA_SelectionItemPatternId) {
            pattern.Select()?;
            Ok(Some("selected"))
        } else if let Some(pattern) = pattern::<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId) {
            if pattern.CurrentExpandCollapseState()? == ExpandCollapseState_Collapsed {
                pattern.Expand()?;
                Ok(Some("expanded"))
            } else {
                pattern.Collapse()?;
                Ok(Some("collapsed"))
            }
        } else if let Some(pattern) = pattern::<IUIAutomationLegacyIAccessiblePattern>(element, UIA_LegacyIAccessiblePatternId) {
            pattern.DoDefaultAction()?;
            Ok(Some("default action"))
        } else {
            Ok(None)
        }
    }
}

fn context_menu(element: &IUIAutomationElement) -> windows::core::Result<Option<&'static str>> {
    let Ok(element) = element.cast::<IUIAutomationElement3>() else { return Ok(None) };
    unsafe { element.ShowContextMenu() }?;
    Ok(Some("context menu"))
}

fn open_element(element: &IUIAutomationElement) -> windows::core::Result<Option<&'static str>> {
    let Some(pattern) = pattern::<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId) else { return Ok(None) };
    unsafe { pattern.Expand() }?;
    Ok(Some("expanded"))
}

fn close_element(element: &IUIAutomationElement) -> windows::core::Result<Option<&'static str>> {
    let Some(pattern) = pattern::<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId) else { return Ok(None) };
    unsafe { pattern.Collapse() }?;
    Ok(Some("collapsed"))
}

/// Pulsa y suelta una combinación con el teclado real (modificadores primero).
fn send_combo(combo: &keys::Combo) {
    let key = |code: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(code), wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 },
        },
    };
    let mut inputs: Vec<INPUT> = combo.modifiers.iter().map(|code| key(*code, false)).collect();
    inputs.push(key(combo.key, false));
    inputs.push(key(combo.key, true));
    inputs.extend(combo.modifiers.iter().rev().map(|code| key(*code, true)));
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

/// Rueda del ratón como mensaje a una ventana, en un punto de la pantalla: no
/// mueve el puntero de la persona. Para apps sin desplazamiento por
/// accesibilidad (Qt y otras). `notches` > 0 sube (o va a la derecha en horizontal).
fn post_wheel(window: isize, (x, y): (i32, i32), notches: i32, horizontal: bool) -> windows::core::Result<()> {
    let message = if horizontal { WM_MOUSEHWHEEL } else { WM_MOUSEWHEEL };
    let delta = if notches > 0 { WHEEL_NOTCH } else { -WHEEL_NOTCH };
    let wparam = WPARAM((delta as i16 as u16 as usize) << 16);
    let lparam = LPARAM(((y as i16 as u16 as isize) << 16) | x as i16 as u16 as isize);
    for _ in 0..notches.abs() {
        unsafe { PostMessageW(Some(HWND(window as _)), message, wparam, lparam) }?;
        sleep(Duration::from_millis(15));
    }
    Ok(())
}

/// Rectángulo de una ventana en la pantalla.
fn window_rect(window: isize) -> Option<RECT> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(HWND(window as _), &mut rect) }.ok().map(|()| rect)
}

/// Dónde girar la rueda: el centro de la parte visible del elemento dentro de la
/// ventana, o el centro de la ventana si el elemento no se ve.
pub(super) fn wheel_point(element: Option<RECT>, window: RECT) -> (i32, i32) {
    if let Some(rect) = element {
        let (left, top, right, bottom) = (rect.left.max(window.left), rect.top.max(window.top), rect.right.min(window.right), rect.bottom.min(window.bottom));
        if right - left > 4 && bottom - top > 4 {
            return ((left + right) / 2, (top + bottom) / 2);
        }
    }
    ((window.left + window.right) / 2, (window.top + window.bottom) / 2)
}

/// El elemento se ve dentro de su ventana (su centro cae en ella).
pub(super) fn inside(rect: RECT, window: RECT) -> bool {
    let (x, y) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    rect.right > rect.left && rect.bottom > rect.top && x > window.left && x < window.right && y > window.top && y < window.bottom
}

/// Hay contenido fuera de la ventana (debajo, encima o a un lado): solo entonces
/// tiene sentido la rueda. En un reproductor, un mapa o un visor de imágenes, sin
/// nada fuera, la rueda cambiaría el volumen o el zoom.
pub(super) fn beyond(rects: &[RECT], window: RECT) -> bool {
    rects.iter().any(|rect| rect.right > rect.left && rect.bottom > rect.top && !inside(*rect, window))
}

/// Cuánto se movió el contenido entre dos lecturas de posiciones: el
/// desplazamiento más común de los elementos que siguen ahí ((0, 0) si nada).
pub(super) fn moved(before: &HashMap<String, (i32, i32)>, after: &HashMap<String, (i32, i32)>) -> (i32, i32) {
    let mut counts: HashMap<(i32, i32), usize> = HashMap::new();
    for (name, old) in before {
        if let Some(new) = after.get(name) {
            let shift = (new.0 - old.0, new.1 - old.1);
            if shift != (0, 0) {
                *counts.entry(shift).or_insert(0) += 1;
            }
        }
    }
    let few = before.len() < 4;
    counts.into_iter().filter(|(_, count)| few || *count >= 2).max_by_key(|(_, count)| *count).map_or((0, 0), |(shift, _)| shift)
}

/// El texto de un elemento de texto estático (no de un control), si tiene.
fn static_text(node: &Node) -> Option<String> {
    (node.role == "text").then(|| node.name.trim().to_owned()).filter(|name| !name.is_empty())
}

/// Nombre de archivo sin carpeta ni extensión, en minúsculas: «notepad», «poema».
pub(super) fn stem(text: &str) -> String {
    let file = text.trim().rsplit(['\\', '/']).next().unwrap_or("");
    file.rsplit_once('.').map_or(file, |(base, _)| base).trim().to_lowercase()
}

/// Valor y estados de un elemento, para saber si cambió tras una acción.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Signature {
    pub(super) value: Option<String>,
    pub(super) states: Vec<&'static str>,
}
impl Signature {
    fn of(node: &Node) -> Self {
        Self { value: node.value.clone(), states: node.states.clone() }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Change {
    Same,
    /// Cambió su valor, ganó un estado (foco, marcado, desplegado…) o dejó de estar desactivado.
    Changed,
    /// Entró en la pantalla (al desplazar).
    Shown,
}

/// Qué le pasó a un elemento que ya estaba. Perder el foco o la selección, o
/// salir de la pantalla, no cuenta: ya lo dice el elemento que los ganó.
pub(super) fn change(before: &Signature, after: &Signature) -> Change {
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

/// Lo que había antes de una acción, para decir después qué cambió.
#[derive(Clone)]
struct Before {
    window: isize,
    fingerprinted: bool,
    read_time: Duration,
    title: Option<String>,
    /// Por clave (ruta de rol y nombre), el valor y los estados de cada elemento.
    entries: HashMap<String, VecDeque<Signature>>,
    /// Textos estáticos visibles (cuántas veces aparece cada uno): un mensaje
    /// nuevo tras una acción («Guardado», «Campo obligatorio») se informa.
    texts: HashMap<String, usize>,
    windows: HashSet<isize>,
}

#[derive(Clone)]
struct Target {
    element: IUIAutomationElement,
    window: isize,
}

struct WindowInfo {
    hwnd: isize,
    title: String,
    app: String,
    state: Option<i32>,
}

/// Ventanas de primer nivel visibles, con la API clásica (milisegundos, frente
/// a cientos con UI Automation). Sin las ocultas por el sistema (cloaked).
fn top_windows() -> Vec<(isize, String, u32, i32)> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<isize>)).push(hwnd.0 as isize) };
        true.into()
    }
    let mut handles: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut Vec<isize> as isize));
    }
    // El marco naranja de Trex no es una ventana de la persona.
    handles.into_iter().filter_map(window_facts).filter(|facts| {
        let class = class_name(facts.0);
        class != HIGHLIGHT_CLASS && !crate::aura::is_aura_class(&class)
    }).collect()
}

fn executable_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size);
        let _ = CloseHandle(handle);
        result.ok()?;
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        path.rsplit(['\\', '/']).next().map(str::to_lowercase)
    }
}

/// Native window identities only. Never infer the application from a page title.
pub(crate) fn visible_process_windows(exe: &str) -> Vec<(usize, u32)> {
    top_windows().into_iter().filter_map(|(hwnd, _, pid, state)| {
        (state != 2 && executable_name(pid).as_deref() == Some(exe)).then_some((hwnd as usize, pid))
    }).collect()
}

/// Título, proceso y estado de una ventana visible con título; None si no lo es.
fn window_facts(handle: isize) -> Option<(isize, String, u32, i32)> {
    let hwnd = HWND(handle as _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, size_of::<u32>() as u32).is_ok() && cloaked != 0 {
            return None;
        }
        let length = GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return None;
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut buffer);
        let title = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
        if title.trim().is_empty() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let state = if IsIconic(hwnd).as_bool() { 2 } else if IsZoomed(hwnd).as_bool() { 1 } else { 0 };
        Some((handle, title, pid, state))
    }
}
impl WindowInfo {
    fn line(&self, foreground: isize) -> String {
        let mut line = format!("w{:X} {} {}", self.hwnd, self.app, quote(&self.title, 100));
        match self.state {
            Some(1) => line.push_str(" maximized"),
            Some(2) => line.push_str(" minimized"),
            _ => {}
        }
        if self.hwnd == foreground {
            line.push_str(" foreground");
        }
        line
    }
}

pub struct UiaEngine {
    fast: Option<fast::Session>,
    automation: IUIAutomation,
    view: IUIAutomationCondition,
    walker: IUIAutomationTreeWalker,
    /// Subárbol completo (snapshot).
    tree: IUIAutomationCacheRequest,
    /// Un elemento (find, get).
    single: IUIAutomationCacheRequest,
    /// Nombre y posición (desplazamientos).
    places: IUIAutomationCacheRequest,
    keeps_focus: bool,
    refs: HashMap<String, Target>,
    history: super::RefHistory<(isize, u32)>,
    scope: super::WindowScope,
    batch_activity: Vec<super::Activity>,
    kept: VecDeque<u32>,
    next: u32,
    process_names: HashMap<u32, String>,
    /// Atajos de teclado permitidos en Ajustes.
    keyboard: bool,
    locks: Locks,
    highlighter: Option<Highlighter>,
    highlight_started: bool,
    /// Ventanas de Chromium/Electron a las que ya se pidió el árbol.
    woken: HashMap<isize, Instant>,
    /// Último atajo enviado por Trex (ticks de inicio y fin), para no tomarlo por la persona.
    own_input: Option<(u32, u32)>,
    /// Dentro de un lote: cada paso no informa cambios (lo hace el lote al final).
    quiet: bool,
    /// La ventana de la acción en curso (para la cinta del aura).
    acting: isize,
}

impl UiaEngine {
    pub fn new(keyboard: bool) -> anyhow::Result<Self> {
        Self::configured(keyboard, false)
    }

    pub fn configured(keyboard: bool, fast: bool) -> anyhow::Result<Self> {
        unsafe {
            // Coordenadas físicas en todas las pantallas: el resaltado coincide con el elemento.
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // S_FALSE (ya iniciado) también vale.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let automation: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            let keeps_focus = automation.cast::<IUIAutomation6>().and_then(|six| six.SetAutoSetFocus(false)).is_ok();
            if let Ok(two) = automation.cast::<IUIAutomation2>() {
                let _ = two.SetConnectionTimeout(3_000);
                let _ = two.SetTransactionTimeout(6_000);
            }
            let view = automation.ControlViewCondition()?;
            let walker = automation.ControlViewWalker()?;
            let tree = automation.CreateCacheRequest()?;
            let single = automation.CreateCacheRequest()?;
            for id in TREE_PROPERTIES {
                tree.AddProperty(id)?;
                single.AddProperty(id)?;
            }
            let places = automation.CreateCacheRequest()?;
            places.AddProperty(UIA_NamePropertyId)?;
            places.AddProperty(UIA_BoundingRectanglePropertyId)?;
            tree.SetTreeScope(TreeScope_Subtree)?;
            tree.SetTreeFilter(&view)?;
            Ok(Self { fast: fast.then(fast::Session::default), automation, view, walker, tree, single, places, keeps_focus, refs: HashMap::new(), history: Default::default(), scope: Default::default(), batch_activity: Vec::new(), kept: VecDeque::new(), next: 0, process_names: HashMap::new(),
                keyboard, locks: Locks::default(), highlighter: None, highlight_started: false, woken: HashMap::new(), own_input: None, quiet: false, acting: 0 })
        }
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
        self.require_shared(target.window)?;
        Ok(target)
    }

    fn process_name(&mut self, pid: u32) -> String {
        if let Some(name) = self.process_names.get(&pid) {
            return name.clone();
        }
        let name = executable_name(pid).unwrap_or_else(|| format!("pid{pid}"));
        self.process_names.insert(pid, name.clone());
        name
    }

    fn info(&mut self, (hwnd, title, pid, state): (isize, String, u32, i32)) -> WindowInfo {
        let app = self.process_name(pid);
        WindowInfo { hwnd, title, app, state: Some(state) }
    }

    fn shared_owner(&self, window: isize) -> Option<isize> {
        let (_, pid, _) = window_identity(window)?;
        let mut current = window;
        for _ in 0..12 {
            let (identity, owner_pid, _) = window_identity(current)?;
            if owner_pid != pid { return None; }
            if self.scope.allows(&identity) { return Some(current); }
            current = unsafe { GetWindow(HWND(current as _), GW_OWNER) }.ok()?.0 as isize;
        }
        None
    }

    fn require_shared(&self, window: isize) -> Result<(), ToolError> {
        if self.scope.restricted() && self.shared_owner(window).is_none() {
            return Err(ToolError::new("WINDOW_SCOPE", "This window is not shared with this chat."));
        }
        Ok(())
    }

    fn windows(&mut self) -> Result<Vec<WindowInfo>, ToolError> {
        let allowed: Vec<_> = top_windows().into_iter().filter(|facts| self.require_shared(facts.0).is_ok()).collect();
        Ok(allowed.into_iter().map(|facts| self.info(facts)).collect())
    }

    pub(super) fn inventory(&mut self) -> Result<Value, ToolError> {
        Ok(serde_json::json!(self.windows()?.into_iter().filter_map(|window| {
            let (token, _, _) = window_identity(window.hwnd)?;
            Some(serde_json::json!({"token": token, "app": window.app, "title": window.title}))
        }).collect::<Vec<_>>()))
    }

    /// El elemento de UI Automation de una ventana.
    fn element(&self, window: &WindowInfo) -> Result<IUIAutomationElement, ToolError> {
        unsafe { self.automation.ElementFromHandle(HWND(window.hwnd as _)) }.map_err(failure)
    }

    /// Ventana por `window_id` o por `app` (proceso o parte del título, si solo coincide una).
    fn resolve_window(&mut self, args: &Value) -> Result<WindowInfo, ToolError> {
        if let Some(id) = args["window_id"].as_str() {
            let hwnd = isize::from_str_radix(id.trim_start_matches(['w', 'W']), 16)
                .map_err(|_| ToolError::new("INVALID_ARGS", format!("Invalid window_id {id}.")))?;
            self.require_shared(hwnd)?;
            return window_facts(hwnd).map(|facts| self.info(facts))
                .ok_or_else(|| ToolError::new("NOT_FOUND", format!("Window {id} is no longer open. Use a11y_list_windows.")));
        }
        let windows = self.windows()?;
        let Some(app) = args["app"].as_str().map(str::to_lowercase).filter(|app| !app.trim().is_empty()) else {
            return Err(ToolError::new("INVALID_ARGS", "Pass window_id or app (see a11y_list_windows)."));
        };
        let bare = app.trim_end_matches(".exe").to_owned();
        let matches: Vec<_> = windows
            .into_iter()
            .filter(|window| window.app.trim_end_matches(".exe") == bare || window.title.to_lowercase().contains(&app))
            .collect();
        match matches.len() {
            0 => Err(ToolError::new("NOT_FOUND", format!("No open window matches {app}. Use a11y_list_windows or a11y_launch."))),
            1 => Ok(matches.into_iter().next().unwrap()),
            _ => {
                let foreground = foreground();
                let list = matches.iter().take(8).map(|window| window.line(foreground)).collect::<Vec<_>>().join("\n");
                Err(ToolError::new("AMBIGUOUS", format!("Several windows match {app}; pass window_id:\n{list}")))
            }
        }
    }

    /// No actuar sobre la ventana que la persona está usando ahora mismo, ni
    /// sobre la que usa otro agente de Trex.
    /// Si la persona la está usando, se espera un poco a que haga una pausa.
    fn guard(&mut self, window: isize) -> Result<isize, ToolError> {
        self.require_shared(window)?;
        let deadline = Instant::now() + PAUSE_WAIT;
        let mut waiting = false;
        while user_active(foreground(), window, self.idle_ms()) && Instant::now() < deadline {
            if !waiting {
                // La cinta se para y lo dice mientras la persona usa la ventana.
                crate::aura::window_wait(window);
                waiting = true;
            }
            sleep(Duration::from_millis(100));
        }
        let (front, idle) = (foreground(), self.idle_ms());
        if user_active(front, window, idle) {
            return Err(ToolError::new("USER_ACTIVE", format!(
                "The user kept working in this window for {} s (last input {idle} ms ago). Nothing was done; wait a few seconds with a11y_wait and retry.",
                PAUSE_WAIT.as_secs())));
        }
        self.claim(window)?;
        crate::aura::window_act(window, None);
        self.acting = window;
        Ok(front)
    }

    fn idle_ms(&self) -> u32 {
        user_idle(unsafe { GetTickCount() }, last_input_tick(), self.own_input)
    }

    /// Tras una acción: si la aplicación activó una de sus ventanas (un diálogo)
    /// y la persona no tocó nada mientras, el foco vuelve a la ventana que usaba.
    fn settle_focus(&self, user_window: isize, target: isize, started: Instant) -> String {
        let now = foreground();
        if now == user_window || now == 0 {
            return String::new();
        }
        let app_took_it = !same_process(user_window, target) && same_process(now, target)
            && u128::from(self.idle_ms()) >= started.elapsed().as_millis();
        if !app_took_it {
            return if now == target { " Note: the window came to the front.".into() } else { String::new() };
        }
        if self.restore_focus(user_window) {
            " The application activated one of its windows; the focus went back to the user's window.".into()
        } else {
            format!(" Note: the application activated w{now:X} and kept the focus.")
        }
    }

    fn claim(&mut self, window: isize) -> Result<(), ToolError> {
        self.locks.claim(window).map_err(|owner| ToolError::new("WINDOW_BUSY", format!(
            "Another Trex agent (process {owner}) is working in this window. Nothing was done; use another window or try again in a minute.")))
    }

    /// Marca en pantalla dónde se va a actuar, si el elemento se ve, y lo dice en la cinta.
    fn mark(&mut self, element: &IUIAutomationElement, label: &str) {
        if let Some(session) = &mut self.fast {
            session.revision = session.signal().map_or(0, |signal| signal.revision());
        }
        crate::aura::window_act(self.acting, Some(label));
        if !self.highlight_started {
            self.highlight_started = true;
            self.highlighter = Highlighter::start();
        }
        let Some(highlighter) = &self.highlighter else { return };
        if unsafe { element.CurrentIsOffscreen() }.map(|value| value.as_bool()).unwrap_or(true) {
            return;
        }
        if let Ok(rect) = unsafe { element.CurrentBoundingRectangle() } {
            highlighter.show(rect);
        }
    }

    /// Chromium y Electron solo construyen su árbol de accesibilidad cuando un
    /// cliente lo pide: se lo pedimos una vez por ventana. true si se acaba de pedir.
    fn wake_chromium(&mut self, window: isize) -> bool {
        if self.woken.contains_key(&window) || !class_name(window).starts_with("Chrome_WidgetWin") {
            return false;
        }
        for host in render_hosts(window) {
            // OBJID_CLIENT y UiaRootObjectId.
            for object in [-4isize, -25] {
                unsafe {
                    SendMessageTimeoutW(HWND(host as _), WM_GETOBJECT, WPARAM(0), LPARAM(object), SMTO_ABORTIFHUNG, 500, None);
                }
            }
        }
        self.woken.insert(window, Instant::now());
        true
    }

    /// Recorre una ventana o un elemento con una sola llamada entre procesos.
    fn walk(&mut self, root: &IUIAutomationElement, window: isize, interactive_only: bool, max_depth: usize, max_elements: usize) -> Result<Walk, ToolError> {
        self.walk_elements(root, window, interactive_only, max_depth, max_elements, false)
    }

    fn walk_elements(&mut self, root: &IUIAutomationElement, window: isize, interactive_only: bool, max_depth: usize, max_elements: usize, all_nodes: bool) -> Result<Walk, ToolError> {
        let started = Instant::now();
        let result = self.read_tree(root, window, interactive_only, max_depth, max_elements, all_nodes);
        self.record_read(started);
        result
    }

    fn record_read(&mut self, started: Instant) {
        if let Some(session) = &mut self.fast {
            session.metrics.read += started.elapsed();
            session.metrics.reads += 1;
        }
    }

    fn read_tree(&mut self, root: &IUIAutomationElement, window: isize, interactive_only: bool, max_depth: usize, max_elements: usize, all_nodes: bool) -> Result<Walk, ToolError> {
        let waking = self.wake_chromium(window);
        let read = || {
            let cached = unsafe { root.BuildUpdatedCache(&self.tree) }.map_err(failure)?;
            let mut walk = Walk { interactive_only, all_nodes, max_depth, max_elements, entries: Vec::new(), truncated: false, depth_limited: false, populated_document: false };
            walk.children(&cached, 0, 0, "", "");
            Ok(walk)
        };
        if waking {
            let started = self.woken[&window];
            for delay in [Duration::from_millis(120), CHROMIUM_WARMUP] {
                if let Ok(walk) = read() {
                    if walk.populated_document || started.elapsed() >= CHROMIUM_WARMUP {
                        return Ok(walk);
                    }
                }
                sleep(delay.saturating_sub(started.elapsed()));
            }
        }
        read()
    }

    /// Da referencia a lo que tiene acciones y lo convierte en líneas.
    fn render(&mut self, entries: Vec<Entry>, window: isize, id: u32, base_depth: usize, counter: &mut usize) -> Vec<String> {
        let mut lines = Vec::new();
        for entry in entries {
            *counter += 1;
            let mut node = entry.node;
            node.depth = node.depth.saturating_sub(base_depth);
            if entry.referenced {
                let reference = format!("@s{id}:e{counter}");
                node.reference = Some(reference.clone());
                self.remember_ref(reference, Target { element: entry.element, window }, &node, Some(&entry.locator_path));
            }
            lines.push(format_node(&node));
        }
        lines
    }

    fn before(&mut self, window: isize) -> Before {
        if self.quiet {
            return Before { window, fingerprinted: false, read_time: Duration::ZERO, title: None, entries: HashMap::new(), texts: HashMap::new(), windows: HashSet::new() };
        }
        self.observe(window);
        if let Some(mut cached) = self.take_baseline(window) {
            cached.title = window_facts(window).map(|facts| facts.1);
            cached.windows = top_windows().into_iter().map(|facts| facts.0).collect();
            return cached;
        }
        let started = Instant::now();
        let mut entries: HashMap<String, VecDeque<Signature>> = HashMap::new();
        let mut texts: HashMap<String, usize> = HashMap::new();
        let walk = unsafe { self.automation.ElementFromHandle(HWND(window as _)) }.ok().and_then(|root| self.walk(&root, window, false, 25, 1_500).ok());
        for entry in walk.map(|walk| walk.entries).unwrap_or_default() {
            if entry.referenced {
                entries.entry(entry.key).or_default().push_back(Signature::of(&entry.node));
            } else if let Some(name) = static_text(&entry.node) {
                *texts.entry(name).or_insert(0) += 1;
            }
        }
        Before { window, fingerprinted: false, read_time: started.elapsed(), title: window_facts(window).map(|facts| facts.1), entries, texts, windows: top_windows().into_iter().map(|facts| facts.0).collect() }
    }

    /// Ventanas que no estaban, con sus elementos (y referencias). Tras una
    /// acción se omiten las del propio Windows (avisos y ventanas emergentes del shell).
    fn new_windows(&mut self, known: &HashSet<isize>, slot: &mut Option<u32>, counter: &mut usize) -> String {
        const SHELL: [&str; 6] = ["explorer.exe", "shellexperiencehost.exe", "searchhost.exe", "textinputhost.exe", "startmenuexperiencehost.exe", "lockapp.exe"];
        let front = foreground();
        let mut text = String::new();
        let fresh: Vec<_> = top_windows().into_iter().filter(|facts| !known.contains(&facts.0) && self.require_shared(facts.0).is_ok()).collect();
        let mut shown = 0;
        for facts in fresh {
            if shown == 3 {
                break;
            }
            let info = self.info(facts);
            if SHELL.contains(&info.app.as_str()) || info.title == "PopupHost" {
                continue;
            }
            shown += 1;
            text.push_str(&format!("\nNew window {}", info.line(front)));
            if self.scope.restricted() {
                if let Some(owner) = self.shared_owner(info.hwnd).filter(|&owner| owner != info.hwnd) {
                    text.push_str(&format!(" (dialog of shared window w{owner:X})"));
                }
            }
            let Ok(root) = self.element(&info) else { continue };
            let Ok(walk) = self.walk(&root, info.hwnd, true, 25, NEW_WINDOW_LINES) else { continue };
            if walk.entries.is_empty() {
                continue;
            }
            let id = *slot.get_or_insert_with(|| self.begin_snapshot());
            let lines = self.render(walk.entries, info.hwnd, id, 0, counter);
            text.push_str(&format!(" (snapshot s{id}):\n{}", lines.join("\n")));
        }
        text
    }

    /// Qué cambió tras una acción: el título, elementos nuevos, elementos que
    /// cambiaron (valor, estado, foco) o entraron en pantalla, y ventanas nuevas.
    /// `acted` es el elemento sobre el que se actuó: su resultado ya está en la respuesta.
    fn changes(&mut self, before: Before, acted: Option<&IUIAutomationElement>) -> String {
        self.changes_except(before, acted.map(std::slice::from_ref).unwrap_or_default())
    }

    fn changes_after_dispatch(&mut self, before: Before, acted: &[IUIAutomationElement]) -> String {
        if self.quiet {
            return String::new();
        }
        let deadline = Instant::now() + Duration::from_millis(250);
        if before.read_time <= Duration::from_millis(50) {
            if let Some((signal, revision)) = self.fast.as_ref().and_then(|session| Some((session.signal()?, session.revision))) {
                if signal.wait(revision, Duration::from_millis(40)) {
                    self.fast.as_mut().unwrap().metrics.wakes += 1;
                }
                sleep(Duration::from_millis(10));
            } else {
                sleep(Duration::from_millis(50));
            }
            let report = self.changes_except(before.clone(), acted);
            if (!report.is_empty() && report != NO_CHANGE) || Instant::now() >= deadline {
                return report;
            }
        }
        sleep(deadline.saturating_duration_since(Instant::now()));
        self.changes_except(before, acted)
    }

    /// Como `changes`, sin los elementos sobre los que se actuó (un lote actúa sobre varios).
    fn changes_except(&mut self, before: Before, acted: &[IUIAutomationElement]) -> String {
        if self.quiet {
            return String::new();
        }
        let mut slot = None;
        let mut counter = 0;
        let mut text = String::new();
        if let Some((_, title, _, _)) = window_facts(before.window) {
            let retitled = before.title.as_ref().is_some_and(|old| *old != title);
            if retitled {
                text.push_str(&format!("\nWindow title is now {}.", quote(&title, 100)));
            }
            let revision = self.fast.as_mut().and_then(|session| session.begin_read());
            let started = Instant::now();
            let walk = unsafe { self.automation.ElementFromHandle(HWND(before.window as _)) }
                .ok()
                .and_then(|root| self.walk(&root, before.window, false, 25, 1_500).ok());
            if let Some(walk) = walk {
                if let Some(revision) = revision {
                    self.remember_baseline(before.window, revision, started, &walk);
                }
                let mut remaining = before.entries;
                let mut texts = before.texts;
                let cache = self.fast.as_ref().filter(|_| before.fingerprinted);
                let (mut fresh, mut changed, mut shown) = (Vec::new(), Vec::new(), Vec::new());
                let mut new_texts: Vec<String> = Vec::new();
                for entry in walk.entries {
                    if !entry.referenced {
                        if let Some(name) = static_text(&entry.node) {
                            let key = cache.map(|session| session.fingerprint(&name));
                            match texts.get_mut(key.as_ref().unwrap_or(&name)) {
                                Some(count) if *count > 0 => *count -= 1,
                                _ if !new_texts.contains(&name) => new_texts.push(name),
                                _ => {}
                            }
                        }
                        continue;
                    }
                    let key = cache.map(|session| session.fingerprint(&entry.key));
                    match remaining.get_mut(key.as_ref().unwrap_or(&entry.key)).and_then(VecDeque::pop_front) {
                        None => fresh.push(entry),
                        Some(old) => match change(&old, &cache.map_or_else(|| Signature::of(&entry.node), |session| session.signature(&entry.node))) {
                            Change::Changed => changed.push(entry),
                            Change::Shown => shown.push(entry),
                            Change::Same => {}
                        },
                    }
                }
                if !acted.is_empty() {
                    changed.retain(|entry| !acted.iter().any(|acted| unsafe { self.automation.CompareElements(&entry.element, acted) }.is_ok_and(|same| same.as_bool())));
                }
                let gone: usize = remaining.values().map(VecDeque::len).sum();
                let quiet = fresh.is_empty() && changed.is_empty() && shown.is_empty() && new_texts.is_empty() && gone == 0 && !retitled;
                let window = before.window;
                self.section(&mut text, "New in the window", fresh, CHANGE_LINES, true, window, &mut slot, &mut counter);
                self.section(&mut text, "Changed", changed, CHANGED_LINES, false, window, &mut slot, &mut counter);
                self.section(&mut text, "Now visible", shown, CHANGE_LINES, true, window, &mut slot, &mut counter);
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
                    text.push_str(NO_CHANGE);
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

    /// Una parte del informe de cambios, con referencias del mismo snapshot.
    /// `tree` conserva la sangría relativa; si no, cada elemento va en su línea.
    #[allow(clippy::too_many_arguments)]
    fn section(&mut self, text: &mut String, title: &str, entries: Vec<Entry>, limit: usize, tree: bool, window: isize, slot: &mut Option<u32>,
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

    /// El elemento se ve dentro de su ventana.
    fn on_screen(&self, element: &IUIAutomationElement, window: isize) -> bool {
        match (unsafe { element.CurrentBoundingRectangle() }, window_rect(window)) {
            (Ok(rect), Some(frame)) => inside(rect, frame),
            _ => true,
        }
    }

    /// Nombre y posición de los elementos con nombre de una ventana, para saber
    /// si el contenido se movió.
    fn positions(&self, root: &IUIAutomationElement) -> HashMap<String, (i32, i32)> {
        let mut found = HashMap::new();
        let Ok(list) = (unsafe { root.FindAllBuildCache(TreeScope_Descendants, &self.view, &self.places) }) else { return found };
        for index in 0..unsafe { list.Length() }.unwrap_or(0) {
            let Ok(element) = (unsafe { list.GetElement(index) }) else { continue };
            let name = unsafe { element.CachedName() }.map(|name| name.to_string()).unwrap_or_default();
            let Ok(rect) = (unsafe { element.CachedBoundingRectangle() }) else { continue };
            if !name.trim().is_empty() && rect.right > rect.left {
                found.entry(name).or_insert((rect.left, rect.top));
            }
        }
        found
    }

    /// Rectángulos de todos los elementos de una ventana.
    fn rects(&self, root: &IUIAutomationElement) -> Vec<RECT> {
        let Ok(list) = (unsafe { root.FindAllBuildCache(TreeScope_Descendants, &self.view, &self.places) }) else { return Vec::new() };
        (0..unsafe { list.Length() }.unwrap_or(0))
            .filter_map(|index| unsafe { list.GetElement(index) }.ok())
            .filter_map(|element| unsafe { element.CachedBoundingRectangle() }.ok())
            .collect()
    }

    /// La ventana nativa que contiene un elemento (la suya o la de un antepasado).
    fn native_window(&self, element: &IUIAutomationElement, fallback: isize) -> isize {
        let mut current = Some(element.clone());
        for _ in 0..12 {
            let Some(item) = current else { break };
            if let Ok(handle) = unsafe { item.CurrentNativeWindowHandle() } {
                if !handle.is_invalid() {
                    return handle.0 as isize;
                }
            }
            current = unsafe { self.walker.GetParentElement(&item) }.ok();
        }
        fallback
    }

    /// El elemento o su antepasado más cercano que se puede desplazar en ese eje.
    fn scroller(&self, element: &IUIAutomationElement, horizontal: bool) -> Option<IUIAutomationScrollPattern> {
        let mut current = Some(element.clone());
        for _ in 0..10 {
            let item = current?;
            if let Some(pattern) = pattern::<IUIAutomationScrollPattern>(&item, UIA_ScrollPatternId) {
                if scrollable(&pattern, horizontal) {
                    return Some(pattern);
                }
            }
            current = unsafe { self.walker.GetParentElement(&item) }.ok();
        }
        None
    }

    /// El contenedor desplazable principal de una ventana: el más grande que se
    /// puede desplazar en ese eje.
    fn main_scroller(&self, root: &IUIAutomationElement, horizontal: bool) -> Option<IUIAutomationScrollPattern> {
        let condition = unsafe { self.automation.CreatePropertyCondition(UIA_IsScrollPatternAvailablePropertyId, &VARIANT::from(true)) }.ok()?;
        let list = unsafe { root.FindAllBuildCache(TreeScope_Subtree, &condition, &self.places) }.ok()?;
        let mut best: Option<(i64, IUIAutomationScrollPattern)> = None;
        for index in 0..unsafe { list.Length() }.unwrap_or(0) {
            let Ok(element) = (unsafe { list.GetElement(index) }) else { continue };
            let Some(pattern) = pattern::<IUIAutomationScrollPattern>(&element, UIA_ScrollPatternId) else { continue };
            if !scrollable(&pattern, horizontal) {
                continue;
            }
            let area = unsafe { element.CachedBoundingRectangle() }
                .map_or(0, |rect| i64::from(rect.right - rect.left).max(0) * i64::from(rect.bottom - rect.top).max(0));
            if best.as_ref().is_none_or(|(size, _)| area > *size) {
                best = Some((area, pattern));
            }
        }
        best.map(|(_, pattern)| pattern)
    }

    /// Devuelve el foco a la ventana que tenía la persona. true si lo consiguió.
    fn restore_focus(&self, window: isize) -> bool {
        if window == 0 || window_facts(window).is_none() {
            return false;
        }
        if let Ok(element) = unsafe { self.automation.ElementFromHandle(HWND(window as _)) } {
            let _ = unsafe { element.SetFocus() };
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while foreground() != window && Instant::now() < deadline {
            sleep(Duration::from_millis(20));
        }
        foreground() == window
    }

    fn focus_note(before: isize, window: isize) -> String {
        let after = foreground();
        if after == before || after == 0 {
            String::new()
        } else if after == window {
            " Note: the window came to the front.".into()
        } else {
            format!(" Note: the foreground window changed to w{after:X} (the application may have activated a dialog).")
        }
    }

    // --- Lectura -------------------------------------------------------------------

    fn list_windows(&mut self, args: &Value) -> ToolResult {
        let filter = args["app"].as_str().map(str::to_lowercase).filter(|text| !text.is_empty());
        let front = foreground();
        let lines: Vec<String> = self
            .windows()?
            .iter()
            .filter(|window| filter.as_ref().is_none_or(|text| window.app.contains(text.trim_end_matches(".exe")) || window.title.to_lowercase().contains(text)))
            .map(|window| window.line(front))
            .collect();
        Ok(if lines.is_empty() { "No matching windows.".into() } else { format!("{} windows (id app \"title\" state):\n{}", lines.len(), lines.join("\n")) })
    }

    fn snapshot(&mut self, args: &Value) -> ToolResult {
        if args["format"] == "collection" {
            return self.read_collection(args);
        }
        let interactive_only = args["interactive_only"].as_bool().unwrap_or(true);
        let max_depth = args["max_depth"].as_u64().unwrap_or(25).min(60) as usize;
        let max_elements = args["max_elements"].as_u64().unwrap_or(300).clamp(1, 1000) as usize;
        let (root, window, header) = if args["root"].is_string() {
            let target = self.target(&json_ref(&args["root"]))?;
            (target.element, target.window, format!("subtree of {}", args["root"].as_str().unwrap_or("")))
        } else {
            let info = self.resolve_window(args)?;
            let header = format!("window w{:X} {} ({})", info.hwnd, quote(&info.title, 100), info.app);
            (self.element(&info)?, info.hwnd, header)
        };
        crate::aura::window_look(window);
        if args["format"].as_str() == Some("text") {
            return self.read_text(&root, window, &header, args, max_depth);
        }
        let started = Instant::now();
        let mut walk = self.walk(&root, window, interactive_only, max_depth, max_elements)?;
        // Chromium/Electron recién despertado tarda un momento en construir su árbol.
        if walk.entries.len() <= 3 && !walk.truncated && !walk.depth_limited && !walk.populated_document
            && !args["root"].is_string() && self.woken.contains_key(&window) {
            sleep(Duration::from_millis(700));
            walk = self.walk(&root, window, interactive_only, max_depth, max_elements)?;
        }
        let id = self.begin_snapshot();
        let (count, truncated) = (walk.entries.len(), walk.truncated);
        if !args["root"].is_string() {
            self.learn_structure(window, &walk);
        }
        let lines = self.render(walk.entries, window, id, 0, &mut 0);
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

    /// El texto visible de una ventana o de una parte, sin referencias, por
    /// páginas de líneas: lo más barato para leer una página o un documento.
    fn read_collection(&mut self, args: &Value) -> ToolResult {
        let target = self.target(&json_ref(&args["root"]))?;
        let role = role(unsafe { target.element.CurrentControlType() }.map_err(failure)?);
        if !super::collection_role(role) {
            return Err(ToolError::new("INVALID_ARGS", "Use root with a table, grid, list or tree ref."));
        }
        if let Some(grid) = pattern::<IUIAutomationGridPattern>(&target.element, UIA_GridPatternId) {
            return self.read_grid(&target, &grid, role, args);
        }
        let walk = self.walk(&target.element, target.window, false, 40, 5_000)?;
        let nodes: Vec<_> = walk.entries.iter().map(|entry| entry.node.clone()).collect();
        let id = self.begin_snapshot();
        super::collection_page(&nodes, role, args, walk.truncated, |index| {
            let entry = &walk.entries[index];
            let reference = format!("@s{id}:e{}", index + 1);
            self.remember_ref(reference.clone(), Target { element: entry.element.clone(), window: target.window }, &entry.node, None);
            reference
        })
    }

    fn read_grid(&mut self, target: &Target, grid: &IUIAutomationGridPattern, role: &str, args: &Value) -> ToolResult {
        let rows = unsafe { grid.CurrentRowCount() }.map_err(failure)?.max(0);
        let columns = unsafe { grid.CurrentColumnCount() }.map_err(failure)?.max(0);
        let (start, end) = super::grid_columns(args, columns);
        let id = self.begin_snapshot();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut next = 0;
        let mut describe_item = |element: IUIAutomationElement| {
            let cached = unsafe { element.BuildUpdatedCache(&self.single) }.ok()?;
            let node = describe(&cached).node;
            next += 1;
            let reference = format!("@s{id}:e{next}");
            self.remember_ref(reference.clone(), Target { element, window: target.window }, &node, None);
            Some(super::collection_item(&node, reference))
        };
        let headers = pattern::<IUIAutomationTablePattern>(&target.element, UIA_TablePatternId)
            .and_then(|table| unsafe { table.GetCurrentColumnHeaders() }.ok())
            .map(|headers| (start..end).map(|col| unsafe { headers.GetElement(col) }.ok().and_then(&mut describe_item).unwrap_or(Value::Null)).collect())
            .unwrap_or_default();
        super::grid_page(role, rows, columns, args, headers, |row, col| {
            if Instant::now() >= deadline { return None; }
            unsafe { grid.GetItem(row, col) }.ok().and_then(&mut describe_item)
        })
    }

    fn read_text(&mut self, root: &IUIAutomationElement, window: isize, header: &str, args: &Value, max_depth: usize) -> ToolResult {
        let limit = args["max_elements"].as_u64().unwrap_or(300).clamp(1, 1000) as usize;
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let walk = self.walk(root, window, false, max_depth, 5_000)?;
        let mut text: Vec<String> = Vec::new();
        for entry in &walk.entries {
            let node = &entry.node;
            let name = node.name.trim();
            // El valor de un documento o un enlace suele ser su dirección: no es texto que leer.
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
        Ok(result)
    }

    /// Varias acciones seguidas en una llamada, con un solo informe de cambios
    /// al final. Para en el primer fallo y dice qué pasos se completaron.
    fn check_guard_window(&mut self, bound: &WindowInfo, identity: &str, step: Option<&Value>) -> ToolResult {
        self.require_shared(bound.hwnd)?;
        if window_identity(bound.hwnd).is_none_or(|(current, _, _)| current != identity)
            || window_facts(bound.hwnd).is_none()
        {
            return Err(ToolError::new("WINDOW_CHANGED", "The guarded window is closed or changed identity."));
        }
        if let Some(step) = step {
            let destination = if step["ref_id"].is_string() { self.target(step)?.window } else { self.resolve_window(step)?.hwnd };
            if destination != bound.hwnd {
                return Err(ToolError::new("WINDOW_CHANGED", "This action points outside the guarded window."));
            }
        }
        if let Some(dialog) = self.windows()?.into_iter().find(|window| {
            let mut owner = window.hwnd;
            for _ in 0..12 {
                let Ok(parent) = (unsafe { GetWindow(HWND(owner as _), GW_OWNER) }) else { return false };
                owner = parent.0 as isize;
                if owner == bound.hwnd { return true; }
            }
            false
        }) {
            return Err(ToolError::new("DIALOG_OPEN", format!("An associated window is open: {}. Inspect it before continuing.", dialog.line(foreground()))));
        }
        Ok(String::new())
    }

    fn batch(&mut self, args: &Value, cancel: &AtomicBool) -> ToolResult {
        self.batch_activity.clear();
        if let Some(problem) = super::batch_problem(args, "full", self.keyboard) {
            return Err(ToolError::new("INVALID_ARGS", problem));
        }
        let mut steps = args["steps"].as_array().unwrap().clone();
        self.prepare_direct_steps(&mut steps, args["guard_window"].as_str())?;
        let guarded = args["guard_window"].as_str().map(|id| self.resolve_window(&serde_json::json!({"window_id": id}))).transpose()?;
        let identity = guarded.as_ref().map(|info| window_identity(info.hwnd).map(|(token, _, _)| token)
            .ok_or_else(|| ToolError::new("WINDOW_CHANGED", "Cannot confirm the guarded window identity."))).transpose()?;
        let window = guarded.as_ref().map(|info| info.hwnd).or_else(|| steps.iter().find_map(|step| {
            if step["ref_id"].is_string() {
                self.target(step).ok().map(|target| target.window)
            } else if step["window_id"].is_string() || step["app"].is_string() {
                self.resolve_window(step).ok().map(|info| info.hwnd)
            } else {
                None
            }
        }));
        let seen = window.map(|window| self.before(window));
        let acted: Vec<_> = steps.iter().filter_map(|step| self.target(step).ok()).map(|target| target.element).collect();
        self.quiet = true;
        let mut activity = Vec::<super::Activity>::new();
        let mut last_action = None::<usize>;
        let (done, failure) = super::execute_batch(&steps, guarded.is_some(), cancel, |event| match event {
            super::BatchEvent::Guard(step) => self.check_guard_window(guarded.as_ref().unwrap(), identity.as_deref().unwrap(), step),
            super::BatchEvent::Check(check, after) => {
                let result = self.wait(check, cancel);
                if after && result.is_ok() {
                    if let Some(index) = last_action { activity[index].outcome = "verified"; }
                }
                result
            }
            super::BatchEvent::Step(tool, step) => {
                last_action = None;
                let target = self.activity_target(tool, step);
                let result = self.execute_step(tool, step, cancel);
                if let Some(target) = target {
                    last_action = Some(activity.len());
                    activity.push(super::Activity::new(tool, target, step, result.as_deref().ok()));
                }
                if self.fast.is_some() && matches!(tool, "click" | "expand")
                    && result.as_ref().is_ok_and(|text| text.lines().next().is_some_and(|head| head.contains("still handling"))) {
                    return Err(ToolError::new("PENDING", "Action sent but still pending. Inspect the window; do not repeat it."));
                }
                result
            }
        });
        self.quiet = false;
        self.batch_activity = activity;
        let pending = guarded.is_none() && steps.iter().take(done.len()).rev()
            .filter_map(|step| step["tool"].as_str()).find(|tool| !super::READ_TOOLS.contains(tool))
            .is_some_and(|tool| matches!(tool, "click" | "expand" | "press"));
        let report = seen.map(|seen| {
            if pending { self.changes_after_dispatch(seen, &acted) } else { self.changes_except(seen, &acted) }
        }).unwrap_or_default();
        let completed = if done.is_empty() { "none".to_owned() } else { format!("\n{}", done.join("\n")) };
        match failure {
            None => Ok(format!("Batch completed ({} steps):{completed}{report}", steps.len())),
            Some(error) => Err(ToolError::new(error.code, format!("{}\nCompleted, do not repeat: {completed}{report}", error.message))),
        }
    }

    /// Elementos de una ventana que coinciden con un rol y/o un nombre.
    fn matches(&mut self, args: &Value) -> Result<(WindowInfo, Vec<IUIAutomationElement>), ToolError> {
        let started = Instant::now();
        let results = self.matching_elements(args);
        self.record_read(started);
        results
    }

    fn matching_elements(&mut self, args: &Value) -> Result<(WindowInfo, Vec<IUIAutomationElement>), ToolError> {
        let role = args["role"].as_str().map(str::to_lowercase).filter(|text| !text.is_empty());
        let name = args["name"].as_str().map(str::to_lowercase).filter(|text| !text.is_empty());
        if role.is_none() && name.is_none() {
            return Err(ToolError::new("INVALID_ARGS", "Pass role and/or name."));
        }
        let info = self.resolve_window(args)?;
        if self.wake_chromium(info.hwnd) {
            sleep(Duration::from_millis(500));
        }
        let filter = self.learned_filter(&info, role.as_deref()).unwrap_or_else(|| self.view.clone());
        let list = unsafe { self.element(&info)?.FindAllBuildCache(TreeScope_Descendants, &filter, &self.single) }.map_err(failure)?;
        let mut found = Vec::new();
        for index in 0..unsafe { list.Length() }.unwrap_or(0) {
            let Ok(element) = (unsafe { list.GetElement(index) }) else { continue };
            if role.as_ref().is_some_and(|role| cached_role(&element) != role) {
                continue;
            }
            if let Some(name) = &name {
                let candidate = unsafe { element.CachedName() }.map(|name| name.to_string()).unwrap_or_default();
                if !candidate.to_lowercase().contains(name) {
                    continue;
                }
            }
            found.push(element);
        }
        Ok((info, found))
    }

    fn remember_ref(&mut self, reference: String, target: Target, node: &Node, path: Option<&str>) {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(target.window as _), Some(&mut pid)) };
        self.history.remember(&reference, (target.window, pid), node, path);
        self.refs.insert(reference, target);
    }

    fn recovery_entries(&mut self, locator: &super::Locator<(isize, u32)>) -> Result<(Vec<Entry>, &'static str), ToolError> {
        let (window, pid) = locator.window;
        let info = self.resolve_window(&serde_json::json!({"window_id": format!("w{window:X}")}))?;
        if window_facts(window).is_none_or(|facts| facts.2 != pid) {
            return Err(ToolError::new("STALE_REF", "The original window has closed."));
        }
        let walk = self.walk(&self.element(&info)?, window, false, 60, 5_000)?;
        let candidates = walk.entries.into_iter().filter(|entry| locator.matches(&entry.node));
        super::recovery_candidates(candidates, locator.path.as_deref(), |entry| &entry.locator_path, walk.truncated || walk.depth_limited)
    }

    fn recover_ref(&mut self, locator: super::Locator<(isize, u32)>) -> ToolResult {
        let window = locator.window.0;
        let (mut entries, notice) = self.recovery_entries(&locator)?;
        for entry in &mut entries { entry.referenced = true; }
        let id = self.begin_snapshot();
        let contexts = super::recovery_contexts(&entries, notice, |entry| &entry.locator_path);
        let lines = self.render(entries, window, id, 0, &mut 0);
        super::recovery_report(notice, window, lines, contexts)
    }

    fn find(&mut self, args: &Value) -> ToolResult {
        if let Some(locator) = self.history.get(args)?.cloned() {
            return self.recover_ref(locator);
        }
        let (info, found) = self.matches(args)?;
        self.render_matches(args, info, found)
    }

    fn render_matches(&mut self, args: &Value, info: WindowInfo, found: Vec<IUIAutomationElement>) -> ToolResult {
        let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize;
        let total = found.len();
        let id = self.begin_snapshot();
        let mut lines = Vec::new();
        for (index, element) in found.into_iter().take(limit).enumerate() {
            let mut described = describe(&element);
            let reference = format!("@s{id}:e{}", index + 1);
            described.node.reference = Some(reference.clone());
            lines.push(format_node(&described.node));
            self.remember_ref(reference, Target { element, window: info.hwnd }, &described.node, None);
        }
        Ok(format!("find s{id} in w{:X} · {total} matches{}\n{}", info.hwnd,
            if total > limit { format!(", first {limit}") } else { String::new() },
            if lines.is_empty() { "(none)".into() } else { lines.join("\n") }))
    }

    fn get(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let element = &target.element;
        let password = unsafe { element.CurrentIsPassword() }.map(|value| value.as_bool()).unwrap_or(false);
        let property = args["property"].as_str().unwrap_or("all");
        if password && matches!(property, "value" | "text") {
            return Err(ToolError::new("PASSWORD", "Trex never reads password fields."));
        }
        let value = || -> Option<String> {
            if let Some(pattern) = pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId) {
                return unsafe { pattern.CurrentValue() }.ok().map(|text| lines(&text.to_string()));
            }
            pattern::<IUIAutomationRangeValuePattern>(element, UIA_RangeValuePatternId).and_then(|pattern| unsafe { pattern.CurrentValue() }.ok()).map(|number| number.to_string())
        };
        let clip = |text: String| -> String {
            let total = text.chars().count();
            if total > MAX_TEXT as usize { format!("{}…({total} chars)", text.chars().take(MAX_TEXT as usize).collect::<String>()) } else { text }
        };
        match property {
            "value" => value().map(clip).ok_or_else(|| ToolError::new("NO_VALUE", "The element has no value.")),
            "text" => {
                let document = pattern::<IUIAutomationTextPattern>(element, UIA_TextPatternId)
                    .and_then(|pattern| unsafe { pattern.DocumentRange().and_then(|range| range.GetText(MAX_TEXT + 1)) }.ok())
                    .map(|text| lines(&text.to_string()));
                Ok(clip(document.or_else(value).or_else(|| unsafe { element.CurrentName() }.ok().map(|name| name.to_string())).unwrap_or_default()))
            }
            "name" => unsafe { element.CurrentName() }.map(|name| name.to_string()).map_err(failure),
            "bounds" => unsafe { element.CurrentBoundingRectangle() }
                .map(|rect| format!("x={} y={} width={} height={}", rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top))
                .map_err(failure),
            "states" | "all" => {
                let cached = unsafe { element.BuildUpdatedCache(&self.single) }.map_err(failure)?;
                let described = describe(&cached);
                if property == "states" {
                    return Ok(if described.node.states.is_empty() { "enabled".into() } else { described.node.states.join(" ") });
                }
                let mut node = described.node;
                node.reference = args["ref_id"].as_str().map(str::to_owned);
                if !password {
                    node.value = value().filter(|text| !text.is_empty()).or(node.value);
                }
                Ok(format_node(&node))
            }
            other => Err(ToolError::new("INVALID_ARGS", format!("Unknown property {other}."))),
        }
    }

    fn wait_node(&self, target: &Target, condition: super::WaitFor<'_>) -> Result<Node, ToolError> {
        self.require_shared(target.window)?;
        let element = unsafe { target.element.BuildUpdatedCache(&self.single) }.map_err(failure)?;
        let mut node = describe(&element).node;
        if matches!(condition, super::WaitFor::Value(_) | super::WaitFor::ValueChanged)
            && !node.states.contains(&"password") && node.value.is_none()
            && cached_bool(&element, UIA_IsValuePatternAvailablePropertyId)
        {
            node.value = cached_text(&element, UIA_ValueValuePropertyId);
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
            let signal = target.as_ref().and_then(|target| self.observe(target.window));
            let mut revision = signal.as_ref().map_or(0, |signal| signal.revision());
            let mut wakes = 0;
            let outcome = condition.wait_with(args, cancel, || {
                if let Some(current) = &target {
                    match self.wait_node(current, condition) {
                        Ok(node) => return Ok(Some(node)),
                        Err(error) if error.code == "STALE_REF" && locator.is_some() => target = None,
                        Err(error) => return Err(error),
                    }
                }
                let locator = locator.as_ref().expect("retry requires a locator");
                let Some(entry) = super::unique_replacement(self.recovery_entries(locator))? else { return Ok(None) };
                let found = Target { element: entry.element, window: locator.window.0 };
                match self.wait_node(&found, condition) {
                    Ok(node) => {
                        replacement = Some((entry.locator_path, entry.node));
                        target = Some(found);
                        Ok(Some(node))
                    }
                    Err(error) if error.code == "STALE_REF" => Ok(None),
                    Err(error) => Err(error),
                }
            }, |delay| {
                if let Some(signal) = &signal {
                    if signal.wait(revision, delay) {
                        wakes += 1;
                        sleep(Duration::from_millis(5).min(delay));
                    }
                    revision = signal.revision();
                } else {
                    sleep(delay);
                }
            })?;
            if let Some(session) = &mut self.fast { session.metrics.wakes += wakes; }
            if let (Some((path, node)), Some(target)) = (replacement, target) {
                let id = self.begin_snapshot();
                let fresh = format!("@s{id}:e1");
                self.remember_ref(fresh.clone(), target, &node, Some(&path));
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
        let deadline = Instant::now() + timeout;
        let mut interval = Duration::from_millis(50);
        loop {
            let signal = if self.fast.is_some() {
                self.resolve_window(args).ok().and_then(|info| self.observe(info.hwnd))
            } else { None };
            let revision = signal.as_ref().map_or(0, |signal| signal.revision());
            let present = if element {
                match self.matches(args) {
                    Ok((info, found)) if !gone && !found.is_empty() => return self.render_matches(args, info, found),
                    Ok((_, found)) => !found.is_empty(),
                    Err(error) if error.code == "NOT_FOUND" => false,
                    Err(error) => return Err(error),
                }
            } else {
                match self.resolve_window(args) {
                    Ok(_) => true,
                    Err(error) if error.code == "NOT_FOUND" => false,
                    Err(error) => return Err(error),
                }
            };
            if present != gone {
                return Ok(if gone { "It is gone.".into() } else { "The window is open.".into() });
            }
            if Instant::now() >= deadline {
                return Err(ToolError::new("TIMEOUT", format!("Still {} after {} ms.", if gone { "present" } else { "absent" }, timeout.as_millis())));
            }
            if cancel.load(Ordering::SeqCst) {
                return Err(ToolError::new("CANCELLED", "Cancelled."));
            }
            let delay = interval.min(deadline.saturating_duration_since(Instant::now()));
            if let Some(signal) = signal {
                if signal.wait(revision, delay) {
                    self.fast.as_mut().unwrap().metrics.wakes += 1;
                    sleep(Duration::from_millis(5).min(delay));
                }
            } else { sleep(delay); }
            interval = (interval * 2).min(Duration::from_millis(300));
        }
    }

    fn status(&mut self, args: &Value) -> ToolResult {
        if args.get("window_id").is_some() || args.get("app").is_some() {
            let window = self.resolve_window(args)?;
            let walk = self.walk_elements(&self.element(&window)?, window.hwnd, false, 12, 300, true)?;
            let label = format!("Diagnostic for window w{:X} {} ({})", window.hwnd, quote(&window.title, 100), window.app);
            let hints = self.hints(&window);
            return Ok(super::window_diagnostics(label, walk.entries.into_iter().map(|entry| entry.node), walk.truncated || walk.depth_limited) + &hints);
        }
        Ok(format!(
            "engine: trex (Windows UI Automation)\nactions keep the user's focus: {}\nkeyboard shortcuts: {}\nuser last input: {} ms ago\nforeground window: w{:X}\nlive refs: {}",
            if self.keeps_focus { "yes" } else { "no (older Windows: windows may come to the front)" },
            if self.keyboard { "allowed (a11y_press)" } else { "disabled in Trex settings" },
            self.idle_ms(), if self.require_shared(foreground()).is_ok() { foreground() } else { 0 }, self.refs.len()
        ))
    }

    // --- Acciones ------------------------------------------------------------------

    fn click(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let front = self.guard(target.window)?;
        let started = Instant::now();
        let hidden = !self.on_screen(&target.element, target.window);
        let seen = self.before(target.window);
        self.mark(&target.element, "clic");
        let sent = Instant::now();
        let outcome = bounded(&target.element, activate);
        if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
        let head = match outcome? {
            Outcome::Done(method) => format!("Clicked ({method})."),
            Outcome::Unsupported => return Err(ToolError::new("NOT_ACTIONABLE", "The element cannot be activated semantically.")),
            Outcome::Pending => "Clicked; the application is still handling it (for example, a modal dialog opened).".into(),
        };
        let mut changes = self.changes_after_dispatch(seen, std::slice::from_ref(&target.element));
        if hidden && changes == NO_CHANGE {
            changes.push_str("\nThe element is off screen (hidden or scrolled away) and the app did not react; many apps ignore hidden controls. \
Bring it into view with a11y_scroll_to (or a11y_scroll) and click it again.");
        }
        Ok(format!("{head}{}{changes}", self.settle_focus(front, target.window, started)))
    }

    fn right_click(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let front = self.guard(target.window)?;
        let started = Instant::now();
        let seen = self.before(target.window);
        self.mark(&target.element, "menú contextual");
        let sent = Instant::now();
        let outcome = bounded(&target.element, context_menu);
        if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
        let head = match outcome? {
            Outcome::Done(_) => "Context menu opened.".to_owned(),
            Outcome::Unsupported => return Err(ToolError::new("NOT_SUPPORTED", "This element has no context menu (needs Windows 8.1 or later).")),
            Outcome::Pending => "Context menu requested; the application is still handling it.".into(),
        };
        let changes = self.changes_after_dispatch(seen, std::slice::from_ref(&target.element));
        Ok(format!("{head}{}{changes}", self.settle_focus(front, target.window, started)))
    }

    /// Atajo de teclado real (solo con el permiso de Ajustes): trae la ventana al
    /// frente un instante, pulsa y devuelve el foco a la de la persona.
    fn press(&mut self, args: &Value) -> ToolResult {
        if !self.keyboard {
            return Err(ToolError::new("NOT_ALLOWED", "Keyboard shortcuts are disabled in Trex settings."));
        }
        let combo = keys::parse(args["keys"].as_str().unwrap_or("")).map_err(|message| ToolError::new("INVALID_ARGS", message))?;
        let (element, window) = if args["ref_id"].is_string() {
            let target = self.target(args)?;
            (target.element, target.window)
        } else {
            let info = self.resolve_window(args)?;
            (self.element(&info)?, info.hwnd)
        };
        let idle = self.idle_ms();
        if idle < KEYBOARD_IDLE_MS {
            return Err(ToolError::new("USER_ACTIVE", format!(
                "The user is using the mouse or keyboard (last input {idle} ms ago); a shortcut now would mix with their typing. Nothing was done; wait and retry.")));
        }
        self.claim(window)?;
        let seen = self.before(window);
        let previous = foreground();
        self.mark(&element, &combo.label);
        unsafe { element.SetFocus() }.map_err(failure)?;
        let deadline = Instant::now() + Duration::from_millis(800);
        while foreground() != window && Instant::now() < deadline {
            sleep(Duration::from_millis(20));
        }
        if foreground() != window {
            self.restore_focus(previous);
            return Err(ToolError::new("FOCUS_FAILED", "Windows did not let the window come to the front; nothing was typed."));
        }
        // Última comprobación justo antes de usar el teclado.
        if self.idle_ms() < 300 {
            self.restore_focus(previous);
            return Err(ToolError::new("USER_ACTIVE", "The user started typing; nothing was sent."));
        }
        let from = unsafe { GetTickCount() };
        send_combo(&combo);
        self.own_input = Some((from, unsafe { GetTickCount() }));
        sleep(Duration::from_millis(150));
        let back = previous != window && self.restore_focus(previous);
        let note = if back { " The window came to the front for a moment; the focus went back to the user's window." } else { " The window is now in front." };
        Ok(format!("Pressed {} in w{window:X}.{note}{}", combo.label, self.changes_after_dispatch(seen, &[])))
    }

    /// set_value, type y clear: escribe con el patrón Value y comprueba que se conserva.
    fn write_value(&mut self, args: &Value, operation: &str) -> ToolResult {
        let target = self.target(args)?;
        let element = &target.element;
        if unsafe { element.CurrentIsPassword() }.map(|value| value.as_bool()).unwrap_or(false) {
            return Err(ToolError::new("PASSWORD", "Trex never writes into password fields; ask the user to do it."));
        }
        let Some(pattern) = pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId) else {
            if operation == "set_value" {
                if let Some(range) = pattern::<IUIAutomationRangeValuePattern>(element, UIA_RangeValuePatternId) {
                    let number: f64 = args["value"].as_str().and_then(|text| text.trim().parse().ok())
                        .ok_or_else(|| ToolError::new("INVALID_ARGS", "This element takes a number."))?;
                    let before = self.guard(target.window)?;
                    unsafe { range.SetValue(number) }.map_err(failure)?;
                    sleep(Duration::from_millis(150));
                    let actual = unsafe { range.CurrentValue() }.map_err(failure)?;
                    return if (actual - number).abs() < 1e-9 {
                        Ok(format!("Value set and verified: {actual}.{}", Self::focus_note(before, target.window)))
                    } else {
                        Err(ToolError::new("NOT_KEPT", format!("The control now reports {actual} instead of {number}.")))
                    };
                }
            }
            return Err(if pattern::<IUIAutomationTextPattern>(element, UIA_TextPatternId).is_some() {
                ToolError::new("KEYBOARD_ONLY", "This field only accepts real keystrokes; Trex never types with the user's keyboard. Explain it or ask the user.")
            } else {
                ToolError::new("NOT_EDITABLE", "The element has no editable value.")
            });
        };
        if unsafe { pattern.CurrentIsReadOnly() }.map(|value| value.as_bool()).unwrap_or(false) {
            return Err(ToolError::new("READ_ONLY", "The field is read-only."));
        }
        let expected = match operation {
            "clear" => String::new(),
            "type" => {
                let text = args["text"].as_str().or_else(|| args["value"].as_str()).ok_or_else(|| ToolError::new("INVALID_ARGS", "value is required."))?;
                let current = unsafe { pattern.CurrentValue() }.map_err(failure)?.to_string();
                current + text
            }
            _ => args["value"].as_str().ok_or_else(|| ToolError::new("INVALID_ARGS", "value is required."))?.to_owned(),
        };
        let before = self.guard(target.window)?;
        let seen = self.before(target.window);
        self.mark(&target.element, "escribe");
        let native = self.fast.as_ref().and_then(|session| {
            let hwnd = unsafe { element.CurrentNativeWindowHandle() }.ok()?.0 as isize;
            if !class_name(hwnd).eq_ignore_ascii_case("edit") { return None; }
            Some((session.signal()?, hwnd, session.revision))
        });
        let sent = Instant::now();
        unsafe { pattern.SetValue(&BSTR::from(expected.as_str())) }.map_err(failure)?;
        if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
        // Releer un poco después: algunos controles aceptan el valor y luego lo descartan.
        let verify = Instant::now();
        let notified = native.is_some_and(|(signal, hwnd, revision)| signal.value_changed(hwnd, revision, Duration::from_millis(45)));
        if notified {
            self.fast.as_mut().unwrap().metrics.wakes += 1;
            sleep(Duration::from_millis(35));
        }
        if !notified || !unsafe { pattern.CurrentValue() }.is_ok_and(|value| value.to_string() == expected) {
            sleep(Duration::from_millis(150).saturating_sub(verify.elapsed()));
        } else {
            sleep(Duration::from_millis(15));
        }
        let actual = unsafe { pattern.CurrentValue() }.map_err(failure)?.to_string();
        if let Some(session) = &mut self.fast { session.metrics.verify += verify.elapsed(); }
        let normalize = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
        if normalize(&actual) == normalize(&expected) {
            let note = Self::focus_note(before, target.window);
            Ok(format!("Value verified: {}.{note}{}", quote(&actual, 200), self.changes(seen, Some(element))))
        } else {
            Err(ToolError::new("NOT_KEPT", format!(
                "The control accepted the value but now reports {}; the application did not keep it. Do not claim it was written.", quote(&actual, 200))))
        }
    }

    fn toggle(&mut self, args: &Value, operation: &str) -> ToolResult {
        let target = self.target(args)?;
        let pattern = pattern::<IUIAutomationTogglePattern>(&target.element, UIA_TogglePatternId)
            .ok_or_else(|| ToolError::new("NOT_TOGGLEABLE", "The element is not a checkbox or switch."))?;
        let current = unsafe { pattern.CurrentToggleState() }.map_err(failure)?;
        let wanted = match operation {
            "check" => Some(ToggleState_On),
            "uncheck" => Some(ToggleState_Off),
            _ => None,
        };
        let label = |state: ToggleState| if state == ToggleState_On { "checked" } else if state == ToggleState_Off { "unchecked" } else { "mixed" };
        if wanted == Some(current) {
            return Ok(format!("Already {}; nothing changed.", label(current)));
        }
        let before = self.guard(target.window)?;
        let seen = self.before(target.window);
        self.mark(&target.element, "marca");
        let mut advance = |previous| -> Result<ToggleState, ToolError> {
            let signal = self.fast.as_ref().and_then(|session| session.signal());
            let revision = signal.as_ref().map_or(0, |signal| signal.revision());
            let sent = Instant::now();
            unsafe { pattern.Toggle() }.map_err(failure)?;
            if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
            let verify = Instant::now();
            let deadline = Instant::now() + Duration::from_millis(100);
            if let Some(signal) = signal {
                if signal.wait(revision, Duration::from_millis(20)) {
                    self.fast.as_mut().unwrap().metrics.wakes += 1;
                }
            } else { sleep(Duration::from_millis(20)); }
            if let Ok(state) = unsafe { pattern.CurrentToggleState() } {
                if state != previous && state != ToggleState_Indeterminate {
                    if let Some(session) = &mut self.fast { session.metrics.verify += verify.elapsed(); }
                    return Ok(state);
                }
            }
            sleep(deadline.saturating_duration_since(Instant::now()));
            if let Some(session) = &mut self.fast { session.metrics.verify += verify.elapsed(); }
            unsafe { pattern.CurrentToggleState() }.map_err(failure)
        };
        let mut after = advance(current)?;
        // Una casilla de tres estados puede necesitar una segunda vuelta.
        if wanted.is_some_and(|wanted| after != wanted) && after == ToggleState_Indeterminate {
            after = advance(after)?;
        }
        let ok = match wanted { Some(wanted) => after == wanted, None => after != current };
        if ok {
            let note = Self::focus_note(before, target.window);
            Ok(format!("Now {} (verified).{note}{}", label(after), self.changes(seen, Some(&target.element))))
        } else {
            Err(ToolError::new("NOT_KEPT", format!("The control is still {}.", label(after))))
        }
    }

    fn expand(&mut self, args: &Value, expand: bool) -> ToolResult {
        let target = self.target(args)?;
        let pattern = pattern::<IUIAutomationExpandCollapsePattern>(&target.element, UIA_ExpandCollapsePatternId)
            .ok_or_else(|| ToolError::new("NOT_EXPANDABLE", "The element cannot be expanded or collapsed."))?;
        let front = self.guard(target.window)?;
        let started = Instant::now();
        let seen = self.before(target.window);
        self.mark(&target.element, if expand { "despliega" } else { "pliega" });
        let sent = Instant::now();
        let outcome = bounded(&target.element, if expand { open_element } else { close_element });
        if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
        if let Outcome::Pending = outcome? {
            return Ok(format!("Requested; the application is still handling it.{}", self.changes_after_dispatch(seen, std::slice::from_ref(&target.element))));
        }
        let verify = Instant::now();
        sleep(Duration::from_millis(100));
        let state = unsafe { pattern.CurrentExpandCollapseState() }.map_err(failure)?;
        if let Some(session) = &mut self.fast { session.metrics.verify += verify.elapsed(); }
        let done = if expand { state == ExpandCollapseState_Expanded || state == ExpandCollapseState_PartiallyExpanded } else { state == ExpandCollapseState_Collapsed };
        if done {
            let changes = self.changes(seen, Some(&target.element));
            Ok(format!("{} (verified).{}{changes}", if expand { "Expanded" } else { "Collapsed" }, self.settle_focus(front, target.window, started)))
        } else {
            Err(ToolError::new("NOT_KEPT", "The element did not change state."))
        }
    }

    fn select(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let element = target.element.clone();
        let before = self.guard(target.window)?;
        let seen = self.before(target.window);
        self.mark(&element, "elige");
        let Some(wanted) = args["value"].as_str().map(str::to_owned) else {
            let pattern = pattern::<IUIAutomationSelectionItemPattern>(&element, UIA_SelectionItemPatternId)
                .ok_or_else(|| ToolError::new("NOT_SELECTABLE", "The element is not a selectable item; pass value to pick an option inside it."))?;
            let sent = Instant::now();
            unsafe { pattern.Select() }.map_err(failure)?;
            if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
            let verify = Instant::now();
            sleep(Duration::from_millis(150));
            let selected = unsafe { pattern.CurrentIsSelected() }.map(|value| value.as_bool()).unwrap_or(false);
            if let Some(session) = &mut self.fast { session.metrics.verify += verify.elapsed(); }
            return if selected {
                let note = Self::focus_note(before, target.window);
                Ok(format!("Selected (verified).{note}{}", self.changes(seen, Some(&element))))
            } else {
                Err(ToolError::new("NOT_KEPT", "The item is not selected."))
            };
        };
        let option = |engine: &Self| -> Option<IUIAutomationElement> {
            let list = unsafe { element.FindAllBuildCache(TreeScope_Descendants, &engine.view, &engine.single) }.ok()?;
            let lowered = wanted.to_lowercase();
            let mut partial = None;
            for index in 0..unsafe { list.Length() }.unwrap_or(0) {
                let item = unsafe { list.GetElement(index) }.ok()?;
                if !cached_bool(&item, UIA_IsSelectionItemPatternAvailablePropertyId) {
                    continue;
                }
                let name = unsafe { item.CachedName() }.map(|name| name.to_string().to_lowercase()).unwrap_or_default();
                if name == lowered {
                    return Some(item);
                }
                if partial.is_none() && name.contains(&lowered) {
                    partial = Some(item);
                }
            }
            partial
        };
        let mut expanded = None;
        let mut item = option(self);
        if item.is_none() && unsafe { element.CurrentControlType() }.is_ok_and(|kind| kind == UIA_ComboBoxControlTypeId) {
            // Un desplegable clásico elige la opción que empieza por ese texto sin abrir la lista.
            if let Some(value) = pattern::<IUIAutomationValuePattern>(&element, UIA_ValuePatternId) {
                if unsafe { value.SetValue(&BSTR::from(wanted.as_str())) }.is_ok() {
                    sleep(Duration::from_millis(100));
                    let now = unsafe { value.CurrentValue() }.map(|text| text.to_string()).unwrap_or_default();
                    if now.to_lowercase() == wanted.to_lowercase() || (!now.is_empty() && now.to_lowercase().starts_with(&wanted.to_lowercase())) {
                        let note = Self::focus_note(before, target.window);
                        return Ok(format!("Selected {} (verified).{note}{}", quote(&now, 80), self.changes(seen, Some(&element))));
                    }
                }
            }
        }
        if item.is_none() {
            // Las opciones de algunos desplegables solo existen con la lista abierta.
            if let Some(pattern) = pattern::<IUIAutomationExpandCollapsePattern>(&element, UIA_ExpandCollapsePatternId) {
                if unsafe { pattern.Expand() }.is_ok() {
                    sleep(Duration::from_millis(250));
                    item = option(self);
                    expanded = Some(pattern);
                }
            }
        }
        let close = |expanded: &Option<IUIAutomationExpandCollapsePattern>| {
            if let Some(pattern) = expanded {
                let _ = unsafe { pattern.Collapse() };
            }
        };
        let Some(item) = item else {
            close(&expanded);
            return Err(ToolError::new("NOT_FOUND", format!("No option named {} inside the element.", quote(&wanted, 80))));
        };
        let pattern = pattern::<IUIAutomationSelectionItemPattern>(&item, UIA_SelectionItemPatternId)
            .ok_or_else(|| ToolError::new("NOT_SELECTABLE", "The option cannot be selected."))?;
        let sent = Instant::now();
        let result = unsafe { pattern.Select() }.map_err(failure);
        if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
        let verify = Instant::now();
        sleep(Duration::from_millis(150));
        let selected = unsafe { pattern.CurrentIsSelected() }.map(|value| value.as_bool()).unwrap_or(false);
        if let Some(session) = &mut self.fast { session.metrics.verify += verify.elapsed(); }
        close(&expanded);
        result?;
        let name = unsafe { item.CurrentName() }.map(|name| name.to_string()).unwrap_or(wanted);
        if selected {
            let note = Self::focus_note(before, target.window);
            Ok(format!("Selected {} (verified).{note}{}", quote(&name, 80), self.changes(seen, Some(&element))))
        } else {
            Err(ToolError::new("NOT_KEPT", format!("{} is not selected.", quote(&name, 80))))
        }
    }

    /// Desplaza el contenedor de un elemento o el contenido principal de una
    /// ventana: con el patrón de desplazamiento si la app lo tiene y, si no, con
    /// la rueda del ratón como mensaje (el puntero de la persona no se mueve).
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
        let amount = args["amount"].as_u64().unwrap_or(if page { 1 } else { 3 }).clamp(1, 20) as i32;
        let (element, window, whole) = if args["ref_id"].is_string() {
            let target = self.target(args)?;
            (target.element, target.window, false)
        } else {
            let info = self.resolve_window(args)?;
            (self.element(&info)?, info.hwnd, true)
        };
        let container = if whole { self.main_scroller(&element, horizontal) } else { self.scroller(&element, horizontal) };
        let front = self.guard(window)?;
        let started = Instant::now();
        let seen = self.before(window);
        if !whole {
            self.mark(&element, "desplaza");
        }
        let edge = if forward { "end" } else { "start" };
        let head = if let Some(pattern) = container {
            let position = |pattern: &IUIAutomationScrollPattern| {
                unsafe { if horizontal { pattern.CurrentHorizontalScrollPercent() } else { pattern.CurrentVerticalScrollPercent() } }.unwrap_or(-1.0)
            };
            let start = position(&pattern);
            let result = if let Some(to) = to {
                let percent = if to == "top" { 0.0 } else { 100.0 };
                unsafe { pattern.SetScrollPercent(UIA_ScrollPatternNoScroll, percent) }
            } else {
                let step = match (forward, page) {
                    (true, false) => ScrollAmount_SmallIncrement,
                    (true, true) => ScrollAmount_LargeIncrement,
                    (false, false) => ScrollAmount_SmallDecrement,
                    (false, true) => ScrollAmount_LargeDecrement,
                };
                let mut result = Ok(());
                for done in 0..amount {
                    let step = unsafe { if horizontal { pattern.Scroll(step, ScrollAmount_NoAmount) } else { pattern.Scroll(ScrollAmount_NoAmount, step) } };
                    // Al llegar al final, algunos controles responden con error: lo hecho vale.
                    if step.is_err() {
                        if done == 0 {
                            result = step;
                        }
                        break;
                    }
                }
                result
            };
            // Chromium actualiza la posición un poco después: se relee durante un momento.
            let deadline = Instant::now() + Duration::from_millis(700);
            let mut end = position(&pattern);
            let at_edge = if forward { start == 100.0 } else { start == 0.0 };
            while !at_edge && (end - start).abs() < 0.01 && Instant::now() < deadline {
                sleep(Duration::from_millis(100));
                end = position(&pattern);
            }
            let unmoved = (end - start).abs() < 0.01;
            match result {
                Err(_) if unmoved && (end <= 0.0 || end >= 100.0) => format!("Nothing moved: it is already at the {edge}."),
                Err(error) => return Err(failure(error)),
                Ok(()) if unmoved => format!("Nothing moved: it is already at the {edge}."),
                Ok(()) if end >= 0.0 => format!("Scrolled; position now {end:.0}%."),
                Ok(()) => "Scrolled.".into(),
            }
        } else {
            // Sin desplazamiento por accesibilidad (Qt y otras): la rueda, como mensaje.
            let frame = window_rect(window).ok_or_else(|| ToolError::new("NOT_FOUND", "The window is no longer open."))?;
            let root = unsafe { self.automation.ElementFromHandle(HWND(window as _)) }.map_err(failure)?;
            if !beyond(&self.rects(&root), frame) {
                return Ok("Nothing to scroll: everything in this window is already in view, so no mouse wheel was sent (in a player, a map or an image viewer the wheel would change the volume or the zoom).".into());
            }
            let earlier = self.positions(&root);
            let rect = if whole { None } else { unsafe { element.CurrentBoundingRectangle() }.ok() };
            let host = if whole { window } else { self.native_window(&element, window) };
            let notches = if to.is_some() { 25 } else { amount * if page { NOTCHES_PER_PAGE } else { 1 } };
            // La rueda vertical sube con valores positivos; la horizontal va a la derecha.
            let signed = if horizontal == forward { notches } else { -notches };
            post_wheel(host, wheel_point(rect, frame), signed, horizontal).map_err(failure)?;
            sleep(Duration::from_millis(350));
            let (x, y) = moved(&earlier, &self.positions(&root));
            if (x, y) == (0, 0) {
                format!("Sent the mouse wheel to the window (the pointer did not move), but nothing moved: it may be at the {edge}, or the app ignores background scrolling.")
            } else {
                format!("Scrolled with the mouse wheel sent to the window (the pointer did not move); the content moved {} px.", x.abs().max(y.abs()))
            }
        };
        // Tras desplazar, «sin cambios» quiere decir que no apareció nada nuevo.
        let changes = self.changes(seen, None).replace("
No visible change in the window.", "
Nothing new came into view.");
        Ok(format!("{head}{}{changes}", self.settle_focus(front, window, started)))
    }

    /// Trae un elemento a la vista: con ScrollItem si la app lo tiene y, si no,
    /// con la rueda hacia donde está hasta que se vea.
    fn scroll_to(&mut self, args: &Value) -> ToolResult {
        let target = self.target(args)?;
        let element = target.element.clone();
        let frame = window_rect(target.window).ok_or_else(|| ToolError::new("NOT_FOUND", "The window is no longer open."))?;
        let front = self.guard(target.window)?;
        let started = Instant::now();
        let seen = self.before(target.window);
        let head = if let Some(pattern) = pattern::<IUIAutomationScrollItemPattern>(&element, UIA_ScrollItemPatternId) {
            let sent = Instant::now();
            unsafe { pattern.ScrollIntoView() }.map_err(failure)?;
            if let Some(session) = &mut self.fast { session.metrics.action += sent.elapsed(); }
            let verify = Instant::now();
            sleep(Duration::from_millis(150));
            if let Some(session) = &mut self.fast { session.metrics.verify += verify.elapsed(); }
            if self.on_screen(&element, target.window) { "Scrolled into view (verified).".to_owned() } else { "Scroll requested; the element still is not inside the window.".to_owned() }
        } else if self.on_screen(&element, target.window) {
            "Already in view.".to_owned()
        } else {
            let host = self.native_window(&element, target.window);
            let mut last = None;
            loop {
                let rect = unsafe { element.CurrentBoundingRectangle() }.map_err(failure)?;
                if inside(rect, frame) {
                    break "Scrolled into view with the mouse wheel sent to the window (the pointer did not move).".to_owned();
                }
                if rect.right <= rect.left || rect.bottom <= rect.top {
                    return Err(ToolError::new("NOT_SCROLLABLE", "The element has no place on screen: it is hidden, not scrolled away."));
                }
                // Sin avance tras la última vuelta (o demasiadas vueltas): se deja.
                if last == Some((rect.left, rect.top)) || started.elapsed() > Duration::from_secs(6) {
                    let changes = self.changes(seen, None);
                    return Err(ToolError::new("NOT_SCROLLABLE", format!(
                        "Could not bring it into view: the app did not scroll any further with the mouse wheel.{changes}")));
                }
                last = Some((rect.left, rect.top));
                let horizontal = rect.bottom > frame.top && rect.top < frame.bottom;
                let forward = if horizontal { rect.left >= frame.right } else { rect.top >= frame.bottom };
                let signed = if horizontal == forward { 3 } else { -3 };
                post_wheel(host, wheel_point(None, frame), signed, horizontal).map_err(failure)?;
                sleep(Duration::from_millis(300));
            }
        };
        let changes = self.changes(seen, None).replace("
No visible change in the window.", "
Nothing new came into view.");
        Ok(format!("{head}{}{changes}", self.settle_focus(front, target.window, started)))
    }

    fn launch(&mut self, args: &Value, cancel: &AtomicBool) -> ToolResult {
        if self.scope.restricted() { return Err(ToolError::new("WINDOW_SCOPE", "Open the application and share its window in Trex.")); }
        let app = args["app"].as_str().filter(|app| !app.trim().is_empty()).ok_or_else(|| ToolError::new("INVALID_ARGS", "app is required."))?;
        // Una ventana nueva podría llevarse lo que la persona teclea: se espera una pausa.
        let deadline = Instant::now() + PAUSE_WAIT;
        while self.idle_ms() < USER_ACTIVE_MS && Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return Err(ToolError::new("CANCELLED", "Cancelled."));
            }
            sleep(Duration::from_millis(100));
        }
        let idle = self.idle_ms();
        if idle < USER_ACTIVE_MS {
            return Err(ToolError::new("USER_ACTIVE", format!(
                "The user kept typing or moving the mouse for {} s (last input {idle} ms ago); a new window now could take their keystrokes. Wait with a11y_wait and retry.",
                PAUSE_WAIT.as_secs())));
        }
        let parameters = args["args"].as_array().map(|items| {
            items.iter().filter_map(Value::as_str).map(|item| {
                if item.contains([' ', '"']) { format!("\"{}\"", item.replace('"', "\\\"")) } else { item.to_owned() }
            }).collect::<Vec<_>>().join(" ")
        }).unwrap_or_default();
        let titles: HashMap<isize, String> = top_windows().into_iter().map(|facts| (facts.0, facts.1)).collect();
        let known: HashSet<isize> = titles.keys().copied().collect();
        // Lo que identificaría a la app en una ventana que ya estaba abierta.
        let names: Vec<String> = std::iter::once(app).chain(args["args"].as_array().into_iter().flatten().filter_map(Value::as_str))
            .map(stem).filter(|name| name.chars().count() >= 3).collect();
        let file = HSTRING::from(app);
        let parameters = HSTRING::from(parameters);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: if parameters.is_empty() { PCWSTR::null() } else { PCWSTR(parameters.as_ptr()) },
            nShow: SW_SHOWNOACTIVATE.0,
            ..Default::default()
        };
        unsafe { ShellExecuteExW(&mut info) }.map_err(|error| ToolError::new("LAUNCH_FAILED", format!("Could not open {app}: {}", error.message())))?;
        if !info.hProcess.is_invalid() {
            let _ = unsafe { CloseHandle(info.hProcess) };
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return Err(ToolError::new("CANCELLED", "Cancelled after starting the application."));
            }
            sleep(Duration::from_millis(250));
            let now = top_windows();
            if now.iter().any(|facts| !known.contains(&facts.0)) {
                // Dejar que termine de pintarse antes de leerla.
                sleep(Duration::from_millis(300));
                let opened = self.new_windows(&known, &mut None, &mut 0);
                return Ok(format!("Opened {app}.{opened}"));
            }
            // Apps de una sola ventana (el Bloc de notas con pestañas) abren en la que ya
            // estaba: cambia su título.
            let reused = now.into_iter().find(|facts| {
                titles.get(&facts.0).is_some_and(|title| *title != facts.1) && {
                    let (process, title) = (self.process_name(facts.2), facts.1.to_lowercase());
                    names.iter().any(|name| process.trim_end_matches(".exe") == name || title.contains(name.as_str()))
                }
            });
            if let Some(facts) = reused {
                sleep(Duration::from_millis(300));
                let line = self.info(facts).line(foreground());
                return Ok(format!("Started {app}; it opened in a window that was already open (its title changed):\n{line}"));
            }
        }
        Ok(format!("Started {app}, but no new window appeared within 8 s (it may still be starting). Use a11y_list_windows or a11y_wait."))
    }

    fn window_action(&mut self, args: &Value, operation: &str) -> ToolResult {
        let info = self.resolve_window(args)?;
        let pattern = pattern::<IUIAutomationWindowPattern>(&self.element(&info)?, UIA_WindowPatternId)
            .ok_or_else(|| ToolError::new("NOT_SUPPORTED", "This window cannot be controlled that way."))?;
        let before = self.guard(info.hwnd)?;
        let target = match operation {
            "close_app" => {
                unsafe { pattern.Close() }.map_err(failure)?;
                let deadline = Instant::now() + Duration::from_millis(1_500);
                while window_facts(info.hwnd).is_some() && Instant::now() < deadline {
                    sleep(Duration::from_millis(50));
                }
                let open = window_facts(info.hwnd).is_some();
                return Ok(if open {
                    format!("Close requested, but w{:X} is still open (it may be asking to save). Take a snapshot of it.", info.hwnd)
                } else {
                    format!("Closed w{:X} {}.", info.hwnd, quote(&info.title, 80))
                });
            }
            "minimize" => WindowVisualState_Minimized,
            "maximize" => {
                if !unsafe { pattern.CurrentCanMaximize() }.map(|value| value.as_bool()).unwrap_or(false) {
                    return Err(ToolError::new("NOT_SUPPORTED", "This window cannot be maximized."));
                }
                WindowVisualState_Maximized
            }
            _ => WindowVisualState_Normal,
        };
        unsafe { pattern.SetWindowVisualState(target) }.map_err(failure)?;
        sleep(Duration::from_millis(200));
        let state = unsafe { pattern.CurrentWindowVisualState() }.map_err(failure)?;
        let word = match operation { "minimize" => "minimized", "maximize" => "maximized", _ => "restored" };
        if state == target {
            Ok(format!("Window w{:X} is now {word} (verified).{}", info.hwnd, Self::focus_note(before, info.hwnd)))
        } else {
            Err(ToolError::new("NOT_KEPT", "The window did not change state."))
        }
    }
}

/// `root` como si fuera `ref_id`.
fn json_ref(value: &Value) -> Value {
    serde_json::json!({"ref_id": value})
}

/// Un elemento recorrido. La clave (ruta de rol y nombre desde la ventana)
/// sirve para saber qué es nuevo tras una acción.
struct Entry {
    key: String,
    locator_path: String,
    node: Node,
    element: IUIAutomationElement,
    referenced: bool,
}

/// Recorrido en memoria del subárbol cacheado.
struct Walk {
    interactive_only: bool,
    all_nodes: bool,
    max_depth: usize,
    max_elements: usize,
    entries: Vec<Entry>,
    truncated: bool,
    depth_limited: bool,
    populated_document: bool,
}
impl Walk {
    fn children(&mut self, parent: &IUIAutomationElement, depth: usize, indent: usize, path: &str, locator_parent: &str) {
        let Ok(children) = (unsafe { parent.GetCachedChildren() }) else { return };
        for index in 0..unsafe { children.Length() }.unwrap_or(0) {
            if self.truncated {
                return;
            }
            let Ok(child) = (unsafe { children.GetElement(index) }) else { continue };
            self.visit(&child, depth + 1, indent, path, locator_parent);
        }
    }
    fn visit(&mut self, element: &IUIAutomationElement, depth: usize, indent: usize, path: &str, locator_parent: &str) {
        if depth > self.max_depth {
            self.depth_limited = true;
            return;
        }
        let described = describe(element);
        // Barras de desplazamiento y de título: ruido para el agente (hay herramientas propias).
        if self.interactive_only && matches!(described.node.role, "scrollbar" | "titlebar" | "thumb") {
            return;
        }
        let role = described.node.role;
        if role == "document" && !self.populated_document {
            self.populated_document = unsafe { element.GetCachedChildren().and_then(|children| children.Length()) }.is_ok_and(|count| count > 0);
        }
        // El nombre de un contenedor o de un documento (a menudo el título de la
        // ventana o de la página, que cambia solo) no forma parte de las claves.
        let key = if titled(role) { format!("{path}/{role}") } else { format!("{path}/{role}:{}", described.node.name) };
        let locator_path = super::locator_path(locator_parent, role, &described.node.name);
        let include = self.all_nodes || described.referenced
            || (!self.interactive_only && (matches!(role, "row" | "dataitem" | "headeritem" | "listitem" | "treeitem") || !described.node.name.trim().is_empty() || described.node.value.is_some()));
        let mut next_indent = indent;
        if include {
            if self.entries.len() >= self.max_elements {
                self.truncated = true;
                return;
            }
            let mut node = described.node;
            node.depth = indent;
            self.entries.push(Entry { key: key.clone(), locator_path: locator_path.clone(), node, element: element.clone(), referenced: described.referenced });
            next_indent += 1;
        }
        self.children(element, depth, next_indent, &key, &locator_path);
    }
}

fn window_identity(window: isize) -> Option<(String, u32, u32)> {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(HWND(window as _), Some(&mut pid)) };
    if thread == 0 || pid == 0 { return None; }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let result = unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) };
    let _ = unsafe { CloseHandle(process) };
    result.ok()?;
    let started = u64::from(creation.dwHighDateTime) << 32 | u64::from(creation.dwLowDateTime);
    Some((format!("w{window:X}:{pid:X}:{thread:X}:{started:X}"), pid, thread))
}

fn capture_bounds(hwnd: HWND) -> Result<RECT, ToolError> {
    let unavailable = |message| ToolError::new("CAPTURE_UNAVAILABLE", message);
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return Err(unavailable("The window is minimized. Capture it when it is open."));
    }
    let mut affinity = 0;
    if unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) }.is_ok() && affinity != 0 {
        return Err(unavailable("Windows protects this window from capture."));
    }
    let mut bounds = RECT::default();
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut bounds as *mut RECT).cast(), size_of::<RECT>() as u32)
    }.map_err(|_| unavailable("Windows did not report the visible frame bounds."))?;
    if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
        return Err(unavailable("Window has no visible area."));
    }
    Ok(bounds)
}

/// Window-relative physical pixels, clipped to the compositor's frame.
fn capture_intersection(rect: RECT, frame: RECT) -> Option<[u32; 4]> {
    let (left, top) = (rect.left.max(frame.left), rect.top.max(frame.top));
    let (right, bottom) = (rect.right.min(frame.right), rect.bottom.min(frame.bottom));
    (right > left && bottom > top).then(|| [
        (left - frame.left) as u32, (top - frame.top) as u32, (right - left) as u32, (bottom - top) as u32,
    ])
}

fn element_capture_region(target: &Target, bounds: RECT) -> Result<[u32; 4], ToolError> {
    let invalid = || ToolError::new("ELEMENT_NOT_VISIBLE", "The element has no visible area in this window. Scroll to it or take a fresh snapshot.");
    let offscreen = unsafe { target.element.CurrentIsOffscreen() }.map_err(failure)?;
    if offscreen.as_bool() {
        return Err(invalid());
    }
    let rect = unsafe { target.element.CurrentBoundingRectangle() }.map_err(failure)?;
    capture_intersection(rect, bounds).ok_or_else(invalid)
}

fn requested_capture_region(region: &Value, size: (u32, u32)) -> Result<[u32; 4], ToolError> {
    let invalid = || ToolError::new("INVALID_ARGS", "region must contain x, y, width and height in original window pixels, and fit entirely inside the window.");
    if region.as_object().is_none_or(|fields| fields.len() != 4) {
        return Err(invalid());
    }
    let number = |key: &str| region[key].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(invalid);
    let (x, y, width, height) = (number("x")?, number("y")?, number("width")?, number("height")?);
    if width == 0 || height == 0 || width > size.0 || height > size.1 || x > size.0 - width || y > size.1 - height {
        return Err(invalid());
    }
    Ok([x, y, width, height])
}

fn password_masks(automation: &IUIAutomation, root: &IUIAutomationElement, frame: RECT) -> Result<Vec<[u32; 4]>, ToolError> {
    let error = |_| ToolError::new("REDACTION_UNAVAILABLE", "Could not check password fields in this window.");
    unsafe {
        let condition = automation.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true)).map_err(error)?;
        let cache = automation.CreateCacheRequest().map_err(error)?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId).map_err(error)?;
        cache.AddProperty(UIA_IsOffscreenPropertyId).map_err(error)?;
        let fields = root.FindAllBuildCache(TreeScope_Subtree, &condition, &cache).map_err(error)?;
        let mut masks = Vec::new();
        for index in 0..fields.Length().map_err(error)? {
            let field = fields.GetElement(index).map_err(error)?;
            let mut rect = field.CachedBoundingRectangle().map_err(error)?;
            if rect.right <= rect.left || rect.bottom <= rect.top {
                if field.CachedIsOffscreen().map_err(error)?.as_bool() {
                    continue;
                }
                return Err(ToolError::new("REDACTION_UNAVAILABLE", "A visible password field has no usable bounds."));
            }
            rect.left = rect.left.saturating_sub(3);
            rect.top = rect.top.saturating_sub(3);
            rect.right = rect.right.saturating_add(3);
            rect.bottom = rect.bottom.saturating_add(3);
            masks.extend(capture_intersection(rect, frame));
        }
        masks.sort_unstable();
        Ok(masks)
    }
}

impl Engine for UiaEngine {
    fn take_batch_activity(&mut self) -> Vec<super::Activity> {
        std::mem::take(&mut self.batch_activity)
    }

    fn activity_target(&mut self, tool: &str, args: &Value) -> Option<super::ActivityTarget> {
        let reference = super::activity_reference(args);
        if tool == "batch" || tool == "launch" || tool == "list_windows" || (reference.is_none() && args.get("window_id").is_none() && args.get("app").is_none()) {
            return None;
        }
        let locator = reference.and_then(|id| self.history.locator(id)).cloned();
        let info = if let Some(id) = reference {
            let window = self.refs.get(id).map(|target| target.window).or_else(|| locator.as_ref().map(|locator| locator.window.0))?;
            self.require_shared(window).ok()?;
            let facts = window_facts(window)?;
            if locator.as_ref().is_some_and(|locator| locator.window.1 != facts.2) { return None; }
            self.info(facts)
        } else {
            self.resolve_window(args).ok()?
        };
        if args["window_id"].as_str().is_some_and(|id| !id.eq_ignore_ascii_case(&format!("w{:X}", info.hwnd))) { return None; }
        let control = super::control_label(locator.as_ref()).or_else(|| {
            if self.fast.is_some() && super::DIRECT_ACTIONS.contains(&tool) { args["name"].as_str() } else { None }
        });
        Some(super::ActivityTarget::new(info.hwnd, &info.title, &info.app, reference, control))
    }
    fn set_scope(&mut self, scope: super::WindowScope) {
        if self.scope.0 != scope.0 && self.fast.is_some() {
            self.fast = Some(Default::default());
        }
        self.scope = scope;
    }

    fn screenshot(&mut self, args: &Value, cancel: &AtomicBool) -> Result<(String, Vec<u8>), ToolError> {
        let Some(id) = args["window_id"].as_str().filter(|id| !id.is_empty()) else {
            return Err(ToolError::new("INVALID_ARGS", "Pass an exact window_id from a11y_list_windows."));
        };
        if args.as_object().is_some_and(|args| args.keys().any(|key| !matches!(key.as_str(), "window_id" | "ref_id" | "region")))
            || args.get("ref_id").is_some() && args.get("region").is_some()
        {
            return Err(ToolError::new("INVALID_ARGS", "Pass window_id and optionally either ref_id or region."));
        }
        let Some(facts) = top_windows().into_iter().find(|facts| format!("w{:X}", facts.0).eq_ignore_ascii_case(id)) else {
            return Err(ToolError::new("NOT_FOUND", "Window is no longer available. Use a11y_list_windows."));
        };
        self.require_shared(facts.0)?;
        let pid = facts.2;
        let window = self.info(facts);
        let hwnd = HWND(window.hwnd as _);
        let bounds = capture_bounds(hwnd)?;
        let size = ((bounds.right - bounds.left) as u32, (bounds.bottom - bounds.top) as u32);
        let target = args.get("ref_id").map(|_| self.target(args)).transpose()?;
        if target.as_ref().is_some_and(|target| target.window != window.hwnd) {
            return Err(ToolError::new("INVALID_ARGS", "ref_id belongs to a different window."));
        }
        let region = if let Some(target) = &target {
            Some(element_capture_region(target, bounds)?)
        } else {
            args.get("region").map(|rect| requested_capture_region(rect, size)).transpose()?
        };
        let root = self.element(&window)?;
        if self.wake_chromium(window.hwnd) {
            // Chrome and Electron can initially omit web controls until their
            // accessibility provider has had time to populate its tree.
            let _ = unsafe { root.BuildUpdatedCache(&self.places) };
        }
        if let Some(woken) = self.woken.get(&window.hwnd) {
            sleep(CHROMIUM_WARMUP.saturating_sub(woken.elapsed()));
        }
        let masks = password_masks(&self.automation, &root, bounds)?;
        crate::aura::window_look(window.hwnd);
        let mut image = super::capture::window_image(hwnd, size, cancel)
            .map_err(|error| ToolError::new("CAPTURE_UNAVAILABLE", error.to_string()))?;
        if window_facts(window.hwnd).is_none_or(|facts| facts.2 != pid)
            || capture_bounds(hwnd)? != bounds || password_masks(&self.automation, &root, bounds)? != masks
            || target.as_ref().is_some_and(|target| element_capture_region(target, bounds).ok() != region)
        {
            return Err(ToolError::new("WINDOW_CHANGED", "Window, target or password field geometry changed during capture. Try again after the window settles."));
        }
        for [x, y, width, height] in masks {
            for row in y..y + height {
                for col in x..x + width {
                    image.put_pixel(col, row, image::Rgba([0, 0, 0, 255]));
                }
            }
        }
        let encoding_error = |error: anyhow::Error| ToolError::new("CAPTURE_UNAVAILABLE", error.to_string());
        let mut frame = crate::desktop::frame(image::DynamicImage::ImageRgba8(image), region, 1280)
            .map_err(encoding_error)?;
        if frame.png.len() > 4 * 1024 * 1024 {
            // Leave room for PNG overhead even with high-entropy content.
            frame = crate::desktop::frame(image::DynamicImage::ImageRgba8(frame.pixels), None, 960)
                .map_err(encoding_error)?;
        }
        let source = region.map_or(String::new(), |[x, y, w, h]| format!(" · crop x={x} y={y} width={w} height={h}"));
        Ok((format!(
            "Window w{:X} {} ({}) · image {}×{} px · original window {}×{} px{source}",
            window.hwnd, quote(&window.title, 100), window.app, frame.width, frame.height, size.0, size.1
        ), frame.png))
    }

    fn timing(&self) -> Option<Value> {
        self.fast.as_ref().map(|session| session.last.clone())
    }

    fn call(&mut self, tool: &str, args: &Value, cancel: &AtomicBool) -> ToolResult {
        if let Some(session) = &mut self.fast {
            session.metrics = Default::default();
        }
        let started = Instant::now();
        let mut result = self.execute_step(tool, args, cancel);
        if let Some(session) = &mut self.fast {
            if tool == "status" {
                if let Ok(text) = &mut result {
                    text.push_str(&format!("\nFast mode · events: {} · last operation: {}", session.signal().is_some(), session.last));
                }
            } else {
                session.last = session.metrics.report(started.elapsed());
            }
        }
        result
    }
}

impl UiaEngine {
    fn dispatch(&mut self, tool: &str, args: &Value, cancel: &AtomicBool) -> ToolResult {
        match tool {
            "list_windows" => self.list_windows(args),
            "snapshot" => self.snapshot(args),
            "find" => self.find(args),
            "get" => self.get(args),
            "wait" => self.wait(args, cancel),
            "status" => self.status(args),
            "click" if args["button"].as_str() == Some("right") => self.right_click(args),
            "click" => self.click(args),
            "set_value" => self.write_value(args, if args["append"].as_bool() == Some(true) { "type" } else { "set_value" }),
            "toggle" => self.toggle(args, match args["state"].as_str() {
                Some("on") => "check",
                Some("off") => "uncheck",
                None => "toggle",
                Some(_) => return Err(ToolError::new("INVALID_ARGS", "state must be on or off.")),
            }),
            "expand" => self.expand(args, args["collapse"].as_bool() != Some(true)),
            "select" => self.select(args),
            "scroll" => self.scroll(args),
            "scroll_to" => self.scroll_to(args),
            "launch" => self.launch(args, cancel),
            "press" => self.press(args),
            "window" => match args["action"].as_str() {
                Some("close") => self.window_action(args, "close_app"),
                Some(action @ ("minimize" | "maximize" | "restore")) => self.window_action(args, action),
                _ => Err(ToolError::new("INVALID_ARGS", "action must be minimize, maximize, restore or close.")),
            },
            "batch" => self.batch(args, cancel),
            other => Err(ToolError::new("INVALID_ARGS", format!("Unknown tool {other}."))),
        }
    }
}

#[cfg(test)]
impl UiaEngine {
    /// Una llamada sin cancelación, para las pruebas.
    fn run(&mut self, tool: &str, args: &Value) -> ToolResult {
        self.call(tool, args, &AtomicBool::new(false))
    }
}

#[cfg(test)]
mod tests;
