//! La ventana dividida: dos columnas, dos filas o una cuadrícula, cada panel con su chat o su terminal. Aquí están el reparto y cómo
//! se ve; quién está en cada panel lo lleva [`crate::nav::Place`]. De `src/splitLayout.ts` y `src/components/Split*.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::home::{emblem, Home};
use crate::look::{icon, Look, MONO};
use crate::nav;
use crate::over::{drops, Item, Line};
use crate::ui::{chevron, low_shadow, press, tip, u, Pressable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way { Columns, Rows, Grid }

impl Way {
    fn name(self) -> &'static str { match self { Way::Columns => "columns", Way::Rows => "rows", Way::Grid => "grid" } }
    pub fn mark(self) -> &'static str { match self { Way::Columns => "split", Way::Rows => "split-rows", Way::Grid => "grid" } }
    fn seats(self) -> usize { if self == Way::Grid { 4 } else { 2 } }
}

/// Quién está en cada panel y cuánto ocupa. `ratio` es la parte del primero; en la cuadrícula, la de la columna izquierda, y `rows` la
/// de la fila de arriba.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout { pub panes: Vec<Option<String>>, pub way: Way, pub ratio: f32, pub rows: f32 }

fn within(ratio: f32) -> f32 { if ratio.is_finite() { ratio.clamp(0.25, 0.75) } else { 0.5 } }

impl Layout {
    /// Entiende también las divisiones de dos que guardaba la app antes de tener cuadrícula.
    pub fn read(raw: &Value) -> Option<Self> {
        let way = match raw["direction"].as_str() { Some("grid") => Way::Grid, Some("rows") => Way::Rows, _ => Way::Columns };
        let source = raw["panes"].as_array().cloned().unwrap_or_else(|| vec![raw["first"].clone(), raw["second"].clone()]);
        let mut panes: Vec<Option<String>> = Vec::new();
        for at in 0..way.seats() {
            let id = source.get(at).and_then(Value::as_str).filter(|id| !id.is_empty()).map(String::from);
            panes.push(id.filter(|id| !panes.iter().flatten().any(|seated| seated == id)));
        }
        let part = |name: &str| within(raw[name].as_f64().unwrap_or(0.5) as f32);
        panes.iter().any(Option::is_some).then(|| Self { panes, way, ratio: part("ratio"), rows: part("rowRatio") })
    }

    pub fn value(&self) -> Value { json!({ "panes": self.panes, "direction": self.way.name(), "ratio": self.ratio, "rowRatio": self.rows }) }

    pub fn has(&self, chat: &str) -> bool { self.seat(chat).is_some() }
    pub fn seat(&self, chat: &str) -> Option<usize> { self.panes.iter().position(|pane| pane.as_deref() == Some(chat)) }

    /// Con los chats que hay: los cerrados dejan su panel libre y el que se mira siempre está, sin mover a los demás.
    pub fn settle(&mut self, chats: &[String], active: &str) {
        for pane in &mut self.panes { if pane.as_ref().is_some_and(|id| !chats.contains(id)) { *pane = None; } }
        if !self.has(active) { let at = self.panes.iter().position(Option::is_none).unwrap_or(0); self.panes[at] = Some(active.into()); }
    }

    /// Divide: primero los que ya estaban repartidos, después el que se mira y después los demás.
    pub fn new(way: Way, chats: &[String], active: &str, before: Option<&Layout>) -> Self {
        if let Some(before) = before.filter(|before| before.way == way) { let mut same = before.clone(); same.settle(chats, active); return same; }
        let mut order: Vec<String> = Vec::new();
        let seated = before.into_iter().flat_map(|before| before.panes.iter().flatten()).filter(|id| chats.contains(id)).cloned();
        for id in seated.chain([active.to_string()]).chain(chats.iter().cloned()) { if !order.contains(&id) { order.push(id); } }
        let mut panes: Vec<Option<String>> = order.into_iter().map(Some).chain(std::iter::repeat(None)).take(way.seats()).collect();
        if !panes.iter().flatten().any(|id| id == active) { panes[way.seats() - 1] = Some(active.into()); }
        Self { panes, way, ratio: before.map_or(0.5, |before| before.ratio), rows: before.map_or(0.5, |before| before.rows) }
    }

    /// Pone un chat en un panel. Un chat solo está en uno: si ya está en otro, no cambia nada.
    pub fn put(&mut self, at: usize, chat: &str) -> bool {
        if at >= self.panes.len() || self.has(chat) { return false; }
        self.panes[at] = Some(chat.into());
        true
    }

    /// La parte del alto que ocupa un panel.
    fn share(&self, at: usize) -> f32 {
        let (part, upper) = match self.way { Way::Columns => return 1., Way::Rows => (self.ratio, at == 0), Way::Grid => (self.rows, at < 2) };
        if upper { part } else { 1. - part }
    }
}

struct Across;
struct Down;
impl Render for Across { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { Empty } }
impl Render for Down { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { Empty } }

/// Lo que se elige en «Distribución de terminales».
pub fn ways(now: Option<Way>) -> Vec<Line> {
    [(None, "maximize", "Una terminal"), (Some(Way::Columns), "split", "Dos columnas"), (Some(Way::Rows), "split-rows", "Dos filas"), (Some(Way::Grid), "grid", "Cuatro paneles · 2 × 2")]
        .into_iter().map(|(way, mark, label)| Item::new(mark, label, move |_, cx| nav::divide(way, cx)).chosen(way == now).into()).collect()
}

/// Un panel con su cabecera. `alone`: se ve solo, sin deshacer la división.
struct Pane<'a> { at: usize, layout: &'a Layout, project: &'a str, active: bool, alone: bool }

impl Pane<'_> {
    fn chat(&self) -> Option<&str> { self.layout.panes.get(self.at)?.as_deref() }

    /// El número, quién está y los botones.
    fn head(&self, home: &Home, look: Look) -> Div {
        let (at, chat) = (self.at, self.chat().map(String::from));
        let open = chat.as_ref().and_then(|id| home.chat(id));
        let name: SharedString = open.map_or_else(|| "Elegir sesión…".into(), |open| open.title.clone().into());
        let label = SharedString::from(format!("Sesión del panel {}", at + 1));
        let (layout, project) = (self.layout.clone(), self.project.to_string());
        let who = press("quien", format!("{label}: {name}"), look).flex_1().min_w_0().h(u(28.)).px(u(6.)).gap(u(8.)).rounded(u(10.)).text_size(u(12.)).text_color(look.muted).hover(move |field| field.bg(look.hover).text_color(look.text))
            .children(open.map(|open| icon(open.mark(), 16.))).child(div().flex_1().min_w_0().truncate().child(name)).child(chevron(true, 14., look.dim));
        let who = drops(who, label, 300., move |_, cx| choices(at, &layout, &project, cx));
        let tool = |id: &'static str, mark: &'static str, label: SharedString, help: &'static str| tip(press(id, label, look), help).justify_center().size(u(28.)).rounded(u(10.)).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon(mark, 16.));
        div().flex_none().h(u(38.)).px(u((f32::from(look.frame.radius) * 0.65).max(12.))).flex().items_center().gap(u(8.)).border_b_1().border_color(look.border).bg(look.surface)
            .child(div().flex_none().size(u(20.)).flex().items_center().justify_center().rounded(u(8.)).border_1().font_family(MONO).text_size(u(11.))
                .map(|number| if self.active { number.border_color(look.accent.opacity(0.5)).text_color(look.accent_strong) } else { number.border_color(look.border).text_color(look.dim) }).child((at + 1).to_string()))
            .child(who)
            .when(!self.alone && self.layout.way != Way::Grid, |head| head.child(tool("girar", "rotate", "Cambiar orientación de los paneles".into(), "Alternar columnas / filas").on_click(|_, _, cx| nav::rotate(cx))))
            .children(chat.map(|id| {
                let button = if self.alone { tool("solo", "restore", "Restaurar paneles".into(), "Volver a la distribución anterior") } else { tool("solo", "maximize", format!("Mostrar solo panel {}", at + 1).into(), "Mostrar solo esta terminal") };
                button.on_click(move |_, _, cx| nav::single(&id, cx))
            }))
    }

    /// Un panel libre: con quién llenarlo.
    fn free(&self, home: &Home, look: Look) -> AnyElement {
        let at = self.at;
        let start = |id: SharedString, mark: &'static str, name: String| press(id, name.clone(), look).gap(u(8.)).px(u(10.)).py(u(8.)).rounded(u(10.)).border_color(look.border).bg(look.surface).text_size(u(12.)).text_color(look.muted)
            .hover(move |button| button.border_color(look.strong).bg(look.hover).text_color(look.text)).child(icon(mark, 16.)).child(name);
        div().id("libre").flex_1().min_h_0().overflow_y_scroll().p(u(20.)).flex().flex_col().child(div().m_auto().flex().flex_col().items_center().gap(u(10.)).text_center()
            .child(div().size(u(40.)).flex().items_center().justify_center().rounded(u(12.)).border_1().border_color(look.border).bg(look.surface).text_color(look.dim).child(icon("terminal", 24.)))
            .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(format!("Panel {}", at + 1)))
            .child(div().text_size(u(12.)).text_color(look.muted).child("Elige una sesión arriba o abre una nueva."))
            .child(div().mt(u(4.)).flex().flex_wrap().justify_center().gap(u(6.))
                .children(home.agents_of(self.project).map(|profile| { let id = profile.id.clone(); start(format!("con-{id}").into(), emblem(profile.provider), profile.name.clone()).on_click(move |_, _, cx| nav::fill(at, Some(&id), cx)) }))
                .child(start("con-terminal".into(), "terminal", "Terminal".into()).on_click(move |_, _, cx| nav::fill(at, None, cx))))).into_any_element()
    }

    fn frame(&self, home: &Home, look: Look, inside: Option<AnyElement>, taken: Pixels) -> Stateful<Div> {
        let terminal = self.chat().and_then(|id| home.chat(id)).is_some_and(|open| open.is_terminal());
        let radius = u(f32::from(look.frame.radius));
        let frame = div().id(SharedString::from(format!("panel-{}", self.at))).role(Role::Group).aria_label(SharedString::from(format!("Panel {}", self.at + 1))).absolute().flex().flex_col().rounded(radius).border_1().overflow_hidden()
            .bg(look.app)
            .map(|frame| if !look.frame.edge { frame.border_color(transparent_black()) } else { frame.border_color(if self.active { look.chosen_edge } else { look.edge }).shadow(low_shadow(look)) })
            .child(self.head(home, look).rounded_t(radius));
        match inside {
            // Cuando la cabecera asoma, una terminal se recorta por abajo en vez de encogerse: su programa no tiene que volver a dibujarse.
            Some(inside) => frame.child(div().flex_1().min_h_0().relative().child(div().absolute().top_0().left_0().right_0().bottom(if terminal { -taken * self.layout.share(self.at) } else { px(0.) }).child(inside))),
            None => frame.child(self.free(home, look)),
        }
    }
}

/// A quién se puede poner en un panel.
fn choices(at: usize, layout: &Layout, project: &str, cx: &App) -> Vec<Line> {
    let Some(home) = nav::home(cx) else { return Vec::new() };
    let mut lines = vec![Line::Heading("Sesiones del proyecto".into())];
    lines.extend(home.of_project(project).map(|open| {
        let (id, here) = (open.id().to_string(), layout.seat(open.id()));
        Item::new(open.mark(), open.title.clone(), move |_, cx| nav::seat(at, &id, cx)).chosen(here == Some(at)).off(here.filter(|seat| *seat != at).map(|_| "En otro panel")).into()
    }));
    lines.push(Line::Heading("Abrir nueva sesión".into()));
    lines.extend(home.agents_of(project).map(|profile| { let id = profile.id.clone(); Item::new(emblem(profile.provider), profile.name.clone(), move |_, cx| nav::fill(at, Some(&id), cx)).into() }));
    lines.push(Item::new("terminal", "Terminal", move |_, cx| nav::fill(at, None, cx)).into());
    lines
}

/// Los paneles, uno al lado del otro. `inside` da lo que va en cada uno; `taken` es lo que ocupa la cabecera cuando asoma por encima.
pub fn panes(layout: &Layout, project: &str, active: &str, home: &Home, look: Look, taken: Pixels, inside: impl Fn(&str) -> Option<AnyElement>) -> AnyElement {
    let gap = u(f32::from(look.frame.margin));
    let (across, down) = (layout.way != Way::Rows, layout.way != Way::Columns);
    let (wide, tall) = (layout.ratio, if layout.way == Way::Grid { layout.rows } else { layout.ratio });
    let seats = (0..layout.panes.len()).map(|at| {
        let (right, lower) = (across && at % 2 == 1, down && if layout.way == Way::Grid { at > 1 } else { at == 1 });
        let pane = Pane { at, layout, project, active: layout.panes[at].as_deref() == Some(active), alone: false };
        let half = gap / 2.;
        let frame = pane.frame(home, look, pane.chat().and_then(&inside), taken)
            .left(if right { half } else { gap }).right(if across && !right { half } else { gap }).top(if lower { half } else { gap }).bottom(if down && !lower { half } else { gap });
        let frame = match pane.chat().map(String::from) { Some(id) => frame.capture_any_mouse_down(move |_, _, cx| nav::point(&id, cx)), None => frame };
        div().absolute().left(relative(if right { wide } else { 0. })).right(relative(if across && !right { 1. - wide } else { 0. }))
            .top(relative(if lower { tall } else { 0. })).bottom(relative(if down && !lower { 1. - tall } else { 0. })).child(frame)
    }).collect::<Vec<_>>();
    let line = |id: &'static str, label: &'static str| div().id(id).role(Role::Splitter).aria_label(label).focusable().tab_stop(true).absolute().rounded(u(4.)).border_1().border_color(transparent_black()).focus_visible(move |line| line.border_color(look.accent_strong));
    div().id("paneles").absolute().inset_0()
        .on_drag_move(|event: &DragMoveEvent<Across>, _, cx| { let part = (event.event.position.x - event.bounds.left()) / event.bounds.size.width; nav::share(true, |_| part, cx); })
        .on_drag_move(|event: &DragMoveEvent<Down>, _, cx| { let part = (event.event.position.y - event.bounds.top()) / event.bounds.size.height; nav::share(false, |_| part, cx); })
        .children(seats)
        .when(across, |all| all.child(line("ancho-paneles", "Ajustar ancho de los paneles").left(relative(wide)).ml(px(-5.)).w(px(10.)).top(gap).bottom(gap).cursor_col_resize()
            .on_drag(Across, |_, _, _, cx| cx.new(|_| Across)).on_key_down(|event, _, cx| step(event, true, cx))))
        .when(down, |all| all.child(line("alto-paneles", "Ajustar alto de los paneles").top(relative(tall)).mt(px(-5.)).h(px(10.)).left(gap).right(gap).cursor_row_resize()
            .on_drag(Down, |_, _, _, cx| cx.new(|_| Down)).on_key_down(|event, _, cx| step(event, false, cx))))
        .into_any_element()
}

/// Un panel que se ve solo, con su cabecera para volver a los demás.
pub fn alone(layout: &Layout, project: &str, active: &str, home: &Home, look: Look, taken: Pixels, inside: AnyElement) -> AnyElement {
    let gap = u(f32::from(look.frame.margin));
    let pane = Pane { at: layout.seat(active).unwrap_or(0), layout, project, active: true, alone: true };
    pane.frame(home, look, Some(inside), taken).left(gap).right(gap).top(gap).bottom(gap).into_any_element()
}

/// Las flechas mueven la separación; Inicio la deja en el medio.
fn step(event: &KeyDownEvent, across: bool, cx: &mut App) {
    match event.keystroke.key.as_str() {
        "left" | "up" => nav::share(across, |part| part - 0.05, cx),
        "right" | "down" => nav::share(across, |part| part + 0.05, cx),
        "home" => nav::share(across, |_| 0.5, cx),
        _ => return,
    }
    cx.stop_propagation();
}

impl Layout {
    /// Cambia el reparto: el ancho de la primera columna o el alto de la primera fila.
    pub fn share_out(&mut self, across: bool, part: impl FnOnce(f32) -> f32) {
        let ratio = if !across && self.way == Way::Grid { &mut self.rows } else { &mut self.ratio };
        *ratio = within(part(*ratio));
    }
}

/// El botón de la cabecera mientras la ventana está dividida.
pub fn button(way: Way, keys: &str, look: Look) -> Pressable {
    let button = tip(press("distribucion", "Distribución de terminales", look), format!("Distribución de terminales ({keys})")).justify_center().size(u(32.)).rounded(u(10.)).bg(look.selected).text_color(look.accent_strong).child(icon(way.mark(), 18.));
    drops(button, "Distribución de terminales", 280., move |_, _| ways(Some(way)))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn ids(names: &str) -> Vec<String> { names.chars().map(String::from).collect() }
    fn seated(layout: &Layout) -> String { layout.panes.iter().map(|pane| pane.as_deref().unwrap_or("-")).collect() }

    #[test]
    fn what_was_saved_is_understood_and_nobody_is_twice() {
        let read = |raw: Value| Layout::read(&raw);
        let old = read(json!({ "first": "a", "second": "b", "direction": "rows", "ratio": 0.9 })).unwrap();
        assert_eq!((seated(&old).as_str(), old.way, old.ratio), ("ab", Way::Rows, 0.75));
        assert_eq!(seated(&read(json!({ "panes": ["a", "a", null, "c"], "direction": "grid" })).unwrap()), "a--c");
        assert_eq!(read(json!({ "panes": [null, ""], "direction": "columns" })), None);
        assert_eq!(read(Value::Null), None);
        assert_eq!(Layout::read(&old.value()), Some(old));
    }

    #[test]
    fn closing_leaves_a_free_pane_and_looking_at_another_does_not_move_the_rest() {
        let mut layout = Layout::new(Way::Grid, &ids("abcde"), "b", None);
        assert_eq!(seated(&layout), "bacd");
        layout.settle(&ids("abde"), "b");
        assert_eq!(seated(&layout), "ba-d");
        layout.settle(&ids("abde"), "e");
        assert_eq!(seated(&layout), "baed");
        assert!(!layout.put(0, "d"));
        assert!(layout.put(0, "z"));
        assert_eq!(seated(&layout), "zaed");
    }

    #[test]
    fn changing_the_shape_keeps_who_was_there() {
        let mut two = Layout::new(Way::Columns, &ids("abc"), "c", None);
        assert_eq!(seated(&two), "ca");
        two.share_out(true, |part| part + 0.1);
        let four = Layout::new(Way::Grid, &ids("abc"), "b", Some(&two));
        assert_eq!((seated(&four).as_str(), four.ratio), ("cab-", 0.6));
        assert_eq!(seated(&Layout::new(Way::Rows, &ids("abc"), "b", Some(&four))), "cb");
        assert_eq!((four.share(0), Layout { rows: 0.3, ..four.clone() }.share(3), two.share(1)), (0.5, 0.7, 1.));
    }
}
