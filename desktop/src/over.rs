//! Lo que va por encima de todo: los avisos que se van solos, las confirmaciones, los menús que salen donde se pulsa y las
//! ventanas grandes. Se pide desde cualquier sitio con [`say`], [`confirm`], [`menu`] y [`open`]; aquí se decide dónde sale,
//! cómo se cierra y a dónde vuelve el teclado.
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::look::{icon, Look, MONO};
use crate::ui::{button, floating, icon_button, off, press, rule, shadow, u, Kind, Pressable};

/// Cuánto se ve un aviso.
const TOLD: Duration = Duration::from_millis(3200);

// --- Lo que se pide --------------------------------------------------------------------------

/// Una pregunta de sí o no. Sin [`Ask::confirm`] el botón dice «Aceptar».
pub struct Ask { title: SharedString, message: Option<SharedString>, detail: Option<SharedString>, confirm: SharedString, cancel: Option<SharedString>, danger: bool }

impl Ask {
    pub fn new(title: impl Into<SharedString>) -> Self { Self { title: title.into(), message: None, detail: None, confirm: "Aceptar".into(), cancel: Some("Cancelar".into()), danger: false } }
    pub fn message(mut self, text: impl Into<SharedString>) -> Self { self.message = Some(text.into()); self }
    /// Una ruta, una rama o un comando: va en letra de estructura.
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self { self.detail = Some(text.into()); self }
    pub fn confirm(mut self, label: impl Into<SharedString>) -> Self { self.confirm = label.into(); self }
    pub fn cancel(mut self, label: impl Into<SharedString>) -> Self { self.cancel = Some(label.into()); self }
    /// Lo que borra o no se puede deshacer: en rojo y con el teclado en «Cancelar».
    pub fn danger(mut self) -> Self { self.danger = true; self }
}

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// Una fila de un menú.
pub struct Item { mark: Option<&'static str>, label: SharedString, detail: Option<SharedString>, keys: Option<SharedString>, danger: bool, off: Option<SharedString>, chosen: Option<bool>, run: Run }

impl Item {
    pub fn new(mark: &'static str, label: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { mark: Some(mark).filter(|mark| !mark.is_empty()), label: label.into(), detail: None, keys: None, danger: false, off: None, chosen: None, run: Rc::new(run) }
    }
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self { self.detail = Some(text.into()); self }
    /// El atajo que hace lo mismo.
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self { self.keys = Some(keys.into()); self }
    pub fn danger(mut self) -> Self { self.danger = true; self }
    /// Se ve pero no responde, y dice por qué. Con `None` queda como estaba.
    pub fn off(mut self, why: Option<impl Into<SharedString>>) -> Self { self.off = why.map(Into::into); self }
    /// Una opción que se enciende y se apaga, o una entre varias.
    pub fn chosen(mut self, on: bool) -> Self { self.chosen = Some(on); self }
}

pub enum Line { Item(Item), Rule, Heading(SharedString) }

impl From<Item> for Line { fn from(item: Item) -> Self { Line::Item(item) } }

struct Layer(Entity<Over>);
impl Global for Layer {}

fn layer(cx: &mut App, change: impl FnOnce(&mut Over, &mut Context<Over>)) {
    let Some(over) = cx.try_global::<Layer>().map(|layer| layer.0.clone()) else { return };
    over.update(cx, |over, cx| { change(over, cx); cx.notify(); });
}

/// Un aviso que se va solo. Los fallos se reconocen por cómo empiezan y salen en rojo.
pub fn say(text: impl Into<SharedString>, cx: &mut App) {
    let text = text.into();
    layer(cx, |over, cx| {
        let gone = cx.spawn(async move |over, cx| { cx.background_executor().timer(TOLD).await; let _ = over.update(cx, |over, cx| { over.told = None; cx.notify(); }); });
        over.told = Some(Told { failed: fails(&text), text, _gone: gone });
    });
}

/// Cuenta lo que falló de algo que se le pidió al servidor. Si sale bien no dice nada.
pub fn report(answer: oneshot::Receiver<Result<Value, String>>, cx: &mut App) {
    cx.spawn(async move |cx| if let Ok(Err(why)) = answer.await { cx.update(|cx| say(why, cx)); }).detach();
}

/// Pregunta junto a donde se pulsó, o en el centro sin `at`. Contesta `true` solo si se acepta. Si ya hay una, espera su turno.
pub fn confirm(ask: Ask, at: Option<Point<Pixels>>, cx: &mut App) -> oneshot::Receiver<bool> {
    let (answer, asked) = oneshot::channel();
    layer(cx, |over, cx| { over.menu = None; over.questions.push_back(Question { ask, at, answer, yes: cx.focus_handle().tab_stop(true), no: cx.focus_handle().tab_stop(true), trap: cx.focus_handle(), before: None, shown: false }); });
    asked
}

/// Un menú con la esquina en `at`: el del botón derecho o el de los tres puntos.
pub fn menu(label: impl Into<SharedString>, at: Point<Pixels>, width: f32, lines: Vec<Line>, cx: &mut App) {
    let label = label.into();
    layer(cx, |over, cx| {
        if over.shut.take().is_some_and(|(shut, when)| shut == label && when.elapsed() < Duration::from_millis(500)) { return; }
        let stops = lines.iter().map(|line| matches!(line, Line::Item(item) if item.off.is_none()).then(|| cx.focus_handle().tab_stop(true))).collect();
        over.menu = Some(Menu { label, at, width, lines, stops, trap: cx.focus_handle(), before: over.menu.take().and_then(|menu| menu.before), shown: false });
    });
}

/// Cómo se ve una ventana grande. Sin título, la vista pone su propia cabecera.
pub struct Sheet { pub title: Option<SharedString>, pub label: SharedString, pub width: f32, pub height: Option<f32>, at: Option<Point<Pixels>>, plain: bool }

impl Sheet {
    pub fn titled(title: impl Into<SharedString>, width: f32) -> Self { let title = title.into(); Self { label: title.clone(), title: Some(title), width, height: None, at: None, plain: false } }
    pub fn bare(label: impl Into<SharedString>, width: f32, height: Option<f32>) -> Self { Self { title: None, label: label.into(), width, height, at: None, plain: false } }
    /// Colgada de un botón en vez de en el centro: `at` es su esquina superior derecha.
    pub fn under(mut self, at: Point<Pixels>) -> Self { self.at = Some(at); self }
    /// Con el fondo de los paneles y la esquina de las ventanas pequeñas.
    pub fn plain(mut self) -> Self { self.plain = true; self }
}

/// Abre una ventana grande sobre la app. `first` es donde empieza el teclado.
pub fn open(sheet: Sheet, view: impl Into<AnyView>, first: Option<FocusHandle>, cx: &mut App) {
    let view = view.into();
    layer(cx, |over, cx| { over.menu = None; over.sheets.push(Opened { sheet, view, first, trap: cx.focus_handle(), before: None, shown: false }); });
}

/// Le cambia el título a la ventana grande que está encima, si pasa a enseñar otra cosa.
pub fn retitle(title: impl Into<SharedString>, cx: &mut App) {
    let title = title.into();
    layer(cx, |over, _| if let Some(top) = over.sheets.last_mut() { (top.sheet.label, top.sheet.title) = (title.clone(), Some(title)); });
}

/// Cierra la ventana grande que está encima.
pub fn close(cx: &mut App) { layer(cx, |over, _| over.close_sheet()); }

/// Cierra la ventana grande y después hace algo, con el teclado ya en donde estaba: lo que haga puede llevárselo a otro sitio.
pub fn then(window: &mut Window, cx: &mut App, run: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.defer(cx, move |window, cx| {
        let mut back = None;
        layer(cx, |over, _| { over.close_sheet(); back = over.back.take(); });
        if let Some(back) = back { window.focus(&back, cx); }
        run(window, cx);
    });
}

/// Hay algo abierto encima: un menú, una pregunta o una ventana grande.
pub fn busy(cx: &App) -> bool { is_open(cx) || menu_open(cx) }

pub fn menu_open(cx: &App) -> bool { cx.try_global::<Layer>().is_some_and(|layer| layer.0.read(cx).menu.is_some()) }

pub fn is_open(cx: &App) -> bool { cx.try_global::<Layer>().is_some_and(|layer| { let over = layer.0.read(cx); !over.sheets.is_empty() || !over.questions.is_empty() }) }

/// Se pone una vez, encima de lo demás.
pub fn install(cx: &mut App) -> Entity<Over> {
    let over = cx.new(|_| Over::default());
    cx.set_global(Layer(over.clone()));
    over
}

// --- Lo que se ve ----------------------------------------------------------------------------

struct Told { text: SharedString, failed: bool, _gone: Task<()> }

struct Question { ask: Ask, at: Option<Point<Pixels>>, answer: oneshot::Sender<bool>, yes: FocusHandle, no: FocusHandle, trap: FocusHandle, before: Option<FocusHandle>, shown: bool }

struct Menu { label: SharedString, at: Point<Pixels>, width: f32, lines: Vec<Line>, stops: Vec<Option<FocusHandle>>, trap: FocusHandle, before: Option<FocusHandle>, shown: bool }

struct Opened { sheet: Sheet, view: AnyView, first: Option<FocusHandle>, trap: FocusHandle, before: Option<FocusHandle>, shown: bool }

#[derive(Default)]
pub struct Over {
    told: Option<Told>,
    questions: VecDeque<Question>,
    menu: Option<Menu>,
    sheets: Vec<Opened>,
    /// A dónde vuelve el teclado al cerrar algo: se hace al dibujar, que es cuando hay ventana.
    back: Option<FocusHandle>,
    /// El menú que se acaba de cerrar pulsando fuera: si se pulsó en su botón, no se vuelve a abrir.
    shut: Option<(SharedString, Instant)>,
}

/// Los avisos de fallo, por cómo empiezan.
fn fails(text: &str) -> bool {
    let text = text.trim_start().to_lowercase();
    ["no se pud", "no se pued", "no se ha podido", "error", "falló", "fallo", "imposible", "no hay conexión", "se perdió"].iter().any(|start| text.starts_with(start))
}

/// La letra por la que se busca una fila con el teclado, sin lo que lleve delante.
fn initial(label: &str) -> Option<char> { label.chars().find(|letter| letter.is_alphabetic()).and_then(|letter| letter.to_lowercase().next()) }

/// La siguiente fila que se puede elegir desde `at`, dando la vuelta.
fn next(stops: &[Option<FocusHandle>], at: Option<usize>, by: isize) -> Option<usize> {
    let count = stops.len() as isize;
    let from = at.map_or(if by > 0 { -1 } else { count }, |at| at as isize);
    (1..=count).map(|step| (from + by * step).rem_euclid(count) as usize).find(|at| stops[*at].is_some())
}

impl Over {
    fn close_sheet(&mut self) { if let Some(gone) = self.sheets.pop() { self.back = gone.before; } }
    fn close_menu(&mut self) { if let Some(gone) = self.menu.take() { self.back = gone.before; } }
    fn answer(&mut self, yes: bool, cx: &mut Context<Self>) { if let Some(done) = self.questions.pop_front() { self.back = done.before; let _ = done.answer.send(yes); } cx.notify(); }

    /// Lo que se acaba de abrir se queda con el teclado y se acuerda de quién lo tenía.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had = self.back.take();
        if let Some(back) = &had { window.focus(back, cx); }
        let before = had.or_else(|| window.focused(cx));
        for opened in self.sheets.iter_mut().filter(|opened| !opened.shown) { (opened.shown, opened.before) = (true, before.clone()); window.focus(opened.first.as_ref().unwrap_or(&opened.trap), cx); }
        if let Some(menu) = self.menu.as_mut().filter(|menu| !menu.shown) {
            menu.shown = true;
            if menu.before.is_none() { menu.before = before.clone(); }
            let chosen = menu.lines.iter().position(|line| matches!(line, Line::Item(Item { chosen: Some(true), off: None, .. })));
            window.focus(chosen.or_else(|| next(&menu.stops, None, 1)).and_then(|at| menu.stops[at].as_ref()).unwrap_or(&menu.trap), cx);
        }
        if let Some(question) = self.questions.front_mut().filter(|question| !question.shown) {
            (question.shown, question.before) = (true, before);
            window.focus(if question.ask.danger && question.ask.cancel.is_some() { &question.no } else { &question.yes }, cx);
        }
    }

    fn in_menu(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.menu else { return };
        let at = menu.stops.iter().position(|stop| stop.as_ref().is_some_and(|stop| stop.is_focused(window)));
        let to = match event.keystroke.key.as_str() {
            "escape" | "tab" => { self.close_menu(); cx.notify(); cx.stop_propagation(); return; }
            "down" => next(&menu.stops, at, 1),
            "up" => next(&menu.stops, at, -1),
            "home" => next(&menu.stops, None, 1),
            "end" => next(&menu.stops, None, -1),
            key if key.chars().count() == 1 && !event.keystroke.modifiers.modified() => {
                let wanted = key.chars().next();
                let from = at.map_or(0, |at| at + 1);
                (0..menu.lines.len()).map(|step| (from + step) % menu.lines.len()).find(|at| menu.stops[*at].is_some() && matches!(&menu.lines[*at], Line::Item(item) if initial(&item.label) == wanted))
            }
            _ => return,
        };
        if let Some(stop) = to.and_then(|to| menu.stops[to].as_ref()) { window.focus(stop, cx); }
        cx.stop_propagation();
    }

    fn menu(&self, menu: &Menu, tall: Pixels, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let rows = menu.lines.iter().zip(&menu.stops).enumerate().map(|(at, (line, stop))| match line {
            Line::Rule => rule(look).into_any_element(),
            Line::Heading(text) => crate::ui::heading(text.clone(), look).into_any_element(),
            Line::Item(item) => {
                let (run, ink) = (item.run.clone(), if item.danger { look.danger } else { look.text });
                let back = if item.danger { look.danger_tint.back } else { look.hover };
                let row = press(("fila", at), item.label.clone(), look).role(match item.chosen { Some(_) => Role::MenuItemCheckBox, None => Role::MenuItem })
                    .when_some(item.chosen, |row, on| row.aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })).when_some(stop.as_ref(), |row, stop| row.track_focus(stop))
                    .flex_none().w_full().min_h(u(36.)).px(u(10.)).py(u(5.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).line_height(relative(1.35)).text_color(ink)
                    .children(item.mark.map(|mark| icon(mark, 16.).text_color(if item.danger { look.danger } else { look.muted })))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(u(3.)).child(item.label.clone()).children(item.detail.as_ref().or(item.off.as_ref()).map(|detail| div().text_size(u(11.)).text_color(look.dim).child(detail.clone()))))
                    .children(item.keys.as_ref().map(|keys| div().flex_none().px(u(6.)).py(u(1.)).rounded(u(4.)).border_1().border_color(look.border).bg(look.inset).font_family(MONO).text_size(u(11.)).text_color(look.dim).child(keys.clone())))
                    .when(item.chosen == Some(true), |row| row.child(icon("check", 15.).text_color(look.accent_strong)));
                let idle = item.off.is_some();
                off(row, idle).when(!idle, |row| row.hover(move |row| row.bg(back)).on_click(cx.listener(move |over, _, window, cx| {
                    over.close_menu();
                    // Lo que hace puede abrir otra cosa encima: el foco vuelve antes a donde estaba.
                    if let Some(back) = over.back.take() { window.focus(&back, cx); }
                    cx.notify();
                    let run = run.clone();
                    window.defer(cx, move |window, cx| run(window, cx));
                }))).into_any_element()
            }
        }).collect::<Vec<_>>();
        let surface = floating(look).occlude().w(u(menu.width)).max_h(tall - px(16.)).gap(u(2.)).role_menu(&menu.label).overflow_y_scroll().on_key_down(cx.listener(Self::in_menu))
            .on_mouse_down_out(cx.listener(|over, _, _, cx| { over.shut = over.menu.as_ref().map(|menu| (menu.label.clone(), Instant::now())); over.close_menu(); cx.notify(); })).children(rows).focus_trap("menu-flotante", &menu.trap);
        anchored().position(menu.at).snap_to_window_with_margin(px(8.)).child(surface).into_any_element()
    }

    fn question(&self, question: &Question, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let (ask, near) = (&question.ask, question.at.is_some());
        let (pad, size) = if near { (16., 28.) } else { (24., 36.) };
        let text = div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).pt(px(1.))
            .child(div().text_size(u(if near { 13. } else { 16. })).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.35)).child(ask.title.clone()))
            .children(ask.message.as_ref().map(|text| div().text_size(u(13.)).line_height(relative(1.5)).text_color(look.muted).child(text.clone())))
            .children(ask.detail.as_ref().map(|text| div().font_family(MONO).text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child(text.clone())));
        let mark = div().flex_none().size(u(size)).flex().items_center().justify_center().rounded(u(if near { 10. } else { 16. })).map(|mark| if ask.danger { mark.bg(look.danger_tint.back).text_color(look.danger) } else { mark.bg(look.inset).text_color(look.muted) })
            .child(icon(if ask.danger { "alert" } else { "info" }, 18.));
        let act = |id: &'static str, label: SharedString, kind: Kind, focus: &FocusHandle| button(id, label, kind, look).track_focus(focus).h(u(34.)).px(u(14.)).text_size(u(13.));
        let foot = div().flex().flex_wrap().items_center().justify_end().gap(u(8.)).map(|foot| if near { foot.px(u(12.)).py(u(10.)) } else { foot.px(u(20.)).py(u(12.)) }).border_t_1().border_color(look.border).bg(look.surface).rounded_b(u(21.))
            .children(ask.cancel.as_ref().map(|label| act("cancelar", label.clone(), Kind::Plain, &question.no).on_click(cx.listener(|over, _, _, cx| over.answer(false, cx)))))
            .child(act("aceptar", ask.confirm.clone(), if ask.danger { Kind::Danger } else { Kind::Primary }, &question.yes).on_click(cx.listener(|over, _, _, cx| over.answer(true, cx))));
        let card = div().id("pregunta").role(Role::AlertDialog).aria_label(ask.title.clone()).occlude().flex().flex_col().w(u(if near { 360. } else { 420. })).rounded(u(22.)).border_1().border_color(look.floating).bg(look.elevated).shadow(shadow(look)).text_color(look.text)
            .on_key_down(cx.listener(|over, event: &KeyDownEvent, _, cx| if event.keystroke.key == "escape" { over.answer(false, cx); cx.stop_propagation(); }))
            .child(div().flex().items_start().gap(u(if near { 10. } else { 12. })).px(u(pad)).pt(u(pad)).pb(u(pad - 2.)).child(mark).child(text)).child(foot).focus_trap("pregunta", &question.trap);
        let veil = div().absolute().inset_0().occlude().on_mouse_down(MouseButton::Left, cx.listener(|over, _, _, cx| over.answer(false, cx)));
        match question.at {
            Some(at) => veil.child(anchored().position(at + point(px(0.), px(9.))).snap_to_window_with_margin(px(8.)).child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(card))).into_any_element(),
            None => veil.bg(scrim(look)).flex().items_center().justify_center().child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(card)).into_any_element(),
        }
    }

    fn sheet(&self, opened: &Opened, tall: Pixels, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let sheet = &opened.sheet;
        let head = sheet.title.as_ref().map(|title| div().flex_none().flex().items_center().justify_between().gap(u(16.)).px(u(20.)).py(u(16.)).border_b_1().border_color(look.border)
            .child(div().min_w_0().truncate().text_size(u(16.)).font_weight(FontWeight::SEMIBOLD).child(title.clone()))
            .child(icon_button("cerrar-ventana", "close", "Cerrar", 30., look).on_click(cx.listener(|over, _, _, cx| { over.close_sheet(); cx.notify(); }))));
        let card = div().id("ventana-grande").role(Role::Dialog).aria_label(sheet.label.clone()).occlude().flex().flex_col().w(u(sheet.width)).max_w_full().max_h(tall * if sheet.plain { 0.9 } else { 0.88 }).when_some(sheet.height, |card, height| card.h(u(height))).rounded(u(if sheet.plain { 16. } else if sheet.at.is_some() { 18. } else { 22. })).border_1().border_color(if sheet.plain { look.strong } else { look.floating }).bg(if sheet.plain { look.surface } else { look.elevated }).shadow(shadow(look)).text_color(look.text)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|over, event: &KeyDownEvent, _, cx| if event.keystroke.key == "escape" { over.close_sheet(); cx.notify(); cx.stop_propagation(); }))
            .children(head).child(div().flex_1().min_h_0().flex().flex_col().child(opened.view.clone())).focus_trap("ventana-grande", &opened.trap);
        let veil = div().absolute().inset_0().occlude();
        if let Some(at) = sheet.at {
            return veil.on_mouse_down(MouseButton::Left, cx.listener(|over, _, _, cx| { over.close_sheet(); cx.notify(); })).child(anchored().anchor(Anchor::TopRight).position(at).snap_to_window_with_margin(px(8.)).child(card)).into_any_element();
        }
        veil.p(u(24.)).flex().items_center().justify_center().bg(scrim(look)).on_mouse_down(MouseButton::Left, cx.listener(|over, _, _, cx| { over.close_sheet(); cx.notify(); })).child(card).into_any_element()
    }
}

/// El velo que apaga lo que hay detrás.
fn scrim(look: Look) -> Hsla { if look.dark { look.sidebar.opacity(0.72) } else { look.text.opacity(0.34) } }

/// Un menú con su nombre para los lectores de pantalla.
trait NamedMenu { fn role_menu(self, label: &SharedString) -> Stateful<Div>; }
impl NamedMenu for Div { fn role_menu(self, label: &SharedString) -> Stateful<Div> { self.id("menu").role(Role::Menu).aria_label(label.clone()) } }

impl Render for Over {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        self.settle(window, cx);
        // El tope de alto se mide sobre la ventana: lo que cuelga de un botón no tiene un padre con alto propio.
        let tall = window.viewport_size().height;
        let sheets: Vec<_> = self.sheets.iter().map(|opened| self.sheet(opened, tall, look, cx)).collect();
        let menu = self.menu.as_ref().map(|menu| self.menu(menu, tall, look, cx));
        let question = self.questions.front().map(|question| self.question(question, look, cx));
        let told = self.told.as_ref().map(|told| div().absolute().left_0().right_0().bottom(u(20.)).flex().justify_center().px(u(16.))
            .child(div().id("aviso-flotante").role(if told.failed { Role::Alert } else { Role::Status }).aria_label(told.text.clone()).flex().items_center().gap(u(10.)).max_w(u(560.)).pl(u(8.)).pr(u(14.)).py(u(8.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.elevated).shadow(shadow(look))
                .text_size(u(13.)).line_height(relative(1.35)).text_color(look.text)
                .child(div().flex_none().size(u(22.)).flex().items_center().justify_center().text_color(if told.failed { look.danger } else { look.accent_strong }).child(icon(if told.failed { "alert" } else { "check" }, 14.)))
                .child(div().min_w_0().child(told.text.clone()))));
        // Ctrl y la rueda valen en toda la ventana, y esto está siempre puesto.
        let zoom = crate::look::wheel();
        div().absolute().inset_0().child(zoom).child(div().absolute().inset_0().when(sheets.is_empty() && menu.is_none() && question.is_none() && told.is_none(), |over| over.invisible()).children(sheets).children(menu).children(question).children(told))
    }
}

/// Un botón que abre un menú debajo, con el ratón o con la flecha abajo. Volver a pulsarlo lo cierra.
pub fn drops(button: Pressable, label: impl Into<SharedString>, width: f32, lines: impl Fn(&mut Window, &mut App) -> Vec<Line> + 'static) -> Pressable {
    let (label, place) = (label.into(), Rc::new(Cell::new(Bounds::default())));
    let (seen, shown) = (place.clone(), Rc::new(move |window: &mut Window, cx: &mut App| {
        let lines = lines(window, cx);
        menu(label.clone(), place.get().bottom_left() + point(px(0.), px(6.)), width, lines, cx);
        cx.stop_propagation();
    }));
    let keys = shown.clone();
    button.relative().child(canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {}).absolute().inset_0())
        .on_key_down(move |event, window, cx| if event.keystroke.key == "down" && !event.keystroke.modifiers.modified() { keys(window, cx); })
        .on_click(move |_, window, cx| shown(window, cx))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn failures_are_told_apart_by_how_they_start() {
        assert_eq!(["No se pudo guardar", "  Error: sin permiso", "Fallo de red", "Chat cerrado", "Guardado sin error"].map(fails), [true, true, true, false, false]);
    }

    #[gpui_kit::test]
    fn the_arrows_skip_what_cannot_be_chosen_and_go_round(cx: &mut TestAppContext) {
        let stops: Vec<Option<FocusHandle>> = cx.update(|cx| [true, false, true, false].map(|on| on.then(|| cx.focus_handle())).into());
        assert_eq!([(None, 1), (Some(0), 1), (Some(2), 1), (None, -1), (Some(0), -1)].map(|(at, by)| next(&stops, at, by)), [Some(0), Some(2), Some(0), Some(2), Some(2)]);
        assert_eq!(next(&[None, None], None, 1), None);
        assert_eq!([initial("  «Abrir»"), initial("123")], [Some('a'), None]);
    }
}
