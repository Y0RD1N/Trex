//! Recuperar una conversación: las que guarda un perfil de este proyecto, para seguir donde se quedó. De
//! `src/components/RecoverConversations.tsx`. Las busca el servidor, que es quien tiene las carpetas de cada cuenta.
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::format::{format_date_time, get_time_format};
use trex_protocol::PastChat;

use crate::home::{emblem, product};
use crate::link::ask;
use crate::look::{icon, Look};
use crate::nav;
use crate::over::{self, Sheet};
use crate::shelf::{fold, usual_profile};
use crate::ui::{button, field, off, press, select, u, Choice, Kind};

pub struct Recover {
    project: String,
    name: String,
    profile: String,
    search: Entity<InputState>,
    /// Las del perfil elegido, o por qué no se pueden saber. `None` mientras se buscan.
    found: Option<Result<Vec<PastChat>, SharedString>>,
    asking: Option<Task<()>>,
    scroll: UniformListScrollHandle,
}

pub fn open(project: &str, window: &mut Window, cx: &mut App) {
    let Some(home) = nav::home(cx) else { return };
    let Some(name) = home.projects.iter().find(|known| known.id == project).map(|project| project.name.clone()) else { return };
    let Some(profile) = usual_profile(home, project).or_else(|| home.agents_of(project).next().map(|profile| profile.id.as_str())).map(String::from) else { over::say("No hay ningún asistente configurado. Añade uno en Ajustes › Asistentes.", cx); return };
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("Nombre de la conversación…"));
    let first = search.focus_handle(cx);
    let project = project.to_string();
    let view = cx.new(|cx| {
        cx.subscribe(&search, |recover: &mut Recover, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { recover.scroll.scroll_to_item(0, ScrollStrategy::Top); cx.notify(); }).detach();
        let mut recover = Recover { project, name, profile, search, found: None, asking: None, scroll: UniformListScrollHandle::new() };
        recover.seek(cx);
        recover
    });
    over::open(Sheet::titled("Recuperar conversación", 640.), view, Some(first), cx);
}

impl Recover {
    fn seek(&mut self, cx: &mut Context<Self>) {
        self.found = None;
        let answer = ask("chat.past", json!({ "project": self.project, "profile": self.profile }), cx);
        self.asking = Some(cx.spawn(async move |recover, cx| {
            let found = match answer.await { Ok(Ok(list)) => serde_json::from_value(list).map_err(|error| error.to_string().into()), Ok(Err(why)) => Err(why.into()), Err(_) => return };
            let _ = recover.update(cx, |recover, cx| { recover.found = Some(found); cx.notify(); });
        }));
        cx.notify();
    }

    /// El chat que ya sigue esa conversación.
    fn opened(&self, conversation: &str, cx: &App) -> Option<String> {
        let home = nav::home(cx)?;
        home.chats.iter().find(|chat| chat.tab.launch.as_ref().and_then(|launch| launch.profile_id.as_deref()) == Some(&self.profile) && chat.tab.conversation_id.as_deref() == Some(conversation)).map(|chat| chat.id().to_string())
    }

    fn resume(&mut self, one: &PastChat, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.opened(&one.id, cx) { over::then(window, cx, move |_, cx| nav::go(&chat, cx)); return; }
        let wanted = json!({ "project": self.project, "profile": self.profile, "conversation": [one.id, one.title] });
        over::then(window, cx, move |_, cx| nav::create_with(wanted, cx));
    }

    fn rows(&mut self, range: std::ops::Range<usize>, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(provider) = nav::home(cx).and_then(|home| home.profiles.iter().find(|profile| profile.id == self.profile)).map(|profile| profile.provider) else { return Vec::new() };
        let shown: Vec<PastChat> = self.shown(cx).into_iter().skip(range.start).take(range.len()).cloned().collect();
        shown.into_iter().map(|one| {
            let act = if self.opened(&one.id, cx).is_some() { "Ya abierto" } else { "Continuar" };
            let when = format!("{} · {}", format_date_time(one.updated_at.max(0.) as u64, get_time_format()), one.id.chars().take(8).collect::<String>());
            div().w_full().h(u(ROW)).pb(u(6.)).child(press(SharedString::from(format!("retomar-{}", one.id)), format!("{}, {when}. {act}", one.title), look).size_full().px(u(12.)).gap(u(12.)).rounded(u(10.)).hover(move |row| row.bg(look.hover))
                .child(icon(emblem(provider), 16.).text_color(look.muted))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).child(div().truncate().text_size(u(13.)).font_weight(FontWeight::MEDIUM).child(one.title.clone())).child(div().truncate().text_size(u(11.)).text_color(look.muted).child(when)))
                .child(div().flex_none().flex().items_center().gap(u(6.)).text_size(u(11.)).text_color(look.accent_strong).child(act).child(icon("arrow-right", 16.)))
                .on_click(cx.listener(move |recover, _, window, cx| recover.resume(&one, window, cx)))).into_any_element()
        }).collect()
    }

    fn shown(&self, cx: &App) -> Vec<&PastChat> {
        let sought = fold(self.search.read(cx).value().trim());
        match &self.found { Some(Ok(list)) => list.iter().filter(|one| fold(&one.title).contains(&sought)).collect(), _ => Vec::new() }
    }
}

const ROW: f32 = 62.;

impl Render for Recover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (choices, provider) = nav::home(cx).map(|home| (home.agents_of(&self.project).map(|profile| Choice::new(profile.id.clone(), profile.name.clone()).mark(emblem(profile.provider))).collect::<Vec<_>>(),
            home.profiles.iter().find(|profile| profile.id == self.profile).map(|profile| product(profile.provider)))).unwrap_or_default();
        let count = self.shown(cx).len();
        let label = |text: &'static str| div().text_size(u(12.)).text_color(look.muted).child(text);
        let me = cx.entity();
        let said = |text: SharedString| div().id("sin-conversaciones").role(Role::Status).flex_1().px(u(8.)).py(u(28.)).flex().justify_center().text_center().text_size(u(13.)).line_height(relative(1.6)).text_color(look.muted).child(text).into_any_element();
        let looking = self.found.is_none();
        let body = match &self.found {
            None => said("Buscando conversaciones…".into()),
            Some(Err(why)) => said(why.clone()),
            Some(Ok(_)) if count == 0 => said(format!("No hay conversaciones guardadas para este proyecto y perfil{}.", if self.search.read(cx).value().trim().is_empty() { "" } else { " con ese nombre" }).into()),
            Some(Ok(_)) => uniform_list("conversaciones", count, cx.processor(move |recover: &mut Self, range, _, cx| recover.rows(range, look, cx))).track_scroll(&self.scroll).flex_1().into_any_element(),
        };
        // La lista ocupa lo que haya, hasta lo que pide la ventana.
        let tall = (window.viewport_size().height / window.rem_size() * crate::ui::BASE * 0.88 - 260.).clamp(120., 420.);
        div().w_full().flex().flex_col()
            .child(div().flex_none().flex().gap(u(12.)).px(u(20.)).pt(u(18.))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(8.)).child(label("Perfil")).child(select("perfil-recuperar", "Perfil para recuperar conversación", choices, &self.profile, 0., look, move |id, _, cx| me.update(cx, |recover, cx| if recover.profile != id.as_ref() { recover.profile = id.to_string(); recover.seek(cx); }))))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(8.)).child(label("Buscar")).child(field(&self.search, "Buscar conversaciones", look, window, cx).h(u(38.)))))
            .child(div().flex_none().px(u(20.)).pt(u(12.)).pb(u(10.)).text_size(u(12.)).text_color(look.muted).child(format!("Historial de {} en este proyecto.", provider.unwrap_or("este perfil"))))
            .child(div().h(u(tall)).px(u(12.)).flex().flex_col().child(body))
            .child(div().flex_none().flex().items_center().justify_between().gap(u(12.)).px(u(20.)).py(u(12.)).border_t_1().border_color(look.border).bg(look.surface).rounded_b(u(21.))
                .child(div().min_w_0().truncate().text_size(u(12.)).text_color(look.muted).child(format!("{} · historial local de este perfil", self.name)))
                .child(off(button("actualizar", "Actualizar", Kind::Ghost, look), looking).when(!looking, |button| button.on_click(cx.listener(|recover, _, _, cx| recover.seek(cx))))))
    }
}
