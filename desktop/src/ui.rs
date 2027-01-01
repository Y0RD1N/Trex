//! Las piezas sueltas de la interfaz: medidas, botones, menús y etiquetas. Lo que se ve es de `src/styles.css`; el foco del
//! teclado, los nombres para lectores de pantalla y las ayudas al pasar el ratón salen de aquí para que no falten en ningún sitio.
use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui_kit::base::{ObservedElement, Selectable, TestSupportExt as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::look::{icon, Icon, Look};
use crate::over;

/// El tamaño de letra de referencia: con él, un `u(1.)` es un píxel del diseño. El zoom de la interfaz lo cambia todo a la vez.
pub const BASE: f32 = 14.;

/// Una medida del diseño, en los píxeles de las hojas de estilo.
pub fn u(size: f32) -> Rems { rems(size / BASE) }

pub type Pressable = ObservedElement<Stateful<Div>>;

/// Lo que comparten todos los botones: nombre, foco con el teclado y puntero.
pub fn press(id: impl Into<ElementId>, label: impl Into<SharedString>, look: Look) -> Pressable {
    div().id(id).test_support().role(Role::Button).aria_label(label).focusable().tab_stop(true).flex().items_center().flex_none().cursor_pointer()
        .border_1().border_color(transparent_black()).focus_visible(move |style| style.border_color(look.accent_strong))
}

/// Ayuda al pasar el ratón.
pub fn tip(element: Pressable, text: impl Into<SharedString>) -> Pressable { hint(element, text) }

/// Lo mismo, para algo que no se pulsa.
pub fn hint<E: StatefulInteractiveElement>(element: E, text: impl Into<SharedString>) -> E {
    let text = text.into();
    element.tooltip(move |window, cx| if late(cx) { cx.new(|_| Hush).into() } else { Tooltip::new(text.clone()).build(window, cx) }).tooltip_show_delay(Duration::from_millis(450))
}

thread_local! { static PRESSED: Cell<Option<Instant>> = const { Cell::new(None) }; }

/// Se ha pulsado el ratón en la ventana, donde sea.
pub fn pressed() { PRESSED.set(Some(Instant::now())); }

/// La ayuda estaba de camino cuando se pulsó, o hay un menú abierto: llegaría tarde y taparía lo que se acaba de abrir.
fn late(cx: &App) -> bool { over::menu_open(cx) || PRESSED.get().is_some_and(|at| at.elapsed() < Duration::from_secs(1)) }

/// La ayuda que llega tarde: no se ve.
struct Hush;

impl Render for Hush { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { Empty } }

/// Ayuda al pasar el ratón, salvo mientras está abierto lo que abre: taparía el menú.
pub fn tip_closed(element: Pressable, text: impl Into<SharedString>, open: bool) -> Pressable { if open { element } else { tip(element, text) } }

/// Un icono que se puede pulsar, con su nombre como ayuda.
pub fn icon_button(id: impl Into<ElementId>, name: &str, label: impl Into<SharedString>, size: f32, look: Look) -> Pressable {
    let label = label.into();
    tip(press(id, label.clone(), look), label).justify_center().size(u(size)).rounded(u(if size > 28. { 12. } else { 8. })).text_color(look.muted)
        .hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon(name, if size > 28. { 16. } else { 14. }))
}

/// Copia un texto y lo dice un momento con una marca.
pub fn copy_button(id: impl Into<ElementId>, text: SharedString, label: &'static str, size: f32, look: Look, window: &mut Window, cx: &mut App) -> Pressable {
    let id = id.into();
    let copied = window.use_keyed_state(id.clone(), cx, |_, _| false);
    let done = *copied.read(cx);
    icon_button(id, if done { "check" } else { "copy" }, if done { "Copiado" } else { label }, size, look).text_color(if done { look.ok } else { look.dim }).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        copied.update(cx, |copied, cx| {
            *copied = true;
            cx.notify();
            cx.spawn(async move |copied, cx| {
                cx.background_executor().timer(Duration::from_millis(1600)).await;
                let _ = copied.update(cx, |copied, cx| { *copied = false; cx.notify(); });
            }).detach();
        });
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind { Plain, Primary, Ghost, Danger }

/// Un botón con texto, como `.btn` y `.btn-small`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Kind, look: Look) -> Pressable {
    let label = label.into();
    let (back, ink, edge, over) = match kind {
        Kind::Plain => (look.surface, look.text, look.border, look.inset),
        Kind::Primary => (look.text, look.app, look.text, look.text.opacity(0.86)),
        Kind::Ghost => (transparent_black(), look.muted, transparent_black(), look.hover),
        Kind::Danger => (look.danger_solid, white(), look.danger_solid, look.danger_solid.opacity(0.88)),
    };
    press(id, label.clone(), look).justify_center().gap(u(6.)).min_h(u(28.)).px(u(10.)).rounded(u(12.)).border_color(edge).bg(back).text_color(ink)
        .text_size(u(12.)).font_weight(FontWeight::MEDIUM).hover(move |button| button.bg(over)).child(div().min_w_0().child(label))
}

/// Un control apagado: se ve, pero no responde.
pub fn off(element: Pressable, off: bool) -> Pressable { element.when(off, |element| element.opacity(0.45).cursor_default().tab_stop(false).aria_description("No disponible")) }

/// Lo que abre un menú. [`Popover`](gpui_kit::component::popover::Popover) le dice si está abierto.
#[derive(IntoElement)]
pub struct Opener { base: Pressable, open: bool, look: Look }

impl Opener { pub fn new(base: Pressable, look: Look) -> Self { Self { base, open: false, look } } }

impl Selectable for Opener {
    fn selected(mut self, selected: bool) -> Self { self.open = selected; self }
    fn is_selected(&self) -> bool { self.open }
}

impl RenderOnce for Opener {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (look, open) = (self.look, self.open);
        self.base.aria_expanded(open).when(open, |button| button.bg(look.inset).text_color(look.text))
    }
}

/// El cuerpo de un menú que flota.
pub fn floating(look: Look) -> Div {
    div().flex().flex_col().p(u(8.)).rounded(u(18.)).border_1().border_color(look.floating).bg(look.elevated).shadow(shadow(look)).text_color(look.text).text_size(u(13.))
}

/// La sombra de lo que flota.
pub fn shadow(look: Look) -> Vec<BoxShadow> {
    let ink = |alpha: f32| if look.dark { black().opacity(alpha) } else { look.text.opacity(alpha * 0.28) };
    vec![BoxShadow { color: ink(0.7), offset: point(px(0.), px(14.)), blur_radius: px(32.), spread_radius: px(-12.), inset: false },
        BoxShadow { color: ink(0.32), offset: point(px(0.), px(2.)), blur_radius: px(6.), spread_radius: px(0.), inset: false }]
}

/// La sombra corta de los paneles.
pub fn low_shadow(look: Look) -> Vec<BoxShadow> {
    vec![BoxShadow { color: if look.dark { black().opacity(0.32) } else { look.text.opacity(0.06) }, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), inset: false }]
}

/// Una fila de un menú: su icono, su nombre y lo que se le añada detrás.
pub fn entry(id: impl Into<ElementId>, mark: Option<&str>, label: impl Into<SharedString>, look: Look) -> Pressable {
    let label = label.into();
    press(id, label.clone(), look).role(Role::MenuItem).w_full().min_h(u(37.)).px(u(10.)).py(u(7.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).line_height(relative(1.35)).text_color(look.text)
        .hover(move |entry| entry.bg(look.hover)).children(mark.map(|mark| icon(mark, 16.).text_color(look.muted))).child(div().min_w_0().child(label))
}

/// Una fila que se elige entre varias. Con `chosen` lleva la marca de la que está puesta y con `detail`, su explicación.
pub fn option(id: impl Into<ElementId>, mark: Option<Icon>, label: impl Into<SharedString>, detail: Option<SharedString>, chosen: bool, look: Look) -> Pressable {
    let label = label.into();
    press(id, label.clone(), look).role(Role::MenuItemRadio).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False })
        .w_full().min_h(u(37.)).px(u(10.)).py(u(7.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).line_height(relative(1.35)).text_color(look.text)
        .when(chosen, |option| option.bg(look.accent.opacity(0.12))).hover(move |option| option.bg(look.hover)).children(mark)
        .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).child(label).when_some(detail, |text, detail| text.child(div().text_size(u(12.)).font_weight(FontWeight::NORMAL).line_height(relative(1.4)).opacity(0.75).child(detail))))
        .when(chosen, |option| option.child(icon("check", 15.).text_color(look.accent_strong)))
}

/// El valor de una fila de un menú y la flecha de que lleva a otra página.
pub fn leads(value: impl Into<SharedString>, look: Look) -> Div {
    div().flex_1().min_w_0().flex().items_center().justify_end().gap(u(8.)).text_color(look.muted).text_size(u(12.)).font_weight(FontWeight::NORMAL).child(div().min_w_0().truncate().child(value.into())).child(icon("chevron", 13.))
}

/// La cabecera de un menú: volver, si es una página de otro, su título, lo que se le añada y cerrar.
pub fn menu_head(title: &'static str, back: Option<Pressable>, more: Vec<AnyElement>, close: Pressable, look: Look) -> Div {
    div().flex().items_center().min_h(u(41.)).gap(u(2.)).pr(px(1.)).pl(u(if back.is_some() { 0. } else { 9. })).children(back)
        .child(div().flex_1().min_w_0().truncate().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(title)).children(more).child(close)
}

/// El interruptor de una opción que se enciende y se apaga. Quien lo lleva dice cómo está.
pub fn switch(on: bool, look: Look) -> Div {
    div().flex_none().w(u(30.)).h(u(18.)).p(px(2.)).flex().items_center().when(on, |rail| rail.justify_end()).rounded_full().border_1().border_color(if on { look.text } else { look.strong }).bg(if on { look.text } else { look.inset })
        .child(div().size(u(12.)).rounded_full().bg(if on { look.app } else { look.muted }))
}

/// Una opción de un [`select`].
#[derive(Clone)]
pub struct Choice { pub value: SharedString, pub label: SharedString, pub detail: Option<SharedString>, pub mark: Option<&'static str>, pub group: Option<SharedString>, pub off: bool }

impl Choice {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self { Self { value: value.into(), label: label.into(), detail: None, mark: None, group: None, off: false } }
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self { self.detail = Some(text.into()); self }
    pub fn mark(mut self, name: &'static str) -> Self { self.mark = Some(name); self }
    pub fn group(mut self, name: impl Into<SharedString>) -> Self { self.group = Some(name.into()); self }
    pub fn off(mut self, off: bool) -> Self { self.off = off; self }
}

/// Un selector: el campo con lo elegido y su lista. `width` es el del campo, o 0 para que ocupe todo el ancho; la lista no baja de 240.
pub fn select(id: impl Into<SharedString>, label: impl Into<SharedString>, choices: Vec<Choice>, value: &str, width: f32, look: Look, choose: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let (id, label): (SharedString, SharedString) = (id.into(), label.into());
    let trigger = picked(id.clone(), &label, &choices, value, look).map(|field| if width > 0. { field.w(u(width)).h(u(32.)) } else { field.w_full().h(u(38.)) });
    picker(id, label, choices, value, width, trigger, look, choose)
}

/// El campo de un [`select`], con lo elegido. Le falta su tamaño.
pub fn picked(id: SharedString, label: &str, choices: &[Choice], value: &str, look: Look) -> Pressable {
    let chosen = choices.iter().find(|choice| choice.value == value);
    press(id, format!("{label}: {}", chosen.map_or("sin elegir", |choice| &choice.label)), look).px(u(10.)).gap(u(8.)).rounded(u(12.)).border_color(look.border).bg(look.surface).text_size(u(13.)).hover(move |field| field.border_color(look.strong))
        .children(chosen.and_then(|choice| choice.mark).map(|mark| icon(mark, 16.).text_color(look.muted)))
        .child(div().flex_1().min_w_0().truncate().when(chosen.is_none(), |text| text.text_color(look.dim)).child(chosen.map_or_else(|| "Elegir…".into(), |choice| choice.label.clone())))
        .child(icon("chevron", 14.).text_color(look.dim).with_transformation(Transformation::rotate(percentage(0.25))))
}

/// La lista de un [`select`] con otro aspecto: `trigger` es lo que la abre.
#[allow(clippy::too_many_arguments)]
pub fn picker(id: impl Into<SharedString>, label: impl Into<SharedString>, choices: Vec<Choice>, value: &str, width: f32, trigger: Pressable, look: Look, choose: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let (id, label, value, choose) = (id.into(), label.into(), SharedString::from(value.to_string()), std::rc::Rc::new(choose));
    let measured = id.clone();
    let trigger = if width > 0. { trigger } else { trigger.relative().child(canvas(move |bounds, _, cx| { cx.default_global::<Wide>().0.insert(measured.clone(), bounds.size.width); }, |_, _, _, _| {}).absolute().inset_0()) };
    Popover::new(SharedString::from(format!("lista-{id}"))).anchor(Anchor::TopLeft).appearance(false).trigger(Opener::new(trigger, look)).content(move |_, window, cx| {
        let mut stops = stops(&id, &choices, &value, window, cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut group = None;
        for (at, choice) in choices.iter().enumerate() {
            if choice.group.is_some() && choice.group != group { group.clone_from(&choice.group); if at > 0 { rows.push(rule(look).into_any_element()); } rows.extend(choice.group.clone().map(|name| heading(name, look).into_any_element())); }
            let (picked, choose) = (choice.value.clone(), choose.clone());
            let row = option(SharedString::from(format!("{id}-{}", choice.value)), choice.mark.map(|mark| icon(mark, 16.).text_color(look.muted)), choice.label.clone(), choice.detail.clone(), choice.value == value, look).track_focus(&stops.all[at]);
            stops.rows.push(rows.len());
            rows.push(off(row, choice.off).when(!choice.off, |row| row.on_click(cx.listener(move |list, _, window, cx| { list.dismiss(window, cx); choose(picked.clone(), window, cx); }))).into_any_element());
        }
        if let Some(at) = stops.first.take() { stops.scroll.scroll_to_item(stops.rows[at]); }
        floating(look).id(SharedString::from(format!("opciones-{id}"))).role(Role::Menu).aria_label(label.clone()).map(|list| match cx.try_global::<Wide>().and_then(|wide| wide.0.get(&id)).filter(|_| width <= 0.) { Some(wide) => list.w(*wide).min_w(u(240.)), None => list.w(u(width.max(240.))) })
            .max_h(u(380.)).overflow_y_scroll().track_scroll(&stops.scroll).gap(u(2.)).on_key_down(move |event, window, cx| stops.go(event, window, cx)).children(rows)
    })
}

/// Lo que mide el campo de cada [`select`] que ocupa todo el ancho: su lista mide lo mismo.
#[derive(Default)]
struct Wide(std::collections::HashMap<SharedString, Pixels>);
impl Global for Wide {}

/// Las opciones de un [`select`] por las que se pasa con las flechas. `rows`: en qué fila está cada una. `first`: la que se enfoca al
/// abrir la lista, solo esa vez.
struct Stops { all: Vec<FocusHandle>, off: Vec<bool>, rows: Vec<usize>, scroll: ScrollHandle, first: Option<usize> }

/// Al abrirse la lista, el foco va a la opción elegida o, si no la hay, a la primera.
fn stops(id: &str, choices: &[Choice], value: &str, window: &mut Window, cx: &mut App) -> Stops {
    let off: Vec<bool> = choices.iter().map(|choice| choice.off).collect();
    let mut first = None;
    // Solo existe mientras la lista está abierta: se crea al abrirla.
    let kept = window.use_keyed_state(SharedString::from(format!("paradas-{id}")), cx, |window, cx: &mut Context<(Vec<FocusHandle>, ScrollHandle)>| {
        let all: Vec<FocusHandle> = choices.iter().map(|_| cx.focus_handle().tab_stop(true)).collect();
        first = choices.iter().position(|choice| choice.value == value && !choice.off).or_else(|| off.iter().position(|off| !off));
        if let Some(to) = first.map(|at| all[at].clone()) { window.defer(cx, move |window, cx| window.focus(&to, cx)); }
        (all, ScrollHandle::new())
    });
    let (all, scroll) = kept.update(cx, |(all, scroll), cx| { while all.len() < choices.len() { all.push(cx.focus_handle().tab_stop(true)); } (all.clone(), scroll.clone()) });
    Stops { all, off, rows: Vec::new(), scroll, first }
}

impl Stops {
    /// Las flechas dan la vuelta a la lista; con Inicio y Fin se va a sus extremos.
    fn go(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
        let open: Vec<usize> = (0..self.off.len()).filter(|at| !self.off[*at]).collect();
        let here = open.iter().position(|at| self.all[*at].is_focused(window));
        let (Some(last), to) = (open.len().checked_sub(1), event.keystroke.key.as_str()) else { return };
        let to = match to { "down" => here.map_or(0, |at| if at == last { 0 } else { at + 1 }), "up" => here.map_or(last, |at| if at == 0 { last } else { at - 1 }), "home" => 0, "end" => last, _ => return };
        window.focus(&self.all[open[to]], cx);
        self.scroll.scroll_to_item(self.rows[open[to]]);
        cx.stop_propagation();
    }
}

/// Un campo de una línea con su borde. Para uno de varias, el mismo borde con `Textarea`.
pub fn field(state: &Entity<InputState>, label: impl Into<SharedString>, look: Look, window: &Window, cx: &App) -> Div {
    let here = state.focus_handle(cx).contains_focused(window, cx);
    div().w_full().min_h(u(32.)).px(u(10.)).flex().items_center().gap(u(8.)).rounded(u(12.)).border_1().border_color(if here { look.accent_strong } else { look.border }).bg(look.surface)
        .when(here, |field| field.shadow(vec![BoxShadow { color: look.accent.opacity(0.14), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(3.), inset: false }])).hover(move |field| if here { field } else { field.border_color(look.strong) })
        .child(div().flex_1().min_w_0().child(Input::new(state).appearance(false).bordered(false).p_0().h(u(28.)).text_size(u(13.)).aria_label(label.into())))
}

/// Con las flechas se recorre un menú; el resto de las teclas siguen su camino.
pub fn arrows(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    match event.keystroke.key.as_str() { "down" => window.focus_next(cx), "up" => window.focus_prev(cx), _ => return }
    cx.stop_propagation();
}

/// El rótulo de un grupo de opciones.
pub fn heading(text: impl Into<SharedString>, look: Look) -> Div {
    div().px(u(10.)).pt(u(6.)).pb(u(4.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.dim).child(text.into())
}

/// La línea que separa dos grupos.
pub fn rule(look: Look) -> Div { div().h(px(1.)).mx(u(6.)).my(u(4.)).flex_none().bg(look.border) }

/// Cuántos dibujos tiene el arañazo y cuánto dura cada uno. A diez por segundo se ve igual que en la app web y no obliga a
/// repintar la ventana en cada fotograma mientras alguien trabaja.
const FRAMES: usize = 9;
const FRAME: Duration = Duration::from_millis(100);

/// El arañazo de Trex: lo que está en marcha. Quieto si se pidió menos movimiento.
pub fn scratch(id: impl Into<ElementId>, size: f32, color: Hsla, window: &mut Window, cx: &mut App) -> Svg {
    let drawn = |frame: usize| svg().path(format!("trex/scratch-{frame}.svg")).size(u(size)).flex_none().text_color(color);
    if cx.reduce_motion() { return drawn(0); }
    let beat = window.use_keyed_state(id.into(), cx, |_, cx: &mut Context<usize>| {
        cx.spawn(async move |beat, cx| loop {
            cx.background_executor().timer(FRAME).await;
            if beat.update(cx, |beat, cx| { *beat = (*beat + 1) % FRAMES; cx.notify(); }).is_err() { return; }
        }).detach();
        0
    });
    drawn(*beat.read(cx))
}

/// Cuántas quintas partes de segundo lleva la ventana: lo que se mueve despacio va a saltos y a la vez, para no repintar en cada fotograma.
pub fn beat(window: &mut Window, cx: &mut App) -> usize {
    let beat = window.use_keyed_state("pulso", cx, |_, cx: &mut Context<usize>| {
        cx.spawn(async move |beat, cx| loop {
            cx.background_executor().timer(FRAME * 2).await;
            if beat.update(cx, |beat, cx| { *beat = beat.wrapping_add(1); cx.notify(); }).is_err() { return; }
        }).detach();
        0
    });
    *beat.read(cx)
}

/// El giro de la flecha de lo que se despliega.
pub fn chevron(open: bool, size: f32, color: Hsla) -> Icon {
    icon("chevron", size).text_color(color).when(open, |mark| mark.with_transformation(Transformation::rotate(percentage(0.25))))
}
