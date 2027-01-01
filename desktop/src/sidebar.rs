//! La barra lateral: los proyectos con sus chats, General, el buscador y el filtro. Plegada, asoma al acercar el puntero al borde.
//! De `src/components/{Sidebar,ProjectItem,SessionItem,GeneralItem,ProjectFilter}.tsx`. Lo que se hace con cada cosa está en
//! [`crate::nav`]; aquí solo se dibuja y se recoge.
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::strata::strata;
use trex_engine::chat::subagents::{Branch, NativeStatus};
use trex_engine::config::Project;
use trex_engine::Provider;
use trex_protocol::SessionStatus;

use crate::explore;
use crate::far;
use crate::home::{emblem, product, Home, Open, State};
use crate::link::run;
use crate::look::{icon, Look, MONO};
use crate::memo::Memo;
use crate::nav::{self, Inside, Place};
use crate::over::{self, Item, Line};
use crate::reveal::{watch, Edge, Reveal};
use crate::settings::Page;
use crate::shell;
use crate::servers;
use crate::shelf::{activity, fold, found, is_general, own, sections, theirs, usual_profile, Filter, Mode, GENERAL_ID};
use crate::shortcuts::{label as keys, Shortcuts};
use crate::talk::child;
use crate::talk::media::data_url;
use crate::talk::setup;
use crate::ui::{button, chevron, field, icon_button, off, press, scratch, shadow, tip, u, Kind, Opener, Pressable};
use crate::updates;

const WIDTH: f32 = 246.;
const RANGE: (f32, f32) = (180., 520.);
/// Con menos, los márgenes se aprietan.
const COMPACT: f32 = 220.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort { Project, Chat, Server }

/// Una fila que se arrastra para cambiarla de sitio. `group` es donde se puede soltar: su sección o su proyecto.
#[derive(Debug, Clone, PartialEq)]
struct Row { sort: Sort, group: String, id: String, label: SharedString }

/// El divisor que cambia el ancho.
struct Divider;

pub struct Sidebar {
    home: Entity<Home>,
    place: Entity<Place>,
    pub reveal: Entity<Reveal>,
    search: Entity<InputState>,
    /// Lo que se busca dentro del filtro de proyectos.
    sieve: Entity<InputState>,
    width: f32,
    pub folded: bool,
    editing: Option<(Sort, String, Entity<InputState>)>,
    /// Junto a qué fila caería lo que se arrastra, y si detrás.
    mark: Option<(Row, bool)>,
    /// El logo de cada carpeta: `None` si se buscó y no tiene.
    logos: HashMap<String, Option<Arc<Image>>>,
    seeking: bool,
    saving: Option<Task<()>>,
    scroll: ScrollHandle,
    /// El proyecto y el chat que se ven, y si falta llevar la lista hasta su fila.
    spot: (Option<String>, Option<String>),
    astray: Rc<Cell<bool>>,
    /// Los chats con sus subagentes plegados.
    shut: HashSet<String>,
}

struct Ghost(SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        div().h(u(32.)).px(u(12.)).max_w(u(240.)).flex().items_center().rounded(u(12.)).border_1().border_color(look.floating).bg(look.elevated).shadow(shadow(look)).text_size(u(13.)).text_color(look.text).child(div().truncate().child(self.0.clone()))
    }
}

impl Render for Divider { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { Empty } }

impl Sidebar {
    pub fn new(home: Entity<Home>, place: Entity<Place>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar"));
        let sieve = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar proyecto…"));
        for input in [&search, &sieve] { cx.observe(input, |_, _, cx| cx.notify()).detach(); }
        cx.observe(&place, |_, _, cx| cx.notify()).detach();
        cx.observe(&home, |bar, _, cx| { bar.seek_logos(cx); cx.notify(); }).detach();
        let me = cx.entity().downgrade();
        let reveal = cx.new(|_| Reveal::new(Edge::Left, 0., (70, 340), move |window, cx| over::busy(cx) || cx.has_active_drag() || me.upgrade().is_some_and(|bar| bar.read(cx).writing(window, cx))));
        cx.observe(&reveal, |_, _, cx| cx.notify()).detach();
        let kept = Memo::get("barra", cx);
        let width = kept.as_ref().and_then(|kept| kept["ancho"].as_f64()).map_or(WIDTH, |width| (width as f32).clamp(RANGE.0, RANGE.1));
        let folded = kept.is_some_and(|kept| kept["plegada"] == true);
        reveal.update(cx, |reveal, cx| reveal.enable(folded, None, window, cx));
        Self { home, place, reveal, search, sieve, width, folded, editing: None, mark: None, logos: HashMap::new(), seeking: false, saving: None, scroll: ScrollHandle::new(), spot: (None, None), astray: Rc::default(), shut: HashSet::new() }
    }

    /// Se está escribiendo en ella: no se esconde.
    fn writing(&self, window: &Window, cx: &App) -> bool { self.editing.is_some() || self.search.focus_handle(cx).is_focused(window) }

    /// Se ve, fija o asomada.
    pub fn visible(&self, cx: &App) -> bool { !self.folded || self.reveal.read(cx).shown }

    /// Lo que le quita al resto de la ventana.
    pub fn room(&self) -> f32 { if self.folded { 0. } else { self.width } }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folded = !self.folded;
        let folded = self.folded;
        self.reveal.update(cx, |reveal, cx| reveal.enable(folded, None, window, cx));
        self.save(cx);
        cx.notify();
    }

    /// Lleva el teclado al buscador, abriendo la barra si hace falta.
    pub fn seek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folded { self.reveal.update(cx, |reveal, cx| reveal.show(cx)); }
        self.search.update(cx, |search, cx| search.focus(window, cx));
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) { if !self.search.read(cx).value().is_empty() { self.search.update(cx, |search, cx| search.set_value("", window, cx)); } }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.saving = Some(cx.spawn(async move |bar, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = bar.update(cx, |bar, cx| Memo::set("barra", json!({ "ancho": bar.width, "plegada": bar.folded }), cx));
        }));
    }

    /// Busca el logo de las carpetas que aún no se miraron, de una en una: recorrerlas cuesta disco.
    fn seek_logos(&mut self, cx: &mut Context<Self>) {
        if self.seeking { return; }
        self.seeking = true;
        cx.spawn(async move |bar, cx| loop {
            let Ok(Some((path, answer))) = bar.update(cx, |bar, cx| {
                let path = everyone(bar.home.read(cx)).into_iter().map(|project| &project.path).find(|path| !bar.logos.contains_key(*path)).cloned();
                bar.seeking = path.is_some();
                path.map(|path| { let answer = run("project_icon", json!({ "path": path }), cx); (path, answer) })
            }) else { return };
            let logo = match answer.await { Ok(Ok(url)) => url.as_str().and_then(data_url), _ => None };
            if bar.update(cx, |bar, cx| { if logo.is_some() { cx.notify(); } bar.logos.insert(path, logo); }).is_err() { return; }
        }).detach();
    }

    // --- Cambiar nombres y orden ----------------------------------------------------------

    pub fn renaming(&self) -> bool { self.editing.is_some() }

    fn rename(&mut self, sort: Sort, id: String, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = name.to_string();
        let input = cx.new(|cx| { let mut input = InputState::new(window, cx); input.set_value(name.clone(), window, cx); input });
        cx.subscribe_in(&input, window, move |bar, input, event: &InputEvent, _, cx| if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            let Some((sort, id, _)) = bar.editing.take() else { return };
            let value = input.read(cx).value().trim().to_string();
            if !value.is_empty() && value != name { match sort { Sort::Project => nav::rename_project(&id, &value, cx), Sort::Chat => nav::rename_chat(&id, &value, cx), Sort::Server => servers::rename(&id, &value, cx) } }
            cx.notify();
        }).detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        window.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx);
        self.editing = Some((sort, id, input));
        cx.notify();
    }

    fn name_field(&self, sort: Sort, id: &str, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let (_, _, input) = self.editing.as_ref().filter(|(kind, edited, _)| *kind == sort && edited == id)?;
        Some(div().flex_1().min_w_0().h(u(26.)).px(u(6.)).flex().items_center().rounded(u(6.)).border_1().border_color(look.accent_strong).bg(look.surface)
            .capture_key_down(cx.listener(|bar, event: &KeyDownEvent, window, cx| if event.keystroke.key == "escape" { bar.editing = None; window.blur(cx); cx.notify(); cx.stop_propagation(); }))
            .child(Input::new(input).appearance(false).bordered(false).p_0().h(u(22.)).text_size(u(13.)).aria_label(match sort { Sort::Project => "Nombre del proyecto", Sort::Chat => "Nombre de la sesión", Sort::Server => "Nombre del servidor" })))
    }

    fn drop_beside(&mut self, moved: &Row, beside: &Row, after: bool, cx: &mut App) {
        match moved.sort { Sort::Project => nav::move_project(&moved.id, &beside.id, after, cx), Sort::Chat => nav::move_chat(&moved.id, &beside.id, after, cx), Sort::Server => {} }
    }

    /// Lo que se agarra de una fila: arrastrarla, o Alt con las flechas. Sin vecinas no hay nada que ordenar.
    fn grip(&self, name: Pressable, row: &Row, around: (Option<Row>, Option<Row>), cx: &mut Context<Self>) -> Pressable {
        if around.0.is_none() && around.1.is_none() { return name; }
        let moved = row.clone();
        name.aria_keyshortcuts("Alt+ArrowUp Alt+ArrowDown").on_drag(row.clone(), |row, _, _, cx| { let label = row.label.clone(); cx.new(|_| Ghost(label)) })
            .on_key_down(cx.listener(move |bar, event: &KeyDownEvent, _, cx| {
                let held = event.keystroke.modifiers;
                if !held.alt || held.control || held.shift || held.platform || event.is_held { return; }
                let (beside, after) = match event.keystroke.key.as_str() { "up" => (&around.0, false), "down" => (&around.1, true), _ => return };
                if let Some(beside) = beside { bar.drop_beside(&moved, beside, after, cx); }
                cx.stop_propagation();
            }))
    }

    /// Donde se puede soltar otra fila de su grupo. `head` es lo que mide su cabecera: por debajo de su mitad, va detrás.
    fn target(&self, place: Div, row: &Row, head: f32, look: Look, cx: &mut Context<Self>) -> Div {
        let here = row.clone();
        let mark = self.mark.as_ref().filter(|(beside, _)| beside == row && cx.has_active_drag()).map(|(_, after)| *after);
        place.relative().on_drag_move(cx.listener(move |bar, event: &DragMoveEvent<Row>, window, cx| {
            let (at, moved) = (event.event.position, event.drag(cx));
            let fits = event.bounds.contains(&at) && moved.sort == here.sort && moved.group == here.group && moved.id != here.id;
            let next = fits.then(|| (here.clone(), at.y >= event.bounds.top() + u(head / 2.).to_pixels(window.rem_size())));
            if (fits || bar.mark.as_ref().is_some_and(|(beside, _)| *beside == here)) && bar.mark != next { bar.mark = next; cx.notify(); }
        })).when_some(mark, |place, after| place.child(div().absolute().left(u(4.)).right(u(4.)).h(px(2.)).rounded_full().bg(look.accent_strong).map(|line| if after { line.bottom_0() } else { line.top_0() })))
    }

    // --- Lo que se ve ---------------------------------------------------------------------

    fn head(&self, shortcuts: &Shortcuts, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.folded { "Fijar barra lateral" } else { "Ocultar barra lateral" };
        let pad = if self.width <= COMPACT { 14. } else { 20. };
        div().flex_none().flex().items_center().gap(u(10.)).h(u(56.)).pl(u(pad)).pr(u(pad.min(12.))).window_control_area(WindowControlArea::Drag)
            .child(skull(22., look)).child(div().flex_1().min_w_0().truncate().font_family(MONO).font_weight(FontWeight::SEMIBOLD).text_size(u(19.)).child("trex"))
            .child(tip(press("plegar-barra", label, look), format!("{label} ({})", keys(shortcuts.get("toggleSidebar")))).aria_expanded(!self.folded).justify_center().size(u(28.)).rounded(u(12.)).text_color(look.dim)
                .hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("panel", 17.)).on_click(cx.listener(|bar, _, window, cx| bar.toggle(window, cx))))
    }

    fn finder(&self, shortcuts: &Shortcuts, general: bool, look: Look, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (here, empty) = (self.search.focus_handle(cx).contains_focused(window, cx), self.search.read(cx).value().is_empty());
        let hint = div().flex_none().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(keys(shortcuts.get("focusSearch")));
        div().flex_none().pt(u(6.)).pb(u(if general { 12. } else { 18. })).px(u(if self.width <= COMPACT { 10. } else { 12. })).child(
            div().group("buscador").h(u(37.)).pl(u(10.)).pr(u(8.)).flex().items_center().gap(u(8.)).rounded(u(12.)).border_1()
                .map(|field| if here { field.border_color(look.accent_strong).bg(look.surface).shadow(vec![BoxShadow { color: look.accent.opacity(0.14), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(3.), inset: false }]) } else { field.border_color(transparent_black()).bg(look.hover) })
                .capture_key_down(cx.listener(|bar, event: &KeyDownEvent, window, cx| if event.keystroke.key == "escape" { bar.clear(window, cx); window.blur(cx); cx.stop_propagation(); }))
                .child(icon("search", 15.).text_color(if here { look.muted } else { look.dim }))
                .child(div().flex_1().min_w_0().child(Input::new(&self.search).appearance(false).bordered(false).p_0().h(u(30.)).text_size(u(13.)).aria_label("Buscar proyectos y sesiones")))
                .map(|field| if !empty { field.child(icon_button("limpiar-busqueda", "close", "Limpiar búsqueda", 24., look).mr(u(-4.)).on_click(cx.listener(|bar, _, window, cx| { bar.clear(window, cx); bar.search.update(cx, |search, cx| search.focus(window, cx)); }))) }
                    else if self.width > COMPACT { field.child(hint.map(|hint| if here { hint } else { hint.opacity(0.).group_hover("buscador", |hint| hint.opacity(1.)) })) } else { field }))
    }

    /// El icono de un proyecto: su logo si lo tiene o su carpeta con sus estratos.
    fn emblem(&self, project: &Project, active: bool, look: Look) -> AnyElement {
        if is_general(&project.id) { return icon("camp", 18.).text_color(look.text).into_any_element(); }
        let ink = if active { look.text } else { look.muted };
        match self.logos.get(&project.path) {
            Some(Some(logo)) => img(logo.clone()).size(u(18.)).rounded(u(4.)).object_fit(ObjectFit::Contain).opacity(if active { 1. } else { 0.82 }).into_any_element(),
            _ => folder(&project.id, 18., ink).into_any_element(),
        }
    }

    /// La fila de un proyecto o de General.
    #[expect(clippy::too_many_arguments, reason = "todo sale de dibujar la lista una vez")]
    fn project(&self, project: &Project, chats: &[&Open], open: bool, here: bool, row: &Row, around: (Option<Row>, Option<Row>), look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, name, general) = (project.id.clone(), SharedString::from(project.name.clone()), is_general(&project.id));
        let (doing, some) = (activity(chats.iter().copied()), !chats.is_empty());
        let state = match (doing, general) {
            (SessionStatus::Working, true) => "Hay un agente trabajando en General", (SessionStatus::Needs, true) => "Un agente espera tu respuesta en General",
            (SessionStatus::Working, _) => "Hay un agente trabajando en este proyecto", (SessionStatus::Needs, _) => "Un agente espera tu respuesta en este proyecto", _ => "",
        };
        let mut help = if general { "General · fuera de tus proyectos".to_string() } else { format!("{name}\n{}", far::bare(&project.path)) };
        if !state.is_empty() { help = format!("{help}\n{state}"); }
        if !general { help.push_str("\nDoble clic para renombrar"); if around.0.is_some() || around.1.is_some() { help.push_str("\nArrastra para ordenar · Alt + ↑ / ↓"); } }
        let group = SharedString::from(format!("proyecto-{id}"));
        let shown = doing == SessionStatus::Needs || doing == SessionStatus::Working && !open;
        let mark = shown.then(|| if doing == SessionStatus::Working { scratch("trabajando", 11., look.accent_strong, window, cx).into_any_element() } else { icon("alert", 12.).text_color(look.warn).into_any_element() });
        let turn = { let id = id.clone(); move |cx: &mut App| nav::unfold(&id, !open, cx) };
        let fold_mark = some.then(|| {
            let turn = turn.clone();
            press("abrir", format!("{} sesiones de {name}", if open { "Contraer" } else { "Expandir" }), look).aria_expanded(open).justify_center().w(u(16.)).h(u(28.)).rounded(u(4.)).text_color(if here && !open { look.accent_strong } else { look.dim })
                .hover(move |mark| mark.text_color(look.text)).child(chevron(open, 13., if here && !open { look.accent_strong } else { look.dim })).on_click(move |_, _, cx| { turn(cx); cx.stop_propagation(); })
        });
        let title = {
            let (id, text) = (id.clone(), name.clone());
            let base = tip(press("nombre", name.clone(), look), help).when(!state.is_empty(), |title| title.aria_description(state)).flex_1().min_w_0().h(u(32.)).gap(u(6.)).rounded(u(8.)).text_size(u(14.)).font_weight(if here { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if here || general { look.text } else { look.muted }).child(div().min_w_0().truncate().child(name.clone()))
                .when(mark.is_some() || project.favorite && self.width > COMPACT, |title| title.child(div().flex_1()))
                .children(mark).when(project.favorite && self.width > COMPACT, |title| title.child(icon("star", 11.).text_color(look.accent_strong)))
                .on_click(cx.listener(move |bar, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    nav::choose(&id, cx);
                    if some && (here || !open) { turn(cx); }
                    if event.click_count() == 2 && !general { bar.rename(Sort::Project, id.clone(), &text, window, cx); }
                }));
            if general { base } else { self.grip(base, row, around, cx) }
        };
        let act = |button: Pressable, always: bool| button.size(u(28.)).when(self.width <= COMPACT && general, |button| button.w(u(22.))).rounded(u(8.)).text_color(look.dim).hover(move |button| button.bg(look.text.opacity(0.08)).text_color(look.text))
            .when(!always, |button| button.opacity(0.).group_hover(group.clone(), |button| button.opacity(1.)).focus_visible(move |button| button.opacity(1.).border_color(look.accent_strong)));
        let (adding, options) = (SharedString::from(if general { "Nuevo chat en General".into() } else { format!("Nuevo chat en {name}") }), SharedString::from(format!("Opciones de {name}")));
        let (new, all, right) = (id.clone(), id.clone(), id.clone());
        let add = over::drops(act(tip(press("nuevo", adding.clone(), look), adding.clone()).justify_center().child(icon("plus", 16.)), general), adding, 280., move |_, cx| starts(&new, cx));
        let more = over::drops(act(tip(press("opciones", options.clone(), look), options.clone()).justify_center().child(icon("ellipsis", 16.)), general), options.clone(), 280., { let bar = cx.entity(); move |_, cx| choices(&bar, &all, cx) });
        div().id(SharedString::from(format!("fila-{id}"))).group(group.clone()).relative().flex_none().flex().items_center().gap(u(4.)).h(u(36.)).px(u(4.)).rounded(u(12.)).cursor_pointer()
            .when(here && !(some && open), |row| row.bg(look.selected)).hover(move |row| row.bg(look.hover))
            .when(here && id != GENERAL_ID && !(open && self.spot.1.is_some()), |row| row.child(self.brings_into_view()))
            .child(fold_mark.map_or_else(|| div().flex_none().w(u(16.)).into_any_element(), IntoElement::into_any_element))
            .child(div().flex_none().size(u(20.)).flex().items_center().justify_center().child(self.emblem(project, here, look)))
            .child(div().flex_1().min_w_0().ml(u(4.)).flex().map(|side| match self.name_field(Sort::Project, &id, look, cx) { Some(field) => side.child(field), None => side.child(title) }))
            .child(add).child(more.ml(u(-3.)))
            .on_click({ let id = id.clone(); move |_, _, cx| nav::choose(&id, cx) })
            .on_mouse_down(MouseButton::Right, cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                nav::choose(&right, cx);
                let lines = choices(&cx.entity(), &right, cx);
                over::menu(options.clone(), event.position, 280., lines, cx);
            }))
    }

    /// Va en la fila de lo que se ve: al cambiar de sitio, lleva la lista hasta ella si no está a la vista.
    fn brings_into_view(&self) -> impl IntoElement + use<> {
        let (astray, scroll) = (self.astray.clone(), self.scroll.clone());
        canvas(move |row, window, _| {
            if !astray.replace(false) { return; }
            let by = nearest(scroll.bounds(), row);
            if by == px(0.) { return; }
            scroll.set_offset(scroll.offset() + point(px(0.), by));
            window.on_next_frame(|window, _| window.refresh());
        }, |_, _, _, _| {}).absolute().size_full()
    }

    /// Los chats de un proyecto como ramas bajo su fila.
    fn branch(&self, project: &Project, chats: &[&Open], current: Option<&str>, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let compact = self.width <= COMPACT;
        let rows: Vec<Row> = chats.iter().map(|chat| Row { sort: Sort::Chat, group: project.id.clone(), id: chat.id().into(), label: chat.title.clone().into() }).collect();
        let last = chats.len().saturating_sub(1);
        div().role_list(format!("Sesiones de {}", project.name)).flex().flex_col().pl(u(if compact { 19. } else { 28. })).pb(u(4.)).children(chats.iter().enumerate().map(|(at, chat)| {
            let line = || div().absolute().left(u(-14.)).top_0().border_color(look.strong);
            let around = (at.checked_sub(1).map(|at| rows[at].clone()), rows.get(at + 1).cloned());
            div().relative().pt(u(2.)).child(line().h(u(20.)).w(u(10.)).border_l_1().border_b_1().rounded_bl(u(6.))).when(at < last, |row| row.child(line().bottom_0().border_l_1()))
                .child(self.target(div(), &rows[at], 36., look, cx).child(self.chat(chat, &rows[at], around, current == Some(chat.id()), look, window, cx)))
                .children(self.helpers(chat, look, window, cx))
        }))
    }

    /// El subagente de este chat que se está viendo en su sitio.
    fn inside(&self, chat: &str, cx: &App) -> Option<Inside> { let place = self.place.read(cx); place.inside.clone().filter(|inside| inside.chat == chat && !place.office) }

    /// Los subagentes de un chat, debajo de él: los que lanzó su asistente y los de su equipo.
    fn helpers(&self, chat: &Open, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let (all, id) = (&chat.branches, chat.id().to_string());
        if all.is_empty() { return None; }
        let here = self.inside(&id, cx);
        // El que se está viendo no se esconde.
        let open = here.is_some() || !self.shut.contains(&id);
        let count = |which: fn(NativeStatus) -> bool| all.iter().filter(|child| which(child.status)).count();
        let (running, waiting) = (count(child::works), count(|status| status == NativeStatus::Waiting));
        let tally = match (running, waiting) { (0, 0) => None, (0, 1) => Some(("1 espera".to_string(), look.warn)), (0, many) => Some((format!("{many} esperan"), look.warn)), _ => Some((format!("{running} en curso"), look.accent_strong)) };
        let label = format!("{} {} {}{}", if open { "Contraer" } else { "Expandir" }, all.len(), if all.len() == 1 { "subagente" } else { "subagentes" }, tally.as_ref().map(|(tally, _)| format!(", {tally}")).unwrap_or_default());
        let fold = press(SharedString::from(format!("subagentes-{id}")), label, look).aria_expanded(open).w_full().h(u(26.)).px(u(8.)).gap(u(6.)).rounded(u(8.)).font_family(MONO).text_size(u(11.)).text_color(look.dim).hover(move |fold| fold.bg(look.hover).text_color(look.muted))
            // Cuántos son ya lo dice la fila del chat: si alguno trabaja, el sitio es para eso.
            .child(chevron(open, 10., look.dim)).child(div().min_w_0().truncate().child(if tally.is_some() { "Subagentes".into() } else { format!("Subagentes · {}", all.len()) }))
            .children(tally.map(|(tally, ink)| div().ml_auto().flex_none().text_color(ink).child(tally)))
            .on_click({ let id = id.clone(); cx.listener(move |bar, _, _, cx| { if !bar.shut.remove(&id) { bar.shut.insert(id.clone()); } cx.notify(); }) });
        let mut rows = Vec::new();
        if open {
            let (own, team) = (roots(all, false), roots(all, true));
            let both = !own.is_empty() && !team.is_empty();
            let title = |text: &'static str| div().pl(u(12.)).pt(u(6.)).pb(u(3.)).font_family(MONO).text_size(u(11.)).text_color(look.dim).child(text).into_any_element();
            if both { rows.push(title("Nativos")); }
            for child in own { self.helper(&id, all, child, 0, here.as_ref(), &mut rows, look, window, cx); }
            if both { rows.push(title("Equipo Trex")); }
            for child in team { self.helper(&id, all, child, 0, here.as_ref(), &mut rows, look, window, cx); }
        }
        Some(div().pl(u(10.)).flex().flex_col().child(fold)
            .when(open, |tree| tree.child(div().role_list("Subagentes".into()).ml(u(13.)).mt(u(2.)).mb(u(6.)).border_l_1().border_color(look.edge).flex().flex_col().children(rows))))
    }

    /// Uno y los que lanzó él, cada uno más adentro. `depth` también corta una lista que se muerda la cola.
    #[expect(clippy::too_many_arguments, reason = "todo sale de dibujar la lista una vez")]
    fn helper(&self, chat: &str, all: &[Branch], child: &Branch, depth: usize, here: Option<&Inside>, rows: &mut Vec<AnyElement>, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        let under: Vec<&Branch> = all.iter().filter(|other| !child.team && !other.team && other.parent == child.id && other.id != child.id).collect();
        let on = here.is_some_and(|inside| inside.id == child.id && inside.team == child.team);
        let detail = [Some(child::told(child.status).to_string()), match under.len() { 0 => None, 1 => Some("1 subagente".into()), many => Some(format!("{many} subagentes")) }].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let inside = Inside { chat: chat.into(), id: child.id.clone(), team: child.team };
        let name = SharedString::from(format!("subagente-{chat}-{}", child.id));
        let ink = match child.status { NativeStatus::Running | NativeStatus::Starting | NativeStatus::Waiting | NativeStatus::Failed => child::ink(child.status, look), _ => look.dim };
        rows.push(div().pl(u(6. + 14. * depth as f32)).child(tip(press(name, format!("{} · {detail}", child.title), look), format!("{}\n{} · {}", child.title, child::told(child.status), if child.team { "Equipo Trex" } else { "Subagente nativo" })).role(Role::ListItem).aria_selected(on)
            .w_full().items_start().gap(u(8.)).px(u(8.)).py(u(6.)).rounded(u(10.)).text_size(u(12.)).text_color(if on { look.text } else { look.muted }).map(|row| if on { row.bg(look.accent.opacity(0.13)) } else { row.hover(move |row| row.bg(look.hover).text_color(look.text)) })
            .child(child::glyph("estado", child.status, look, window, cx))
            .child(div().flex_1().min_w_0().flex().flex_col().child(div().line_height(relative(1.4)).line_clamp(3).when(on, |title| title.font_weight(FontWeight::MEDIUM)).child(child.title.clone())).child(div().font_family(MONO).text_size(u(11.)).line_height(relative(1.5)).text_color(ink).child(detail)))
            .on_click(cx.listener(move |bar, _, _, cx| { nav::look(inside.clone(), cx); bar.reveal.update(cx, |reveal, cx| reveal.hide(cx)); }))).into_any_element());
        if depth < 8 { for other in under { self.helper(chat, all, other, depth + 1, here, rows, look, window, cx); } }
    }

    #[expect(clippy::too_many_arguments, reason = "todo sale de dibujar la lista una vez")]
    fn chat(&self, chat: &Open, row: &Row, around: (Option<Row>, Option<Row>), here: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, title) = (chat.id().to_string(), SharedString::from(chat.title.clone()));
        // Si se ve uno de sus subagentes, el marcado es él.
        let here = here && self.inside(&id, cx).is_none();
        let (state, ink) = match chat.status {
            SessionStatus::Working => ("Trabajando", look.accent_strong), SessionStatus::Needs => ("Esperando tu respuesta", look.warn),
            SessionStatus::Idle => ("En espera", if here { look.accent_strong } else { look.muted.opacity(0.8) }), SessionStatus::Exited => ("Proceso finalizado", if here { look.accent_strong } else { look.muted.opacity(0.8) }),
        };
        let profile = self.home.read(cx).profile_of(chat).map(|profile| format!(" · Perfil: {} ({})", profile.name, profile.command)).unwrap_or_default();
        let order = if around.0.is_some() || around.1.is_some() { "\nArrastra para ordenar · Alt + ↑ / ↓" } else { "" };
        let group = SharedString::from(format!("sesion-{id}"));
        let busy = chat.status == SessionStatus::Working;
        let afield = here && row.group != GENERAL_ID;
        let name = {
            let (id, text) = (id.clone(), title.clone());
            let base = tip(press("abrir", format!("{title} · {state}"), look), format!("{title}\n{state}{profile}\nDoble clic para renombrar{order}")).role(Role::ListItem).aria_selected(here).flex_1().min_w_0().h_full().gap(u(8.)).pl(u(10.)).pr(u(6.)).rounded(u(8.)).text_size(u(13.))
                .when(here, |name| name.font_weight(FontWeight::SEMIBOLD)).child(div().flex_none().w(u(16.)).flex().justify_center().child(alive(chat, ink, window, cx)))
                .child(div().min_w_0().truncate().child(title.clone())).when(chat.status == SessionStatus::Exited, |name| name.child(div().flex_1()).child(div().flex_none().size(u(6.)).rounded_full().bg(look.dim)))
                .when(!chat.branches.is_empty(), |name| name.child(div().ml_auto().flex_none().text_size(u(11.)).font_weight(FontWeight::NORMAL).text_color(look.dim).group_hover(group.clone(), |count| count.opacity(0.)).child(chat.branches.len().to_string())))
                .on_click(cx.listener(move |bar, event: &ClickEvent, window, cx| {
                    if event.click_count() == 2 { bar.rename(Sort::Chat, id.clone(), &text, window, cx); return; }
                    nav::go(&id, cx);
                    bar.reveal.update(cx, |reveal, cx| reveal.hide(cx));
                }));
            self.grip(base, row, around, cx)
        };
        let close = {
            let id = id.clone();
            press("cerrar", format!("Cerrar sesión {title}"), look).absolute().right(u(4.)).top(u(6.)).justify_center().size(u(24.)).rounded(u(6.)).text_color(look.dim).opacity(0.).group_hover(group.clone(), |close| close.opacity(1.))
                .hover(move |close| close.bg(look.text.opacity(0.08)).text_color(look.text)).focus_visible(move |close| close.opacity(1.).border_color(look.accent_strong)).child(icon("close", 12.))
                .on_click(move |event, _, cx| { nav::close(&id, Some(event.position()), cx); cx.stop_propagation(); })
        };
        div().id(SharedString::from(format!("sesion-{id}"))).group(group.clone()).relative().w_full().h(u(36.)).flex().items_center().rounded(u(12.)).text_color(if here { look.text } else { look.muted })
            .map(|row| if here { row.bg(look.accent.opacity(0.13)) } else { row.hover(move |row| row.bg(look.hover)) })
            .when(afield, |row| row.child(self.brings_into_view()))
            .map(|row| match self.name_field(Sort::Chat, &id, look, cx) { Some(field) => row.pl(u(30.)).pr(u(4.)).child(field), None => row.child(name.pr(u(if busy { 28. } else { 6. }))) })
            .when(busy, |row| row.child(div().absolute().right(u(11.)).top(u(12.)).group_hover(group, |mark| mark.opacity(0.)).child(scratch("trabajando", 11., look.accent_strong, window, cx))))
            .child(close)
    }

    /// «Proyectos», con lo que se puede elegir ver, y el botón de añadir.
    fn heading(&self, shown: &[&Project], general: bool, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = &self.place.read(cx).filter;
        let (label, all) = (SharedString::from(filter.label(shown).to_string()), filter.mode == Mode::All);
        let trigger = press("filtro", format!("Filtrar proyectos: {label}"), look).min_w_0().flex_shrink_1().h(u(28.)).px(u(8.)).gap(u(6.)).rounded(u(10.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(if all { look.dim } else { look.accent_strong })
            .hover(move |button| button.bg(look.hover).text_color(look.text)).child(div().min_w_0().truncate().child(label)).child(chevron(true, 12., if all { look.dim } else { look.accent_strong }));
        let bar = cx.entity();
        let pad = if self.width <= COMPACT { 10. } else { 12. };
        div().flex_none().flex().items_center().justify_between().map(|head| if general { head.mx(u(pad)).pt(u(8.)).pb(u(6.)).border_t_1().border_color(look.subtle) } else { head.px(u(pad)).pb(u(6.)) })
            .child(div().min_w_0().child(Popover::new("filtro-proyectos").anchor(Anchor::TopLeft).appearance(false).trigger(Opener::new(trigger, look)).content(move |_, window, cx| {
                let (pop, bar) = (cx.entity(), bar.clone());
                bar.update(cx, |bar, cx| bar.choose(move |window: &mut Window, cx: &mut App| pop.update(cx, |pop, cx| pop.dismiss(window, cx)), Look::of(cx), window, cx))
            })))
            .child(icon_button("anadir-proyecto", "folder-plus", "Añadir proyecto", 28., look).on_click(|_, _, cx| nav::add_project(cx)))
    }

    /// Lo que sale del filtro.
    fn choose(&mut self, close: impl Fn(&mut Window, &mut App) + 'static, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (filter, here) = { let place = self.place.read(cx); (place.filter.clone(), place.project.clone()) };
        let home = self.home.read(cx);
        let projects = everyone(home);
        let shown = projects.iter().filter(|project| filter.shows(project)).count();
        let modes = [(Mode::All, "Todos"), (Mode::Favorites, "Favoritos"), (Mode::Selected, "Elegir")].map(|(mode, text)| {
            let (on, mut next, projects) = (filter.mode == mode, filter.clone(), projects.clone());
            next.choose(mode, &projects, here.as_deref());
            press(text, text, look).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).flex_1().justify_center().h(u(28.)).rounded(u(8.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM)
                .map(|tab| if on { tab.border_color(look.border).bg(look.surface).text_color(look.text) } else { tab.text_color(look.muted).hover(move |tab| tab.bg(look.hover).text_color(look.text)) }).child(text)
                .on_click(move |_, _, cx| nav::set_filter(next.clone(), cx))
        });
        let hint = |text: &'static str| div().p(px(2.)).text_size(u(11.)).line_height(relative(1.6)).text_color(look.muted).child(text);
        let body = match filter.mode {
            Mode::All => hint("Todos tus proyectos, en un solo lugar.").into_any_element(),
            Mode::Favorites => hint("Solo los proyectos que marcaste con una estrella.").into_any_element(),
            Mode::Selected => {
                let sought = fold(self.sieve.read(cx).value().trim());
                let rows: Vec<_> = projects.iter().filter(|project| fold(&project.name).contains(&sought) || fold(far::bare(&project.path)).contains(&sought)).map(|project| {
                    let (on, mut next, id) = (filter.chosen.contains(&project.id), filter.clone(), project.id.clone());
                    if on { next.chosen.retain(|chosen| *chosen != id); } else { next.chosen.push(id); }
                    tip(press(SharedString::from(format!("elegir-{}", project.id)), project.name.clone(), look), match home.far_of(&project.id) { Some(far) => format!("{} · {}", far.name, far::bare(&project.path)), None => project.path.clone() }).role(Role::CheckBox).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })
                        .w_full().min_h(u(36.)).px(u(8.)).gap(u(10.)).rounded(u(8.)).text_size(u(12.)).text_color(if on { look.text } else { look.muted }).when(on, |row| row.bg(look.selected)).hover(move |row| row.bg(look.hover).text_color(look.text))
                        .child(div().flex_none().size(u(14.)).flex().items_center().justify_center().rounded(u(3.)).border_1().map(|tick| if on { tick.border_color(look.accent_strong).bg(look.accent_strong).child(icon("check", 11.).text_color(look.app)) } else { tick.border_color(look.dim) }))
                        .child(icon("folder", 16.)).child(div().flex_1().min_w_0().truncate().child(project.name.clone())).when(project.favorite, |row| row.child(icon("star", 12.).text_color(look.accent_strong)))
                        .on_click(move |_, _, cx| nav::set_filter(next.clone(), cx))
                }).collect();
                let none = if projects.is_empty() { "Añade un proyecto para elegirlo aquí." } else { "No hay proyectos con ese nombre." };
                let (nothing, clean) = (filter.chosen.is_empty(), Filter { mode: Mode::Selected, chosen: Vec::new() });
                div().flex().flex_col().gap(u(12.))
                    .child(div().flex().items_center().justify_between().text_size(u(11.)).text_color(look.muted).child("Elige uno o varios")
                        .child(off(link("limpiar-eleccion", "Limpiar", look), nothing).when(!nothing, |clear| clear.on_click(move |_, _, cx| nav::set_filter(clean.clone(), cx)))))
                    .child(field(&self.sieve, "Buscar en la selección de proyectos", look, window, cx))
                    .child(div().id("elegibles").role(Role::Group).aria_label("Proyectos a mostrar").flex().flex_col().gap(u(3.)).max_h(u(240.)).overflow_y_scroll().when(rows.is_empty(), |list| list.child(hint(none))).children(rows)).into_any_element()
            }
        };
        crate::ui::floating(look).w(u(296.)).gap(u(12.)).p(u(12.))
            .child(div().flex().flex_col().gap(u(4.)).px(px(2.)).child(div().font_weight(FontWeight::SEMIBOLD).child("Mostrar proyectos")).child(div().text_size(u(11.)).text_color(look.muted).child("Elige qué aparece en la barra lateral.")))
            .child(div().id("vista-proyectos").role(Role::RadioGroup).aria_label("Vista de proyectos").flex().gap(u(3.)).p(u(3.)).rounded(u(10.)).bg(look.inset).children(modes))
            .child(body)
            .child(div().flex().items_center().justify_between().gap(u(10.)).pt(u(10.)).border_t_1().border_color(look.border).child(div().text_size(u(11.)).text_color(look.muted).child(format!("{shown} de {} visibles", projects.len())))
                .child(button("listo", "Listo", Kind::Plain, look).on_click(move |_, window, cx| close(window, cx))))
    }

    fn foot(&self, shortcuts: &Shortcuts, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let home = self.home.read(cx);
        // Solo se avisa si es el que se abre siempre: con otro asistente no hace falta.
        let usual = usual_profile(home, "").and_then(|id| home.profiles.iter().find(|profile| profile.id == id)).is_some_and(|profile| profile.provider == Provider::Claude && profile.command == "claude");
        let missing = usual && !home.has(Provider::Claude);
        let updates = updates::button(look, cx);
        let theme = if look.dark { ("sun", "Modo claro") } else { ("moon", "Modo oscuro") };
        let office = self.place.read(cx).office;
        div().flex_none().flex().flex_col().gap(u(8.)).p(u(12.)).when(self.width <= COMPACT, |foot| foot.px(u(8.)))
            .when(missing, |foot| foot.child(div().id("sin-claude").role(Role::Status).flex().items_center().gap(u(8.)).px(u(8.)).py(u(6.)).rounded(u(10.)).border_1().border_color(look.warn_tint.edge).bg(look.warn_tint.back).text_size(u(12.)).text_color(look.warn)
                .child(icon("alert", 13.)).child(div().min_w_0().truncate().child("Claude Code no detectado"))))
            .child(div().flex().items_center().gap(u(2.)).py(u(4.))
                .child(tip(press("ajustes", "Ajustes", look), format!("Ajustes ({})", keys(shortcuts.get("toggleSettings")))).flex_1().min_w_0().h(u(32.)).px(u(8.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(look.muted)
                    .hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("settings", 17.)).when(updates.is_none() || self.width > COMPACT, |button| button.child(div().min_w_0().truncate().child("Ajustes"))).on_click(|_, window, cx| shell::settings(Page::Appearance, window, cx)))
                .children(updates)
                .child(tip(press("oficina", "Oficina", look), format!("{} ({})", if office { "Cerrar la oficina" } else { "Oficina" }, keys(shortcuts.get("toggleOffice")))).aria_toggled(if office { accesskit::Toggled::True } else { accesskit::Toggled::False }).justify_center().size(u(32.)).rounded(u(12.)).text_color(if office { look.text } else { look.muted }).when(office, |button| button.bg(look.selected))
                    .hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("office", 19.)).on_click(move |_, _, cx| nav::office(!office, cx)))
                .child(tip(press("tema", if look.dark { "Cambiar a modo claro" } else { "Cambiar a modo oscuro" }, look), format!("{} ({})", theme.1, keys(shortcuts.get("toggleTheme")))).justify_center().size(u(32.)).rounded(u(12.)).text_color(look.muted)
                    .hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon(theme.0, 19.)).on_click(move |_, _, cx| Look::set(!look.dark, cx))))
    }

    fn list(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> (Option<AnyElement>, AnyElement, AnyElement) {
        let (home, place) = (self.home.clone(), self.place.clone());
        let (place, sought) = (place.read(cx), self.search.read(cx).value().trim().to_string());
        let (here, current, filter, unfolded) = (place.project.clone(), place.chat.clone(), place.filter.clone(), place.unfolded.clone());
        let needle = fold(&sought);
        // Lo que se dibuja no puede tener prestado el estado mientras se crean sus partes.
        let ready = home.read(cx).ready;
        let known = home.read(cx).sketch();
        let is_open = |id: &str| !needle.is_empty() || unfolded.contains(id);
        let shown_general = known.on("showGeneral", true) || here.as_deref() == Some(GENERAL_ID);
        let general = known.projects.iter().find(|project| project.id == GENERAL_ID && shown_general).and_then(|project| {
            let (named, chats) = found(&known, project, &needle);
            (named || !chats.is_empty()).then(|| {
                let all: Vec<_> = known.of_project(&project.id).collect();
                let row = Row { sort: Sort::Project, group: String::new(), id: project.id.clone(), label: project.name.clone().into() };
                let pad = if self.width <= COMPACT { 6. } else { 12. };
                div().id("general").role(Role::Group).aria_label("General").flex_shrink_1().min_h(u(36.)).max_h(relative(0.45)).mb(u(14.)).px(u(pad)).overflow_y_scroll()
                    .child(self.project(project, &all, is_open(&project.id), here.as_deref() == Some(project.id.as_str()), &row, (None, None), look, window, cx))
                    .when(is_open(&project.id) && !chats.is_empty(), |list| list.child(self.branch(project, &chats, current.as_deref(), look, window, cx))).into_any_element()
            })
        });
        let in_view: Vec<&Project> = own(&known).into_iter().filter(|project| filter.shows(project)).collect();
        let heading = self.heading(&in_view, general.is_some(), look, cx).into_any_element();
        let matching: Vec<&Project> = in_view.into_iter().filter(|project| { let (named, chats) = found(&known, project, &needle); named || !chats.is_empty() }).collect();
        let sections = sections(&matching);
        let titled = sections.len() > 1;
        let mut groups: Vec<AnyElement> = Vec::new();
        for (at, (label, projects)) in sections.iter().enumerate() {
            if titled { groups.push(div().px(u(8.)).pt(u(if at > 0 { 12. } else { 4. })).pb(u(4.)).text_size(u(11.)).text_color(look.dim).child(*label).into_any_element()); }
            let rows: Vec<Row> = projects.iter().map(|project| Row { sort: Sort::Project, group: label.to_string(), id: project.id.clone(), label: project.name.clone().into() }).collect();
            for (at, project) in projects.iter().enumerate() {
                let (all, (_, chats)) = (known.of_project(&project.id).collect::<Vec<_>>(), found(&known, project, &needle));
                let (open, active) = (is_open(&project.id), here.as_deref() == Some(project.id.as_str()));
                let around = (at.checked_sub(1).map(|at| rows[at].clone()), rows.get(at + 1).cloned());
                groups.push(self.target(div(), &rows[at], 36., look, cx).flex_none().child(self.project(project, &all, open, active, &rows[at], around, look, window, cx))
                    .when(open && !chats.is_empty(), |group| group.child(self.branch(project, &chats, active.then_some(current.as_deref()).flatten(), look, window, cx))).into_any_element());
            }
        }
        let afar = self.servers(&known, &needle, &filter, here.as_deref(), current.as_deref(), &unfolded, look, window, cx);
        // Con proyectos en otro equipo, que aquí no haya ninguno no es empezar de cero.
        let empty = (matching.is_empty() && (afar.is_empty() || ready && sought.is_empty() && !own(&known).is_empty())).then(|| {
            let none = own(&known).is_empty();
            let said = |text: String| div().p(u(12.)).flex().flex_col().gap(u(10.)).text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child(text);
            if !sought.is_empty() {
                said(format!("Sin resultados para «{sought}»{}", if filter.mode == Mode::All { "." } else { " en esta vista." })).child(link("limpiar", "Limpiar búsqueda", look).on_click(cx.listener(|bar, _, window, cx| bar.clear(window, cx))))
            } else {
                let all = Filter { mode: Mode::All, chosen: filter.chosen.clone() };
                said(if !ready { "Abriendo tus proyectos…" } else if none { "Todavía no hay proyectos. Añade una carpeta para empezar." } else if filter.mode == Mode::Favorites { "Aún no tienes favoritos. Marca un proyecto con una estrella para verlo aquí." } else { "No has seleccionado proyectos. Abre el filtro y elige los que quieres ver." }.into())
                    .when(!none, |said| said.child(link("ver-todos", "Mostrar todos los proyectos", look).on_click(move |_, _, cx| nav::set_filter(all.clone(), cx))))
            }
        });
        let list = div().id("proyectos").role(Role::Navigation).aria_label("Proyectos y sesiones").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).px(u(if self.width <= COMPACT { 6. } else { 12. })).pb(u(16.)).flex().flex_col().gap(u(4.))
            .on_drop(cx.listener(|bar, moved: &Row, _, cx| if let Some((beside, after)) = bar.mark.take() { bar.drop_beside(moved, &beside, after, cx); cx.notify(); }))
            .children(groups).children(empty).children(afar).into_any_element();
        (general, heading, list)
    }
}

/// Lo que hace falta de un servidor de otro equipo para dibujar su sección.
struct Away { key: String, name: String, host: String, state: State }

impl Sidebar {
    /// Una sección por servidor: su nombre, cómo va si no está conectado y sus proyectos, que se ven aunque se corte.
    #[expect(clippy::too_many_arguments, reason = "todo sale de dibujar la lista una vez")]
    fn servers(&self, known: &Home, needle: &str, filter: &Filter, here: Option<&str>, current: Option<&str>, unfolded: &std::collections::HashSet<String>, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all: Vec<Away> = self.home.read(cx).far.iter().map(|far| Away { key: far.key.clone(), name: far.name.clone(), host: far.host.to_string(), state: far.state.clone() }).collect();
        all.into_iter().filter_map(|far| {
            let projects: Vec<&Project> = theirs(known, &far.key).into_iter().filter(|project| is_general(&project.id) && filter.mode == Mode::All || !is_general(&project.id) && filter.shows(project))
                .filter(|project| { let (named, chats) = found(known, project, needle); named || !chats.is_empty() }).collect();
            if projects.is_empty() && !needle.is_empty() { return None; }
            let rows: Vec<Row> = projects.iter().map(|project| Row { sort: Sort::Project, group: far.key.clone(), id: project.id.clone(), label: project.name.clone().into() }).collect();
            let on = far.state == State::On;
            let head = self.server(&far, look, cx).into_any_element();
            let list: Vec<AnyElement> = projects.iter().enumerate().map(|(at, project)| {
                let (every, (_, chats)) = (known.of_project(&project.id).collect::<Vec<_>>(), found(known, project, needle));
                let (open, active) = (!needle.is_empty() || unfolded.contains(&project.id), here == Some(project.id.as_str()));
                // General y los favoritos se ordenan aparte, como en la lista de este equipo.
                let near = |at: Option<usize>| at.filter(|at| projects.get(*at).is_some_and(|other| !is_general(&other.id) && !is_general(&project.id) && other.favorite == project.favorite)).and_then(|at| rows.get(at).cloned());
                let around = (near(at.checked_sub(1)), near(Some(at + 1)));
                self.target(div(), &rows[at], 36., look, cx).flex_none().child(self.project(project, &every, open, active, &rows[at], around, look, window, cx))
                    .when(open && !chats.is_empty(), |group| group.child(self.branch(project, &chats, active.then_some(current).flatten(), look, window, cx))).into_any_element()
            }).collect();
            let empty = on && list.is_empty() && needle.is_empty();
            let key = far.key.clone();
            Some(div().id(SharedString::from(format!("servidor-{}", far.key))).role(Role::Group).aria_label(format!("Servidor {}", far.name)).flex_none().mt(u(14.)).pt(u(10.)).border_t_1().border_color(look.subtle).flex().flex_col().gap(u(4.)).child(head)
                .when(empty, |section| section.child(div().px(u(8.)).pb(u(4.)).flex().flex_col().gap(u(8.)).text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child(if filter.mode == Mode::All { "Todavía no hay proyectos en este equipo." } else { "Ninguno de sus proyectos está en esta vista." })
                    .when(filter.mode == Mode::All, |said| said.child(link("anadir-alli", "Añadir una carpeta", look).on_click(move |_, window, cx| explore::open(&key, window, cx))))))
                .child(div().flex().flex_col().gap(u(4.)).when(!on, |list| list.opacity(0.6)).children(list)).into_any_element())
        }).collect()
    }

    /// La cabecera de un servidor.
    fn server(&self, far: &Away, look: Look, cx: &mut Context<Self>) -> Div {
        let (key, name) = (far.key.clone(), SharedString::from(far.name.clone()));
        let (on, color) = (far.state == State::On, match &far.state { State::On => look.ok, State::Entering | State::Installing => look.dim, _ => look.warn });
        let act = |button: Pressable| button.justify_center().size(u(28.)).rounded(u(8.)).text_color(look.dim).hover(move |button| button.bg(look.text.opacity(0.08)).text_color(look.text));
        let (adding, options) = (SharedString::from(format!("Añadir proyecto en {name}")), SharedString::from(format!("Opciones de {name}")));
        let more = over::drops(act(tip(press("opciones-servidor", options.clone(), look), options.clone()).child(icon("ellipsis", 16.))), options.clone(), 260., { let (bar, key) = (cx.entity().downgrade(), key.clone()); move |_, cx| server_choices(&bar, &key, cx) });
        let title = div().flex_1().min_w_0().flex().items_center().gap(u(8.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(look.muted)
            .child(div().flex_none().relative().child(icon("desktop", 15.)).child(div().absolute().right(u(-2.)).bottom(u(-1.)).size(u(6.)).rounded_full().border_1().border_color(look.sidebar).bg(color)))
            .child(div().min_w_0().truncate().child(name.clone()));
        let title = match self.name_field(Sort::Server, &key, look, cx) { Some(field) => field.into_any_element(), None => tip(press("nombre-servidor", format!("{name} · {}", servers::told(&far.state)), look), format!("{name}\n{} · {}", far.host, servers::told(&far.state))).flex_1().min_w_0().h(u(28.)).px(u(8.)).rounded(u(8.)).child(title)
            .on_click({ let key = key.clone(); move |_, window, cx| servers::visit(&key, window, cx) }).into_any_element() };
        let state = (!on).then(|| {
            let (key, what) = (key.clone(), servers::remedy(&far.state));
            div().id("estado-servidor").role(Role::Status).px(u(8.)).pb(u(2.)).flex().flex_wrap().items_center().gap_x(u(8.)).gap_y(u(4.)).text_size(u(11.)).line_height(relative(1.5)).text_color(color).child(div().min_w_0().child(servers::told(&far.state)))
                .children(what.map(|what| link("arreglar-servidor", what, look).on_click(move |_, window, cx| servers::visit(&key, window, cx))))
        });
        div().flex().flex_col().child(div().flex().items_center().gap(u(2.)).child(title)
            .when(on, |row| row.child(act(tip(press("anadir-en-servidor", adding.clone(), look), adding).child(icon("folder-plus", 16.))).on_click({ let key = key.clone(); move |_, window, cx| explore::open(&key, window, cx) }))).child(more)).children(state)
    }
}

/// Lo que se puede hacer con un servidor.
fn server_choices(bar: &WeakEntity<Sidebar>, key: &str, cx: &App) -> Vec<Line> {
    let Some(far) = nav::home(cx).and_then(|home| home.far.iter().find(|far| far.key == key)) else { return Vec::new() };
    let (id, name, bar) = (|| key.to_string(), far.name.clone(), bar.clone());
    let mut lines = vec![Line::Heading(format!("{} · {}", far.host, servers::told(&far.state)).into())];
    if far.state == State::On { lines.push(Item::new("folder-plus", "Añadir proyecto…", { let id = id(); move |window, cx| explore::open(&id, window, cx) }).into()); }
    if let Some(what) = servers::remedy(&far.state) { lines.push(Item::new("refresh", what, { let id = id(); move |window, cx| servers::visit(&id, window, cx) }).into()); }
    if far.state == State::On { lines.push(Item::new("download", "Actualizar el servidor…", { let id = id(); move |window, cx| servers::update(&id, None, window, cx) }).into()); }
    lines.push(Item::new("pencil", "Renombrar", { let id = id(); move |window, cx| { let _ = bar.update(cx, |bar, cx| bar.rename(Sort::Server, id.clone(), &name, window, cx)); } }).into());
    lines.push(Line::Rule);
    lines.push(Item::new("trash", "Quitar de Trex", { let id = id(); move |_, cx| servers::remove(&id, None, cx) }).danger().into());
    lines
}

/// Los proyectos de todos los equipos, sin los General.
fn everyone(home: &Home) -> Vec<&Project> { home.projects.iter().filter(|project| !is_general(&project.id)).collect() }

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let width = u(self.width);
        self.reveal.update(cx, |reveal, _| reveal.extent = width.to_pixels(window.rem_size()));
        let listen = watch(&self.reveal);
        if !self.visible(cx) { return div().child(listen).into_any_element(); }
        let (shortcuts, folded) = (Shortcuts::read(&self.home.read(cx).settings.rest), self.folded);
        let spot = { let place = self.place.read(cx); (place.project.clone(), place.chat.clone()) };
        if self.spot != spot { self.spot = spot; self.astray.set(true); }
        let (general, heading, list) = self.list(look, window, cx);
        let divider = div().id("ancho-barra").role(Role::Splitter).aria_label("Redimensionar barra lateral").absolute().top_0().bottom_0().right(px(-3.)).w(px(6.)).cursor_col_resize().hover(move |line| line.bg(look.accent.opacity(0.3)))
            .on_drag(Divider, |_, _, _, cx| cx.new(|_| Divider)).on_click(cx.listener(|bar, event: &ClickEvent, _, cx| if event.click_count() == 2 { bar.width = WIDTH; bar.save(cx); cx.notify(); }));
        let inside = div().flex_1().min_w_0().flex().flex_col().min_h_0().rounded(u(22.)).border_1().overflow_hidden().map(|bar| if folded { bar.border_color(look.floating).bg(look.sidebar).shadow(shadow(look)) } else { bar.border_color(look.edge).bg(look.rail) })
            .child(self.head(&shortcuts, look, cx)).child(self.finder(&shortcuts, general.is_some(), look, window, cx)).children(general).child(heading).child(list).child(self.foot(&shortcuts, look, cx));
        let bar = div().id("barra-lateral").role(Role::Complementary).aria_label("Barra lateral").relative().h_full().w(width).pl(u(10.)).py(u(10.)).flex().text_color(look.text)
            .on_drag_move(cx.listener(|bar, event: &DragMoveEvent<Divider>, window, cx| {
                let wide = (event.event.position.x / window.rem_size() * crate::ui::BASE).round().clamp(RANGE.0, RANGE.1);
                if wide != bar.width { bar.width = wide; bar.save(cx); cx.notify(); }
            }))
            .child(listen).child(inside).when(!folded, |bar| bar.child(divider));
        if !folded || cx.reduce_motion() { return bar.into_any_element(); }
        bar.occlude().with_animation("asoma", Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()), move |bar, done| bar.left(width * (done - 1.))).into_any_element()
    }
}

/// Los que cuelgan directamente del chat: los de su equipo y los nativos que no lanzó otro de la lista.
fn roots(all: &[Branch], team: bool) -> Vec<&Branch> { all.iter().filter(|child| child.team == team && (team || !all.iter().any(|other| !other.team && other.id == child.parent && other.id != child.id))).collect() }

/// Lo que hay que mover la lista para que una fila se vea entera, con algo de aire.
fn nearest(view: Bounds<Pixels>, row: Bounds<Pixels>) -> Pixels {
    let air = px(8.);
    if row.top() - air < view.top() { view.top() - row.top() + air } else { (view.bottom() - row.bottom() - air).min(px(0.)) }
}

/// Un texto que se pulsa.
fn link(id: &'static str, label: &'static str, look: Look) -> Pressable {
    press(id, label, look).py(px(2.)).rounded(u(4.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.accent_strong).hover(|link| link.underline()).child(label)
}

/// La marca de quien atiende un chat. Mientras trabaja se mueve como en la web: la de Claude gira y la de Codex respira.
fn alive(chat: &Open, ink: Hsla, window: &mut Window, cx: &mut App) -> AnyElement {
    let mark = icon(chat.mark(), 16.).text_color(ink);
    if chat.is_terminal() || chat.status != SessionStatus::Working || cx.reduce_motion() { return mark.into_any_element(); }
    match chat.provider {
        Provider::Claude => mark.with_transformation(Transformation::rotate(percentage((crate::ui::beat(window, cx) % 15) as f32 / 15.))).into_any_element(),
        Provider::Codex => { let breath = [0., 1. / 3., 2. / 3., 1., 1., 2. / 3., 1. / 3., 0.][crate::ui::beat(window, cx) % 8]; mark.text_color(ink.opacity(0.65 + 0.35 * breath)).into_any_element() }
        _ => mark.into_any_element(),
    }
}

/// La carpeta de un proyecto con su sedimento: el contorno de siempre y, en la mitad de abajo, sus estratos.
pub fn folder(seed: &str, size: f32, ink: Hsla) -> impl IntoElement {
    let layers = strata(seed);
    div().relative().flex_none().size(u(size)).child(icon("folder-fill", size).text_color(ink.opacity(0.1)).absolute().inset_0())
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let unit = bounds.size.width / 24.;
            let mut top = 11.6;
            for (at, (height, color)) in layers.iter().enumerate() {
                let bottom = if at + 1 == layers.len() { 18.8 } else { top + *height as f32 * 7.4 / 20. };
                let layer = Bounds::from_corners(bounds.origin + point(unit * 3.4, unit * top), bounds.origin + point(unit * 20.6, unit * bottom));
                let round = if at + 1 == layers.len() { unit * 1.9 } else { px(0.) };
                window.paint_quad(fill(layer, rgb(*color)).corner_radii(Corners { bottom_left: round, bottom_right: round, ..Default::default() }));
                top = bottom;
            }
        }).absolute().inset_0())
        .child(icon("folder", size).text_color(ink).absolute().inset_0())
}

/// El cráneo de la marca: el hueso, su sombra y el ojo con el color de acento.
pub fn skull(height: f32, look: Look) -> impl IntoElement {
    let layer = |name: &str, color: Hsla| svg().path(format!("trex/trex-{name}.svg")).absolute().inset_0().size_full().text_color(color);
    div().relative().flex_none().w(u(height * 34. / 22.)).h(u(height)).child(layer("bone", look.text)).child(layer("shade", look.text.opacity(0.55))).child(layer("eye", look.accent_strong))
}

// --- Los menús -------------------------------------------------------------------------------

/// Con quién se puede abrir un chat en un proyecto.
pub fn agents(project: &str, action: &str, cx: &App) -> Vec<Line> {
    let Some(home) = nav::home(cx) else { return Vec::new() };
    let (usual, shortcuts) = (usual_profile(home, project), Shortcuts::read(&home.settings.rest));
    home.agents_of(project).map(|profile| {
        let (project, id) = (project.to_string(), profile.id.clone());
        let item = Item::new(emblem(profile.provider), profile.name.clone(), move |_, cx| nav::create(&project, Some(&id), cx)).detail(format!("{} · {}", product(profile.provider), profile.command));
        if usual == Some(profile.id.as_str()) { item.keys(keys(shortcuts.get(action))).into() } else { item.into() }
    }).collect()
}

/// Varios agentes para un mismo trabajo. En General no hay carpeta que repartirse.
pub fn plan(project: &str) -> Line { let id = project.to_string(); Item::new("map", "Configurar flujo de agentes…", move |window, cx| setup::open(&id, window, cx)).into() }

/// Lo que se puede empezar en un proyecto.
fn starts(project: &str, cx: &App) -> Vec<Line> {
    let mut lines = agents(project, if is_general(project) { "newGeneralChat" } else { "newClaudeTab" }, cx);
    let id = project.to_string();
    let here = id.clone();
    if !is_general(project) { lines.push(plan(&id)); }
    lines.push(Item::new("terminal", "Nueva terminal", move |_, cx| nav::create_terminal(&here, cx)).into());
    lines.push(Item::new("history", "Recuperar chat anterior…", move |window, cx| shell::recover(&id, window, cx)).into());
    lines
}

/// Todo lo que se puede hacer con un proyecto.
fn choices(bar: &Entity<Sidebar>, project: &str, cx: &App) -> Vec<Line> {
    let mut lines = starts(project, cx);
    lines.push(Line::Rule);
    let id = || project.to_string();
    if is_general(project) && project != GENERAL_ID { lines.pop(); return lines; }
    if project == GENERAL_ID {
        lines.push(Item::new("folder", "Abrir carpeta de General", { let id = id(); move |_, cx| nav::reveal(&id, cx) }).into());
        lines.push(Item::new("panel", "Ocultar de la barra lateral", |_, cx| nav::hide_general(cx)).into());
        return lines;
    }
    let Some(known) = nav::home(cx).and_then(|home| home.projects.iter().find(|known| known.id == project)) else { return lines };
    let (favorite, name, bar) = (known.favorite, known.name.clone(), bar.downgrade());
    lines.push(Item::new("star", if favorite { "Quitar de favoritos" } else { "Añadir a favoritos" }, { let id = id(); move |_, cx| nav::favorite(&id, !favorite, cx) }).into());
    if far::server_of(project).is_none() { lines.push(Item::new("folder", "Abrir carpeta en el explorador", { let id = id(); move |_, cx| nav::reveal(&id, cx) }).into()); }
    lines.push(Item::new("copy", "Copiar ruta", { let id = id(); move |_, cx| nav::copy_path(&id, cx) }).into());
    lines.push(Item::new("pencil", "Renombrar", { let id = id(); move |window, cx| { let _ = bar.update(cx, |bar, cx| bar.rename(Sort::Project, id.clone(), &name, window, cx)); } }).into());
    lines.push(Line::Rule);
    lines.push(Item::new("trash", "Eliminar proyecto", { let id = id(); move |_, cx| nav::remove_project(&id, None, cx) }).danger().into());
    lines
}

/// Una lista con nombre para los lectores de pantalla.
trait NamedList { fn role_list(self, label: String) -> Stateful<Div>; }
impl NamedList for Div { fn role_list(self, label: String) -> Stateful<Div> { self.id(SharedString::from(label.clone())).role(Role::List).aria_label(label) } }

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::{nearest, point, px, size, Bounds};

    #[test]
    fn the_list_moves_only_as_much_as_the_row_needs() {
        let view = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(300.)));
        let row = |top: f32| Bounds::new(point(px(0.), px(top)), size(px(200.), px(36.)));
        assert_eq!(nearest(view, row(200.)), px(0.));
        assert_eq!(nearest(view, row(40.)), px(68.), "por encima baja la lista");
        assert_eq!(nearest(view, row(380.)), px(-24.), "por debajo la sube");
    }
}
