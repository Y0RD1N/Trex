//! La conversación de un subagente, en el sitio de la del principal. Solo se lee: sus tareas las reparte el principal y un mensaje
//! escrito aquí se confundiría con un encargo. Sus permisos y sus preguntas sí se contestan, y le llegan a él.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::models::effort_label;
use trex_engine::chat::state::{ChatItem, Decision, PermissionItem};

use super::crew::{owner, Crew};
use super::question::{Answered, Question};
use super::team::{welcome, Seated};
use super::thread::{Thread, Wish, SIDE, WIDTH};
use crate::chat::{Changed, Chat};
use crate::home::{agent_name, emblem};
use crate::look::{icon, Look};
use crate::over;
use crate::ui::{low_shadow, press, Pressable, scratch, tip, u};

/// Se vuelve al principal.
pub struct Back;

pub struct Seat {
    group: Entity<Chat>,
    pub member: String,
    /// Lo suyo, como si fuera un chat aparte.
    chat: Entity<Chat>,
    thread: Entity<Thread>,
    question: Option<Entity<Question>>,
    back: FocusHandle,
    size: f32,
}

impl EventEmitter<Back> for Seat {}
impl Focusable for Seat { fn focus_handle(&self, _: &App) -> FocusHandle { self.back.clone() } }

fn waits(item: &PermissionItem) -> bool { item.state == Decision::Pending }

impl Seat {
    /// `None` si no es un subagente de este equipo.
    pub fn open(group: Entity<Chat>, member: &str, cwd: String, size: f32, window: &mut Window, cx: &mut App) -> Option<Entity<Self>> {
        let known = group.read(cx);
        let name = known.crew()?.team()?.team.worker(member)?.name.clone();
        let mut own = known.of_member(member)?;
        own.keep_up(known, member, &Changed { touched: (0..known.talk.state.items.len()).collect(), whole: true, ..Changed::default() });
        group.update(cx, |group, cx| group.request(json!({ "do": "load", "member": member }), cx));
        let member = member.to_string();
        Some(cx.new(|cx| {
            let chat = cx.new(|_| own);
            let thread = cx.new(|cx| { let mut thread = Thread::new(chat.clone(), cwd.clone(), name.into(), cx); (thread.read_only, thread.size) = (true, size); thread });
            cx.subscribe_in(&group, window, |seat: &mut Self, group, changed: &Changed, window, cx| seat.heard(group, changed, window, cx)).detach();
            cx.observe(&chat, |_, chat, cx| if let Some(why) = chat.update(cx, |chat, _| chat.trouble.take()) { over::say(why, cx); }).detach();
            // El botón pulsado desaparece con la tarjeta: sin esto, «Esc» no volvería al principal.
            cx.subscribe_in(&thread, window, |seat: &mut Self, _, wish: &Wish, window, cx| if matches!(wish, Wish::Answered) { window.focus(&seat.back, cx); }).detach();
            let mut seat = Self { group, member, chat, thread, question: None, back: cx.focus_handle().tab_stop(true), size };
            seat.ask(window, cx);
            seat
        }))
    }

    fn heard(&mut self, group: &Entity<Chat>, changed: &Changed, window: &mut Window, cx: &mut Context<Self>) {
        // Si el equipo ya no lo tiene, no queda nada que mirar.
        if !group.read(cx).members.iter().any(|member| member.id == self.member) { cx.emit(Back); return; }
        let (group, member) = (group.clone(), self.member.clone());
        self.chat.update(cx, |chat, cx| { let changed = chat.keep_up(group.read(cx), &member, changed); cx.emit(changed); cx.notify(); });
        self.ask(window, cx);
        cx.notify();
    }

    /// La pregunta que hizo con su herramienta ocupa el sitio del compositor.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.chat.read(cx).talk.state.items.iter().rev().filter_map(ChatItem::as_permission).find(|item| waits(item) && item.tool_name == "AskUserQuestion").cloned();
        if asked.as_ref().map(|item| item.id.as_str()) == self.question.as_ref().map(|question| question.read(cx).item.id.as_str()) { return; }
        let (agent, size) = (agent_name(self.chat.read(cx).provider), self.size);
        self.question = asked.map(|item| {
            let question = cx.new(|cx| Question::new(item, agent, size, window, cx));
            cx.subscribe_in(&question, window, |seat, question, Answered(choices): &Answered, window, cx| {
                let action = json!({ "do": "answer", "item": question.read(cx).item.id, "allowed": choices.is_some(), "remember": false, "choices": choices });
                seat.chat.update(cx, |chat, cx| chat.act(action, cx));
                seat.question = None;
                window.focus(&seat.back, cx);
                cx.notify();
            }).detach();
            question
        });
    }

    fn head(&self, crew: &Crew, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let group = self.group.read(cx);
        let author = crew.authors(&group.members).remove(&self.member)?;
        let talk = &self.chat.read(cx).talk;
        let (working, asks) = (talk.working(), talk.state.items.iter().filter_map(ChatItem::as_permission).any(waits));
        // Otro miembro espera respuesta mientras se mira a este.
        let elsewhere = group.talk.state.items.iter().filter_map(ChatItem::as_permission).any(|item| waits(item) && owner(&item.id) != Some(&self.member));
        let detail = [author.role, author.profile, Some(author.model.unwrap_or_else(|| "Modelo del perfil".into())), author.effort.as_deref().map(|effort| effort_label(effort).to_string())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let small = move |button: Pressable| button.gap(u(4.)).h(u(30.)).px(u(10.)).rounded(u(12.)).border_color(look.border).text_size(u(12.)).text_color(look.muted);
        let back = small(press("volver-al-principal", if elsewhere { "Volver al principal: hay una solicitud pendiente" } else { "Volver al principal" }, look).track_focus(&self.back)).relative().pl(u(6.))
            .hover(move |button| button.border_color(look.strong).bg(look.hover).text_color(look.text)).child(icon("chevron", 14.).with_transformation(Transformation::rotate(percentage(0.5)))).child("Principal")
            .when(elsewhere, |button| button.child(div().absolute().top(u(-4.)).right(u(-4.)).size(u(8.)).rounded_full().bg(look.warn)))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Back)));
        let status = if asks { "Necesita tu respuesta" } else if working { "Trabajando" } else { "Solo lectura" };
        let member = self.member.clone();
        Some(div().flex_none().flex().items_center().gap(u(12.)).px(u(12.)).py(u(10.)).border_b_1().border_color(look.border).bg(look.surface).child(back)
            .child(div().flex_1().min_w_0().flex().items_center().gap(u(10.)).child(icon(emblem(author.provider), 18.).text_color(look.muted))
                .child(div().min_w_0().flex().flex_col().gap(px(1.)).child(div().truncate().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(author.label.clone())).child(div().truncate().text_size(u(11.)).text_color(look.dim).child(detail))))
            .child(div().id("estado-del-subagente").role(Role::Status).aria_label(status).flex_none().flex().items_center().gap(u(6.)).text_size(u(11.)).text_color(if asks { look.warn } else { look.dim }).when(working && !asks, |state| state.child(scratch("subagente-trabaja", 11., look.accent_strong, window, cx))).child(status))
            .when(working, |head| head.child(tip(small(press("detener-subagente", format!("Detener a {}", author.label), look)), "Detener a este subagente y pausar el equipo").h(u(28.)).text_size(u(11.))
                .hover(move |button| button.border_color(look.danger_tint.edge).bg(look.danger_tint.back).text_color(look.danger)).child(icon("stop", 12.)).child("Detener")
                .on_click(cx.listener(move |seat, _, _, cx| { let action = json!({ "do": "stopMember", "member": member }); seat.group.update(cx, |group, cx| group.request(action, cx)); })))))
    }
}

impl Render for Seat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let crew = self.group.read(cx).crew();
        let head = crew.as_ref().and_then(|crew| self.head(crew, look, window, cx));
        let empty = self.thread.read(cx).empty();
        let greeting = crew.as_ref().and_then(|crew| crew.team()?.team.worker(&self.member)).filter(|_| empty)
            .map(|member| welcome(member.agent.provider, "Aún no ha trabajado", "Cuando el principal le delegue una tarea, aquí verás todo lo que haga.", vec![Seated { name: member.name.clone(), role: member.role.name().into(), agent: &member.agent }], look));
        div().size_full().flex().flex_col()
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() { cx.emit(Back); cx.stop_propagation(); }))
            .children(head)
            .child(div().flex_1().min_h_0().child(match greeting { Some(greeting) => greeting.into_any_element(), None => self.thread.clone().into_any_element() }))
            .children(self.question.clone().map(|question| div().flex_none().w_full().flex().justify_center().px(u(SIDE - 4.)).pb(u(16.))
                .child(div().w_full().max_w(u(WIDTH)).rounded(u(22.)).border_1().border_color(look.edge).bg(look.elevated).shadow(low_shadow(look)).child(question))))
    }
}
