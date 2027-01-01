//! Los diagramas del chat: los mapas `trex-map` y los diagramas de flujo de Mermaid que se entienden enteros (`PlanDiagram.tsx`).
//! Se ven como mapa, como lista o como periódico, y las tres vistas comparten el paso elegido y su detalle.
use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::{ElementExt as _, GlobalState};
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::text::MarkdownNode;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::plan_diagram::{mermaid_plan, parse_visual_plan, Mention, PlanStep, VisualPlan};
use trex_engine::chat::plan_map::{self, plan_map, Card, PlanLayout, Stroke};

use super::diagram_art::{art, Paints};
use super::markdown::{code_view, Code};
use super::thread::{SIDE, WIDTH};
use crate::look::{icon, Look, MONO};
use crate::ui::{off, press, tip, u, Pressable, BASE};

/// La letra de la portada.
const SERIF: &str = "Georgia";

/// Un bloque de diagrama ya leído. Sin plan: el bloque aún no ha llegado entero.
pub struct Drawing { plan: Option<Arc<VisualPlan>>, code: Code, mermaid: bool, seed: u64 }

/// Lee un bloque. Nada si no es un diagrama o no se entiende: entonces se ve como código.
pub fn read(code: Code, source: &str) -> std::result::Result<Drawing, Code> {
    let mermaid = code.language == "mermaid";
    if !mermaid && code.language != "trex-map" { return Err(code); }
    let plan = if !closed(source, &code.text) { if mermaid { return Err(code); } None } else {
        match if mermaid { mermaid_plan(&code.text) } else { parse_visual_plan(&code.text) } { Some(plan) => Some(Arc::new(plan)), None => return Err(code) }
    };
    let mut seed = DefaultHasher::new();
    code.text.hash(&mut seed);
    Ok(Drawing { plan, code, mermaid, seed: seed.finish() })
}

/// Si la valla del bloque ya se cerró. El lector de Markdown da por buenos también los bloques a medio llegar.
fn closed(source: &str, text: &str) -> bool {
    let lines: Vec<&str> = source.lines().collect();
    let Some(mark) = lines.first().and_then(|line| line.trim_start().chars().next()).filter(|mark| matches!(mark, '`' | '~')) else { return false };
    let opening = lines[0].trim_start().chars().take_while(|letter| *letter == mark).count();
    let last = lines[lines.len() - 1].trim_start_matches([' ', '\t', '>']).trim_end();
    // Un cierre que quedó dentro del código era contenido sangrado.
    lines.len() > 2 && opening > 2 && last.len() >= opening && last.chars().all(|letter| letter == mark) && text.trim_end().lines().last().is_none_or(|line| line.trim() != last)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum View { #[default] Map, List, Paper }

/// Lo que la persona eligió en un diagrama.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Chosen { view: View, active: usize, focused: bool }

/// Lo que se recuerda mientras la ventana está abierta: la última vista que se eligió, el ancho que tuvo el último diagrama y cómo
/// quedó cada uno, porque un mensaje que deja de verse suelta su estado.
#[derive(Default)]
struct Memory { view: View, width: Option<f32>, kept: HashMap<GlobalElementId, Chosen> }

impl Global for Memory {}

/// Lo que comparten un diagrama y su vista ampliada.
struct Board { plan: Arc<VisualPlan>, chosen: Chosen, words: Rc<[Mention]>, place: GlobalElementId, moved: bool }

/// Lo que se lee de un paso.
fn detail(step: &PlanStep) -> &str { if step.detail.is_empty() { &step.caption } else { &step.detail } }
fn words(plan: &VisualPlan, at: usize) -> Rc<[Mention]> { plan.mentions(at, detail(&plan.steps[at])).into() }

impl Board {
    fn new(plan: Arc<VisualPlan>, place: GlobalElementId, cx: &App) -> Self {
        let memory = cx.try_global::<Memory>();
        let chosen = memory.and_then(|memory| memory.kept.get(&place).copied()).unwrap_or(Chosen { view: memory.map_or(View::Map, |memory| memory.view), active: plan.focus, focused: false });
        Self { words: words(&plan, chosen.active), plan, chosen, place, moved: false }
    }

    fn choose(&mut self, change: impl FnOnce(&mut Chosen), cx: &mut Context<Self>) {
        let before = self.chosen;
        change(&mut self.chosen);
        if self.chosen == before { return; }
        if self.chosen.active != before.active { (self.words, self.moved) = (words(&self.plan, self.chosen.active), true); }
        let memory = cx.default_global::<Memory>();
        if self.chosen.view != before.view { memory.view = self.chosen.view; }
        memory.kept.insert(self.place.clone(), self.chosen);
        cx.notify();
    }
}

fn number(at: usize) -> SharedString { format!("{:02}", at + 1).into() }
fn clamp(value: f32, min: f32, max: f32) -> f32 { value.min(max).max(min) }
/// Cuántos píxeles de la pantalla ocupa uno del diseño, con el zoom de la interfaz.
fn zoom(window: &Window) -> f32 { window.rem_size() / px(BASE) }

/// A dónde llevan las flechas y las teclas de inicio y fin desde un paso.
fn moved(key: &str, at: usize, last: usize) -> Option<usize> {
    Some(match key { "right" | "down" => last.min(at + 1), "left" | "up" => at.saturating_sub(1), "home" => 0, "end" => last, _ => return None })
}

/// Hasta dónde hay que desplazar el mapa para que una ficha se vea entera, o nada si ya se ve.
fn slide(card: &Card, from: f32, seen: f32, whole: f32) -> Option<f32> {
    (card.x - card.width / 2. < from || card.x + card.width / 2. > from + seen).then(|| clamp(card.x - seen / 2., 0., (whole - seen).max(0.)))
}

/// Dónde va el número de una ficha del mapa.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Digits { Corner, Inline, Hidden }

/// Las medidas de lo que lleva dentro una ficha del mapa. Dependen de lo ancha que quede, como en `PlanDiagram.css`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Face { art: Option<(f32, f32)>, label: f32, line: f32, digits: Digits, digit: f32, room: f32 }

/// `font` es la letra del mapa y `width` el ancho del panel.
fn face(card: &Card, font: f32, width: f32) -> Face {
    let room = card.width - if card.entry { 0. } else if card.compact { 20. } else if width <= 559. { 2. } else { 10. };
    let (snug, tight) = (room <= 103., room <= 84.);
    let height = card.height - 14.;
    let art = if card.entry { Some(if tight { (24., 19.) } else { (1.7 * font, 1.42 * font) }) } else if card.compact { (!snug).then_some((31., 29.)) }
        else { Some((room * if tight { 0.9 } else { 0.78 }, height * if tight { 0.42 } else if snug { 0.52 } else { 0.58 })) };
    // La web junta un poco las letras y aquí no se puede: con la letra un pelo más pequeña caben las mismas palabras en cada línea.
    let label = if card.compact { clamp(room * 0.084, 11., 15.) } else if tight { 11. } else if snug { clamp(room * 0.13, 11., 14.) } else { font } - 0.27;
    let digits = if card.entry && (snug || width <= 720.) || card.compact && room <= 145. { Digits::Hidden } else if card.entry || card.compact || tight { Digits::Inline } else { Digits::Corner };
    Face { art, label, line: if tight { 1.08 } else { 1.16 }, digits, digit: if tight { 11. } else { clamp(font * 0.75, 11., 14.) }, room }
}

/// Cuántas columnas tiene el periódico: hasta cinco y, si no caben, las que quepan.
fn columns(count: usize, width: f32) -> usize {
    if width <= 559. { 1 } else if width <= 720. { count.min(((width - 25.) / 136.) as usize).max(1) } else { count.clamp(1, 5) }
}

/// El trazo de una ruta. `place` lleva un punto del mapa a su sitio en la ventana.
fn pen(route: &[Stroke], thick: Pixels, dash: Option<[Pixels; 2]>, place: impl Fn(plan_map::Point) -> Point<Pixels>) -> Option<Path> {
    let mut pen = PathBuilder::stroke(thick).with_style(PathStyle::Stroke(StrokeOptions { line_width: thick.as_f32(), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }));
    if let Some(dash) = dash { pen = pen.dash_array(&dash); }
    for stroke in route {
        match *stroke {
            Stroke::Move(to) => pen.move_to(place(to)),
            Stroke::Line(to) => pen.line_to(place(to)),
            Stroke::Quad(by, to) => pen.curve_to(place(to), place(by)),
            Stroke::Cubic(first, second, to) => pen.cubic_bezier_to(place(to), place(first), place(second)),
        }
    }
    pen.build().ok()
}

/// Lo que se deja libre bajo el plan ampliado: donde sus esquinas se curvan.
const FOOT: f32 = 14.;

/// Lo que ocupa una palabra, sin y con el espacio que la sigue: el del final de una línea no cuenta.
type Word = (f32, f32);

/// En qué línea cae cada palabra de un texto.
fn rows(words: &[Word], room: f32) -> Vec<usize> {
    let (mut row, mut used) = (0, 0.);
    words.iter().map(|(bare, whole)| { if used > 0. && used + bare > room { (row, used) = (row + 1, 0.); } used += whole; row }).collect()
}

/// Lo menos ancho que puede ser un texto sin gastar una línea más: así sus líneas quedan parecidas (`text-wrap: balance`).
fn narrowest(words: &[Word], room: f32) -> f32 {
    let (most, mut low, mut high) = (rows(words, room), words.iter().fold(0., |most: f32, (bare, _)| most.max(*bare)).min(room), room);
    for _ in 0..12 { let middle = (low + high) / 2.; if rows(words, middle).last() > most.last() { low = middle } else { high = middle } }
    high
}

/// Dónde empieza cada letra de una palabra, y dónde acaba la última.
fn letters(word: &str, font: &Font, size: f32, window: &Window) -> Vec<f32> {
    let run = TextRun { len: word.len(), font: font.clone(), color: black(), background_color: None, underline: None, strikethrough: None };
    let line = window.text_system().shape_line(word.to_string().into(), px(size * zoom(window)), &[run], None);
    word.char_indices().map(|(at, _)| at).chain([word.len()]).map(|at| line.x_for_index(at).as_f32() / zoom(window)).collect()
}

/// Un texto repartido en `most` líneas parecidas como mucho. Si una palabra no cabe entera, la letra se reduce un poco antes que
/// partirla. Las líneas se ponen aquí y no las parte la biblioteca, que mide de más y en un ancho tan justo añadiría alguna.
fn balanced(text: &str, font: Font, size: f32, room: f32, most: usize, window: &Window) -> Div {
    let words: Vec<Word> = text.split_inclusive(' ').map(|word| { let edges = letters(word, &font, size, window); (edges[word.trim_end().chars().count()], edges[edges.len() - 1]) }).collect();
    let less = (room * 0.99 / words.iter().fold(1., |most: f32, (bare, _)| most.max(*bare))).clamp(0.8, 1.);
    let words: Vec<Word> = words.into_iter().map(|(bare, whole)| (bare * less, whole * less)).collect();
    // Una línea que llena todo el sitio se reduce un pelo, para que no toque los bordes: la web junta las letras.
    let wide = narrowest(&words, room);
    let less = less * ((room - 4.) / wide.max(1.)).clamp(0.94, 1.);
    // El margen de abajo deja sitio al rabo de las letras, que donde se recorta se cortaría.
    let block = div().min_w_0().max_w(u(room)).pb(u(2.)).mb(u(-2.)).font(font).text_size(u(size * less));
    if words.iter().any(|(bare, _)| *bare > room) { return block.line_clamp(most).text_ellipsis().child(text.to_string()); }
    let places = rows(&words, wide);
    let last = places.last().copied().unwrap_or(0);
    let line = |row: usize| text.split_inclusive(' ').zip(&places).filter(|(_, place)| (**place).min(most - 1) == row).map(|(word, _)| word).collect::<String>();
    block.flex().flex_col().children((0..=last.min(most - 1)).map(|row| div().child(line(row).trim_end().to_string()).map(|text| if row < last && row + 1 == most { text.truncate() } else { text.whitespace_nowrap() })))
}

/// Un texto corto con las letras más juntas o más separadas, que la biblioteca no sabe hacer, repartido en líneas parecidas. Cada
/// letra va en su sitio exacto. Devuelve también lo que ocupa.
fn spaced(text: &str, font: Font, size: f32, by: f32, room: f32, window: &Window) -> (f32, Div) {
    let words: Vec<(&str, Vec<f32>)> = text.split_inclusive(' ').map(|word| (word, letters(word, &font, size, window).windows(2).map(|edges| edges[1] - edges[0] + by).collect())).collect();
    let sizes: Vec<Word> = words.iter().map(|(word, wide)| (wide[..word.trim_end().chars().count()].iter().sum(), wide.iter().sum())).collect();
    let places = rows(&sizes, narrowest(&sizes, room));
    let (last, whole) = (places.last().copied().unwrap_or(0), sizes.iter().map(|(_, whole)| whole).sum::<f32>());
    let lines = (0..=last).map(|row| div().flex().children(words.iter().zip(&places).filter(|(_, place)| **place == row).flat_map(|((word, wide), _)| word.chars().zip(wide)).map(|(letter, wide)| div().flex_none().whitespace_nowrap().w(u(*wide)).child(String::from(letter)))));
    (whole.min(room), div().flex().flex_col().items_center().font(font.clone()).text_size(u(size)).children(lines))
}

/// Los fondos sobre los que se dibuja: en el periódico son el papel.
#[derive(Clone, Copy)]
struct Ground { panel: Hsla, sheet: Hsla }

impl Ground {
    fn of(look: Look) -> Self { Self { panel: look.elevated, sheet: look.elevated.blend(look.app.opacity(0.64)) } }
    fn tinted(self, tone: Hsla, part: f32) -> Hsla { self.panel.blend(tone.opacity(part)) }
}

/// La puntilla del fondo del mapa.
fn dots(color: Hsla) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let (step, dot, seen, scale) = (17. * zoom(window), px(1.8 * zoom(window)), window.content_mask().bounds.intersect(&bounds), window.scale_factor());
        // En píxeles enteros de la pantalla: así todos los puntos se ven igual.
        let whole = |length: Pixels| px((length.as_f32() * scale).round() / scale);
        let (middle, reach) = (bounds.center(), |length: Pixels| (length.as_f32() / 2. / step).ceil() as i32);
        for row in -reach(bounds.size.height)..=reach(bounds.size.height) {
            for column in -reach(bounds.size.width)..=reach(bounds.size.width) {
                let at = (middle + point(px(column as f32 * step), px(row as f32 * step))).map(whole);
                if seen.contains(&at) { window.paint_quad(fill(Bounds::new(at, size(dot, dot)), color).corner_radii(dot / 2.)); }
            }
        }
    }).absolute().inset_0().size_full()
}

/// Un diagrama en su sitio o ampliado. Cada uno tiene su ancho, su desplazamiento y su foco.
pub struct Panel { board: Entity<Board>, large: bool, width: f32, zoom: f32, map: Rc<PlanLayout>, scroll: ScrollHandle, steps: Vec<FocusHandle>, tool: FocusHandle }

/// Lo que hace falta para pintar un paso.
#[derive(Clone, Copy)]
struct Stage<'a> { at: usize, step: &'a PlanStep, tone: Hsla, on: bool }

impl Panel {
    fn new(board: Entity<Board>, large: bool, width: f32, zoom: f32, cx: &mut Context<Self>) -> Self {
        cx.observe(&board, |panel, _, cx| { panel.reveal(cx); cx.notify(); }).detach();
        let plan = board.read(cx).plan.clone();
        let steps = plan.steps.iter().map(|_| cx.focus_handle().tab_stop(true)).collect();
        let panel = Self { map: Rc::new(plan_map(&plan, width)), steps, tool: cx.focus_handle().tab_stop(true), board, large, width, zoom, scroll: ScrollHandle::new() };
        panel.reveal(cx);
        panel
    }

    /// El ancho que le tocó al pintarse.
    fn fit(&mut self, width: f32, zoom: f32, cx: &App) {
        if (self.width - width).abs() >= 0.5 { (self.width, self.map) = (width, Rc::new(plan_map(&self.board.read(cx).plan, width))); }
        self.zoom = zoom;
        self.reveal(cx);
    }

    /// Al avanzar por un plan largo se desplaza solo el mapa, nunca el chat.
    fn reveal(&self, cx: &App) {
        let card = &self.map.cards[self.board.read(cx).chosen.active];
        if let Some(to) = slide(card, -self.scroll.offset().x.as_f32() / self.zoom, self.width, self.map.width) { self.scroll.set_offset(point(px(-to * self.zoom), px(0.))); }
    }

    fn go(&self, at: usize, cx: &mut App) { self.board.update(cx, |board, cx| board.choose(|chosen| chosen.active = at, cx)); }

    fn key(&mut self, at: usize, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = &event.keystroke;
        if pressed.modifiers.alt || pressed.modifiers.control || pressed.modifiers.platform { return; }
        let Some(next) = moved(&pressed.key, at, self.steps.len() - 1) else { return };
        cx.stop_propagation();
        self.go(next, cx);
        self.steps[next].focus(window, cx);
    }

    fn enlarge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = |window: &Window| px(1140. * zoom(window)).min(window.viewport_size().width - px(24. * zoom(window)));
        let (board, by) = (self.board.clone(), zoom(window));
        let width = room(window).as_f32() / by - 2.;
        let panel = cx.new(|cx| Panel::new(board, true, width, by, cx));
        let (tool, fresh) = (panel.read(cx).tool.clone(), Cell::new(true));
        window.open_dialog(cx, move |dialog, window, cx| {
            if fresh.replace(false) { tool.focus(window, cx); }
            let panel = panel.clone();
            dialog.w(room(window)).centered().close_button(false).entrance(DialogEntrance::Fade).p_0().border_0().rounded(u(18.)).bg(transparent_black()).content(move |content, _, _| content.child(panel.clone()))
        });
    }

    /// Lo que comparten los pasos de las tres vistas: nombre, foco, teclas y qué pasa al pulsarlos. Todo lo que cambia al pasar por
    /// encima lo declara también cuando está elegido: si no, al dejar de estarlo seguiría encendido hasta mover el puntero.
    fn step(&self, stage: Stage, look: Look, cx: &mut Context<Self>) -> Pressable {
        let at = stage.at;
        tip(press(("paso", at), format!("Etapa {}. {}", at + 1, stage.step.label), look).track_focus(&self.steps[at]), stage.step.label.clone())
            .aria_toggled(stage.on.into()).on_click(cx.listener(move |panel, _, _, cx| panel.go(at, cx))).on_key_down(cx.listener(move |panel, event, window, cx| panel.key(at, event, window, cx)))
    }

    /// Una ficha con su doble borde si es la elegida. El de fuera va detrás y no le quita sitio a nada.
    fn framed(stage: Stage, radius: f32, ground: Ground, card: Pressable) -> Div {
        let Stage { tone, on, .. } = stage;
        div().relative().when(on, |frame| frame.child(div().absolute().inset(u(-4.)).rounded(u(radius + 4.)).border_1().border_color(ground.sheet.blend(tone.opacity(0.55))).bg(ground.sheet)))
            .child(card.rounded(u(radius)))
    }

    /// Los colores de una ficha del mapa o de la lista.
    fn painted(stage: Stage, ground: Ground, look: Look, card: Pressable) -> Pressable {
        let Stage { tone, on, .. } = stage;
        card.border_color(if on { tone } else { look.border.blend(tone.opacity(0.42)) }).bg(ground.tinted(tone, if on { 0.12 } else { 0.05 }))
            .hover(move |card| card.border_color(tone).bg(ground.tinted(tone, if on { 0.12 } else { 0.11 })))
    }

    #[allow(clippy::too_many_arguments)]
    fn map_step(&self, stage: Stage, card: Card, dim: bool, font: f32, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (ground, face, mint) = (Ground::of(look), face(&card, font, self.width), look.tone(Some("mint"), 0));
        let Stage { at, step, tone, on } = stage;
        // Las entradas y las filas compactas llevan el texto al lado del dibujo.
        let row = card.compact || card.entry && self.width > 720.;
        let (radius, gap) = (clamp(self.width * 0.019, 11., 23.), if card.compact { 6. } else if card.entry { if row { 0.48 * font } else { 1. } } else { 4. });
        let digits = || div().flex_none().font_family(MONO).text_size(u(face.digit)).line_height(relative(1.3)).text_color(if card.entry { look.muted } else { tone }).child(number(at));
        let picture = face.art.map(|(wide, tall)| div().flex_none().w(u(wide)).h(u(tall)).flex().items_center().justify_center()
            .child(art(step.icon, card.entry, Paints { line: tone, tone, panel: ground.panel, sheet: ground.sheet }, wide.min(tall * 1.25), window, cx)));
        let taken = if row { face.art.map_or(0., |(wide, _)| wide + gap) + if face.digits == Digits::Inline { face.digit * 1.2 + gap } else { 0. } } else { 0. };
        let bold = Font { weight: FontWeight::SEMIBOLD, ..window.text_style().font() };
        let label = if card.compact { div().min_w_0().max_w(u(face.room - taken)).pb(u(2.)).mb(u(-2.)).text_size(u(face.label)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).text_ellipsis().child(step.label.clone()) } else { balanced(&step.label, bold, face.label, face.room - taken, 2, window) }.line_height(relative(face.line));
        let body = self.step(stage, look, cx).size_full().relative().gap(u(gap)).text_color(look.text)
            .map(|body| if row { body.text_left() } else { body.flex_col().justify_center().text_center() })
            .map(|body| if card.entry {
                body.border_0().rounded_t(u(8.)).pb(u(4.)).focus_visible(move |body| body.bg(look.accent_soft)).when(on, |body| body.bg(ground.tinted(tone, 0.12))).hover(move |body| body.bg(ground.tinted(tone, if on { 0.12 } else { 0.11 })))
                    .child(div().absolute().bottom_0().left_0().right_0().h(u(2.)).bg(if on { mint } else { ground.sheet.blend(mint.opacity(0.65)) }))
            } else { Self::painted(stage, ground, look, body).py(u(6.)).px(u(if card.compact { 9. } else if self.width <= 559. { 0. } else { 4. })) })
            .when(face.digits == Digits::Inline, |body| body.child(digits()))
            .when(face.digits == Digits::Corner, |body| body.child(digits().absolute().top(relative(0.08)).left(relative(0.08))))
            .children(picture).child(label);
        let place = if card.entry { div().child(body) } else { Self::framed(stage, radius, ground, body) };
        let bright = !dim || self.steps[at].is_focused(window);
        place.absolute().left(u(card.x - card.width / 2.)).top(u(card.y - card.height / 2.)).w(u(card.width)).h(u(card.height)).when(!bright, |place| place.opacity(0.34).hover(|place| place.opacity(1.)))
    }

    fn map(&self, plan: &Arc<VisualPlan>, chosen: Chosen, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (map, width, ground) = (self.map.clone(), self.width, Ground::of(look));
        let font = clamp(width * 0.017, 12., 18.);
        let direct = move |plan: &VisualPlan, at: usize| { let link = &plan.links[at]; link.from == chosen.active || link.to == chosen.active };
        let near = |at: usize| at == chosen.active || plan.links.iter().any(|link| link.from == chosen.active && link.to == at || link.to == chosen.active && link.from == at);
        let [mint, gold] = ["mint", "gold"].map(|name| look.tone(Some(name), 0));
        let lines = {
            let (map, plan) = (map.clone(), plan.clone());
            canvas(|_, _, _| (), move |bounds, _, window, _| {
                let by = zoom(window);
                let place = |(x, y): plan_map::Point| bounds.origin + point(px(x * by), px(y * by));
                for (at, route) in map.routes.iter().enumerate() {
                    let direct = direct(&plan, at);
                    let ink = ground.sheet.blend(if route.back { gold } else { mint }.opacity(if direct { 1. } else if chosen.focused { 0.14 } else { 0.74 }));
                    let thick = if direct { clamp(width * 0.0032, 2., 3.4) } else { clamp(width * 0.0022, 1.45, 2.5) };
                    if let Some(line) = pen(&route.path, px(thick * by), route.back.then(|| [px(5. * by), px(6. * by)]), place) { window.paint_path(line, ink); }
                    for [tip, one, other] in &route.arrows {
                        let mut head = PathBuilder::fill();
                        head.add_polygon(&[*tip, *one, *other].map(place), true);
                        let edge = [Stroke::Move(*tip), Stroke::Line(*one), Stroke::Line(*other), Stroke::Line(*tip)];
                        for shape in [head.build().ok(), pen(&edge, px(0.7 * by), None, place)].into_iter().flatten() { window.paint_path(shape, ink); }
                    }
                }
            }).absolute().inset_0().size_full()
        };
        let tags: Vec<_> = map.routes.iter().enumerate().filter_map(|(at, route)| {
            let tag = route.tag.as_ref()?;
            Some(div().absolute().left(u(tag.x - tag.width / 2.)).top(u(tag.y - 9.)).w(u(tag.width)).h(u(18.)).flex().items_center().justify_center().when(chosen.focused && !direct(plan, at), |tag| tag.opacity(0.14))
                .child(div().max_w_full().px(u(4.)).py(u(2.)).rounded(u(5.)).bg(ground.sheet).text_color(if route.back { gold } else { mint }).text_size(u(11.)).line_height(relative(1.25)).font_weight(FontWeight::MEDIUM).truncate().child(tag.label.clone())))
        }).collect();
        let steps: Vec<_> = plan.steps.iter().enumerate().map(|(at, step)| self.map_step(Stage { at, step, tone: look.tone(Some(step.color), at), on: at == chosen.active }, map.cards[at], chosen.focused && !near(at), font, look, window, cx)).collect();
        let small = clamp(width * 0.013, 11., 14.);
        let key = |name: &str, color: Hsla, text: &'static str| div().flex().items_center().gap(u(6.)).child(icon(name, small).w(u(small * 2.)).h(u(small)).text_color(color)).child(text);
        div().relative().bg(ground.sheet).child(dots(look.text.opacity(0.12)))
            .child(div().id("lienzo").w_full().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(&self.scroll).child(div().relative().flex_none().w(u(map.width)).h(u(map.height)).child(lines).children(tags).children(steps)))
            .when(map.routes.iter().any(|route| route.back), |canvas| canvas.child(div().flex().gap(u(16.)).mt(u(-8.)).px(relative(0.03)).pb(u(10.)).text_size(u(small)).text_color(look.muted)
                .child(key("plan-go", mint, "Ida")).child(key("plan-back", gold, "Retorno"))))
    }

    fn list(&self, plan: &VisualPlan, chosen: Chosen, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (ground, small) = (Ground::of(look), self.width <= 559.);
        let edge = if small { 13. } else { 20. };
        let rows: Vec<_> = plan.steps.iter().enumerate().map(|(at, step)| {
            let stage = Stage { at, step, tone: look.tone(Some(step.color), at), on: at == chosen.active };
            let card = Self::painted(stage, ground, look, self.step(stage, look, cx)).w_full().gap(u(6.)).p(u(8.)).pr(u(18.)).text_color(look.text)
                .child(digits(at, 11., stage.tone).ml(u(4.))).child(art(step.icon, false, Paints { line: stage.tone, tone: stage.tone, panel: ground.panel, sheet: ground.sheet }, 53.75, window, cx).into_any_element())
                .child(div().flex_1().min_w_0().ml(u(2.25)).text_size(u(if self.width <= 720. { 13. } else { 14. })).line_height(relative(1.25)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).text_ellipsis().child(step.label.clone()));
            div().flex().map(|row| if small { row.flex_col().gap(u(7.)) } else { row.items_center().gap(u(14.)) })
                .child(Self::framed(stage, 14., ground, card).flex_none().map(|card| if small { card.w_full() } else { card.w(u(((self.width - 40.) * 0.36).max(140.))) }))
                .child(self.targets("de", plan, at, look, cx).flex_1())
        }).collect();
        div().relative().bg(ground.sheet).child(dots(look.text.opacity(0.12))).child(div().relative().flex().flex_col().gap(u(12.)).p(u(edge)).children(rows))
    }

    fn paper(&self, plan: &VisualPlan, chosen: Chosen, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (width, small, tiny) = (self.width, self.width <= 559., self.width <= 440.);
        let (edge, across) = (if width <= 720. { 13. } else { 23. }, columns(plan.steps.len(), width));
        let column = (width - edge * 2. - (across - 1) as f32) / across as f32;
        let steps: Vec<AnyElement> = plan.steps.iter().enumerate().map(|(at, step)| self.paper_step(Stage { at, step, tone: look.tone(Some(step.color), at), on: at == chosen.active }, column, look, window, cx)).collect();
        let face = |family: &'static str, weight: FontWeight| Font { family: family.into(), weight, ..window.text_style().font() };
        let aside = |text: String| spaced(&text.to_uppercase(), face(MONO, FontWeight::NORMAL), 11., 1., f32::MAX, window);
        let ((left, process), (right, count)) = (aside("El proceso".into()), aside(format!("{} etapas", plan.steps.len())));
        let (large, gap) = (if tiny { 21. } else { clamp(width * 0.04, 24., 39.) }, if tiny { 6. } else { 14. });
        let room = width - edge * 2. - if small { gap * 2. } else { gap * 4. + left + right };
        let (wide, headline) = spaced(&plan.headline, face(SERIF, FontWeight::BOLD), large, -0.045 * large, room, window);
        // Si el titular ocupa todo el ancho, no queda sitio para las líneas de los lados.
        let rule = || div().flex_1().h(u(4.)).when(room - wide > 6., |rule| rule.border_t_1().border_b_1().border_color(look.ink));
        let mut bands: Vec<Div> = Vec::new();
        for (at, step) in steps.into_iter().enumerate() {
            if at % across == 0 { bands.push(div().flex().gap(px(1.))); }
            if let Some(band) = bands.pop() { bands.push(band.child(step)); }
        }
        div().bg(look.paper).text_color(look.ink).px(u(edge)).py(u(18.))
            .child(div().flex().items_center().justify_center().gap(u(gap)).when(!small, |mast| mast.child(process.flex_none())).child(rule())
                .child(headline.flex_none().w(u(wide)).line_height(relative(1.13)))
                .child(rule()).when(!small, |mast| mast.child(count.flex_none())))
            .child(div().mt(u(13.)).py(u(if small { 5. } else { 10. })).border_t_1().border_b_1().border_color(look.ink).flex().flex_col().gap(u(if small { 0. } else { 12. })).children(bands))
    }

    fn paper_step(&self, stage: Stage, column: f32, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Stage { at, step, tone, on } = stage;
        let (small, group) = (self.width <= 559., SharedString::from(format!("columna-{at}")));
        let ink = if on { tone } else { look.ink };
        let paints = Paints { line: ink, tone, panel: look.paper, sheet: look.paper };
        let (wide, tall) = if small { (52.5, 42.) } else { (84., 68.) };
        // Al pasar por encima, el dibujo cambia la tinta por el color del paso.
        let picture = div().relative().flex_none().h(u(tall)).flex().items_center().child(div().group_hover(group.clone(), |art| art.opacity(0.)).child(art(step.icon, false, paints, wide, window, cx)))
            .when(!on, |picture| picture.child(div().absolute().inset_0().flex().items_center().opacity(0.).group_hover(group.clone(), |art| art.opacity(1.)).child(art(step.icon, false, Paints { line: tone, ..paints }, wide, window, cx))));
        let digits = digits(at, 11., ink).group_hover(group.clone(), move |text| text.text_color(tone));
        let (large, note, lines) = (clamp(self.width * 0.0245, 17., 24.), if small { 13. } else { 14. }, if small { 2 } else { 3 });
        let caption = if step.caption.is_empty() { &step.detail } else { &step.caption }.replace('\n', " ");
        let serif = |weight: FontWeight, style: FontStyle| Font { family: SERIF.into(), weight, style, ..window.text_style().font() };
        let room = column - if small { 99. } else { 16. };
        let name = balanced(&step.label, serif(FontWeight::BOLD, FontStyle::Normal), large, room, 2, window).line_height(relative(1.16)).text_color(ink).group_hover(group.clone(), move |text| text.text_color(tone));
        let caption = (!caption.is_empty()).then(|| balanced(&caption, serif(FontWeight::NORMAL, FontStyle::Italic), note, room, lines, window).line_height(relative(1.25)));
        let card = self.step(stage, look, cx).group(group).relative().w(u(column)).text_color(look.ink).when(on, |card| card.bg(tone.opacity(0.1)))
            .when(at > 0, |card| card.child(div().absolute().bg(look.ink.opacity(0.36)).map(|line| if small { line.top_0().left_0().right_0().h(px(1.)) } else { line.top(px(-1.)).bottom(px(-1.)).left(px(-2.)).w(px(1.)) })))
            .when(on, |card| card.child(div().absolute().bg(tone).left(px(-1.)).bottom(px(-1.)).map(|bar| if small { bar.top(px(-1.)).w(u(3.)) } else { bar.right(px(-1.)).h(u(3.)) })));
        if small { card.gap(u(7.)).px(u(4.)).py(u(8.)).child(digits.w(u(22.))).child(picture).child(div().flex_1().min_w_0().flex().flex_col().gap(u(3.)).text_left().child(name).children(caption)).into_any_element() }
        else { card.flex_col().justify_start().gap(u(6.)).px(u(7.)).py(u(11.)).text_center().child(digits).child(picture).child(name).children(caption).into_any_element() }
    }

    /// A dónde se va desde un paso, con lo que dice cada flecha.
    fn targets(&self, name: &'static str, plan: &VisualPlan, from: usize, look: Look, cx: &mut Context<Self>) -> Div {
        let ground = Ground::of(look);
        div().min_w_0().flex().flex_wrap().gap(u(6.)).children(plan.destinations(from).into_iter().enumerate().map(|(at, (to, said))| {
            let (step, tone) = (&plan.steps[to], look.tone(Some(plan.steps[to].color), to));
            let both = both_ways(plan, from, to, said);
            let label = format!("{}{} {}. {}", if said.is_empty() { String::new() } else { format!("{said}. ") }, if both { "Ida y vuelta con la etapa" } else { "Ir a la etapa" }, to + 1, step.label);
            press((name, from * 100 + at), label, look).max_w_full().gap(u(6.)).min_h(u(29.)).px(u(8.)).py(u(5.)).rounded(u(12.)).text_size(u(12.)).line_height(relative(1.25)).text_color(tone).bg(ground.tinted(tone, 0.07)).hover(move |target| target.bg(ground.tinted(tone, 0.15)))
                .when(!said.is_empty(), |target| target.child(div().min_w_0().text_color(look.muted).child(said.to_string())))
                .child(icon(if both { "plan-both" } else { "arrow-right" }, 14.)).child(div().min_w_0().child(format!("{} · {}", number(to), step.label)))
                .on_click(cx.listener(move |panel, _, _, cx| panel.go(to, cx)))
        }))
    }

    /// El detalle de un paso. Los nombres de sus vecinos llevan a ellos.
    fn reading(&self, plan: &VisualPlan, words: &[Mention], look: Look, cx: &mut Context<Self>) -> Div {
        let size = if self.width <= 559. { 13. } else { 14. };
        let text = div().text_size(u(size)).text_color(look.muted);
        if words.iter().all(|(_, stage)| stage.is_none()) { return text.child(words.iter().map(|(text, _)| text.as_str()).collect::<String>()); }
        // Cada palabra por separado, para que un nombre pueda ir en medio de una línea y cogerse con el teclado.
        let mut lines = vec![Vec::new()];
        for (at, (part, stage)) in words.iter().enumerate() {
            let Some(stage) = *stage else {
                for (at, line) in part.split('\n').enumerate() {
                    if at > 0 { lines.push(Vec::new()); }
                    if let Some(last) = lines.last_mut() { last.extend(line.split_inclusive(' ').map(|word| div().child(word.to_string()).into_any_element())); }
                }
                continue;
            };
            let (tone, label) = (look.tone(Some(plan.steps[stage].color), stage), format!("Ir a {}", plan.steps[stage].label));
            let name = tip(press(("nombre", at), label.clone(), look), label).max_w_full().border_0().rounded(u(4.)).font_weight(FontWeight::SEMIBOLD).text_color(tone).hover(|name| name.underline()).focus_visible(move |name| name.bg(tone.opacity(0.18)))
                .child(part.clone()).on_click(cx.listener(move |panel, _, _, cx| panel.go(stage, cx)));
            if let Some(last) = lines.last_mut() { last.push(name.into_any_element()); }
        }
        text.flex().flex_col().children(lines.into_iter().map(|line| div().min_h(u(size * 1.45)).flex().flex_wrap().children(line)))
    }

    fn detail(&self, plan: &VisualPlan, board: (Chosen, &[Mention], bool), look: Look, cx: &mut Context<Self>) -> Div {
        let (chosen, words, moved) = board;
        let (at, last, small, narrow) = (chosen.active, plan.steps.len() - 1, self.width <= 559., self.width <= 720.);
        let (step, tone, mint) = (&plan.steps[at], look.tone(Some(plan.steps[at].color), at), look.tone(Some("mint"), 0));
        let told = detail(step);
        // Los destinos que el texto ya nombra no se repiten, salvo que la flecha diga algo más.
        let more = plan.destinations(at).iter().any(|(to, said)| !said.is_empty() || both_ways(plan, at, *to, said) || !words.iter().any(|(_, stage)| *stage == Some(*to)));
        let button = |id: &'static str, label: &'static str, help: &'static str| tip(press(id, label, look), help).justify_center().min_w(u(32.)).h(u(32.)).rounded(u(12.)).border_color(look.border).text_color(look.muted);
        let over = move |button: StyleRefinement| button.bg(look.hover).text_color(look.text);
        let turn = |id: &'static str, label: &'static str, back: bool, to: usize, stop: bool, cx: &mut Context<Self>| {
            let mark = icon("chevron", 16.);
            off(button(id, label, label), stop).when(stop, |button| button.opacity(0.35).hover(|button| button)).when(!stop, |button| button.hover(over).on_click(cx.listener(move |panel, _, _, cx| panel.go(to, cx))))
                .child(if back { mark.with_transformation(Transformation::rotate(percentage(0.5))) } else { mark })
        };
        let focus = (chosen.view == View::Map).then(|| button("enfocar", "Enfocar conexiones directas", "Destacar las entradas y salidas de esta etapa").aria_toggled(chosen.focused.into()).gap(u(6.)).font_family(crate::look::SANS).text_size(u(13.)).font_weight(FontWeight::MEDIUM)
            .when(!small, |button| button.px(u(11.)).mr(u(6.))).map(|button| if chosen.focused { button.text_color(mint).border_color(mint).bg(mint.opacity(0.09)).hover(|button| button) } else { button.hover(over) })
            .child(icon("plan-focus", 17.)).when(!small, |button| button.child("Enfocar"))
            .on_click(cx.listener(|panel, _, _, cx| panel.board.update(cx, |board, cx| board.choose(|chosen| chosen.focused = !chosen.focused, cx)))));
        let controls = div().flex_none().flex().items_center().gap(u(if small { 5. } else { 10. })).font_family(MONO).text_size(u(12.)).text_color(look.muted).children(focus)
            .child(turn("anterior", "Etapa anterior", true, at.saturating_sub(1), at == 0, cx)).when(!small, |controls| controls.child(format!("{} / {}", at + 1, last + 1))).child(turn("siguiente", "Etapa siguiente", false, last.min(at + 1), at == last, cx));
        let heading = div().flex_1().min_w_0().flex().flex_wrap().items_center().gap(u(8.)).text_size(u(if small { 14. } else { 15. })).font_weight(FontWeight::SEMIBOLD).child(digits(at, 13., tone).font_weight(FontWeight::NORMAL)).child(div().min_w_0().child(step.label.clone()))
            .when(!step.owner.is_empty(), |heading| heading.child(div().px(u(8.)).py(u(3.)).rounded(u(6.)).bg(tone.opacity(0.1)).text_color(tone).text_size(u(12.)).child(step.owner.clone())));
        let (pad, side) = if narrow { (14., 14.) } else { (17., 19.) };
        div().border_t_1().border_color(look.border).px(u(side)).pt(u(pad)).pb(u(if self.large { pad - FOOT } else { pad })).flex().flex_col().gap(u(10.))
            .child(div().flex().items_center().gap(u(if narrow { 10. } else { 16. })).child(heading).child(controls))
            // Se lee en voz alta al cambiar de paso, no al aparecer.
            .child(LiveRegion::new("lectura", if moved { format!("Etapa {}. {}. {told}", at + 1, step.label) } else { String::new() }).absolute().size_0().overflow_hidden())
            .when(!told.is_empty(), |detail| detail.child(self.reading(plan, words, look, cx)))
            .when(more, |detail| detail.child(self.targets("a", plan, at, look, cx)))
    }

    fn header(&self, plan: &VisualPlan, view: View, look: Look, cx: &mut Context<Self>) -> Div {
        let (narrow, small, tiny) = (self.width <= 720., self.width <= 559., self.width <= 440.);
        let (mint, large) = (look.tone(Some("mint"), 0), self.large);
        let switch = [(View::Map, "Mapa", "plan-map"), (View::List, "Lista", "lines"), (View::Paper, "Periódico", "plan-paper")].map(|(to, label, name)| {
            let on = view == to;
            press(label, label, look).aria_toggled(on.into()).justify_center().gap(u(6.)).px(u(if tiny { 3. } else if narrow { 8. } else { 11. })).py(u(6.)).rounded(u(12.)).when(small, |tab| tab.flex_1()).text_size(u(13.)).line_height(relative(1.25)).font_weight(FontWeight::MEDIUM)
                .text_color(if on { look.text } else { look.muted }).when(on, |tab| tab.bg(look.selected)).hover(move |tab| tab.bg(if on { look.selected } else { look.hover }).text_color(look.text))
                .when(!tiny, |tab| tab.child(icon(name, 17.).when(on && to == View::Map, |mark| mark.text_color(mint)))).child(label)
                .on_click(cx.listener(move |panel, _, _, cx| panel.board.update(cx, |board, cx| board.choose(|chosen| chosen.view = to, cx))))
        });
        let label = if large { "Cerrar vista ampliada" } else { "Ampliar el plan" };
        let tool = tip(press("ampliar", label, look).track_focus(&self.tool), label).justify_center().size(u(32.)).rounded(u(12.)).text_color(look.muted).hover(move |tool| tool.bg(look.hover).text_color(look.text))
            .child(if large { icon("close", 16.) } else { icon("plan-expand", 17.) }).on_click(cx.listener(move |panel, _, window, cx| if large { window.close_dialog(cx) } else { panel.enlarge(window, cx) }));
        div().flex_none().min_h(u(61.)).flex().items_center().gap(u(if narrow { 8. } else { 12. })).when(small, |header| header.flex_wrap()).py(u(11.)).pl(u(if narrow { 13. } else { 19. })).pr(u(if narrow { 13. } else { 14. })).border_b_1().border_color(look.border)
            .child(div().flex_1().min_w_0().flex().items_center().gap(u(10.)).text_size(u(if small { 15. } else { 16. })).line_height(relative(1.3)).font_weight(FontWeight::SEMIBOLD).child(icon("plan-map", 19.).text_color(mint)).child(div().min_w_0().child(plan.title.clone())))
            .map(|header| {
                let switch = div().id("vista").role(Role::Group).aria_label("Vista del plan").flex_none().flex().gap(u(2.)).p(u(3.)).rounded(u(12.)).border_1().border_color(look.border).bg(Ground::of(look).sheet).when(small, |switch| switch.w_full()).children(switch);
                if small { header.child(tool).child(switch) } else { header.child(switch).child(tool) }
            })
    }
}

/// Un enlace que va y vuelve.
fn both_ways(plan: &VisualPlan, from: usize, to: usize, said: &str) -> bool {
    plan.links.iter().any(|link| link.both_ways && link.label == said && (link.from == from && link.to == to || link.to == from && link.from == to))
}

fn digits(at: usize, size: f32, color: Hsla) -> Div { div().flex_none().font_family(MONO).text_size(u(size)).line_height(relative(1.3)).text_color(color).child(number(at)) }

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (plan, chosen, words, moved) = { let board = self.board.read(cx); (board.plan.clone(), board.chosen, board.words.clone(), board.moved) };
        let view = match chosen.view { View::Map => self.map(&plan, chosen, look, window, cx), View::List => self.list(&plan, chosen, look, window, cx), View::Paper => self.paper(&plan, chosen, look, window, cx) };
        let body = div().flex().flex_col().child(view.flex_none()).child(self.detail(&plan, (chosen, &words, moved), look, cx).flex_none());
        let (me, large) = (cx.entity().downgrade(), self.large);
        div().id("diagrama").role(Role::Group).aria_label(plan.title.clone()).relative().w_full().flex().flex_col().rounded(u(18.)).border_1().border_color(look.strong).bg(look.elevated)
            .text_color(look.text).text_size(u(14.)).line_height(relative(1.45)).font_weight(FontWeight::NORMAL)
            // Lo que se adapta al sitio depende del ancho, que no se sabe hasta pintarlo: si no era el que se esperaba, se pinta otra vez.
            .on_prepaint(move |bounds, window, cx| {
                let by = zoom(window);
                let width = bounds.size.width.as_f32() / by;
                let Some(panel) = me.upgrade() else { return };
                { let panel = panel.read(cx); if (panel.width - width).abs() < 0.5 && panel.zoom == by { return; } }
                if !large { cx.default_global::<Memory>().width = Some(width); }
                panel.update(cx, |panel, cx| panel.fit(width, by, cx));
                window.on_next_frame(move |_, cx| panel.update(cx, |_, cx| cx.notify()));
            })
            .child(self.header(&plan, chosen.view, look, cx))
            // Ampliado, la cabecera se queda y lo demás se desplaza si no cabe. Al desplazarse se recorta en recto: la franja de abajo,
            // que sale del margen del detalle, deja las esquinas redondeadas a salvo.
            .map(|panel| if large { panel.max_h(window.viewport_size().height - px(32. * zoom(window))).child(body.id("cuerpo").flex_1().min_h_0().overflow_y_scroll()).child(div().flex_none().h(u(FOOT))) } else { panel.child(body) })
    }
}

/// El bloque de un diagrama, con su código debajo por si se quiere ver. `live`: la respuesta aún está llegando.
pub fn diagram(node: &MarkdownNode, live: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let (look, at) = (Look::of(cx), node.source_range().map_or(0, |range| range.start));
    let Some(drawing) = node.data::<Drawing>() else { return div().into_any_element() };
    let Some(plan) = &drawing.plan else { return if live { div().id(("preparando", at)).role(Role::Status).child("Preparando el mapa…").into_any_element() } else { code_view(&drawing.code, at, window, cx) } };
    let key = ElementId::from(SharedString::from(format!("diagrama-{at}-{:x}", drawing.seed)));
    let panel = window.use_keyed_state(key.clone(), cx, |window, cx| {
        let place = window.with_global_id(key, |place, _| place.clone());
        let width = cx.try_global::<Memory>().and_then(|memory| memory.width).unwrap_or(WIDTH - SIDE * 2. - 2.);
        let board = cx.new(|cx| Board::new(plan.clone(), place, cx));
        Panel::new(board, false, width, zoom(window), cx)
    });
    let shown = window.use_keyed_state(("ver-codigo", at), cx, |_, _| false);
    let (open, label) = (*shown.read(cx), if drawing.mermaid { "Ver original Mermaid" } else { "Ver código del plan" });
    let mark = icon("triangle", 9.).when(open, |mark| mark.with_transformation(Transformation::rotate(percentage(0.25))));
    // Pulsar aquí no empieza a seleccionar el texto del mensaje, que además se quedaría con el foco.
    div().w_full().flex().flex_col().items_start().on_mouse_down(MouseButton::Left, |_, _, cx| GlobalState::suppress_text_selection(cx)).child(panel)
        .child(press(("codigo-del-plan", at), label, look).aria_expanded(open).gap(u(3.)).my(u(5.)).rounded(u(4.)).text_size(u(12.)).text_color(look.muted).child(mark).child(label).on_click(move |_, _, cx| shown.update(cx, |shown, cx| { *shown = !*shown; cx.notify(); })))
        .when(open, |block| block.child(code_view(&drawing.code, at, window, cx))).into_any_element()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    const PLAN: &str = r#"{"title":"Compra","steps":[{"label":"Cesta","icon":"web"},{"label":"Pago","icon":"data"},{"label":"Envío","icon":"mail"}],"links":[[1,2],[2,3,"pagado"],[3,1,"otra vez"]]}"#;

    fn code(language: &str, text: &str) -> Code { Code { language: language.into(), text: text.to_string().into() } }
    fn card(width: f32, compact: bool, entry: bool) -> Card { Card { x: 100., y: 100., width, height: 126., entry, compact } }

    #[test]
    fn a_block_is_drawn_only_once_its_fence_is_closed() {
        let read = |language: &str, text: &str, end: &str| read(code(language, text), &format!("```{language}\n{text}\n{end}")).ok().map(|drawing| drawing.plan.is_some());
        assert_eq!(read("trex-map", PLAN, "```"), Some(true));
        // A medio llegar se avisa en vez de enseñar el código.
        assert_eq!(read("trex-map", &PLAN[..60], ""), Some(false));
        assert_eq!(read("trex-map", PLAN, "``"), Some(false));
        assert_eq!(read("trex-map", "{}", "```"), None);
        assert_eq!(read("mermaid", "flowchart LR\nA[Uno] --> B[Dos]", "```"), Some(true));
        assert_eq!(read("mermaid", "flowchart LR\nA[Uno] --> B[Dos]", ""), None);
        assert_eq!(read("mermaid", "pie\n\"a\": 1", "```"), None);
        assert_eq!(read("json", PLAN, "```"), None);
    }

    #[test]
    fn a_fence_is_closed_by_its_own_mark_at_least_as_long() {
        assert!(closed("~~~~x\na\n~~~~", "a") && closed("> ```x\n> a\n> ```".trim_start_matches("> "), "a") && closed("```x\na\n````  ", "a"));
        assert!(!closed("````x\na\n```", "a\n```") && !closed("```x\na\n~~~", "a\n~~~") && !closed("```x\n    ```", "    ```") && !closed("```x", "") && !closed("", ""));
    }

    #[test]
    fn every_route_of_a_plan_can_be_drawn_at_any_width() {
        let plan = parse_visual_plan(PLAN).unwrap();
        for width in [280., 520., 722., 1138.] {
            let map = plan_map(&plan, width);
            assert_eq!(map.routes.iter().map(|route| route.back).collect::<Vec<_>>(), [false, false, true]);
            for route in &map.routes { assert!(pen(&route.path, px(2.), route.back.then_some([px(5.), px(6.)]), |(x, y)| point(px(x), px(y))).is_some(), "{width}"); }
        }
    }

    #[test]
    fn a_card_drops_what_does_not_fit_in_it() {
        let wide = face(&card(129.5, false, false), 12.28, 722.);
        assert_eq!((wide.digits, wide.label), (Digits::Corner, 12.28 - 0.27));
        assert_eq!(face(&card(88., false, false), 12., 722.).digits, Digits::Inline);
        assert_eq!(face(&card(200., true, false), 12., 722.).art, Some((31., 29.)));
        let narrow = face(&card(120., true, false), 12., 500.);
        assert_eq!((narrow.art, narrow.digits), (None, Digits::Hidden));
        assert_eq!(face(&card(130., false, true), 12., 700.).digits, Digits::Hidden);
    }

    #[test]
    fn arrow_keys_stop_at_both_ends() {
        assert_eq!(["right", "down", "left", "up", "home", "end", "a"].map(|key| moved(key, 0, 2)), [Some(1), Some(1), Some(0), Some(0), Some(0), Some(2), None]);
        assert_eq!(["right", "left"].map(|key| moved(key, 2, 2)), [Some(2), Some(1)]);
    }

    #[test]
    fn the_map_slides_only_to_a_card_that_is_not_fully_seen() {
        let at = |x: f32| slide(&Card { x, ..card(100., false, false) }, 0., 500., 900.);
        assert_eq!([at(100.), at(450.), at(460.), at(850.)], [None, None, Some(210.), Some(400.)]);
    }

    #[test]
    fn a_headline_shares_its_words_between_its_lines() {
        let words = [30., 30., 30., 30., 20.].map(|bare| (bare, bare + 10.));
        assert_eq!(rows(&words, 180.), [0, 0, 0, 0, 0]);
        assert_eq!(rows(&words, 150.), [0, 0, 0, 0, 1]);
        let room = narrowest(&words, 150.);
        assert!((room - 100.).abs() < 0.1);
        assert_eq!(rows(&words, room), [0, 0, 1, 1, 1]);
        // Una palabra que no cabe no parte las demás.
        assert_eq!(rows(&words, 10.), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn the_newspaper_has_as_many_columns_as_fit() {
        assert_eq!([(3, 722.), (8, 722.), (8, 700.), (2, 700.), (8, 500.)].map(|(count, width)| columns(count, width)), [3, 5, 4, 2, 1]);
    }
}
