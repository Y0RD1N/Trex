//! Los chats del equipo, agrupados por proyecto como en su barra lateral.
use std::cmp::Reverse;
use std::collections::HashSet;
use std::rc::Rc;

use gloo_timers::callback::Interval;
use trex_engine::chat::format::compare_text;
use trex_engine::chat::remote::{NeedKind, RemoteProject, RemoteSession, RemoteStatus};
use yew::platform::spawn_local;
use yew::prelude::*;

use crate::art;
use crate::chat::Desk;
use crate::client::{icon, known_icon, Action, Client};
use crate::page;

/// La hora, que avanza sola cada `every` milisegundos.
#[hook]
pub fn use_now(every: u32) -> u64 {
    let now = use_state(page::now);
    { let now = now.clone(); use_effect_with(every, move |every| { let clock = Interval::new(*every, move || now.set(page::now())); move || drop(clock) }); }
    *now
}

/// «hace» cuánto, en lo justo.
pub fn time_ago(at: u64, now: u64) -> String {
    if at == 0 { return String::new(); }
    let round = |value: u64, by: u64| (value + by / 2) / by;
    let seconds = round(now.saturating_sub(at), 1000);
    if seconds < 45 { return "ahora".into(); }
    let minutes = round(seconds, 60);
    if minutes < 60 { return format!("{minutes} min"); }
    let hours = round(minutes, 60);
    if hours < 24 { return format!("{hours} h"); }
    match round(hours, 24) { 1 => "ayer".into(), days => format!("{days} d") }
}

#[derive(Properties, PartialEq)]
pub struct IconProps { pub id: AttrValue, pub size: u32 }

/// El logo de un proyecto; sin logo, la carpeta con sus estratos.
#[component]
pub fn ProjectIcon(IconProps { id, size }: &IconProps) -> Html {
    let found = use_state(|| None::<(AttrValue, Option<String>)>);
    { let found = found.clone(); use_effect_with(id.clone(), move |id| {
        if known_icon(id).is_none() { let id = id.clone(); spawn_local(async move { let url = icon(&id).await; found.set(Some((id, url))); }); }
    }); }
    let url = known_icon(id).flatten().or_else(|| found.as_ref().filter(|(of, _)| of == id).and_then(|(_, url)| url.clone()));
    let side = size.to_string();
    html! {
        <span class="r-picon" style={format!("width:{size}px;height:{size}px")} aria-hidden="true">
            if let Some(url) = url { <img src={url} alt="" width={side.clone()} height={side} draggable="false" /> } else { { art::folder(id, *size) } }
        </span>
    }
}

struct Group<'a> { project: &'a RemoteProject, sessions: Vec<&'a RemoteSession> }

fn groups(sessions: &[RemoteSession], only_waiting: bool) -> Vec<Group<'_>> {
    let mut groups: Vec<Group> = Vec::new();
    for session in sessions.iter().filter(|session| !only_waiting || session.status == RemoteStatus::Needs) {
        match groups.iter_mut().find(|group| group.project.id == session.project.id) { Some(group) => group.sessions.push(session), None => groups.push(Group { project: &session.project, sessions: vec![session] }) }
    }
    let order = |status| match status { RemoteStatus::Needs => 0, RemoteStatus::Working => 1, RemoteStatus::Idle => 2, RemoteStatus::Exited => 3 };
    for group in &mut groups { group.sessions.sort_by_key(|session| (order(session.status), Reverse(session.updated_at))); }
    groups.sort_by(|a, b| a.project.order.cmp(&b.project.order).then_with(|| compare_text(&a.project.name, &b.project.name)));
    groups
}

pub fn waiting(sessions: &[RemoteSession]) -> usize { sessions.iter().filter(|session| session.status == RemoteStatus::Needs).count() }

#[derive(Properties, PartialEq)]
pub struct ListProps {
    pub sessions: Rc<Vec<RemoteSession>>, pub only_waiting: bool,
    /// Los proyectos desplegados. Al abrir la app todos empiezan plegados, como en el equipo.
    pub expanded: Rc<HashSet<String>>,
    pub toggle: Callback<String>, pub show_waiting: Callback<MouseEvent>, pub open: Callback<String>, pub client: Client, pub toast: Callback<String>,
}

#[component]
pub fn SessionList(props: &ListProps) -> Html {
    let ListProps { sessions, only_waiting, expanded, toggle, show_waiting, open, client, toast } = props;
    let now = use_now(30_000);
    let groups = groups(sessions, *only_waiting);
    let (waiting, working) = (waiting(sessions), sessions.iter().filter(|session| session.status == RemoteStatus::Working).count());
    html! {
        <div class="r-scroll">
            <div class="r-rule r-sec"><span>{ if *only_waiting { "Te esperan" } else { "Proyectos" } }</span><span class="r-n">{ groups.len() }</span></div>
            if !only_waiting && waiting + working > 0 {
                <p class="r-summary">
                    if waiting > 0 { <button type="button" class="is-warn" onclick={show_waiting.clone()}>{ art::icon(art::ALERT, 13) }{ format!("{waiting} {}", if waiting == 1 { "te espera" } else { "te esperan" }) }{ art::bold(art::CHEVRON, 12, 2.) }</button> }
                    if working > 0 { <span>{ art::loader(12) }{ format!("{working} trabajando") }</span> }
                </p>
            }
            if groups.is_empty() { <div class="r-empty">{ if *only_waiting { "Nada te espera ahora mismo." } else { "No hay sesiones de chat abiertas en el PC." } }</div> }
            { for groups.iter().map(|Group { project, sessions }| {
                // Plegado solo queda la cabecera con su estado: el triángulo te espera, el zarpazo trabaja.
                let unfolded = *only_waiting || expanded.contains(&project.id);
                let needs = sessions.iter().filter(|session| session.status == RemoteStatus::Needs).count();
                let busy = sessions.iter().any(|session| session.status == RemoteStatus::Working);
                let fold = { let id = project.id.clone(); toggle.reform(move |_| id.clone()) };
                html! {
                    <section key={project.id.clone()} class="r-project">
                        <button type="button" class="r-project-head" aria-expanded={unfolded.to_string()} disabled={*only_waiting} onclick={fold}>
                            if !only_waiting { <span class={classes!("r-chev", unfolded.then_some("is-open"))} aria-hidden="true">{ art::bold(art::CHEVRON, 14, 2.) }</span> }
                            <ProjectIcon id={project.id.clone()} size={20} />
                            <span class="r-project-name">{ &project.name }</span>
                            if needs > 0 { <span class="r-glyph is-warn" role="img" aria-label={format!("{needs} te esperan")}>{ art::icon(art::ALERT, 14) }</span> } else if busy { { art::loader(13) } }
                            <span class="r-n">{ sessions.len() }</span>
                        </button>
                        if unfolded {
                            <div class="r-project-sessions">{ for sessions.iter().map(|session| html! { <Row key={session.id.clone()} session={(*session).clone()} {now} open={open.clone()} client={client.clone()} toast={toast.clone()} /> }) }</div>
                        }
                    </section>
                }
            }) }
        </div>
    }
}

/// El estado, con el mismo idioma que la barra lateral.
fn glyph(session: &RemoteSession) -> Html {
    match session.status {
        RemoteStatus::Needs => {
            let asks = session.need.as_ref().is_some_and(|need| need.kind == NeedKind::Question);
            html! { <span class="r-glyph is-warn" role="img" aria-label="Te necesita">{ art::icon(if asks { art::QUESTION } else { art::ALERT }, 15) }</span> }
        }
        RemoteStatus::Working => html! { <span class="r-glyph" role="img" aria-label="Trabajando">{ art::loader(13) }</span> },
        RemoteStatus::Exited => html! { <span class="r-glyph is-dim" role="img" aria-label="Cerrada">{ art::icon(art::CLOSE, 13) }</span> },
        RemoteStatus::Idle => html! { <span class="r-glyph is-dim" aria-hidden="true">{ art::dot(8) }</span> },
    }
}

#[derive(Properties, PartialEq)]
struct RowProps { session: RemoteSession, now: u64, open: Callback<String>, client: Client, toast: Callback<String> }

#[component]
fn Row(RowProps { session, now, open, client, toast }: &RowProps) -> Html {
    let busy = use_state(|| None::<bool>);
    let need = session.need.as_ref();
    let line = match need {
        Some(need) => Some(format!("{}{}", match need.kind { NeedKind::Permission => "pide permiso · ", NeedKind::Question => "pregunta · ", NeedKind::Plan => "" }, need.label)),
        None => (session.status == RemoteStatus::Working).then(|| session.activity.clone().unwrap_or_else(|| "trabajando".into())),
    };
    let quick = |allowed: bool| {
        let desk = Desk { client: client.clone(), session: session.id.clone().into(), toast: toast.clone() };
        let (item, busy) = (need.map(|need| need.item.clone()).unwrap_or_default(), busy.clone());
        move |_: MouseEvent| {
            busy.set(Some(allowed));
            let (desk, busy, action) = (desk.clone(), busy.clone(), Action::Answer { item: item.clone(), allowed, remember: false, choices: None });
            spawn_local(async move { desk.run(action).await; busy.set(None); });
        }
    };
    let exited = session.status == RemoteStatus::Exited;
    let show = { let id = session.id.clone(); open.reform(move |_| id.clone()) };
    html! {
        <div class={classes!("r-session", need.map(|_| "is-need"), exited.then_some("is-exited"))}>
            <button type="button" class="r-session-main" onclick={show}>
                { glyph(session) }
                <span class="r-sbody">
                    <span class="r-sh"><span class="r-ttl">{ &session.title }</span><span class="r-when">{ if exited { "cerrada".into() } else { time_ago(session.updated_at, *now) } }</span></span>
                    <span class="r-meta">{ &session.agent }if let Some(model) = &session.model { { format!(" · {model}") } }</span>
                    if let Some(line) = line { <span class={classes!("r-st", need.map(|_| "is-warn"))}>{ line }</span> }
                </span>
            </button>
            if need.is_some_and(|need| need.kind == NeedKind::Permission) {
                <div class="r-quick">
                    <button type="button" class="r-btn" disabled={busy.is_some()} onclick={quick(false)}>{ if *busy == Some(false) { art::loader(14) } else { "Rechazar".into() } }</button>
                    <button type="button" class="r-btn is-warn" disabled={busy.is_some()} onclick={quick(true)}>{ if *busy == Some(true) { art::loader(14) } else { "Permitir".into() } }</button>
                </div>
            }
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_is_said_in_a_word_or_two() {
        const MINUTE: u64 = 60_000;
        let now = 100 * 24 * 60 * MINUTE;
        let ago = |by: u64| time_ago(now - by, now);
        assert_eq!([ago(44_000), ago(45_000), ago(3 * MINUTE), ago(59 * MINUTE), ago(60 * MINUTE), ago(30 * 60 * MINUTE), ago(72 * 60 * MINUTE)], ["ahora", "1 min", "3 min", "59 min", "1 h", "ayer", "3 d"]);
        assert_eq!([time_ago(0, now), time_ago(now + 9000, now)], ["", "ahora"]);
    }

    #[test]
    fn what_waits_goes_first() {
        let session = |id: &str, project: (&str, &str, u64), status: &str, at: u64| -> RemoteSession { serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "project": { "id": project.0, "name": project.1, "path": "", "order": project.2 }, "provider": "claude", "agent": "Claude Code", "model": null,
            "status": status, "need": null, "activity": null, "updatedAt": at })).unwrap() };
        let (shop, garden) = (("t", "Tienda", 2), ("j", "Jardín", 1));
        let sessions = [session("a", shop, "idle", 5), session("b", shop, "needs", 1), session("c", garden, "exited", 9), session("d", shop, "working", 2), session("e", shop, "idle", 8)];
        let read = |only| groups(&sessions, only).iter().map(|group| (group.project.name.clone(), group.sessions.iter().map(|session| session.id.as_str()).collect::<String>())).collect::<Vec<_>>();
        assert_eq!(read(false), [("Jardín".into(), "c".into()), ("Tienda".into(), "bdea".to_string())]);
        assert_eq!(read(true), [("Tienda".to_string(), "b".to_string())]);
        assert_eq!(waiting(&sessions), 1);
    }
}
