//! La barra derecha de un chat. Contraída son unos iconos en la cabecera de la ventana; abierta, un panel junto al hilo con
//! esos mismos iconos por pestañas. Cada pestaña es una vista propia que se crea al abrirla por primera vez.
//!
//! Para añadir una: su caso en [`Tab`] (con su nombre, su icono y cuándo se ofrece) y su vista en [`Side::page`].
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::plan_usage::{usage_window_state, UsageSeverity};
use trex_engine::chat::tasks::{ChatTask, TaskState};

use super::lab::{Lab, Widened};
use super::memory::Memory;
use super::peers::{Helped, Peers};
use super::tasks::{Reveal, Tasks};
use super::team::Panel;
use super::thread::Thread;
use crate::accounts::{self, Ledger, Peak, Wanted};
use crate::chat::Chat;
use crate::clock::now;
use crate::git::{GitPanel, Repo};
use crate::home::Home;
use crate::look::{icon, Look, MONO};
use crate::memo::{note, noted, Memo};
use crate::over;
use crate::ui::{low_shadow, press, scratch, tip, u};

/// A partir de este ancho del chat el panel va junto al hilo; con menos, flota encima.
pub const BESIDE: f32 = 760.;
const WIDTH: f32 = 304.;
/// Qué panel tenía abierto cada chat, y de cuántos se recuerda.
const STORE: (&str, usize) = ("paneles", 100);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab { Team, Usage, Tasks, Peers, Git, Memory, Lab }

impl Tab {
    /// En el orden en que se ven.
    const ALL: [Tab; 7] = [Tab::Team, Tab::Usage, Tab::Tasks, Tab::Peers, Tab::Git, Tab::Memory, Tab::Lab];

    /// Con el que se guarda.
    fn key(self) -> &'static str { match self { Tab::Team => "team", Tab::Usage => "usage", Tab::Tasks => "tasks", Tab::Peers => "peers", Tab::Git => "git", Tab::Memory => "memory", Tab::Lab => "lab" } }
    fn label(self) -> &'static str { match self { Tab::Team => "Equipo", Tab::Usage => "Uso", Tab::Tasks => "Tareas", Tab::Peers => "Sesiones", Tab::Git => "Git", Tab::Memory => "Memoria", Tab::Lab => "Navegador" } }
    fn mark(self) -> &'static str { match self { Tab::Team => "profiles", Tab::Usage => "gauge", Tab::Tasks => "list", Tab::Peers => "sessions", Tab::Git => "branch", Tab::Memory => "memory", Tab::Lab => "globe" } }
}

/// Algo trabaja: el arañazo de una pestaña cerrada.
#[derive(IntoElement)]
struct Working(Hsla);

impl RenderOnce for Working {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement { div().absolute().top_0().right_0().child(scratch("sesiones-trabajando", 11., self.0, window, cx)) }
}

pub struct Side {
    chat: Entity<Chat>,
    thread: Entity<Thread>,
    pub open: Option<Tab>,
    /// El chat es estrecho: el panel tapa parte del hilo.
    pub narrow: bool,
    /// El ancho del chat, del que sale el del navegador.
    pub room: f32,
    lab: Option<Entity<Lab>>,
    home: Entity<Home>,
    ledger: Entity<Ledger>,
    pages: HashMap<Tab, AnyView>,
    /// El mismo foco para el icono de la cabecera y el de la pestaña: al abrir y cerrar no se pierde.
    focus: HashMap<Tab, FocusHandle>,
    fold: FocusHandle,
    tasks: Rc<Vec<ChatTask>>,
    offered: Vec<Tab>,
    repo: Entity<Repo>,
    peers: Entity<Peers>,
    helper: FocusHandle,
    /// Nadie ha elegido panel en este chat: al saberse que es un grupo, sale el suyo.
    fresh: bool,
}

impl Side {
    pub fn new(chat: Entity<Chat>, thread: Entity<Thread>, repo: Entity<Repo>, home: Entity<Home>, cx: &mut Context<Self>) -> Self {
        let kept = noted(Memo::get(STORE.0, cx), &chat.read(cx).id);
        cx.observe(&thread, |side, thread, cx| {
            let tasks = thread.read(cx).tasks.clone();
            if !Rc::ptr_eq(&side.tasks, &tasks) { side.tasks = tasks; cx.notify(); }
        }).detach();
        let tasks = thread.read(cx).tasks.clone();
        let peers = cx.new(|cx| Peers::new(chat.clone(), repo.clone(), cx));
        cx.observe(&repo, |side, _, cx| side.offer(cx)).detach();
        cx.observe(&chat, |side, chat, cx| if chat.read(cx).group.is_some() != side.offered.contains(&Tab::Team) { side.offer(cx) }).detach();
        cx.observe(&peers, |side, _, cx| side.offer(cx)).detach();
        let ledger = accounts::ledger(&home, cx);
        cx.observe(&ledger, |_, _, cx| cx.notify()).detach();
        let mut side = Self { ledger, offered: Vec::new(), fresh: kept.is_none(), repo, peers, helper: cx.focus_handle().tab_stop(true), chat, thread, open: Tab::ALL.into_iter().find(|tab| Some(tab.key()) == kept.as_deref()), narrow: false, room: 1000., lab: None, home, pages: HashMap::new(),
            focus: Tab::ALL.into_iter().map(|tab| (tab, cx.focus_handle().tab_stop(true))).collect(), fold: cx.focus_handle().tab_stop(true), tasks };
        // El menú de uso de este chat pide ver las cuentas.
        cx.observe_global::<Wanted>(|side, cx| if cx.global::<Wanted>().0 == side.chat.read(cx).id { side.keep(Some(Tab::Usage), cx); }).detach();
        side.offer(cx);
        side
    }

    /// Las que tienen algo que enseñar en este chat.
    fn tabs(&self) -> &[Tab] { &self.offered }

    fn offer(&mut self, cx: &mut Context<Self>) {
        self.offered = Tab::ALL.into_iter().filter(|tab| match tab { Tab::Usage | Tab::Tasks | Tab::Memory | Tab::Lab => true, Tab::Team => self.chat.read(cx).group.is_some(), Tab::Peers => !self.peers.read(cx).others(cx).is_empty(), Tab::Git => self.repo.read(cx).available(cx) }).collect();
        if self.fresh && self.offered.contains(&Tab::Team) { (self.fresh, self.open) = (false, Some(Tab::Team)); }
        cx.notify();
    }

    /// La que se ve: una que ya no se ofrece no se queda abierta.
    pub fn shown(&self) -> Option<Tab> { self.open.filter(|tab| self.offered.contains(tab)) }

    /// El navegador necesita mucho más sitio que las otras: cuánto ocupa, y si es todo el chat.
    pub fn stage(&self, cx: &App) -> Option<(f32, bool)> {
        (self.shown() == Some(Tab::Lab)).then(|| ((self.room - 310.).max(435.).min(self.room * 0.65), self.narrow || self.lab.as_ref().is_some_and(|lab| lab.read(cx).wide)))
    }

    fn page(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> AnyView {
        if let Some(page) = self.pages.get(&tab) { return page.clone(); }
        let page: AnyView = match tab {
            Tab::Team => cx.new(|cx| Panel::new(self.chat.clone(), self.thread.clone(), cx)).into(),
            Tab::Usage => cx.new(|cx| accounts::Summary::new(&self.chat, self.home.clone(), cx)).into(),
            Tab::Tasks => {
                let tasks = cx.new(|cx| Tasks::new(self.thread.clone(), cx));
                cx.subscribe_in(&tasks, window, |side, _, Reveal(source): &Reveal, window, cx| {
                    let found = source.as_ref().is_some_and(|source| side.thread.update(cx, |thread, cx| thread.reveal(source, cx)));
                    if !found { side.chat.update(cx, |chat, cx| chat.fail("La actividad aparecerá cuando se inicie esta tarea.", cx)); }
                    else if side.narrow { side.set(None, window, cx); }
                }).detach();
                tasks.into()
            }
            Tab::Peers => {
                // El aspa de la ayuda desaparece al pulsarla: el foco vuelve a su botón.
                cx.subscribe_in(&self.peers, window, |side, _, _: &Helped, window, cx| window.focus(&side.helper, cx)).detach();
                self.peers.clone().into()
            }
            Tab::Git => { let seen = self.seen(tab, cx); cx.new(|cx| GitPanel::new(self.repo.clone(), seen, window, cx)).into() }
            Tab::Memory => { let seen = self.seen(tab, cx); cx.new(|cx| Memory::new(&self.chat, self.repo.clone(), seen, window, cx)).into() }
            Tab::Lab => {
                let seen = self.seen(tab, cx);
                let lab = cx.new(|cx| Lab::new(self.chat.clone(), self.home.clone(), seen, window, cx));
                cx.subscribe(&lab, |_, _, _: &Widened, cx| cx.notify()).detach();
                self.lab = Some(lab.clone());
                lab.into()
            }
        };
        self.pages.insert(tab, page.clone());
        page
    }

    /// Si una pestaña está a la vista: las que se ponen al día solas no trabajan sin nadie delante.
    fn seen(&self, tab: Tab, cx: &mut Context<Self>) -> Rc<dyn Fn(&App) -> bool> {
        let side = cx.weak_entity();
        Rc::new(move |cx| side.upgrade().is_some_and(|side| { let side = side.read(cx); side.shown() == Some(tab) && side.chat.read(cx).followed() }))
    }

    /// Enseña, o quita, cómo se coordinan las sesiones.
    fn explain(&self, help: bool, cx: &mut Context<Self>) { self.peers.update(cx, |peers, cx| { peers.help = help; cx.notify(); }); }

    /// Abre una pestaña, o contrae el panel, y lo recuerda para este chat.
    fn set(&mut self, open: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = open.or(self.open).and_then(|tab| self.focus.get(&tab)) { window.focus(focus, cx); }
        self.keep(open, cx);
    }

    fn keep(&mut self, open: Option<Tab>, cx: &mut Context<Self>) {
        (self.open, self.fresh) = (open, false);
        let list = note(Memo::get(STORE.0, cx), &self.chat.read(cx).id, open.map_or("closed", Tab::key), STORE.1);
        Memo::set(STORE.0, list, cx);
        cx.notify();
    }

    /// Lo que se oye y lo que se lee al pasar por una pestaña.
    fn name(&self, tab: Tab, cx: &App) -> (String, String) {
        match tab {
            Tab::Team => ("Equipo".into(), "Equipo".into()),
            Tab::Usage => { let name = self.peak(cx).map_or("Uso de cuentas".to_string(), |peak| format!("Uso de cuentas · {} · {} al {} %", peak.name, peak.window.label, peak.percent)); (name.clone(), name) }
            Tab::Tasks if self.tasks.is_empty() => ("Tareas".into(), "Tareas".into()),
            Tab::Tasks => {
                let (done, all) = (self.tasks.iter().filter(|task| task.status == TaskState::Completed).count(), self.tasks.len());
                (format!("Tareas: {done} de {all} completadas"), format!("Tareas · {done} de {all}"))
            }
            Tab::Peers => match self.peers.read(cx).others(cx).len() {
                1 => ("Sesiones: otra sesión trabaja en este proyecto".into(), "Sesiones · otra sesión en este proyecto".into()),
                more => (format!("Sesiones: {more} sesiones más trabajan en este proyecto"), format!("Sesiones · {more} más en este proyecto")),
            },
            Tab::Git => { let name = self.repo.read(cx).branch.as_ref().map_or("Git".to_string(), |branch| format!("Git · {branch}")); (name.clone(), name) }
            Tab::Memory => ("Memoria compartida de los agentes".into(), "Memoria · lo que recuerdan todos los agentes".into()),
            Tab::Lab => ("Navegador de pruebas".into(), "Navegador de pruebas · Chromium aislado".into()),
        }
    }

    fn peak(&self, cx: &App) -> Option<Peak> { accounts::peak(self.home.read(cx), self.ledger.read(cx), now()) }

    /// Las pestañas en un menú, para cuando los iconos no caben en la cabecera.
    pub fn lines(side: &Entity<Self>, cx: &App) -> Vec<over::Line> {
        side.read(cx).tabs().iter().map(|tab| { let (side, tab) = (side.clone(), *tab); over::Item::new(tab.mark(), tab.label(), move |window, cx| side.update(cx, |side, cx| side.set(Some(tab), window, cx))).into() }).collect()
    }

    /// La fila de iconos: suelta en la cabecera, o encabezando el panel abierto.
    pub fn bar(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let (tabs, shown) = (self.tabs().to_vec(), self.shown());
        // Con todas las pestañas a la vez se aprietan para caber en el panel.
        let (others, working) = { let others = self.peers.read(cx).others(cx); (others.len(), others.iter().any(|peer| peer.working)) };
        let (told, helps) = (self.peers.read(cx).help, shown == Some(Tab::Peers));
        let crowd = if shown.is_some() && shown != Some(Tab::Lab) { tabs.len() + usize::from(helps) + 1 } else { 0 };
        // El límite más usado se ve sin abrir nada.
        let peak = self.peak(cx).map(|peak| (peak.percent, match usage_window_state(&peak.window, now()).severity { UsageSeverity::Normal => None, UsageSeverity::Warning => Some(look.warn), UsageSeverity::Critical => Some(look.danger) }));
        let order: Vec<FocusHandle> = tabs.iter().filter_map(|tab| self.focus.get(tab).cloned()).collect();
        div().flex().flex_none().items_center().min_w_0().gap(u(if shown.is_some() && crowd < 7 { 2. } else { 1. }))
            .on_key_down(move |event, window, cx| {
                let Some(at) = order.iter().position(|focus| focus.is_focused(window)) else { return };
                let next = match event.keystroke.key.as_str() { "left" => (at + order.len() - 1) % order.len(), "right" => (at + 1) % order.len(), "home" => 0, "end" => order.len() - 1, _ => return };
                window.focus(&order[next], cx);
                cx.stop_propagation();
            })
            .children(tabs.into_iter().flat_map(|tab| {
                let (on, (name, help)) = (shown == Some(tab), self.name(tab, cx));
                let button = tip(press(tab.key(), name, look), if on { "Contraer panel · Esc".into() } else { help }).when_some(self.focus.get(&tab), |button, focus| button.track_focus(focus)).aria_expanded(on)
                    .relative().justify_center().gap(u(if crowd < 7 { 7. } else { 5. })).h(u(if shown.is_some() { 34. } else { 32. })).rounded(u(12.)).text_size(u(14.)).font_weight(FontWeight(560.))
                    .map(|button| if on { button.map(|button| if crowd < 7 && tab != Tab::Peers { button.pl(u(11.)).pr(u(13.)) } else { button.px(u(7.)) }).when(tab != Tab::Peers, |button| button.mr_auto()).bg(look.accent.opacity(0.12)).text_color(look.accent_strong) } else { button.w(u(match crowd { 0..7 => 34., 7 => 28., _ => 25. })).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text)) })
                    .when_some(peak.filter(|_| tab == Tab::Usage && !on), |button, (percent, tone)| if shown.is_some() { button.children(tone.map(|tone| div().absolute().top(u(5.)).right(u(4.)).size(u(5.)).rounded_full().bg(tone))) }
                        else { button.w_auto().flex_none().flex_row_reverse().pl(u(9.)).pr(u(12.)).mr(u(4.)).text_color(tone.unwrap_or(look.accent_strong)).child(div().text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(tone.unwrap_or(look.text)).child(format!("{percent} %"))) })
                    .child(div().relative().when(!on && tab == Tab::Peers && working, |mark| mark.right(u(2.)).top(u(2.))).child(icon(tab.mark(), 18.))).when(on, |button| button.child(div().min_w_0().truncate().child(tab.label())))
                    .when(on && tab == Tab::Peers, |button| button.child(div().font_family(MONO).text_size(u(11.)).font_weight(FontWeight::NORMAL).child(others.to_string()))).when(!on && tab == Tab::Peers && working, |button| button.child(Working(look.accent_strong)))
                    .on_click(cx.listener(move |side, _, window, cx| { if tab == Tab::Peers { side.explain(false, cx); } side.set((side.shown() != Some(tab)).then_some(tab), window, cx) }));
                let about = (tab == Tab::Peers && helps).then(|| tip(press("como-se-coordinan", "Cómo se coordinan", look), "Cómo se coordinan").track_focus(&self.helper).aria_toggled(if told { accesskit::Toggled::True } else { accesskit::Toggled::False })
                    .justify_center().flex_none().w(u(24.)).h(u(34.)).mr_auto().rounded(u(12.)).text_color(if told { look.accent_strong } else { look.muted }).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("info", 15.)).on_click(cx.listener(move |side, _, _, cx| side.explain(!told, cx))));
                [Some(button), about].into_iter().flatten()
            }))
            .when(shown.is_some(), |bar| bar.child(div().w(px(1.)).h(u(15.)).mx(u(2.)).bg(look.subtle)).child(tip(press("contraer-barra", "Contraer barra", look), "Contraer barra · Esc").track_focus(&self.fold)
                .justify_center().w(u(if crowd < 8 { 34. } else { 25. })).h(u(34.)).rounded(u(12.)).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("collapse-right", 17.))
                .on_click(cx.listener(|side, _, window, cx| side.set(None, window, cx)))))
    }
}

impl Render for Side {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let Some(tab) = self.shown() else { return div().into_any_element() };
        let page = self.page(tab, window, cx);
        div().id("barra-derecha").role(Role::Complementary).aria_label(tab.label()).occlude().flex().flex_col().min_h_0().map(|side| if tab == Tab::Lab { side.size_full() } else if self.narrow { side.w_full() } else { side.w(u(WIDTH)) }).max_h_full()
            .rounded(u(22.)).border_1().border_color(look.edge).bg(look.elevated).shadow(low_shadow(look))
            .on_key_down(cx.listener(|side, event: &KeyDownEvent, window, cx| if event.keystroke.key == "escape" {
                cx.stop_propagation();
                if side.shown() == Some(Tab::Peers) && side.peers.read(cx).help { side.explain(false, cx); window.focus(&side.helper, cx); } else { side.set(None, window, cx); }
            }))
            .child(self.bar(look, cx).px(u(if self.tabs().len() < 6 { 9. } else { 8. })).py(u(7.)).when(tab != Tab::Lab, |bar| bar.mb(u(6.))).border_b_1().border_color(look.subtle))
            .child(page).into_any_element()
    }
}
