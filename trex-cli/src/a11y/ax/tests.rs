//! La parte que no necesita escritorio. El motor entero se prueba contra una ventana de
//! verdad en `tests/a11y_macos.rs`.
use super::*;

fn raw(role: &str) -> Raw {
    Raw { role: role.into(), enabled: Some(true), ..Raw::default() }
}

fn named(role: &str, title: &str) -> Raw {
    Raw { title: Some(title.into()), ..raw(role) }
}

fn text(content: &str) -> Raw {
    Raw { value: Some(Val::Text(content.into())), ..raw("AXStaticText") }
}

fn press(raw: Raw) -> Raw {
    Raw { actions: vec!["AXPress".into()], ..raw }
}

/// Árbol a partir de (posición del padre, elemento), en orden.
fn tree(items: Vec<(Option<usize>, Raw)>) -> Vec<Raw> {
    let mut raws: Vec<Raw> = Vec::new();
    for (index, (parent, mut raw)) in items.into_iter().enumerate() {
        raw.parent = parent;
        raws.push(raw);
        if let Some(parent) = parent {
            raws[parent].kids.push(index);
        }
    }
    raws
}

fn shown(raws: &[Raw], interactive_only: bool) -> Vec<String> {
    build(raws, interactive_only, 100, false, false).0.iter().map(|line| format_node(&line.node)).collect()
}

#[test]
fn roles_use_the_same_names_as_the_other_engines() {
    let role = |item: Raw, parent: &str| role_name(&item, Some(&raw(parent)));
    assert_eq!(role(raw("AXPopUpButton"), "AXWindow"), "combobox");
    assert_eq!(role(raw("AXRadioButton"), "AXTabGroup"), "tabitem");
    assert_eq!(role(raw("AXRadioButton"), "AXRadioGroup"), "radiobutton");
    assert_eq!(role(raw("AXRow"), "AXOutline"), "treeitem");
    assert_eq!(role(raw("AXRow"), "AXTable"), "row");
    assert_eq!(role(raw("AXGroup"), "AXList"), "listitem");
    assert_eq!(role(raw("AXWebArea"), "AXScrollArea"), "document");
    assert_eq!(role(Raw { subrole: "AXSortButton".into(), ..raw("AXButton") }, "AXGroup"), "headeritem");
    // Un campo que no se deja escribir solo muestra texto; desactivado sigue siendo un campo.
    assert_eq!(role(raw("AXTextField"), "AXCell"), "text");
    assert_eq!(role(Raw { enabled: Some(false), ..raw("AXTextField") }, "AXGroup"), "edit");
    assert_eq!(role(Raw { writable: true, ..raw("AXTextArea") }, "AXScrollArea"), "edit");
    assert_eq!(role(raw("AXAlgoNuevo"), ""), "element");
}

#[test]
fn a_window_reads_as_compact_lines_with_its_actions() {
    let raws = tree(vec![
        (None, named("AXWindow", "Notas")),
        (Some(0), Raw { subrole: "AXCloseButton".into(), ..press(raw("AXButton")) }),
        (Some(0), text("Notas")),
        (Some(0), press(named("AXButton", "Guardar"))),
        (Some(0), press(Raw { value: Some(Val::Number(1.0)), ..named("AXCheckBox", "Avisos") })),
        (Some(0), Raw { writable: true, value: Some(Val::Text("Ana".into())), label: Some("Nombre:".into()), focused: true, ..raw("AXTextField") }),
        (Some(0), Raw { subrole: "AXSecureTextField".into(), writable: true, value: Some(Val::Text("•••".into())), ..named("AXTextField", "Acceso") }),
        (Some(0), press(Raw { enabled: Some(false), ..named("AXButton", "Enviar") })),
        (Some(0), raw("AXSplitter")),
        (Some(0), text("Todo al día")),
    ]);
    assert_eq!(shown(&raws, true), [
        "- button \"Guardar\" [click]",
        "- checkbox \"Avisos\" checked [toggle]",
        "- edit \"Nombre:\" value=\"Ana\" focused [set_value]",
        "- edit \"Acceso\" password",
        "- button \"Enviar\" disabled [click]",
    ]);
    let everything = shown(&raws, false);
    assert!(everything.contains(&"- text \"Todo al día\"".to_owned()));
    assert!(!everything.iter().any(|line| line.contains("Notas")), "the title bar only repeats the title: {everything:?}");
}

#[test]
fn rows_are_named_by_their_text_and_only_the_row_is_selectable() {
    let raws = tree(vec![
        (None, raw("AXWindow")),
        (Some(0), raw("AXOutline")),
        (Some(1), Raw { subrole: "AXOutlineRow".into(), selected: Some(true), expanded: Some(false), ..raw("AXRow") }),
        (Some(2), Raw { selected: Some(false), ..raw("AXCell") }),
        (Some(3), press(raw("AXDisclosureTriangle"))),
        (Some(3), text("Documentos")),
        (Some(2), raw("AXCell")),
        (Some(6), text("Ayer")),
        (Some(1), Raw { subrole: "AXOutlineRow".into(), selected: Some(false), expanded: Some(false), ..raw("AXRow") }),
        (Some(8), raw("AXCell")),
        (Some(9), text("foto.png")),
    ]);
    let lines = shown(&raws, true);
    assert!(lines.iter().any(|line| line.contains("treeitem \"Documentos · Ayer\" collapsed selected [expand,select]")), "{lines:?}");
    assert!(lines.iter().any(|line| line.ends_with("treeitem \"foto.png\" [select]")), "without a triangle there is nothing to expand: {lines:?}");
    assert!(!lines.iter().any(|line| line.contains("dataitem")), "{lines:?}");
}

#[test]
fn menus_offer_their_items_without_the_separators() {
    let raws = tree(vec![
        (None, raw("AXMenuBar")),
        (Some(0), press(named("AXMenuBarItem", "Archivo"))),
        (Some(1), raw("AXMenu")),
        (Some(2), press(Raw { marked: true, expanded: Some(false), ..named("AXMenuItem", "Ajustar texto") })),
        (Some(2), raw("AXMenuItem")),
        (Some(2), press(named("AXMenuItem", "Exportar"))),
        (Some(5), raw("AXMenu")),
        (Some(6), press(named("AXMenuItem", "PDF"))),
    ]);
    assert_eq!(shown(&raws, true), [
        "- menuitem \"Archivo\" [expand]",
        "  - menuitem \"Ajustar texto\" checked [click]",
        "  - menuitem \"Exportar\" [expand]",
        "    - menuitem \"PDF\" [click]",
    ]);
}

#[test]
fn what_is_out_of_view_is_known_by_its_position() {
    let at = |role: &str, y: f64, height: f64| Raw { frame: Some(Rect { x: 0.0, y, width: 100.0, height }), ..raw(role) };
    let window = Rect { x: 0.0, y: 0.0, width: 100.0, height: 200.0 };
    let mut pane = at("AXScrollArea", 100.0, 50.0);
    let visible = place(&mut pane, Some(window), None).unwrap();
    assert!(!pane.offscreen && visible == Rect { x: 0.0, y: 100.0, width: 100.0, height: 50.0 });
    let mut below = at("AXButton", 180.0, 20.0);
    place(&mut below, Some(visible), pane.frame);
    assert!(below.offscreen, "inside the window, but scrolled out of its panel");
    // Una página mide lo que todo su contenido.
    let mut page = at("AXWebArea", -400.0, 2_000.0);
    assert_eq!(place(&mut page, Some(window), pane.frame), pane.frame);
    // Un diálogo o un menú no están recortados por la ventana que tienen debajo.
    let mut sheet = at("AXSheet", 150.0, 300.0);
    assert_eq!(place(&mut sheet, Some(window), None), sheet.frame);
    let mut item = at("AXMenuItem", 900.0, 20.0);
    assert_eq!(place(&mut item, Some(window), None), None);
    assert!(!item.offscreen);
}

#[test]
fn passwords_are_recognized_by_type_content_or_name() {
    assert!(is_password(&Raw { subrole: "AXSecureTextField".into(), ..raw("AXTextField") }, ""));
    assert!(is_password(&Raw { value: Some(Val::Text("••••".into())), ..raw("AXTextField") }, "Acceso"));
    for name in ["Contraseña", "Password:", "PIN", "Clave"] {
        assert!(is_password(&raw("AXTextField"), name), "{name}");
    }
    for name in ["Nombre", "Palabras clave", "Opinión"] {
        assert!(!is_password(&raw("AXTextField"), name), "{name}");
    }
}

#[test]
fn only_real_changes_are_reported() {
    let signature = |value: Option<&str>, states: &[&'static str]| Signature { value: value.map(str::to_owned), states: states.to_vec() };
    let idle = signature(Some("a"), &[]);
    assert_eq!(change(&idle, &idle), Change::Same);
    assert_eq!(change(&idle, &signature(Some("b"), &[])), Change::Changed);
    assert_eq!(change(&idle, &signature(Some("a"), &["focused"])), Change::Changed);
    assert_eq!(change(&signature(None, &["focused"]), &signature(None, &[])), Change::Same, "the one that gained it already says so");
    assert_eq!(change(&signature(None, &["disabled"]), &signature(None, &[])), Change::Changed);
    assert_eq!(change(&signature(None, &["offscreen"]), &signature(None, &[])), Change::Shown);
}

#[test]
fn chromium_leaves_hidden_elements_at_the_edge() {
    let page = Rect { x: 22.0, y: 139.0, width: 1200.0, height: 830.0 };
    let at = |x: f64, y: f64, width: f64, height: f64| Rect { x, y, width, height }.out_of(page);
    assert!(at(30.0, 968.0, 110.0, 1.0), "below the page");
    assert!(at(30.0, 139.0, 110.0, 1.0), "above the page");
    assert!(at(30.0, 2000.0, 110.0, 20.0), "its real place, as in WebKit");
    assert!(!at(30.0, 373.0, 54.0, 22.0));
    assert!(!at(30.0, 400.0, 1.0, 1.0), "a visually hidden control in the middle of the page is reachable");
}

#[test]
fn a_page_is_ready_when_something_inside_can_be_pressed() {
    let raw = |role: &str, parent: Option<usize>, actions: &[&str]| Raw {
        role: role.into(), parent, actions: actions.iter().map(|action| action.to_string()).collect(), ..Raw::default()
    };
    let mut tree = vec![raw("AXWindow", None, &[]), raw("AXButton", Some(0), &["AXPress"]), raw("AXWebArea", Some(0), &[]), raw("AXGroup", Some(2), &[]), raw("AXButton", Some(3), &["AXShowMenu"])];
    assert!(!page_acts(&tree), "only the window's own button can be pressed");
    tree[4].actions.push("AXPress".into());
    assert!(page_acts(&tree));
}

#[test]
fn apps_are_named_by_their_bundle() {
    assert_eq!(app_name("/Applications/Visual Studio Code.app/Contents/MacOS/Electron"), "Visual Studio Code");
    assert_eq!(app_name("/Applications/Google Chrome.app/Contents/Frameworks/X.framework/Helpers/Google Chrome Helper.app/Contents/MacOS/Helper"), "Google Chrome");
    assert_eq!(app_name("/private/var/folders/x/X/com.google.Chrome.code_sign_clone/code_sign_clone.PsguPK/Google Chrome.app.bundle/Contents/MacOS/Google Chrome"), "Google Chrome");
    assert_eq!(app_name("/usr/local/bin/mi-programa"), "mi-programa");
    assert_eq!(parse_window_id("w1A2B"), Some(0x1A2B));
    assert_eq!(parse_window_id("ventana"), None);
}

#[test]
fn opening_never_brings_the_app_to_the_front() {
    let open = |app: &str, extra: &[&str]| open_arguments(app, &extra.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>(), |path| path.starts_with("/tmp/")).join(" ");
    assert_eq!(open("TextEdit", &[]), "-g -a TextEdit");
    assert_eq!(open("TextEdit", &["/tmp/nota.txt"]), "-g -a TextEdit /tmp/nota.txt");
    assert_eq!(open("Google Chrome", &["https://example.com", "--incognito"]), "-g -a Google Chrome https://example.com --args --incognito");
    assert_eq!(open("/tmp/nota.txt", &[]), "-g /tmp/nota.txt");
    assert_eq!(open("/tmp/Mi app.app", &[]), "-g -a /tmp/Mi app.app");
    assert_eq!(open("x-apple.systempreferences:com.apple.preference", &[]), "-g -a x-apple.systempreferences:com.apple.preference");
    assert_eq!(open("https://example.com", &[]), "-g https://example.com");
}

#[test]
fn an_option_is_chosen_by_its_exact_name_first() {
    let options: Vec<((), String)> = ["Español (México)", "Español", "English"].iter().map(|name| ((), (*name).to_owned())).collect();
    assert_eq!(pick(&options, "español"), Some(1));
    assert_eq!(pick(&options, "méxico"), Some(0));
    assert_eq!(pick(&options, "français"), None);
    assert_eq!(pick(&options, " "), None);
}
