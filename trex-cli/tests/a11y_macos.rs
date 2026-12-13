//! El motor de accesibilidad de macOS contra una ventana de AppKit de verdad.
//!
//! La ventana es de este mismo proceso: así no hace falta el permiso de Accesibilidad
//! (macOS no lo pide para leerse a uno mismo) y la prueba corre también en CI. Va sin
//! arnés porque AppKit, y el motor sobre la propia ventana, solo funcionan en el hilo
//! principal. La ventana se abre detrás de las demás y no toma el foco.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ProtocolObject};
    use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::*;
    use objc2_foundation::*;
    use serde_json::{json, Value};
    use std::sync::atomic::AtomicBool;
    use trex_agent::a11y::{macos_engine, Engine};

    struct State {
        status: Retained<NSTextField>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = State]
        struct Target;

        unsafe impl NSObjectProtocol for Target {}

        impl Target {
            #[unsafe(method(save:))]
            fn save(&self, _sender: Option<&AnyObject>) {
                self.ivars().status.setStringValue(&NSString::from_str("Guardado correctamente"));
            }

            #[unsafe(method(find:))]
            fn find(&self, sender: Option<&NSSearchField>) {
                let wanted = sender.map(|field| field.stringValue().to_string()).unwrap_or_default();
                self.ivars().status.setStringValue(&NSString::from_str(&format!("Buscado: {wanted}")));
            }

            #[unsafe(method(saveAs:))]
            fn save_as(&self, _sender: Option<&AnyObject>) {
                self.ivars().status.setStringValue(&NSString::from_str("Copia guardada"));
            }
        }

        unsafe impl NSTableViewDataSource for Target {
            #[unsafe(method(numberOfRowsInTableView:))]
            fn rows(&self, _table: &NSTableView) -> NSInteger {
                500
            }

            #[unsafe(method_id(tableView:objectValueForTableColumn:row:))]
            fn value(&self, _table: &NSTableView, column: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<AnyObject>> {
                let name = column.map(|column| column.identifier().to_string()).unwrap_or_default();
                Some(Retained::into_super(Retained::into_super(NSString::from_str(&format!("{name} {row}")))))
            }
        }
    );

    impl Target {
        fn new(mtm: MainThreadMarker, status: Retained<NSTextField>) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(State { status });
            unsafe { msg_send![super(this), init] }
        }
    }

    fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
    }

    fn pump(ms: u64) {
        NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(ms as f64 / 1_000.0));
    }

    fn menu(mtm: MainThreadMarker, app: &NSApplication, target: &Target) {
        let text = NSString::from_str;
        let bar = NSMenu::new(mtm);
        for title in ["", "Archivo"] {
            let item = NSMenuItem::new(mtm);
            let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &text(title));
            if title == "Archivo" {
                for (name, action, key) in [("Guardar", sel!(save:), "s"), ("Guardar como…", sel!(saveAs:), "S")] {
                    let entry = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &text(name), Some(action), &text(key)) };
                    unsafe { entry.setTarget(Some(target)) };
                    menu.addItem(&entry);
                }
            }
            item.setTitle(&text(title));
            item.setSubmenu(Some(&menu));
            bar.addItem(&item);
        }
        app.setMainMenu(Some(&bar));
    }

    fn window(mtm: MainThreadMarker) -> (Retained<NSWindow>, Retained<Target>) {
        let text = NSString::from_str;
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable;
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect(200.0, 200.0, 760.0, 420.0), style, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&text("Prueba de trex"));
        let content = window.contentView().unwrap();
        let status = NSTextField::labelWithString(&text("Sin cambios"), mtm);
        status.setFrame(rect(20.0, 10.0, 300.0, 20.0));
        content.addSubview(&status);
        let target = Target::new(mtm, status);

        let name = NSTextField::initWithFrame(NSTextField::alloc(mtm), rect(120.0, 380.0, 200.0, 24.0));
        name.setAccessibilityLabel(Some(&text("Nombre")));
        content.addSubview(&name);
        let search = NSSearchField::initWithFrame(NSSearchField::alloc(mtm), rect(20.0, 380.0, 90.0, 24.0));
        search.setAccessibilityLabel(Some(&text("Buscar")));
        unsafe {
            search.setTarget(Some(&target));
            search.setAction(Some(sel!(find:)));
        }
        content.addSubview(&search);
        let secret = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), rect(120.0, 350.0, 200.0, 24.0));
        secret.setAccessibilityLabel(Some(&text("Clave del wifi")));
        secret.setStringValue(&text("no-se-lee"));
        content.addSubview(&secret);

        let save = unsafe { NSButton::buttonWithTitle_target_action(&text("Guardar"), Some(&target), Some(sel!(save:)), mtm) };
        save.setFrame(rect(340.0, 378.0, 110.0, 28.0));
        content.addSubview(&save);
        let off = unsafe { NSButton::buttonWithTitle_target_action(&text("Enviar"), Some(&target), Some(sel!(save:)), mtm) };
        off.setFrame(rect(340.0, 348.0, 110.0, 28.0));
        off.setEnabled(false);
        content.addSubview(&off);
        let check = unsafe { NSButton::checkboxWithTitle_target_action(&text("Recordarme"), None, None, mtm) };
        check.setFrame(rect(20.0, 320.0, 150.0, 22.0));
        content.addSubview(&check);
        for (index, title) in ["Claro", "Oscuro"].iter().enumerate() {
            // La misma acción y el mismo contenedor: AppKit los trata como un grupo.
            let radio = unsafe { NSButton::radioButtonWithTitle_target_action(&text(title), Some(&target), Some(sel!(saveAs:)), mtm) };
            radio.setFrame(rect(180.0 + 100.0 * index as f64, 320.0, 90.0, 22.0));
            content.addSubview(&radio);
        }
        let city = NSComboBox::initWithFrame(NSComboBox::alloc(mtm), rect(240.0, 258.0, 150.0, 26.0));
        for option in ["Lima", "Bogotá", "Quito"] {
            unsafe { city.addItemWithObjectValue(&NSString::from_str(option)) };
        }
        city.setAccessibilityLabel(Some(&text("Ciudad")));
        content.addSubview(&city);
        let tabs = NSTabView::initWithFrame(NSTabView::alloc(mtm), rect(480.0, 40.0, 260.0, 360.0));
        for (name, inside) in [("General", "Panel general"), ("Avanzado", "Panel avanzado")] {
            let item = unsafe { NSTabViewItem::initWithIdentifier(NSTabViewItem::alloc(), Some(&text(name))) };
            item.setLabel(&text(name));
            let label = NSTextField::labelWithString(&text(inside), mtm);
            label.setFrame(rect(10.0, 10.0, 200.0, 20.0));
            item.view(mtm).unwrap().addSubview(&label);
            tabs.addTabViewItem(&item);
        }
        content.addSubview(&tabs);
        let notes = NSTextView::initWithFrame(NSTextView::alloc(mtm), rect(20.0, 270.0, 200.0, 18.0));
        notes.setAccessibilityLabel(Some(&text("Notas")));
        notes.setString(&text("Primera línea"));
        content.addSubview(&notes);

        let slider = unsafe { NSSlider::sliderWithValue_minValue_maxValue_target_action(10.0, 0.0, 100.0, None, None, mtm) };
        slider.setFrame(rect(20.0, 290.0, 200.0, 24.0));
        slider.setAccessibilityLabel(Some(&text("Volumen")));
        content.addSubview(&slider);
        let popup = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(240.0, 288.0, 150.0, 26.0), false);
        for option in ["Español", "English", "Português"] {
            popup.addItemWithTitle(&text(option));
        }
        popup.setAccessibilityLabel(Some(&text("Idioma")));
        content.addSubview(&popup);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(20.0, 40.0, 440.0, 215.0));
        scroll.setHasVerticalScroller(true);
        scroll.setScrollerStyle(NSScrollerStyle::Legacy);
        let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), rect(0.0, 0.0, 420.0, 230.0));
        for name in ["Archivo", "Fecha"] {
            let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &text(name));
            column.setTitle(&text(name));
            column.setWidth(190.0);
            table.addTableColumn(&column);
        }
        unsafe { table.setDataSource(Some(ProtocolObject::from_ref(&*target))) };
        scroll.setDocumentView(Some(&table));
        content.addSubview(&scroll);
        table.reloadData();
        (window, target)
    }

    struct Probe<E: Engine> {
        engine: E,
        window: String,
    }

    impl<E: Engine> Probe<E> {
        fn raw(&mut self, tool: &str, args: Value) -> Result<String, String> {
            pump(60);
            let result = self.engine.call(tool, &args, &AtomicBool::new(false)).map_err(|error| format!("{}: {}", error.code, error.message));
            if std::env::var_os("A11Y_VERBOSE").is_some() {
                println!("\n--- {tool} {args}\n{}", match &result { Ok(text) => text.clone(), Err(text) => format!("ERROR {text}") });
            }
            result
        }

        fn ok(&mut self, tool: &str, args: Value) -> String {
            self.raw(tool, args.clone()).unwrap_or_else(|error| panic!("{tool} {args}: {error}"))
        }

        fn fails(&mut self, tool: &str, args: Value, code: &str) {
            let error = self.raw(tool, args.clone()).expect_err(&format!("{tool} {args} should fail"));
            assert!(error.starts_with(code), "{tool} {args}: {error}");
        }

        fn shows(&mut self, id: &str, expected: &str) {
            let text = self.ok("snapshot", json!({"window_id": id, "format": "text"}));
            assert!(text.contains(expected), "{expected}: {text}");
        }

        /// Referencia fresca del único elemento con ese rol y nombre.
        fn find(&mut self, role: &str, name: &str) -> String {
            let window = self.window.clone();
            let text = self.ok("find", json!({"window_id": window, "role": role, "name": name}));
            let line = text.lines().nth(1).unwrap_or_default().to_owned();
            line.split_whitespace().find(|piece| piece.starts_with("@s")).unwrap_or_else(|| panic!("{role} {name}: {text}")).to_owned()
        }
    }

    pub fn run() {
        let mtm = MainThreadMarker::new().expect("main thread");
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let (window, target) = window(mtm);
        menu(mtm, &app, &target);
        app.finishLaunching();
        window.orderBack(None);
        pump(400);

        let mut probe = Probe { engine: macos_engine(true).unwrap(), window: String::new() };
        let list = probe.ok("list_windows", json!({"app": "prueba de trex"}));
        let line = list.lines().nth(1).unwrap_or_else(|| panic!("the test window is listed: {list}"));
        assert!(line.contains("\"Prueba de trex\"") && !line.contains("minimized"), "{line}");
        probe.window = line.split_whitespace().next().unwrap().to_owned();
        let id = probe.window.clone();

        reads(&mut probe, &id);
        acts(&mut probe, &id);
        tables(&mut probe, &id);
        menus(&mut probe, &id);
        dialogs(&mut probe, &id, &window, mtm);
        windows(&mut probe, &id, &window);
        println!("macOS accessibility engine: ok");
    }

    fn reads<E: Engine>(probe: &mut Probe<E>, id: &str) {
        let tree = probe.ok("snapshot", json!({"window_id": id}));
        assert!(tree.starts_with(&format!("window {id} \"Prueba de trex\" (")), "{tree}");
        for expected in ["edit \"Nombre\"", "button \"Guardar\" [click]", "button \"Enviar\" disabled", "checkbox \"Recordarme\" unchecked [toggle]",
            "radiobutton \"Claro\"", "slider \"Volumen\" value=\"10\"", "combobox \"Idioma\" value=\"Español\"", "menuitem \"Archivo\" [expand]"] {
            assert!(tree.contains(expected), "{expected}\n{tree}");
        }
        assert!(tree.contains("edit \"Clave del wifi\" password") && !tree.contains("no-se-lee"), "passwords are never read: {tree}");
        assert!(!tree.contains("AXCloseButton") && !tree.contains("scrollbar"), "{tree}");
        let text = probe.ok("snapshot", json!({"window_id": id, "format": "text"}));
        assert!(text.contains("Sin cambios") && text.contains("Archivo 3"), "{text}");
        let secret = probe.find("edit", "clave del wifi");
        probe.fails("get", json!({"ref_id": secret, "property": "value"}), "PASSWORD");
        probe.fails("set_value", json!({"ref_id": secret, "value": "x"}), "PASSWORD");
        let status = probe.ok("status", json!({"window_id": id}));
        assert!(status.contains("Prueba de trex"), "{status}");
        probe.fails("find", json!({"app": "no existe esta app", "name": "x"}), "NOT_FOUND");
    }

    fn acts<E: Engine>(probe: &mut Probe<E>, id: &str) {
        let name = probe.find("edit", "nombre");
        assert!(probe.ok("set_value", json!({"ref_id": name, "value": "Ana"})).starts_with("Value verified: \"Ana\""));
        assert!(probe.ok("set_value", json!({"ref_id": name, "value": " María", "append": true})).starts_with("Value verified: \"Ana María\""));
        assert_eq!(probe.ok("get", json!({"ref_id": name, "property": "value"})), "Ana María");
        assert!(probe.ok("set_value", json!({"ref_id": name, "value": ""})).starts_with("Value verified"));

        // La app se entera del texto, como si se hubiera tecleado: el buscador busca.
        let search = probe.find("edit", "buscar");
        let found = probe.ok("set_value", json!({"ref_id": search, "value": "gato"}));
        assert!(found.starts_with("Value verified: \"gato\"."), "{found}");
        probe.ok("wait", json!({"window_id": id, "name": "Buscado: gato", "timeout_ms": 3000}));

        let check = probe.find("checkbox", "recordarme");
        assert!(probe.ok("toggle", json!({"ref_id": check, "state": "on"})).starts_with("Now checked (verified)"));
        assert!(probe.ok("toggle", json!({"ref_id": check, "state": "on"})).starts_with("Already checked"));
        assert!(probe.ok("toggle", json!({"ref_id": check})).starts_with("Now unchecked"));

        let dark = probe.find("radiobutton", "oscuro");
        assert!(probe.ok("select", json!({"ref_id": dark})).starts_with("Selected (verified)"));

        let slider = probe.find("slider", "volumen");
        assert!(probe.ok("set_value", json!({"ref_id": slider, "value": "40"})).starts_with("Value set and verified: 40"));
        probe.fails("set_value", json!({"ref_id": slider, "value": "400"}), "INVALID_ARGS");

        let notes = probe.find("edit", "notas");
        let added = probe.ok("set_value", json!({"ref_id": notes, "value": "\nSegunda línea", "append": true}));
        assert!(added.starts_with("Value verified:") && added.contains("Segunda"), "{added}");
        assert_eq!(probe.ok("get", json!({"ref_id": notes, "property": "value"})).lines().count(), 2);

        let city = probe.find("combobox", "ciudad");
        assert!(probe.ok("select", json!({"ref_id": city, "value": "Quito"})).starts_with("Selected (verified): \"Quito\""));
        let tab = probe.find("tabitem", "avanzado");
        let panel = probe.ok("select", json!({"ref_id": tab}));
        assert!(panel.starts_with("Selected (verified)") && panel.contains("Panel avanzado"), "{panel}");

        let save = probe.find("button", "guardar");
        let clicked = probe.ok("click", json!({"ref_id": save}));
        assert!(clicked.starts_with("Clicked (AXPress).") && clicked.contains("Guardado correctamente"), "{clicked}");
        let off = probe.find("button", "enviar");
        probe.fails("click", json!({"ref_id": off}), "DISABLED");

        // Las referencias caducan a los ocho snapshots: la primera ya no vale.
        probe.fails("get", json!({"ref_id": name}), "STALE_REF");
        let recovered = probe.ok("find", json!({"recover_ref": name}));
        assert!(recovered.contains("edit \"Nombre\""), "{recovered}");
        let name = probe.find("edit", "nombre");
        let check = probe.find("checkbox", "recordarme");
        let batch = probe.ok("batch", json!({"guard_window": id, "steps": [
            {"tool": "set_value", "ref_id": name, "value": "Lote", "after": {"ref_id": name, "value": "Lote"}},
            {"tool": "toggle", "ref_id": check, "state": "on", "before": {"ref_id": check, "state": "unchecked"}},
        ]}));
        assert!(batch.starts_with("Batch completed (2 steps)"), "{batch}");
        assert!(probe.ok("wait", json!({"ref_id": check, "state": "checked"})).contains("Condition met"));
        probe.fails("wait", json!({"window_id": id, "name": "no aparece nunca", "timeout_ms": 400}), "TIMEOUT");
    }

    fn tables<E: Engine>(probe: &mut Probe<E>, id: &str) {
        let table = probe.find("table", "");
        let page = probe.ok("snapshot", json!({"root": table, "format": "collection", "offset": 300, "max_elements": 5}));
        assert!(page.contains("Archivo 300") && page.contains("Fecha 304") && !page.contains("Archivo 305"), "{page}");
        let row = probe.find("row", "archivo 2 ");
        assert!(probe.ok("select", json!({"ref_id": row})).starts_with("Selected (verified)"));
        let end = probe.ok("scroll", json!({"ref_id": table, "to": "bottom"}));
        assert!(end.starts_with("Scrolled; position now 100%") && end.contains("Archivo 499"), "{end}");
        assert!(probe.ok("scroll", json!({"window_id": id, "direction": "down"})).starts_with("Nothing moved: it is already at the end."));
        assert!(probe.ok("scroll", json!({"window_id": id, "to": "top"})).starts_with("Scrolled; position now 0%"));
        let middle = probe.ok("snapshot", json!({"root": table, "format": "collection", "offset": 250, "max_elements": 1}));
        let cell = serde_json::from_str::<Value>(&middle).unwrap()["rows"][0]["cells"][0]["ref_id"].as_str().unwrap().to_owned();
        let shown = probe.ok("scroll_to", json!({"ref_id": cell}));
        assert!(shown.starts_with("Scrolled into view"), "{shown}");
    }

    fn menus<E: Engine>(probe: &mut Probe<E>, id: &str) {
        let file = probe.find("menuitem", "archivo");
        let items = probe.ok("expand", json!({"ref_id": file}));
        assert!(items.contains("menuitem \"Guardar como…\" [click]"), "{items}");
        let copy = probe.find("menuitem", "guardar como");
        // La app hace lo del menú en su bucle de eventos, que aquí está parado durante la
        // llamada: el resultado se mira después, no en el informe de cambios.
        assert!(probe.ok("click", json!({"ref_id": copy})).starts_with("Clicked (AXPress)."));
        probe.shows(id, "Copia guardada");
        let pressed = probe.ok("press", json!({"window_id": id, "keys": "cmd+s"}));
        assert!(pressed.contains("through its menu item \"Guardar\""), "{pressed}");
        probe.shows(id, "Guardado correctamente");
        assert!(probe.ok("press", json!({"window_id": id, "keys": "cmd+shift+s"})).contains("through its menu item \"Guardar como…\""));
        probe.shows(id, "Copia guardada");
        probe.fails("press", json!({"window_id": id, "keys": "cmd+space"}), "INVALID_ARGS");
    }

    fn dialogs<E: Engine>(probe: &mut Probe<E>, id: &str, window: &NSWindow, mtm: MainThreadMarker) {
        let sheet = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect(0.0, 0.0, 260.0, 90.0), NSWindowStyleMask::Titled, NSBackingStoreType::Buffered, false) };
        unsafe { sheet.setReleasedWhenClosed(false) };
        let keep = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Conservar"), None, None, mtm) };
        keep.setFrame(rect(20.0, 20.0, 120.0, 28.0));
        sheet.contentView().unwrap().addSubview(&keep);
        let name = probe.find("edit", "nombre");
        window.beginSheet_completionHandler(&sheet, None);
        pump(600);
        // Un lote que vigila la ventana no toca lo que un diálogo tiene tapado, pero sí el diálogo.
        let stopped = probe.raw("batch", json!({"guard_window": id, "steps": [{"tool": "set_value", "ref_id": name, "value": "x"}]}));
        assert!(stopped.as_ref().is_err_and(|error| error.starts_with("DIALOG_OPEN") && error.contains("Completed, do not repeat: none")), "{stopped:?}");
        let tree = probe.ok("snapshot", json!({"window_id": id}));
        let (_, dialog) = tree.split_once("window \"dialog\"\n").unwrap_or_else(|| panic!("{tree}"));
        assert!(dialog.trim_start().starts_with("- @") && dialog.lines().next().unwrap().ends_with("button \"Conservar\" [click]"), "{tree}");
        let keep = probe.find("button", "conservar");
        let inside = probe.ok("batch", json!({"guard_window": id, "steps": [{"tool": "click", "ref_id": keep}, {"tool": "click", "ref_id": keep}]}));
        assert!(inside.starts_with("Batch completed (2 steps)"), "{inside}");
        window.endSheet(&sheet);
        pump(600);
    }

    fn windows<E: Engine>(probe: &mut Probe<E>, id: &str, window: &NSWindow) {
        let grown = probe.ok("window", json!({"window_id": id, "action": "maximize"}));
        assert!(grown.contains("is now maximized (verified)"), "{grown}");
        assert!(probe.ok("window", json!({"window_id": id, "action": "maximize"})).contains("already maximized"));
        assert!(probe.ok("window", json!({"window_id": id, "action": "restore"})).contains("is now restored (verified)"));
        let frame = window.frame();
        assert!((frame.size.width - 760.0).abs() < 3.0, "{frame:?}");
        probe.ok("window", json!({"window_id": id, "action": "close"}));
        pump(200);
        assert!(!window.isVisible(), "the close button closed it");
    }
}
