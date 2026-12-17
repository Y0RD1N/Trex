//! Marco breve alrededor del control. La acción ya figura en el anclaje
//! de la ventana. Es una ventana por encima de todo que no
//! recibe clics (`WS_EX_TRANSPARENT`) ni foco (`WS_EX_NOACTIVATE`), no sale en la
//! barra de tareas ni en las capturas: se ve, pero no estorba. La ventana entera
//! la marca la cinta del aura (`crate::aura`).
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetStockObject, InvalidateRect, RoundRect, SelectObject,
    NULL_BRUSH, PAINTSTRUCT, PS_SOLID,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Clase de la ventana del marco: no se lista como ventana de la persona.
pub const CLASS: &str = "TrexA11yHighlight";
/// Color que la ventana deja transparente (magenta).
const KEY: COLORREF = COLORREF(0x00FF_00FF);

fn accent() -> COLORREF {
    let color = crate::aura::control_color(true);
    COLORREF(u32::from(color.0) | (u32::from(color.1) << 8) | (u32::from(color.2) << 16))
}
const SHOW: u32 = WM_APP + 1;
const BORDER: i32 = 2;
const GAP: i32 = 5;
const VISIBLE_MS: u32 = 900;

static TARGET: Mutex<Option<RECT>> = Mutex::new(None);

pub struct Highlighter {
    window: isize,
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            SHOW => {
                if let Some(rect) = TARGET.lock().ok().and_then(|target| *target) {
                    let pad = BORDER + GAP;
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), rect.left - pad, rect.top - pad,
                        rect.right - rect.left + 2 * pad, rect.bottom - rect.top + 2 * pad, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    let _ = InvalidateRect(Some(hwnd), None, true);
                    SetTimer(Some(hwnd), 1, VISIBLE_MS, None);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), 1);
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut paint);
                let mut area = RECT::default();
                let _ = GetClientRect(hwnd, &mut area);
                let transparent = CreateSolidBrush(KEY);
                FillRect(hdc, &area, transparent);
                let _ = DeleteObject(transparent.into());
                // Marco redondeado alrededor del elemento.
                let pen = CreatePen(PS_SOLID, BORDER, accent());
                let previous_pen = SelectObject(hdc, pen.into());
                let previous_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                let _ = RoundRect(hdc, 1, 1, area.right - 1, area.bottom - 1, 18, 18);
                SelectObject(hdc, previous_brush);
                SelectObject(hdc, previous_pen);
                let _ = DeleteObject(pen.into());
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

impl Highlighter {
    /// Crea la ventana del resaltado en su propio hilo; None si no se puede (sin escritorio).
    pub fn start() -> Option<Self> {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                let _ = sender.send(0);
                return;
            };
            let class: PCWSTR = w!("TrexA11yHighlight");
            let definition = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&definition);
            let window = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class, w!("Trex"), WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None);
            let Ok(window) = window else {
                let _ = sender.send(0);
                return;
            };
            let _ = SetLayeredWindowAttributes(window, KEY, 235, LWA_COLORKEY | LWA_ALPHA);
            // Fuera de las capturas, como el aura: el control de computadora no lo ve.
            if SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE).is_err() {
                let _ = DestroyWindow(window);
                let _ = sender.send(0);
                return;
            }
            let _ = sender.send(window.0 as isize);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        });
        receiver.recv_timeout(Duration::from_secs(2)).ok().filter(|window| *window != 0).map(|window| Self { window })
    }

    /// Resalta un rectángulo de la pantalla (coordenadas físicas) con la acción en curso.
    pub fn show(&self, rect: RECT) {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        if let Ok(mut target) = TARGET.lock() {
            *target = Some(rect);
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(self.window as _)), SHOW, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Highlighter {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.window as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
