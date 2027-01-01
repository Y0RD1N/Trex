//! Las piezas con las que se escriben las páginas de Ajustes. Las medidas son de `src/components/SettingsPanel.css`.
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::draft::Draft;
use crate::look::{icon, Icon, Look, Tint, MONO};
use crate::theme::{Rgb, Surfaces};
use crate::ui::{button, chevron, field, off, picked, picker, press, tip, u, Choice, Kind, Pressable, BASE};

/// La superficie que junta varias filas. Las filas ya llevan su altura y su línea: ver [`rows`].
pub fn surface(look: Look) -> Div { div().min_w_0().flex().flex_col().px(u(20.)).py(px(3.)).rounded(u(16.)).border_1().border_color(look.edge).bg(look.surface) }

/// Una superficie con aire, para un bloque con su título.
pub fn block(look: Look) -> Div { surface(look).py(u(18.)).gap(u(12.)) }

/// Varias filas en una superficie, separadas por una línea.
pub fn rows(rows: impl IntoIterator<Item = AnyElement>, look: Look) -> Div {
    surface(look).children(rows.into_iter().enumerate().map(|(at, row)| div().min_w_0().when(at > 0, |row| row.border_t_1().border_color(look.edge)).child(row)))
}

/// El título de un grupo de la página.
pub fn title(text: impl Into<SharedString>, look: Look) -> Div { div().mb(u(-12.)).ml(u(3.)).text_size(u(16.)).font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(text.into()) }

/// El título de un bloque, con su explicación y lo que se le añada a la derecha.
pub fn head(text: impl Into<SharedString>, info: Option<&'static str>, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let text = text.into();
    let (mark, more) = explain(&text, info, look, window, cx);
    div().w_full().flex().flex_wrap().items_center().gap(u(8.)).child(div().flex_1().min_w_0().flex().items_center().gap(u(8.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(look.text).child(text).children(mark)).children(more)
}

/// Una explicación suelta, en pequeño.
pub fn note(text: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(12.)).line_height(relative(1.6)).text_color(look.dim).child(text.into()) }

/// El icono de información y, si se pulsó, lo que explica. La ayuda también sale al pasar el ratón.
pub fn explain(of: &SharedString, info: Option<&'static str>, look: Look, window: &mut Window, cx: &mut App) -> (Option<Pressable>, Option<Div>) {
    let Some(text) = info else { return (None, None) };
    let id = SharedString::from(format!("info-{of}"));
    let open = window.use_keyed_state(id.clone(), cx, |_, _| false);
    let shown = *open.read(cx);
    let mark = press(id, "Más información", look).aria_expanded(shown).justify_center().size(u(20.)).rounded_full().text_color(if shown { look.accent_strong } else { look.dim }).hover(move |mark| mark.bg(look.hover).text_color(look.accent_strong)).child(icon("info", 14.))
        .on_click(move |_, _, cx| { open.update(cx, |open, cx| { *open = !*open; cx.notify(); }); cx.stop_propagation(); });
    let more = shown.then(|| div().flex_none().w_full().my(u(4.)).px(u(12.)).py(u(10.)).rounded(u(12.)).bg(look.inset).text_size(u(13.)).font_weight(FontWeight::NORMAL).line_height(relative(1.5)).text_color(look.muted).child(text));
    (Some(if shown { mark } else { tip(mark, text) }), more)
}

/// Cómo se llama un ajuste: el nombre, una pista corta y la explicación, si la necesita.
#[derive(Clone, Default)]
pub struct Name { label: SharedString, hint: Option<SharedString>, info: Option<&'static str> }

impl Name {
    pub fn new(label: impl Into<SharedString>) -> Self { Self { label: label.into(), ..Self::default() } }
    pub fn hint(mut self, text: impl Into<SharedString>) -> Self { self.hint = Some(text.into()); self }
    pub fn info(mut self, text: &'static str) -> Self { self.info = Some(text); self }
}

impl From<&'static str> for Name { fn from(label: &'static str) -> Self { Self::new(label) } }

fn named(name: &Name, look: Look, window: &mut Window, cx: &mut App) -> (Div, Option<Div>) {
    let (mark, more) = explain(&name.label, name.info, look, window, cx);
    // La pista va al lado y, si no cabe, debajo.
    let text = div().flex_1().min_w_0().flex().flex_wrap().items_center().gap_x(u(8.))
        .child(div().min_w_0().text_size(u(13.)).line_height(relative(1.5)).text_color(look.text).child(name.label.clone()))
        .children(name.hint.clone().map(|hint| div().min_w_0().text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child(hint))).children(mark);
    (text, more)
}

/// Una fila: el nombre a la izquierda y el control a la derecha.
pub fn row(name: impl Into<Name>, control: impl IntoElement, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let (text, more) = named(&name.into(), look, window, cx);
    div().min_w_0().min_h(u(56.)).py(u(12.)).flex().flex_col().justify_center()
        .child(div().flex().items_center().gap(u(20.)).child(text).child(div().flex_none().max_w(relative(0.6)).flex().justify_end().child(control))).children(more)
}

/// Una fila con el control debajo y a todo lo ancho.
pub fn stacked(name: impl Into<Name>, control: impl IntoElement, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let (text, more) = named(&name.into(), look, window, cx);
    div().min_w_0().py(u(10.)).flex().flex_col().gap(u(8.)).child(div().flex().child(text)).children(more).child(control)
}

/// El interruptor de los Ajustes, más grande y con el acento: el de `ui` es el de los menús.
pub fn switch(on: bool, look: Look) -> Div {
    div().flex_none().w(u(38.)).h(u(22.)).p(u(3.)).flex().items_center().when(on, |rail| rail.justify_end()).rounded_full().bg(if on { look.accent_strong } else { look.dim.opacity(0.45) })
        .child(div().size(u(16.)).rounded_full().bg(if on { look.app } else { look.surface }))
}

/// Una fila con su interruptor. Se pulsa entera.
pub fn toggle(id: impl Into<ElementId>, name: impl Into<Name>, on: bool, look: Look, window: &mut Window, cx: &mut App, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Div { switched(id, name.into(), on, 52., look, window, cx, change) }

#[allow(clippy::too_many_arguments)]
fn switched(id: impl Into<ElementId>, name: Name, on: bool, high: f32, look: Look, window: &mut Window, cx: &mut App, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Div {
    let (text, more) = named(&name, look, window, cx);
    div().min_w_0().flex().flex_col().child(press(id, name.label.clone(), look).role(Role::Switch).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })
        .w_full().min_h(u(high)).py(u(8.)).gap(u(20.)).rounded(u(8.)).child(text).child(switch(on, look)).on_click(move |_, window, cx| change(!on, window, cx))).children(more)
}

/// El interruptor de un ajuste que es sí o no, sin más: lo lee y lo cambia en el borrador.
pub fn flag(setting: &'static str, name: impl Into<Name>, draft: &Entity<Draft>, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let (on, draft) = (draft.read(cx).flag(setting), draft.clone());
    toggle(setting, name, on, look, window, cx, move |on, _, cx| draft.update(cx, |draft, cx| draft.set(setting, on, cx)))
}

/// El mismo interruptor en una fila más baja, para donde no hay tarjeta o solo hay interruptores.
pub fn slim(setting: &'static str, name: impl Into<Name>, draft: &Entity<Draft>, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let (on, draft) = (draft.read(cx).flag(setting), draft.clone());
    switched(setting, name.into(), on, 46., look, window, cx, move |on, _, cx| draft.update(cx, |draft, cx| draft.set(setting, on, cx)))
}

/// Un selector con el alto de los campos de los Ajustes.
pub fn select(id: &'static str, label: &'static str, choices: Vec<Choice>, value: &str, width: f32, look: Look, choose: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let field = picked(id.into(), label, &choices, value, look).w(u(width)).h(u(38.));
    picker(id, label, choices, value, width, field, look, choose)
}

/// El selector de un ajuste que es una entre varias opciones.
pub fn pick(setting: &'static str, label: &'static str, choices: Vec<Choice>, width: f32, draft: &Entity<Draft>, look: Look, cx: &App) -> impl IntoElement {
    let (value, draft) = (draft.read(cx).text(setting).to_string(), draft.clone());
    select(setting, label, choices, &value, width, look, move |value, _, cx| draft.update(cx, |draft, cx| draft.set(setting, value.to_string(), cx)))
}

/// Un número que sube y baja de uno en uno.
#[allow(clippy::too_many_arguments)]
pub fn stepper(id: &'static str, label: &'static str, value: f64, unit: &'static str, (least, most, step): (f64, f64, f64), look: Look, change: impl Fn(f64, &mut Window, &mut App) + 'static) -> Div {
    let change = Rc::new(change);
    let side = |mark: &'static str, verb: &str, to: f64, idle: bool| {
        let change = change.clone();
        let button = press(SharedString::from(format!("{id}-{mark}")), format!("{verb} {label}"), look).justify_center().size(u(30.)).rounded(u(12.)).text_color(look.muted).child(icon(mark, 14.));
        off(button, idle).when(!idle, |button| button.hover(move |button| button.bg(look.hover).text_color(look.text)).on_click(move |_, window, cx| change(to, window, cx)))
    };
    div().flex().items_center().h(u(38.)).p(u(4.)).rounded(u(18.)).border_1().border_color(look.edge).bg(look.fill)
        .child(side("minus", "Reducir", (value - step).max(least), value <= least))
        .child(div().id(id).role(Role::Status).aria_label(format!("{label}: {value} {unit}")).min_w(u(62.)).flex().justify_center().gap(u(4.)).font_family(MONO).text_size(u(12.)).child(value.to_string()).child(div().text_color(look.dim).child(unit)))
        .child(side("plus", "Aumentar", (value + step).min(most), value >= most))
}

/// Las opciones que se ven todas a la vez y de las que se elige una. Las flechas pasan a la de al lado.
pub fn segments(id: &'static str, label: &'static str, options: Vec<Choice>, value: &str, look: Look, choose: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let choose = Rc::new(choose);
    let at = options.iter().position(|option| option.value.as_ref() == value);
    let values: Vec<SharedString> = options.iter().map(|option| option.value.clone()).collect();
    let picked = choose.clone();
    div().id(id).role(Role::RadioGroup).aria_label(label).flex().flex_wrap().gap(u(3.)).p(u(3.)).rounded(u(10.)).border_1().border_color(look.edge).bg(look.app)
        .on_key_down(move |event, window, cx| {
            let by = match event.keystroke.key.as_str() { "right" | "down" => 1, "left" | "up" => values.len() - 1, _ => return };
            picked(values[at.map_or(0, |at| (at + by) % values.len())].clone(), window, cx);
            cx.stop_propagation();
        })
        .children(options.into_iter().map(|option| {
            let (chosen, choose, to) = (option.value.as_ref() == value, choose.clone(), option.value.clone());
            press(SharedString::from(format!("{id}-{}", option.value)), option.label.clone(), look).role(Role::RadioButton).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False })
                .gap(u(6.)).px(u(10.)).py(u(5.)).rounded(u(7.)).text_size(u(13.)).text_color(if chosen { look.text } else { look.muted }).when(chosen, |option| option.bg(look.chosen)).when(!chosen, |option| option.hover(move |option| option.bg(look.hover)))
                .children(option.mark.map(|mark| icon(mark, 15.).text_color(if chosen { look.accent_strong } else { look.muted }))).child(option.label.clone()).on_click(move |_, window, cx| choose(to.clone(), window, cx))
        }))
}

/// Lo que solo hace falta a veces, plegado bajo una flecha.
pub fn folded(id: &'static str, label: &'static str, content: impl FnOnce(&mut Window, &mut App) -> AnyElement, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let open = window.use_keyed_state(id, cx, |_, _| false);
    let shown = *open.read(cx);
    div().min_w_0().flex().flex_col()
        .child(press(id, label, look).aria_expanded(shown).mt(u(12.)).ml(u(-8.)).gap(u(6.)).min_h(u(32.)).px(u(8.)).rounded(u(12.)).text_size(u(11.)).text_color(look.muted).hover(move |head| head.text_color(look.text)).child(chevron(shown, 13., look.dim)).child(label).on_click(move |_, _, cx| open.update(cx, |open, cx| { *open = !*open; cx.notify(); })))
        .when(shown, |fold| fold.child(div().pt(u(20.)).px(u(4.)).pb(u(4.)).child(content(window, cx))))
}

/// Un botón de una página: más alto que los de los menús.
pub fn action(id: impl Into<ElementId>, mark: Option<&'static str>, label: impl Into<SharedString>, kind: Kind, look: Look) -> Pressable {
    let label = label.into();
    let base = button(id, label, kind, look).min_h(u(32.)).px(u(11.)).py(u(6.)).text_size(u(13.));
    match mark { Some(mark) => base.child(icon(mark, 14.)).flex_row_reverse(), None => base }
}

/// Un botón de quitar algo, que se pone rojo al pasar por encima. Con `text` lo dice; sin él, es solo la papelera.
pub fn bin(id: impl Into<ElementId>, label: impl Into<SharedString>, text: bool, look: Look) -> Pressable {
    let label = label.into();
    let base = press(id, label.clone(), look).justify_center().rounded(u(12.)).text_color(look.muted).hover(move |button| if text { button.text_color(look.danger).border_color(look.danger_tint.edge).bg(look.danger_tint.back) } else { button.text_color(look.danger).bg(look.hover) }).child(icon("trash", 14.));
    if text { base.min_h(u(32.)).px(u(11.)).py(u(6.)).gap(u(6.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).child(label) } else { tip(base.size(u(28.)).rounded(u(8.)), label) }
}

/// Cómo está algo, en una pastilla. `ready` es que se puede usar.
pub fn badge(id: impl Into<ElementId>, text: impl Into<SharedString>, ready: bool, look: Look) -> Stateful<Div> {
    div().id(id).role(Role::Status).flex_none().px(u(10.)).py(u(5.)).rounded(u(12.)).text_size(u(11.)).text_color(if ready { look.accent_strong } else { look.muted }).bg(if ready { look.chosen } else { look.hover }).child(text.into())
}

/// Una casilla con su nombre.
pub fn check(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, mark: Option<Icon>, look: Look) -> Pressable {
    let label = label.into();
    press(id, label.clone(), look).role(Role::CheckBox).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).min_h(u(28.)).gap(u(6.)).rounded(u(6.))
        .child(div().flex_none().size(u(14.)).rounded(u(4.)).border_1().border_color(if on { look.accent } else { look.dim }).flex().items_center().justify_center().when(on, |square| square.bg(look.accent).text_color(look.accent_ink).child(icon("check", 11.))))
        .children(mark.map(|mark| mark.text_color(look.muted))).child(label)
}

/// Un campo de una línea de una página, más alto que los de los menús. `mono` es para comandos y rutas; `bad` marca lo que no vale.
pub fn input(state: &Entity<InputState>, label: impl Into<SharedString>, mono: bool, bad: bool, look: Look, window: &Window, cx: &App) -> Div {
    field(state, label, look, window, cx).h(u(38.)).when(mono, |field| field.font_family(MONO)).when(bad, |field| field.border_color(look.danger))
}

/// Un campo con su nombre encima y su pista debajo.
pub fn labelled(label: impl Into<SharedString>, hint: impl Into<SharedString>, control: impl IntoElement, look: Look) -> Div {
    let hint = hint.into();
    div().min_w_0().flex().flex_col().gap(u(8.)).child(div().text_size(u(12.)).line_height(relative(1.5)).font_weight(FontWeight::MEDIUM).text_color(look.text).child(label.into())).child(control)
        .when(!hint.is_empty(), |all| all.child(div().text_size(u(11.)).line_height(relative(1.6)).text_color(look.dim).child(hint)))
}

/// Un aviso dentro de una página: lo que salió bien, lo que hay que mirar o lo que falló.
pub fn notice(id: impl Into<ElementId>, text: impl Into<SharedString>, color: Hsla, tint: Tint) -> Stateful<Div> {
    div().id(id).role(Role::Status).px(u(12.)).py(u(10.)).rounded(u(12.)).border_1().border_color(tint.edge).bg(tint.back).text_size(u(11.)).line_height(relative(1.6)).text_color(color).child(text.into())
}

/// Lo que mide de ancho el contenido de una página que no pasa de `most`, en medidas del diseño: con ello se reparte en columnas.
pub fn room(most: f32, window: &Window) -> f32 {
    let (place, scale) = (window.viewport_size(), f32::from(window.rem_size()) / BASE);
    let (width, height) = (f32::from(place.width), f32::from(place.height));
    let free = if width < 760. || height < 520. { width - 40. * scale } else { width - (width * 0.197).clamp(232., 276.) - 128. * scale };
    (free / scale).clamp(1., most)
}

/// Reparte en filas de tantas columnas como quepan sin que ninguna baje de `least`.
pub fn cards(cards: Vec<AnyElement>, least: f32, gap: f32, room: f32) -> Div {
    let columns = (((room + gap) / (least + gap)).floor() as usize).max(1);
    let mut rows = Vec::new();
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let row: Vec<AnyElement> = cards.by_ref().take(columns).collect();
        let empty = columns - row.len();
        rows.push(div().flex().gap(u(gap)).children(row.into_iter().map(|card| div().flex_1().min_w_0().flex().child(card))).children((0..empty).map(|_| div().flex_1().min_w_0())));
    }
    div().flex().flex_col().gap(u(gap)).children(rows)
}

/// Un fallo de la página, que se lee en voz alta al salir.
pub fn trouble(id: impl Into<ElementId>, why: impl Into<SharedString>, look: Look) -> impl IntoElement {
    div().id(id).role(Role::Alert).my(u(8.)).px(u(12.)).py(u(9.)).rounded(u(12.)).border_1().border_color(look.danger_tint.edge).bg(look.danger_tint.back).text_size(u(12.)).line_height(relative(1.5)).text_color(look.danger).child(why.into())
}

/// Avisa cuando una página deja de verse, porque se pasó a otra o porque se cerraron los Ajustes: su vista sigue viva hasta entonces.
/// Se llama al pintarla.
pub fn left<T: 'static>(id: &'static str, window: &mut Window, cx: &mut Context<T>, run: impl FnOnce(&mut T, &mut Context<T>) + 'static) {
    let page = cx.entity().downgrade();
    window.use_keyed_state(id, cx, move |_, cx| cx.on_release(move |_, cx| { let _ = page.update(cx, run); }).detach());
}

/// Marca una parte de la página para el buscador: al elegirla se enmarca y se ve.
pub fn spot(target: &'static str, draft: &Entity<Draft>, look: Look, content: impl IntoElement, cx: &App) -> Div { spot_named(target.into(), draft, look, content, cx) }

pub fn spot_named(target: SharedString, draft: &Entity<Draft>, look: Look, content: impl IntoElement, cx: &App) -> Div {
    let found = draft.read(cx).found.as_ref().filter(|found| found.target == target).map(|found| found.reached);
    let draft = draft.clone();
    div().relative().min_w_0().child(content).when_some(found, |spot, reached| {
        spot.child(div().absolute().inset_0().mx(u(-8.)).rounded(u(10.)).border_2().border_color(look.accent_strong)).when(!reached, |spot| spot.child(canvas(move |bounds, _, cx| {
            // Aún no se sabe dónde cae hasta que se ha medido: entonces se lleva al centro.
            cx.defer(move |cx| draft.update(cx, |draft, cx| {
                let view = draft.scroll.bounds();
                let moved = draft.scroll.offset().y - (bounds.center().y - view.center().y);
                draft.scroll.set_offset(point(px(0.), moved.clamp(-draft.scroll.max_offset().y, px(0.))));
                if let Some(found) = &mut draft.found { found.reached = true; }
                cx.notify();
            }));
        }, |_, _, _, _| {}).absolute().inset_0()))
    })
}

// --- Deslizadores ----------------------------------------------------------------------------

/// Por dónde corre un deslizador: el corriente, que se llena con el acento, o uno de colores que enseña lo que se elige. En el segundo
/// el botón lleva el color elegido.
pub enum Rail { Plain, Tones(Vec<Hsla>), Hues(Vec<Hsla>, Hsla) }

/// Un número que se elige arrastrando. `range` son el menor, el mayor y de cuánto en cuánto va.
pub struct Slide { pub id: &'static str, pub label: &'static str, pub value: f64, pub range: (f64, f64, f64), pub unit: &'static str, pub rail: Rail, pub idle: bool }

/// Dónde está pintado algo que se arrastra y si se está arrastrando.
#[derive(Clone, Copy, Default)]
struct Grip { place: Bounds<Pixels>, held: bool }

type Dragged = Rc<dyn Fn(Point<Pixels>, Bounds<Pixels>, &mut Window, &mut App)>;

/// Hace que algo se pueda arrastrar: `to` recibe dónde está el ratón y dónde está pintado, también si el ratón se sale. Devuelve lo que
/// hay que poner dentro y lo que hay que hacer al pulsar.
pub fn grip(id: &str, window: &mut Window, cx: &mut App, to: impl Fn(Point<Pixels>, Bounds<Pixels>, &mut Window, &mut App) + 'static) -> (impl IntoElement, impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static) {
    let grip = window.use_keyed_state(SharedString::from(format!("{id}-agarre")), cx, |_, _| Grip::default());
    let to: Dragged = Rc::new(to);
    let (known, moved, begun, first) = (grip.clone(), grip.clone(), grip.clone(), to.clone());
    let place = canvas(move |bounds, _, cx| known.update(cx, |grip, _| grip.place = bounds), move |_, _, window, _| {
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            let Grip { place, held } = *moved.read(cx);
            if phase != DispatchPhase::Capture || !held { return; }
            if event.pressed_button != Some(MouseButton::Left) { moved.update(cx, |grip, _| grip.held = false); return; }
            to(event.position, place, window, cx);
            cx.stop_propagation();
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| if phase == DispatchPhase::Capture && grip.read(cx).held { grip.update(cx, |grip, _| grip.held = false); });
    }).absolute().inset_0();
    (place, move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| { let place = begun.update(cx, |grip, _| { grip.held = true; grip.place }); first(event.position, place, window, cx); })
}

/// Un deslizador con su nombre y su valor encima.
pub fn slide(of: Slide, look: Look, window: &mut Window, cx: &mut App, change: impl Fn(f64, &mut Window, &mut App) + 'static) -> Div {
    let said = format!("{}{}", of.value, of.unit);
    div().min_w_0().flex().flex_col().map(|slide| if matches!(of.rail, Rail::Plain) { slide.gap(u(10.)).pt(u(8.)) } else { slide.gap(u(6.)).pt(u(4.)) }).text_size(u(11.)).text_color(look.muted)
        .child(div().flex().items_center().justify_between().child(of.label).child(div().font_family(MONO).text_color(look.dim).child(said)))
        .child(slider(of, look, window, cx, change))
}

/// Solo el deslizador. Se arrastra, se pulsa donde se quiera y se mueve con las flechas, Inicio y Fin.
pub fn slider(of: Slide, look: Look, window: &mut Window, cx: &mut App, change: impl Fn(f64, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let Slide { id, label, value, range: (least, most, step), unit, rail, idle } = of;
    let change = Rc::new(change);
    let (high, thumb, tall) = match rail { Rail::Plain => (8., 16., 24.), Rail::Tones(_) => (12., 20., 20.), Rail::Hues(..) => (10., 18., 26.) };
    let part = if most > least { ((value - least) / (most - least)).clamp(0., 1.) as f32 } else { 0. };
    let fit = move |value: f64| (least + ((value - least) / step).round() * step).clamp(least, most);
    let dragged = change.clone();
    let (place, begin) = grip(id, window, cx, move |at, place, window, cx| {
        let thumb = u(thumb).to_pixels(window.rem_size());
        let along = ((at.x - place.left() - thumb / 2.) / (place.size.width - thumb).max(px(1.))).clamp(0., 1.);
        let to = fit(least + f64::from(along) * (most - least));
        if to != value { dragged(to, window, cx); }
    });
    let gray = Hsla::from(Rgb::from(look.dim).mix(Rgb::from(look.surface), 0.35));
    let bar = || div().absolute().left_0().right_0().top(u((tall - high) / 2.)).h(u(high)).flex().rounded_full();
    let painted = match &rail {
        Rail::Plain => bar().border_1().border_color(look.strong).bg(look.inset).child(div().h_full().w(relative(part)).rounded_full().bg(if idle { gray } else { look.accent_strong })),
        Rail::Tones(stops) | Rail::Hues(stops, _) => bar().children(stops.windows(2).enumerate().map(|(at, pair)| {
            div().flex_1().h_full().when(at == 0, |piece| piece.rounded_l_full()).when(at + 2 == stops.len(), |piece| piece.rounded_r_full()).bg(linear_gradient(90., linear_color_stop(pair[0], 0.), linear_color_stop(pair[1], 1.)))
        })),
    };
    let knob = div().absolute().top(u((tall - thumb) / 2.)).left(relative(part)).ml(u(-thumb * part)).size(u(thumb)).rounded_full().map(|knob| match rail {
        Rail::Plain => knob.bg(if idle { gray } else { look.accent_strong }),
        Rail::Tones(_) => knob.border_1().border_color(look.strong).bg(look.surface).p(u(3.)).child(div().size_full().rounded_full().bg(look.text)),
        Rail::Hues(_, color) => knob.border_2().border_color(white()).bg(color).shadow(vec![BoxShadow { color: black().opacity(0.35), offset: point(px(0.), px(1.)), blur_radius: px(4.), spread_radius: px(0.), inset: false }]),
    });
    let far = ((most - least) / 10.).max(step);
    let (typed, asked, more, less) = (change.clone(), change.clone(), change.clone(), change);
    // Apagado se queda en gris, pero opaco: si no, el botón dejaría ver el recorrido.
    press(id, label, look).when(idle, |all| all.cursor_default().tab_stop(false).aria_description("No disponible")).role(Role::Slider).aria_numeric_value(value).aria_min_numeric_value(least).aria_max_numeric_value(most).aria_numeric_value_step(step).aria_value(format!("{value}{unit}"))
        .relative().w_full().h(u(tall)).rounded_full().child(painted).child(knob).child(place)
        .when(!idle, |all| all
            .on_mouse_down(MouseButton::Left, begin)
            .on_key_down(move |event, window, cx| {
                let to = match event.keystroke.key.as_str() { "left" | "down" => value - step, "right" | "up" => value + step, "pageup" => value + far, "pagedown" => value - far, "home" => least, "end" => most, _ => return };
                let to = fit(to);
                if to != value { typed(to, window, cx); }
                cx.stop_propagation();
            })
            .on_a11y_action(accesskit::Action::SetValue, move |data, window, cx| if let Some(accesskit::ActionData::NumericValue(to)) = data { asked(fit(*to), window, cx); })
            .on_a11y_action(accesskit::Action::Increment, move |_, window, cx| more(fit(value + step), window, cx))
            .on_a11y_action(accesskit::Action::Decrement, move |_, window, cx| less(fit(value - step), window, cx)))
}

// --- Tarjetas y pliegues ---------------------------------------------------------------------

/// Un ajuste con su título a la izquierda y el control a la derecha; si no caben, debajo.
pub fn inline(text: &'static str, info: Option<&'static str>, control: impl IntoElement, look: Look, window: &mut Window, cx: &mut App) -> Div {
    div().min_w_0().min_h(u(56.)).py(u(12.)).flex().flex_wrap().items_center().justify_between().gap(u(10.)).child(head(text, info, look, window, cx).w_auto().max_w_full()).child(control)
}

/// La muestra de unos colores: un panel con una línea de texto y unas barras.
pub fn sample(of: &Surfaces, bars: impl IntoIterator<Item = Hsla>) -> Div {
    let [sidebar, app, border, text] = [of.sidebar, of.app, of.border, of.text].map(Hsla::from);
    div().h(u(58.)).p(u(6.)).rounded(u(10.)).bg(sidebar).child(div().size_full().flex().flex_col().gap(u(8.)).p(u(8.)).rounded(u(8.)).border_1().border_color(border).bg(app)
        .child(div().flex_none().h(u(3.)).w(relative(0.65)).rounded(u(2.)).bg(text.opacity(0.7))).child(div().flex().gap(u(4.)).children(bars.into_iter().map(|color| div().flex_1().h(u(4.)).rounded(u(2.)).bg(color)))))
}

/// El ancho de la ventana en píxeles del diseño, que es con lo que se decide cuántas columnas caben.
pub fn wide(window: &Window) -> f32 { window.viewport_size().width / window.rem_size() * crate::ui::BASE }

/// Una cuadrícula de tarjetas del mismo ancho.
pub fn grid(columns: u16) -> Div { div().grid().grid_cols(columns).gap(u(10.)) }

/// Una tarjeta que se elige entre varias. Lo que lleva dentro va de arriba abajo; el nombre, con [`card_name`].
pub fn card(id: impl Into<ElementId>, label: impl Into<SharedString>, chosen: bool, look: Look) -> Pressable {
    press(id, label, look).role(Role::RadioButton).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False }).min_w_0().flex_col().items_stretch().gap(u(8.)).p(u(10.)).rounded(u(16.))
        .border_color(if chosen { look.chosen_edge } else { look.edge }).bg(if chosen { look.chosen } else { look.surface }).text_size(u(11.)).text_color(look.text)
        .when(!chosen, |card| card.hover(move |card| card.border_color(look.strong).bg(look.hover)))
}

/// El nombre de una tarjeta, con la marca de la elegida.
pub fn card_name(name: impl Into<SharedString>, chosen: bool, look: Look) -> Div {
    div().line_height(relative(1.5)).flex().items_center().justify_between().gap(u(4.)).font_weight(FontWeight::MEDIUM).child(div().min_w_0().child(name.into())).when(chosen, |name| name.child(icon("check", 13.).text_color(look.accent_strong)))
}

/// La explicación corta de una tarjeta.
pub fn card_note(text: impl Into<SharedString>, look: Look) -> Div { div().line_height(relative(1.45)).text_color(look.dim).child(text.into()) }

/// Un ajuste que se despliega y, plegado, enseña lo que tiene puesto. El buscador lo abre si busca `id`.
#[allow(clippy::too_many_arguments)]
pub fn drawer(id: &'static str, label: &'static str, value: impl Into<SharedString>, draft: &Entity<Draft>, look: Look, window: &mut Window, cx: &mut App, content: impl FnOnce(&mut Window, &mut App) -> AnyElement) -> Div {
    let open = window.use_keyed_state(id, cx, |_, _| false);
    if sought(id, draft, cx) { open.update(cx, |open, _| *open = true); }
    let shown = *open.read(cx);
    let head = press(id, label, look).aria_expanded(shown).w_full().min_h(u(53.)).gap(u(10.)).rounded(u(8.)).text_size(u(14.)).text_color(look.text).child(label)
        .child(div().flex_1().min_w_0().flex().justify_end().text_size(u(13.)).text_color(look.muted).child(value.into())).child(chevron(shown, 13., look.dim))
        .on_click(move |_, _, cx| open.update(cx, |open, cx| { *open = !*open; cx.notify(); }));
    div().min_w_0().flex().flex_col().child(head).when(shown, |fold| fold.child(div().pb(u(15.)).child(content(window, cx))))
}

/// Si el buscador acaba de llevar a esta parte de la página y todavía no se ha visto.
pub fn sought(target: &str, draft: &Entity<Draft>, cx: &App) -> bool { draft.read(cx).found.as_ref().is_some_and(|found| found.target == target && !found.reached) }

/// Prueba el borrador en la ventana mientras se ve una página y vuelve a lo guardado al dejarla o al cerrar los Ajustes.
pub fn rehearse<T: 'static>(draft: &Entity<Draft>, cx: &mut Context<T>) {
    let all = |draft: &Entity<Draft>, cx: &App| draft.read(cx).all().clone();
    let now = all(draft, cx);
    crate::look::try_on(Some(&now), cx);
    cx.observe(draft, move |_, draft, cx| { let now = all(&draft, cx); crate::look::try_on(Some(&now), cx); }).detach();
    let draft = draft.clone();
    cx.on_release(move |_, cx| {
        // Lo que se acaba de guardar puede tardar un momento en volver del servidor: hasta entonces no se vuelve a lo de antes.
        if !draft.read(cx).dirty() { let kept = all(&draft, cx); crate::look::wear(&kept, cx); }
        crate::look::try_on(None, cx);
    }).detach();
}
