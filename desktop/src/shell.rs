//! La ventana entera: la barra lateral, la cabecera y lo que se está mirando. Dónde se está lo lleva [`crate::nav`]; aquí se enseña,
//! se atienden los atajos y se reparte lo que llega del servidor.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;
use trex_protocol::Found;

use crate::chat::Chat;
use crate::clock::now;
use crate::far;
use crate::header::{Header, HEIGHT};
use crate::home::{Home, State};
use crate::host::{self, Source};
use crate::link::{ask, Link, News};
use crate::look::{self, Look};
use crate::nav::{self, Place};
use crate::notices::{self, Notices};
use crate::office::{self, Office};
use crate::over::{self, Over};
use crate::servers;
use crate::settings::{self, Page, Said, Settings};
use crate::shelf::GENERAL_ID;
use crate::shortcuts::Shortcuts;
use crate::sidebar::Sidebar;
use crate::split::{self, Way};
use crate::start;
use crate::talk::media::Media;
use crate::talk::view::View;
use crate::talk::viewer::{self, Viewer};
use crate::terminal::Terminal;
use crate::ui::{press, u};
use crate::updates;
use crate::visit::Visit;

/// Mientras se escribe en un campo que no es el del chat, solo valen los que llevan a otro sitio.
const ANYWHERE: [&str; 6] = ["commandPalette", "openProject", "focusSearch", "toggleSidebar", "toggleTopBar", "toggleSettings"];
/// El tamaño de la letra de las terminales: el de fábrica, el menor y el mayor.
const LETTER: (f32, f32, f32) = (14., 10., 24.);

pub struct Shell {
    link: Link,
    home: Entity<Home>,
    place: Entity<Place>,
    sidebar: Entity<Sidebar>,
    header: Entity<Header>,
    notices: Entity<Notices>,
    /// Los chats que ya se abrieron en esta ventana: al volver a uno se ve como estaba. Solo se sigue el que está a la vista.
    views: HashMap<String, Entity<View>>,
    /// Lo mismo con las terminales.
    terminals: HashMap<String, Entity<Terminal>>,
    /// El chat o la terminal que se mira, y todo lo que está a la vista: con la ventana dividida son varios.
    shown: Option<String>,
    visible: Vec<String>,
    viewer: Entity<Viewer>,
    over: Entity<Over>,
    settings: Option<Entity<Settings>>,
    office: Option<Entity<Office>>,
    streams: u64,
    /// El chat que pidió la orden de arranque, hasta que aparece en la lista.
    wanted: Option<String>,
    _keys: Subscription,
}

struct Front(WeakEntity<Shell>);
impl Global for Front {}

/// Le pide algo a la ventana desde cualquier sitio. Se hace al acabar lo que esté en marcha.
fn on(window: &mut Window, cx: &mut App, act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static) {
    window.defer(cx, move |window, cx| if let Some(shell) = cx.try_global::<Front>().and_then(|front| front.0.upgrade()) { shell.update(cx, |shell, cx| act(shell, window, cx)); });
}

/// Abre los Ajustes por una página.
pub fn settings(page: Page, window: &mut Window, cx: &mut App) { on(window, cx, move |shell, window, cx| shell.open_settings(page, window, cx)); }

/// Abre «Recuperar conversación» de un proyecto.
pub fn recover(project: &str, window: &mut Window, cx: &mut App) { let project = project.to_string(); window.defer(cx, move |window, cx| crate::recover::open(&project, window, cx)); }

/// Abre la conversación de algo que se encontró y lleva el hilo hasta ello. Si no está abierta, la recupera.
pub fn jump(found: Found, window: &mut Window, cx: &mut App) {
    let place = &found.location;
    let Some(home) = nav::home(cx) else { return };
    let open = home.chats.iter().find(|chat| chat.tab.project_id == place.project_id && chat.tab.launch.as_ref().is_some_and(|launch| launch.profile_id.as_ref() == Some(&place.profile_id)) && chat.tab.conversation_id.as_ref() == Some(&place.conversation_id)).map(|chat| chat.id().to_string());
    if open.is_none() && !(home.projects.iter().any(|project| project.id == place.project_id) && home.settings_of(&place.project_id).profiles.iter().any(|profile| profile.id == place.profile_id)) {
        return over::say("El proyecto o la cuenta de esta conversación ya no están disponibles.", cx);
    }
    let asked = open.is_none().then(|| ask("chat.new", crate::inbox::reopening(&found), cx));
    window.spawn(cx, async move |cx| {
        let id = match (open, asked) {
            (Some(id), _) => { let _ = cx.update(|_, cx| nav::go(&id, cx)); id }
            (None, Some(asked)) => match asked.await {
                Ok(Ok(id)) => { let id = id.as_str().unwrap_or_default().to_string(); let _ = cx.update(|_, cx| nav::expect(id.clone(), cx)); id }
                Ok(Err(why)) => { let _ = cx.update(|_, cx| over::say(why, cx)); return; }
                Err(_) => return,
            },
            _ => return,
        };
        // El hilo llega a trozos: se espera a que esté y, ya cargado, un poco más.
        let (mut loaded, start) = (None, Instant::now());
        while start.elapsed() < Duration::from_secs(30) {
            let seen = cx.update(|_, cx| {
                let shell = cx.try_global::<Front>().and_then(|front| front.0.upgrade())?;
                if nav::current(cx).as_ref() != Some(&id) && loaded.is_some() { return Some(true); }
                let view = shell.read(cx).views.get(&id).cloned()?;
                view.update(cx, |view, cx| view.jump(&found, cx))
            });
            match seen {
                Ok(Some(true)) | Err(_) => return,
                Ok(Some(false)) if loaded.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(3500) => break,
                _ => {}
            }
            cx.background_executor().timer(Duration::from_millis(120)).await;
        }
        let _ = cx.update(|_, cx| over::say("Se abrió la conversación. El mensaje no está entre los que cargó el proveedor.", cx));
    }).detach();
}

/// Hace lo que hace un atajo, por su nombre en [`crate::shortcuts::ACTIONS`].
pub fn act(id: &'static str, window: &mut Window, cx: &mut App) { on(window, cx, move |shell, window, cx| shell.act(id, window, cx)); }

/// Vuelve a mirar qué asistentes hay en el equipo del servidor.
pub fn detect(cx: &mut App) {
    let Some(shell) = cx.try_global::<Front>().and_then(|front| front.0.upgrade()) else { return };
    let home = shell.read(cx).home.clone();
    home.update(cx, |home, cx| { home.assistants = None; cx.notify(); });
    let answer = ask("assistants", json!({}), cx);
    cx.spawn(async move |cx| if let Ok(Ok(found)) = answer.await { home.update(cx, |home, cx| { home.assistants = serde_json::from_value(found).ok(); cx.notify(); }); }).detach();
}

impl Shell {
    pub fn new(link: Link, mut news: UnboundedReceiver<News>, source: &Source, wanted: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = cx.new(|_| Home::default());
        host::install(source, home.clone(), window, cx);
        servers::install(link.clone(), home.clone(), cx);
        let place = nav::install(home.clone(), cx);
        let notices = notices::install(cx);
        let updates = updates::install(window, cx);
        cx.observe(&updates, |shell, _, cx| shell.sidebar.update(cx, |_, cx| cx.notify())).detach();
        Media::install(link.clone(), cx);
        cx.set_global(Front(cx.weak_entity()));
        cx.observe(&home, |_, home, cx| { look::wear(&settings::draft::whole(home.read(cx)), cx); cx.notify(); }).detach();
        cx.observe_in(&place, window, |shell, _, window, cx| { shell.follow(window, cx); cx.notify(); }).detach();
        cx.spawn_in(window, async move |shell, cx| {
            while let Some(first) = news.recv().await {
                // Lo que llega junto se pinta junto.
                let mut batch = vec![first];
                while let Ok(more) = news.try_recv() { batch.push(more); }
                if shell.update_in(cx, |shell, window, cx| for news in batch { shell.hear(news, window, cx); }).is_err() { return; }
            }
        }).detach();
        // Con Trex delante no hace falta avisar en el móvil.
        let face = |_: &mut Self, window: &mut Window, cx: &mut Context<Self>| cx.global::<Link>().face(window.is_window_active());
        cx.observe_window_activation(window, face).detach();
        cx.defer_in(window, face);
        let here = window.window_handle();
        let me = cx.weak_entity();
        // Antes que nadie: un campo de texto se quedaría con algunas de estas teclas.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != here { return; }
            let Some(shell) = me.upgrade() else { return };
            if shell.update(cx, |shell, cx| shell.key(&event.keystroke, window, cx)) { cx.stop_propagation(); }
        });
        let sidebar = cx.new(|cx| Sidebar::new(home.clone(), place.clone(), window, cx));
        cx.observe(&sidebar, |_, _, cx| cx.notify()).detach();
        let header = cx.new(|cx| Header::new(home.clone(), place.clone(), sidebar.clone(), notices.clone(), window, cx));
        cx.observe(&header, |_, _, cx| cx.notify()).detach();
        Self { link, home, place, sidebar, header, notices, views: HashMap::new(), terminals: HashMap::new(), shown: None, visible: Vec::new(), viewer: viewer::install(cx), over: over::install(cx), settings: None, office: None, streams: now(), wanted, _keys: keys }
    }

    fn hear(&mut self, news: News, window: &mut Window, cx: &mut Context<Self>) {
        match news {
            News::On => {
                self.home.update(cx, |home, cx| { home.trouble = None; cx.notify(); });
                Media::of(cx).update(cx, |media, cx| media.connected(cx));
                look::tell_phones(cx);
                cx.defer(detect);
                // Lo que se veía hay que volver a seguirlo.
                (self.shown, self.visible) = (None, Vec::new());
                self.follow(window, cx);
                if let Some(office) = &self.office { office.update(cx, |office, cx| office.back(cx)); }
            }
            News::Off(why) => self.home.update(cx, |home, cx| { home.trouble = Some(why.into()); cx.notify(); }),
            News::Home(home) => {
                self.home.update(cx, |known, cx| { known.update(*home); cx.notify(); });
                self.listed(cx);
            }
            News::Chat(patch) => {
                let Some(patch) = office::hear(patch, cx) else { return };
                let Some(view) = patch.get("chat").and_then(Value::as_str).and_then(|id| self.views.get(id)) else { return };
                let chat = view.read(cx).chat.clone();
                chat.update(cx, |chat, cx| chat.hear(patch, cx));
            }
            News::Images(chat) => if let Some(view) = self.views.get(&chat) { let studio = view.read(cx).studio.clone(); studio.update(cx, |studio, cx| studio.refresh(cx)); },
            News::Alert(alert) => {
                let seen = self.visible.contains(&alert.chat) && self.settings.is_none() && window.is_window_active();
                let home = self.home.clone();
                let notice = self.notices.update(cx, |notices, cx| { cx.notify(); notices.hear(&alert, home.read(cx), seen).cloned() });
                if let Some(notice) = notice { notices::tell(&notice, window.is_window_active(), cx); }
            }
            // La ventana no se puede mover desde dentro de sí misma.
            News::Show => cx.defer(host::show),
            News::Visit(key, what) => {
                let news = matches!(what, Visit::Home(_));
                if servers::hear(&key, what, window, cx) {
                    let theirs = |id: &String| far::server_of(id) == Some(key.as_str());
                    self.visible.retain(|id| !theirs(id));
                    if self.shown.as_ref().is_some_and(theirs) { self.shown = None; }
                    self.follow(window, cx);
                }
                if news { self.listed(cx); }
            }
        }
    }

    /// Llegó la lista de un servidor: se suelta lo que ya no está y se va a lo que se pidió al abrir.
    fn listed(&mut self, cx: &mut Context<Self>) {
        let home = self.home.read(cx);
        self.views.retain(|id, _| home.chat(id).is_some());
        self.terminals.retain(|id, _| home.chat(id).is_some());
        let first = self.wanted.as_ref().and_then(|wanted| home.chats.iter().find(|chat| chat.id() == wanted || chat.title == *wanted)).map(|chat| chat.id().to_string());
        nav::arrive(cx);
        if let Some(id) = first { self.wanted = None; nav::go(&id, cx); }
    }

    /// Lo que se acaba de abrir se lleva el foco, salvo que haya algo encima o se esté cambiando un nombre: el primer clic de un doble clic también abre.
    fn takes_focus(&self, cx: &App) -> bool { !over::is_open(cx) && !self.sidebar.read(cx).renaming() }

    fn view(&self) -> Option<&Entity<View>> { self.views.get(self.shown.as_ref()?) }

    /// Enseña lo que toca y deja de seguir lo que ya no se ve.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (next, visible, pointed, office) = self.place.update(cx, |place, _| (place.chat.clone().filter(|_| !place.office), place.visible(), std::mem::take(&mut place.pointed), place.office));
        if office != self.office.is_some() { self.office = office.then(|| cx.new(|cx| Office::new(self.home.clone(), self.place.clone(), self.notices.clone(), window, cx))); }
        let before = std::mem::replace(&mut self.visible, visible.clone());
        for id in before.iter().filter(|id| !visible.contains(id)) { if let Some(view) = self.views.get(id) { let chat = view.read(cx).chat.clone(); chat.update(cx, |chat, _| chat.leave()); } }
        for id in visible.iter().filter(|id| !before.contains(id)) { self.open(id, window, cx); }
        let inside = self.place.read(cx).inside.clone();
        for view in visible.iter().filter_map(|id| self.views.get(id)).cloned().collect::<Vec<_>>() { view.update(cx, |view, cx| { let here = inside.as_ref().filter(|inside| inside.chat == view.chat.read(cx).id); view.look(here, window, cx); }); }
        if next != self.shown {
            self.shown = next;
            let side = self.view().map(|view| view.read(cx).side.clone());
            self.header.update(cx, |header, cx| { header.side = side; cx.notify(); });
            if !pointed && self.takes_focus(cx) { self.focus_shown(window, cx); }
        }
        cx.notify();
    }

    fn focus_shown(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.view() { let composer = view.read(cx).composer.clone(); composer.update(cx, |composer, cx| composer.focus(window, cx)); }
        else if let Some(terminal) = self.shown.as_ref().and_then(|id| self.terminals.get(id)).cloned() { terminal.update(cx, |terminal, cx| terminal.focus(window, cx)); }
    }

    /// Prepara un chat o una terminal que empieza a verse.
    fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((provider, terminal)) = self.home.read(cx).chat(id).map(|chat| (chat.provider, chat.is_terminal())) else { return };
        self.notices.update(cx, |notices, cx| if notices.seen(id) { cx.notify(); });
        if terminal { self.terminals.entry(id.into()).or_insert_with(|| cx.new(|cx| Terminal::new(id.into(), window, cx))); return; }
        self.streams += 1;
        let (stream, link, home, header) = (self.streams, self.link.clone(), self.home.clone(), self.header.clone());
        let view = self.views.entry(id.into()).or_insert_with(|| {
            let chat = cx.new(|_| Chat::new(id.into(), provider, link));
            let view = cx.new(|cx| View::new(chat, home, window, cx));
            // Los iconos de su panel derecho van en la cabecera.
            let side = view.read(cx).side.clone();
            cx.observe(&side, move |_, _, cx| header.update(cx, |_, cx| cx.notify())).detach();
            view
        }).clone();
        let chat = view.read(cx).chat.clone();
        chat.update(cx, |chat, _| chat.follow(stream));
        // Para las pruebas de la ventana, que no pueden arrastrar archivos desde fuera.
        #[cfg(feature = "pruebas")]
        if let Some(files) = std::env::var_os("TREX_ADJUNTAR") { let composer = view.read(cx).composer.clone(); composer.update(cx, |composer, cx| composer.attach(&std::env::split_paths(&files).collect::<Vec<_>>(), window, cx)); }
    }

    fn open_settings(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = &self.settings { settings.update(cx, |settings, cx| settings.show(page, cx)); return; }
        let before = window.focused(cx);
        if let Some(id) = &self.shown { let folder = self.home.read(cx).folder(id).to_string_lossy().into_owned(); cx.set_global(settings::draft::Here(folder)); }
        let settings = cx.new(|cx| Settings::new(self.home.clone(), page, window, cx));
        cx.subscribe_in(&settings, window, move |shell, _, said, window, cx| match said {
            Said::Closed => { shell.settings = None; if let Some(before) = &before { window.focus(before, cx); } cx.notify(); }
        }).detach();
        self.settings = Some(settings);
        cx.notify();
    }

    // --- Atajos ----------------------------------------------------------------------------------

    /// Contesta si la tecla era para la ventana.
    fn key(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shortcuts = Shortcuts::read(&self.home.read(cx).settings.rest);
        let held = stroke.modifiers;
        let id = shortcuts.action(stroke).filter(|id| !matches!(*id, "terminalSearch" | "copySelection") && (*id != "openProject" || self.rooted(cx)));
        let nth = if held.secondary(cx) && !held.alt && !held.shift { stroke.key.parse::<usize>().ok().filter(|digit| (1..=9).contains(digit)) } else { None };
        if id.is_none() && nth.is_none() { return false; }
        // Donde se está escribiendo: en el chat valen todos; en otro campo, los que llevan a otro sitio; al elegir un atajo nuevo, ninguno.
        let contexts = window.context_stack();
        let within = |name: &str| contexts.iter().any(|context| context.contains(name));
        let composing = self.view().is_some_and(|view| view.read(cx).composer.focus_handle(cx).contains_focused(window, cx));
        let typing = within("Input") && !composing;
        if within("AtajoNuevo") { return false; }
        if over::busy(cx) { return !typing; }
        if self.settings.is_some() {
            if id != Some("toggleSettings") { return !typing && id.is_some(); }
        } else if typing && !id.is_some_and(|id| ANYWHERE.contains(&id)) { return false; }
        match (id, nth) { (Some(id), _) => self.act(id, window, cx), (None, Some(at)) => nav::nth(at - 1, cx), _ => {} }
        true
    }

    /// Hay carpetas de proyectos: sin ellas el atajo del lanzador no existe.
    fn rooted(&self, cx: &App) -> bool { self.home.read(cx).settings.rest.get("projectLauncher").and_then(|launcher| launcher["roots"].as_array()).is_some_and(|roots| !roots.is_empty()) }

    fn act(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let here = nav::here(cx);
        match id {
            "commandPalette" => window.defer(cx, crate::palette::open),
            "openProject" => window.defer(cx, crate::launch::open),
            "focusSearch" => self.sidebar.update(cx, |bar, cx| bar.seek(window, cx)),
            "newClaudeTab" => if let Some(project) = here { nav::create(&project, None, cx); },
            "newGeneralChat" => nav::create(GENERAL_ID, None, cx),
            "newShellTab" => if let Some(project) = here { nav::create_terminal(&project, cx); },
            "toggleOffice" => nav::office(!nav::in_office(cx), cx),
            "closeTab" if self.office.is_some() => nav::office(false, cx),
            "closeTab" => if let Some(chat) = nav::current(cx) { nav::close(&chat, None, cx); },
            "nextTab" => nav::turn(1, cx),
            "prevTab" => nav::turn(-1, cx),
            "toggleSplit" => nav::divide(nav::way(cx).is_none().then_some(Way::Columns), cx),
            "focusOtherPane" => nav::next_pane(cx),
            "recoverSessions" => if let Some(project) = here { recover(&project, window, cx); },
            "toggleSettings" => match self.settings.clone() { Some(settings) => settings.update(cx, |settings, cx| settings.leave(None, cx)), None => self.open_settings(Page::Appearance, window, cx) },
            "toggleSidebar" => self.sidebar.update(cx, |bar, cx| bar.toggle(window, cx)),
            "toggleTopBar" => self.header.update(cx, |header, cx| header.toggle(window, cx)),
            "toggleTheme" => { let dark = Look::of(cx).dark; Look::set(!dark, cx); }
            "openInExplorer" => if let Some(project) = here { nav::reveal(&project, cx); },
            "increaseFont" => self.letter(Some(1.), cx),
            "decreaseFont" => self.letter(Some(-1.), cx),
            "resetFont" => self.letter(None, cx),
            _ => over::say("Eso todavía no está en esta ventana.", cx),
        }
    }

    fn letter(&mut self, by: Option<f32>, cx: &mut Context<Self>) {
        let size = by.map_or(LETTER.0, |by| (self.home.read(cx).number("fontSize", LETTER.0) + by).clamp(LETTER.1, LETTER.2));
        over::report(ask("desk.settings", crate::home::changes("fontSize", json!(size.round() as u32)), cx), cx);
    }

    // --- Lo que se ve ----------------------------------------------------------------------------

    /// La oficina, el chat, el inicio de su proyecto o la bienvenida.
    fn front(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let peeking = { let header = self.header.read(cx); !header.pinned() && header.reveal.read(cx).shown };
        if let Some(office) = &self.office {
            office.update(cx, |office, cx| office.cover(if peeking { HEIGHT } else { 0. }, cx));
            return office.clone().into_any_element();
        }
        let inside = |id: &str| self.views.get(id).map(|view| view.clone().into_any_element()).or_else(|| Some(self.terminals.get(id)?.clone().into_any_element()));
        let place = self.place.read(cx);
        if let (Some(project), Some(active), Some(layout)) = (&place.project, &self.shown, place.split()) {
            let home = self.home.read(cx);
            // La cabecera que asoma aparta los paneles: encima taparía las suyas.
            let taken = if peeking { u(HEIGHT).to_pixels(window.rem_size()) } else { px(0.) };
            let panes = if place.alone() { inside(active).map(|inside| split::alone(layout, project, active, home, look, taken, inside)) } else { Some(split::panes(layout, project, active, home, look, taken, inside)) };
            if let Some(panes) = panes { return div().absolute().left_0().right_0().bottom_0().top(taken).child(panes).into_any_element(); }
        }
        if let Some(view) = self.view() { return view.clone().into_any_element(); }
        if let Some(terminal) = self.shown.as_ref().and_then(|id| self.terminals.get(id)) { return start::framed(look, window).overflow_hidden().child(terminal.clone()).into_any_element(); }
        let home = self.home.clone();
        let known = home.read(cx);
        // Hasta saber qué hay no se dice que no hay nada.
        if known.projects.is_empty() { return div().size_full().into_any_element(); }
        let project = self.place.read(cx).project.as_ref().and_then(|id| known.projects.iter().find(|project| project.id == *id));
        match project {
            Some(project) => start::project(project, known, look, window),
            None => { let known = known.sketch(); start::welcome(&known, look, window, cx) }
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let trouble = self.home.read(cx).trouble.clone();
        // Lo que se ve es de otro equipo y no hay conexión con él: lo de allí sigue, pero aquí está parado.
        let lost = { let (home, place) = (self.home.read(cx), self.place.read(cx)); place.project.as_ref().filter(|_| !place.office).and_then(|project| home.far_of(project)).filter(|far| far.state != State::On).map(|far| (far.key.clone(), far.name.clone(), far.state.clone())) };
        let (folded, pinned) = (self.sidebar.read(cx).folded, self.header.read(cx).pinned());
        let front = self.front(look, window, cx);
        let main = div().relative().flex_1().min_w_0().h_full().flex().flex_col().bg(look.layer)
            .when(pinned, |main| main.child(self.header.clone()))
            .when_some(trouble, |main, trouble| main.child(div().id("sin-conexion").role(Role::Alert).mx_auto().my(u(6.)).px(u(12.)).py(u(4.)).rounded_full().bg(look.surface).text_size(u(12.)).text_color(look.warn).child(trouble)))
            .children(lost.map(|(key, name, state)| {
                let (what, told) = (servers::remedy(&state), format!("{name} · {}", servers::told(&state)));
                div().id("servidor-sin-conexion").role(Role::Alert).mx_auto().my(u(6.)).max_w_full().pl(u(12.)).pr(u(if what.is_some() { 4. } else { 12. })).min_h(u(28.)).flex().items_center().gap(u(8.)).rounded(u(14.)).border_1().border_color(look.edge).bg(look.surface).text_size(u(12.)).text_color(if what.is_some() { look.warn } else { look.muted })
                    .child(div().min_w_0().truncate().child(told)).children(what.map(|what| press("volver-a-entrar", what, look).h(u(22.)).px(u(8.)).rounded(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.text).hover(move |link| link.bg(look.hover)).child(what).on_click(move |_, window, cx| servers::visit(&key, window, cx))))
            }))
            .child(div().relative().flex_1().min_h_0().child(front))
            // Escondida, va encima de lo demás: asomar no mueve nada.
            .when(!pinned, |main| main.child(self.header.clone()));
        div().id("trex").role(Role::Application).aria_label("trex").relative().size_full().flex().bg(look.ground).text_color(look.text).text_size(u(14.)).capture_any_mouse_down(|_, _, _| crate::ui::pressed())
            .when(!folded, |shell| shell.child(self.sidebar.clone())).child(main)
            .when(folded, |shell| shell.child(div().absolute().top_0().bottom_0().left_0().child(self.sidebar.clone())))
            .children(self.settings.clone())
            .child(self.viewer.clone())
            .child(self.over.clone())
    }
}
