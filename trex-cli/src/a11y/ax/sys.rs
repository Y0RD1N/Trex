//! La API de accesibilidad de macOS (AXUIElement) y lo poco que hace falta de
//! CoreGraphics, con tipos seguros. Todo lo demás del motor está en `ax.rs`.
use super::super::ToolError;
use super::{Raw, Rect, Val};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::date::CFDate;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::{declare_TCFType, impl_CFTypeDescription, impl_TCFType};
use std::ffi::c_void;
use std::time::Instant;

#[repr(C)]
pub struct __AXUIElement(c_void);
pub type AXUIElementRef = *const __AXUIElement;
type AXError = i32;

declare_TCFType! {
    /// Un elemento de accesibilidad de otra aplicación.
    Element, AXUIElementRef
}
impl_TCFType!(Element, AXUIElementRef, AXUIElementGetTypeID);
impl_CFTypeDescription!(Element);

pub const SUCCESS: AXError = 0;
const INVALID_ELEMENT: AXError = -25202;
/// La app no respondió a tiempo (o está ocupada con un diálogo o un menú abierto).
pub const CANNOT_COMPLETE: AXError = -25204;
const API_DISABLED: AXError = -25211;

const AX_VALUE_POINT: u32 = 1;
const AX_VALUE_SIZE: u32 = 2;
const AX_VALUE_RANGE: u32 = 4;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementGetTypeID() -> core_foundation::base::CFTypeID;
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> AXError;
    fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef) -> AXError;
    fn AXUIElementCopyMultipleAttributeValues(element: AXUIElementRef, attributes: CFArrayRef, options: u32, values: *mut CFArrayRef) -> AXError;
    fn AXUIElementGetAttributeValueCount(element: AXUIElementRef, attribute: CFStringRef, count: *mut isize) -> AXError;
    fn AXUIElementCopyAttributeValues(element: AXUIElementRef, attribute: CFStringRef, index: isize, max: isize, values: *mut CFArrayRef) -> AXError;
    fn AXUIElementCopyElementAtPosition(application: AXUIElementRef, x: f32, y: f32, element: *mut AXUIElementRef) -> AXError;
    fn AXUIElementIsAttributeSettable(element: AXUIElementRef, attribute: CFStringRef, settable: *mut u8) -> AXError;
    fn AXUIElementSetAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef) -> AXError;
    fn AXUIElementCopyAttributeNames(element: AXUIElementRef, names: *mut CFArrayRef) -> AXError;
    fn AXUIElementCopyActionNames(element: AXUIElementRef, names: *mut CFArrayRef) -> AXError;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    fn AXValueGetTypeID() -> core_foundation::base::CFTypeID;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
    fn AXValueCreate(kind: u32, value: *const c_void) -> CFTypeRef;

    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPostToPid(pid: i32, event: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: *const c_void);
    fn CFPreferencesCopyAppValue(key: CFStringRef, app: CFStringRef) -> CFTypeRef;
}

fn cf(text: &str) -> CFString {
    CFString::new(text)
}

/// El permiso de Accesibilidad de macOS (de la app que abrió este proceso).
pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Lo que tarda como mucho cada consulta: una app colgada no puede bloquear al agente.
pub fn set_default_timeout(seconds: f32) {
    let system = unsafe { Element::wrap_under_create_rule(AXUIElementCreateSystemWide()) };
    unsafe { AXUIElementSetMessagingTimeout(system.as_concrete_TypeRef(), seconds) };
}

/// Milisegundos desde la última entrada física de la persona (ratón o teclado). Lo que
/// Trex envía a una app con `key` no pasa por el hardware y no cuenta.
pub fn idle_ms() -> u32 {
    const HID_STATE: i32 = 1;
    const ANY_INPUT: u32 = u32::MAX;
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(HID_STATE, ANY_INPUT) };
    (seconds.max(0.0) * 1_000.0).min(f64::from(u32::MAX)) as u32
}

pub fn error(code: AXError) -> ToolError {
    match code {
        INVALID_ELEMENT => ToolError::new("STALE_REF", "The element was removed. Take a new snapshot."),
        CANNOT_COMPLETE => ToolError::new("UNRESPONSIVE", "The application did not answer in time; it may be busy or showing a dialog. Wait with a11y_wait and look again."),
        API_DISABLED => ToolError::new("NO_PERMISSION",
            "macOS has not granted the Accessibility permission to Trex. Ask the user to enable it in System Settings, Privacy & Security, Accessibility."),
        code => ToolError::new("REFUSED", format!("The application refused the operation (accessibility error {code}).")),
    }
}

fn number(value: &CFType) -> Option<f64> {
    value.downcast::<CFNumber>().and_then(|number| number.to_f64())
        .or_else(|| value.downcast::<CFBoolean>().map(|flag| f64::from(u8::from(bool::from(flag)))))
}

fn text(value: &CFType) -> Option<String> {
    value.downcast::<CFString>().map(|text| text.to_string()).or_else(|| value.downcast::<CFDate>().and_then(|date| moment(date.abs_time())))
}

/// Una fecha de macOS (segundos desde 2001) en la hora de este equipo.
fn moment(seconds: f64) -> Option<String> {
    const FROM_1970_TO_2001: f64 = 978_307_200.0;
    let time = (seconds + FROM_1970_TO_2001).floor() as libc::time_t;
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&time, &mut local) }.is_null() {
        return None;
    }
    Some(format!("{:04}-{:02}-{:02} {:02}:{:02}", local.tm_year + 1900, local.tm_mon + 1, local.tm_mday, local.tm_hour, local.tm_min))
}

fn boolean(value: &CFType) -> Option<bool> {
    number(value).map(|number| number != 0.0)
}

/// Un `AXValue` con una estructura (punto, tamaño o rango) como dos números.
fn pair(value: &CFType, kind: u32) -> Option<(f64, f64)> {
    if value.type_of() != unsafe { AXValueGetTypeID() } {
        return None;
    }
    if kind == AX_VALUE_RANGE {
        let mut out = [0isize; 2];
        return (unsafe { AXValueGetValue(value.as_CFTypeRef(), kind, out.as_mut_ptr().cast()) } != 0).then(|| (out[0] as f64, out[1] as f64));
    }
    let mut out = [0f64; 2];
    (unsafe { AXValueGetValue(value.as_CFTypeRef(), kind, out.as_mut_ptr().cast()) } != 0).then_some((out[0], out[1]))
}

fn elements(array: CFArrayRef) -> Vec<Element> {
    if array.is_null() {
        return Vec::new();
    }
    let array: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(array) };
    array.iter().filter_map(|item| item.downcast::<Element>()).collect()
}

fn list(value: &CFType) -> Vec<Element> {
    value.downcast::<CFArray>().map(|array| {
        let array: CFArray<CFType> = unsafe { CFArray::wrap_under_get_rule(array.as_concrete_TypeRef()) };
        array.iter().filter_map(|item| item.downcast::<Element>()).collect()
    }).unwrap_or_default()
}

impl Element {
    pub fn application(pid: i32) -> Self {
        unsafe { Self::wrap_under_create_rule(AXUIElementCreateApplication(pid)) }
    }

    /// Plazo propio para las siguientes llamadas sobre este elemento (0: el general).
    pub fn timeout(&self, seconds: f32) {
        unsafe { AXUIElementSetMessagingTimeout(self.as_concrete_TypeRef(), seconds) };
    }

    pub fn attribute(&self, name: &str) -> Result<CFType, AXError> {
        let mut value: CFTypeRef = std::ptr::null();
        let code = unsafe { AXUIElementCopyAttributeValue(self.as_concrete_TypeRef(), cf(name).as_concrete_TypeRef(), &mut value) };
        if code == SUCCESS && !value.is_null() { Ok(unsafe { CFType::wrap_under_create_rule(value) }) } else { Err(code) }
    }

    /// Varios atributos en una sola consulta; los que no existen llegan como None.
    pub fn attributes(&self, names: &CFArray<CFString>) -> Result<Vec<Option<CFType>>, AXError> {
        let mut values: CFArrayRef = std::ptr::null();
        let code = unsafe { AXUIElementCopyMultipleAttributeValues(self.as_concrete_TypeRef(), names.as_concrete_TypeRef(), 0, &mut values) };
        if code != SUCCESS || values.is_null() {
            return Err(code);
        }
        let values: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(values) };
        const AX_VALUE_ERROR: u32 = 5;
        Ok(values.iter().map(|value| {
            let mut failure = 0i32;
            let missing = value.type_of() == unsafe { AXValueGetTypeID() }
                && unsafe { AXValueGetValue(value.as_CFTypeRef(), AX_VALUE_ERROR, (&mut failure as *mut i32).cast()) } != 0;
            (!missing).then(|| value.clone())
        }).collect())
    }

    pub fn element(&self, name: &str) -> Option<Element> {
        self.attribute(name).ok()?.downcast::<Element>()
    }

    pub fn elements(&self, name: &str) -> Vec<Element> {
        self.attribute(name).map(|value| list(&value)).unwrap_or_default()
    }

    /// Cuántos elementos tiene una lista, sin traerlos.
    pub fn count(&self, name: &str) -> usize {
        let mut count = 0;
        let code = unsafe { AXUIElementGetAttributeValueCount(self.as_concrete_TypeRef(), cf(name).as_concrete_TypeRef(), &mut count) };
        if code == SUCCESS { count.max(0) as usize } else { 0 }
    }

    /// Una parte de una lista (una tabla puede tener miles de filas).
    pub fn slice(&self, name: &str, from: usize, max: usize) -> Vec<Element> {
        let mut values: CFArrayRef = std::ptr::null();
        let code = unsafe { AXUIElementCopyAttributeValues(self.as_concrete_TypeRef(), cf(name).as_concrete_TypeRef(), from as isize, max as isize, &mut values) };
        if code == SUCCESS { elements(values) } else { Vec::new() }
    }

    pub fn string(&self, name: &str) -> Option<String> {
        self.attribute(name).ok().as_ref().and_then(text)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.attribute(name).ok().as_ref().and_then(number)
    }

    pub fn boolean(&self, name: &str) -> Option<bool> {
        self.attribute(name).ok().as_ref().and_then(boolean)
    }

    pub fn frame(&self) -> Option<Rect> {
        let (x, y) = pair(&self.attribute("AXPosition").ok()?, AX_VALUE_POINT)?;
        let (width, height) = pair(&self.attribute("AXSize").ok()?, AX_VALUE_SIZE)?;
        Some(Rect { x, y, width, height })
    }

    pub fn settable(&self, name: &str) -> bool {
        let mut settable = 0;
        unsafe { AXUIElementIsAttributeSettable(self.as_concrete_TypeRef(), cf(name).as_concrete_TypeRef(), &mut settable) == SUCCESS && settable != 0 }
    }

    fn set(&self, name: &str, value: CFTypeRef) -> Result<(), AXError> {
        match unsafe { AXUIElementSetAttributeValue(self.as_concrete_TypeRef(), cf(name).as_concrete_TypeRef(), value) } {
            SUCCESS => Ok(()),
            code => Err(code),
        }
    }

    pub fn set_string(&self, name: &str, value: &str) -> Result<(), AXError> {
        self.set(name, cf(value).as_CFTypeRef())
    }

    pub fn set_boolean(&self, name: &str, value: bool) -> Result<(), AXError> {
        self.set(name, CFBoolean::from(value).as_CFTypeRef())
    }

    pub fn set_number(&self, name: &str, value: f64) -> Result<(), AXError> {
        self.set(name, CFNumber::from(value).as_CFTypeRef())
    }

    pub fn set_elements(&self, name: &str, value: &[Element]) -> Result<(), AXError> {
        self.set(name, CFArray::from_CFTypes(value).as_CFTypeRef())
    }

    /// Deja el cursor de un texto en una posición (en unidades UTF-16, como el sistema).
    pub fn set_caret(&self, position: usize) -> Result<(), AXError> {
        let range = [position as isize, 0isize];
        let value = unsafe { AXValueCreate(AX_VALUE_RANGE, range.as_ptr().cast()) };
        if value.is_null() {
            return Err(CANNOT_COMPLETE);
        }
        let value = unsafe { CFType::wrap_under_create_rule(value) };
        self.set("AXSelectedTextRange", value.as_CFTypeRef())
    }

    pub fn set_frame(&self, frame: Rect) -> Result<(), AXError> {
        // Tamaño, posición y tamaño: macOS recorta el primero si no cabe donde está ahora.
        for (name, kind, pair) in [("AXSize", AX_VALUE_SIZE, [frame.width, frame.height]), ("AXPosition", AX_VALUE_POINT, [frame.x, frame.y]),
            ("AXSize", AX_VALUE_SIZE, [frame.width, frame.height])] {
            let value = unsafe { AXValueCreate(kind, pair.as_ptr().cast()) };
            if value.is_null() {
                return Err(CANNOT_COMPLETE);
            }
            self.set(name, unsafe { CFType::wrap_under_create_rule(value) }.as_CFTypeRef())?;
        }
        Ok(())
    }

    /// Si el elemento declara un atributo. WebKit contesta «no» a casi todos, también a los que
    /// no tiene; solo los declara cuando le corresponden.
    /// Si es un elemento de una colección, como los iconos del Finder: lo elige la colección.
    fn in_collection(&self) -> bool {
        !self.in_page() && std::iter::successors(self.element("AXParent"), |parent| parent.element("AXParent")).take(2)
            .any(|parent| matches!(parent.string("AXSubrole").as_deref(), Some("AXSectionList" | "AXCollectionList")))
    }

    /// Si pertenece a una página web, sea de WebKit o de Chromium.
    pub fn in_page(&self) -> bool {
        self.declares("AXDOMIdentifier")
    }

    fn declares(&self, name: &str) -> bool {
        let mut names: CFArrayRef = std::ptr::null();
        if unsafe { AXUIElementCopyAttributeNames(self.as_concrete_TypeRef(), &mut names) } != SUCCESS || names.is_null() {
            return false;
        }
        let names: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(names) };
        let found = names.iter().filter_map(|item| text(&item)).any(|item| item == name);
        found
    }

    /// Acciones del sistema (`AXPress`…); las propias de cada app llevan otro formato.
    pub fn actions(&self) -> Vec<String> {
        let mut names: CFArrayRef = std::ptr::null();
        if unsafe { AXUIElementCopyActionNames(self.as_concrete_TypeRef(), &mut names) } != SUCCESS || names.is_null() {
            return Vec::new();
        }
        let names: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(names) };
        names.iter().filter_map(|name| text(&name)).filter(|name| name.starts_with("AX")).collect()
    }

    pub fn perform(&self, action: &str) -> Result<(), AXError> {
        match unsafe { AXUIElementPerformAction(self.as_concrete_TypeRef(), cf(action).as_concrete_TypeRef()) } {
            SUCCESS => Ok(()),
            code => Err(code),
        }
    }

    /// Identificador de la ventana para el sistema: es el mismo para todos los procesos,
    /// así que sirve para las reservas entre agentes. No hay una API pública; sin ella,
    /// se deriva del elemento.
    pub fn window_number(&self) -> isize {
        type GetWindow = unsafe extern "C" fn(AXUIElementRef, *mut u32) -> AXError;
        static LOOKUP: std::sync::OnceLock<Option<GetWindow>> = std::sync::OnceLock::new();
        let lookup = LOOKUP.get_or_init(|| unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"_AXUIElementGetWindow".as_ptr());
            (!symbol.is_null()).then(|| std::mem::transmute::<*mut c_void, GetWindow>(symbol))
        });
        if let Some(lookup) = lookup {
            let mut number = 0;
            if unsafe { lookup(self.as_concrete_TypeRef(), &mut number) } == SUCCESS && number != 0 {
                return number as isize;
            }
        }
        let hash = unsafe { core_foundation::base::CFHash(self.as_CFTypeRef()) };
        // Bit alto puesto: nunca coincide con un identificador del sistema.
        ((hash as u32) | 0x8000_0000) as isize
    }
}

/// Una ventana del sistema: basta para saber qué apps tienen ventanas, en orden de delante a atrás.
pub struct Owner {
    pub pid: i32,
    pub name: String,
}

/// La app que está al frente. El sistema no lo dice a un proceso sin ventana: se le pregunta a
/// cada app, primero a las que tienen ventanas.
pub fn frontmost() -> Option<i32> {
    let front = |pid: &i32| {
        let app = Element::application(*pid);
        app.timeout(0.5);
        app.boolean("AXFrontmost") == Some(true)
    };
    let pids = |layers| owners(layers).into_iter().map(|owner| owner.pid);
    let windows: Vec<i32> = pids(WINDOW_LAYERS).collect();
    windows.iter().copied().find(front).or_else(|| pids((f64::MIN, f64::MAX)).filter(|pid| !windows.contains(pid)).find(front))
}

/// Menús que una app tiene abiertos en pantalla sin colgarlos de ningún elemento (los
/// desplegables de Safari): se llega a ellos por el sitio que ocupa su ventana.
pub fn floating_menus(pid: i32) -> Vec<Element> {
    const ON_SCREEN: u32 = 1;
    const MENU_LAYER: f64 = 101.0;
    let app = Element::application(pid);
    app.timeout(0.7);
    let mut menus: Vec<Element> = Vec::new();
    for window in window_list(ON_SCREEN).into_iter().filter(|window| window.pid == pid && window.layer == MENU_LAYER) {
        let Some(area) = window.bounds else { continue };
        let mut found: AXUIElementRef = std::ptr::null();
        let (x, y) = (area.x + area.width / 2.0, area.y + area.height / 2.0);
        if unsafe { AXUIElementCopyElementAtPosition(app.as_concrete_TypeRef(), x as f32, y as f32, &mut found) } != SUCCESS || found.is_null() {
            continue;
        }
        let mut current = Some(unsafe { Element::wrap_under_create_rule(found) });
        for _ in 0..6 {
            let Some(element) = current else { break };
            if element.string("AXRole").as_deref() == Some("AXMenu") {
                if !menus.contains(&element) {
                    menus.push(element);
                }
                break;
            }
            current = element.element("AXParent");
        }
    }
    menus
}

/// De la ventana normal (0) al panel modal (8); por encima van menús, Dock y avisos.
const WINDOW_LAYERS: (f64, f64) = (0.0, 8.0);

/// Apps con ventanas normales o diálogos, de delante a atrás.
pub fn window_owners() -> Vec<Owner> {
    owners(WINDOW_LAYERS)
}

/// Apps con alguna ventana en esas capas. La lista del sistema siempre está al día, también en
/// un proceso sin ventana (la de `NSWorkspace` solo se actualiza con un bucle de eventos).
fn owners((from, to): (f64, f64)) -> Vec<Owner> {
    const ALL: u32 = 0;
    let mut owners: Vec<Owner> = Vec::new();
    for window in window_list(ALL) {
        if (from..=to).contains(&window.layer) && !owners.iter().any(|owner| owner.pid == window.pid) {
            owners.push(Owner { pid: window.pid, name: window.owner });
        }
    }
    owners
}

struct ListedWindow {
    pid: i32,
    owner: String,
    layer: f64,
    bounds: Option<Rect>,
}

fn window_list(option: u32) -> Vec<ListedWindow> {
    let array = unsafe { CGWindowListCopyWindowInfo(option, 0) };
    if array.is_null() {
        return Vec::new();
    }
    let array: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(array) };
    let dictionary = |value: &CFType| -> Option<CFDictionary<CFString, CFType>> {
        value.downcast::<CFDictionary>().map(|info| unsafe { CFDictionary::wrap_under_get_rule(info.as_concrete_TypeRef() as CFDictionaryRef) })
    };
    array.iter().filter_map(|item| {
        let info = dictionary(&item)?;
        let field = |name: &str| info.find(cf(name)).map(|value| value.clone());
        let bounds = field("kCGWindowBounds").as_ref().and_then(dictionary).and_then(|area| {
            let side = |name: &str| area.find(cf(name)).and_then(|value| number(&value));
            Some(Rect { x: side("X")?, y: side("Y")?, width: side("Width")?, height: side("Height")? })
        });
        Some(ListedWindow {
            pid: field("kCGWindowOwnerPID").as_ref().and_then(number)? as i32,
            owner: field("kCGWindowOwnerName").as_ref().and_then(text).unwrap_or_default(),
            layer: field("kCGWindowLayer").as_ref().and_then(number)?,
            bounds,
        })
    }).collect()
}

/// Ruta del ejecutable de un proceso.
pub fn executable(pid: i32) -> Option<String> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (length > 0).then(|| String::from_utf8_lossy(&buffer[..length as usize]).into_owned())
}

/// Cuándo arrancó un proceso: distingue una ventana de otra con el mismo número tras reiniciar.
pub fn started(pid: i32) -> u64 {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let read = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
    if read == size { info.pbi_start_tvsec } else { 0 }
}

/// Distribución de teclado elegida («com.apple.keylayout.Spanish-ISO»).
pub fn keyboard_layout() -> Option<String> {
    let value = unsafe {
        CFPreferencesCopyAppValue(cf("AppleCurrentKeyboardLayoutInputSourceID").as_concrete_TypeRef(), cf("com.apple.HIToolbox").as_concrete_TypeRef())
    };
    if value.is_null() { None } else { text(&unsafe { CFType::wrap_under_create_rule(value) }) }
}

/// Pulsa y suelta una tecla con modificadores, solo para ese proceso: no pasa por la
/// entrada del sistema ni puede acabar en otra app.
pub fn key(pid: i32, code: u16, flags: u64) -> bool {
    for down in [true, false] {
        let event = unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), code, down) };
        if event.is_null() {
            return false;
        }
        unsafe {
            CGEventSetFlags(event, flags);
            CGEventPostToPid(pid, event);
            CFRelease(event);
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    true
}

// --- Lectura del árbol ---------------------------------------------------------------

const ATTRIBUTES: [&str; 21] = ["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXValue", "AXEnabled", "AXFocused", "AXSelected", "AXExpanded",
    "AXDisclosing", "AXPosition", "AXSize", "AXPlaceholderValue", "AXTitleUIElement", "AXMinValue", "AXMaxValue", "AXMenuItemMarkChar", "AXHelp",
    "AXHidden", "AXModal", "AXChildren"];

/// El menú de la manzana (apagar, reiniciar, cerrar sesión…) es del sistema, no de la app.
pub fn system_menu(index: usize, item: &Element) -> bool {
    index == 0 && item.string("AXTitle").as_deref() == Some("Apple")
}

/// Qué se lee de un árbol.
#[derive(Clone, Copy)]
pub struct Fetch {
    pub max_depth: usize,
    pub max_nodes: usize,
    /// Todas las filas de las tablas, no solo las que se ven.
    pub all_rows: bool,
    /// Abrir los menús (su contenido se lee sin mostrarlos).
    pub menus: bool,
    pub deadline: Instant,
}

/// Un árbol leído: los datos y, en la misma posición, su elemento.
#[derive(Default)]
pub struct Tree {
    pub raws: Vec<Raw>,
    pub elements: Vec<Element>,
    pub truncated: bool,
}

pub struct Reader {
    names: CFArray<CFString>,
}

impl Default for Reader {
    fn default() -> Self {
        Self { names: CFArray::from_CFTypes(&ATTRIBUTES.map(CFString::new)) }
    }
}

impl Reader {
    /// Lee un elemento y devuelve también sus hijos.
    pub fn read(&self, element: &Element) -> Result<(Raw, Vec<Element>), ToolError> {
        let mut values = element.attributes(&self.names).map_err(error)?;
        values.resize(ATTRIBUTES.len(), None);
        let get = |name: &str| ATTRIBUTES.iter().position(|attribute| *attribute == name).and_then(|index| values[index].as_ref());
        let string = |name: &str| get(name).and_then(text).filter(|text| !text.trim().is_empty());
        let flag = |name: &str| get(name).and_then(boolean);
        let role = string("AXRole").unwrap_or_default();
        let subrole = string("AXSubrole").unwrap_or_default();
        let secure = subrole == "AXSecureTextField";
        let value = get("AXValue").filter(|_| !secure).and_then(|value| text(value).map(Val::Text).or_else(|| number(value).map(Val::Number)));
        let point = get("AXPosition").and_then(|value| pair(value, AX_VALUE_POINT));
        let size = get("AXSize").and_then(|value| pair(value, AX_VALUE_SIZE));
        let title = string("AXTitle");
        let description = string("AXDescription");
        // El rótulo de un campo suele ser otro elemento («Nombre:» a su izquierda).
        let label = if title.is_none() && description.is_none() {
            get("AXTitleUIElement").and_then(|value| value.downcast::<Element>())
                .and_then(|label| label.string("AXValue").or_else(|| label.string("AXTitle"))).filter(|text| !text.trim().is_empty())
        } else {
            None
        };
        let writable = matches!(role.as_str(), "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSlider" | "AXIncrementor") && element.settable("AXValue")
            // El nombre de un archivo en el Finder: cambia lo que se ve, no el archivo.
            && !(role == "AXTextField" && element.string("AXFilename").is_some());
        // Cada consulta cuesta: no se piden las acciones de lo que nunca las tiene.
        let silent = matches!(role.as_str(), "AXWindow" | "AXSheet" | "AXScrollBar" | "AXSplitter" | "AXMenuBar" | "AXMenu" | "AXColumn" | "AXSplitGroup"
            | "AXScrollArea" | "AXValueIndicator" | "AXTabGroup" | "AXToolbar");
        // Las filas de una lista jerárquica usan AXDisclosing; lo demás, AXExpanded.
        let expanded = if subrole == "AXOutlineRow" {
            flag("AXDisclosing")
        } else {
            let plain = matches!(role.as_str(), "AXStaticText" | "AXHeading" | "AXWebArea" | "AXImage" | "AXScrollArea" | "AXTextField" | "AXTextArea" | "AXList" | "AXTable");
            flag("AXExpanded").filter(|open| *open || (!plain && element.declares("AXExpanded")))
        };
        // También dice que se puede elegir cualquier fila: lo sabe la tabla, salvo las de una página.
        let selected = flag("AXSelected").filter(|chosen| *chosen || match role.as_str() {
            "AXRow" => !element.in_page() && element.element("AXParent").is_some_and(|table| table.settable("AXSelectedRows")),
            "AXCell" | "AXGroup" | "AXStaticText" => element.settable("AXSelected"),
            "AXImage" => element.settable("AXSelected") || element.in_collection(),
            _ => true,
        });
        let raw = Raw {
            title, description, label, value, writable,
            help: string("AXHelp"),
            placeholder: string("AXPlaceholderValue"),
            enabled: flag("AXEnabled"),
            focused: flag("AXFocused").unwrap_or(false),
            selected, expanded,
            marked: string("AXMenuItemMarkChar").is_some(),
            hidden: flag("AXHidden").unwrap_or(false),
            frame: point.zip(size).map(|((x, y), (width, height))| Rect { x, y, width, height }),
            range: get("AXMinValue").and_then(number).zip(get("AXMaxValue").and_then(number)),
            actions: if silent { Vec::new() } else { element.actions() },
            role, subrole,
            ..Raw::default()
        };
        let children = get("AXChildren").map(list).unwrap_or_default();
        Ok((raw, children))
    }

    /// Los hijos que importan: de una tabla, sus cabeceras y filas (no las columnas, que
    /// repiten las mismas celdas); de una lista enorme, lo que se ve.
    fn children(&self, element: &Element, raw: &Raw, children: Vec<Element>, fetch: &Fetch) -> Vec<Element> {
        const MANY: usize = 300;
        match raw.role.as_str() {
            "AXTable" | "AXOutline" => {
                // En una tabla web la cabecera es también la primera fila: no se repite.
                let first = |group: &Element| group.elements("AXChildren").into_iter().next();
                let top = element.slice("AXRows", 0, 1);
                let mut kids: Vec<Element> = element.element("AXHeader")
                    .filter(|header| top.first().is_none_or(|row| row != header && first(row) != first(header))).into_iter().collect();
                let visible = if fetch.all_rows { Vec::new() } else { element.elements("AXVisibleRows") };
                let rows = if visible.is_empty() { element.slice("AXRows", 0, fetch.max_nodes) } else { visible };
                if rows.is_empty() {
                    return children;
                }
                kids.extend(rows);
                kids
            }
            "AXMenuItem" | "AXMenuBarItem" if !fetch.menus => Vec::new(),
            // Las flechas y el tirador de una barra: se mueve por su valor.
            "AXScrollBar" | "AXSlider" | "AXSplitter" => Vec::new(),
            "AXMenuBar" => children.into_iter().enumerate().filter(|(index, item)| !system_menu(*index, item)).map(|(_, item)| item).collect(),
            _ if children.len() > MANY && !fetch.all_rows => {
                let visible = element.elements("AXVisibleChildren");
                if visible.is_empty() { children } else { visible }
            }
            _ => children,
        }
    }

    /// Lee un árbol en orden, con límites de elementos, profundidad y tiempo. Una parte que
    /// no responde se deja fuera; solo falla si no responde la raíz.
    pub fn tree(&self, root: &Element, clip: Option<Rect>, fetch: Fetch) -> Result<Tree, ToolError> {
        struct Walker<'a> {
            reader: &'a Reader,
            fetch: Fetch,
            tree: Tree,
            stalled: usize,
        }
        impl Walker<'_> {
            fn visit(&mut self, element: Element, read: Option<(Raw, Vec<Element>)>, parent: Option<usize>, clip: Option<Rect>, depth: usize, level: usize) {
                // Los grupos de maquetación de una página no cuentan; `level` pone el tope real.
                if level > 120 || depth > self.fetch.max_depth || self.stalled >= 3 {
                    self.tree.truncated = true;
                    return;
                }
                if self.tree.raws.len() >= self.fetch.max_nodes || Instant::now() >= self.fetch.deadline {
                    self.tree.truncated = true;
                    return;
                }
                let (mut raw, children) = match read.map(Ok).unwrap_or_else(|| self.reader.read(&element)) {
                    Ok(read) => read,
                    Err(error) => {
                        self.stalled += usize::from(error.code == "UNRESPONSIVE");
                        return;
                    }
                };
                if raw.hidden {
                    return;
                }
                let around = parent.and_then(|parent| self.tree.raws[parent].frame);
                let clip = super::place(&mut raw, clip, around);
                raw.parent = parent;
                let index = self.tree.raws.len();
                let depth = depth + usize::from(!super::is_layout(&raw.role));
                let kids = self.reader.children(&element, &raw, children, &self.fetch);
                self.tree.raws.push(raw);
                self.tree.elements.push(element);
                for kid in kids {
                    let next = self.tree.raws.len();
                    self.visit(kid, None, Some(index), clip, depth, level + 1);
                    if self.tree.raws.len() > next {
                        self.tree.raws[index].kids.push(next);
                    }
                }
            }
        }
        let read = self.read(root)?;
        let mut walker = Walker { reader: self, fetch, tree: Tree::default(), stalled: 0 };
        walker.visit(root.clone(), Some(read), None, clip, 0, 0);
        let mut tree = walker.tree;
        // El Finder dice que todas las celdas de su barra lateral tienen el foco.
        if tree.raws.iter().filter(|raw| raw.role == "AXCell" && raw.focused).count() > 1 {
            tree.raws.iter_mut().filter(|raw| raw.role == "AXCell").for_each(|raw| raw.focused = false);
        }
        Ok(tree)
    }
}
