//! Las fichas de la oficina: qué pasa en el sitio elegido y qué se puede hacer desde aquí. De `src/office/OfficeCard.tsx`.
use std::cmp::Reverse;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::building::{Chat, Mood, Project, Wants};
use super::campus::NARROW;
use super::data::provider_of;
use super::rooms::Agent;
use super::stage::View;
use super::{many, Choice, Office};
use crate::accounts::ago;
use crate::clock::now;
use crate::home::{emblem, product};
use crate::look::{icon, Icon, Look, MONO};
use crate::nav;
use crate::ui::{button, icon_button, press, scratch, shadow, u, Kind};

#[derive(Debug, Clone, PartialEq)]
pub enum Content { Chat(Box<Chat>), Free(Project), Floor(Project), Den(Agent), Canteen(Vec<Chat>), Servers, Lobby, Garage, Legend }

impl Content {
    /// Mientras sea la misma, la ficha no se vuelve a abrir.
    pub fn key(&self) -> String {
        match self {
            Self::Chat(chat) => chat.id.clone(), Self::Free(project) => format!("new-{}", project.id), Self::Floor(project) => format!("floor-{}", project.id), Self::Den(agent) => agent.id().into(),
            Self::Canteen(_) => "canteen".into(), Self::Servers => "servers".into(), Self::Lobby => "lobby".into(), Self::Garage => "garage".into(), Self::Legend => "legend".into(),
        }
    }

    fn title(&self) -> SharedString {
        match self {
            Self::Chat(chat) => chat.title.clone().into(), Self::Floor(project) => project.name.clone().into(), Self::Den(agent) => product(provider_of(*agent)).into(),
            Self::Free(_) => "Chat nuevo".into(), Self::Canteen(_) => "Comedor".into(), Self::Servers => "Servidores".into(), Self::Lobby => "Vestíbulo".into(), Self::Garage => "Garaje".into(), Self::Legend => "Qué significa".into(),
        }
    }
}

/// Una petición corta se puede leer y responder sin abrir nada.
pub fn is_brief(chat: &Chat) -> bool { chat.need.as_ref().is_some_and(|need| need.item.is_some() && need.command && need.full.as_ref().is_some_and(|full| full.encode_utf16().count() <= 90 && !full.contains('\n'))) }

pub fn state_text(chat: &Chat, now: u64) -> String {
    match chat.mood {
        Mood::Work => chat.activity.clone().unwrap_or_else(|| "Trabajando".into()),
        Mood::Ask => match chat.need.as_ref().map(|need| need.kind) { Some(Wants::Permission) => "Pide permiso", Some(Wants::Plan) => "Propone un plan y espera tu decisión", Some(Wants::Question) => "Te hace una pregunta", None => "Espera tu respuesta" }.into(),
        Mood::Done => "Ha terminado y aún no has visto el resultado".into(),
        Mood::Off => "Su proceso se cerró. Abre el chat para retomarlo".into(),
        // Uno que no se ha usado desde que arrancó el servidor no dice desde cuándo.
        Mood::Idle => if chat.updated_at == 0 || now.saturating_sub(chat.updated_at) < 60_000 { "En espera".into() } else { format!("En espera desde {}", ago(chat.updated_at, now)) },
    }
}

/// Despiertos primero y, dentro, los últimos que se movieron.
fn recent<'a>(chats: impl Iterator<Item = &'a Chat>) -> Vec<&'a Chat> { let mut all: Vec<&Chat> = chats.collect(); all.sort_by_key(|chat| (!chat.awake(), Reverse(chat.updated_at))); all }

fn face(agent: Agent, size: f32) -> Icon { icon(emblem(provider_of(agent)), size) }

fn says(text: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(13.)).line_height(relative(1.45)).text_color(look.muted).child(text.into()) }

fn row(id: impl Into<SharedString>, mark: Icon, title: impl Into<SharedString>, detail: impl Into<SharedString>, look: Look) -> crate::ui::Pressable {
    let (title, detail) = (title.into(), detail.into());
    press(id.into(), title.clone(), look).aria_description(detail.clone()).w_full().gap(u(10.)).py(u(5.)).px(u(7.)).rounded(u(10.)).text_color(look.text).hover(move |row| row.bg(look.hover)).child(mark)
        .child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().text_size(u(13.)).font_weight(FontWeight::MEDIUM).child(title)).child(div().text_size(u(12.)).text_color(look.muted).child(detail)))
}

fn rows(all: Vec<crate::ui::Pressable>) -> Option<Div> { (!all.is_empty()).then(|| div().mx(u(-8.)).flex().flex_col().gap(u(2.)).children(all)) }

fn actions() -> Div { div().flex().flex_wrap().justify_end().gap(u(8.)) }

/// Las tareas, como huesos por desenterrar.
fn bones(done: usize, total: usize, look: Look) -> Option<Div> {
    if total == 0 { return None; }
    let shown = total.min(10);
    let filled = if done == total { shown } else { (shown - 1).min(done * shown / total) };
    let knob = || div().w(u(4.)).h(u(6.)).bg(look.text);
    Some(div().flex().items_center().gap(u(3.)).children((0..shown).map(|at| div().flex().items_center().opacity(if at < filled { 0.9 } else { 0.2 }).child(knob()).child(div().w(u(6.)).h(u(2.)).bg(look.text)).child(knob())))
        .child(div().ml(u(4.)).text_size(u(12.)).text_color(look.muted).child(format!("{done} de {total} tareas"))))
}

/// Con las flechas se recorre lo que no cabe.
fn scrolls(to: &ScrollHandle, event: &KeyDownEvent, cx: &mut App) {
    let by = match event.keystroke.key.as_str() { "down" => 40., "up" => -40., "pagedown" => 200., "pageup" => -200., _ => return };
    let (at, most) = (to.offset(), to.max_offset().y);
    if most <= px(0.) { return; }
    to.set_offset(point(at.x, (at.y - px(by)).clamp(-most, px(0.))));
    cx.stop_propagation();
}

impl Office {
    pub(super) fn card(&self, content: &Content, view: View, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let narrow = view.w <= NARROW;
        let note: Option<String> = match content {
            Content::Chat(chat) => Some(format!("{} en {}", chat.profile, self.project(&chat.project, cx))),
            Content::Free(project) => Some(project.name.clone()),
            Content::Den(Agent::Trex) => Some("Su cueva, bajo la casa".into()),
            Content::Den(_) => Some("Su planta de la casa".into()),
            Content::Canteen(_) => Some("En la planta baja de la casa".into()),
            _ => None,
        };
        let agent = match content { Content::Chat(chat) => Some(chat.agent), Content::Den(agent) => Some(*agent), _ => None };
        let head = div().flex().items_start().gap(u(10.)).children(agent.map(|agent| face(agent, 18.).mt(px(1.))))
            .child(div().flex_1().min_w_0().child(div().text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.3)).child(content.title())).children(note.map(|note| says(note, look))))
            .child(icon_button("cerrar-ficha", "close", "Cerrar la ficha", 28., look).mt(u(-6.)).mr(u(-8.)).on_click(cx.listener(|office, _, window, cx| office.close(window, cx))));
        let scroll = self.card_scroll.clone();
        let card = div().id("ficha").role(Role::Complementary).aria_label(content.title()).track_focus(&self.card).occlude().absolute().flex().flex_col().gap(u(10.)).p(u(15.)).border_1().border_color(look.border).rounded(u(16.)).bg(look.elevated).text_color(look.text).shadow(shadow(look))
            .overflow_y_scroll().track_scroll(&self.card_scroll).on_key_down(move |event, _, cx| scrolls(&scroll, event, cx))
            .map(|card| if narrow { card.left(u(12.)).right(u(12.)).bottom(u(12.)).max_h(u(view.h * 0.46)) } else { card.top(u(60.)).right(u(12.)).w(u(320.)).max_h(u((view.h - 72.).max(120.))) })
            .child(head).children(self.body(content, look, window, cx));
        if cx.reduce_motion() { return card.into_any_element(); }
        card.with_animation(SharedString::from(format!("ficha-{}", content.key())), Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()), move |card, done| {
            let card = card.opacity(done);
            if narrow { card.bottom(u(12. * done)) } else { card.right(u(12. * done)) }
        }).into_any_element()
    }

    /// Una fila por chat, que lleva a su ficha.
    fn chats<'a>(&self, all: impl IntoIterator<Item = &'a Chat>, detail: impl Fn(&Chat) -> String, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        rows(all.into_iter().map(|chat| { let id = chat.id.clone(); row(format!("fila-{id}"), face(chat.agent, 16.), chat.title.clone(), detail(chat), look).on_click(cx.listener(move |office, _, window, cx| office.select(Choice::Chat { id: id.clone(), at: None }, Some(id.clone()), window, cx))) }).collect())
    }

    fn body(&self, content: &Content, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = now();
        let mut out: Vec<AnyElement> = Vec::new();
        let mut add = |one: Option<AnyElement>| out.extend(one);
        let some = |one: Option<Div>| one.map(IntoElement::into_any_element);
        let (all, names) = (&self.data.chats, |id: &str, cx: &App| self.project(id, cx));
        let rested = |chat: &Chat, cx: &App| if chat.updated_at == 0 { names(&chat.project, cx) } else { format!("{}, {}", names(&chat.project, cx), ago(chat.updated_at, now)) };
        match content {
            Content::Chat(chat) => return self.chat_body(chat, now, look, window, cx),
            Content::Free(project) => {
                add(some(Some(says("¿Quién se queda con el despacho?", look))));
                let profiles: Vec<_> = self.home.read(cx).agents_of(&project.id).map(|profile| (profile.id.clone(), profile.name.clone(), emblem(profile.provider))).collect();
                add(some(rows(profiles.into_iter().map(|(id, name, mark)| { let project = project.id.clone(); row(format!("fila-{id}"), icon(mark, 16.), name, "Abrir un chat", look).on_click(move |_, _, cx| nav::create(&project, Some(&id), cx)) }).collect())));
            }
            Content::Servers => {
                add(some(Some(says(if self.data.terminals.is_empty() { "No hay terminales abiertas. Cuando abras una, se encenderá un armario." } else { "Un armario encendido por cada terminal abierta." }, look))));
                add(some(rows(self.data.terminals.iter().map(|terminal| { let id = terminal.id.clone(); row(format!("fila-{id}"), icon("terminal", 16.), terminal.title.clone(), names(&terminal.project, cx), look).on_click(move |_, _, cx| nav::go(&id, cx)) }).collect())));
            }
            Content::Floor(project) => {
                let chats = recent(all.iter().filter(|chat| chat.project == project.id));
                if chats.is_empty() { add(some(Some(says("Todavía no hay chats abiertos en esta planta.", look)))); }
                add(some(self.chats(chats, |chat| state_text(chat, now), look, cx)));
                let (open, new) = (project.id.clone(), project.id.clone());
                add(some(Some(actions().child(button("abrir-proyecto", "Abrir proyecto", Kind::Ghost, look).mr_auto().ml(u(-10.)).on_click(move |_, _, cx| nav::pick(&open, cx)))
                    .child(press("chat-nuevo", "Chat nuevo", look).justify_center().gap(u(6.)).min_h(u(28.)).px(u(10.)).rounded(u(12.)).border_color(look.border).bg(look.surface).text_size(u(12.)).font_weight(FontWeight::MEDIUM).hover(move |button| button.bg(look.inset)).child(icon("plus", 14.)).child("Chat nuevo")
                        .on_click(cx.listener(move |office, _, window, cx| { let at = office.focus(); office.choose(Some(Choice::New { project: new.clone(), at }), window, cx); }))))));
            }
            Content::Den(agent) => {
                let home = recent(all.iter().filter(|chat| chat.agent == *agent && !chat.awake()));
                add(some(Some(says(if !home.is_empty() { "Sus chats descansan aquí. Escríbeles y cruzarán el puente hasta su oficina." } else if all.iter().any(|chat| chat.agent == *agent) { "No hay nadie en casa: todos sus chats están en la oficina." } else { "No tiene chats abiertos." }, look))));
                let details: Vec<String> = home.iter().map(|chat| rested(chat, cx)).collect();
                add(some(self.told(home, details, look, cx)));
            }
            Content::Canteen(chats) => {
                add(some(Some(says(if chats.is_empty() { "No hay nadie comiendo ahora mismo." } else { "Aquí para el último en responder, y quien ya no cabe en su planta." }, look))));
                let chats = recent(chats.iter());
                let details: Vec<String> = chats.iter().map(|chat| rested(chat, cx)).collect();
                add(some(self.told(chats, details, look, cx)));
            }
            Content::Lobby => {
                let (done, total, _) = super::building::bones(all);
                add(some(Some(says(if total > 0 { format!("El esqueleto se completa con las tareas: {done} de {total} hechas.") } else { "El esqueleto está entero: no hay tareas pendientes.".into() }, look))));
                let mut busy: Vec<&Chat> = all.iter().filter(|chat| chat.tasks.1 > 0).collect();
                busy.sort_by_key(|chat| Reverse(chat.updated_at));
                add(some(self.chats(busy, |chat| format!("{} de {} tareas", chat.tasks.0, chat.tasks.1), look, cx)));
            }
            Content::Garage => {
                let changes = self.data.changes.as_deref().unwrap_or_default();
                add(some(Some(says(if changes.is_empty() { "Garaje vacío: no hay cambios por confirmar ni por subir en los proyectos con chats abiertos." } else { "La furgoneta está cargada: hay cambios sin confirmar o sin subir." }, look))));
                add(some(rows(changes.iter().map(|change| {
                    let files = (change.files > 0).then(|| format!("{} sin confirmar", many(change.files as usize, "1 archivo", "archivos")));
                    let ahead = (change.ahead > 0).then(|| format!("{} sin subir", many(change.ahead as usize, "1 commit", "commits")));
                    let id = change.project.clone();
                    row(format!("fila-{id}"), icon("branch", 15.), change.name.clone(), files.into_iter().chain(ahead).collect::<Vec<_>>().join(", "), look).on_click(move |_, _, cx| nav::pick(&id, cx))
                }).collect())));
            }
            Content::Legend => {
                let usage = self.data.usage.as_ref().map_or_else(String::new, |(name, percent)| format!(" Ahora, {name} va por el {percent} %."));
                let volcano = format!("Asoma entre los dos edificios y crece con el plan que más has gastado.{usage}");
                add(Some(div().flex().flex_col().gap(u(10.)).children([
                    ("La casa", "Donde descansan los asistentes, cada uno en su planta: Antigravity en la cúpula, Codex en el gimnasio, Claude entre libros y Trex en la cueva."),
                    ("Trex", "La oficina general. Tiene una planta por cada proyecto que ves en la barra lateral, con su propio estilo, y un despacho por chat."),
                    ("Planta a oscuras", "En ese proyecto no hay nadie trabajando."),
                    ("Cruzar el puente", "Al escribir a un chat, su dinosaurio va de casa al despacho. Cuando ves lo que hizo, vuelve."),
                    ("Despacho a oscuras", "Su chat está en casa, en espera. Si alguien levanta un cartel, necesita tu respuesta."),
                    ("Crías", "Subagentes que hacen recados mientras el chat trabaja."),
                    ("Cápsulas entre plantas", "Mensajes que se mandan los chats entre sí."),
                    ("Esqueleto del vestíbulo", "Las tareas: se completa cuando están todas hechas."),
                    ("Sótano", "Un armario encendido por cada terminal abierta. La furgoneta espera si hay cambios sin confirmar o sin subir, y se va por el túnel al subirlos."),
                    ("Volcán", volcano.as_str()),
                ].map(|(term, text)| div().text_size(u(13.)).child(div().font_weight(FontWeight::MEDIUM).child(term)).child(div().mt(px(1.)).line_height(relative(1.4)).text_color(look.muted).child(text.to_string())))).into_any_element()));
            }
        }
        out
    }

    /// Como [`Self::chats`], con los detalles ya escritos.
    fn told(&self, chats: Vec<&Chat>, details: Vec<String>, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let known: std::collections::HashMap<String, String> = chats.iter().map(|chat| chat.id.clone()).zip(details).collect();
        self.chats(chats, |chat| known.get(&chat.id).cloned().unwrap_or_default(), look, cx)
    }

    fn chat_body(&self, chat: &Chat, now: u64, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let need = chat.need.as_ref();
        let asks = need.filter(|need| need.kind == Wants::Permission);
        let answerable = asks.is_some_and(|need| need.full.is_some() && need.item.is_some());
        let mut out: Vec<AnyElement> = vec![div().flex().items_center().gap(u(6.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).line_height(relative(1.45)).text_color(if chat.mood == Mood::Ask { look.warn } else { look.text })
            .when(chat.mood == Mood::Work, |state| state.child(scratch("ficha-trabaja", 11., look.accent_strong, window, cx))).child(div().min_w_0().child(state_text(chat, now))).into_any_element()];
        let mut say = |text: Option<String>| out.extend(text.map(|text| says(text, look).into_any_element()));
        say((chat.mood == Mood::Idle).then(|| "Descansa en casa. Escríbele y cruzará a su despacho.".into()));
        say(need.filter(|need| need.kind != Wants::Permission).map(|need| need.label.clone()));
        say(asks.and_then(|need| need.note.clone()));
        if let Some(need) = asks {
            match need.full.as_ref().filter(|_| answerable) {
                Some(full) => {
                    let scroll = self.request_scroll.clone();
                    out.push(div().id("peticion").role(Role::Region).aria_label(format!("Lo que pide: {full}")).focusable().tab_stop(true).flex_none().max_h(u(180.)).overflow_y_scroll().track_scroll(&self.request_scroll).on_key_down(move |event, _, cx| scrolls(&scroll, event, cx))
                        .px(u(11.)).py(u(9.)).border_1().border_color(transparent_black()).focus_visible(move |request| request.border_color(look.accent_strong)).rounded(u(10.)).bg(look.inset).font_family(MONO).text_size(u(12.)).line_height(relative(1.5)).child(SharedString::from(full.clone())).into_any_element());
                }
                None => out.push(says(format!("{}. La petición no cabe aquí: léela entera en el chat antes de responder.", need.label), look).into_any_element()),
            }
        }
        out.extend(self.trouble(chat, look).map(IntoElement::into_any_element));
        let mut say = |text: Option<String>| out.extend(text.map(|text| says(text, look).into_any_element()));
        say(chat.partner.map(|partner| format!("Trabaja a medias con {}.", product(provider_of(partner)))));
        say((!chat.babies.is_empty()).then(|| if chat.babies.len() == 1 { "Un subagente le ayuda.".into() } else { format!("{} subagentes le ayudan.", chat.babies.len()) }));
        out.extend(bones(chat.tasks.0, chat.tasks.1, look).map(IntoElement::into_any_element));
        let id = chat.id.clone();
        let open = button("abrir-chat", "Abrir chat", if answerable { Kind::Ghost } else { Kind::Primary }, look).on_click(move |_, _, cx| nav::go(&id, cx));
        out.push(actions().map(|all| if answerable { all.child(open.mr_auto().ml(u(-10.))).children(self.answers(chat, look, cx)) } else { all.child(open) }).into_any_element());
        out
    }
}
