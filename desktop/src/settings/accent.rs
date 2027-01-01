//! El color de acento: seis de un clic y uno propio, con su plano, su matiz y sus canales. De `src/components/AccentPicker.tsx`.
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::draft::Draft;
use super::parts::{self, Rail, Slide};
use crate::art;
use crate::look::{icon, Look, MONO};
use crate::theme::{hex, Hsv, Rgb, ACCENT, ACCENTS};
use crate::ui::{chevron, copy_button, icon_button, press, shadow, tip, u, Opener};

/// Lo que ocupa el selector, y lo que hay que dejar libre abajo para la barra de guardar.
const WIDE: f32 = 316.;
const HIGH: f32 = 304.;
const FOOT: f32 = 84.;

/// Los seis colores y el botón del propio.
pub struct Accent { draft: Entity<Draft>, editor: Option<Entity<Editor>>, place: Bounds<Pixels> }

impl Accent {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self {
        cx.observe(&draft, |_, _, cx| cx.notify()).detach();
        Self { draft, editor: None, place: Bounds::default() }
    }

    fn turn(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.entity().downgrade();
        self.editor = open.then(|| {
            let draft = self.draft.clone();
            cx.new(|cx| Editor::new(draft, Rc::new(move |window, cx| { let _ = picker.update(cx, |picker, cx| picker.turn(false, window, cx)); }), window, cx))
        });
        cx.notify();
    }
}

fn current(draft: &Entity<Draft>, cx: &App) -> Rgb { Rgb::read(draft.read(cx).text("theme")).unwrap_or(ACCENT) }

impl Render for Accent {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let now = current(&self.draft, cx);
        let dark_ink = Hsla::from(hex(0x18181b));
        let presets = ACCENTS.iter().map(|(name, color)| {
            let (chosen, draft) = (*color == now, self.draft.clone());
            tip(press(SharedString::from(format!("acento-{name}")), *name, look).role(Role::RadioButton).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False }), *name)
                .justify_center().size(u(42.)).rounded_full().when(chosen, |dot| dot.border_color(look.accent_strong)).hover(move |dot| dot.bg(look.hover))
                .child(div().size(u(26.)).rounded_full().flex().items_center().justify_center().bg(Hsla::from(*color)).text_color(dark_ink).when(chosen, |dot| dot.child(icon("check", 14.))))
                .on_click(move |_, _, cx| draft.update(cx, |draft, cx| draft.set("theme", color.name(), cx)))
        });
        let own = !ACCENTS.iter().any(|(_, color)| *color == now);
        let mark = if own { div().size(u(19.)).rounded_full().border_1().border_color(look.edge).bg(Hsla::from(now)) } else {
            art::wheel(19., window, cx).relative().child(div().absolute().inset_0().flex().items_center().justify_center().text_color(dark_ink).child(icon("plus", 13.)))
        };
        let me = cx.entity();
        let known = me.clone();
        let trigger = press("acento-propio", format!("Elegir un color de acento propio, {}", now.name()), look).relative().h(u(38.)).px(u(10.)).gap(u(10.)).rounded(u(12.)).border_color(if own { look.chosen_edge } else { look.edge }).bg(look.surface)
            .font_family(MONO).text_size(u(12.)).text_color(if own { look.text } else { look.muted }).hover(move |button| button.bg(look.elevated).text_color(look.text).border_color(look.accent_strong))
            .child(mark).child(now.name().to_uppercase()).child(chevron(true, 14., look.muted))
            .child(canvas(move |bounds, _, cx| known.update(cx, |picker, _| picker.place = bounds), |_, _, _, _| {}).absolute().inset_0());
        // Si debajo no cabe sin tapar la barra de guardar, sale al lado: así se sigue viendo lo que cambia de color.
        let (view, scale) = (window.viewport_size(), |size: f32| u(size).to_pixels(window.rem_size()));
        let beside = self.place.right() + scale(WIDE + 18.) <= view.width && self.place.bottom() + scale(HIGH + FOOT + 10.) > view.height;
        let editor = self.editor.clone();
        let room = Bounds::new(point(px(0.), px(0.)), size(view.width, view.height - scale(FOOT)));
        div().id("acentos").role(Role::RadioGroup).aria_label("Color de acento").flex().flex_wrap().items_center().gap_x(u(16.)).gap_y(u(8.))
            .child(div().flex().flex_wrap().gap(u(4.)).children(presets))
            .child(Popover::new("selector-acento").anchor(if beside { Anchor::LeftCenter } else { Anchor::TopLeft }).offset(scale(8.)).boundary(room).appearance(false).open(editor.is_some())
                .on_open_change(move |open, window, cx| { let open = *open; me.update(cx, |picker, cx| picker.turn(open, window, cx)); })
                .trigger(Opener::new(trigger, look)).content(move |_, _, _| div().children(editor.clone())))
    }
}

/// Cómo se escriben los canales.
#[derive(Clone, Copy, PartialEq)]
enum Way { Rgb, Hsl }

impl Way {
    fn name(self) -> &'static str { match self { Self::Rgb => "RGB", Self::Hsl => "HSL" } }
    fn channels(self) -> [(&'static str, &'static str, f64); 3] {
        match self { Self::Rgb => [("R", "Rojo", 255.), ("G", "Verde", 255.), ("B", "Azul", 255.)], Self::Hsl => [("H", "Matiz", 360.), ("S", "Saturación", 100.), ("L", "Luminosidad", 100.)] }
    }
}

type Close = Rc<dyn Fn(&mut Window, &mut App)>;

struct Editor {
    draft: Entity<Draft>,
    /// El que había al abrir, para poder volver.
    before: Rgb,
    /// Redondear a un color en cada paso perdería el matiz al pasar por un gris.
    color: Hsv,
    way: Way,
    /// Los canales HSL tal como se escribieron, aunque la luminosidad sea 0 o 100.
    typed: Option<[f64; 3]>,
    name: Entity<InputState>,
    channels: [Entity<InputState>; 3],
    plane: FocusHandle,
    close: Close,
}

impl Editor {
    fn new(draft: Entity<Draft>, close: Close, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let before = current(&draft, cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("#rrggbb").default_value(before.name().to_uppercase()));
        let channels = [0, 1, 2].map(|_| cx.new(|cx| InputState::new(window, cx)));
        cx.subscribe_in(&name, window, |editor, field, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let text = field.read(cx).value();
                // Mientras se escribe solo vale entero: con tres cifras se estaría a medias.
                if let Some(color) = Rgb::read(&text).filter(|_| text.trim().trim_start_matches('#').len() == 6) { editor.take(color, window, cx); }
                cx.notify();
            }
            InputEvent::Blur => { if let Some(color) = Rgb::read(&field.read(cx).value()) { editor.take(color, window, cx); } editor.write(true, window, cx); }
            InputEvent::PressEnter { .. } => { if let Some(color) = Rgb::read(&field.read(cx).value()) { editor.take(color, window, cx); } (editor.close.clone())(window, cx); }
            _ => {}
        }).detach();
        for (at, field) in channels.iter().enumerate() {
            cx.subscribe_in(field, window, move |editor, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => { if let Some(to) = editor.written(at, cx) { editor.channel(at, to, window, cx); } cx.notify(); }
                InputEvent::Blur => editor.write(true, window, cx),
                InputEvent::PressEnter { .. } => (editor.close.clone())(window, cx),
                _ => {}
            }).detach();
        }
        let mut editor = Self { draft, before, color: Hsv::of(before, None), way: Way::Rgb, typed: None, name, channels, plane: cx.focus_handle().tab_stop(true), close };
        editor.write(true, window, cx);
        window.focus(&editor.plane, cx);
        editor
    }

    fn values(&self) -> [f64; 3] { match self.way { Way::Rgb => self.color.rgb().0.map(f64::from), Way::Hsl => self.typed.unwrap_or_else(|| self.color.hsl()) } }

    /// Lo que hay escrito en un canal, si vale.
    fn written(&self, at: usize, cx: &App) -> Option<f64> { self.channels[at].read(cx).value().trim().parse().ok().filter(|value| (0. ..=self.way.channels()[at].2).contains(value)) }

    fn channel(&mut self, at: usize, to: f64, window: &mut Window, cx: &mut Context<Self>) {
        let mut values = self.values();
        if values[at].round() == to.round() { return; }
        values[at] = to;
        match self.way {
            Way::Rgb => self.change(Hsv::of(Rgb(values.map(|value| value.round() as u8)), Some(self.color)), None, window, cx),
            Way::Hsl => self.change(Hsv::from_hsl(values), Some(values), window, cx),
        }
    }

    fn take(&mut self, color: Rgb, window: &mut Window, cx: &mut Context<Self>) { if color != self.color.rgb() { self.change(Hsv::of(color, Some(self.color)), None, window, cx); } }

    fn change(&mut self, color: Hsv, typed: Option<[f64; 3]>, window: &mut Window, cx: &mut Context<Self>) {
        self.color = color;
        self.typed = typed;
        self.draft.update(cx, |draft, cx| draft.set("theme", color.rgb().name(), cx));
        self.write(false, window, cx);
        cx.notify();
    }

    /// Pone en los campos el color de ahora. Sin `all`, menos en el que se está escribiendo.
    fn write(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.values();
        let texts = [(&self.name, self.color.rgb().name().to_uppercase())].into_iter().chain(self.channels.iter().zip(values.map(|value| value.round().to_string())));
        for (field, text) in texts {
            if (all || !field.focus_handle(cx).is_focused(window)) && field.read(cx).value() != text { field.update(cx, |field, cx| field.set_value(text, window, cx)); }
        }
    }

    fn step(&mut self, at: usize, by: f64, window: &mut Window, cx: &mut Context<Self>) {
        let to = (self.values()[at].round() + by).clamp(0., self.way.channels()[at].2);
        self.channel(at, to, window, cx);
        self.write(true, window, cx);
        cx.stop_propagation();
    }

    fn plane(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (color, me) = (self.color, cx.entity());
        let (place, begin) = parts::grip("plano-del-color", window, cx, move |at, place, window, cx| {
            let part = |along: Pixels, all: Pixels| f64::from((along / all.max(px(1.))).clamp(0., 1.));
            let (saturation, value) = (part(at.x - place.left(), place.size.width), 1. - part(at.y - place.top(), place.size.height));
            me.update(cx, |editor, cx| editor.change(Hsv { saturation, value, ..editor.color }, None, window, cx));
        });
        let clear = |color: Hsla| color.opacity(0.);
        let (saturation, value) = ((color.saturation * 100.).round(), (color.value * 100.).round());
        let layer = || div().absolute().inset_0().rounded(u(12.));
        press("plano-del-color", "Saturación y brillo del color", look).role(Role::Slider).aria_value(format!("Saturación {saturation} %, brillo {value} %")).track_focus(&self.plane).relative().w_full().h(u(154.)).border_0().rounded(u(12.)).cursor_crosshair()
            .bg(Hsla::from(Hsv { saturation: 1., value: 1., ..color }.rgb()))
            .child(layer().bg(linear_gradient(90., linear_color_stop(white(), 0.), linear_color_stop(clear(white()), 1.)))).child(layer().bg(linear_gradient(180., linear_color_stop(clear(black()), 0.), linear_color_stop(black(), 1.))))
            .child(div().absolute().left(relative(color.saturation as f32)).top(relative(1. - color.value as f32)).ml(u(-8.)).mt(u(-8.)).size(u(16.)).rounded_full().border_2().border_color(white()).bg(Hsla::from(color.rgb())).shadow(vec![BoxShadow { color: black().opacity(0.4), offset: point(px(0.), px(2.)), blur_radius: px(5.), spread_radius: px(0.), inset: false }]))
            .when(self.plane.is_focused(window) && window.last_input_was_keyboard(), |plane| plane.child(div().absolute().left_0().right_0().bottom(u(8.)).flex().justify_center()
                .child(div().px(u(8.)).py(u(4.)).rounded(u(8.)).bg(black().opacity(0.7)).font_family(MONO).text_size(u(11.)).text_color(white()).child(format!("Saturación {saturation} %  ·  Brillo {value} %")))))
            .child(place).on_mouse_down(MouseButton::Left, begin)
            .on_key_down(cx.listener(move |editor, event: &KeyDownEvent, window, cx| {
                let (across, up) = match event.keystroke.key.as_str() { "left" => (-0.01, 0.), "right" => (0.01, 0.), "up" => (0., 0.01), "down" => (0., -0.01), _ => return };
                let now = editor.color;
                editor.change(Hsv { saturation: (now.saturation + across).clamp(0., 1.), value: (now.value + up).clamp(0., 1.), ..now }, None, window, cx);
                cx.stop_propagation();
            }))
    }

    fn bar(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (before, now, close) = (self.before, self.color.rgb(), self.close.clone());
        let changed = before != now;
        let wrong = Rgb::read(&self.name.read(cx).value()).is_none();
        let round = |color: Rgb| div().size(u(26.)).flex_none().rounded_full().bg(Hsla::from(color));
        let compare = tip(press("acento-anterior", format!("Recuperar el color inicial {}", before.name()), look), if changed { format!("Volver a {}", before.name()) } else { "Color actual".into() })
            .group("comparar").relative().size(u(26.)).mr(u(3.)).border_0().rounded_full().child(round(now)).when(changed, |button| button.child(div().absolute().left_0().top_0().w(u(13.)).h_full().overflow_hidden().child(round(before))))
            .when(changed, |button| button.child(div().absolute().inset_0().rounded_full().flex().items_center().justify_center().bg(black().opacity(0.55)).text_color(white()).opacity(0.).group_hover("comparar", |over| over.opacity(1.)).child(icon("rotate", 15.)))
                .on_click(cx.listener(move |editor, _, window, cx| editor.change(Hsv::of(before, None), None, window, cx))))
            .when(!changed, |button| button.cursor_default());
        div().flex().items_center().gap(u(4.)).mr(u(-4.)).mb(u(2.)).child(compare)
            .child(div().w(u(94.)).px(u(6.)).py(u(2.)).rounded(u(8.)).hover(move |field| field.bg(look.fill)).font_family(MONO).font_weight(FontWeight::MEDIUM).text_color(if wrong { look.danger } else { look.text })
                .child(Input::new(&self.name).appearance(false).bordered(false).p_0().h(u(26.)).text_size(u(16.)).aria_label("Color de acento en hexadecimal")))
            .child(copy_button("copiar-acento", now.name().into(), "Copiar color", 30., look, window, cx)).child(div().flex_1())
            .child(icon_button("cerrar-acento", "close", "Cerrar selector", 30., look).on_click(move |_, window, cx| close(window, cx)))
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let me = cx.entity();
        let pure = |hue: f64| Hsla::from(Hsv { hue, saturation: 1., value: 1. }.rgb());
        let hue = Slide { id: "matiz-del-color", label: "Matiz del color", value: self.color.hue.round(), range: (0., 360., 1.), unit: "°", rail: Rail::Hues((0..=6).map(|turn| pure(f64::from(turn) * 60.)).collect(), pure(self.color.hue)), idle: false };
        let hue = parts::slider(hue, look, window, cx, move |hue, window, cx| me.update(cx, |editor, cx| editor.change(Hsv { hue, ..editor.color }, None, window, cx)));
        let other = if self.way == Way::Rgb { Way::Hsl } else { Way::Rgb };
        let mode = tip(press("canales-del-color", format!("Cambiar a {}", other.name()), look), format!("Cambiar a {}", other.name())).h(u(34.)).px(u(3.)).gap(u(4.)).rounded(u(10.)).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text)).child(self.way.name())
            .child(div().flex().flex_col().child(icon("chevron", 8.).with_transformation(Transformation::rotate(percentage(0.75)))).child(icon("chevron", 8.).with_transformation(Transformation::rotate(percentage(0.25)))))
            .on_click(cx.listener(move |editor, _, window, cx| { editor.way = other; editor.typed = None; editor.write(true, window, cx); cx.notify(); }));
        let channels = self.way.channels().into_iter().enumerate().map(|(at, (short, name, _))| {
            let (state, wrong) = (&self.channels[at], self.written(at, cx).is_none());
            let here = state.focus_handle(cx).is_focused(window);
            div().flex_1().min_w_0().h(u(34.)).px(u(9.)).flex().items_center().gap(u(4.)).rounded(u(10.)).border_1().border_color(if here { look.accent_strong } else { look.edge }).bg(look.fill).hover(move |field| if here { field } else { field.border_color(look.floating) })
                .capture_action(cx.listener(move |editor, _: &MoveUp, window, cx| editor.step(at, 1., window, cx))).capture_action(cx.listener(move |editor, _: &MoveDown, window, cx| editor.step(at, -1., window, cx)))
                .child(div().text_size(u(11.)).text_color(look.dim).child(short)).child(div().flex_1().min_w_0().text_color(if wrong { look.danger } else { look.text }).child(Input::new(state).appearance(false).bordered(false).p_0().h(u(28.)).text_size(u(13.)).text_right().aria_label(name)))
        }).collect::<Vec<_>>();
        div().id("color-propio").role(Role::Dialog).aria_label("Color propio").w(u(WIDE)).flex().flex_col().gap(u(8.)).pt(u(12.)).px(u(15.)).pb(u(15.)).rounded(u(20.)).border_1().border_color(look.floating).bg(look.elevated).shadow(shadow(look)).text_color(look.text).text_size(u(13.))
            .child(self.bar(look, window, cx)).child(self.plane(look, window, cx)).child(div().my(px(1.)).child(hue))
            .child(div().flex().items_center().gap(u(7.)).font_family(MONO).text_size(u(12.)).child(mode).children(channels))
    }
}
