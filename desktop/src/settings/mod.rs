//! Ajustes. Ocupa la ventana entera: a la izquierda las secciones y el buscador, a la derecha la página y, si hay cambios, la barra
//! para guardarlos. De `src/components/SettingsPanel.tsx`. Cada página es una vista propia que lee y cambia el [`Draft`].
mod about;
mod accent;
mod appearance;
mod apps;
mod asked;
mod browser;
pub mod draft;
mod integrations;
mod memory;
mod messages;
mod notifications;
mod pages;
mod pairing;
pub mod parts;
mod profiles;
mod projects;
mod remote;
mod servers;
mod sessions;
mod shortcuts;
mod skills;
mod terminal;
mod trex_cli;
mod voice;
mod window;

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use draft::{Draft, Found};
pub use pages::Page;
use pages::{find, Group, Hit, ABOUT, GROUPS};

use crate::home::Home;
use crate::look::{icon, Look, MONO};
use crate::over::{self, Ask};
use crate::ui::{button, icon_button, off, press, shadow, u, Choice, Kind};

/// Cuánto se ve enmarcado lo que se buscó.
const SHOWN: Duration = Duration::from_secs(3);

/// La vista de una página.
fn view(page: Page, draft: &Entity<Draft>, window: &mut Window, cx: &mut Context<Settings>) -> AnyView {
    let draft = draft.clone();
    match page {
        Page::Profiles => cx.new(|cx| profiles::Profiles::new(draft, window, cx)).into(),
        Page::Messages => cx.new(|_| messages::Messages(draft)).into(),
        Page::Summary => cx.new(|cx| messages::Summary::new(draft, window, cx)).into(),
        Page::Memory => cx.new(memory::Memory::new).into(),
        Page::Skills => cx.new(|cx| skills::Skills::new(draft, window, cx)).into(),
        Page::Integrations => cx.new(|cx| integrations::Integrations::new(draft, window, cx)).into(),
        Page::Apps => cx.new(|cx| apps::Apps::new(draft, cx)).into(),
        Page::Browser => cx.new(|cx| browser::Browsers::new(window, cx)).into(),
        Page::Servers => cx.new(|cx| servers::Servers::new(draft, cx)).into(),
        Page::Remote => cx.new(|cx| remote::Remote::new(window, cx)).into(),
        Page::Projects => cx.new(|_| projects::Projects::new(draft)).into(),
        Page::Appearance => cx.new(|cx| appearance::Appearance::new(draft, cx)).into(),
        Page::Window | Page::Palette => cx.new(|cx| window::Workspace::new(draft, page, cx)).into(),
        Page::Sessions => cx.new(|cx| sessions::Sessions::new(draft, cx)).into(),
        Page::Notifications => cx.new(|cx| notifications::Notifications::new(draft, cx)).into(),
        Page::Terminal => cx.new(|cx| terminal::Terminal::new(draft, window, cx)).into(),
        Page::Cursor => cx.new(|cx| terminal::Cursor::new(draft, cx)).into(),
        Page::Shortcuts => cx.new(|cx| shortcuts::Keys::new(draft, window, cx)).into(),
        Page::Voice | Page::Audio | Page::Orb => cx.new(|cx| voice::Voice::new(draft, page, window, cx)).into(),
        Page::About => cx.new(|cx| about::About::new(draft, cx)).into(),
    }
}

pub enum Said { Closed }
impl EventEmitter<Said> for Settings {}

pub struct Settings {
    draft: Entity<Draft>,
    page: Page,
    /// Las que ya se abrieron: volver a una no pierde lo que tenía a medias.
    views: HashMap<Page, AnyView>,
    search: Entity<InputState>,
    hits: Vec<Hit>,
    at: usize,
    close: FocusHandle,
    asking: bool,
}

impl Settings {
    pub fn new(home: Entity<Home>, page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = cx.new(|cx| Draft::new(home, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar ajuste"));
        cx.observe(&draft, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&draft, |settings, _, page: &Page, cx| settings.show(*page, cx)).detach();
        cx.observe(&search, |settings, search, cx| { settings.hits = find(&search.read(cx).value(), &shortcuts::entries()); settings.at = 0; cx.notify(); }).detach();
        let close = cx.focus_handle().tab_stop(true);
        window.focus(&close, cx);
        // Al guardar o descartar desaparece el botón pulsado: sin esto Escape y Ctrl+K dejarían de llegar aquí.
        cx.on_focus_lost(window, |settings, window, cx| window.focus(&settings.close, cx)).detach();
        Self { draft, page, views: HashMap::new(), search, hits: Vec::new(), at: 0, close, asking: false }
    }

    pub fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == page { return; }
        self.page = page;
        self.draft.update(cx, |draft, _| { draft.found = None; draft.scroll.set_offset(point(px(0.), px(0.))); });
        cx.notify();
    }

    /// Cierra, preguntando antes si se pierde algo.
    pub fn leave(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let draft = self.draft.read(cx);
        if self.asking || draft.working().is_some() { return; }
        if !draft.dirty() { cx.emit(Said::Closed); return; }
        self.asking = true;
        let answer = over::confirm(Ask::new("¿Descartar los cambios?").message("Tus ajustes todavía no se han guardado. Si sales, se recupera la configuración anterior.").confirm("Descartar").cancel("Seguir editando").danger(), at, cx);
        cx.spawn(async move |settings, cx| {
            let left = answer.await.unwrap_or(false);
            let _ = settings.update(cx, |settings, cx| { settings.asking = false; if left { cx.emit(Said::Closed); } });
        }).detach();
    }

    fn pick(&mut self, hit: Hit, window: &mut Window, cx: &mut Context<Self>) {
        self.show(hit.page, cx);
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        window.focus(&self.close, cx);
        if hit.target.is_empty() { return; }
        self.draft.update(cx, |draft, cx| {
            draft.found = Some(Found { target: hit.target.clone(), reached: false });
            cx.spawn(async move |draft, cx| {
                cx.background_executor().timer(SHOWN).await;
                let _ = draft.update(cx, |draft, cx| if draft.found.as_ref().is_some_and(|found| found.target == hit.target) { draft.found = None; cx.notify(); });
            }).detach();
            cx.notify();
        });
    }

    fn typed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.hits.len();
        match event.keystroke.key.as_str() {
            "escape" => { if self.search.read(cx).value().is_empty() { window.focus(&self.close, cx); } else { self.search.update(cx, |search, cx| search.set_value("", window, cx)); } }
            "enter" if count > 0 => { let hit = self.hits[self.at].clone(); self.pick(hit, window, cx); }
            "down" if count > 0 => self.at = (self.at + 1) % count,
            "up" if count > 0 => self.at = (self.at + count - 1) % count,
            _ => return,
        }
        cx.notify();
        cx.stop_propagation();
    }

    fn searcher(&self, look: Look, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (asked, here) = (!self.search.read(cx).value().trim().is_empty(), self.search.focus_handle(cx).contains_focused(window, cx));
        let found = asked.then(|| {
            let rows: Vec<AnyElement> = self.hits.iter().enumerate().map(|(at, hit)| {
                let chosen = hit.clone();
                press(("hallado", at), hit.label.clone(), look).role(Role::ListBoxOption).tab_stop(false).aria_selected(at == self.at).flex_col().items_start().gap(px(2.)).px(u(11.)).py(u(9.)).rounded(u(9.)).when(at == self.at, |row| row.bg(look.selected)).hover(move |row| row.bg(look.selected))
                    .child(div().text_size(u(13.5)).font_weight(FontWeight::MEDIUM).text_color(look.text).child(hit.label.clone())).when(!hit.path.is_empty(), |row| row.child(div().text_size(u(12.)).text_color(look.muted).child(hit.path.clone())))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()).on_click(cx.listener(move |settings, _, window, cx| settings.pick(chosen.clone(), window, cx))).into_any_element()
            }).collect();
            deferred(div().id("ajustes-encontrados").role(Role::ListBox).aria_label("Ajustes encontrados").absolute().top(u(44.)).left(u(-2.)).occlude().w(u(290.)).max_h(u(490.)).overflow_y_scroll().flex().flex_col().p(u(6.)).rounded(u(15.)).border_1().border_color(look.border).bg(look.surface).shadow(shadow(look))
                .when(rows.is_empty(), |list| list.child(div().px(u(11.)).py(u(9.)).text_size(u(13.5)).text_color(look.dim).child("Sin resultados"))).children(rows)).with_priority(1)
        });
        div().relative().flex_none().mx(u(5.)).min_h(u(36.)).px(u(10.)).flex().items_center().gap(u(9.)).rounded(u(11.)).border_1().border_color(if here { look.dim } else { look.edge }).bg(look.fill).text_color(look.dim)
            .capture_key_down(cx.listener(Self::typed)).child(icon("search", 16.)).child(div().flex_1().min_w_0().child(Input::new(&self.search).appearance(false).bordered(false).p_0().text_size(u(13.5)).aria_label("Buscar ajuste")))
            .when(!asked, |field| field.child(div().font_family(MONO).text_size(u(11.)).child(if cfg!(target_os = "macos") { "⌘ K" } else { "Ctrl K" }))).children(found)
    }

    fn side(&self, look: Look, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = self.page.group();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (at, item) in GROUPS.iter().enumerate() {
            if at == 0 || GROUPS[at - 1].category != item.category {
                rows.push(div().flex().items_center().gap(u(12.)).mx(u(12.)).mt(u(if at == 0 { 9. } else { 20. })).mb(u(8.)).text_size(u(12.5)).text_color(look.dim).child(item.category).child(div().flex_1().h(px(1.)).bg(look.edge)).into_any_element());
            }
            rows.push(self.section(item, item.label == group.label, look, cx).into_any_element());
        }
        let about = group.label == ABOUT.label;
        div().flex_none().w(px((f32::from(window.viewport_size().width) * 0.197).clamp(232., 276.))).h_full().flex().flex_col().gap(u(14.)).pt(u(26.)).px(u(14.)).pb(u(10.)).bg(look.sidebar).border_r_1().border_color(look.edge)
            .child(div().flex().items_center().gap(u(10.)).min_h(u(36.)).px(u(10.)).pb(u(8.)).child(icon("settings", 21.)).child(div().text_size(u(16.)).font_weight(FontWeight::SEMIBOLD).child("Ajustes")))
            .child(self.searcher(look, window, cx))
            .child(div().id("secciones-ajustes").role(Role::TabList).aria_label("Secciones de ajustes").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().on_key_down(cx.listener(|settings, event: &KeyDownEvent, window, cx| {
                let at = GROUPS.iter().position(|group| group.label == settings.page.group().label).unwrap_or(0);
                let to = match event.keystroke.key.as_str() { "down" | "right" => (at + 1) % GROUPS.len(), "up" | "left" => (at + GROUPS.len() - 1) % GROUPS.len(), "home" => 0, "end" => GROUPS.len() - 1, _ => return };
                settings.show(GROUPS[to].pages[0], cx);
                if to > at { window.focus_next(cx); } else { window.focus_prev(cx); }
                cx.stop_propagation();
            })).children(rows))
            .child(press("acerca-de", ABOUT.label, look).role(Role::Tab).aria_selected(about).gap(u(10.)).px(u(10.)).py(u(14.)).border_0().border_t_1().border_color(look.edge).rounded_none().text_size(u(13.)).text_color(if about { look.text } else { look.muted }).when(about, |row| row.bg(look.hover)).hover(move |row| row.bg(look.hover).text_color(look.text))
                .child(icon("info", 16.)).child(div().flex_1().child(ABOUT.label)).child(div().font_family(MONO).text_size(u(12.)).child(env!("CARGO_PKG_VERSION"))).on_click(cx.listener(|settings, _, _, cx| settings.show(Page::About, cx))))
    }

    fn section(&self, item: &'static Group, current: bool, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        press(SharedString::from(format!("seccion-{}", item.label)), item.label, look).role(Role::Tab).aria_selected(current).w_full().my(px(1.)).min_h(u(38.)).px(u(12.)).gap(u(10.)).rounded(u(12.)).text_size(u(14.)).text_color(if current { look.text } else { look.muted })
            .when(current, |row| row.bg(look.chosen).font_weight(FontWeight::MEDIUM)).when(!current, |row| row.hover(move |row| row.bg(look.hover).text_color(look.text)))
            .child(icon(item.mark, 16.).text_color(if current { look.accent_strong } else { look.dim })).child(item.label).on_click(cx.listener(move |settings, _, _, cx| if settings.page.group().label != item.label { settings.show(item.pages[0], cx); }))
    }

    /// En una ventana pequeña, la navegación pasa arriba.
    fn top(&self, look: Look, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        let sections = GROUPS.iter().chain([&ABOUT]).map(|group| { let choice = Choice::new(group.label, group.label).mark(group.mark); if group.category.is_empty() { choice } else { choice.group(group.category) } }).collect();
        div().flex_none().flex().items_center().gap(u(12.)).pl(u(16.)).pr(u(62.)).py(u(12.)).bg(look.sidebar).border_b_1().border_color(look.edge).child(div().flex_1().child(self.searcher(look, window, cx)))
            .child(parts::select("seccion-ajustes", "Sección de ajustes", sections, self.page.group().label, 240., look, move |label, _, cx| {
                let Some(group) = GROUPS.iter().chain([&ABOUT]).find(|group| group.label == label.as_ref()) else { return };
                let _ = me.update(cx, |settings, cx| settings.show(group.pages[0], cx));
            }))
    }

    fn heading(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let group = self.page.group();
        div().flex().flex_col().gap(u(10.)).mb(u(4.))
            .when(group.category == "Conexiones", |head| head.child(div().flex().items_center().gap(u(7.)).text_size(u(13.5)).text_color(look.dim).child(icon("globe", 15.)).child("Conexiones")))
            .child(div().text_size(u(27.)).line_height(relative(1.2)).font_weight(FontWeight::SEMIBOLD).child(group.label))
            .when(group.pages.len() > 1, |head| head.child(div().id("paginas-ajustes").role(Role::TabList).aria_label(format!("Páginas de {}", group.label)).flex().flex_wrap().gap_x(u(22.)).gap_y(u(4.)).mt(u(13.)).border_b_1().border_color(look.edge)
                .children(group.pages.iter().map(|page| {
                    let (page, current) = (*page, *page == self.page);
                    press(SharedString::from(format!("pagina-{}", page.name())), page.name(), look).role(Role::Tab).aria_selected(current).min_h(u(38.)).pb(u(11.)).text_size(u(14.)).text_color(if current { look.text } else { look.muted }).hover(move |tab| tab.text_color(look.text)).relative()
                        .when(current, |tab| tab.font_weight(FontWeight::MEDIUM).child(div().absolute().left_0().right_0().bottom(px(-1.)).h(px(2.)).bg(look.accent_strong))).child(page.name()).on_click(cx.listener(move |settings, _, _, cx| settings.show(page, cx)))
                }))))
    }

    fn saver(&self, look: Look, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let draft = self.draft.read(cx);
        let (dirty, trouble, busy) = (draft.dirty(), draft.trouble().cloned(), draft.working().cloned());
        if !dirty && trouble.is_none() && busy.is_none() { return None; }
        let (blocked, waiting) = (trouble.is_some() || busy.is_some() || !dirty, busy.is_some());
        let state = match (busy, trouble) {
            (Some(what), _) => div().child(what).into_any_element(),
            (None, Some((page, why))) => press("ver-fallo", why.clone(), look).text_color(look.danger).hover(|link| link.underline()).child(why).on_click(cx.listener(move |settings, _, _, cx| settings.show(page, cx))).into_any_element(),
            (None, None) => div().flex().items_center().gap(u(6.)).child(div().size(u(5.)).rounded_full().bg(look.accent_strong)).child("Cambios sin guardar").into_any_element(),
        };
        let big = |button: crate::ui::Pressable| button.min_h(u(38.)).px(u(14.)).text_size(u(13.));
        Some(div().flex_none().w_full().max_w(u(1080.)).mx_auto().flex().justify_end().pt(u(6.)).px(u(24.)).pb(u(18.))
            .child(div().id("cambios-pendientes").role(Role::Group).aria_label("Cambios pendientes").flex().items_center().gap(u(14.)).py(u(6.)).pr(u(6.)).pl(u(16.)).rounded(u(18.)).border_1().border_color(look.edge).bg(look.surface).shadow(shadow(look))
                .child(div().min_w_0().max_w(u(320.)).text_size(u(12.)).text_color(look.muted).child(state))
                .child(off(big(button("descartar", "Descartar", Kind::Plain, look)), waiting).when(!waiting, |button| button.on_click(cx.listener(|settings, _, _, cx| settings.draft.update(cx, |draft, cx| draft.discard(cx))))))
                .child(off(big(press("guardar", "Guardar cambios", look)).gap(u(6.)).rounded(u(12.)).font_weight(FontWeight::MEDIUM).bg(look.accent_strong).text_color(look.app).child(icon("check", 15.)).child("Guardar cambios"), blocked)
                    .when(!blocked, |button| button.hover(move |button| button.bg(look.accent)).on_click(cx.listener(|settings, _, _, cx| settings.draft.update(cx, |draft, cx| draft.save(cx))))))))
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let page = self.page;
        if !self.views.contains_key(&page) { let opened = view(page, &self.draft.clone(), window, cx); self.views.insert(page, opened); }
        let place = window.viewport_size();
        let small = place.width < px(760.) || place.height < px(520.);
        let wide = if page == Page::Integrations { 952. } else { 840. };
        let scroll = self.draft.read(cx).scroll.clone();
        let content = div().id("pagina-de-ajustes").size_full().overflow_y_scroll().track_scroll(&scroll)
            .child(div().mx_auto().w_full().max_w(u(wide + 128.)).map(|page| if small { page.px(u(20.)).pt(u(24.)).pb(u(36.)) } else { page.px(u(64.)).pt(px((f32::from(place.height) * 0.051).clamp(36., 74.))).pb(u(44.)) }).flex().flex_col().gap(u(24.))
                .child(self.heading(look, cx)).child(self.views[&page].clone()));
        div().id("ajustes-trex").role(Role::Dialog).aria_label("Ajustes").absolute().inset_0().occlude().flex().when(small, |all| all.flex_col()).bg(look.app).text_color(look.text)
            .on_key_down(cx.listener(|settings, event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                "escape" => { settings.leave(None, cx); cx.stop_propagation(); }
                "k" if event.keystroke.modifiers.secondary(cx) && !event.keystroke.modifiers.shift => { let search = settings.search.focus_handle(cx); window.focus(&search, cx); cx.stop_propagation(); }
                _ => {}
            }))
            .map(|all| if small { all.child(self.top(look, window, cx)) } else { all.child(self.side(look, window, cx)) })
            .child(div().flex_1().min_w_0().min_h_0().flex().flex_col().child(div().relative().flex_1().min_h_0().child(content).child(Scrollbar::vertical(&scroll))).children(self.saver(look, cx)))
            .child(div().absolute().top_0().left_0().right_0().h(px(20.)).window_control_area(WindowControlArea::Drag))
            .child(icon_button("cerrar-ajustes", "close", "Cerrar ajustes", 36., look).track_focus(&self.close).absolute().top(u(22.)).right(u(22.)).rounded(u(16.)).bg(look.surface).border_color(look.edge).on_click(cx.listener(|settings, event: &ClickEvent, _, cx| settings.leave(Some(event.position()), cx))))
    }
}
