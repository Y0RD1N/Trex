//! Lo que va y viene entre proyectos: las preguntas, encargos y mensajes de un chat a otros y los que recibe. Repartirlos y
//! contestarlos es cosa del servidor; aquí se lee el diario y se enseña. De `src/components/chat/ProjectQuestions.tsx` y
//! `ProjectChanges.tsx`.
use std::collections::BTreeMap;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::format::{format_clock, format_duration, format_tokens};
use trex_engine::chat::state::{ToolItem, UserItem};
use trex_engine::chat::token_usage::{cost_label, UsageTotals};
use trex_engine::json::Fields as _;
use trex_engine::requests::{answer_turn, change_turn, message_turn, project_key, AnswerView, ChangeView, MessageView, ProjectRequest, ProjectRequestKind as Sort, ProjectRequestStatus as State};

use super::thread::Thread;
use crate::clock::now;
use crate::home::Home;
use crate::link::ask_near;
use crate::look::{icon, Look, MONO};
use crate::nav;
use crate::over::say;
use crate::ui::{button, press, u, Kind, Pressable};

/// Cada cuánto se mira el diario, con la ventana en uso y sin él.
const BEAT: Duration = Duration::from_secs(2);
const REST: Duration = Duration::from_secs(10);
/// A partir de aquí una respuesta se pliega: el hilo se sigue leyendo.
const LONG: usize = 1_400;

/// Las peticiones entre proyectos que conoce el servidor. Una lectura para toda la ventana.
pub struct Errands { all: Vec<ProjectRequest>, /** Lo último que contó cada servidor. */ told: BTreeMap<String, Vec<ProjectRequest>> }

struct Kept(Entity<Errands>);
impl Global for Kept {}

impl Errands {
    pub fn of(cx: &mut App) -> Entity<Self> {
        if let Some(kept) = cx.try_global::<Kept>() { return kept.0.clone(); }
        let errands = cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |errands, cx| loop {
                let Ok(pause) = errands.update(cx, |errands: &mut Self, cx| { errands.look(cx); if cx.active_window().is_some() { BEAT } else { REST } }) else { return };
                cx.background_executor().timer(pause).await;
            }).detach();
            Self { all: Vec::new(), told: BTreeMap::new() }
        });
        cx.set_global(Kept(errands.clone()));
        errands
    }

    /// Lee el diario. También se llama tras cambiar algo, para no esperar a la siguiente vuelta.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        for near in nav::home(cx).map(Home::connected).unwrap_or_default() {
            let answer = ask_near(&near, "desk.run", json!({ "command": "project_requests_snapshot", "args": {} }), cx);
            cx.spawn(async move |errands, cx| if let Ok(Ok(all)) = answer.await { let _ = errands.update(cx, |errands, cx| errands.take(near, all, cx)); }).detach();
        }
    }

    fn take(&mut self, near: String, all: Value, cx: &mut Context<Self>) {
        let Ok(all) = serde_json::from_value::<Vec<ProjectRequest>>(all) else { return };
        self.told.insert(near, all);
        let all: Vec<ProjectRequest> = self.told.values().flatten().cloned().collect();
        if self.all != all { self.all = all; cx.notify(); }
    }

    /// Las que ya acabaron, la última primero. Los mensajes no se cuentan: no piden nada.
    pub fn finished(&self) -> Vec<ProjectRequest> {
        let mut all: Vec<&ProjectRequest> = self.all.iter().collect();
        all.sort_by_key(|one| one.updated_at);
        all.into_iter().rev().filter(|one| one.kind != Sort::Message && matches!(one.status, State::Answered | State::Failed | State::Uncertain)).take(30).cloned().collect()
    }

    /// Las que hizo un chat y siguen abiertas.
    pub fn asked(&self, chat: &str) -> Vec<ProjectRequest> { self.all.iter().filter(|one| one.from_session == chat && one.open()).cloned().collect() }

    /// Los encargos que esperan a que este chat quede libre.
    pub fn incoming(&self, chat: &str) -> Vec<ProjectRequest> { self.all.iter().filter(|one| one.kind == Sort::Change && one.status == State::Approved && one.to_session.as_deref() == Some(chat)).cloned().collect() }

    /// Las respuestas para el proyecto de este chat cuyo chat se cerró: las puede recoger cualquiera.
    pub fn orphans(&self, chat: &str, home: &Home) -> Vec<ProjectRequest> {
        let Some(project) = home.chat(chat).and_then(|open| home.project_of(open)) else { return Vec::new() };
        orphans(&self.all, &project.path, |id| home.chat(id).is_some())
    }

    fn find(&self, id: &str) -> Option<&ProjectRequest> { self.all.iter().find(|one| one.id == id) }

    /// El encargo que abrió una herramienta de este chat, si abrió uno.
    fn delegated(&self, chat: &str, tool: &ToolItem) -> Option<&ProjectRequest> {
        let creates = match tool.name.rsplit("__").next()? { "trex_open_chat" => false, "trex_create_project" => true, _ => return None };
        self.all.iter().find(|one| one.from_session == chat && one.key == tool.input.text("key") && if creates { one.create_project } else { one.chat_title.is_some() })
    }
}

fn orphans(all: &[ProjectRequest], project: &str, open: impl Fn(&str) -> bool) -> Vec<ProjectRequest> {
    let project = project_key(project);
    all.iter().filter(|one| project_key(&one.from_project) == project && one.orphan(&open)).cloned().collect()
}

/// Cómo va una petición abierta, en pocas palabras. La que está en marcha cuenta su tiempo.
pub fn progress(one: &ProjectRequest, now: u64) -> String {
    let since = || format_duration(now.saturating_sub(one.started_at.unwrap_or(one.updated_at)));
    let placed = one.to_session.is_some();
    match (one.kind, one.status) {
        (Sort::Message, _) => if placed { "en cola en su chat".into() } else { format!("espera a que abras un chat de {}", one.to_name) },
        (Sort::Change, State::Approved) => if placed { "en cola en su chat" } else if one.chat_title.is_some() { "abriendo chat" } else { "enviado" }.into(),
        (Sort::Change, _) => format!("trabajando · {}", since()),
        (Sort::Ask, State::Running) => format!("contestando · {}", since()),
        (Sort::Ask, _) => "en cola".into(),
    }
}

/// «38 k tokens · US$0,12»: lo nuevo que leyó y escribió.
fn cost(usage: Option<&UsageTotals>) -> Option<String> {
    let usage = usage?;
    let tokens = usage.new_tokens + usage.output_tokens;
    let parts: Vec<String> = (tokens > 0).then(|| format!("{} tokens", format_tokens(tokens))).into_iter().chain(cost_label(usage.cost_usd)).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn change_state(state: State) -> Option<&'static str> {
    Some(match state { State::Approved => "En cola: empieza cuando este chat quede libre", State::Running => "En curso", State::Answered => "Hecho: el informe volvió a quien lo pidió", State::Failed => "Sin terminar", State::Cancelled => "Cancelado por la persona", _ => return None })
}

/// La conversación que contestó, como un chat normal de su proyecto. Si ya está abierta, se va a ella.
fn open_answer(one: &ProjectRequest, cx: &mut App) {
    let (Some(conversation), Some(profile)) = (&one.conversation, &one.answer_profile) else { return };
    let Some(known) = nav::home(cx) else { return };
    if !known.projects.iter().any(|project| project.id == one.to_project_id) { say(format!("«{}» ya no está en trex.", one.to_name), cx); return; }
    if !known.profiles.iter().any(|known| known.id == *profile) { say("La cuenta que contestó ya no existe: no se puede abrir su conversación.", cx); return; }
    let open = known.chats.iter().find(|chat| chat.tab.conversation_id.as_ref() == Some(conversation) && chat.tab.launch.as_ref().and_then(|launch| launch.profile_id.as_ref()) == Some(profile)).map(|chat| chat.id().to_string());
    match open {
        Some(chat) => nav::go(&chat, cx),
        None => nav::create_with(json!({ "project": one.to_project_id, "profile": profile, "conversation": [conversation, one.chat_title.clone().unwrap_or_else(|| format!("Pregunta de {}", one.from_name))] }), cx),
    }
}

/// Va al chat que hace un encargo.
pub fn visit(id: impl Into<SharedString>, session: String, look: Look) -> Pressable { button(id.into(), "Ir al chat", Kind::Ghost, look).on_click(move |_, _, cx| nav::go(&session, cx)) }

// --- En el hilo ------------------------------------------------------------------------------------

impl Thread {
    /// Un turno que no escribió la persona: la respuesta de otro proyecto, un mensaje o un encargo.
    pub(super) fn relayed(&self, user: &UserItem, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, parts): (String, Vec<Div>) = if let Some(answers) = answer_turn(&user.text) {
            let all = answers.iter().all(|answer| answer.kind == Sort::Change);
            (format!("{} {}", if all { "Informe de" } else { "Respuesta de" }, names(answers.iter().map(|answer| &answer.project))), answers.into_iter().enumerate().map(|(at, answer)| self.came_back(user, at, answer, look, cx)).collect())
        } else if let Some(messages) = message_turn(&user.text) {
            (format!("Mensaje de {}", names(messages.iter().map(|message| &message.from))), messages.into_iter().enumerate().map(|(at, MessageView { from, reply, text, .. })| {
                section(at, look).child(head("Mensaje de", &from, user.at, look)).when(reply, |part| part.child(div().text_size(u(11.)).text_color(look.dim).child("En respuesta a tu mensaje"))).child(self.prose.view(SharedString::from(format!("trex-{}-{at}", user.id)), text, self.size, look))
            }).collect())
        } else {
            let ChangeView { id, from, task, acceptance, context } = change_turn(&user.text)?;
            let state = self.errands.read(cx).find(&id).and_then(|one| change_state(one.status));
            let part = section(0, look).child(head("Encargo de", &from, user.at, look)).child(self.prose.view(SharedString::from(format!("trex-{}", user.id)), task, self.size, look))
                .children(acceptance.map(|text| div().flex().items_baseline().gap(u(6.)).text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).child(icon("check", 12.).flex_none()).child(div().min_w_0().child(format!("Hecho cuando: {text}")))))
                .children(context.map(|text| self.told(user, format!("Lo que cuenta {from}"), look, cx, |thread| thread.prose.view(SharedString::from(format!("trex-contexto-{}", user.id)), text, thread.size, look).into_any_element())))
                .children(state.map(|state| div().text_size(u(11.)).text_color(look.dim).child(state)));
            (format!("Encargo de {from}"), vec![part])
        };
        Some(div().id(SharedString::from(format!("relevo-{}", user.id))).role(Role::Group).aria_label(title).my(u(12.)).flex().flex_col().gap(u(12.)).children(parts).into_any_element())
    }

    fn came_back(&self, user: &UserItem, at: usize, answer: AnswerView, look: Look, cx: &mut Context<Self>) -> Div {
        let AnswerView { id, kind, project, question, ok, answer, files, diff_stat } = answer;
        let one = self.errands.read(cx).find(&id).cloned();
        let change = kind == Sort::Change;
        let who = match (change, ok) { (true, true) => "Informe de", (true, false) => "Encargo sin terminar en", (false, true) => "Respuesta de", (false, false) => "Sin respuesta de" };
        let name = one.as_ref().and_then(|one| one.chat_title.clone()).unwrap_or_else(|| project.clone());
        let key = SharedString::from(format!("respuesta-larga-{}-{at}", user.id));
        let (long, open) = (ok && answer.encode_utf16().count() > LONG, self.is_open(&key));
        let body = if ok { self.prose.view(SharedString::from(format!("trex-{}-{at}", user.id)), answer, self.size, look) } else { div().text_color(look.muted).line_height(relative(1.65)).child(answer) };
        let row = self.row_of(&user.id);
        // Una pregunta se abre como un chat nuevo con su conversación; un encargo se hizo en un chat que ya existe.
        let opens = one.as_ref().filter(|one| (!change || one.chat_title.is_some()) && one.conversation.is_some() && one.answer_profile.is_some()).cloned();
        let shows = one.as_ref().filter(|_| change && opens.is_none()).and_then(|one| one.to_session.clone());
        let link = |id: String, label: String| press(SharedString::from(id), label.clone(), look).gap(u(4.)).rounded(u(6.)).text_color(look.muted).hover(move |link| link.text_color(look.text)).child(icon("external", 12.)).child(div().underline().child(label));
        let mut foot: Vec<AnyElement> = one.as_ref().and_then(ProjectRequest::duration).map(|took| format!("Tardó {}", format_duration(took))).into_iter().chain(cost(one.as_ref().and_then(|one| one.usage.as_ref()))).map(|text| div().child(text).into_any_element()).collect();
        foot.extend(opens.map(|one| link(format!("abrir-respuesta-{id}"), "Abrir la conversación".into()).on_click(move |_, _, cx| open_answer(&one, cx)).into_any_element()));
        foot.extend(shows.map(|chat| link(format!("ver-encargo-{id}"), format!("Ir al chat de {project}")).on_click(move |_, _, cx| nav::go(&chat, cx)).into_any_element()));
        section(at, look).child(head(who, &name, user.at, look))
            .child(div().flex().items_center().gap(u(6.)).text_size(u(11.)).text_color(look.dim).child(icon("question", 12.).flex_none()).child(div().min_w_0().truncate().child(question.replace('\n', " "))))
            .child(if long && !open { body.max_h(u(self.size * 18.)).overflow_hidden() } else { body })
            .when(long, |part| part.child(div().flex().child(button(key.clone(), if open { "Plegar la respuesta" } else { "Ver toda la respuesta" }, Kind::Ghost, look).aria_expanded(open).on_click(self.toggler(key, row, cx)))))
            .when(change && !files.is_empty(), |part| part.child(self.told(user, if files.len() == 1 { "1 archivo editado".into() } else { format!("{} archivos editados", files.len()) }, look, cx, |_| div().flex().flex_col().gap(u(4.)).font_family(MONO).text_size(u(11.)).text_color(look.muted)
                .children(files.into_iter().map(|file| div().truncate().child(file))).children(diff_stat.map(|stat| div().px(u(10.)).py(u(8.)).rounded(u(12.)).bg(look.inset).child(stat))).into_any_element())))
            .when(!foot.is_empty(), |part| part.child(div().flex().flex_wrap().items_center().gap_x(u(12.)).gap_y(u(4.)).text_size(u(11.)).text_color(look.dim).children(foot)))
    }

    fn row_of(&self, item: &str) -> usize { self.rows.iter().position(|row| row.key.as_ref() == item).unwrap_or(0) }

    /// Un detalle plegado dentro de una tarjeta.
    fn told(&self, user: &UserItem, label: String, look: Look, cx: &mut Context<Self>, content: impl FnOnce(&Self) -> AnyElement) -> Div {
        let key = SharedString::from(format!("{label}-{}", user.id));
        let open = self.is_open(&key);
        let more = open.then(|| content(self));
        div().flex().flex_col().items_start().gap(u(6.)).child(press(key.clone(), label.clone(), look).aria_expanded(open).gap(u(6.)).rounded(u(8.)).text_size(u(12.)).text_color(look.muted).hover(move |head| head.text_color(look.text)).child(crate::ui::chevron(open, 11., look.dim)).child(label).on_click(self.toggler(key, self.row_of(&user.id), cx)))
            .children(more.map(|more| div().w_full().child(more)))
    }

    /// El encargo que abrió una herramienta, en vez de su fila.
    pub(super) fn errand(&self, tool: &ToolItem, look: Look, cx: &App) -> Option<AnyElement> {
        let one = self.errands.read(cx).delegated(&self.chat.read(cx).id, tool)?;
        let state = if one.open() { progress(one, now()) } else { match one.status { State::Answered => "Completado", State::Cancelled => "Cancelado", _ => "Encargo pendiente de revisión" }.into() };
        let small = |text: String| div().text_size(u(11.)).text_color(look.dim).child(text);
        Some(div().id(SharedString::from(format!("encargo-{}", tool.id))).role(Role::Group).aria_label("Chat encargado").my(u(12.)).flex().flex_col().gap(u(4.))
            .child(div().flex().items_center().gap(u(8.)).child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(one.chat_title.clone().unwrap_or_else(|| one.to_name.clone()))).child(small(state).flex_1().font_family(MONO))
                .children(one.to_session.clone().map(|chat| visit(format!("ir-al-encargo-{}", tool.id), chat, look))))
            .child(div().line_height(relative(1.6)).child(one.question.clone())).when(one.create_project, |card| card.child(small(one.to_project.clone()))).when(one.isolated, |card| card.child(small("Rama aislada".into()))).into_any_element())
    }
}

fn names<'a>(all: impl Iterator<Item = &'a String>) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for name in all { if !seen.contains(&name.as_str()) { seen.push(name); } }
    seen.join(", ")
}

/// La tarjeta va en la banda del hilo, sin marco: si hay varias, una raya las separa.
fn section(at: usize, look: Look) -> Div { div().min_w_0().flex().flex_col().gap(u(6.)).when(at > 0, |part| part.pt(u(12.)).border_t_1().border_color(look.subtle)) }

fn head(what: &str, who: &str, at: Option<u64>, look: Look) -> Div {
    div().flex().items_center().gap(u(8.)).min_h(u(20.)).font_family(MONO).text_size(u(11.)).child(icon("folder", 13.).flex_none().text_color(look.muted)).child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(format!("{what} {who}")))
        .children(at.map(|at| div().flex_none().text_color(look.dim).child(format!("· {}", format_clock(at)))))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn one(change: Value) -> ProjectRequest {
        let mut base = json!({ "id": "q-1", "key": "a", "fromProject": "C:\\web", "fromName": "web", "fromSession": "t-1", "toProjectId": "p2", "toProject": "C:/api", "toName": "api", "question": "¿Qué puerto?", "status": "queued", "createdAt": 1, "updatedAt": 1_000 });
        base.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn an_open_request_says_where_it_is() {
        let said = |change| progress(&one(change), 61_000);
        assert_eq!(said(json!({})), "en cola");
        assert_eq!(said(json!({ "status": "running", "startedAt": 1_000 })), format!("contestando · {}", format_duration(60_000)));
        assert_eq!(said(json!({ "kind": "message", "status": "approved" })), "espera a que abras un chat de api");
        assert_eq!(said(json!({ "kind": "change", "status": "approved", "chatTitle": "Rotar claves" })), "abriendo chat");
        assert_eq!(said(json!({ "kind": "change", "status": "approved", "toSession": "t-9" })), "en cola en su chat");
        assert_eq!(said(json!({ "kind": "change", "status": "running" })), format!("trabajando · {}", format_duration(60_000)), "sin hora de inicio vale la última");
    }

    #[test]
    fn an_answer_is_orphaned_only_when_its_chat_is_gone() {
        let all = [one(json!({ "status": "answered" })), one(json!({ "id": "q-2", "fromSession": "t-2", "status": "failed" })), one(json!({ "id": "q-3", "fromSession": "t-2", "status": "answered", "delivered": true })), one(json!({ "id": "q-4", "fromSession": "t-2" }))];
        let left: Vec<String> = orphans(&all, "c:/WEB/", |id| id == "t-1").into_iter().map(|one| one.id).collect();
        assert_eq!(left, ["q-2"]);
        assert!(orphans(&all, "c:/otra", |_| false).is_empty());
    }

    #[test]
    fn the_cost_counts_only_what_was_new() {
        assert_eq!(cost(None), None);
        assert_eq!(cost(Some(&UsageTotals::default())), None);
        assert_eq!(cost(Some(&UsageTotals { new_tokens: 900, output_tokens: 100, cache_read_tokens: 5_000_000, ..UsageTotals::default() })), Some(format!("{} tokens", format_tokens(1_000))));
    }
}
