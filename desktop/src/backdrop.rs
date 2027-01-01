//! El fondo de la ventana que pone Windows 11: Mica, Mica intensa y acrílico. Donde no hay, la ventana se queda opaca. De
//! `src/windowMaterial.ts` y `src-tauri/src/window_material.rs`.
use gpui_kit::*;

use crate::theme::Backdrop;

/// La primera compilación de Windows 11, la que trae Mica, y desde la que se pueden pedir los demás.
#[cfg(any(windows, test))]
const MICA: u32 = 22000;
#[cfg(any(windows, test))]
const ALL: u32 = 22523;

/// Lo que puede poner esta versión de Windows; si no tiene el pedido, el más parecido.
#[cfg(any(windows, test))]
fn supported(wanted: Backdrop, build: u32) -> Backdrop {
    match wanted { Backdrop::Solid => Backdrop::Solid, wanted if build >= ALL => wanted, _ if build >= MICA => Backdrop::Mica, _ => Backdrop::Solid }
}

/// Lo que se va a ver de verdad. Con «Reducir transparencias» en el sistema, un fondo opaco.
#[cfg(windows)]
pub fn possible(wanted: Backdrop) -> Backdrop {
    let flat = || windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").and_then(|key| key.get_u32("EnableTransparency")).is_ok_and(|on| on == 0);
    if wanted == Backdrop::Solid || flat() { Backdrop::Solid } else { supported(wanted, windows_version::OsVersion::current().build) }
}

#[cfg(not(windows))]
pub fn possible(_: Backdrop) -> Backdrop { Backdrop::Solid }

/// Pone o quita el fondo, claro u oscuro como la interfaz.
#[cfg(windows)]
pub fn put(window: &Window, backdrop: Backdrop, dark: bool) {
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "dwmapi")]
    extern "system" { fn DwmSetWindowAttribute(window: isize, attribute: u32, value: *const i32, size: u32) -> i32; }
    /// Si los bordes y el fondo son oscuros, y qué fondo pinta el sistema.
    const DARK: u32 = 20;
    const KIND: u32 = 38;

    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else { return };
    // SAFETY: la ventana está viva y cada valor son los cuatro bytes que espera la llamada. Un atributo que no se conoce solo da error.
    let say = |attribute: u32, value: i32| unsafe { DwmSetWindowAttribute(handle.hwnd.get(), attribute, &value, 4) };
    say(DARK, dark.into());
    // GPUI solo pinta con transparencia si sabe que hay un fondo detrás; el acrílico del sistema no lo tiene, así que se pone después.
    window.set_background_appearance(match backdrop { Backdrop::Solid => WindowBackgroundAppearance::Opaque, Backdrop::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop, _ => WindowBackgroundAppearance::MicaBackdrop });
    match backdrop { Backdrop::Solid => { say(KIND, 1); } Backdrop::Acrylic => { say(KIND, 3); } _ => {} }
}

#[cfg(not(windows))]
pub fn put(_: &Window, _: Backdrop, _: bool) {}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn each_backdrop_needs_its_windows() {
        for (wanted, build, put) in [(Backdrop::MicaAlt, 19045, Backdrop::Solid), (Backdrop::MicaAlt, 22000, Backdrop::Mica), (Backdrop::Acrylic, 22000, Backdrop::Mica), (Backdrop::Acrylic, 26200, Backdrop::Acrylic), (Backdrop::Solid, 26200, Backdrop::Solid)] {
            assert_eq!(supported(wanted, build), put);
        }
    }
}
