//! Lo que pide atención, lo hablado y lo entregado: la bandeja, la búsqueda en las conversaciones y los archivos de un proyecto. De
//! `src/components/ChatWorkspaceDialog.tsx`. Busca el servidor, que apunta cada respuesta al terminar.
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::requests::{ProjectRequest, ProjectRequestStatus as State};
use trex_protocol::{Found, SessionStatus};

use crate::home::Home;
use crate::link::{ask, ask_near};
use crate::look::{icon, Look};
use crate::nav;
use crate::over::{self, Sheet};
use crate::reader;
use crate::shell;
use crate::talk::errands::Errands;
use crate::ui::{button, field, off, press, select, u, Choice, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section { Attention, Search, Files }

impl Section {
    fn label(self) -> &'static str { match self { Section::Attention => "Atención", Section::Search => "Buscar conversaciones", Section::Files => "Entregables" } }
}

pub struct Inbox {
    section: Section,
    project: String,
    query: Entity<InputState>,
    /// Lo último que se mandó buscar.
    sought: String,
    /// Lo encontrado, o por qué no se puede saber. `None` mientras se busca.
    found: Option<Result<Vec<Found>, SharedString>>,
    asking: Option<Task<()>>,
    errands: Entity<Errands>,
}

pub fn open(section: Section, window: &mut Window, cx: &mut App) {
    let Some(home) = nav::home(cx) else { return };
    let Some(project) = nav::here(cx).or_else(|| home.projects.first().map(|project| project.id.clone())) else { return };
    let query = cx.new(|cx| InputState::new(window, cx).placeholder("Texto o ruta de archivo"));
    let errands = Errands::of(cx);
    let view = cx.new(|cx| {
        cx.subscribe(&query, |inbox: &mut Inbox, query, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => { inbox.sought = query.read(cx).value().trim().to_string(); inbox.look_up(cx); }
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        cx.observe(&errands, |_, _, cx| cx.notify()).detach();
        if let Some(home) = nav::whole(cx) { cx.observe(&home, |_, _, cx| cx.notify()).detach(); }
        let mut inbox = Inbox { section, project, query: query.clone(), sought: String::new(), found: Some(Ok(Vec::new())), asking: None, errands };
        inbox.look_up(cx);
        inbox
    });
    over::open(Sheet::titled(section.label(), 680.), view, (section == Section::Search).then(|| query.focus_handle(cx)), cx);
}

/// Lo de todos, con lo de este equipo delante. Que falle uno solo se dice si los demás no encontraron nada.
fn gather(heard: Vec<Result<Vec<Found>, SharedString>>) -> Result<Vec<Found>, SharedString> {
    let (found, failed): (Vec<_>, Vec<_>) = heard.into_iter().partition(Result::is_ok);
    let all: Vec<Found> = found.into_iter().flatten().flatten().collect();
    if let Some(why) = failed.into_iter().find_map(Result::err).filter(|_| all.is_empty()) { return Err(why); }
    Ok(all)
}

impl Inbox {
    fn turn(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        over::retitle(section.label(), cx);
        if section == Section::Search { let query = self.query.focus_handle(cx); window.focus(&query, cx); }
        self.look_up(cx);
    }

    fn look_up(&mut self, cx: &mut Context<Self>) {
        let answers = match self.section {
            // Cada servidor busca en lo suyo.
            Section::Search if self.sought.chars().count() >= 2 => nav::home(cx).map(Home::connected).unwrap_or_default().iter().map(|near| ask_near(near, "chat.find", json!({ "query": self.sought }), cx)).collect(),
            Section::Files => vec![ask("chat.files", json!({ "project": self.project }), cx)],
            _ => { (self.asking, self.found) = (None, Some(Ok(Vec::new()))); cx.notify(); return; }
        };
        self.found = None;
        self.asking = Some(cx.spawn(async move |inbox, cx| {
            let mut heard = Vec::new();
            for answer in answers { match answer.await { Ok(Ok(list)) => heard.push(serde_json::from_value(list).map_err(|error| error.to_string().into())), Ok(Err(why)) => heard.push(Err(why.into())), Err(_) => {} } }
            if heard.is_empty() { return; }
            let found = gather(heard);
            let _ = inbox.update(cx, |inbox, cx| { inbox.found = Some(found); cx.notify(); });
        }));
        cx.notify();
    }

    fn attention(&self, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(home) = nav::home(cx) else { return Vec::new() };
        let go = |id: SharedString, chat: String| action(id, "Ir al chat", look).on_click(move |_, window, cx| { let chat = chat.clone(); over::then(window, cx, move |_, cx| nav::go(&chat, cx)); });
        let heading = |text: &'static str| div().pt(u(8.)).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(text).into_any_element();
        let none = |text: &'static str| div().py(u(8.)).text_color(look.muted).child(text).into_any_element();
        let waiting: Vec<AnyElement> = home.chats.iter().filter(|chat| chat.status == SessionStatus::Needs).map(|chat| {
            let project = home.projects.iter().find(|project| project.id == chat.tab.project_id).map(|project| project.name.as_str()).unwrap_or_default();
            let why = match chat.waits.as_deref() { Some("permission") => "Permiso pendiente", Some("question") => "Pregunta pendiente", Some("plan") => "Plan para revisar", _ => "Requiere tu intervención" };
            row(look).child(told(chat.title.clone().into(), format!("{project} · {why}"), look)).child(go(format!("espera-{}", chat.id()).into(), chat.id().into())).into_any_element()
        }).collect();
        let done: Vec<AnyElement> = self.errands.read(cx).finished().iter().map(|one| {
            let chat = [Some(&one.from_session), one.to_session.as_ref()].into_iter().flatten().find(|id| home.chat(id).is_some()).cloned();
            row(look).child(told(one.chat_title.clone().unwrap_or_else(|| one.question.clone()).into(), format!("{} · {}", one.to_name, ending(one)), look)
                    .children(one.report.as_ref().map(|report| div().mt(u(4.)).child(report.chars().take(220).collect::<String>()))))
                .children(chat.map(|chat| go(format!("peticion-{}", one.id).into(), chat))).into_any_element()
        }).collect();
        let mut all = vec![heading("Esperan tu intervención")];
        if waiting.is_empty() { all.push(none("No hay chats esperando.")); } else { all.extend(waiting); }
        all.push(heading("Peticiones terminadas"));
        if done.is_empty() { all.push(none("Sin peticiones terminadas.")); } else { all.extend(done); }
        all
    }

    fn matches(&self, look: Look, cx: &App) -> Vec<AnyElement> {
        let said = |text: SharedString, role: Role| vec![div().id("estado").role(role).aria_label(text.clone()).py(u(8.)).text_color(look.muted).child(text).into_any_element()];
        let found = match &self.found {
            None => return said(if self.section == Section::Search { "Buscando en los chats…" } else { "Cargando entregables…" }.into(), Role::Status),
            Some(Err(why)) => return said(why.clone(), Role::Alert),
            Some(Ok(found)) if found.is_empty() => return said(match self.section { Section::Files => "Aún no hay archivos compartidos.", _ if self.sought.chars().count() < 2 => "Escribe un texto o una ruta para buscar.", _ => "Sin coincidencias." }.into(), Role::Status),
            Some(Ok(found)) => found,
        };
        found.iter().enumerate().map(|(at, one)| {
            let server = nav::home(cx).and_then(|home| home.far_of(&one.location.project_id)).map(|far| format!("{} · ", far.name)).unwrap_or_default();
            let place = format!("{server}{} · {}", one.location.project_name, one.location.title);
            let what = match one.file.clone().filter(|file| !file.capture) {
                Some(file) => {
                    let (path, cwd) = (file.path.clone(), one.location.cwd.clone());
                    div().flex_1().min_w_0().flex().flex_col().items_start().child(press(SharedString::from(format!("archivo-{at}")), format!("Abrir {}", file.label), look).max_w_full().gap(u(6.)).rounded(u(4.)).text_color(look.accent_strong).hover(|link| link.underline())
                        .child(icon("file", 14.)).child(div().min_w_0().truncate().child(file.label.clone())).on_click(move |_, _, cx| { let name = path.rsplit(['/', '\\']).next().unwrap_or(&path); reader::show(&path, name, &cwd, cx); }))
                        .child(div().text_size(u(12.)).text_color(look.muted).child(place))
                }
                None => told(one.snippet.clone().into(), place, look),
            };
            let one = one.clone();
            row(look).child(what).child(action(SharedString::from(format!("mensaje-{at}")), "Ir al mensaje", look).on_click(move |_, window, cx| { let one = one.clone(); over::then(window, cx, move |window, cx| shell::jump(one, window, cx)); })).into_any_element()
        }).collect()
    }
}

/// Cómo acabó una petición a otro proyecto.
fn ending(one: &ProjectRequest) -> &'static str { match one.status { State::Answered => "Completada", State::Uncertain => "Requiere revisión", _ => "Interrumpida" } }

fn row(look: Look) -> Div { div().flex().items_start().gap(u(8.)).px(u(4.)).py(u(12.)).border_b_1().border_color(look.border) }
fn told(title: SharedString, detail: String, look: Look) -> Div {
    div().flex_1().min_w_0().flex().flex_col().child(div().font_weight(FontWeight::BOLD).child(title)).child(div().text_size(u(12.)).text_color(look.muted).child(detail))
}
fn action(id: SharedString, label: &'static str, look: Look) -> crate::ui::Pressable { button(id, label, Kind::Ghost, look).text_color(look.accent_strong) }

impl Render for Inbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let tabs = [Section::Attention, Section::Search, Section::Files].map(|section| {
            let on = section == self.section;
            press(section.label(), section.label(), look).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).h(u(28.)).px(u(10.)).rounded(u(10.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM)
                .map(|tab| if on { tab.bg(look.selected).text_color(look.text) } else { tab.text_color(look.muted).hover(move |tab| tab.bg(look.hover).text_color(look.text)) }).child(section.label())
                .on_click(cx.listener(move |inbox, _, window, cx| inbox.turn(section, window, cx)))
        });
        let pick = match self.section {
            Section::Attention => None,
            Section::Search => {
                let ready = self.query.read(cx).value().trim().chars().count() >= 2;
                Some(div().flex().items_center().gap(u(8.)).child(field(&self.query, "Buscar en mensajes", look, window, cx).flex_1())
                    .child(off(button("buscar", "Buscar", Kind::Plain, look), !ready).when(ready, |button| button.on_click(cx.listener(|inbox, _, _, cx| { inbox.sought = inbox.query.read(cx).value().trim().to_string(); inbox.look_up(cx); })))))
            }
            Section::Files => {
                let choices = nav::home(cx).map(|home| home.projects.iter().map(|project| { let choice = Choice::new(project.id.clone(), project.name.clone()); match home.far_of(&project.id) { Some(far) => choice.group(far.name.clone()), None => choice } }).collect()).unwrap_or_default();
                let me = cx.weak_entity();
                Some(div().flex().items_center().gap(u(8.)).child(div().text_color(look.muted).child("Proyecto")).child(select("proyecto-entregables", "Proyecto", choices, &self.project, 260., look, move |id, _, cx| { let _ = me.update(cx, |inbox, cx| { inbox.project = id.to_string(); inbox.look_up(cx); }); })))
            }
        };
        let list = if self.section == Section::Attention { self.attention(look, cx) } else { self.matches(look, cx) };
        div().flex().flex_col().min_h_0().gap(u(12.)).pt(u(12.)).text_size(u(13.)).line_height(relative(1.5))
            .child(div().id("secciones").role(Role::Navigation).aria_label("Espacio de conversaciones").flex_none().flex().flex_wrap().gap(u(8.)).px(u(16.)).children(tabs))
            .children(pick.map(|pick| pick.flex_none().px(u(16.))))
            .child(div().id("lista").min_h(u(120.)).max_h(u(512.)).overflow_y_scroll().px(u(16.)).pb(u(16.)).children(list))
    }
}

/// Dónde está en el hilo lo que se encontró: el mismo mensaje o, si la conversación se volvió a cargar y cambió de nombre, el que dice lo mismo.
pub fn target(found: &Found, items: &[trex_engine::chat::state::ChatItem]) -> Option<String> {
    use trex_engine::chat::state::ChatItem;
    if items.iter().any(|item| item.id() == found.item_id) { return Some(found.item_id.clone()); }
    let sought = match &found.file {
        Some(file) if file.capture => return None,
        Some(file) => file.path.rsplit(['/', '\\']).next().unwrap_or(&file.path).to_lowercase(),
        None => found.snippet.trim_start_matches('…').trim().chars().take(45).collect::<String>().to_lowercase(),
    };
    if sought.is_empty() { return None; }
    items.iter().find(|item| match item {
        ChatItem::User(user) => found.role == "user" && user.text.to_lowercase().contains(&sought),
        ChatItem::Text(text) => found.role != "user" && text.text.to_lowercase().contains(&sought),
        _ => false,
    }).map(|item| item.id().to_string())
}

/// Lo que se pide para volver a abrir la conversación de lo encontrado.
pub fn reopening(found: &Found) -> Value { json!({ "project": found.location.project_id, "profile": found.location.profile_id, "conversation": [found.location.conversation_id, found.location.title] }) }

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use serde_json::json;

    use super::*;

    #[test]
    fn what_each_server_finds_is_seen_together() {
        let one = |id: &str| serde_json::from_value::<Found>(json!({ "location": { "projectId": "p", "projectName": "P", "profileId": "", "conversationId": "c", "title": "T" }, "itemId": id, "role": "text", "snippet": "" })).unwrap();
        let ids = |found: Result<Vec<Found>, SharedString>| found.map(|found| found.into_iter().map(|one| one.item_id).collect::<Vec<_>>());
        assert_eq!(ids(gather(vec![Ok(vec![one("1")]), Ok(vec![one("2")])])).unwrap(), ["1", "2"]);
        assert_eq!(ids(gather(vec![Ok(vec![one("1")]), Err("cortado".into())])).unwrap(), ["1"], "uno que falla no tapa lo de los demás");
        assert_eq!(ids(gather(vec![Ok(Vec::new()), Err("cortado".into())])).unwrap_err(), "cortado");
        assert!(ids(gather(vec![Ok(Vec::new())])).unwrap().is_empty());
    }
}
