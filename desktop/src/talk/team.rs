//! La pestaña «Equipo» de una sala o de un equipo: quiénes son, en qué están, cuánto gastan y con qué permisos, y los controles para
//! detenerlo y reanudarlo. También la bienvenida de un grupo que aún no empezó.
use std::collections::HashSet;
use std::f32::consts::TAU;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::format::{format_number, format_tokens};
use trex_engine::chat::models::{current_model, effort_label, model_name, supported_efforts};
use trex_engine::chat::permissions::{agent_permission_label, agent_permission_options};
use trex_engine::chat::token_usage::cost_label;
use trex_engine::chat::ProcessState;
use trex_engine::room::workflow::WorkflowAgent;
use trex_engine::room::{RoomPhase, RoomRole};
use trex_engine::team::budget::{team_budget_use, BUDGET_EXHAUSTED};
use trex_engine::team::model::{TaskStatus, TeamBudget, TeamMember, TeamPhase};
use trex_engine::Provider;

use super::crew::{phase_name, Crew, Quota, Room, Team};
use super::menus::{risk, Risk};
use super::thread::{Thread, Wish};
use crate::chat::Chat;
use crate::home::emblem;
use crate::look::{icon, Look, Tint};
use crate::ui::{button, chevron, off, picker, press, scratch, select, tip, u, Choice, Kind, Pressable};

/// Los límites que se ofrecen, y desde cuándo se avisa de una cuota.
pub(super) const TEAM_LIMITS: [Option<u64>; 5] = [None, Some(250_000), Some(500_000), Some(1_000_000), Some(2_000_000)];
pub(super) const MEMBER_LIMITS: [Option<u64>; 5] = [None, Some(100_000), Some(250_000), Some(500_000), Some(1_000_000)];
pub(super) const QUOTA_WARNING: f64 = 75.;

/// El escalón siguiente de un límite: el que se ofrece por encima o el doble.
fn raised(limit: u64, offered: &[Option<u64>]) -> u64 { offered.iter().flatten().copied().find(|value| *value > limit).unwrap_or(limit * 2) }

/// El presupuesto con más sitio donde se agotó.
fn more_budget(team: &Team) -> TeamBudget {
    let (spent, budget) = (team_budget_use(&team.team), team.team.budget.unwrap_or_default());
    let over = |used: u64, limit: Option<u64>| limit.is_some_and(|limit| used >= limit);
    let member = team.team.workers.iter().filter_map(|worker| spent.members.get(&worker.id)).any(|member| over(member.used, member.limit));
    TeamBudget {
        team_tokens: budget.team_tokens.map(|limit| if over(spent.team.used, Some(limit)) { raised(limit, &TEAM_LIMITS) } else { limit }),
        member_tokens: budget.member_tokens.map(|limit| if member { raised(limit, &MEMBER_LIMITS) } else { limit }),
    }
}

/// Los miembros por cuenta, en el orden en que salen.
fn by_account<'a>(members: impl Iterator<Item = &'a TeamMember>) -> Vec<Vec<&'a TeamMember>> {
    let mut groups: Vec<Vec<&TeamMember>> = Vec::new();
    for member in members {
        match groups.iter_mut().find(|group| group[0].agent.profile_id == member.agent.profile_id) { Some(group) => group.push(member), None => groups.push(vec![member]) }
    }
    groups
}

fn percent(value: f64) -> String { format!("{} %", value.round()) }

/// El color de algo que se llena.
fn level(value: f64, warn: f64, look: Look) -> Option<Hsla> { if value >= 90. { Some(look.danger) } else if value >= warn { Some(look.warn) } else { None } }

fn risk_tint(mode: &str, look: Look) -> Option<(Tint, Hsla)> {
    match risk(mode) { Risk::Read => Some((look.ok_tint, look.ok)), Risk::Edit => Some((look.warn_tint, look.warn)), Risk::Full => Some((look.danger_tint, look.danger)), Risk::Ask => None }
}

/// El anillo diminuto de lo llena que está una conversación.
fn ring(value: f64, ink: Hsla, track: Hsla) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (center, far) = (bounds.center(), bounds.size.width * 0.36);
        let mut arc = |share: f32, color: Hsla| {
            let mut path = PathBuilder::stroke(bounds.size.width * 0.14);
            let steps = (share * 40.).ceil().max(1.) as usize;
            for step in 0..=steps {
                let (sin, cos) = (TAU * share * step as f32 / steps as f32).sin_cos();
                let at = point(center.x + far * sin, center.y - far * cos);
                if step == 0 { path.move_to(at); } else { path.line_to(at); }
            }
            if let Ok(path) = path.build() { window.paint_path(path, color); }
        };
        arc(1., track);
        if value > 0. { arc((value.max(4.) / 100.) as f32, ink); }
    }).size(u(13.)).flex_none()
}

pub struct Panel {
    chat: Entity<Chat>,
    thread: Entity<Thread>,
    /// Los modelos de una sala o los agentes de un equipo, desplegados.
    open: bool,
    /// Se revisa una sala parada; vale mientras siga en esa fase.
    reviewing: Option<RoomPhase>,
    /// Los miembros con su consumo a la vista.
    details: HashSet<String>,
}

impl Panel {
    pub fn new(chat: Entity<Chat>, thread: Entity<Thread>, cx: &mut Context<Self>) -> Self {
        cx.observe(&chat, |_, _, cx| cx.notify()).detach();
        Self { chat, thread, open: false, reviewing: None, details: HashSet::new() }
    }

    fn request(&self, action: Value, cx: &mut App) { self.chat.update(cx, |chat, cx| chat.request(action, cx)); }

    /// Un botón que le pide algo al grupo.
    fn asks(&self, button: Pressable, blocked: bool, action: Value, cx: &mut Context<Self>) -> Pressable {
        off(button, blocked).when(!blocked, |button| button.on_click(cx.listener(move |panel, _, _, cx| panel.request(action.clone(), cx))))
    }

    /// Un selector que cambia algo del grupo: `action` hace la petición con lo elegido.
    fn chooses(&self, action: impl Fn(&str) -> Value + 'static) -> impl Fn(SharedString, &mut Window, &mut App) + 'static {
        let chat = self.chat.clone();
        move |value, _, cx| { let action = action(&value); chat.update(cx, |chat, cx| chat.request(action, cx)); }
    }

    // --- Una sala -----------------------------------------------------------------------------

    fn room(&self, crew: &Room, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (room, view) = (&crew.room, &crew.view);
        let locked = view.locked || view.busy || view.queued;
        let going = view.busy || view.locked;
        let small = |id: &'static str, mark: &str, label: &'static str| tip(press(id, label, look), label).justify_center().size(u(26.)).rounded(u(8.)).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon(mark, 14.));
        let color = match room.phase {
            RoomPhase::Planning | RoomPhase::Executing | RoomPhase::Transferring => look.accent, RoomPhase::Completed => look.ok, RoomPhase::Waiting | RoomPhase::Paused => look.warn, RoomPhase::Failed => look.danger, RoomPhase::Idle => look.dim,
        };
        let stopped = matches!(room.phase, RoomPhase::Paused | RoomPhase::Failed);
        let reviewing = stopped && self.reviewing == Some(room.phase);
        let phase = room.phase;
        div().flex().flex_col().px(u(12.)).pb(u(12.))
            .child(div().flex().flex_col().gap(u(4.)).children(RoomRole::BOTH.map(|role| self.participant(crew, role, locked, look, window, cx))))
            .child(div().flex().flex_wrap().items_center().gap(u(6.)).mt(u(6.)).mx(u(2.)).text_size(u(11.))
                .child(div().id("fase").role(Role::Status).aria_label(phase_name(phase)).flex().items_center().gap(u(5.)).text_color(if phase == RoomPhase::Failed { look.danger } else { look.muted }).child(div().size(u(6.)).rounded_full().bg(color)).child(phase_name(phase)))
                .child(div().mr_auto().text_color(look.dim).child(format!("Ciclo {}", room.cycle)))
                .when(going, |row| row.child(small("detener-flujo", "stop", "Detener flujo").on_click(cx.listener(|panel, _, _, cx| { panel.reviewing = None; panel.chat.update(cx, |chat, cx| chat.act(json!({ "do": "interrupt" }), cx)); }))))
                .child(self.asks(small("nueva-planificacion", "map", "Nueva planificación"), locked, json!({ "do": "newPlanning" }), cx))
                .child(small("modelos-del-flujo", "settings", "Modelos y esfuerzo").aria_expanded(self.open).when(self.open, |button| button.bg(look.hover).text_color(look.text)).on_click(cx.listener(|panel, _, _, cx| { panel.open = !panel.open; cx.notify(); }))))
            .when(stopped, |panel| panel.child(button("revisar-sala", "Revisar y reanudar", Kind::Plain, look).aria_expanded(reviewing).w_full().mt(u(8.)).text_size(u(11.))
                .on_click(cx.listener(move |panel, _, _, cx| { panel.reviewing = (panel.reviewing != Some(phase)).then_some(phase); cx.notify(); }))))
            .when(room.error.is_some() || reviewing, |panel| panel.child(self.review(crew, reviewing, look, cx)))
    }

    fn participant(&self, crew: &Room, role: RoomRole, locked: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (seat, chosen) = (crew.room.participant(role), crew.room.active == role);
        let agent = &seat.agent;
        let chat = self.chat.read(cx);
        let state = chat.members.iter().find(|member| member.id == role.name()).map(|member| &member.talk.state);
        let model = state.and_then(|state| state.model_choice.clone().or_else(|| state.model.clone())).or_else(|| agent.model.clone());
        let effort = state.and_then(|state| state.effort_choice.clone().or_else(|| state.effort.clone())).or_else(|| agent.effort.clone());
        let models: Vec<Choice> = state.iter().flat_map(|state| &state.models).map(|model| Choice::new(model.value.clone(), model.display_name.clone())).collect();
        let efforts: Vec<Choice> = state.map(|state| supported_efforts(&state.models, state.model.as_deref(), state.model_choice.as_deref())).unwrap_or_default().into_iter().map(|value| Choice::new(value, effort_label(value))).collect();
        let (working, lost) = (state.is_some_and(|state| state.pending_turns > 0), state.is_some_and(|state| matches!(state.process, ProcessState::Failed | ProcessState::Exited)));
        let mode = agent_permission_label(agent.provider, seat.mode.as_deref().or((role == RoomRole::Planner).then_some("plan"))).to_string();
        let (named, forced) = (model.clone().unwrap_or_else(|| "Modelo del perfil".into()), effort.as_deref().map_or("Esfuerzo del perfil", effort_label).to_string());
        let blocked = locked && !chosen;
        let person = press(SharedString::from(format!("papel-{}", role.name())), format!("{} · {} · {mode}", role.label(), agent.profile_name), look).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .w_full().min_h(u(30.)).gap(u(8.)).rounded(u(8.))
            .child(if working { scratch(SharedString::from(format!("trabaja-{}", role.name())), 15., look.accent_strong, window, cx).into_any_element() } else { icon(emblem(agent.provider), 15.).text_color(look.muted).into_any_element() })
            .child(div().min_w_0().flex().flex_col().gap(px(1.)).text_size(u(11.)).child(div().font_weight(FontWeight::SEMIBOLD).child(role.label())).child(div().truncate().text_color(look.muted).child(agent.profile_name.clone())));
        let person = tip(person, format!("{} · {} · {mode}\n{named} · {forced}", role.label(), agent.profile_name));
        let line = || div().flex().items_center().justify_between().gap(u(8.)).pt(u(6.)).text_size(u(11.)).text_color(look.muted);
        let choose = |what: &'static str, options: Vec<Choice>, value: Option<&str>, fallback: String, action: &'static str| {
            let label = format!("{what} del {}", role.label().to_lowercase());
            let rest = line().child(what);
            if options.is_empty() || locked { return rest.child(div().min_w_0().truncate().child(options.iter().find(|option| Some(&*option.value) == value).map_or(fallback, |option| option.label.to_string()))); }
            let name = if action == "setModel" { "model" } else { "effort" };
            rest.child(select(SharedString::from(format!("{action}-{}", role.name())), label, options, value.unwrap_or_default(), 168., look, self.chooses(move |value| json!({ "do": action, "role": role, name: value }))))
        };
        div().flex().flex_col().px(u(6.)).py(u(6.)).rounded(u(12.)).border_1().border_color(if chosen { look.strong } else if self.open { look.border } else { transparent_black() }).when(chosen, |card| card.bg(look.selected))
            .child(self.asks(person, blocked, json!({ "do": "select", "role": role }), cx))
            .when(self.open, |card| card
                .child(choose("Modelo", models, model.as_deref(), named, "setModel")).child(choose("Esfuerzo", efforts, effort.as_deref(), forced, "setEffort"))
                .child(line().child(div().text_color(look.dim).child("Permisos")).child(mode)))
            .when(lost, |card| card.child(line().child("Sin conexión").child(self.asks(button(SharedString::from(format!("reintentar-{}", role.name())), "Reintentar", Kind::Plain, look).aria_label(format!("Reintentar {}", role.label().to_lowercase())), crew.view.busy, json!({ "do": "retry", "role": role }), cx))))
    }

    /// Por qué está parada una sala y cómo se sigue.
    fn review(&self, crew: &Room, reviewing: bool, look: Look, cx: &mut Context<Self>) -> Div {
        let (room, view) = (&crew.room, &crew.view);
        let next = room.pending.as_ref().map_or(room.active, |pending| pending.role);
        let stuck = view.busy || view.working;
        let waiting: Vec<_> = RoomRole::BOTH.into_iter().filter_map(|role| {
            let queue = &self.chat.read(cx).members.iter().find(|member| member.id == role.name())?.talk.queue.snapshot;
            (!queue.messages.is_empty() || queue.receipt.is_some()).then(|| (role, queue.messages.iter().map(|message| (message.id.clone(), if message.text.is_empty() { "Imágenes adjuntas".to_string() } else { message.text.clone() })).collect::<Vec<_>>()))
        }).collect();
        let go = |id: String, label: String| button(SharedString::from(id), label, Kind::Plain, look).text_size(u(11.));
        div().mt(u(8.)).pl(u(10.)).py(u(2.)).border_l_2().border_color(look.strong).flex().flex_col().items_start().gap(u(8.)).text_size(u(11.)).line_height(relative(1.5)).text_color(look.muted)
            .children(room.error.clone().map(|error| div().id("aviso-de-la-sala").role(Role::Status).child(error)))
            .when(reviewing, |note| note.child("Revisa las dos conversaciones. Al continuar, el agente comprobará el estado actual y los pasos ya realizados.")
                .child(self.asks(go("continuar-sala".into(), format!("Continuar {}", if next == RoomRole::Planner { "planificación" } else { "ejecución" })), stuck || view.queued, json!({ "do": "resume" }), cx))
                .children(waiting.into_iter().map(|(role, messages)| div().w_full().pt(u(8.)).border_t_1().border_color(look.border).flex().flex_col().items_start().gap(u(6.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(format!("{} · Mensajes pendientes", role.label())))
                    .children(messages.into_iter().map(|(id, text)| div().w_full().flex().items_center().gap(u(8.)).child(div().flex_1().min_w_0().line_clamp(4).child(text)).child(self.asks(go(format!("cancelar-{id}"), "Cancelar mensaje".into()), stuck, json!({ "do": "cancelMessage", "role": role, "id": id }), cx))))
                    .child(self.asks(go(format!("seguir-{}", role.name()), format!("Continuar cola del {}", role.label().to_lowercase())), stuck, json!({ "do": "continueQueue", "role": role }), cx)))))
    }

    // --- Un equipo ----------------------------------------------------------------------------

    fn team(&self, crew: &Team, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (team, view) = (&crew.team, &crew.view);
        let (paused, ended) = (team.phase.stopped(), team.phase == TeamPhase::Completed);
        let control = |id: &'static str, mark: &str, label: &'static str| tip(press(id, label, look), label).justify_center().size(u(32.)).rounded(u(12.)).border_color(look.border).bg(look.surface).text_color(look.muted).child(icon(mark, 14.));
        let control = if paused || ended {
            Some(self.asks(control("reanudar-equipo", "rotate", if paused { "Revisado: reanudar equipo" } else { "Iniciar nuevo ciclo" }).hover(move |button| button.border_color(look.strong).bg(look.hover).text_color(look.text)), view.starting, json!({ "do": "resume" }), cx))
        } else if team.setup.is_none() || view.busy {
            Some(self.asks(control("detener-equipo", "stop", "Detener equipo").hover(move |button| button.border_color(look.danger_tint.edge).bg(look.danger_tint.back).text_color(look.danger)), false, json!({ "do": "stop" }), cx))
        } else { None };
        let said = format!("{} · {}", crew.status(), match crew.issued() { 0 => format!("{} subagentes", team.workers.len()), some => format!("{some} en curso") });
        let mark = if view.busy { scratch("equipo-trabaja", 16., look.accent_strong, window, cx).into_any_element() } else { icon(emblem(team.master.agent.provider), 16.).text_color(look.muted).into_any_element() };
        let open = self.open;
        let exhausted = team.error.as_ref().is_some_and(|error| error.starts_with(BUDGET_EXHAUSTED));
        div().flex().flex_col().px(u(16.)).pt(u(4.)).pb(u(12.))
            .child(div().flex().items_center().gap(u(10.)).child(mark)
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(div().truncate().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(team.master.name.clone())).child(div().id("estado-del-equipo").role(Role::Status).aria_label(said.clone()).text_size(u(11.)).text_color(look.muted).child(said)))
                .children(control))
            .children(self.spent(crew, look))
            .child(div().mt(u(10.)).pt(u(2.)).border_t_1().border_color(look.border).child(press("agentes-del-equipo", "Agentes, uso y permisos", look).aria_expanded(open).w_full().min_h(u(34.)).px(u(4.)).gap(u(8.)).rounded(u(10.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).hover(move |row| row.text_color(look.text))
                .child(div().flex().gap(u(4.)).children(team.members().take(4).map(|member| icon(emblem(member.agent.provider), 13.).text_color(look.dim)))).child(div().flex_1().child("Agentes, uso y permisos"))
                .child(icon("chevron", 13.).with_transformation(Transformation::rotate(percentage(if open { 0.75 } else { 0.25 })))).on_click(cx.listener(|panel, _, _, cx| { panel.open = !panel.open; cx.notify(); }))))
            .children(team.error.clone().map(|error| div().id("aviso-del-equipo").role(Role::Status).mt(u(10.)).px(u(10.)).py(u(8.)).rounded(u(12.)).border_1().border_color(look.warn_tint.edge).bg(look.warn_tint.back).text_size(u(11.)).line_height(relative(1.65)).text_color(look.warn).child(error)))
            .when(exhausted, |panel| panel.child(div().flex().flex_wrap().gap(u(6.)).pt(u(8.))
                .child(self.asks(button("ampliar-presupuesto", "Ampliar presupuesto", Kind::Ghost, look), false, json!({ "do": "budget", "budget": more_budget(crew) }), cx))
                .child(self.asks(button("quitar-limites", "Quitar límites", Kind::Ghost, look), false, json!({ "do": "budget", "budget": null }), cx))))
            .when(open, |panel| panel.child(self.limits(team.budget.unwrap_or_default(), look)).children(by_account(team.members()).into_iter().enumerate().map(|(at, members)| self.account(crew, at, &members, look, window, cx))))
    }

    /// Lo gastado entre todos y cuánto queda del límite.
    fn spent(&self, crew: &Team, look: Look) -> Option<Div> {
        let (total, spent) = (&crew.view.usage.total, team_budget_use(&crew.team).team);
        if total.new_tokens == 0 && spent.limit.is_none() { return None; }
        let meter = spent.limit.map(|limit| {
            let share = (spent.used as f64 / limit as f64).min(1.);
            let ink = if share >= 1. { look.danger } else if share >= 0.8 { look.warn } else { look.muted };
            div().id("presupuesto").role(Role::Meter).aria_label(format!("Presupuesto del equipo: {} de {} tokens nuevos", format_number(spent.used as f64), format_number(limit as f64))).ml_auto().flex().items_center().gap(u(6.))
                .child(div().w(u(72.)).h(u(4.)).rounded_full().overflow_hidden().bg(look.text.opacity(0.1)).child(div().h_full().w(relative(share as f32)).rounded_full().bg(ink)))
                .child(div().text_color(look.dim).child(format!("{} de {}", percent(share * 100.), format_tokens(limit))))
        });
        let tokens = format!("tokens nuevos{}", cost_label(total.cost_usd).map(|cost| format!(" · {cost}")).unwrap_or_default());
        Some(div().flex().flex_wrap().items_center().gap_x(u(10.)).gap_y(u(4.)).mt(u(10.)).px(u(10.)).py(u(8.)).rounded(u(12.)).bg(look.inset).text_size(u(11.)).text_color(look.muted)
            .child(div().flex().items_center().gap(u(4.)).child(icon("gauge", 12.).text_color(look.dim)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(format_tokens(total.new_tokens))).child(tokens)).children(meter))
    }

    fn limits(&self, budget: TeamBudget, look: Look) -> Div {
        let field = |id: &'static str, title: &'static str, label: &'static str, offered: &[Option<u64>], value: Option<u64>, change: fn(TeamBudget, Option<u64>) -> TeamBudget| {
            let mut options: Vec<Option<u64>> = offered.to_vec();
            if !options.contains(&value) { options.push(value); options.sort_by_key(|value| value.unwrap_or(0)); }
            let options = options.into_iter().map(|value| Choice::new(value.map(|value| value.to_string()).unwrap_or_default(), value.map_or("Sin límite".into(), format_tokens))).collect();
            div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).text_size(u(11.)).text_color(look.dim).child(title)
                .child(select(id, label, options, &value.map(|value| value.to_string()).unwrap_or_default(), 0., look, self.chooses(move |value| json!({ "do": "budget", "budget": change(budget, value.parse().ok()) }))))
        };
        div().flex().flex_col().gap(u(6.)).pt(u(8.)).pb(u(12.)).border_b_1().border_color(look.border).child(div().text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(look.dim).child("Presupuesto de tokens"))
            .child(div().flex().gap(u(8.))
                .child(field("limite-del-equipo", "Equipo", "Presupuesto del equipo", &TEAM_LIMITS, budget.team_tokens, |budget, team_tokens| TeamBudget { team_tokens, ..budget }))
                .child(field("limite-por-agente", "Por agente", "Presupuesto por agente", &MEMBER_LIMITS, budget.member_tokens, |budget, member_tokens| TeamBudget { member_tokens, ..budget })))
    }

    fn account(&self, crew: &Team, at: usize, members: &[&TeamMember], look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let quota = crew.view.usage.members.get(&members[0].id).and_then(|spent| spent.quota.clone());
        div().flex().flex_col().pt(u(10.)).when(at > 0, |group| group.mt(u(4.)).border_t_1().border_color(look.border))
            .child(div().flex().flex_wrap().items_baseline().gap_x(u(8.)).gap_y(px(2.)).pb(u(8.)).text_size(u(11.)).text_color(look.dim)
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(look.muted).child(members[0].agent.profile_name.clone())).children(quota.map(|quota| div().ml_auto().child(shares(&quota, look))))
                .when(members.len() > 1, |head| head.child(div().w_full().child(format!("{} agentes comparten esta cuenta", members.len())))))
            .children(members.iter().map(|member| self.member(crew, member, look, window, cx)))
    }

    fn member(&self, crew: &Team, member: &TeamMember, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (id, agent, view) = (member.id.clone(), &member.agent, &crew.view);
        let talk = self.chat.read(cx).members.iter().find(|known| known.id == id).map(|known| &known.talk);
        let state = talk.map(|talk| &talk.state);
        let model = state.and_then(|state| current_model(&state.models, state.model.as_deref(), state.model_choice.as_deref())).map(model_name).or_else(|| agent.model.clone()).unwrap_or_else(|| "Modelo del perfil".into());
        let failed = state.is_some_and(|state| state.process == ProcessState::Failed);
        let recovers = agent.provider == Provider::Trex && talk.is_some_and(|talk| talk.state.process == ProcessState::Ready && !talk.working());
        let spent = view.usage.members.get(&id).cloned().unwrap_or_default();
        let limit = crew.team.budget.and_then(|budget| budget.member_tokens).filter(|_| id != crew.team.master.id);
        let task = view.snapshot.iter().flat_map(|snapshot| &snapshot.tasks).find(|task| task.member_id == id && task.status.is_active()).map(|task| task.status);
        let (master, silent) = (id == crew.team.master.id, crew.team.phase.stopped() && member.conversation_id.is_none());
        let action = if silent { "Sin historial" } else if failed { "Reintentar" } else if master { "Cargar historial" } else { "Abrir" };
        let blocked = view.starting || silent;
        let go = off(button(SharedString::from(format!("abrir-{id}")), action, Kind::Plain, look).aria_label(format!("{action}: {}", member.name)).bg(transparent_black()).text_color(look.muted).text_size(u(11.)), blocked);
        let go = if master { self.asks(go, blocked, json!({ "do": "load", "member": id }), cx) } else { let id = id.clone(); go.when(!blocked, |button| button.on_click(cx.listener(move |panel, _, _, cx| panel.thread.update(cx, |_, cx| cx.emit(Wish::Member(id.clone())))))) };
        let details = self.details.contains(&id);
        let key = id.clone();
        let small = || div().text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim);
        div().flex().flex_col().gap(u(5.)).py(u(12.)).border_t_1().border_color(look.border)
            .child(div().flex().items_center().gap(u(8.)).child(icon(emblem(agent.provider), 14.).text_color(look.muted)).child(div().flex_1().min_w_0().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(member.name.clone())).child(self.permission(member, view.permissions_locked.clone(), look)))
            .child(small().child(format!("{} · {}", member.role.name(), agent.profile_name)))
            .child(press(SharedString::from(format!("consumo-{id}")), format!("Modelo y consumo de {}", member.name), look).aria_expanded(details).self_start().gap(u(5.)).py(u(3.)).rounded(u(6.)).text_size(u(12.)).text_color(look.muted).hover(move |row| row.text_color(look.text)).child(chevron(details, 10., look.dim)).child("Modelo y consumo")
                .on_click(cx.listener(move |panel, _, _, cx| { if !panel.details.remove(&key) { panel.details.insert(key.clone()); } cx.notify(); })))
            .when(details, |card| card.child(small().child(format!("{model}{}", agent.effort.as_deref().map(|effort| format!(" · {}", effort_label(effort))).unwrap_or_default()))).child(consumption(&spent, limit, look)))
            .children(spent.quota.as_ref().and_then(|quota| quota.peak).filter(|peak| *peak >= QUOTA_WARNING).map(|peak| small().flex().items_center().gap(u(6.)).text_color(look.warn).child(icon("alert", 13.)).child(format!("Cuota al {}", percent(peak)))))
            .children(task.map(|status| small().flex().items_center().gap(u(6.)).text_color(look.muted).font_weight(FontWeight::MEDIUM).when(status != TaskStatus::Queued, |line| line.child(scratch(SharedString::from(format!("encargo-{id}")), 12., look.accent_strong, window, cx)))
                .child(match status { TaskStatus::Queued => "En espera", TaskStatus::Claimed => "Preparando", _ => "Trabajando" })))
            .child(div().flex().flex_wrap().gap(u(4.)).mt(u(4.)).child(go)
                .when(recovers, |row| row.child(self.asks(button(SharedString::from(format!("revisado-{id}")), "Confirmar revisión de operaciones", Kind::Plain, look).bg(transparent_black()).text_color(look.muted).text_size(u(11.)), view.starting, json!({ "do": "recover", "member": id }), cx))))
    }

    /// Los permisos de un miembro: una insignia con el color de su riesgo que abre los demás, si ahora se pueden cambiar.
    fn permission(&self, member: &TeamMember, locked: Option<String>, look: Look) -> AnyElement {
        let provider = member.agent.provider;
        let mode = member.permission().unwrap_or_default().to_string();
        let label = agent_permission_label(provider, Some(&mode)).to_string();
        let (tint, ink) = risk_tint(&mode, look).map_or((None, look.muted), |(tint, ink)| (Some(tint), ink));
        let options = agent_permission_options(provider);
        let badge = press(SharedString::from(format!("permisos-{}", member.id)), format!("Permisos de {}: {label}", member.name), look).flex_none().max_w(u(150.)).h(u(22.)).px(u(7.)).gap(u(4.)).rounded(u(6.)).border_color(tint.map_or(look.border, |tint| tint.edge)).when_some(tint, |badge, tint| badge.bg(tint.back)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(ink)
            .child(div().min_w_0().truncate().child(label));
        if options.len() < 2 { return badge.cursor_default().tab_stop(false).into_any_element(); }
        if let Some(why) = locked { return off(tip(badge, why), true).opacity(0.7).into_any_element(); }
        let choices = options.iter().map(|option| Choice::new(option.value, option.label).detail(option.description)).collect();
        let badge = tip(badge, "Cambiar los permisos").child(icon("chevron", 11.).with_transformation(Transformation::rotate(percentage(0.25))));
        let id = member.id.clone();
        picker(SharedString::from(format!("permisos-de-{id}")), format!("Permisos de {}", member.name), choices, &mode, 280., badge, look, self.chooses(move |mode| json!({ "do": "permission", "member": id, "mode": mode }))).into_any_element()
    }
}

/// Cómo van las dos ventanas de una cuenta. Solo se marca la que se agota.
fn shares(quota: &Quota, look: Look) -> Div {
    let parts = [("5 h", &quota.five_hour), ("Semana", &quota.week)].into_iter().filter_map(|(name, share)| Some((name, share.as_ref()?.percent)));
    div().flex().gap(u(3.)).children(parts.enumerate().flat_map(|(at, (name, value))| [(at > 0).then(|| div().opacity(0.6).child("·")), Some(div().when_some(level(value, QUOTA_WARNING, look), |part, ink| part.text_color(ink)).child(format!("{name} {}", percent(value))))]).flatten())
}

fn consumption(spent: &super::crew::Spent, limit: Option<u64>, look: Look) -> Div {
    let tokens = spent.usage.as_ref().map_or(0, |usage| usage.new_tokens);
    let ink = spent.context_percent.and_then(|value| level(value, 70., look));
    let name = spent.context_percent.map_or("Contexto sin medir".to_string(), |value| format!("Contexto {}", percent(value)));
    div().flex().flex_wrap().items_center().gap_x(u(8.)).gap_y(px(2.)).text_size(u(11.)).text_color(look.muted)
        .child(div().id("contexto").role(Role::Image).aria_label(name).flex().items_center().gap(u(4.)).text_color(ink.unwrap_or(look.muted)).child(ring(spent.context_percent.unwrap_or(0.), ink.unwrap_or(look.muted), look.text.opacity(0.14))).child(spent.context_percent.map_or("—".into(), percent)))
        .child(format!("{} tokens", format_tokens(tokens))).children(limit.map(|limit| div().text_color(look.dim).child(format!("de {}", format_tokens(limit)))))
        .children(cost_label(spent.usage.as_ref().and_then(|usage| usage.cost_usd)).map(|cost| div().text_color(look.dim).child(cost)))
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let crew = self.chat.read(cx).crew();
        div().id("equipo").flex_initial().min_h_0().overflow_y_scroll().text_color(look.text).children(crew.map(|crew| match &*crew { Crew::Room(room) => self.room(room, look, window, cx), Crew::Team(team) => self.team(team, look, window, cx) }))
    }
}

// --- Antes del primer mensaje ---------------------------------------------------------------------

/// Uno de los que esperan el primer mensaje.
pub struct Seated<'a> { pub name: String, pub role: String, pub agent: &'a WorkflowAgent }

/// Quiénes son y qué va a pasar, en el sitio del hilo vacío.
pub fn welcome(provider: Provider, title: &'static str, text: impl Into<SharedString>, seated: Vec<Seated>, look: Look) -> Stateful<Div> {
    let one = seated.len() < 2;
    div().id("bienvenida").size_full().overflow_y_scroll().flex().flex_col().items_center().child(div().my_auto().w_full().max_w(u(706.)).px(u(28.)).pt(u(20.)).pb(u(20.)).flex().flex_col().items_center().gap(u(10.)).text_center()
        .child(div().mb(u(4.)).size(u(56.)).flex().items_center().justify_center().rounded(u(22.)).border_1().border_color(look.border).bg(look.surface).child(icon(emblem(provider), 30.).text_color(look.accent_strong)))
        .child(div().text_size(u(11.)).text_color(look.accent_strong).child("Configuración guardada")).child(div().text_size(u(24.)).line_height(relative(1.4)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().max_w(u(440.)).text_size(u(13.)).line_height(relative(1.85)).text_color(look.muted).child(text.into()))
        .child(div().w_full().my(u(10.)).flex().flex_wrap().justify_center().gap(u(8.)).text_left().children(seated.into_iter().enumerate().map(|(at, seated)| {
            let model = format!("{}{}", seated.agent.model.as_deref().unwrap_or("Modelo del perfil"), seated.agent.effort.as_deref().map(|effort| format!(" · {}", effort_label(effort))).unwrap_or_default());
            div().flex_grow(1.).flex_basis(relative(if one { 1. } else { 0.46 })).min_w(u(240.)).flex().items_center().gap(u(10.)).p(u(12.)).rounded(u(18.)).border_1().border_color(look.border).bg(look.surface)
                .child(div().flex_none().w(u(18.)).text_size(u(11.)).text_color(look.dim).child(format!("{:02}", at + 1))).child(icon(emblem(seated.agent.provider), 19.).text_color(look.muted))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(3.)).text_size(u(11.)).child(div().text_size(u(12.)).font_weight(FontWeight(550.)).child(seated.name)).child(div().text_color(look.muted).child(seated.role)).child(div().truncate().text_color(look.dim).child(model)))
        })))
        .child(div().text_size(u(11.)).text_color(look.dim).child("El trabajo empieza cuando envíes tu primer mensaje.")))
}

/// La bienvenida de una sala o de un equipo.
pub fn greeting(crew: &Crew, look: Look) -> Stateful<Div> {
    match crew {
        Crew::Room(crew) => welcome(crew.room.participant(crew.room.active).agent.provider, "Tu flujo está listo", "Escribe tu idea en este chat. Primero se preparará el plan y después el ejecutor lo implementará; aquí podrás conversar con ambos.",
            RoomRole::BOTH.map(|role| { let agent = &crew.room.participant(role).agent; Seated { name: agent.profile_name.clone(), role: if role == RoomRole::Planner { "Planificación" } else { "Implementación" }.into(), agent } }).into(), look),
        Crew::Team(crew) => {
            let (team, paused) = (&crew.team, crew.team.phase.stopped());
            let text = if paused { "La configuración está guardada. Revisa las cuentas y el historial antes de reanudar.".to_string() } else { format!("Escribe tu idea a {}. Preparará el plan, repartirá las tareas y revisará los resultados contigo.", team.master.name) };
            let seated = team.members().map(|member| Seated { name: member.name.clone(), role: if member.id == team.master.id { "Principal · planificación y coordinación".into() } else { member.role.name().into() }, agent: &member.agent }).collect();
            welcome(team.master.agent.provider, if paused { "Tu equipo está en pausa" } else { "Tu equipo está listo" }, text, seated, look)
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use serde_json::json;

    use super::super::crew::samples;
    use super::*;

    #[test]
    fn more_room_is_given_only_where_the_budget_ran_out() {
        let crew = samples::team("paused", json!({}));
        let team = crew.team().unwrap();
        assert_eq!(more_budget(team), TeamBudget { team_tokens: Some(1000), member_tokens: None }, "queda sitio: nada cambia");
        assert_eq!((raised(250_000, &TEAM_LIMITS), raised(3_000_000, &TEAM_LIMITS)), (500_000, 6_000_000));
    }

    #[test]
    fn members_are_grouped_by_the_account_they_share() {
        let crew = samples::team("running", json!({}));
        let groups: Vec<Vec<&str>> = by_account(crew.team().unwrap().team.members()).iter().map(|group| group.iter().map(|member| member.id.as_str()).collect()).collect();
        assert_eq!(groups, [vec!["master", "w2"], vec!["w1"]]);
    }
}
