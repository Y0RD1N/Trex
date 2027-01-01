//! Lo que la ventana de la esfera le pide a Windows y GPUI no ofrece: que no tome el foco, que deje pasar los clics, que vaya sin borde ni
//! sombra y que salga en la pantalla donde está trex.
//!
//! Lo que cambia su tamaño o si se ve se pide sin que nadie esté usando la ventana: si no, GPUI no se entera y dibuja a otra escala.
use gpui_kit::Window;
use trex_voice::orb::Look;

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use trex_voice::orb::{placement, size_points, Rect};
    use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWINDOWATTRIBUTE};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use super::*;

    pub type Handle = HWND;

    pub fn handle(window: &Window) -> Option<HWND> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
        Some(HWND(handle.hwnd.get() as _))
    }

    /// Le quita el borde, la sombra y las esquinas, y la hace invisible para el ratón y el teclado.
    pub fn bare(own: HWND) {
        let through = WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        // SAFETY: es la ventana recién creada, en su propio hilo; los atributos viven durante cada llamada.
        unsafe {
            SetWindowLongPtrW(own, GWL_STYLE, WS_POPUP.0 as isize);
            // Los que ya tiene se conservan: si se le quita el de dibujarse sin copia, Windows descarta también los nuevos.
            SetWindowLongPtrW(own, GWL_EXSTYLE, GetWindowLongPtrW(own, GWL_EXSTYLE) | through.0 as isize);
            let _ = SetLayeredWindowAttributes(own, COLORREF(0), 255, LWA_ALPHA);
            let set = |what: DWMWINDOWATTRIBUTE, value: i32| { let _ = DwmSetWindowAttribute(own, what, (&raw const value).cast(), size_of::<i32>() as u32); };
            set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0);
            set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0);
            let _ = SetWindowPos(own, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// La enseña en la pantalla de trex, o en la principal si trex está minimizado o escondido. Contesta cuántos píxeles mide su lado.
    pub fn show(own: HWND, look: &Look, trex: Option<HWND>) -> usize {
        // SAFETY: solo consulta ventanas y pantallas, y mueve la esfera desde su hilo; lo que rellena Windows vive en la pila.
        unsafe {
            let trex = trex.filter(|trex| IsWindowVisible(*trex).as_bool() && !IsIconic(*trex).as_bool());
            let monitor = trex.map_or_else(|| MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), |trex| MonitorFromWindow(trex, MONITOR_DEFAULTTONEAREST));
            let (mut info, mut dpi) = (MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }, (96, 96));
            let _ = GetMonitorInfoW(monitor, &mut info);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
            let scale = f64::from(dpi.0) / 96.;
            let side = (size_points(&look.size) * scale).round() as u32;
            let frame = trex.and_then(|trex| { let mut frame = RECT::default(); GetWindowRect(trex, &mut frame).ok().map(|()| area(frame)) });
            let (x, y) = placement(&look.position, side, (16. * scale).round() as i32, area(info.rcWork), frame);
            // Dos veces: al pasar a una pantalla con otra escala, GPUI cambia el tamaño por su cuenta.
            for _ in 0..2 { let _ = SetWindowPos(own, Some(HWND_TOPMOST), x, y, side as i32, side as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW); }
            side as usize
        }
    }

    pub fn hide(own: HWND) {
        // SAFETY: es la ventana de la esfera, viva y en su propio hilo.
        let _ = unsafe { ShowWindow(own, SW_HIDE) };
    }

    fn area(edges: RECT) -> Rect { Rect { x: edges.left, y: edges.top, width: (edges.right - edges.left).max(0) as u32, height: (edges.bottom - edges.top).max(0) as u32 } }
}

/// En los demás sistemas la voz aún no existe, ni por tanto la esfera.
#[cfg(not(windows))]
mod other {
    use super::*;
    pub type Handle = ();
    pub fn handle(_: &Window) -> Option<Handle> { None }
    pub fn bare((): Handle) {}
    pub fn show((): Handle, _: &Look, _: Option<Handle>) -> usize { 1 }
    pub fn hide((): Handle) {}
}
#[cfg(not(windows))]
pub use other::*;
