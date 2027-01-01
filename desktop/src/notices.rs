//! Los avisos: qué chats terminaron, preguntan algo o se pararon mientras no se miraban. De
//! `src/components/NotificationCenter.tsx` y `src/agentNotices.ts`. Quien sabe cómo acabó cada respuesta es el servidor, que lo
//! cuenta; aquí se guardan los últimos, se dice cuáles faltan por leer y se enseñan.
use std::collections::HashSet;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::format::{format_clock, format_date_time, format_day_month, get_time_format};
use serde_json::{json, Value};
use trex_protocol::{Alert, AlertKind};

use crate::chime;
use crate::clock::now;
use crate::home::Home;
use crate::host;
use crate::look::{icon, Look, MONO};
use crate::memo::Memo;
use crate::nav;
use crate::over::{self, Sheet};
use crate::ui::{arrows, chevron, press, tip, u, Pressable};

const MOST: usize = 50;
/// Si suenan, en lo que recuerda la ventana.
const SOUND: &str = "sonido";
/// Delante del chat, en la etiqueta de un aviso del sistema.
const OF_CHAT: &str = "chat:";

#[derive(Debug, Clone, PartialEq)]
pub struct Notice { pub id: u64, pub kind: AlertKind, pub chat: String, pub title: String, pub project: String, pub mark: &'static str, pub at: u64, pub read: bool }

impl Notice {
    fn label(&self) -> &'static str {
        match self.kind { AlertKind::Ready => "Tarea terminada", AlertKind::Attention => "Necesita tu respuesta", AlertKind::Answer => "Otro proyecto espera a este chat", AlertKind::Error => "El proceso se interrumpió" }
    }
    fn source(&self) -> String { format!("{} · {}", self.title, self.project) }
}

#[derive(Default)]
pub struct Notices { list: Vec<Notice>, last: u64 }

struct Told(Entity<Notices>);
impl Global for Told {}

pub fn install(cx: &mut App) -> Entity<Notices> {
    let notices = cx.new(|_| Notices::default());
    cx.set_global(Told(notices.clone()));
    notices
}

impl Notices {
    /// Anota un aviso. `seen` es que se está mirando ese chat ahora mismo: entonces nace leído.
    pub fn hear(&mut self, alert: &Alert, home: &Home, seen: bool) -> Option<&Notice> {
        let chat = home.chat(&alert.chat)?;
        self.last += 1;
        let project = home.project_of(chat).map(|project| project.name.clone()).unwrap_or_default();
        self.list.insert(0, Notice { id: self.last, kind: alert.kind, chat: alert.chat.clone(), title: chat.title.clone(), project, mark: chat.mark(), at: now(), read: seen });
        self.list.truncate(MOST);
        self.list.first()
    }

    pub fn unread(&self) -> usize { self.list.iter().filter(|notice| !notice.read).count() }

    /// Los chats con un aviso de ese tipo sin leer.
    pub fn unseen(&self, kind: AlertKind) -> impl Iterator<Item = &str> { self.list.iter().filter(move |notice| notice.kind == kind && !notice.read).map(|notice| notice.chat.as_str()) }

    /// Se abrió un chat: lo que había que decir de él ya se ha visto. Contesta si cambió algo.
    pub fn seen(&mut self, chat: &str) -> bool {
        let mut some = false;
        for notice in self.list.iter_mut().filter(|notice| notice.chat == chat && !notice.read) { notice.read = true; some = true; }
        some
    }

    fn read_all(&mut self) { for notice in &mut self.list { notice.read = true; } }
}

/// Lo que hay que revisar, uno a uno, y lo que terminó, junto por chat y día. Lo más reciente, primero.
fn sorted(list: &[Notice], unread_only: bool) -> (Vec<&Notice>, Vec<Vec<&Notice>>) {
    let (mut review, mut activity) = (Vec::new(), Vec::<Vec<&Notice>>::new());
    for notice in list.iter().filter(|notice| !unread_only || !notice.read) {
        if notice.kind != AlertKind::Ready { review.push(notice); continue; }
        match activity.iter_mut().find(|group| group[0].chat == notice.chat && format_day_month(group[0].at) == format_day_month(notice.at)) { Some(group) => group.push(notice), None => activity.push(vec![notice]) }
    }
    (review, activity)
}

// --- Fuera de la ventana -----------------------------------------------------------------------

/// Suenan. Mientras no se toque en esta ventana, lo que se eligió en la anterior.
fn sounds(cx: &App) -> bool {
    let before = || nav::home(cx).and_then(|home| home.ui.rest.get("notificationSound").and_then(Value::as_bool));
    Memo::get(SOUND, cx).and_then(|on| on.as_bool()).or_else(before).unwrap_or(true)
}

/// Suena y, si no se está mirando trex, sale en el sistema.
pub fn tell(notice: &Notice, active: bool, cx: &mut App) {
    if sounds(cx) { chime::ring(); }
    let Some(home) = nav::home(cx) else { return };
    if !home.on("desktopNotifications", true) || (active && !home.on("notifyWhenFocused", false)) { return; }
    cx.show_system_notification(SystemNotification { tag: format!("{OF_CHAT}{}", notice.chat).into(), title: format!("TREX · {}", notice.label()).into(), body: notice.source().into(), actions: Vec::new() });
}

/// Se pulsó un aviso del sistema: trex se pone delante, en el chat del que hablaba.
pub fn answer(said: SystemNotificationResponse, cx: &mut App) {
    host::show(cx);
    let Some(chat) = said.tag.strip_prefix(OF_CHAT) else { return };
    if nav::home(cx).is_some_and(|home| home.chat(chat).is_some()) { nav::go(chat, cx); } else { over::say("Ese chat ya no está abierto.", cx); }
}

// --- El panel ----------------------------------------------------------------------------------

struct Panel { notices: Entity<Notices>, unread_only: bool, open: HashSet<u64> }

/// Abre el panel con su esquina superior derecha en `at`.
pub fn open(at: Point<Pixels>, cx: &mut App) {
    let Some(notices) = cx.try_global::<Told>().map(|told| told.0.clone()) else { return };
    let view = cx.new(|cx| { cx.observe(&notices, |_, _, cx| cx.notify()).detach(); Panel { notices, unread_only: false, open: HashSet::new() } });
    over::open(Sheet::bare("Notificaciones", 390., None).under(at), view, None, cx);
}

impl Panel {
    fn entry(&self, group: &[&Notice], live: bool, inside: bool, look: Look, cx: &mut Context<Self>) -> Div {
        let first = group[0];
        let (many, open, unread) = (group.len() > 1, self.open.contains(&first.id), group.iter().filter(|notice| !notice.read).count());
        let title = if many { format!("{} tareas terminadas", group.len()) } else { first.label().to_string() };
        let (mark, ink) = match first.kind { AlertKind::Ready => ("check", look.ok), AlertKind::Attention => ("alert", look.warn), AlertKind::Answer => ("folder", look.accent_strong), AlertKind::Error => ("error", look.danger) };
        let source = first.source();
        let said = format!("{title}, {source}{}{}", if live { "" } else { ", cerrada" }, match unread { 0 => String::new(), 1 if !many => ", sin leer".into(), some => format!(", {some} sin leer") });
        let (id, chat) = (first.id, first.chat.clone());
        let row = tip(press(("aviso", id as usize), said, look), format!("{source}\n{}", format_date_time(first.at, get_time_format()))).when(many, |row| row.aria_expanded(open)).w_full().items_start().gap(u(8.)).px(u(10.)).py(u(if inside { 6. } else { 8. })).rounded(u(12.))
            .hover(move |row| row.bg(look.hover))
            .child(div().flex_none().size(u(20.)).flex().items_center().justify_center().child(icon(mark, 16.).text_color(ink)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.))
                .child(div().flex().items_baseline().justify_between().gap(u(8.))
                    .child(div().min_w_0().flex().items_center().gap(u(4.)).text_size(u(if inside { 12. } else { 13. })).text_color(if inside { look.muted } else { look.text }).font_weight(if unread > 0 { FontWeight::SEMIBOLD } else if inside { FontWeight::NORMAL } else { FontWeight::MEDIUM })
                        .child(title).when(many, |title| title.child(chevron(open, 12., look.dim))))
                    .child(div().flex_none().flex().items_center().gap(u(6.)).text_size(u(11.)).text_color(look.dim).when(unread > 0, |time| time.child(div().size(u(6.)).rounded_full().bg(look.accent_strong))).child(format_clock(first.at))))
                .when(!inside, |copy| copy.child(div().flex().items_center().gap(u(6.)).text_size(u(11.)).text_color(look.dim).child(icon(first.mark, 12.)).child(div().min_w_0().truncate().child(source))
                    .when(!live, |line| line.child(div().flex_none().px(u(5.)).py(px(1.)).rounded(u(4.)).bg(look.hover).child("Cerrada"))))))
            .on_click(cx.listener(move |panel, _, window, cx| {
                if many { if !panel.open.remove(&id) { panel.open.insert(id); } cx.notify(); return; }
                panel.notices.update(cx, |notices, cx| { if let Some(notice) = notices.list.iter_mut().find(|notice| notice.id == id) { notice.read = true; } cx.notify(); });
                let chat = chat.clone();
                over::then(window, cx, move |_, cx| {
                    if nav::home(cx).is_some_and(|home| home.chat(&chat).is_some()) { nav::go(&chat, cx); } else { over::say("Ese chat ya no está abierto.", cx); }
                });
            }));
        let inner: Vec<_> = if many && open { group.iter().map(|notice| self.entry(&[notice], live, true, look, cx)).collect() } else { Vec::new() };
        div().flex_none().flex().flex_col().child(row).when(!inner.is_empty(), |entry| entry.child(div().ml(u(20.)).flex().flex_col().children(inner)))
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let notices = self.notices.clone();
        let (list, unread) = { let notices = notices.read(cx); (notices.list.clone(), notices.unread()) };
        let live: HashSet<String> = nav::home(cx).into_iter().flat_map(|home| home.chats.iter().map(|chat| chat.id().to_string())).collect();
        let (review, activity) = sorted(&list, self.unread_only);
        let (quiet, sound) = (review.is_empty() && activity.is_empty(), sounds(cx));
        let text = |button: Pressable| button.min_h(u(32.)).px(u(10.)).gap(u(6.)).rounded(u(10.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.muted);
        let pick = |only: bool, label: &'static str, cx: &mut Context<Self>| {
            let on = self.unread_only == only;
            press(label, label, look).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).h(u(32.)).px(u(10.)).gap(u(6.)).rounded(u(10.)).text_size(u(13.))
                .map(|tab| if on { tab.bg(look.selected).text_color(look.text) } else { tab.text_color(look.muted).hover(move |tab| tab.bg(look.selected).text_color(look.text)) }).child(label)
                .when(only, |tab| tab.child(div().font_family(MONO).text_size(u(11.)).text_color(look.muted).child(unread.to_string())))
                .on_click(cx.listener(move |panel, _, _, cx| { panel.unread_only = only; cx.notify(); }))
        };
        let section = |name: &'static str, apart: bool, entries: Vec<Div>| div().id(name).role(Role::Group).aria_label(name).flex_none().flex().flex_col().when(apart, |part| part.mt(u(4.)).border_t_1().border_color(look.subtle))
            .child(div().px(u(10.)).pt(u(8.)).pb(u(4.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).child(name)).children(entries);
        let apart = !review.is_empty() && !activity.is_empty();
        let review: Vec<_> = review.into_iter().map(|notice| self.entry(&[notice], live.contains(&notice.chat), false, look, cx)).collect();
        let activity: Vec<_> = activity.into_iter().map(|group| self.entry(&group, live.contains(&group[0].chat), false, look, cx)).collect();
        // Lo que mida la ventana, menos la cabecera, el pie y un respiro.
        let room = (window.viewport_size().height / window.rem_size() * crate::ui::BASE - 220.).clamp(120., 430.);
        div().w_full().flex().flex_col().on_key_down(arrows)
            .child(div().flex_none().flex().items_center().justify_between().gap(u(10.)).pl(u(16.)).pr(u(10.)).pt(u(12.)).pb(u(8.)).min_h(u(44.)).child(div().text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).child("Notificaciones"))
                .when(unread > 0, |head| head.child(text(press("leidas", "Marcar leídas", look)).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("check", 14.)).child("Marcar leídas")
                    .on_click(cx.listener(|panel, _, _, cx| panel.notices.update(cx, |notices, cx| { notices.read_all(); cx.notify(); }))))))
            .when(!list.is_empty(), |panel| panel.child(div().id("filtrar-avisos").role(Role::RadioGroup).aria_label("Filtrar avisos").flex_none().flex().gap(u(4.)).px(u(12.)).pb(u(6.)).child(pick(false, "Todas", cx)).child(pick(true, "Sin leer", cx))))
            .child(if quiet {
                div().id("todo-al-dia").role(Role::Status).flex().flex_col().items_center().gap(u(10.)).px(u(28.)).py(u(32.)).text_color(look.muted).text_size(u(13.)).child(div().p(u(12.)).rounded(u(16.)).bg(look.inset).child(icon("bell", 20.))).child("Todo al día")
            } else {
                div().id("avisos").flex().flex_col().gap(u(2.)).max_h(u(room)).overflow_y_scroll().px(u(8.)).pb(u(8.)).when(!review.is_empty(), |all| all.child(section("Por revisar", false, review))).when(!activity.is_empty(), |all| all.child(section("Actividad reciente", apart, activity)))
            })
            .child(div().flex_none().flex().flex_wrap().items_center().gap(u(4.)).px(u(12.)).py(u(8.)).border_t_1().border_color(look.border)
                .child(text(press("sonido", "Sonido", look)).role(Role::MenuItemCheckBox).aria_toggled(if sound { accesskit::Toggled::True } else { accesskit::Toggled::False }).mr_auto().hover(move |button| button.bg(look.hover).text_color(look.text))
                    .child(icon(if sound { "sound" } else { "muted" }, 16.)).child("Sonido")
                    .child(div().w(u(24.)).h(u(14.)).p(u(2.)).rounded_full().flex().bg(if sound { look.text } else { look.strong }).when(sound, |way| way.justify_end()).child(div().size(u(10.)).rounded_full().bg(if sound { look.app } else { look.surface })))
                    .on_click(cx.listener(move |_, _, _, cx| { Memo::set(SOUND, json!(!sound), cx); cx.notify(); })))
                .when(sound, |foot| foot.child(text(press("probar-sonido", "Probar", look)).hover(move |button| button.bg(look.hover).text_color(look.text)).child("Probar").on_click(|_, _, _| chime::ring())))
                .when(!list.is_empty(), |foot| foot.child(text(press("limpiar-avisos", "Limpiar", look)).hover(move |button| button.bg(look.danger_tint.back).text_color(look.danger)).child(icon("trash", 14.)).child("Limpiar")
                    .on_click(cx.listener(|panel, _, _, cx| panel.notices.update(cx, |notices, cx| { notices.list.clear(); cx.notify(); }))))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn notice(id: u64, chat: &str, kind: AlertKind, at: u64) -> Notice { Notice { id, kind, chat: chat.into(), title: chat.into(), project: "web".into(), mark: "asterisk", at, read: false } }

    #[test]
    fn what_finished_goes_together_and_what_waits_goes_first() {
        // Mediodía en cualquier sitio cercano: unos minutos más no cambian de día.
        const DAY: u64 = 86_400_000;
        const NOON: u64 = 1_700_000_000_000 - 1_700_000_000_000 % DAY + DAY / 2;
        let list = [notice(5, "a", AlertKind::Ready, NOON + DAY + 3), notice(4, "b", AlertKind::Error, NOON + DAY + 2), notice(3, "a", AlertKind::Ready, NOON + DAY + 1), notice(2, "a", AlertKind::Ready, NOON + 9), notice(1, "a", AlertKind::Attention, NOON)];
        let (review, activity) = sorted(&list, false);
        assert_eq!(review.iter().map(|notice| notice.id).collect::<Vec<_>>(), [4, 1]);
        assert_eq!(activity.iter().map(|group| group.iter().map(|notice| notice.id).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec![5, 3], vec![2]]);

        let mut notices = Notices { list: list.to_vec(), last: 5 };
        assert!(notices.seen("a") && !notices.seen("a"));
        assert_eq!((notices.unread(), sorted(&notices.list, true).0.len(), sorted(&notices.list, true).1.len()), (1, 1, 0));
    }
}
