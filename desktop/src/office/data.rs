//! Lo que ocurre en la app, llevado a lo que pinta la oficina. Solo lee: no despierta a ningún asistente ni cambia nada. Casi todo está
//! ya en [`Home`]; lo de dentro de un chat (sus tareas, sus crías y lo que pide entero) se sigue mientras trabaja o pregunta, y de los que
//! descansan se echa una ojeada, de uno en uno. De `src/office/{snapshot,useOffice}.ts`.
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use trex_engine::chat::remote::{pending_item, remote_need, remote_pending, remote_tasks, NeedKind, RemotePending};
use trex_engine::chat::subagents::NativeStatus;
use trex_engine::chat::tasks::chat_tasks;
use trex_engine::coordination::{NoteKind, PeerBoard};
use trex_engine::Provider;
use trex_protocol::{AlertKind, SessionStatus};

use super::building::{Chat, Mood, Need, Wants};
use super::rooms::Agent;
use crate::accounts::{self, Ledger};
use crate::clock::now;
use crate::far;
use crate::git::answer;
use crate::home::{agent_name, Home, Open};
use crate::link::{ask_near, run, Link};
use crate::notices::Notices;
use crate::shelf::is_general;

/// Lo que llega junto se lee junto.
const READ: Duration = Duration::from_millis(250);
/// Las tareas de un chat se recalculan como mucho cada tanto mientras escribe.
const DETAIL: u64 = 2_500;
const GIT: Duration = Duration::from_secs(60);
/// Cada cuánto se mira si los chats se mandaron algo.
const MAIL: Duration = Duration::from_secs(5);
/// Un mensaje más viejo que esto ya había llegado cuando se abrió la oficina.
const FRESH: u64 = 12_000;
/// Lo que se espera a que conteste un chat al que se le echa una ojeada.
const PEEK: Duration = Duration::from_secs(8);
/// Los seguimientos de la oficina se numeran muy por encima de los de la ventana, que empiezan en la hora.
const STREAMS: u64 = 1 << 50;

#[derive(Debug, Clone, PartialEq)]
pub struct Terminal { pub id: String, pub project: String, pub title: String }
#[derive(Debug, Clone, PartialEq)]
pub struct Change { pub project: String, pub name: String, pub files: u64, pub ahead: u64 }

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Data {
    pub chats: Vec<Chat>,
    pub terminals: Vec<Terminal>,
    /// La cuenta que más plan ha gastado.
    pub usage: Option<(String, f64)>,
    /// `None` hasta que se consultan los repositorios.
    pub changes: Option<Vec<Change>>,
}

/// Un mensaje de un chat a otro: `id`, de quién y para quién.
#[derive(Debug, Clone, PartialEq)]
pub struct Mail { pub id: String, pub from: String, pub to: String }

/// Lo de dentro de un chat.
#[derive(Debug, Clone, Default, PartialEq)]
struct Detail { tasks: (usize, usize), babies: Vec<String>, need: Option<Need> }

// ---------------------------------------------------------------- cómo se lee un chat

/// De quién es un perfil, para elegir su dinosaurio.
pub fn agent_of(provider: Provider) -> Agent { match provider { Provider::Claude => Agent::Claude, Provider::Codex => Agent::Codex, Provider::Trex => Agent::Trex, Provider::Antigravity => Agent::Agy } }
pub fn provider_of(agent: Agent) -> Provider { match agent { Agent::Claude => Provider::Claude, Agent::Codex => Provider::Codex, Agent::Trex => Provider::Trex, Agent::Agy => Provider::Antigravity } }

fn member(one: &Value) -> Option<Agent> { serde_json::from_value(one["agent"]["provider"].clone()).ok().map(agent_of) }

/// Quién habla en un chat de dos, que es quien tiene el turno, y el otro (plan y ejecución, o un equipo).
fn pair(saved: &Map<String, Value>, provider: Provider) -> (Agent, Option<Agent>) {
    let own = agent_of(provider);
    if let Some(room) = saved.get("agentRoom").filter(|room| room.is_object()) {
        let planning = room["active"] == "planner";
        let (active, other) = if planning { (&room["planner"], &room["executor"]) } else { (&room["executor"], &room["planner"]) };
        return (member(active).unwrap_or(own), member(other));
    }
    (own, saved.get("agentTeam").and_then(|team| member(&team["workers"][0])))
}

/// Textos que el servidor ya recortó: no se puede decidir sobre algo que no se ve entero.
fn cut(text: &str, limit: usize) -> bool { text.ends_with('…') && text.encode_utf16().count() >= limit }

/// Lo que pide un chat, con todo lo que hace falta para contestarle desde aquí si es un permiso.
fn need_of(kind: NeedKind, label: String, pending: Option<RemotePending>) -> Need {
    let plain = |kind: Wants, label: String| Need { kind, item: None, label, full: None, command: false, note: None };
    let Some(RemotePending::Permission { item, verb, target, command, detail, description, added, removed, .. }) = pending.filter(|_| kind == NeedKind::Permission) else {
        return plain(match kind { NeedKind::Permission => Wants::Permission, NeedKind::Question => Wants::Question, NeedKind::Plan => Wants::Plan }, label);
    };
    let limit = if command.is_some() { 4_000 } else { 1_500 };
    let runs = command.is_some();
    let asked = command.or(detail).unwrap_or(target);
    let changes = if added > 0 || removed > 0 { format!(" (+{added} −{removed})") } else { String::new() };
    let full = (!asked.is_empty() && !cut(&asked, limit)).then(|| if runs { format!("{asked}{changes}") } else { format!("{verb} {asked}{changes}") });
    let note = description.trim();
    Need { kind: Wants::Permission, item: Some(item), label, full, command: runs, note: (!note.is_empty()).then(|| note.into()) }
}

fn detail_of(chat: &crate::chat::Chat, cwd: &str) -> Detail {
    let items = &chat.talk.state.items;
    let tasks = match chat.crew() { Some(crew) => crew.tasks(items).0, None => chat_tasks(items, "") };
    let tasks = remote_tasks(&tasks);
    let asked = pending_item(items);
    let need = remote_need(asked, cwd).map(|need| need_of(need.kind, need.label, remote_pending(asked, cwd)));
    let babies = chat.talk.subagents.iter().filter(|child| matches!(child.status, NativeStatus::Starting | NativeStatus::Running | NativeStatus::Waiting)).map(|child| format!("{}:{}", chat.id, child.id)).collect();
    Detail { tasks: (tasks.done, tasks.total), babies, need }
}

fn to_chat(open: &Open, home: &Home, detail: Option<&Detail>, ended: bool) -> Chat {
    let mood = match open.status { SessionStatus::Needs => Mood::Ask, SessionStatus::Working => Mood::Work, SessionStatus::Exited => Mood::Off, SessionStatus::Idle if ended => Mood::Done, SessionStatus::Idle => Mood::Idle };
    let (agent, partner) = pair(&open.tab.rest, open.provider);
    let named = open.tab.launch.as_ref().and_then(|launch| launch.profile_name.clone()).filter(|name| !name.is_empty());
    Chat {
        id: open.id().into(), project: open.tab.project_id.clone(), agent, partner, title: open.title.clone(),
        profile: named.or_else(|| home.profile_of(open).map(|profile| profile.name.clone())).unwrap_or_else(|| agent_name(open.provider).into()), mood,
        activity: open.activity.clone().filter(|_| mood == Mood::Work),
        need: detail.and_then(|detail| detail.need.clone()).filter(|_| mood == Mood::Ask),
        tasks: detail.map_or((0, 0), |detail| detail.tasks),
        updated_at: open.updated_at,
        babies: detail.filter(|_| mood == Mood::Work).map(|detail| detail.babies.clone()).unwrap_or_default(),
    }
}

/// El chat al que pertenece una sesión de coordinación: la suya, su cola o la de un miembro de su equipo. Lleva la marca de su servidor.
fn chat_of_session<'a>(home: &'a Home, session: &str) -> Option<&'a str> {
    let (key, session) = far::split(session);
    let bare = session.strip_prefix("t-").unwrap_or(session);
    let group = |chat: &Open| ["agentTeam", "agentRoom"].iter().any(|field| chat.tab.rest.get(*field).and_then(|group| group["id"].as_str()).is_some_and(|id| bare.strip_prefix(id).is_some_and(|rest| rest.starts_with('-'))));
    home.chats.iter().filter(|chat| far::server_of(chat.id()) == key).find(|chat| { let id = far::bare(chat.id()); id == bare || id == session || group(chat) }).map(Open::id)
}

// ---------------------------------------------------------------- quien mira

/// Algo pedido y a qué servidor: el que diga esa ruta o esa marca.
type Asked = (String, tokio::sync::oneshot::Receiver<Result<Value, String>>);

/// Un chat que se sigue desde aquí.
struct Followed {
    chat: Entity<crate::chat::Chat>,
    read: u64,
    asked: bool,
    /// Ya hay quien lo lea más tarde.
    later: bool,
}

pub struct Watch {
    home: Entity<Home>,
    notices: Entity<Notices>,
    ledger: Entity<Ledger>,
    pub data: Data,
    changes: Option<Vec<Change>>,
    details: HashMap<String, Detail>,
    following: HashMap<String, Followed>,
    /// Los que descansan y falta mirar, el que se mira y cómo estaba cada uno cuando se miró.
    peeks: VecDeque<String>,
    peeking: Option<(String, Entity<crate::chat::Chat>)>,
    peeked: HashMap<String, u64>,
    stream: u64,
    /// Los mensajes ya contados, y los servidores de los que ya se leyeron los encargos.
    sent: HashSet<String>,
    requests: HashSet<String>,
    started: u64,
    reading: Option<Task<()>>,
    /// Con la ventana tapada o minimizada no se mira nada.
    pub asleep: bool,
}

pub enum Told { Changed, Mail(Mail) }
impl EventEmitter<Told> for Watch {}

struct Mine(WeakEntity<Watch>);
impl Global for Mine {}

/// Se queda con lo que llega de un chat que sigue la oficina; lo demás lo devuelve.
pub fn hear(patch: Map<String, Value>, cx: &mut App) -> Option<Map<String, Value>> {
    if patch.get("stream").and_then(Value::as_u64).is_none_or(|stream| stream < STREAMS) { return Some(patch); }
    if let Some(watch) = cx.try_global::<Mine>().and_then(|mine| mine.0.upgrade()) { watch.update(cx, |watch, cx| watch.take(patch, cx)); }
    None
}

impl Watch {
    pub fn new(home: Entity<Home>, notices: Entity<Notices>, cx: &mut Context<Self>) -> Self {
        cx.observe(&home, |watch, _, cx| watch.soon(cx)).detach();
        cx.observe(&notices, |watch, _, cx| watch.soon(cx)).detach();
        let ledger = accounts::ledger(&home, cx);
        cx.observe(&ledger, |watch, _, cx| watch.soon(cx)).detach();
        cx.set_global(Mine(cx.weak_entity()));
        cx.spawn(async move |watch, cx| loop {
            let Ok(paths) = watch.update(cx, |watch, cx| watch.repos(cx)) else { return };
            let mut found = Vec::new();
            for (project, name, path) in paths {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Repo { total_files: u64, ahead: u64 }
                let Ok(asked) = watch.update(cx, |_, cx| run("git_project_status", json!({ "cwd": path, "fetch": false, "remote": null }), cx)) else { return };
                // Una carpeta sin repositorio no tiene nada que subir.
                if let Ok(Repo { total_files: files, ahead }) = answer::<Repo>(asked).await { if files > 0 || ahead > 0 { found.push(Change { project, name, files, ahead }); } }
            }
            if watch.update(cx, |watch, cx| if !watch.asleep { watch.changes = Some(found); watch.soon(cx); }).is_err() { return; }
            cx.background_executor().timer(GIT).await;
        }).detach();
        cx.spawn(async move |watch, cx| loop {
            let Ok((projects, requests)) = watch.update(cx, |watch, cx| watch.letters(cx)) else { return };
            for (path, board) in projects { if let Ok(board) = answer::<PeerBoard>(board).await { if watch.update(cx, |watch, cx| watch.boards(&path, &board, cx)).is_err() { return; } } }
            for (near, all) in requests { if let Ok(all) = answer::<Vec<Value>>(all).await { if watch.update(cx, |watch, cx| watch.errands(near, &all, cx)).is_err() { return; } } }
            cx.background_executor().timer(MAIL).await;
        }).detach();
        let mut watch = Self { home, notices, ledger, data: Data::default(), changes: None, details: HashMap::new(), following: HashMap::new(), peeks: VecDeque::new(), peeking: None, peeked: HashMap::new(), stream: STREAMS + now(), sent: HashSet::new(), requests: HashSet::new(), started: now(), reading: None, asleep: false };
        watch.follow(cx);
        watch.data = watch.read(cx);
        watch
    }

    pub fn soon(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() || self.asleep { return; }
        self.reading = Some(cx.spawn(async move |watch, cx| {
            cx.background_executor().timer(READ).await;
            let _ = watch.update(cx, |watch, cx| { watch.reading = None; watch.refresh(cx); });
        }));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.follow(cx);
        let next = self.read(cx);
        if next != self.data { self.data = next; cx.emit(Told::Changed); }
    }

    fn read(&self, cx: &App) -> Data {
        let home = self.home.read(cx);
        let ended: HashSet<&str> = self.notices.read(cx).unseen(AlertKind::Ready).collect();
        let usage = accounts::peak(home, self.ledger.read(cx), now()).map(|peak| (peak.name, peak.percent.round()));
        Data {
            chats: home.chats.iter().filter(|open| !open.is_terminal()).map(|open| to_chat(open, home, self.details.get(open.id()), ended.contains(open.id()))).collect(),
            terminals: home.chats.iter().filter(|open| open.is_terminal() && open.status != SessionStatus::Exited).map(|open| Terminal { id: open.id().into(), project: open.tab.project_id.clone(), title: open.title.clone() }).collect(),
            usage, changes: self.changes.clone(),
        }
    }

    // --- Los chats por dentro -------------------------------------------------------------------

    fn start(&mut self, id: &str, provider: Provider, cx: &mut Context<Self>) -> Entity<crate::chat::Chat> {
        self.stream += 1;
        let (stream, link) = (self.stream, cx.global::<Link>().clone());
        cx.new(|_| { let mut chat = crate::chat::Chat::new(id.into(), provider, link); chat.watch(stream); chat })
    }

    /// Sigue a los que trabajan o preguntan, suelta a los demás y apunta a quién hay que echarle una ojeada.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let home = self.home.clone();
        let home = home.read(cx);
        let all: Vec<(String, Provider, bool, u64)> = home.chats.iter().filter(|open| !open.is_terminal()).map(|open| (open.id().into(), open.provider, matches!(open.status, SessionStatus::Working | SessionStatus::Needs), open.updated_at)).collect();
        let gone = |id: &String| !all.iter().any(|(known, ..)| known == id);
        self.details.retain(|id, _| !gone(id));
        self.peeked.retain(|id, _| !gone(id));
        self.peeks.retain(|id| !gone(id));
        let over: Vec<String> = self.following.keys().filter(|id| !all.iter().any(|(known, _, busy, _)| known == *id && *busy)).cloned().collect();
        for id in over { if let Some(one) = self.following.remove(&id) { one.chat.update(cx, |chat, _| chat.leave()); } }
        for (id, provider, busy, updated_at) in all {
            if busy {
                self.peeks.retain(|waiting| *waiting != id);
                self.peeked.remove(&id);
                if !self.following.contains_key(&id) { let chat = self.start(&id, provider, cx); self.following.insert(id, Followed { chat, read: 0, asked: false, later: false }); }
            } else if self.peeked.get(&id) != Some(&updated_at) {
                self.peeked.insert(id.clone(), updated_at);
                if !self.peeks.contains(&id) { self.peeks.push_back(id); }
            }
        }
        self.peek(cx);
    }

    /// Mira el siguiente de los que descansan: con lo primero que cuenta el servidor basta.
    fn peek(&mut self, cx: &mut Context<Self>) {
        if self.peeking.is_some() { return; }
        let Some(id) = self.peeks.pop_front() else { return };
        let Some(provider) = self.home.read(cx).chat(&id).map(|open| open.provider) else { return self.peek(cx) };
        self.peeking = Some((id.clone(), self.start(&id, provider, cx)));
        cx.spawn(async move |watch, cx| {
            cx.background_executor().timer(PEEK).await;
            let _ = watch.update(cx, |watch, cx| if watch.peeking.as_ref().is_some_and(|(now, _)| *now == id) { watch.looked(cx); });
        }).detach();
    }

    fn looked(&mut self, cx: &mut Context<Self>) {
        if let Some((_, chat)) = self.peeking.take() { chat.update(cx, |chat, _| chat.leave()); }
        self.peek(cx);
    }

    /// Dónde trabaja un chat, como lo conoce su equipo.
    fn folder(&self, id: &str, cx: &App) -> String { far::bare(&self.home.read(cx).folder(id).to_string_lossy()).into() }

    fn take(&mut self, patch: Map<String, Value>, cx: &mut Context<Self>) {
        let Some(id) = patch.get("chat").and_then(Value::as_str).map(String::from) else { return };
        let cwd = self.folder(&id, cx);
        if self.peeking.as_ref().is_some_and(|(now, _)| *now == id) {
            let Some((_, chat)) = &self.peeking else { return };
            let detail = chat.update(cx, |chat, cx| { chat.hear(patch, cx); detail_of(chat, &cwd) });
            self.details.insert(id, detail);
            self.looked(cx);
            return self.soon(cx);
        }
        let Some(one) = self.following.get_mut(&id) else { return };
        let (at, last) = (now(), one.read);
        let asks = one.chat.update(cx, |chat, cx| { chat.hear(patch, cx); pending_item(&chat.talk.state.items).is_some() });
        // Lo que pide se cuenta en el acto; las tareas pueden esperar.
        let due = asks != one.asked || asks || at.saturating_sub(last) >= DETAIL;
        if !due {
            if last > 0 && !one.later { one.later = true; cx.spawn(async move |watch, cx| { cx.background_executor().timer(Duration::from_millis(DETAIL)).await; let _ = watch.update(cx, |watch, cx| watch.again(&id, cx)); }).detach(); }
            return;
        }
        (one.read, one.asked) = (at, asks);
        let detail = detail_of(one.chat.read(cx), &cwd);
        if self.details.get(&id) != Some(&detail) { self.details.insert(id, detail); self.soon(cx); }
    }

    /// Lo que llegó demasiado seguido se lee ahora.
    fn again(&mut self, id: &str, cx: &mut Context<Self>) {
        let cwd = self.folder(id, cx);
        let Some(one) = self.following.get_mut(id) else { return };
        (one.read, one.later) = (now(), false);
        let detail = detail_of(one.chat.read(cx), &cwd);
        if self.details.get(id) != Some(&detail) { self.details.insert(id.into(), detail); self.soon(cx); }
    }

    /// Deja de seguirlos a todos: la oficina se cierra.
    pub fn leave(&mut self, cx: &mut App) {
        for (_, one) in self.following.drain() { one.chat.update(cx, |chat, _| chat.leave()); }
        if let Some((_, chat)) = self.peeking.take() { chat.update(cx, |chat, _| chat.leave()); }
        self.peeks.clear();
    }

    // --- Los repositorios y los mensajes --------------------------------------------------------

    /// Los proyectos con chats abiertos, menos General, que no es de nadie.
    fn repos(&self, cx: &App) -> Vec<(String, String, String)> {
        if self.asleep { return Vec::new(); }
        let home = self.home.read(cx);
        home.projects.iter().filter(|project| !is_general(&project.id) && home.of_project(&project.id).next().is_some()).map(|project| (project.id.clone(), project.name.clone(), project.path.clone())).collect()
    }

    /// Los tablones de los proyectos con varios chats y los encargos de cada servidor, con de quién es cada respuesta.
    fn letters(&self, cx: &App) -> (Vec<Asked>, Vec<Asked>) {
        let home = self.home.read(cx);
        let open = home.chats.iter().filter(|open| !open.is_terminal()).count();
        if self.asleep || open < 2 { return (Vec::new(), Vec::new()); }
        let talking = |id: &str| home.of_project(id).filter(|open| !open.is_terminal()).count() > 1;
        (home.projects.iter().filter(|project| talking(&project.id)).map(|project| (project.path.clone(), run("coordination_sync", json!({ "project": project.path, "sessions": [] }), cx))).collect(),
            home.connected().into_iter().map(|near| { let asked = ask_near(&near, "desk.run", json!({ "command": "project_requests_snapshot", "args": {} }), cx); (near, asked) }).collect())
    }

    fn deliver(&mut self, id: String, from: &str, to: &str, cx: &mut Context<Self>) {
        if !self.sent.insert(id.clone()) { return; }
        let home = self.home.read(cx);
        let (Some(from), Some(to)) = (chat_of_session(home, from).map(String::from), chat_of_session(home, to).map(String::from)) else { return };
        if from != to { cx.emit(Told::Mail(Mail { id, from, to })); }
    }

    fn boards(&mut self, path: &str, board: &PeerBoard, cx: &mut Context<Self>) {
        for note in board.notes.iter().filter(|note| note.kind == NoteKind::Message && note.at + FRESH >= self.started).cloned().collect::<Vec<_>>() { self.deliver(note.id, &far::beside(path, &note.from), &far::beside(path, &note.to), cx); }
    }

    /// Los encargos entre proyectos. Los que ya estaban no se repiten; de ahí en adelante, cada entrega y cada respuesta.
    fn errands(&mut self, near: String, all: &[Value], cx: &mut Context<Self>) {
        let first = self.requests.insert(near);
        for one in all {
            let (Some(id), Some(from)) = (one["id"].as_str(), one["fromSession"].as_str()) else { continue };
            let (to, back, done) = (one["toSession"].as_str(), format!("{id}:back"), one["status"] == "answered");
            if first { self.sent.insert(id.into()); if done { self.sent.insert(back); } continue; }
            let Some(to) = to else { continue };
            self.deliver(id.into(), from, to, cx);
            if done { self.deliver(back, to, from, cx); }
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use super::*;

    fn home(tab: Value, status: SessionStatus) -> Home {
        let mut home = Home::default();
        let mut whole = json!({ "id": "t", "projectId": "a", "kind": "claude", "launch": { "profileName": "Claude trabajo" } });
        whole.as_object_mut().unwrap().extend(tab.as_object().unwrap().clone());
        home.update(trex_protocol::Home { projects: vec![], profiles: vec![], settings: json!({}), ui: json!({}),
            chats: vec![trex_protocol::HomeChat { title: "Chat".into(), provider: "claude".into(), tab: whole, status, activity: Some("Editando".into()), waits: None, updated_at: 9, branches: Vec::new() }] });
        home
    }

    #[test]
    fn what_a_chat_does_comes_from_its_state() {
        let of = |status, detail: &Detail, ended| { let home = home(json!({}), status); to_chat(&home.chats[0], &home, Some(detail), ended) };
        let busy = Detail { tasks: (1, 3), babies: vec!["t:x".into()], need: Some(need_of(NeedKind::Question, "¿Cuál?".into(), None)) };
        assert_eq!([SessionStatus::Idle, SessionStatus::Working, SessionStatus::Needs, SessionStatus::Exited].map(|status| of(status, &busy, true).mood), [Mood::Done, Mood::Work, Mood::Ask, Mood::Off]);
        assert_eq!(of(SessionStatus::Idle, &busy, false).mood, Mood::Idle);
        let (working, resting, asking) = (of(SessionStatus::Working, &busy, false), of(SessionStatus::Idle, &busy, false), of(SessionStatus::Needs, &busy, false));
        assert_eq!((working.babies.len(), working.activity.as_deref(), working.need), (1, Some("Editando"), None));
        assert_eq!((resting.babies.len(), resting.activity, resting.tasks, resting.profile.as_str()), (0, None, (1, 3), "Claude trabajo"), "sin trabajo no hay crías");
        assert_eq!(asking.need.map(|need| (need.kind, need.item)), Some((Wants::Question, None)), "las preguntas se responden en el chat");
    }

    #[test]
    fn a_chat_of_two_knows_who_speaks_and_who_is_the_other() {
        let agent = |provider: &str| json!({ "agent": { "provider": provider } });
        let saved = |value: Value| value.as_object().unwrap().clone();
        assert_eq!(pair(&saved(json!({ "agentRoom": { "active": "planner", "planner": agent("claude"), "executor": agent("antigravity") } })), Provider::Claude), (Agent::Claude, Some(Agent::Agy)));
        assert_eq!(pair(&saved(json!({ "agentRoom": { "active": "executor", "planner": agent("claude"), "executor": agent("codex") } })), Provider::Claude), (Agent::Codex, Some(Agent::Claude)));
        assert_eq!(pair(&saved(json!({ "agentTeam": { "workers": [agent("trex")] } })), Provider::Claude), (Agent::Claude, Some(Agent::Trex)));
        assert_eq!(pair(&Map::new(), Provider::Antigravity), (Agent::Agy, None));
    }

    #[test]
    fn only_what_is_seen_whole_can_be_answered_here() {
        let asked = |command: Option<String>, detail: Option<String>, verb: &str, target: &str, lines: (usize, usize)| {
            let pending = RemotePending::Permission { item: "p".into(), tool: "Bash".into(), verb: verb.into(), target: target.into(), command, cwd: String::new(), description: " Pasa las pruebas ".into(), added: lines.0, removed: lines.1, remember: None, detail };
            need_of(NeedKind::Permission, "Ejecutar npm test".into(), Some(pending))
        };
        let simple = asked(Some("npm test".into()), None, "Ejecutar", "npm test", (0, 0));
        assert_eq!((simple.item.as_deref(), simple.full.as_deref(), simple.command, simple.note.as_deref()), (Some("p"), Some("npm test"), true, Some("Pasa las pruebas")));
        assert_eq!(asked(Some(format!("{}…", "x".repeat(3999))), None, "Ejecutar", "", (0, 0)).full, None, "un comando recortado");
        assert_eq!(asked(None, Some(format!("{}…", "x".repeat(1499))), "Ejecutar", "", (0, 0)).full, None, "un detalle recortado");
        assert_eq!(asked(None, None, "Editar", "App.tsx", (3, 1)).full.as_deref(), Some("Editar App.tsx (+3 −1)"));
    }

    #[test]
    fn the_messages_find_their_chat_by_its_session_its_queue_or_its_team() {
        let home = home(json!({ "agentRoom": { "id": "sala" } }), SessionStatus::Idle);
        assert_eq!(["t", "t-t", "t-sala-planner", "sala-executor", "otro", "salada-x"].map(|session| chat_of_session(&home, session)), [Some("t"), Some("t"), Some("t"), Some("t"), None, None]);
        assert_eq!(chat_of_session(&home, &far::tag(Some("0a1b2c3d"), "t")), None, "la de otro equipo no es de este chat");
    }
}
