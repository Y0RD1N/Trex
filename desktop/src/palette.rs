//! La paleta de comandos: escribir para ir a un proyecto, a un chat o a una acción. De `src/components/CommandPalette.tsx` y
//! `src/commandPalette.ts`. Sus piezas (el buscador, las filas y el pie con las teclas) las comparte el lanzador de proyectos.
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::far;
use crate::home::{State, GENERAL};
use crate::look::{icon, Look, MONO};
use crate::nav;
use crate::over::{self, Sheet};
use crate::servers;
use crate::shelf::{fold, is_general, own, theirs, GENERAL_ID};
use crate::inbox::Section;
use crate::split::Way;
use crate::shortcuts::{label as keys, Shortcuts};
use crate::talk::setup;
use crate::ui::{icon_button, press, u, Pressable};

const ACTIONS: &str = "Acciones";
const CREATE: &str = "Crear sesión";
const PROJECTS: &str = "Proyectos";
const CHATS: &str = "Sesiones abiertas";
const TALKS: &str = "Conversaciones";

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

struct Command { mark: &'static str, label: String, detail: Option<String>, group: &'static str, keys: Option<String>, run: Run }

impl Command {
    fn new(group: &'static str, mark: &'static str, label: impl Into<String>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { mark, label: label.into(), detail: None, group, keys: None, run: Rc::new(run) }
    }
    fn detail(mut self, text: impl Into<String>) -> Self { self.detail = Some(text.into()); self }
    fn keys(mut self, key: &str) -> Self { self.keys = (!key.is_empty()).then(|| keys(key)); self }
    /// Todas las palabras que se escriben tienen que estar, en cualquier orden y sin tildes.
    fn fits(&self, sought: &str) -> bool {
        let text = fold(&format!("{} {} {}", self.label, self.detail.as_deref().unwrap_or_default(), self.group));
        fold(sought).split_whitespace().all(|word| text.contains(word))
    }
}

/// Todo lo que se puede hacer ahora mismo.
fn commands(cx: &App) -> Vec<Command> {
    let Some(home) = nav::home(cx) else { return Vec::new() };
    let shortcuts = Shortcuts::read(&home.settings.rest);
    let act = |id: &'static str| move |window: &mut Window, cx: &mut App| crate::shell::act(id, window, cx);
    let here = nav::here(cx);
    let mut all = Vec::new();
    if here.is_some() { all.push(Command::new(ACTIONS, "refresh", "Recuperar conversación", act("recoverSessions")).keys(shortcuts.get("recoverSessions"))); }
    all.push(Command::new(ACTIONS, "gauge", "Ver uso de las cuentas", |_, cx| crate::accounts::show(cx)).detail("Sesión de 5 horas y semana de cada perfil"));
    all.push(Command::new(ACTIONS, "office", if nav::in_office(cx) { "Cerrar la oficina" } else { "Abrir la oficina" }, act("toggleOffice")).detail("Todos los chats abiertos, dibujados").keys(shortcuts.get("toggleOffice")));
    all.push(Command::new(ACTIONS, "settings", "Abrir ajustes", act("toggleSettings")).keys(shortcuts.get("toggleSettings")));
    all.push(Command::new(ACTIONS, "sun", "Cambiar tema claro / oscuro", act("toggleTheme")).keys(shortcuts.get("toggleTheme")));
    all.push(Command::new(ACTIONS, "panel", "Mostrar / ocultar barra lateral", act("toggleSidebar")).keys(shortcuts.get("toggleSidebar")));
    let way = nav::way(cx);
    if nav::current(cx).is_some() {
        all.push(Command::new(ACTIONS, "split", if way.is_some() { "Unir terminales" } else { "Dividir terminales" }, act("toggleSplit")).keys(shortcuts.get("toggleSplit")));
        all.push(Command::new(ACTIONS, "grid", "Cuatro terminales · cuadrícula 2 × 2", |_, cx| nav::divide(Some(Way::Grid), cx)));
        if matches!(way, Some(Way::Columns | Way::Rows)) { all.push(Command::new(ACTIONS, "rotate", "Cambiar división horizontal / vertical", |_, cx| nav::rotate(cx))); }
    }
    for (mark, label, section) in [("alert", "Bandeja de atención", Section::Attention), ("search", "Buscar en conversaciones", Section::Search), ("file", "Entregables del proyecto", Section::Files)] {
        if here.is_some() || section != Section::Files { all.push(Command::new(TALKS, mark, label, move |window, cx| crate::inbox::open(section, window, cx))); }
    }
    if let Some(id) = here.clone().filter(|id| far::server_of(id).is_none()) { all.push(Command::new(ACTIONS, "folder", "Abrir carpeta del proyecto", move |_, cx| nav::reveal(&id, cx))); }
    all.push(Command::new(ACTIONS, "folder-plus", "Añadir proyecto", |_, cx| nav::add_project(cx)));
    for far in home.far.iter().filter(|far| far.state == State::On) {
        let key = far.key.clone();
        all.push(Command::new(ACTIONS, "folder-plus", format!("Añadir proyecto en {}", far.name), move |window, cx| crate::explore::open(&key, window, cx)));
    }
    all.push(Command::new(ACTIONS, "desktop", "Añadir servidor…", servers::add).detail("Los proyectos y los chats de otro equipo, por SSH"));
    let rooted = home.settings.rest.get("projectLauncher").and_then(|raw| raw["roots"].as_array()).is_some_and(|roots| !roots.is_empty());
    all.push(Command::new(ACTIONS, "search", "Abrir proyecto con un agente…", crate::launch::open)
        .detail(if rooted { "Busca en tus carpetas de proyectos" } else { "Elige antes tus carpetas de proyectos" }).keys(if rooted { shortcuts.get("openProject") } else { "" }));
    if here.is_some() { all.push(Command::new(CREATE, "terminal", "Nueva terminal", act("newShellTab")).keys(shortcuts.get("newShellTab"))); }
    if let Some(id) = here.clone().filter(|id| !is_general(id)) {
        all.push(Command::new(CREATE, "map", "Planear y ejecutar con agentes…", move |window, cx| setup::open(&id, window, cx)).detail("Elige un agente y un modelo para cada etapa"));
    }
    all.push(Command::new(CREATE, "camp", "Nuevo chat en General", act("newGeneralChat")).detail("Fuera de tus proyectos").keys(shortcuts.get("newGeneralChat")));
    if let Some(id) = &here {
        all.extend(home.agents_of(id).map(|profile| {
            let (project, id) = (id.clone(), profile.id.clone());
            Command::new(CREATE, "profiles", format!("Nueva sesión · {}", profile.name), move |_, cx| nav::create(&project, Some(&id), cx)).detail(profile.command.clone())
        }));
    }
    all.push(Command::new(PROJECTS, "camp", GENERAL, |_, cx| nav::pick(GENERAL_ID, cx)).detail("Chats fuera de tus proyectos"));
    all.extend(own(home).into_iter().map(|project| { let id = project.id.clone(); Command::new(PROJECTS, "folder", project.name.clone(), move |_, cx| nav::pick(&id, cx)).detail(project.path.clone()) }));
    for far in &home.far {
        all.extend(theirs(home, &far.key).into_iter().map(|project| {
            let (id, general) = (project.id.clone(), is_general(&project.id));
            Command::new(PROJECTS, if general { "camp" } else { "folder" }, project.name.clone(), move |_, cx| nav::pick(&id, cx)).detail(if general { far.name.clone() } else { format!("{} · {}", far.name, far::bare(&project.path)) })
        }));
    }
    all.extend(home.chats.iter().map(|chat| {
        let id = chat.id().to_string();
        let command = Command::new(CHATS, chat.mark(), chat.title.clone(), move |_, cx| nav::go(&id, cx));
        match home.project_of(chat) { Some(project) => command.detail(project.name.clone()), None => command }
    }));
    all
}

pub struct Palette { search: Entity<InputState>, all: Vec<Command>, at: usize, scroll: ScrollHandle }

pub fn open(window: &mut Window, cx: &mut App) {
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("Busca un proyecto, una sesión o una acción…"));
    let first = search.focus_handle(cx);
    let view = cx.new(|cx| {
        cx.subscribe_in(&search, window, |palette: &mut Palette, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => { palette.at = 0; palette.scroll.set_offset(Point::default()); cx.notify(); }
            InputEvent::PressEnter { .. } => palette.run(palette.at, window, cx),
            _ => {}
        }).detach();
        Palette { search, all: commands(cx), at: 0, scroll: ScrollHandle::new() }
    });
    over::open(Sheet::bare("Paleta de comandos", 640., Some(600.)), view, Some(first), cx);
}

impl Palette {
    fn found(&self, cx: &App) -> Vec<&Command> { let sought = self.search.read(cx).value(); self.all.iter().filter(|command| command.fits(&sought)).collect() }

    fn run(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.found(cx).get(at).map(|command| command.run.clone()) else { return };
        over::then(window, cx, move |window, cx| run(window, cx));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let found = self.found(cx);
        if found.is_empty() { return; }
        let at = (self.at.min(found.len() - 1) as isize + by).rem_euclid(found.len() as isize) as usize;
        // La fila va detrás de los rótulos de los grupos que tiene encima.
        let row = at + 1 + found[..=at].windows(2).filter(|pair| pair[0].group != pair[1].group).count();
        self.at = at;
        self.scroll.scroll_to_item(row);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let found = self.found(cx);
        let at = self.at.min(found.len().saturating_sub(1));
        let count = if found.len() == 1 { "1 resultado".to_string() } else { format!("{} resultados", found.len()) };
        let mut rows: Vec<AnyElement> = Vec::new();
        for (position, command) in found.iter().enumerate() {
            if position == 0 || found[position - 1].group != command.group { rows.push(group(command.group, position > 0, look).into_any_element()); }
            let on = position == at;
            let mark = icon(command.mark, 18.).text_color(if on { look.accent_strong } else { look.muted }).into_any_element();
            rows.push(result(position, on, mark, &command.label, command.detail.as_deref(), command.keys.iter().map(|keys| key(keys.clone(), look).into_any_element()).collect(), look)
                .on_mouse_move(cx.listener(move |palette, _, _, cx| if palette.at != position { palette.at = position; cx.notify(); }))
                .on_click(cx.listener(move |palette, _, window, cx| palette.run(position, window, cx))).into_any_element());
        }
        let nothing = rows.is_empty();
        div().size_full().flex().flex_col().text_color(look.text)
            .capture_action(cx.listener(|palette, _: &MoveUp, _, cx| palette.step(-1, cx))).capture_action(cx.listener(|palette, _: &MoveDown, _, cx| palette.step(1, cx)))
            .child(head("Paleta de comandos", look)).child(finder(&self.search, "Buscar proyectos, sesiones o acciones", look, cx))
            .child(div().id("resultados").role(Role::ListBox).aria_label(format!("Resultados de comandos: {count}")).track_scroll(&self.scroll).flex_1().min_h_0().overflow_y_scroll().mt(u(6.)).mx(u(14.)).pr(u(4.)).pb(u(8.)).flex().flex_col().gap(u(4.))
                .children(rows).when(nothing, |list| list.child(none("No encontramos resultados", "Prueba con otro nombre.", look))))
            .child(foot(&[("↑ ↓", "Elegir"), ("↵", "Abrir"), ("Esc", "Cerrar")], None, look))
    }
}

// --- Lo que comparte con el lanzador -----------------------------------------------------------

pub fn head(title: &'static str, look: Look) -> Div {
    div().flex_none().flex().items_center().justify_between().h(u(48.)).pl(u(18.)).pr(u(12.)).child(div().text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).child(title))
        .child(icon_button("cerrar-ventana", "close", "Cerrar", 28., look).on_click(|_, _, cx| over::close(cx)))
}

/// El buscador de arriba, con su aspa para vaciarlo.
pub fn finder(search: &Entity<InputState>, label: &'static str, look: Look, cx: &App) -> Div {
    let some = !search.read(cx).value().is_empty();
    let clear = search.clone();
    div().flex_none().h(u(54.)).mx(u(14.)).pl(u(14.)).pr(u(10.)).flex().items_center().gap(u(10.)).rounded(u(12.)).border_1().border_color(look.strong).bg(look.inset).text_color(look.muted)
        .child(icon("search", 18.)).child(div().flex_1().min_w_0().text_color(look.text).child(Input::new(search).appearance(false).bordered(false).p_0().h(u(40.)).text_size(u(14.)).aria_label(label)))
        .when(some, |field| field.child(icon_button("limpiar-busqueda", "close", "Limpiar búsqueda", 28., look).on_click(move |_, window, cx| clear.update(cx, |search, cx| { search.set_value("", window, cx); search.focus(window, cx); }))))
}

pub fn group(name: &'static str, apart: bool, look: Look) -> Div {
    div().flex_none().px(u(10.)).pt(u(if apart { 14. } else { 6. })).pb(u(4.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).child(name)
}

/// Una fila: su icono suelto, el nombre con su detalle y lo que lleve al final.
pub fn result(at: usize, on: bool, mark: AnyElement, label: &str, detail: Option<&str>, tail: Vec<AnyElement>, look: Look) -> Pressable {
    let row = SharedString::from(format!("resultado-{at}"));
    press(row.clone(), label.to_string(), look).group(row.clone()).role(Role::ListBoxOption).aria_selected(on).tab_stop(false).w_full().min_h(u(44.)).px(u(10.)).py(u(6.)).gap(u(10.)).rounded(u(10.))
        .map(|row| if on { row.bg(look.selected) } else { row.hover(move |row| row.bg(look.hover)) })
        .child(div().flex_none().size(u(32.)).flex().items_center().justify_center().child(mark))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(u(3.)).child(div().truncate().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(label.to_string()))
            .children(detail.map(|detail| div().truncate().text_size(u(11.)).text_color(look.muted).child(detail.to_string()))))
        .child(div().flex_none().flex().items_center().gap(u(8.)).children(tail).child(div().w(u(16.)).when(!on, |arrow| arrow.opacity(0.).group_hover(row, |arrow| arrow.opacity(1.))).child(icon("arrow-right", 15.).text_color(look.muted))))
}

pub fn key(text: impl Into<SharedString>, look: Look) -> Div {
    div().flex_none().min_w(u(19.)).h(u(20.)).px(u(5.)).flex().items_center().justify_center().rounded(u(4.)).border_1().border_color(look.border).bg(look.inset).font_family(MONO).text_size(u(11.)).text_color(look.muted).child(text.into())
}

pub fn none(title: &'static str, text: &'static str, look: Look) -> Div {
    div().flex_1().min_h(u(180.)).flex().flex_col().items_center().justify_center().gap(u(10.)).text_center().child(icon("search", 22.).text_color(look.dim))
        .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(div().max_w(u(270.)).text_size(u(11.)).line_height(relative(1.7)).text_color(look.muted).child(text))
}

/// Qué hace cada tecla.
pub fn foot(pairs: &[(&'static str, &'static str)], end: Option<(String, &'static str)>, look: Look) -> Div {
    let pair = |keys: Vec<SharedString>, text: &'static str| div().flex().items_center().gap(u(4.)).children(keys.into_iter().map(|one| key(one, look).h(u(18.)))).child(div().ml(u(4.)).child(text));
    div().flex_none().min_h(u(44.)).px(u(16.)).flex().items_center().gap(u(16.)).border_t_1().border_color(look.border).bg(look.inset).rounded_b(u(21.)).text_size(u(11.)).text_color(look.muted)
        .children(pairs.iter().map(|(keys, text)| pair(keys.split(' ').map(SharedString::from).collect(), text)))
        .children(end.map(|(keys, text)| pair(vec![keys.into()], text).ml_auto()))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn every_word_has_to_be_there_in_any_order_and_without_accents() {
        let command = Command::new(CREATE, "profiles", "Nueva sesión · Claude", |_, _| {}).detail("claude --verbose");
        for sought in ["", "sesion nueva", "CLAUDE crear", "verbose"] { assert!(command.fits(sought), "{sought}"); }
        assert!(!command.fits("nueva codex"));
    }
}
