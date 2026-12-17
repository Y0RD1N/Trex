//! Pruebas con una ventana Win32 real del propio proceso: fuera de la pantalla,
//! sin activarse y sin barra de tareas, para no molestar a quien use el equipo.
use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::mpsc;
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

static CLICKS: AtomicUsize = AtomicUsize::new(0);
/// Las pruebas con ventanas reales, de una en una: en la app hay un solo motor por
/// proceso, y crear varios a la vez a veces falla con un error genérico de Windows.
static REAL_WINDOWS: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Suma de los giros de rueda que recibió la ventana de la rueda.
static WHEEL: AtomicI32 = AtomicI32::new(0);
const BUTTON_ID: usize = 101;
/// «Agregar» crea un botón nuevo en la ventana; «Abrir diálogo», una ventana nueva.
const ADD_ID: usize = 105;
const DIALOG_ID: usize = 107;
const RECREATE_CHECK: u32 = WM_APP + 22;

unsafe extern "system" fn dialog_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Ventana sin desplazamiento por accesibilidad (como una app Qt): solo entiende
/// la rueda del ratón, y con ella mueve sus dos botones.
unsafe extern "system" fn wheel_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_MOUSEWHEEL {
        let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16 as i32;
        let total = WHEEL.fetch_add(delta, Ordering::SeqCst) + delta;
        for (id, x) in [(301, 10), (302, 140)] {
            if let Ok(button) = unsafe { GetDlgItem(Some(hwnd), id) } {
                let _ = unsafe { MoveWindow(button, x, 100 + total / 12, 120, 28, true) };
            }
        }
        return LRESULT(0);
    }
    if message == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let clicked = message == WM_COMMAND && ((wparam.0 >> 16) & 0xffff) as u32 == BN_CLICKED;
    match message {
        RECREATE_CHECK => unsafe {
            if let Ok(old) = GetDlgItem(Some(hwnd), 102) {
                let _ = DestroyWindow(old);
            }
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            for index in 0..wparam.0.clamp(1, 2) {
                if let Ok(replacement) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("Recordar"),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
                    10, 46 + index as i32 * 24, 200, 24, Some(hwnd), Some(HMENU((102 + index * 20) as _)), Some(instance), None) {
                    SendMessageW(replacement, BM_SETCHECK, Some(WPARAM(1)), None); // BST_CHECKED
                }
            }
            LRESULT(0)
        },
        WM_COMMAND if clicked && wparam.0 & 0xffff == BUTTON_ID => {
            CLICKS.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        }
        WM_COMMAND if clicked && wparam.0 & 0xffff == ADD_ID => unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("Nuevo"), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                230, 10, 100, 28, Some(hwnd), Some(HMENU(106 as _)), Some(instance), None);
            // También cambia un valor que ya estaba y el título de la ventana.
            if let Ok(edit) = GetDlgItem(Some(hwnd), 103) {
                let _ = SetWindowTextW(edit, w!("agregado"));
            }
            let _ = SetWindowTextW(hwnd, w!("Trex a11y test (1)"));
            LRESULT(0)
        },
        WM_COMMAND if clicked && wparam.0 & 0xffff == DIALOG_ID => unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            if let Ok(dialog) = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("TrexA11yTestDialog"), w!("Trex a11y dialog"), WS_OVERLAPPEDWINDOW,
                -4000, -3500, 300, 160, Some(hwnd), None, Some(instance), None) {
                let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("Cerrar"), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                    10, 10, 100, 28, Some(dialog), Some(HMENU(201 as _)), Some(instance), None);
                let _ = ShowWindow(dialog, SW_SHOWNOACTIVATE);
            }
            LRESULT(0)
        },
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

struct TestWindow {
    hwnd: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[test]
fn capture_regions_are_window_relative_and_out_of_bounds_requests_fail() {
    let frame = RECT { left: -340, top: 80, right: -140, bottom: 180 };
    assert_eq!(capture_intersection(RECT { left: -360, top: 100, right: -280, bottom: 190 }, frame), Some([0, 20, 60, 80]));
    assert_eq!(capture_intersection(RECT { left: -360, top: 100, right: -340, bottom: 190 }, frame), None);
    assert_eq!(requested_capture_region(&json!({"x": 40, "y": 30, "width": 160, "height": 70}), (200, 100)).unwrap(), [40, 30, 160, 70]);
    for region in [
        json!({"x": 41, "y": 30, "width": 160, "height": 70}),
        json!({"x": -1, "y": 0, "width": 60, "height": 70}),
        json!({"x": 0, "y": 0, "width": 0, "height": 70}),
        json!({"x": 0, "y": 0, "width": u64::MAX, "height": 70}),
    ] {
        assert_eq!(requested_capture_region(&region, (200, 100)).unwrap_err().code, "INVALID_ARGS");
    }
}

/// Requires an unlocked Windows desktop. The two windows belong to this test,
/// are small, and use WS_EX_NOACTIVATE so the foreground stays with the user.
#[test]
#[ignore = "requires an interactive Windows desktop and Windows Graphics Capture"]
fn captures_only_the_selected_window_redacts_passwords_and_crops() {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject};

    fn visual(name: PCWSTR, color: u32, cover: bool) -> TestWindow {
        // Pass the static string address so the UI thread can construct PCWSTR.
        let name = name.as_ptr() as usize;
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let name = PCWSTR(name as *const u16);
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let brush = CreateSolidBrush(COLORREF(color));
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure), lpszClassName: name, hInstance: instance,
                hbrBackground: brush, ..Default::default()
            });
            let extra = if cover { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) };
            let hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | extra, name, name, WS_OVERLAPPEDWINDOW,
                32, 40, 260, 180, None, None, Some(instance), None).unwrap();
            if !cover {
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), w!("fake-test-password"), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_PASSWORD as u32),
                    20, 40, 90, 24, Some(hwnd), Some(HMENU(109 as _)), Some(instance), None).unwrap();
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("Capture button"), WS_CHILD | WS_VISIBLE,
                    20, 80, 90, 24, Some(hwnd), Some(HMENU(110 as _)), Some(instance), None).unwrap();
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            sender.send(hwnd.0 as isize).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let _ = UnregisterClassW(name, Some(instance));
            let _ = DeleteObject(brush.into());
        });
        TestWindow { hwnd: receiver.recv().unwrap(), thread: Some(thread) }
    }

    let _lock = REAL_WINDOWS.lock().unwrap();
    let mut engine = UiaEngine::new(false).unwrap();
    let front = foreground();
    let window = visual(w!("TrexCaptureFixture"), 0x0022BB11, false);
    let cover = visual(w!("TrexCaptureCover"), 0x00FF00FF, true);
    let id = format!("w{:X}", window.hwnd);
    let args = json!({"window_id": id});
    let cancel = AtomicBool::new(false);
    let (_, png) = engine.screenshot(&args, &cancel).unwrap();
    let image = image::load_from_memory(&png).unwrap().to_rgba8();
    assert!(image.pixels().any(|pixel| pixel.0 == [0x11, 0xBB, 0x22, 255]));
    assert!(!image.pixels().any(|pixel| pixel.0 == [255, 0, 255, 255]));
    let hwnd = HWND(window.hwnd as _);
    let field = unsafe { GetDlgItem(Some(hwnd), 109) }.unwrap();
    let [x, y, width, height] = capture_intersection(window_rect(field.0 as isize).unwrap(), capture_bounds(hwnd).unwrap()).unwrap();
    assert_eq!(image.get_pixel(x + width / 2, y + height / 2).0, [0, 0, 0, 255]);
    let (_, cropped) = engine.screenshot(&json!({"window_id": id, "region": {"x": x, "y": y, "width": width, "height": height}}), &cancel).unwrap();
    let cropped = image::load_from_memory(&cropped).unwrap().to_rgba8();
    assert_eq!(cropped.dimensions(), (width, height));
    assert!(cropped.pixels().all(|pixel| pixel.0 == [0, 0, 0, 255]));
    let snapshot = engine.snapshot(&args).unwrap();
    let reference = snapshot.lines().find(|line| line.contains("Capture button")).unwrap().split_whitespace().find(|word| word.starts_with('@')).unwrap();
    let (_, button) = engine.screenshot(&json!({"window_id": id, "ref_id": reference}), &cancel).unwrap();
    let button = image::load_from_memory(&button).unwrap();
    let button_hwnd = unsafe { GetDlgItem(Some(hwnd), 110) }.unwrap();
    let [_, _, w, h] = capture_intersection(window_rect(button_hwnd.0 as isize).unwrap(), capture_bounds(hwnd).unwrap()).unwrap();
    assert_eq!((button.width(), button.height()), (w, h));
    let wrong_window = engine.screenshot(&json!({"window_id": format!("w{:X}", cover.hwnd), "ref_id": reference}), &cancel).unwrap_err();
    assert_eq!(wrong_window.code, "INVALID_ARGS");
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.unwrap();
    assert!(engine.screenshot(&args, &cancel).unwrap_err().message.contains("protects"));
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_NONE) }.unwrap();
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWMINNOACTIVE) };
    assert!(engine.screenshot(&args, &cancel).unwrap_err().message.contains("minimized"));
    assert_ne!(foreground(), window.hwnd);
    assert_ne!(foreground(), cover.hwnd);
    assert_eq!(foreground(), front);
}

impl TestWindow {
    fn open() -> Self {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let class = w!("TrexA11yTestWindow");
            let definition = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: class, ..Default::default() };
            RegisterClassW(&definition);
            let dialog = WNDCLASSW { lpfnWndProc: Some(dialog_procedure), hInstance: instance, lpszClassName: w!("TrexA11yTestDialog"), ..Default::default() };
            RegisterClassW(&dialog);
            let window = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class, w!("Trex a11y test"), WS_OVERLAPPEDWINDOW,
                -4000, -4000, 420, 300, None, None, Some(instance), None).unwrap();
            let child = |class: PCWSTR, text: PCWSTR, style: u32, y: i32, height: i32, id: usize| {
                CreateWindowExW(WINDOW_EX_STYLE(0), class, text, WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(style), 10, y, 200, height,
                    Some(window), Some(HMENU(id as _)), Some(instance), None).unwrap()
            };
            child(w!("BUTTON"), w!("Aceptar"), BS_PUSHBUTTON as u32, 10, 28, BUTTON_ID);
            child(w!("BUTTON"), w!("Recordar"), BS_AUTOCHECKBOX as u32, 46, 24, 102);
            child(w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32 | WS_BORDER.0, 80, 24, 103);
            let combo = child(w!("COMBOBOX"), w!(""), CBS_DROPDOWNLIST as u32, 114, 120, 104);
            child(w!("BUTTON"), w!("Agregar"), BS_PUSHBUTTON as u32, 150, 28, ADD_ID);
            child(w!("BUTTON"), w!("Abrir diálogo"), BS_PUSHBUTTON as u32, 186, 28, DIALOG_ID);
            // Una lista larga, para desplazarla por accesibilidad.
            let list = CreateWindowExW(WINDOW_EX_STYLE(0), w!("LISTBOX"), w!(""), WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_BORDER, 220, 46, 180, 90,
                Some(window), Some(HMENU(108 as _)), Some(instance), None).unwrap();
            for index in 1..=30 {
                let item: Vec<u16> = format!("Fila {index:02}\0").encode_utf16().collect();
                SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(item.as_ptr() as isize)));
            }
            for item in [w!("Rojo"), w!("Verde"), w!("Azul")] {
                SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(item.as_ptr() as isize)));
            }
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            sender.send(window.0 as isize).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        });
        Self { hwnd: receiver.recv().unwrap(), thread: Some(thread) }
    }
}
impl TestWindow {
    /// La ventana de la rueda: sin barras de desplazamiento ni patrón Scroll.
    fn wheel() -> Self {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let class = w!("TrexA11yWheelTest");
            let definition = WNDCLASSW { lpfnWndProc: Some(wheel_procedure), hInstance: instance, lpszClassName: class, ..Default::default() };
            RegisterClassW(&definition);
            let window = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class, w!("Trex a11y wheel"), WS_OVERLAPPEDWINDOW,
                -4000, -3000, 320, 260, None, None, Some(instance), None).unwrap();
            // Contenido más abajo de lo que se ve: hay algo que desplazar.
            let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("Abajo"), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32), 10, 600, 120, 28,
                Some(window), Some(HMENU(303 as _)), Some(instance), None);
            for (id, x, text) in [(301, 10, w!("Mover A")), (302, 140, w!("Mover B"))] {
                let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), text, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32), x, 100, 120, 28,
                    Some(window), Some(HMENU(id as _)), Some(instance), None);
            }
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            sender.send(window.0 as isize).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        });
        Self { hwnd: receiver.recv().unwrap(), thread: Some(thread) }
    }
}
impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// La referencia de la primera línea con ese rol y nombre.
fn reference(snapshot: &str, role: &str, name: &str) -> String {
    let line = snapshot
        .lines()
        .find(|line| line.contains(&format!(" {role}")) && line.contains(name) && line.contains('@'))
        .unwrap_or_else(|| panic!("no {role} {name} in:\n{snapshot}"));
    line.split_whitespace().find(|word| word.starts_with('@')).unwrap().to_owned()
}

#[test]
fn fast_mode_reuses_only_clean_or_revalidated_baselines() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::open();
    let mut engine = UiaEngine::configured(false, true).unwrap();
    let id = format!("w{:X}", window.hwnd);
    let snapshot = engine.run("snapshot", &json!({"window_id":id})).unwrap();
    let edit = reference(&snapshot, "edit", "[");
    let checkbox = reference(&snapshot, "checkbox", "Recordar");
    let found = engine.run("find", &json!({"window_id":id,"role":"checkbox"})).unwrap();
    assert!(found.contains("Recordar"));
    assert_eq!(engine.fast.as_ref().unwrap().metrics.hints, 1);
    let status = engine.run("status", &json!({"window_id":id})).unwrap();
    assert!(status.contains("Recent role paths"));
    let signal = engine.observe(window.hwnd).unwrap();
    let revision = signal.revision();
    engine.run("set_value", &json!({"ref_id":edit,"value":"transient"})).unwrap();
    assert!(signal.wait(revision, Duration::from_millis(300)));
    let info = engine.resolve_window(&json!({"window_id":id})).unwrap();
    assert!(!engine.hints(&info).contains("transient"));
    let report = engine.run("toggle", &json!({"ref_id":checkbox})).unwrap();
    assert!(!report.contains("transient") && !report.contains("elements disappeared"), "{report}");
    assert_eq!(engine.fast.as_ref().unwrap().metrics.reused, 1);
    let revision = signal.revision();
    let handle = unsafe { GetDlgItem(Some(HWND(window.hwnd as _)), 103) }.unwrap();
    unsafe { NotifyWinEvent(EVENT_OBJECT_VALUECHANGE, handle, OBJID_CLIENT.0, 0) };
    assert!(signal.wait(revision, Duration::from_millis(300)));
    assert!(engine.take_baseline(window.hwnd).is_some());
    assert_eq!(engine.fast.as_ref().unwrap().metrics.patches, 1);
    engine.run("toggle", &json!({"ref_id":checkbox})).unwrap();
    let revision = signal.revision();
    unsafe { NotifyWinEvent(EVENT_OBJECT_REORDER, handle, OBJID_CLIENT.0, 0) };
    assert!(signal.wait(revision, Duration::from_millis(300)));
    assert!(engine.take_baseline(window.hwnd).is_none());
    engine.set_scope(super::super::WindowScope(Some(HashSet::new())));
    assert!(engine.fast.as_ref().unwrap().signal().is_none());
}

#[test]
fn direct_steps_resolve_live_and_stop_on_ambiguity() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::open();
    let id = format!("w{:X}", window.hwnd);
    let check = json!({"window_id": id, "role":"checkbox","name":"Recordar","state":"on"});
    let mut engine = UiaEngine::new(false).unwrap();
    assert_eq!(engine.run("toggle", &check).unwrap_err().code, "INVALID_ARGS");
    engine.fast = Some(Default::default());
    assert_eq!(engine.run("toggle", &json!({"ref_id":"@bad","role":"checkbox","name":"Recordar","window_id":id})).unwrap_err().code, "INVALID_ARGS");
    assert_eq!(engine.run("click", &json!({"role":"button","name":"Agreg","window_id":id})).unwrap_err().code, "NOT_FOUND");
    let steps = json!([{"tool":"click","role":"button","name":"Agregar"},{"tool":"click","role":"button","name":"Nuevo"}]);
    assert_eq!(engine.run("batch", &json!({"steps":steps})).unwrap_err().code, "INVALID_ARGS");
    assert!(engine.run("toggle", &check).unwrap().contains("verified"));
    let args = json!({"guard_window":id,"steps":steps});
    assert!(engine.run("batch", &args).unwrap().starts_with("Batch completed (2 steps)"));
    let error = engine.run("batch", &args).unwrap_err();
    assert_eq!(error.code, "AMBIGUOUS");
    assert!(error.message.contains("step 2"));
    assert!(!engine.refs.contains_key("@direct"));
    engine.set_scope(super::super::WindowScope(Some(HashSet::new())));
    assert_eq!(engine.run("toggle", &check).unwrap_err().code, "WINDOW_SCOPE");
}

#[test]
#[ignore = "manual comparison of equivalent form workflows"]
fn benchmark_form_workflow() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for fast in [false, true] {
        benchmark_form(fast);
    }
}

fn benchmark_form(fast: bool) {
    let mut samples = Vec::new();
    for round in 0..8 {
        let window = TestWindow::open();
        let mut engine = UiaEngine::configured(false, fast).unwrap();
        let id = format!("w{:X}", window.hwnd);
        let mut calls = 0;
        let mut bytes = 0;
        let mut run = |tool: &str, args: Value| {
            let result = engine.run(tool, &args).unwrap();
            calls += 1;
            bytes += result.len();
            result
        };
        let started = Instant::now();
        if fast {
            let report = run("batch", json!({"guard_window": id, "steps": [
                {"tool":"toggle","role":"checkbox","name":"Recordar","state":"on"},
                {"tool":"click","role":"button","name":"Agregar"},
                {"tool":"click","role":"button","name":"Nuevo"}
            ]}));
            assert!(report.contains("Batch completed (3 steps)"));
        } else {
            let snapshot = run("snapshot", json!({"window_id": id}));
            let check = reference(&snapshot, "checkbox", "Recordar");
            let add = reference(&snapshot, "button", "Agregar");
            let report = run("batch", json!({"guard_window": id, "steps": [
                {"tool":"toggle","ref_id":check,"state":"on"},
                {"tool":"click","ref_id":add}
            ]}));
            let new_button = reference(&report, "button", "Nuevo");
            run("batch", json!({"guard_window":id,"steps":[{"tool":"click","ref_id":new_button}]}));
        }
        let elapsed = started.elapsed();
        assert!(engine.run("wait", &json!({"window_id":id,"name":"Nuevo","role":"button","timeout_ms":0})).is_ok());
        if round > 0 {
            samples.push((elapsed, calls, bytes));
        }
    }
    samples.sort_unstable();
    println!("fast={fast} median (elapsed, calls, result bytes): {:?}", samples[samples.len()/2]);
}

#[test]
#[ignore = "manual latency benchmark on an interactive Windows desktop"]
fn benchmark_uia_latency() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for fast in [false, true] {
        benchmark_actions(fast);
    }
}

fn benchmark_actions(fast: bool) {
    let window = TestWindow::open();
    let mut engine = UiaEngine::configured(false, fast).unwrap();
    println!("fast={fast}");
    let id = format!("w{:X}", window.hwnd);
    let mut samples = std::collections::BTreeMap::<&str, Vec<Duration>>::new();
    for round in 0..6 {
        let mut measure = |label, tool: &str, args: Value| {
            let started = Instant::now();
            let result = engine.run(tool, &args).unwrap();
            if round > 0 {
                samples.entry(label).or_default().push(started.elapsed());
            }
            result
        };
        let snapshot = measure("snapshot", "snapshot", json!({"window_id": id}));
        let edit = reference(&snapshot, "edit", "[");
        let check = reference(&snapshot, "checkbox", "Recordar");
        let button = reference(&snapshot, "button", "Aceptar");
        measure("find", "find", json!({"window_id": id, "role": "checkbox"}));
        measure("click", "click", json!({"ref_id": button}));
        measure("set_value", "set_value", json!({"ref_id": edit, "value": round.to_string()}));
        measure("toggle", "toggle", json!({"ref_id": check}));
        let steps = json!([
            {"tool": "set_value", "ref_id": edit, "value": "lote"},
            {"tool": "toggle", "ref_id": check}
        ]);
        measure("batch", "batch", json!({"steps": steps}));
        measure("guarded batch", "batch", json!({"guard_window": id, "steps": steps}));
        if fast && round == 5 { println!("guarded: {}", engine.timing().unwrap()); }
    }
    for round in 0..6 {
        let snapshot = engine.run("snapshot", &json!({"window_id": id})).unwrap();
        let add = reference(&snapshot, "button", "Agregar");
        let started = Instant::now();
        let report = engine.run("click", &json!({"ref_id": add})).unwrap();
        assert!(report.contains("button \"Nuevo\""), "{report}");
        if round > 0 {
            samples.entry("click (new control)").or_default().push(started.elapsed());
        }
    }
    for (label, mut times) in samples {
        times.sort_unstable();
        println!("{label}: median {:.1} ms ({times:.1?})", times[times.len() / 2].as_secs_f64() * 1000.0);
    }
}

#[test]
fn wait_returns_live_matches_and_respects_the_limit() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::open();
    let mut engine = UiaEngine::new(false).unwrap();
    let id = format!("w{:X}", window.hwnd);
    let args = json!({"window_id": id, "role": "LISTITEM", "name": "fIlA", "limit": 1, "timeout_ms": 0});
    let result = engine.run("wait", &args).unwrap();
    assert!(result.contains("30 matches, first 1"), "{result}");
    let first = reference(&result, "listitem", "Fila 01");
    assert_eq!(engine.run("get", &json!({"ref_id": first, "property": "name"})).unwrap(), "Fila 01");
    let absent = json!({"window_id": id, "name": "missing", "timeout_ms": 0});
    assert_eq!(engine.run("wait", &absent).unwrap_err().code, "TIMEOUT");
    assert_eq!(engine.run("wait", &json!({"window_id": id, "name": "", "timeout_ms": 0})).unwrap_err().code, "INVALID_ARGS");
}

#[test]
fn wait_follows_a_recreated_control_and_stops_on_ambiguity() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::open();
    let mut engine = UiaEngine::new(false).unwrap();
    let args = json!({"window_id": format!("w{:X}", window.hwnd)});
    let snapshot = engine.run("snapshot", &args).unwrap();
    let original = reference(&snapshot, "checkbox", "Recordar");
    let hwnd = window.hwnd;
    let update = std::thread::spawn(move || {
        sleep(Duration::from_millis(300));
        unsafe { PostMessageW(Some(HWND(hwnd as _)), RECREATE_CHECK, WPARAM(1), LPARAM(0)) }.unwrap();
    });
    let result = engine.run("wait", &json!({"ref_id": original, "state": "checked", "timeout_ms": 3000}));
    update.join().unwrap();
    let result = result.unwrap();
    assert!(result.contains("recovered replacement"), "{result}");
    let recovered = result.split_whitespace().find(|word| word.starts_with('@')).unwrap();
    let _ = unsafe { SendMessageW(HWND(hwnd as _), RECREATE_CHECK, Some(WPARAM(2)), None) };
    let error = engine.run("wait", &json!({"ref_id": recovered, "state": "checked", "timeout_ms": 3000})).unwrap_err();
    assert_eq!(error.code, "AMBIGUOUS", "{error:?}");
}

#[test]
fn guarded_batch_verifies_conditions_and_stops_after_a_dialog_opens() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::open();
    let mut engine = UiaEngine::new(false).unwrap();
    let window_id = format!("w{:X}", window.hwnd);
    let snapshot = engine.run("snapshot", &json!({"window_id": window_id})).unwrap();
    let check = reference(&snapshot, "checkbox", "Recordar");
    let dialog = reference(&snapshot, "button", "Abrir diálogo");
    let error = engine.run("batch", &json!({"guard_window": window_id, "steps": [
        {"tool": "toggle", "ref_id": check, "state": "on", "before": {"ref_id": check, "state": "checked"}},
    ]})).unwrap_err();
    assert_eq!(error.code, "TIMEOUT");
    assert!(error.message.contains("Completed, do not repeat: none"));
    let error = engine.run("batch", &json!({"guard_window": window_id, "steps": [
        {"tool": "toggle", "ref_id": check, "state": "on", "after": {"ref_id": check, "state": "checked"}},
        {"tool": "click", "ref_id": dialog},
        {"tool": "toggle", "ref_id": check, "state": "off"},
    ]})).unwrap_err();
    assert_eq!(error.code, "DIALOG_OPEN", "{error:?}");
    assert!(error.message.contains("After check: Condition met"), "{error:?}");
    assert!(error.message.contains("2. click") && !error.message.contains("3. toggle"), "{error:?}");
    let activity = engine.take_batch_activity();
    assert_eq!(activity.len(), 2);
    assert_eq!(activity[0].outcome, "verified");
    assert!(engine.run("get", &json!({"ref_id": check, "property": "states"})).unwrap().split_whitespace().any(|state| state == "checked"));
}

#[test]
fn window_diagnostics_report_real_controls_and_obey_scope() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::open();
    let mut engine = UiaEngine::new(false).unwrap();
    let args = json!({"window_id": format!("w{:X}", window.hwnd)});
    let status = engine.run("status", &args).unwrap();
    let report: Value = serde_json::from_str(status.lines().last().unwrap()).unwrap();
    assert!(report["readable_elements"].as_u64().unwrap() > 0);
    assert!(report["actions"]["toggle"].as_u64().unwrap() > 0);
    engine.set_scope(super::super::WindowScope(Some(HashSet::new())));
    assert_eq!(engine.run("status", &args).unwrap_err().code, "WINDOW_SCOPE");
}

#[test]
fn recover_wait_paginate_and_share_only_the_selected_windows() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::open();
    let other = TestWindow::open();
    let id = format!("w{:X}", window.hwnd);
    let other_id = format!("w{:X}", other.hwnd);
    let mut engine = UiaEngine::new(false).unwrap();
    let args = json!({"window_id": id});
    let snapshot = engine.run("snapshot", &args).unwrap();
    let old = reference(&snapshot, "checkbox", "Recordar");
    let private_snapshot = engine.run("snapshot", &json!({"window_id": other_id})).unwrap();
    let private_ref = reference(&private_snapshot, "checkbox", "Recordar");
    let token = window_identity(window.hwnd).unwrap().0;
    let cfg = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(cfg.path(), serde_json::to_vec(&[token]).unwrap()).unwrap();
    engine.set_scope(super::super::WindowScope::load(Some(cfg.path())).unwrap());
    let listed = engine.run("list_windows", &json!({})).unwrap();
    assert!(listed.contains(&id) && !listed.contains(&other_id), "{listed}");
    assert_eq!(engine.run("get", &json!({"ref_id": private_ref})).unwrap_err().code, "WINDOW_SCOPE");
    assert_eq!(engine.screenshot(&json!({"window_id": other_id}), &AtomicBool::new(false)).unwrap_err().code, "WINDOW_SCOPE");
    for _ in 0..KEEP_SNAPSHOTS {
        engine.run("snapshot", &args).unwrap();
    }
    assert_eq!(engine.run("get", &json!({"ref_id": old})).unwrap_err().code, "STALE_REF");
    let recovered = engine.run("find", &json!({"recover_ref": old})).unwrap();
    assert!(recovered.starts_with("Recovered one matching control"), "{recovered}");
    let fresh = reference(&recovered, "checkbox", "Recordar");
    assert!(engine.run("wait", &json!({"ref_id": fresh, "state": "unchecked", "timeout_ms": 0})).is_ok());
    let list = engine.run("find", &json!({"window_id": id, "role": "list"})).unwrap();
    let list = reference(&list, "list", "");
    let page = engine.run("snapshot", &json!({"root": list, "format": "collection", "offset": 1, "max_elements": 2})).unwrap();
    let page: Value = serde_json::from_str(&page).unwrap();
    assert_eq!(page["rows"][0]["name"], "Fila 02");
    assert_eq!(page["next_offset"], 3);
    let dialog = reference(&engine.run("snapshot", &args).unwrap(), "button", "Abrir diálogo");
    let report = engine.run("click", &json!({"ref_id": dialog})).unwrap();
    assert!(report.contains("dialog of shared window"), "{report}");
}

#[test]
fn reads_and_operates_a_real_window_without_taking_its_focus() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    CLICKS.store(0, Ordering::SeqCst);
    let window = TestWindow::open();
    let mut engine = UiaEngine::new(false).unwrap();
    let id = format!("w{:X}", window.hwnd);
    let front = foreground();

    let listed = engine.run("list_windows", &json!({"app": "trex a11y test"})).unwrap();
    assert!(listed.contains(&id) && listed.contains("\"Trex a11y test\""), "{listed}");
    let snapshot = engine.run("snapshot", &json!({"window_id": id})).unwrap();
    assert!(snapshot.starts_with(&format!("window {id} \"Trex a11y test\"")), "{snapshot}");
    let check = reference(&snapshot, "checkbox", "\"Recordar\"");
    let edit = reference(&snapshot, "edit", "[");
    assert!(snapshot.contains("button \"Aceptar\"") && snapshot.contains("combobox"), "{snapshot}");
    assert!(snapshot.contains("checkbox \"Recordar\" unchecked [") && snapshot.contains("toggle]"), "{snapshot}");

    // Valores: escritos y comprobados releyendo el control.
    assert!(engine.run("set_value", &json!({"ref_id": edit, "value": "hola"})).unwrap().starts_with("Value verified: \"hola\""));
    assert!(engine.run("set_value", &json!({"ref_id": edit, "value": " mundo", "append": true})).unwrap().contains("\"hola mundo\""));
    assert_eq!(engine.run("get", &json!({"ref_id": edit, "property": "value"})).unwrap(), "hola mundo");
    assert!(engine.run("set_value", &json!({"ref_id": edit, "value": ""})).unwrap().starts_with("Value verified: \"\""), "an empty value clears it");

    // Casillas: idempotentes y verificadas.
    assert!(engine.run("toggle", &json!({"ref_id": check, "state": "on"})).unwrap().starts_with("Now checked"));
    assert!(engine.run("toggle", &json!({"ref_id": check, "state": "on"})).unwrap().starts_with("Already checked"));
    assert!(engine.run("toggle", &json!({"ref_id": check, "state": "off"})).unwrap().starts_with("Now unchecked"));
    assert!(engine.run("toggle", &json!({"ref_id": check})).unwrap().starts_with("Now checked"));
    assert_eq!(engine.run("toggle", &json!({"ref_id": check, "state": "maybe"})).unwrap_err().code, "INVALID_ARGS");

    // Un lote: varios pasos en una llamada, un solo informe al final.
    let batch = engine.run("batch", &json!({"steps": [
        {"tool": "set_value", "ref_id": edit, "value": "lote"},
        {"tool": "toggle", "ref_id": check, "state": "off"},
        {"tool": "wait", "ms": 50},
    ]})).unwrap();
    assert!(batch.starts_with("Batch completed (3 steps):\n1. set_value: Value verified: \"lote\".\n2. toggle: Now unchecked (verified).\n3. wait: Waited 50 ms."), "{batch}");
    assert_eq!(batch.matches("No visible change").count() + batch.matches("Changed (snapshot").count(), 1, "one report for the whole batch: {batch}");
    // Si un paso falla, se para y dice qué se completó (para no repetirlo).
    let failed = engine.run("batch", &json!({"steps": [
        {"tool": "set_value", "ref_id": edit, "value": "uno"},
        {"tool": "click", "ref_id": "@s999:e1"},
        {"tool": "set_value", "ref_id": edit, "value": "nunca"},
    ]})).unwrap_err();
    assert_eq!(failed.code, "STALE_REF");
    assert!(failed.message.starts_with("step 2 (click) failed:") && failed.message.contains("Completed, do not repeat: \n1. set_value"), "{}", failed.message);
    assert_eq!(engine.run("get", &json!({"ref_id": edit, "property": "value"})).unwrap(), "uno", "the third step never ran");
    engine.run("set_value", &json!({"ref_id": edit, "value": ""})).unwrap();

    // Leer solo el texto, sin referencias, por páginas.
    let text = engine.run("snapshot", &json!({"window_id": id, "format": "text", "max_elements": 3})).unwrap();
    assert!(text.starts_with(&format!("window {id} \"Trex a11y test\" (")) && text.contains(" · text · lines 1-3 of ") && text.contains("more with offset=3"), "{text}");
    assert!(!text.contains('@'), "no refs in text mode: {text}");
    assert!(text.contains("Aceptar"), "{text}");
    let next = engine.run("snapshot", &json!({"window_id": id, "format": "text", "offset": 3, "max_elements": 3})).unwrap();
    assert!(next.contains(" · text · lines 4-6 of "), "{next}");
    // Referencias nuevas para lo que sigue: los informes de arriba ya crearon varias lecturas.
    let snapshot = engine.run("snapshot", &json!({"window_id": id})).unwrap();
    let (button, combo) = (reference(&snapshot, "button", "\"Aceptar\""), reference(&snapshot, "combobox", "["));

    // Botón: la aplicación recibe el clic sin ratón.
    assert!(engine.run("click", &json!({"ref_id": button})).unwrap().starts_with("Clicked (button message)"), "classic buttons get a posted click");
    let deadline = Instant::now() + Duration::from_secs(2);
    while CLICKS.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        sleep(Duration::from_millis(20));
    }
    assert_eq!(CLICKS.load(Ordering::SeqCst), 1);

    // Cada acción dice qué cambió, con referencias listas para usar.
    let added = engine.run("click", &json!({"ref_id": reference(&snapshot, "button", "\"Agregar\"")})).unwrap();
    assert!(added.contains("New in the window") && added.contains("button \"Nuevo\""), "{added}");
    // Lo que ya estaba y cambió (el valor del campo) y el título nuevo, sin otro snapshot.
    assert!(added.contains("Window title is now \"Trex a11y test (1)\"."), "{added}");
    assert!(added.contains("Changed (snapshot") && added.contains("value=\"agregado\""), "{added}");
    assert!(!added.contains("disappeared"), "a new title does not make the old elements look gone: {added}");
    let fresh = reference(&added, "button", "\"Nuevo\"");
    assert_eq!(engine.run("get", &json!({"ref_id": fresh, "property": "name"})).unwrap(), "Nuevo");
    let opened = engine.run("click", &json!({"ref_id": reference(&snapshot, "button", "\"Abrir diálogo\"")})).unwrap();
    assert!(opened.contains("New window") && opened.contains("\"Trex a11y dialog\"") && opened.contains("button \"Cerrar\""), "{opened}");
    let quiet = engine.run("click", &json!({"ref_id": button})).unwrap();
    assert!(quiet.contains("No visible change in the window."), "{quiet}");
    assert_eq!(CLICKS.load(Ordering::SeqCst), 2);
    // Sin el permiso de Ajustes, nada de teclado.
    assert_eq!(engine.run("press", &json!({"window_id": id, "keys": "ctrl+s"})).unwrap_err().code, "NOT_ALLOWED");

    // Lista larga: se desplaza con su patrón y se comprueba la posición.
    let row = reference(&snapshot, "listitem", "\"Fila 01\"");
    let scrolled = engine.run("scroll", &json!({"ref_id": row, "direction": "down", "amount": 3})).unwrap();
    assert!(scrolled.starts_with("Scrolled; position now ") && !scrolled.starts_with("Scrolled; position now 0%"), "{scrolled}");
    let bottom = engine.run("scroll", &json!({"ref_id": row, "to": "bottom"})).unwrap();
    assert!(bottom.starts_with("Scrolled; position now 100%"), "{bottom}");
    let end = engine.run("scroll", &json!({"ref_id": row, "direction": "down"})).unwrap();
    assert!(end.starts_with("Nothing moved: it is already at the end."), "{end}");
    assert!(engine.run("scroll", &json!({"ref_id": row, "to": "top"})).unwrap().starts_with("Scrolled; position now 0%"));
    let last = reference(&snapshot, "listitem", "\"Fila 30\"");
    let shown = engine.run("scroll_to", &json!({"ref_id": last})).unwrap();
    assert!(shown.starts_with("Scrolled into view (verified)."), "{shown}");
    assert_eq!(engine.run("scroll", &json!({"ref_id": row})).unwrap_err().code, "INVALID_ARGS");

    // Desplegable: elegir una opción por su nombre.
    let selected = engine.run("select", &json!({"ref_id": combo, "value": "verde"})).unwrap();
    assert!(selected.starts_with("Selected \"Verde\""), "{selected}");
    let found = engine.run("find", &json!({"window_id": id, "role": "button", "name": "acep"})).unwrap();
    assert!(found.contains("1 matches") && found.contains("button \"Aceptar\""), "{found}");

    // Ninguna ventana de la prueba pasó al frente. (Otra sí puede: la persona
    // puede estar usando el equipo mientras corren las pruebas.)
    let now = foreground();
    assert!(now == front || !same_process(now, window.hwnd), "an action brought a test window to the front");

    // Las referencias caducan tras varios snapshots, con un error claro.
    for _ in 0..KEEP_SNAPSHOTS {
        engine.run("snapshot", &json!({"window_id": id})).unwrap();
    }
    assert_eq!(engine.run("click", &json!({"ref_id": button})).unwrap_err().code, "STALE_REF");
    assert_eq!(engine.run("snapshot", &json!({"app": "no-such-window-xyz"})).unwrap_err().code, "NOT_FOUND");
    assert_eq!(engine.run("snapshot", &json!({})).unwrap_err().code, "INVALID_ARGS");

    assert_eq!(engine.run("window", &json!({"window_id": id, "action": "explode"})).unwrap_err().code, "INVALID_ARGS");
    let closed = engine.run("window", &json!({"window_id": id, "action": "close"})).unwrap();
    assert!(closed.starts_with(&format!("Closed {id}")), "{closed}");
    drop(window);
}

#[test]
fn apps_without_scroll_support_get_the_mouse_wheel_as_a_message() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = TestWindow::wheel();
    let mut engine = UiaEngine::new(false).unwrap();
    let id = format!("w{:X}", window.hwnd);
    // La ventana entera: no tiene patrón de desplazamiento, así que va la rueda.
    let moved = engine.run("scroll", &json!({"window_id": id, "direction": "down", "amount": 2})).unwrap();
    assert!(moved.starts_with("Scrolled with the mouse wheel sent to the window (the pointer did not move); the content moved 20 px."), "{moved}");
    assert_eq!(WHEEL.load(Ordering::SeqCst), -240, "two notches down");
    // Desde un elemento: el botón no la entiende y Windows se la pasa a su ventana.
    let snapshot = engine.run("snapshot", &json!({"window_id": id})).unwrap();
    let button = reference(&snapshot, "button", "\"Mover A\"");
    let back = engine.run("scroll", &json!({"ref_id": button, "direction": "up", "page": true})).unwrap();
    assert!(back.contains("the content moved 50 px"), "{back}");
    assert_eq!(WHEEL.load(Ordering::SeqCst), 360, "a page is five notches up");
    drop(window);
}

#[test]
fn trex_own_highlight_is_never_listed_as_a_window() {
    let _turn = REAL_WINDOWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let highlighter = super::super::highlight::Highlighter::start().expect("highlight window");
    highlighter.show(RECT { left: -3000, top: -3000, right: -2900, bottom: -2950 }, "prueba");
    sleep(Duration::from_millis(200));
    assert!(top_windows().iter().all(|facts| class_name(facts.0) != HIGHLIGHT_CLASS));
}

#[test]
fn changes_report_values_states_and_what_came_into_view() {
    let signature = |value: Option<&str>, states: &[&'static str]| Signature { value: value.map(str::to_owned), states: states.to_vec() };
    let same = signature(None, &["focused"]);
    assert_eq!(change(&same, &same), Change::Same);
    assert_eq!(change(&signature(None, &[]), &signature(Some("hola"), &[])), Change::Changed, "a new value");
    assert_eq!(change(&signature(None, &[]), &signature(None, &["focused"])), Change::Changed, "it got the focus");
    assert_eq!(change(&signature(None, &["unchecked"]), &signature(None, &["checked"])), Change::Changed);
    assert_eq!(change(&signature(None, &["disabled"]), &signature(None, &[])), Change::Changed, "it was enabled");
    assert_eq!(change(&signature(None, &["focused"]), &signature(None, &[])), Change::Same, "losing the focus is told by the one that got it");
    assert_eq!(change(&signature(None, &["selected"]), &signature(None, &[])), Change::Same);
    assert_eq!(change(&signature(None, &["offscreen"]), &signature(None, &[])), Change::Shown, "scrolled into view");
    assert_eq!(change(&signature(None, &[]), &signature(None, &["offscreen"])), Change::Same, "scrolled away");
}

#[test]
fn scrolling_helpers() {
    let positions = |items: &[(&str, i32, i32)]| items.iter().map(|(name, x, y)| (name.to_string(), (*x, *y))).collect::<HashMap<_, _>>();
    let before = positions(&[("Inicio", 0, 10), ("Series", 0, 40), ("Buscar", 0, 70), ("Cerrar", 300, 0)]);
    assert_eq!(moved(&before, &positions(&[("Inicio", 0, -90), ("Series", 0, -60), ("Buscar", 0, -30), ("Cerrar", 300, 0)])), (0, -100));
    assert_eq!(moved(&before, &before), (0, 0));
    assert_eq!(moved(&before, &positions(&[("Inicio", 0, 12), ("Series", 0, 40), ("Buscar", 0, 70), ("Cerrar", 300, 0)])), (0, 0), "one jitter is not a scroll");
    let window = RECT { left: 0, top: 0, right: 1000, bottom: 800 };
    assert_eq!(wheel_point(Some(RECT { left: 100, top: 700, right: 300, bottom: 900 }), window), (200, 750), "the visible part");
    assert_eq!(wheel_point(Some(RECT { left: 0, top: -200, right: 100, bottom: -100 }), window), (500, 400), "not visible: the window center");
    assert_eq!(wheel_point(None, window), (500, 400));
    assert!(inside(RECT { left: 10, top: 10, right: 50, bottom: 30 }, window));
    assert!(!inside(RECT { left: 10, top: -60, right: 50, bottom: -10 }, window), "a header slid above the window");
    assert!(!inside(RECT::default(), window));
    // La rueda solo va si hay contenido fuera de la vista (no a un reproductor de video).
    let player = [RECT { left: 0, top: 0, right: 1000, bottom: 800 }, RECT { left: 400, top: 700, right: 600, bottom: 760 }];
    assert!(!beyond(&player, window), "a video player: nothing to scroll, the wheel would change the volume");
    assert!(beyond(&[player[0], RECT { left: 10, top: 900, right: 200, bottom: 950 }], window), "a list continues below");
    assert!(beyond(&[RECT { left: 10, top: -60, right: 50, bottom: -10 }], window), "a header slid above");
    assert!(!beyond(&[RECT::default()], window), "hidden elements without a place do not count");
    assert_eq!(stem("notepad"), "notepad");
    assert_eq!(stem(r"C:\Users\Ana\poema.txt"), "poema");
    assert_eq!(stem("calc.exe"), "calc");
    assert!(takes_text("edit") && takes_text("document") && takes_text("combobox"));
    assert!(!takes_text("custom") && !takes_text("hyperlink") && !takes_text("image"), "Qt's writable values on everything are not text fields");
}

#[test]
fn the_user_keeps_priority_in_the_window_they_are_using() {
    assert!(user_active(10, 10, 300), "typing in the target window right now");
    assert!(!user_active(10, 10, USER_ACTIVE_MS + 1), "idle for a while");
    assert!(!user_active(11, 10, 0), "working in another window does not block a background one");
    assert!(!user_active(0, 0, 0));
}

#[test]
fn shortcuts_sent_by_trex_are_not_taken_for_the_user() {
    // La persona tocó algo hace 5 s; Trex envió un atajo hace 0,2 s.
    let now = 100_000;
    assert_eq!(user_idle(now, Some(now - 200), Some((now - 210, now - 195))), 210, "Trex's own keys do not count");
    assert_eq!(user_idle(now, Some(now - 50), Some((now - 5_000, now - 4_990))), 50, "later input is the user's");
    assert_eq!(user_idle(now, Some(now - 900), None), 900);
    assert_eq!(user_idle(now, None, None), u32::MAX);
    // Con el contador de Windows dando la vuelta.
    assert_eq!(user_idle(30, Some(u32::MAX - 9), Some((u32::MAX - 20, u32::MAX - 5))), 51);
}

#[test]
fn automation_errors_become_stable_codes() {
    let error = |code: u32| failure(windows::core::Error::from(windows::core::HRESULT(code as i32))).code;
    assert_eq!(error(UIA_E_ELEMENTNOTAVAILABLE), "STALE_REF");
    assert_eq!(error(UIA_E_ELEMENTNOTENABLED), "DISABLED");
    assert_eq!(error(UIA_E_TIMEOUT), "UNCERTAIN");
    assert_eq!(error(E_ACCESSDENIED.0 as u32), "ACCESS_DENIED");
    assert_eq!(error(0x8000_4005), "ACTION_FAILED");
}
