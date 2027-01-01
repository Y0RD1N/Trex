//! El visor de archivos: una lámina sobre la app con el documento que compartió el asistente. Markdown se lee como en el chat, el
//! código lleva números y colores, un CSV se ve como tabla y el HTML, el SVG y los PDF se pintan aislados. Lo que no se sabe
//! enseñar se abre con su programa ([`show`]).
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{Editor, EditorState, GutterStyle, TabSize};
use gpui_kit::component::{ActiveTheme, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_webview::WebView;
use trex_engine::chat::format::format_number;
use trex_engine::chat::preview::{decode_preview, isolated_html, needs_script, numeric_columns, parse_delimited, preview_kind, preview_language, table_delimiter, PreviewKind, HIGHLIGHT_CHARS, MARKDOWN_RENDER_CHARS, PDF_PREVIEW_BYTES, TABLE_ROWS, TEXT_PREVIEW_BYTES};
use trex_engine::chat::references::{file_kind_label, folder_label, format_bytes};
use wry::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use wry::WebViewBuilder;

use crate::far;
use crate::files;
use crate::look::{icon, Look, MONO};
use crate::over::{self, Sheet};
use crate::talk::markdown::{file_badge, tidy, Prose};
use crate::talk::media::Media;
use crate::ui::{button, icon_button, low_shadow, press, scratch, tip, u, Kind, Pressable};

/// Lo más ancha que puede ser una celda, y el alto de una fila de tabla.
const CELL: f32 = 360.;
const ROW: f32 = 31.;
/// De una columna se miden sus textos más largos: medir miles de celdas se notaría.
const SAMPLES: usize = 4;

/// El que está abierto: abrir otro archivo desde dentro cambia lo que enseña.
struct Reading(WeakEntity<Reader>);
impl Global for Reading {}

/// Enseña un archivo dentro de la app si se puede leer; si no, lo abre con su programa. `cwd` es la carpeta del chat.
pub fn show(path: &str, name: &str, cwd: &str, cx: &mut App) {
    let path = if far::server_of(path).is_some() {
        // Si ya no está, lo dirá al traerlo.
        if preview_kind(path, true).is_none() { files::open(path, cx); return; }
        path.to_string()
    } else {
        let file = files::expand(path);
        if !file.exists() { over::say(format!("No se pudo abrir {path}"), cx); return; }
        if preview_kind(path, true).is_none() || !file.is_file() { files::open(path, cx); return; }
        file.to_string_lossy().into_owned()
    };
    let (name, cwd) = (name.to_string(), cwd.to_string());
    // Puede pedirlo un texto del propio visor, que se está pintando.
    cx.defer(move |cx| {
        if let Some(open) = cx.try_global::<Reading>().and_then(|open| open.0.upgrade()) { open.update(cx, |reader, cx| reader.read(path, name, cwd, cx)); return; }
        let label = format!("Archivo: {name}");
        let reader = cx.new(|cx| {
            let mut reader = Reader { path: String::new(), name: SharedString::default(), cwd: String::new(), local: PathBuf::new(), loaded: Loaded::Loading, source: false, focus: cx.focus_handle(), page: None, round: 0, trouble: None };
            reader.read(path, name, cwd, cx);
            reader
        });
        cx.set_global(Reading(reader.downgrade()));
        let focus = reader.read(cx).focus.clone();
        over::open(Sheet::bare(label, 1120., Some(940.)), reader, Some(focus), cx);
    });
}

enum Loaded {
    Loading,
    Failed(SharedString),
    /// No se puede enseñar aquí, pero sí con su programa.
    Refused(SharedString, u64),
    Ready { kind: PreviewKind, text: SharedString, bytes: Arc<Vec<u8>>, size: u64 },
}

/// Lo que hay montado para verlo. Se crea al pintarlo por primera vez en cada modo.
enum Page {
    Code(Entity<EditorState>),
    Prose(Rc<Prose>, SharedString, ScrollHandle),
    Table(Rc<Table>, UniformListScrollHandle),
    Picture(Arc<Image>),
    /// Una página que se quedaría en blanco sin sus scripts.
    Idle,
    /// El navegador de Windows tarda un momento en nacer.
    Opening(Rc<()>),
    Web(std::result::Result<Entity<WebView>, SharedString>),
}

struct Table { head: Vec<SharedString>, rows: Vec<Vec<SharedString>>, right: Vec<bool>, widths: Vec<Pixels>, number: Pixels, total: usize }

struct Reader {
    path: String,
    name: SharedString,
    cwd: String,
    /// Donde está en este equipo: lo de otro se trae a una copia de paso.
    local: PathBuf,
    loaded: Loaded,
    /// Se mira el texto en vez de la vista interpretada.
    source: bool,
    focus: FocusHandle,
    page: Option<Page>,
    round: u64,
    trouble: Option<SharedString>,
}

/// Los primeros bytes de un archivo y su tamaño.
fn first_bytes(path: &Path, limit: u64) -> std::io::Result<(Vec<u8>, u64)> {
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    Ok((bytes, size))
}

/// `size` es lo que mide el original, si lo que hay aquí es solo su principio.
fn load(path: &Path, kind: PreviewKind, size: Option<u64>) -> Loaded {
    let Ok(meta) = std::fs::metadata(path) else { return Loaded::Failed("El archivo ya no existe.".into()) };
    if meta.is_dir() { return Loaded::Failed("Es una carpeta: ábrela con el explorador.".into()); }
    let whole = size.unwrap_or(meta.len());
    if kind == PreviewKind::Pdf {
        return if whole > PDF_PREVIEW_BYTES { Loaded::Refused(format!("El PDF pesa {}: es demasiado grande para verlo aquí.", format_bytes(whole)).into(), whole) } else { Loaded::Ready { kind, text: SharedString::default(), bytes: Arc::default(), size: whole } };
    }
    match first_bytes(path, TEXT_PREVIEW_BYTES).map(|(bytes, read)| (bytes, size.unwrap_or(read))) {
        Err(why) => Loaded::Failed(format!("No se pudo leer el archivo: {why}").into()),
        Ok((bytes, size)) => match decode_preview(&bytes) {
            None => Loaded::Refused("No es un archivo de texto: ábrelo con la aplicación del sistema.".into(), size),
            Some(text) => Loaded::Ready { kind, text: text.into(), bytes: Arc::new(bytes), size },
        },
    }
}

/// La dirección de un archivo del equipo para una vista web.
fn address(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let written: String = path.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"/:-_.~".contains(&byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect();
    format!("file:///{}", written.trim_start_matches('/'))
}

fn folder_of(path: &str) -> &str { path.trim_end_matches(['/', '\\']).rfind(['/', '\\']).map_or("", |at| &path[..at]) }

/// Una página ajena se lee sobre papel blanco y con sus colores claros, también con Trex en oscuro.
fn sheet(text: &str) -> WebViewBuilder<'static> {
    let page = WebViewBuilder::new().with_html(isolated_html(text)).with_background_color((255, 255, 255, 255));
    #[cfg(windows)]
    let page = wry::WebViewBuilderExtWindows::with_theme(page, wry::Theme::Light);
    page
}

/// Una página aislada: sin scripts, sin ventanas nuevas y sin poder ir a otro sitio.
fn web(page: WebViewBuilder<'static>, window: &mut Window, cx: &mut Context<Reader>) -> Page {
    let first = std::cell::Cell::new(true);
    let page = page.with_javascript_disabled().with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny).with_navigation_handler(move |_| first.replace(false)).with_focused(false);
    let (mark, parent) = (Rc::new(()), Parent::of(window));
    let opening = mark.clone();
    cx.spawn_in(window, async move |reader, cx| {
        let view = open_web(page, parent, cx).map_err(|why| SharedString::from(format!("No se puede enseñar aquí: {why}")));
        let _ = reader.update(cx, |reader, cx| if matches!(&reader.page, Some(Page::Opening(now)) if Rc::ptr_eq(now, &mark)) { reader.page = Some(Page::Web(view)); cx.notify(); });
    }).detach();
    Page::Opening(opening)
}

/// La ventana en la que nace la vista web.
struct Parent(Option<RawWindowHandle>);

impl Parent { fn of(window: &Window) -> Self { Self(HasWindowHandle::window_handle(window).ok().map(|handle| handle.as_raw())) } }

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: la vista web se crea en el hilo de la ventana, que es el que la cierra; si ya no está, Windows contesta con un error.
        self.0.map(|handle| unsafe { WindowHandle::borrow_raw(handle) }).ok_or(HandleError::Unavailable)
    }
}

/// WebView2 nace atendiendo entretanto los mensajes de la ventana: con la app tomada, el primero que llegara la cerraría. Se crea fuera.
#[cfg(windows)]
fn open_web(page: WebViewBuilder<'static>, parent: Parent, cx: &mut AsyncWindowContext) -> Result<Entity<WebView>, String> {
    let view = page.build_as_child(&parent).map_err(|error| error.to_string())?;
    cx.update(|window, cx| { let view = WebView::new(view, window, cx); cx.new(|_| view) }).map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn open_web(page: WebViewBuilder<'static>, _: Parent, cx: &mut AsyncWindowContext) -> Result<Entity<WebView>, String> {
    cx.update(|window, cx| WebView::build(page, window, cx).map(|view| cx.new(|_| view)).map_err(|error| error.to_string())).map_err(|error| error.to_string())?
}

impl Table {
    fn new(path: &str, text: &str, window: &Window, look: Look) -> Self {
        let (mut rows, total) = parse_delimited(text, table_delimiter(path, text), TABLE_ROWS + 1);
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        for row in &mut rows { row.resize(columns, String::new()); }
        let mut rows = rows.into_iter();
        let head = rows.next().unwrap_or_default();
        let rows: Vec<Vec<String>> = rows.collect();
        let right = numeric_columns(&rows, columns);
        let measure = |text: &str, weight: FontWeight| {
            let text: SharedString = text.lines().next().unwrap_or_default().to_string().into();
            let mut font = font(crate::look::SANS);
            font.weight = weight;
            let run = TextRun { len: text.len(), font, color: look.text, background_color: None, underline: None, strikethrough: None };
            window.text_system().shape_line(text, u(12.).to_pixels(window.rem_size()), &[run], None).width
        };
        let pad = u(25.).to_pixels(window.rem_size());
        let widths = (0..columns).map(|column| {
            let mut longest: Vec<&str> = rows.iter().map(|row| row[column].as_str()).collect();
            longest.sort_by_key(|text| std::cmp::Reverse(text.chars().count()));
            let widest = longest.iter().take(SAMPLES).map(|text| measure(text, FontWeight::NORMAL)).chain([measure(&head[column], FontWeight::SEMIBOLD)]).fold(px(0.), Pixels::max);
            (widest + pad).ceil().min(u(CELL).to_pixels(window.rem_size()))
        }).collect();
        let number = (measure(&rows.len().to_string(), FontWeight::NORMAL) + pad).ceil().max(u(42.).to_pixels(window.rem_size()));
        let all = |row: Vec<String>| row.into_iter().map(SharedString::from).collect::<Vec<_>>();
        Self { head: all(head), rows: rows.into_iter().map(all).collect(), right, widths, number, total }
    }

    fn width(&self) -> Pixels { self.widths.iter().fold(self.number, |all, width| all + *width) }

    /// Una fila, con su número siempre a la izquierda aunque la tabla se desplace.
    fn row(&self, number: Option<usize>, cells: &[SharedString], shift: Pixels, look: Look) -> Stateful<Div> {
        let head = number.is_none();
        let line = if head { look.border } else { look.subtle };
        let cell = move |width: Pixels| div().flex_none().w(width).h_full().flex().items_center().px(u(12.)).border_r_1().border_b_1().border_color(look.subtle);
        div().id(("fila-de-tabla", number.map_or(0, |at| at + 1))).relative().flex().h(u(ROW)).w(self.width()).text_size(u(12.)).line_height(relative(1.5)).when(head, |row| row.font_weight(FontWeight::SEMIBOLD).bg(look.surface)).when(!head, |row| row.hover(move |row| row.bg(look.hover)))
            .child(div().flex_none().w(self.number))
            .children(cells.iter().enumerate().map(|(at, text)| cell(self.widths[at]).border_color(line).when(self.right[at], |cell| cell.justify_end()).child(div().min_w_0().truncate().child(text.clone()))))
            .child(cell(self.number).absolute().top_0().left(shift).border_color(line).justify_end().bg(look.surface).font_weight(FontWeight::NORMAL).text_color(look.dim).children(number.map(|at| (at + 1).to_string())))
    }
}

/// El damero que deja ver las transparencias de una imagen.
fn checkers(look: Look, window: &Window) -> Div { div().absolute().inset_0().rounded_b(u(21.)).bg(checkerboard(look.inset, f32::from(u(11.).to_pixels(window.rem_size())) * window.scale_factor())) }

impl Reader {
    fn read(&mut self, path: String, name: String, cwd: String, cx: &mut Context<Self>) {
        self.round += 1;
        let (round, kind) = (self.round, preview_kind(&path, true).unwrap_or(PreviewKind::Text));
        (self.path, self.name, self.cwd, self.loaded, self.source, self.page, self.trouble) = (path, name.into(), cwd, Loaded::Loading, false, None, None);
        let (file, background) = (PathBuf::from(&self.path), cx.background_executor().clone());
        let brought = far::server_of(&self.path).is_some().then(|| files::bring(&self.path, if kind == PreviewKind::Pdf { PDF_PREVIEW_BYTES } else { TEXT_PREVIEW_BYTES }, cx));
        cx.spawn(async move |reader, cx| {
            let (file, loaded) = match brought {
                None => { let read = file.clone(); (file, background.spawn(async move { load(&read, kind, None) }).await) }
                Some(brought) => match brought.await { Ok((file, size)) => { let read = file.clone(); (file, background.spawn(async move { load(&read, kind, Some(size)) }).await) } Err(why) => (file, Loaded::Failed(why.into())) },
            };
            let _ = reader.update(cx, |reader, cx| {
                if reader.round != round { return; }
                reader.local = file;
                // Un Markdown enorme empieza en su texto: interpretarlo entero tarda.
                reader.source = matches!(&loaded, Loaded::Ready { kind: PreviewKind::Markdown, text, .. } if text.len() > MARKDOWN_RENDER_CHARS);
                reader.loaded = loaded;
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn turn(&mut self, source: bool, cx: &mut Context<Self>) { if self.source != source { (self.source, self.page) = (source, None); cx.notify(); } }

    /// Monta lo que se ve. Los campos de código y las páginas web necesitan la ventana.
    fn build(&self, kind: PreviewKind, text: &SharedString, bytes: &Arc<Vec<u8>>, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Page {
        let code = |language: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
            let language = language.filter(|_| text.len() <= HIGHLIGHT_CHARS);
            Page::Code(cx.new(|cx| EditorState::new(window, cx).language(language.unwrap_or("text")).line_number(kind != PreviewKind::Text).soft_wrap(kind == PreviewKind::Text).folding(false).indent_guides(false).searchable(false)
                .tab_size(TabSize { tab_size: 4, hard_tabs: false }).default_value(text)))
        };
        match kind {
            PreviewKind::Text => code(None, window, cx),
            _ if self.source => code(preview_language(&self.path), window, cx),
            PreviewKind::Code => code(preview_language(&self.path), window, cx),
            PreviewKind::Markdown => Page::Prose(Rc::new(Prose::new(folder_of(&self.path))), tidy(text).into(), ScrollHandle::new()),
            PreviewKind::Table => Page::Table(Rc::new(Table::new(&self.path, text, window, look)), UniformListScrollHandle::new()),
            PreviewKind::Svg => Page::Picture(Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()))),
            PreviewKind::Html if needs_script(text) => Page::Idle,
            PreviewKind::Html => web(sheet(text), window, cx),
            PreviewKind::Pdf => web(WebViewBuilder::new().with_url(address(&self.local)), window, cx),
        }
    }

    /// Con el teclado se recorre el documento, aunque no se haya pulsado en él.
    fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) { return; }
        let (line, sheet) = (f32::from(u(40.).to_pixels(window.rem_size())), |height: Pixels| f32::from(height) * 0.9);
        let step = |height: Pixels| Some(match event.keystroke.key.as_str() { "down" => -line, "up" => line, "pagedown" | "space" => -sheet(height), "pageup" => sheet(height), "home" => f32::MAX, "end" => f32::MIN, _ => return None });
        let moved = |scroll: &ScrollHandle| step(scroll.bounds().size.height).map(|by| { let at = scroll.offset(); scroll.set_offset(point(at.x, (at.y + px(by)).clamp(-scroll.max_offset().y, px(0.)))); }).is_some();
        let done = match &self.page {
            Some(Page::Code(code)) => code.update(cx, |code, cx| step(code.input_bounds().size.height).map(|by| { let least = (f64::from(f32::from(code.input_bounds().size.height)) - code.content_height_f64()).min(0.); let y = (code.scroll_y_f64() + f64::from(by)).clamp(least, 0.); code.set_scroll_y_f64(y, cx); }).is_some()),
            Some(Page::Prose(.., scroll)) => moved(scroll),
            Some(Page::Table(_, scroll)) => moved(&scroll.0.borrow().base_handle),
            _ => false,
        };
        if done { cx.stop_propagation(); cx.notify(); }
    }

    /// Un aviso en mitad de la lámina.
    fn state(&self, inside: Vec<AnyElement>, look: Look) -> Div { div().size_full().flex().flex_col().items_center().justify_center().gap(u(12.)).p(u(32.)).text_size(u(12.)).text_color(look.muted).text_center().children(inside) }

    fn outside(&self, label: &'static str, look: Look) -> AnyElement {
        let path = self.path.clone();
        button("abrir-fuera", label, Kind::Plain, look).h(u(34.)).px(u(14.)).text_size(u(13.)).flex_row_reverse().gap(u(8.)).child(icon("external", 14.)).on_click(move |_, _, cx| files::open(&path, cx)).into_any_element()
    }

    fn body(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let text = |text: SharedString| div().max_w(u(380.)).line_height(relative(1.5)).child(text).into_any_element();
        let (kind, words, bytes) = match &self.loaded {
            Loaded::Loading => return self.waiting(look, window, cx),
            Loaded::Failed(why) => return self.state(vec![icon("alert", 18.).into_any_element(), text(why.clone())], look).id("archivo-fallo").role(Role::Alert).aria_label(why.clone()).into_any_element(),
            Loaded::Refused(why, _) => return self.state(vec![icon("alert", 18.).into_any_element(), text(why.clone()), self.outside("Abrir con la aplicación del sistema", look)], look).id("archivo-rechazado").role(Role::Status).aria_label(why.clone()).into_any_element(),
            Loaded::Ready { kind, text, bytes, .. } => (*kind, text.clone(), bytes.clone()),
        };
        if self.page.is_none() { self.page = Some(self.build(kind, &words, &bytes, look, window, cx)); }
        match self.page.as_ref().expect("se acaba de montar") {
            Page::Code(code) => {
                let numbers = kind != PreviewKind::Text;
                // El campo pinta el margen de los números hasta el texto y hasta la esquina: debajo va lo que le falta por la izquierda, y
                // encima se separa del código.
                let gutter = |cx: &App| cx.theme().highlight_theme.style.editor_gutter_background;
                if gutter(cx) != Some(look.surface) { Arc::make_mut(&mut Theme::global_mut(cx).highlight_theme).style.editor_gutter_background = Some(look.surface); }
                let edge = |shown: Entity<EditorState>, over: bool, side: EntityId| canvas(|_, _, _| {}, move |bounds, _, window, cx| {
                    let (width, unit) = (shown.read(cx).line_number_width(), u(1.).to_pixels(window.rem_size()));
                    if width <= px(0.) { window.on_next_frame(move |_, cx| cx.notify(side)); return; }
                    let strip = Bounds::new(bounds.origin, size(width + px(6.) - unit * 6., bounds.size.height));
                    if over { window.paint_quad(fill(Bounds::new(strip.top_right(), size(unit * 16., strip.size.height)), look.app)); window.paint_quad(fill(Bounds::new(strip.top_right() - point(px(1.), px(0.)), size(px(1.), strip.size.height)), look.subtle)); }
                    else { window.paint_quad(fill(strip, look.surface).corner_radii(Corners { bottom_left: unit * 21., ..Default::default() })); }
                }).absolute().inset_0();
                let side = cx.entity_id();
                div().size_full().relative().rounded_b(u(21.)).when(numbers, |body| body.pb(u(4.)).child(edge(code.clone(), false, side)))
                    .child(Editor::new(code).readonly(true).appearance(false).bordered(false).h(relative(1.)).font_family(MONO).text_size(u(12.)).line_height(relative(1.65)).text_color(look.text.opacity(0.94)).when(!numbers, |code| code.px(u(16.)).py(u(12.))).when(numbers, |code| code.pl(u(10.))).aria_label(format!("Contenido de {}", self.name))
                        .gutter_style(GutterStyle::default().with_gap(u(28.)).with_line_number_color(look.dim).with_active_line_number_color(look.dim)))
                    .when(numbers, |body| body.child(edge(code.clone(), true, side))).into_any_element()
            }
            Page::Prose(prose, text, scroll) => div().id("documento").size_full().overflow_y_scroll().track_scroll(scroll).child(div().max_w(u(780.)).mx_auto().px(u(32.)).pt(u(32.)).pb(u(48.)).child(prose.view("texto-del-documento", text.clone(), 14., look))).into_any_element(),
            Page::Table(table, _) if table.head.is_empty() => self.state(vec!["La tabla está vacía.".into_any_element()], look).into_any_element(),
            Page::Table(table, scroll) => {
                let (rows, handle, more) = (table.clone(), scroll.clone(), (table.total > table.rows.len() + 1).then(|| format!("Se muestran {} de {} filas.", format_number(table.rows.len() as f64), format_number((table.total - 1) as f64))));
                let shift = -scroll.0.borrow().base_handle.offset().x;
                div().id("tabla").role(Role::Table).aria_label(self.name.clone()).size_full().flex().flex_col()
                    .child(div().flex_none().w_full().overflow_hidden().child(div().ml(-shift).child(table.row(None, &table.head, shift, look))))
                    .child(uniform_list("filas-de-la-tabla", table.rows.len(), move |range, _, _| { let shift = -handle.0.borrow().base_handle.offset().x; range.map(|at| rows.row(Some(at), &rows.rows[at], shift, look)).collect() })
                        .track_scroll(scroll).with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained).flex_1().min_h_0().w_full())
                    .children(more.map(|more| div().flex_none().px(u(14.)).py(u(7.)).text_size(u(12.)).text_color(look.muted).child(more))).into_any_element()
            }
            Page::Picture(image) => div().relative().size_full().flex().items_center().justify_center().p(u(32.)).child(checkers(look, window)).child(img(image.clone()).max_w_full().max_h_full().object_fit(ObjectFit::Contain)).into_any_element(),
            Page::Idle => {
                let anyway = button("ver-sin-scripts", "Ver sin scripts", Kind::Plain, look).h(u(34.)).px(u(14.)).text_size(u(13.)).on_click(cx.listener(|reader, _, window, cx| {
                    if let Loaded::Ready { text, .. } = &reader.loaded { let page = sheet(text); reader.page = Some(web(page, window, cx)); cx.notify(); }
                }));
                self.state(vec![div().text_size(u(14.)).font_weight(FontWeight::BOLD).text_color(look.text).child("Esta página parece necesitar JavaScript").into_any_element(),
                    text("Trex muestra los adjuntos sin ejecutar scripts. Para ver la maqueta aquí, pide al agente que incluya el diseño en HTML y CSS desde el inicio.".into()), self.outside("Abrir en el navegador", look), anyway.into_any_element()], look).into_any_element()
            }
            Page::Opening(_) => self.waiting(look, window, cx),
            // La vista web es una ventana aparte y no se recorta en redondo: deja libres las esquinas de abajo.
            Page::Web(Ok(view)) => div().size_full().pb(u(14.)).child(div().size_full().when(kind == PreviewKind::Html, |page| page.bg(white())).child(view.clone())).into_any_element(),
            Page::Web(Err(why)) => self.state(vec![icon("alert", 18.).into_any_element(), text(why.clone()), self.outside("Abrir con la aplicación del sistema", look)], look).into_any_element(),
        }
    }

    fn waiting(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.state(vec![div().flex().items_center().gap(u(8.)).child(scratch("leyendo-archivo", 18., look.accent_strong, window, cx)).child("Cargando…").into_any_element()], look).id("archivo-cargando").role(Role::Status).aria_label("Cargando…").into_any_element()
    }

    fn tool(&self, id: &'static str, mark: &str, help: &'static str, label: String, look: Look) -> Pressable {
        tip(press(id, label, look), help).justify_center().size(u(32.)).rounded(u(10.)).text_color(look.dim).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon(mark, 16.))
    }

    fn head(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let home = Media::of(cx).read(cx).home.clone();
        let (kind, size, words) = match &self.loaded { Loaded::Ready { kind, size, text, .. } => (Some(*kind), Some(*size), text.clone()), Loaded::Refused(_, size) => (None, Some(*size), SharedString::default()), _ => (None, None, SharedString::default()) };
        let about = [file_kind_label(&self.path).to_string(), size.map(format_bytes).unwrap_or_default(), folder_label(far::bare(&self.path), far::bare(&self.cwd), &home)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let (path, folder, copy) = (self.path.clone(), self.path.clone(), self.path.clone());
        let modes = kind.filter(|kind| kind.has_source()).map(|kind| {
            let mode = |id: &'static str, label: &'static str, source: bool, cx: &mut Context<Self>| {
                let on = self.source == source;
                press(id, label, look).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).h(u(26.)).px(u(10.)).rounded(u(8.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(if on { look.text } else { look.muted }).when(on, |mode| mode.bg(look.elevated).shadow(low_shadow(look))).hover(move |mode| mode.text_color(look.text)).child(label)
                    .on_click(cx.listener(move |reader, _, _, cx| reader.turn(source, cx)))
            };
            let view = match kind { PreviewKind::Markdown => "Lectura", PreviewKind::Table => "Tabla", PreviewKind::Html => "Página", PreviewKind::Svg => "Imagen", _ => "Vista" };
            div().id("vista-del-archivo").role(Role::Group).aria_label("Vista del archivo").flex_none().flex().gap(u(2.)).p(u(2.)).child(mode("ver-vista", view, false, cx)).child(mode("ver-codigo", "Código", true, cx))
        });
        let cut = self.cut().is_some();
        let copied = (!words.is_empty()).then(|| crate::ui::copy_button("copiar-archivo", words, if cut { "Copiar lo que se ve" } else { "Copiar el contenido" }, 32., look, window, cx).rounded(u(10.)));
        div().flex_none().min_h(u(60.)).flex().items_center().gap(u(10.)).px(u(14.)).py(u(10.)).border_b_1().border_color(look.subtle).child(file_badge(&self.path, false, look))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).child(div().truncate().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.25)).child(self.name.clone()))
                .child(div().truncate().text_size(u(11.)).line_height(relative(1.5)).map(|line| match &self.trouble { Some(why) => line.text_color(look.danger).child(why.clone()), None => line.text_color(look.dim).child(about) })))
            .children(modes)
            .child(div().flex_none().flex().items_center().gap(u(2.)).children(copied)
                .child(self.tool("abrir-archivo", "external", "Abrir con la aplicación del sistema", format!("Abrir {} con la aplicación del sistema", self.name), look).on_click(move |_, _, cx| files::open(&path, cx)))
                .when(far::server_of(&folder).is_none(), |tools| tools.child(self.tool("carpeta-del-archivo", "folder", "Mostrar en la carpeta", format!("Mostrar {} en la carpeta", self.name), look).on_click(move |_, _, cx| files::reveal(&folder, cx))))
                .child(self.tool("guardar-archivo", "download", "Guardar como…", format!("Guardar {} como", self.name), look).on_click(move |_, _, cx| files::save(&copy, cx)))
                .child(div().w(px(1.)).h(u(18.)).mx(u(4.)).bg(look.border)))
            .child(icon_button("cerrar-archivo", "close", "Cerrar (Esc)", 32., look).aria_label("Cerrar").rounded(u(10.)).on_click(|_, _, cx| over::close(cx)))
    }

    /// Cuánto se leyó, si no fue todo.
    fn cut(&self) -> Option<(u64, u64)> { match &self.loaded { Loaded::Ready { bytes, size, kind, .. } if *kind != PreviewKind::Pdf && (bytes.len() as u64) < *size => Some((bytes.len() as u64, *size)), _ => None } }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let path = self.path.clone();
        let cut = self.cut().map(|(read, size)| div().flex_none().flex().items_center().justify_between().gap(u(12.)).px(u(16.)).py(u(8.)).border_b_1().border_color(look.warn_tint.edge).bg(look.warn_tint.back).text_size(u(12.)).text_color(look.warn)
            .child(format!("Vista previa de los primeros {} de {}.", format_bytes(read), format_bytes(size)))
            .child(press("abrir-completo", "Abrir completo", look).rounded(u(4.)).font_weight(FontWeight::SEMIBOLD).underline().child("Abrir completo").on_click(move |_, _, cx| files::open(&path, cx))));
        let head = self.head(look, window, cx);
        let body = self.body(look, window, cx);
        div().size_full().min_h_0().flex().flex_col().text_color(look.text).child(head).children(cut)
            .child(div().id("archivo").track_focus(&self.focus).flex_1().min_h_0().relative().rounded_b(u(21.)).bg(look.app).on_key_down(cx.listener(Self::keys)).child(body))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_path_becomes_an_address_with_its_odd_letters_written_out() {
        assert_eq!(address(Path::new(r"C:\Mis cosas\año #1.pdf")), "file:///C:/Mis%20cosas/a%C3%B1o%20%231.pdf");
        assert_eq!(address(Path::new("/srv/a.pdf")), "file:///srv/a.pdf");
    }

    #[test]
    fn a_file_that_cannot_be_read_says_why() {
        let folder = std::env::temp_dir().join(format!("trex-reader-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.txt");
        assert!(matches!(load(&file, PreviewKind::Text, None), Loaded::Failed(why) if why == "El archivo ya no existe."));
        assert!(matches!(load(&folder, PreviewKind::Text, None), Loaded::Failed(why) if why.starts_with("Es una carpeta")));
        std::fs::write(&file, b"a\0b").unwrap();
        assert!(matches!(load(&file, PreviewKind::Text, None), Loaded::Refused(_, 3)));
        std::fs::write(&file, "Acción").unwrap();
        assert!(matches!(load(&file, PreviewKind::Text, None), Loaded::Ready { text, size: 7, .. } if text == "Acción"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_folder_of_a_file_is_where_its_links_start() { assert_eq!((folder_of(r"C:\a\b.md"), folder_of("/x/y/z.md"), folder_of("solo.md")), (r"C:\a", "/x/y", "")); }
}
