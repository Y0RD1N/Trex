//! Un chat visto desde la ventana: lo último que se sabe de él, cómo se le aplican los cambios que cuenta el servidor
//! (`crates/trex-engine/src/chats/mirror.rs`) y cómo se le piden cosas. La ventana no decide nada: pide y enseña.
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::{Context, EventEmitter, SharedString};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::oneshot;
use trex_engine::chat::subagents::NativeChild;
use trex_engine::chat::terminals::TerminalSnapshot;
use trex_engine::chat::{ChatItem, ChatState, ProcessState, TextItem};
use trex_engine::chats::Carried;
use trex_engine::queue::QueueSnapshot;
use trex_engine::session::SessionExtras;
use trex_engine::Provider;

use crate::link::{Link, CUT};
use crate::talk::crew::{owner, Crew};

type Fields = Map<String, Value>;

/// Los mensajes que esperan, tal como los tiene el servidor.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Queue { pub snapshot: QueueSnapshot, pub ready: bool, pub error: Option<String> }

/// Una conversación: la del chat o la de cada miembro de una sala o de un equipo.
pub struct Talk {
    pub state: ChatState,
    /// Lo que contó el servidor del estado, sin el hilo: cada envío trae solo los campos que cambiaron.
    told: Fields,
    pub queue: Queue,
    pub terminals: Option<TerminalSnapshot>,
    pub subagents: Vec<NativeChild>,
    pub auto_compact_at: Option<u64>,
    pub extras: SessionExtras,
}

impl Default for Talk {
    fn default() -> Self {
        Self { state: ChatState::new(None, None, None, None), told: Map::new(), queue: Queue::default(), terminals: None, subagents: Vec::new(), auto_compact_at: None, extras: SessionExtras::default() }
    }
}

pub struct Member { pub id: String, pub label: String, pub provider: Provider, pub talk: Talk }

/// Lo propio de una sala o de un equipo, con los nombres que tiene en el servidor, y lo mismo ya leído.
#[derive(Default)]
pub struct Group { pub field: String, pub saved: Fields, pub view: Fields, crew: Option<Rc<Crew>> }

/// Lo que cambió del hilo: cuántos elementos había, cuántos hay y cuáles son otros. `whole`: algo más que el texto que llega.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Changed { pub before: usize, pub after: usize, pub touched: Vec<usize>, pub whole: bool }

pub struct Chat {
    pub id: String,
    pub provider: Provider,
    link: Link,
    /// El seguimiento en curso: lo de uno anterior no vale.
    stream: Option<u64>,
    /// Se pidió seguirlo otra vez y aún no llegó nada: mientras, se sigue viendo lo de antes.
    fresh: bool,
    pub talk: Talk,
    pub group: Option<Group>,
    pub members: Vec<Member>,
    pub title: Option<String>,
    /// El contexto de otro chat que todavía no ha recibido su asistente.
    pub carried: Option<Carried>,
    /// Lo que Git vio cambiar en cada respuesta, por el id de su cierre.
    pub observed: BTreeMap<String, Vec<String>>,
    /// El último fallo de algo que se le pidió.
    pub trouble: Option<SharedString>,
}

impl EventEmitter<Changed> for Chat {}

fn read<T: DeserializeOwned>(value: Option<Value>) -> Option<T> { serde_json::from_value(value?).ok() }
fn list(value: Option<Value>) -> Vec<Value> { if let Some(Value::Array(list)) = value { list } else { Vec::new() } }

/// De un servidor más nuevo: no se pinta, pero ocupa su sitio.
fn unknown(at: usize) -> ChatItem { ChatItem::Text(TextItem { id: format!("sin-nombre-{at}"), message_id: String::new(), text: String::new(), done: true }) }

/// Aplica lo que cambió de un objeto (`changed_fields` en el servidor).
fn merge(known: &mut Fields, change: Option<Value>) {
    let Some(Value::Object(mut change)) = change else { return };
    for name in list(change.remove("gone")).iter().filter_map(Value::as_str) { known.shift_remove(name); }
    if let Some(Value::Object(set)) = change.remove("set") { known.extend(set); }
    if let Some(Value::Object(more)) = change.remove("more") {
        for (name, value) in more { if let (Some(Value::Array(known)), Value::Array(value)) = (known.get_mut(&name), value) { known.extend(value); } }
    }
}

impl Talk {
    /// Lo que comparten el chat y los miembros de un grupo.
    fn apply(&mut self, patch: &mut Fields) {
        let gone: Vec<Value> = list(patch.remove("gone"));
        let state = patch.remove("state");
        if state.is_some() || !gone.is_empty() {
            for name in gone.iter().filter_map(Value::as_str) { self.told.shift_remove(name); }
            if let Some(Value::Object(state)) = state { self.told.extend(state); }
            let mut whole = self.told.clone();
            whole.insert("items".into(), json!([]));
            // Si no se entiende (un servidor más nuevo), vale lo último que sí se entendió.
            if let Some(state) = read::<ChatState>(Some(Value::Object(whole))) { let items = std::mem::take(&mut self.state.items); self.state = ChatState { items, ..state }; }
        }
        if let Some(queue) = read(patch.remove("queue")) { self.queue = queue; }
        if let Some(terminals) = patch.remove("terminals") { self.terminals = read(Some(terminals)); }
        if let Some(children) = patch.remove("subagents") { self.follow_children(children); }
        if let Some(at) = patch.remove("autoCompactAt") { self.auto_compact_at = at.as_u64(); }
        if let Some(extras) = read(patch.remove("extras")) { self.extras = extras; }
    }

    /// `{order, set}`: quiénes son ahora y los que cambiaron.
    fn follow_children(&mut self, change: Value) {
        let Value::Object(mut change) = change else { return };
        for child in list(change.remove("set")) {
            let Some(child) = read::<NativeChild>(Some(child)) else { continue };
            match self.subagents.iter_mut().find(|known| known.id == child.id) { Some(known) => *known = child, None => self.subagents.push(child) }
        }
        let order: Vec<String> = list(change.remove("order")).into_iter().filter_map(|id| id.as_str().map(String::from)).collect();
        self.subagents.retain(|child| order.contains(&child.id));
        self.subagents.sort_by_key(|child| order.iter().position(|id| *id == child.id));
    }

    fn follow_items(&mut self, change: Option<Value>) -> Changed {
        let items = &mut self.state.items;
        let before = items.len();
        let Some(Value::Object(mut change)) = change else { return Changed { before, after: before, ..Changed::default() } };
        let after = change.get("length").and_then(Value::as_u64).unwrap_or(0) as usize;
        items.truncate(after);
        while items.len() < after { items.push(unknown(items.len())); }
        let mut touched = Vec::new();
        for entry in list(change.remove("set")) {
            let Value::Array(entry) = entry else { continue };
            let mut entry = entry.into_iter();
            let (Some(at), Some(item)) = (entry.next().and_then(|at| at.as_u64()), entry.next()) else { continue };
            let at = at as usize;
            if let Some(slot) = items.get_mut(at) { *slot = read(Some(item)).unwrap_or_else(|| unknown(at)); touched.push(at); }
        }
        let mut whole = before != after || !touched.is_empty();
        for entry in list(change.remove("grow")) {
            let (Some(at), Some(more)) = (entry[0].as_u64(), entry[1].as_str()) else { continue };
            // Un texto vacío no tiene fila: al llegarle algo hay que ponérsela.
            if let Some(ChatItem::Text(text) | ChatItem::Thinking(text)) = items.get_mut(at as usize) { whole |= text.text.trim().is_empty(); text.text.push_str(more); touched.push(at as usize); }
        }
        touched.sort_unstable();
        touched.dedup();
        Changed { before, after, touched, whole }
    }

    pub fn working(&self) -> bool { self.state.pending_turns > 0 }
    pub fn dead(&self) -> bool { matches!(self.state.process, ProcessState::Exited | ProcessState::Failed) }
}

impl Chat {
    pub fn new(id: String, provider: Provider, link: Link) -> Self {
        Self { id, provider, link, stream: None, fresh: false, talk: Talk::default(), group: None, members: Vec::new(), title: None, carried: None, observed: BTreeMap::new(), trouble: None }
    }

    /// Empieza a seguirlo. Al volver a un chat ya visto se sigue viendo como estaba hasta que llega lo nuevo.
    pub fn follow(&mut self, stream: u64) {
        self.watch(stream);
        // Si lo último que falló fue por no haber conexión, al volver ya no viene a cuento.
        if self.trouble.as_ref().is_some_and(|why| why == CUT) { self.trouble = None; }
        drop(self.ask(json!({ "do": "show" })));
    }

    /// Lo sigue sin contarlo como visto.
    pub fn watch(&mut self, stream: u64) {
        (self.stream, self.fresh) = (Some(stream), true);
        drop(self.link.ask("chat.follow", json!({ "chat": self.id, "stream": stream })));
    }

    pub fn leave(&mut self) {
        if let Some(stream) = self.stream.take() { drop(self.link.ask("chat.unfollow", json!({ "chat": self.id, "stream": stream }))); }
    }

    /// Si es el que se está viendo.
    pub fn followed(&self) -> bool { self.stream.is_some() }

    pub fn crew(&self) -> Option<Rc<Crew>> { self.group.as_ref()?.crew.clone() }

    /// Le pide algo que solo sabe hacer su sala o su equipo.
    pub fn request(&mut self, action: Value, cx: &mut Context<Self>) { self.act(json!({ "do": "request", "action": action }), cx); }

    /// Le pide algo y devuelve la respuesta.
    pub fn ask(&self, action: Value) -> oneshot::Receiver<Result<Value, String>> { self.ask_member(None, action) }

    pub fn ask_member(&self, member: Option<&str>, action: Value) -> oneshot::Receiver<Result<Value, String>> {
        self.link.ask("chat.act", json!({ "chat": self.id, "member": member, "action": action }))
    }

    /// Una orden del servidor que no es del chat, con este como interesado.
    pub fn run(&self, command: &str, args: Value) -> oneshot::Receiver<Result<Value, String>> { self.link.ask("desk.run", json!({ "command": command, "args": args })) }

    /// Le pide algo; si falla, se cuenta junto al compositor.
    pub fn act(&mut self, action: Value, cx: &mut Context<Self>) {
        let answer = self.ask(action);
        self.trouble = None;
        cx.spawn(async move |chat, cx| if let Ok(Err(why)) = answer.await { let _ = chat.update(cx, |chat, cx| chat.fail(why, cx)); }).detach();
    }

    pub fn fail(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) { self.trouble = Some(why.into()); cx.notify(); }

    /// Recibe un envío del servidor y avisa de lo que cambió.
    pub fn hear(&mut self, patch: Fields, cx: &mut Context<Self>) {
        if let Some(changed) = self.apply(patch) { cx.emit(changed); cx.notify(); }
    }

    /// `None` si es de otro seguimiento.
    fn apply(&mut self, mut patch: Fields) -> Option<Changed> {
        if self.stream.is_none() || patch.get("stream").and_then(Value::as_u64) != self.stream { return None; }
        let before = self.talk.state.items.len();
        // El primero de un seguimiento trae el chat entero. Llega otro si el servidor lo convirtió en una sala o en un equipo.
        let first = std::mem::take(&mut self.fresh) || patch.get("seen").and_then(Value::as_u64) == Some(1);
        if first { (self.talk, self.group, self.members, self.carried, self.observed) = (Talk::default(), None, Vec::new(), None, BTreeMap::new()); }
        self.talk.apply(&mut patch);
        let mut changed = self.talk.follow_items(patch.remove("items"));
        // Todas las filas pueden ser otras.
        if first { changed = Changed { before, after: changed.after, touched: (0..changed.after).collect(), whole: true }; }
        if let Some(Value::Object(mut group)) = patch.remove("group") {
            let known = self.group.get_or_insert_with(Group::default);
            if let Some(field) = group.get("field").and_then(Value::as_str) { known.field = field.into(); }
            merge(&mut known.saved, group.remove("saved"));
            merge(&mut known.view, group.remove("view"));
            known.crew = Crew::read(&known.field, &known.saved, &known.view).map(Rc::new);
            // En una sala contesta uno u otro asistente.
            if let Some(crew) = &known.crew { self.provider = crew.provider(); }
            changed.whole = true;
        }
        if let Some(Value::Object(members)) = patch.remove("members") { self.follow_members(members); changed.whole = true; }
        if let Some(title) = read(patch.remove("title")) { self.title = title; }
        if let Some(carried) = patch.remove("handoff") { self.carried = read(Some(carried)); changed.whole = true; }
        if let Some(observed) = read::<BTreeMap<_, _>>(patch.remove("observed")) { self.observed.extend(observed); changed.whole = true; }
        Some(changed)
    }

    /// Uno de sus miembros como si fuera un chat aparte, todavía vacío. Lo que se le pida va al grupo, que sabe de quién es cada cosa.
    pub fn of_member(&self, id: &str) -> Option<Self> {
        Some(Self::new(self.id.clone(), self.members.iter().find(|member| member.id == id)?.provider, self.link.clone()))
    }

    /// Pone al día lo de ese miembro con lo que cambió en el grupo.
    pub fn keep_up(&mut self, group: &Self, id: &str, changed: &Changed) -> Changed {
        let mut items = std::mem::take(&mut self.talk.state.items);
        let (before, mut after, mut touched) = (items.len(), 0, Vec::new());
        for (at, item) in group.talk.state.items.iter().enumerate().filter(|(_, item)| owner(item.id()) == Some(id)) {
            match items.get_mut(after) {
                Some(known) if known.id() == item.id() && changed.touched.binary_search(&at).is_err() => {}
                Some(known) => { known.clone_from(item); touched.push(after); }
                None => { items.push(item.clone()); touched.push(after); }
            }
            after += 1;
        }
        items.truncate(after);
        match group.members.iter().find(|member| member.id == id) {
            Some(member) if changed.whole => self.talk.state = ChatState { items, ..member.talk.state.clone() },
            _ => self.talk.state.items = items,
        }
        Changed { before, after, touched, whole: changed.whole }
    }

    fn follow_members(&mut self, mut change: Fields) {
        for told in list(change.remove("set")) {
            let Value::Object(mut told) = told else { continue };
            let Some(id) = told.get("id").and_then(Value::as_str).map(String::from) else { continue };
            // Otra conversación con el mismo nombre: se cuenta entera desde cero.
            if told.get("fresh").and_then(Value::as_bool) == Some(true) { self.members.retain(|member| member.id != id); }
            let at = self.members.iter().position(|member| member.id == id).unwrap_or_else(|| {
                self.members.push(Member { id, label: String::new(), provider: read(told.get("provider").cloned()).unwrap_or(Provider::Claude), talk: Talk::default() });
                self.members.len() - 1
            });
            let member = &mut self.members[at];
            if let Some(label) = read(told.remove("label")) { member.label = label; }
            member.talk.apply(&mut told);
        }
        let order: Vec<String> = list(change.remove("order")).into_iter().filter_map(|id| id.as_str().map(String::from)).collect();
        self.members.retain(|member| order.contains(&member.id));
        self.members.sort_by_key(|member| order.iter().position(|id| *id == member.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(value: Value) -> Fields { value.as_object().unwrap().clone() }

    /// Un estado entero, como el que manda el servidor la primera vez.
    fn whole(changes: Value) -> Value {
        let mut state = serde_json::to_value(ChatState::new(None, None, None, None)).unwrap();
        state.as_object_mut().unwrap().shift_remove("items");
        state.as_object_mut().unwrap().extend(patch(changes));
        state
    }

    fn chat(stream: u64) -> Chat {
        let mut chat = Chat::new("c".into(), Provider::Claude, Link::nowhere());
        chat.follow(stream);
        chat
    }

    fn user(id: &str, text: &str) -> Value { json!({ "kind": "user", "id": id, "text": text, "images": 0, "previews": [], "at": 5 }) }
    fn reply(id: &str, text: &str) -> Value { json!({ "kind": "text", "id": id, "messageId": "m", "text": text, "final": false }) }

    #[test]
    fn the_chat_is_rebuilt_from_what_the_server_tells() {
        let mut chat = chat(7);
        assert_eq!(chat.apply(patch(json!({ "stream": 6 }))), None, "es de otro seguimiento");
        let first = chat.apply(patch(json!({ "stream": 7, "state": whole(json!({ "pendingTurns": 1, "turnId": "t" })), "items": { "length": 2, "set": [[0, user("u", "Hola")], [1, reply("r", "Bue")]] } }))).unwrap();
        assert_eq!(first, Changed { before: 0, after: 2, touched: vec![0, 1], whole: true });
        assert!(chat.talk.working());
        assert_eq!(chat.talk.state.turn_id.as_deref(), Some("t"));
        let grown = chat.apply(patch(json!({ "stream": 7, "state": { "turnId": null }, "items": { "length": 2, "grow": [[1, "nas"]] } }))).unwrap();
        assert_eq!(grown, Changed { before: 2, after: 2, touched: vec![1], whole: false });
        assert!(matches!(&chat.talk.state.items[1], ChatItem::Text(text) if text.text == "Buenas"));
        assert_eq!((chat.talk.state.turn_id.as_deref(), chat.talk.working()), (None, true), "lo que no se cuenta sigue igual");
        let cut = chat.apply(patch(json!({ "stream": 7, "state": { "pendingTurns": 0 }, "items": { "length": 1 } }))).unwrap();
        assert_eq!((cut, chat.talk.working()), (Changed { before: 2, after: 1, touched: vec![], whole: true }, false));
    }

    #[test]
    fn something_new_from_the_server_keeps_its_place() {
        let mut chat = chat(1);
        chat.apply(patch(json!({ "stream": 1, "state": whole(json!({})), "items": { "length": 2, "set": [[0, { "kind": "holograma", "id": "h" }], [1, user("u", "Hola")]] } })));
        assert_eq!(chat.talk.state.items.iter().map(ChatItem::id).collect::<Vec<_>>(), ["sin-nombre-0", "u"]);
        // Un estado que no se entiende no borra el que había.
        chat.apply(patch(json!({ "stream": 1, "state": { "pendingTurns": 1 } })));
        chat.apply(patch(json!({ "stream": 1, "state": { "process": "hibernando" } })));
        assert!(chat.talk.working());
    }

    #[test]
    fn coming_back_shows_what_there_was_until_the_news_arrive() {
        let mut chat = chat(1);
        chat.apply(patch(json!({ "stream": 1, "state": whole(json!({})), "queue": { "snapshot": { "messages": [], "receipt": null }, "ready": true, "error": null }, "items": { "length": 1, "set": [[0, user("u", "Hola")]] } })));
        chat.leave();
        assert_eq!(chat.apply(patch(json!({ "stream": 1, "items": { "length": 0 } }))), None, "ya no se sigue");
        chat.follow(2);
        assert_eq!((chat.talk.state.items.len(), chat.talk.queue.ready), (1, true));
        let again = chat.apply(patch(json!({ "stream": 2, "state": whole(json!({})), "items": { "length": 2, "set": [[0, user("u", "Hola")], [1, reply("r", "Buenas")]] } }))).unwrap();
        assert_eq!((again.before, again.after, again.touched, chat.talk.queue.ready), (1, 2, vec![0, 1], false));
    }

    #[test]
    fn a_chat_that_becomes_a_room_starts_again_in_the_same_place() {
        let mut chat = chat(1);
        chat.apply(patch(json!({ "stream": 1, "seen": 1, "state": whole(json!({})), "handoff": { "label": "Codex", "stage": "review", "error": null }, "items": { "length": 2, "set": [[0, user("u", "Hola")], [1, reply("r", "Buenas")]] } })));
        assert!(chat.carried.is_some() && chat.group.is_none());
        // Los cambios que vio Git llegan de respuesta en respuesta y se van juntando.
        for (turn, file) in [("t1", "a.css"), ("t2", "b.css")] { assert!(chat.apply(patch(json!({ "stream": 1, "observed": { turn: [file] } }))).unwrap().whole); }
        assert_eq!(chat.observed.values().flatten().collect::<Vec<_>>(), ["a.css", "b.css"]);
        chat.apply(patch(json!({ "stream": 1, "seen": 2, "handoff": null })));
        assert_eq!((&chat.carried, chat.talk.state.items.len()), (&None, 2));
        let room = json!({ "stream": 1, "seen": 1, "state": whole(json!({})), "group": { "field": "agentRoom", "saved": { "set": {} }, "view": { "set": {} } }, "items": { "length": 1, "set": [[0, user("planner::u", "Hola")]] } });
        assert_eq!(chat.apply(patch(room)).map(|changed| (changed.before, changed.after)), Some((2, 1)));
        assert!(chat.group.is_some());
    }

    #[test]
    fn the_members_of_a_group_keep_their_order_and_their_state() {
        let mut chat = chat(1);
        let told = |id: &str, label: &str| json!({ "id": id, "label": label, "provider": "codex", "fresh": true, "state": whole(json!({ "pendingTurns": 1 })) });
        chat.apply(patch(json!({ "stream": 1, "state": whole(json!({})), "group": { "field": "room", "saved": { "set": { "order": ["1"] } }, "view": { "set": { "phase": "plan" } } }, "members": { "order": ["b", "a"], "set": [told("a", "Ana"), told("b", "Bea")] } })));
        chat.apply(patch(json!({ "stream": 1, "group": { "field": "room", "saved": { "more": { "order": ["2"] } }, "view": { "gone": ["phase"] } }, "members": { "order": ["b", "a"], "set": [{ "id": "a", "state": { "pendingTurns": 0 } }] } })));
        assert_eq!(chat.members.iter().map(|member| (member.label.as_str(), member.provider, member.talk.working())).collect::<Vec<_>>(), [("Bea", Provider::Codex, true), ("Ana", Provider::Codex, false)]);
        let group = chat.group.as_ref().unwrap();
        assert_eq!((group.field.as_str(), &group.saved["order"], group.view.len()), ("room", &json!(["1", "2"]), 0));
        chat.apply(patch(json!({ "stream": 1, "members": { "order": ["a"], "set": [] } })));
        assert_eq!(chat.members.len(), 1);
    }

    #[test]
    fn a_member_can_be_seen_apart_and_only_what_changed_is_copied() {
        let mut chat = chat(1);
        let first = chat.apply(patch(json!({ "stream": 1, "state": whole(json!({})), "items": { "length": 3, "set": [[0, user("a::u", "Haz el pie")], [1, user("b::u", "Revisa")], [2, reply("a::r", "Voy")]] },
            "members": { "order": ["a", "b"], "set": [{ "id": "a", "label": "Ana", "provider": "codex", "fresh": true, "state": whole(json!({ "pendingTurns": 1 })) }] } }))).unwrap();
        let mut ana = chat.of_member("a").unwrap();
        assert_eq!(ana.keep_up(&chat, "a", &first), Changed { before: 0, after: 2, touched: vec![0, 1], whole: true });
        assert!(ana.talk.working() && ana.provider == Provider::Codex);
        let grown = chat.apply(patch(json!({ "stream": 1, "items": { "length": 3, "grow": [[2, " ya"]] } }))).unwrap();
        assert_eq!(ana.keep_up(&chat, "a", &grown), Changed { before: 2, after: 2, touched: vec![1], whole: false });
        assert!(matches!(&ana.talk.state.items[1], ChatItem::Text(text) if text.text == "Voy ya"));
        // Al rehacerse el hilo, lo que cambió de sitio se vuelve a copiar aunque no conste como cambiado.
        let cut = chat.apply(patch(json!({ "stream": 1, "items": { "length": 1, "set": [[0, reply("a::r", "Voy ya")]] } }))).unwrap();
        assert_eq!(ana.keep_up(&chat, "a", &cut), Changed { before: 2, after: 1, touched: vec![0], whole: true });
        assert!(chat.of_member("nadie").is_none());
    }
}
