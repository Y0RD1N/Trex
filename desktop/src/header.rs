//! La cabecera: en qué proyecto y chat se está, los iconos del panel derecho, lo que se puede abrir y los botones de la ventana. De
//! `src/components/{TerminalTabs,WindowControls}.tsx`. Si se esconde sola, asoma al llevar el puntero al borde de arriba.
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_protocol::SessionStatus;

use crate::far;
use crate::home::{Home, GENERAL};
use crate::host;
use crate::look::{icon, Look};
use crate::memo::Memo;
use crate::nav::{self, Place};
use crate::notices::{self, Notices};
use crate::over::{self, drops, Item, Line};
use crate::reveal::{watch, Edge, Reveal};
use crate::settings::Page;
use crate::shelf::{is_general, own, theirs, GENERAL_ID};
use crate::shell;
use crate::shortcuts::{label as keys, Shortcuts};
use crate::sidebar::{agents, plan, Sidebar};
use crate::split;
use crate::talk::side::Side;
use crate::ui::{chevron, low_shadow, press, tip, u, Pressable};
use crate::voice::indicator::Indicator;

/// Lo que mide, en los chats y en lo demás.
pub const HEIGHT: f32 = 48.;
/// Si se esconde sola, en este equipo.
const HIDES: &str = "cabecera-oculta";
/// Con menos sitio, los iconos del panel derecho van en un menú.
const TOOLS: f32 = 520.;

pub struct Header {
    home: Entity<Home>,
    place: Entity<Place>,
    bar: Entity<Sidebar>,
    notices: Entity<Notices>,
    pub reveal: Entity<Reveal>,
    /// El panel derecho del chat que se ve.
    pub side: Option<Entity<Side>>,
    voice: Entity<Indicator>,
    hides: bool,
    /// Solo la primera vez que se sabe qué quería la persona en la otra app.
    settled: bool,
}

impl Header {
    pub fn new(home: Entity<Home>, place: Entity<Place>, bar: Entity<Sidebar>, notices: Entity<Notices>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&home, window, |header: &mut Self, home, window, cx| {
            if !header.settled && !home.read(cx).projects.is_empty() {
                header.settled = true;
                let theirs = home.read(cx).ui.rest.get("autoHideTopBar").and_then(serde_json::Value::as_bool);
                if let (None, Some(hides)) = (Memo::get(HIDES, cx), theirs) { header.hide(hides, None, window, cx); }
            }
            cx.notify();
        }).detach();
        cx.observe(&place, |_, _, cx| cx.notify()).detach();
        cx.observe(&bar, |_, _, cx| cx.notify()).detach();
        cx.observe(&notices, |_, _, cx| cx.notify()).detach();
        let reveal = cx.new(|_| Reveal::new(Edge::Top, 28., (90, 380), |_, cx| over::busy(cx)));
        cx.observe(&reveal, |_, _, cx| cx.notify()).detach();
        let hides = Memo::get(HIDES, cx).is_none_or(|hides| hides != false);
        reveal.update(cx, |reveal, cx| reveal.enable(hides, Some(Duration::from_millis(1_400)), window, cx));
        Self { home, place, bar, notices, reveal, side: None, voice: cx.new(Indicator::new), hides, settled: false }
    }

    /// Está puesta: ocupa su sitio encima de lo demás.
    pub fn pinned(&self) -> bool { !self.hides }

    fn hide(&mut self, hides: bool, intro: Option<Duration>, window: &mut Window, cx: &mut Context<Self>) {
        self.hides = hides;
        self.reveal.update(cx, |reveal, cx| reveal.enable(hides, intro, window, cx));
        cx.notify();
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hides = !self.hides;
        Memo::set(HIDES, hides.into(), cx);
        self.hide(hides, Some(Duration::from_millis(1_400)), window, cx);
    }

    /// Los proyectos entre los que se cambia.
    fn projects(cx: &App) -> Vec<Line> {
        let Some(home) = nav::home(cx) else { return Vec::new() };
        let here = nav::here(cx);
        let line = |mark: &'static str, id: &str, name: &str| -> Line { let to = id.to_string(); Item::new(mark, name.to_string(), move |_, cx| nav::pick(&to, cx)).chosen(here.as_deref() == Some(id)).into() };
        let mut lines = Vec::new();
        if home.on("showGeneral", true) && home.projects.iter().any(|project| project.id == GENERAL_ID) { lines.extend([line("camp", GENERAL_ID, GENERAL), Line::Rule]); }
        let mine = own(home);
        lines.extend(mine.iter().map(|project| line("folder", &project.id, &project.name)));
        for far in &home.far {
            let theirs = theirs(home, &far.key);
            if theirs.is_empty() { continue; }
            lines.push(Line::Heading(far.name.clone().into()));
            lines.extend(theirs.iter().map(|project| line(if is_general(&project.id) { "camp" } else { "folder" }, &project.id, &project.name)));
        }
        if !mine.is_empty() || lines.len() > 2 { lines.push(Line::Rule); }
        lines.push(Item::new("folder-plus", "Nuevo proyecto", |_, cx| nav::add_project(cx)).into());
        lines
    }

    /// Los chats del proyecto y quién atiende el que se ve.
    fn chats(place: &Entity<Place>, cx: &App) -> Vec<Line> {
        let (Some(home), place) = (nav::home(cx), place.read(cx)) else { return Vec::new() };
        let Some(project) = place.project.clone() else { return Vec::new() };
        let name = home.projects.iter().find(|known| known.id == project).map(|project| project.name.clone()).unwrap_or_default();
        let profile = place.chat.as_ref().and_then(|id| home.chat(id)).and_then(|chat| home.profile_of(chat)).map(|profile| profile.name.clone());
        let mut lines = vec![Line::Heading(match profile { Some(profile) => format!("{name} · Perfil activo: {profile}"), None => name }.into())];
        lines.extend(home.of_project(&project).map(|chat| {
            let id = chat.id().to_string();
            let on = place.chat.as_deref() == Some(chat.id());
            Line::from(Item::new(chat.mark(), chat.title.clone(), move |_, cx| nav::go(&id, cx)).chosen(on))
        }));
        lines.push(Line::Rule);
        lines.push(Item::new("history", "Recuperar conversación…", move |window, cx| shell::recover(&project, window, cx)).into());
        lines
    }

    /// Lo que se puede empezar en este proyecto.
    fn starts(cx: &App) -> Vec<Line> {
        let (Some(home), Some(project)) = (nav::home(cx), nav::here(cx)) else { return Vec::new() };
        let shortcuts = Shortcuts::read(&home.settings.rest);
        let mut lines = agents(&project, "newClaudeTab", cx);
        if !is_general(&project) { lines.push(plan(&project)); }
        lines.push(Line::Rule);
        lines.push(Item::new("terminal", "Nueva terminal", |window, cx| shell::act("newShellTab", window, cx)).keys(keys(shortcuts.get("newShellTab"))).into());
        lines.push(Line::Rule);
        lines.push(Item::new("history", "Recuperar conversación…", move |window, cx| shell::recover(&project, window, cx)).keys(keys(shortcuts.get("recoverSessions"))).into());
        lines.push(Item::new("profiles", "Configurar perfiles…", |window, cx| shell::settings(Page::Profiles, window, cx)).into());
        lines
    }

    fn options(header: &WeakEntity<Self>, window: &Window, cx: &App) -> Vec<Line> {
        let shortcuts = nav::home(cx).map(|home| Shortcuts::read(&home.settings.rest));
        let hides = header.upgrade().is_some_and(|header| header.read(cx).hides);
        let key = |id: &str| shortcuts.as_ref().map(|shortcuts| keys(shortcuts.get(id))).unwrap_or_default();
        // Las notificaciones salen de la misma esquina que este menú.
        let corner = point(window.mouse_position().x + px(16.), px(HEIGHT) + px(2.));
        let mut lines = vec![
            Item::new("search", "Paleta de comandos", crate::palette::open).keys(key("commandPalette")).into(),
            Item::new("layout", "Distribución", move |_, cx| over::menu("Distribución de terminales", corner, 280., split::ways(nav::way(cx)), cx)).keys(key("toggleSplit")).off(nav::current(cx).is_none().then_some("Abre antes un chat o una terminal")).into(),
            Item::new("bell", "Notificaciones", move |_, cx| notices::open(corner, cx)).into(),
            Line::Rule,
            Item::new("gear", "Ajustes", |window, cx| shell::settings(Page::Appearance, window, cx)).keys(key("toggleSettings")).into(),
        ];
        if let Some(project) = nav::here(cx).filter(|project| far::server_of(project).is_none()) { lines.push(Item::new("folder", "Abrir carpeta del proyecto en el explorador", move |_, cx| nav::reveal(&project, cx)).into()); }
        lines.push(Item::new("maximize", "Ocultar esta barra automáticamente", |window, cx| shell::act("toggleTopBar", window, cx)).keys(key("toggleTopBar")).chosen(hides).into());
        lines.push(Line::Rule);
        lines.push(Item::new("power", "Salir de trex", |_, cx| host::leave(cx)).into());
        lines
    }

    /// Un botón de la cabecera.
    fn tool(id: &'static str, mark: &'static str, label: impl Into<SharedString>, look: Look) -> Pressable {
        let label = label.into();
        Self::tinted(id, mark, label, look.hover, look.text, look)
    }

    /// Uno que se tiñe de otro color al pasar por encima.
    fn tinted(id: &'static str, mark: &'static str, label: impl Into<SharedString>, back: Hsla, ink: Hsla, look: Look) -> Pressable {
        let label = label.into();
        tip(press(id, label.clone(), look), label).justify_center().size(u(32.)).rounded(u(10.)).text_color(look.muted).hover(move |button| button.bg(back).text_color(ink)).child(icon(mark, 18.))
    }

    fn bar(&self, room: f32, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (project, chat, waiting) = {
            let (home, place) = (self.home.read(cx), self.place.read(cx));
            (place.project.as_ref().and_then(|id| home.projects.iter().find(|project| project.id == *id)).map(|project| project.name.clone()),
                place.chat.as_ref().and_then(|id| home.chat(id)).map(|chat| (chat.title.clone(), chat.mark())), home.chats.iter().filter(|chat| chat.status == SessionStatus::Needs).count())
        };
        let (way, shortcuts) = (self.place.read(cx).divided().map(|layout| layout.way), Shortcuts::read(&self.home.read(cx).settings.rest));
        let (folded, unread) = (!self.bar.read(cx).visible(cx), self.notices.read(cx).unread());
        let opens = |button: Pressable| button.min_w_0().flex_shrink_1().h(u(32.)).px(u(if room < 560. { 4. } else { 8. })).gap(u(6.)).rounded(u(10.)).text_size(u(14.)).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text));
        let title = div().min_w_0().max_w(relative(0.62)).flex().items_center().gap(u(6.))
            .when(chat.is_none() || room > 420., |title| title.child(drops(opens(tip(press("cambiar-proyecto", format!("Cambiar de proyecto · {}", project.as_deref().unwrap_or("ninguno")), look), "Cambiar de proyecto"))
                .child(div().min_w_0().truncate().child(project.clone().unwrap_or_else(|| "Tu espacio".into()))), "Cambiar de proyecto", 280., |_, cx| Self::projects(cx)))
                .when(chat.is_some(), |title| title.child(div().flex_none().text_color(look.dim.opacity(0.65)).child("/"))))
            .children(chat.map(|(name, mark)| {
                let place = self.place.clone();
                drops(opens(tip(press("perfil-y-sesiones", format!("Perfil y sesiones · {name}"), look), "Perfil y sesiones")).child(icon(mark, 14.).text_color(look.accent_strong))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(name)).child(chevron(true, 13., look.muted)), "Perfil y sesiones", 280., move |_, cx| Self::chats(&place, cx))
            }));
        let line = || div().flex_none().w(px(1.)).h(u(18.)).bg(look.border);
        let side = self.side.clone().filter(|side| side.read(cx).shown().is_none()).map(|side| if room >= TOOLS { side.update(cx, |side, cx| side.bar(look, cx)).into_any_element() }
            else { drops(Self::tool("panel-del-chat", "list", "Panel del chat", look), "Panel del chat", 240., move |_, cx| Side::lines(&side, cx)).into_any_element() });
        let create = project.is_some().then(|| drops(Self::tool("nueva-sesion", "plus", "Nueva sesión", look), "Crear sesión", 280., |_, cx| Self::starts(cx)));
        let attention = (waiting > 0).then(|| Self::tool("te-esperan", "alert", if waiting == 1 { "1 chat espera".to_string() } else { format!("{waiting} chats esperan") }, look).text_color(look.warn).on_click(|_, window, cx| crate::inbox::open(crate::inbox::Section::Attention, window, cx)));
        let bell = (unread > 0).then(|| Self::tool("notificaciones", "bell", format!("Notificaciones ({unread} sin leer)"), look).relative().text_color(look.text).child(div().absolute().top(u(3.)).right(u(3.)).size(u(6.)).rounded_full().bg(look.accent_strong))
            .on_click(|event, _, cx| notices::open(point(event.position().x + px(16.), px(HEIGHT) + px(2.)), cx)));
        let me = cx.weak_entity();
        let more = drops(Self::tool("mas-opciones", "ellipsis", "Más opciones", look), "Más opciones", 320., move |window, cx| Self::options(&me, window, cx));
        let edge = |button: Pressable, area: WindowControlArea| button.window_control_area(area).occlude();
        let maximized = window.is_maximized();
        div().h(u(HEIGHT)).w_full().px(u(12.)).flex().items_center().gap(u(4.)).text_color(look.text)
            .when(folded, |bar| bar.child(Self::tool("abrir-barra", "panel", "Mostrar barra lateral", look).on_click(|_, window, cx| shell::act("toggleSidebar", window, cx))))
            .child(title)
            // Por aquí se arrastra la ventana.
            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .children(side.map(|tools| div().flex_none().flex().items_center().gap(u(8.)).mr(u(4.)).child(tools).child(line())))
            .children(way.map(|way| split::button(way, &keys(shortcuts.get("toggleSplit")), look))).children(create).children(attention).child(self.voice.clone()).children(bell).child(more)
            .child(line().ml(u(4.)).mr(u(4.)))
            .child(div().id("controles").role(Role::Group).aria_label("Controles de ventana").flex_none().flex().items_center().gap(u(2.))
                .child(edge(Self::tool("minimizar", "minimize", "Minimizar", look), WindowControlArea::Min).on_click(|_, window, _| window.minimize_window()))
                .child(edge(Self::tool("maximizar", if maximized { "restore" } else { "maximize" }, if maximized { "Restaurar" } else { "Maximizar" }, look), WindowControlArea::Max).on_click(|_, window, _| window.zoom_window()))
                .child(edge(Self::tinted("cerrar", "close", if host::stays(cx) { "Cerrar · sigue en la bandeja" } else { "Cerrar" }, look.danger_tint.back, look.danger, look), WindowControlArea::Close).on_click(|_, window, cx| host::close(window, cx))))
    }
}

impl Render for Header {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let height = u(HEIGHT);
        self.reveal.update(cx, |reveal, _| reveal.extent = height.to_pixels(window.rem_size()));
        let shown = self.reveal.read(cx).shown;
        let listen = watch(&self.reveal);
        if self.hides && !shown { return div().child(listen).into_any_element(); }
        let taken = self.bar.read(cx).room();
        let room = window.viewport_size().width / window.rem_size() * crate::ui::BASE - taken - 24.;
        let bar = self.bar(room, look, window, cx).child(listen);
        if !self.hides { return bar.flex_none().into_any_element(); }
        let bar = bar.absolute().top_0().left_0().right_0().occlude().bg(look.app).shadow(low_shadow(look));
        if cx.reduce_motion() { return bar.into_any_element(); }
        bar.with_animation("baja", Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()), move |bar, done| bar.top(height * (done - 1.))).into_any_element()
    }
}
