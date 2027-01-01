//! Cómo va un chat, para quien lo muestra desde otro programa: la ventana de Trex.
//!
//! [`Mirror`] recuerda lo último que contó y cada vez dice solo lo que cambió. El primer envío tiene la misma
//! forma que los demás: es lo que cambia desde un chat vacío. Así quien lo recibe (`src/serverChat.ts`) tiene una
//! sola forma de aplicarlo, y lo que no cambió conserva su identidad y no se vuelve a pintar.
use std::future::Future;
use std::sync::Arc;
use std::task::Poll;

use serde::Serialize;
use serde_json::{json, Map, Value};
use tokio::sync::watch;

use super::{Carried, Chat, Turns};
use crate::chat::subagents::NativeChild;
use crate::chat::terminals::TerminalSnapshot;
use crate::chat::{ChatItem, ChatState, TextItem};
use crate::group::GroupSession;
use crate::queue::QueueSnapshot;
use crate::session::{ChatSession, SessionExtras};

type Changes = Vec<watch::Receiver<u64>>;
type Fields = Map<String, Value>;

/// La cola tal como la muestra el chat.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
struct Queue { snapshot: QueueSnapshot, ready: bool, error: Option<String> }

pub struct Mirror {
    chat: Arc<Chat>,
    changes: Changes,
    /// Cuántas veces contó algo. Quien pidió una acción sabe con esto cuándo ya ve su efecto.
    seen: u64,
    items: Vec<ChatItem>,
    told: Told,
    group: Option<Group>,
    /// El contexto de otro chat que tiene que entregar.
    carried: Option<Carried>,
    /// Los archivos que cambiaron en cada respuesta.
    observed: Turns,
}

/// Lo último que se contó de una conversación, menos los elementos del hilo, que se comparan uno a uno.
#[derive(Default)]
struct Told {
    state: Option<ChatState>,
    queue: Queue,
    terminals: Option<TerminalSnapshot>,
    subagents: Vec<NativeChild>,
    auto_compact_at: Option<u64>,
    extras: SessionExtras,
}

/// Lo que además se cuenta de una sala o de un equipo.
struct Group { session: Arc<dyn GroupSession>, title: String, saved: Fields, view: Fields, talks: Vec<Talk> }

/// Una de sus conversaciones. Su hilo no viaja: es la parte del hilo conjunto cuyos ids empiezan por el suyo.
struct Talk { id: String, label: String, session: Arc<dyn ChatSession>, changes: Changes, told: Told }

impl Mirror {
    pub fn new(chat: Arc<Chat>) -> Self {
        let group = chat.group().map(|session| Group { session: session.clone(), title: String::new(), saved: Map::new(), view: Map::new(), talks: Vec::new() });
        let mut changes = changes_of(&**chat.session());
        changes.push(chat.notes());
        Self { changes, chat, seen: 0, items: Vec::new(), told: Told::default(), group, carried: None, observed: Turns::new() }
    }

    /// Lo que hay que esperar para que [`Mirror::next`] pueda tener algo que contar. En un grupo cambia con sus
    /// miembros: se pide otra vez después de cada `next`.
    pub fn changes(&self) -> Changes {
        let talks = self.group.iter().flat_map(|group| &group.talks).flat_map(|talk| &talk.changes);
        self.changes.iter().chain(talks).cloned().collect()
    }

    /// Espera a que cambie alguno.
    pub async fn changed(changes: &mut [watch::Receiver<u64>]) {
        let mut waits: Vec<_> = changes.iter_mut().map(|changes| Box::pin(async move { if changes.changed().await.is_err() { std::future::pending::<()>().await } })).collect();
        std::future::poll_fn(|context| if waits.iter_mut().any(|wait| wait.as_mut().poll(context).is_ready()) { Poll::Ready(()) } else { Poll::Pending }).await;
    }

    pub fn seen(&self) -> u64 { self.seen }

    /// Lo que cambió desde la vez anterior; nada si sigue igual.
    pub fn next(&mut self) -> Option<Value> {
        for changes in &mut self.changes { changes.mark_unchanged(); }
        let session = self.chat.session().clone();
        let mut patch = Map::new();
        let (state, items) = { let known = &mut self.items; session.read(|state| (without_items(state), changed_items(known, &state.items))) };
        self.told.tell(&*session, state, &mut patch);
        if let Some(items) = items { patch.insert("items".into(), items); }
        if let Some(group) = &mut self.group {
            // A una sala le pone nombre su primera tarea, y eso se decide aquí.
            let title = self.chat.title();
            if title != group.title { patch.insert("title".into(), json!(title)); group.title = title; }
            group.tell(&mut patch);
        }
        let carried = self.chat.carried();
        if carried != self.carried { patch.insert("handoff".into(), json!(carried)); self.carried = carried; }
        let observed = self.chat.observed();
        if observed != self.observed {
            patch.insert("observed".into(), observed.iter().filter(|(turn, files)| self.observed.get(*turn) != Some(files)).map(|(turn, files)| (turn.clone(), json!(files))).collect());
            self.observed = observed;
        }
        if patch.is_empty() { return None; }
        self.seen += 1;
        patch.insert("seen".into(), json!(self.seen));
        Some(Value::Object(patch))
    }
}

fn changes_of(session: &dyn ChatSession) -> Changes {
    [Some(session.changes()), Some(session.queue().changes()), session.terminals().map(|terminals| terminals.changes()), session.subagents().map(|children| children.changes())]
        .into_iter().flatten().collect()
}

impl Told {
    /// Añade a `patch` lo que cambió. `state` es el de la sesión, sin su hilo.
    fn tell(&mut self, session: &dyn ChatSession, state: ChatState, patch: &mut Fields) {
        let first = self.state.is_none();
        if self.state.as_ref() != Some(&state) {
            let (before, now) = (self.state.as_ref().map(object).unwrap_or_default(), object(&state));
            let gone: Vec<&String> = before.keys().filter(|name| !now.contains_key(*name)).collect();
            if !gone.is_empty() { patch.insert("gone".into(), json!(gone)); }
            patch.insert("state".into(), Value::Object(now.into_iter().filter(|(name, value)| before.get(name) != Some(value)).collect()));
            self.state = Some(state);
        }

        let queue = session.queue();
        let queue = Queue { snapshot: queue.snapshot(), ready: queue.ready(), error: queue.error() };
        if first || queue != self.queue { patch.insert("queue".into(), json!(queue)); self.queue = queue; }

        let terminals = session.terminals().map(|terminals| terminals.snapshot());
        if first || terminals != self.terminals { patch.insert("terminals".into(), json!(terminals)); self.terminals = terminals; }

        if let Some(children) = session.subagents().and_then(|children| children.inspect(|children| changed_children(&mut self.subagents, children))) { patch.insert("subagents".into(), children); }

        let auto_compact_at = session.auto_compact_at();
        if first || auto_compact_at != self.auto_compact_at { patch.insert("autoCompactAt".into(), json!(auto_compact_at)); self.auto_compact_at = auto_compact_at; }

        let extras = session.extras();
        if first || extras != self.extras { patch.insert("extras".into(), json!(extras)); self.extras = extras; }
    }
}

impl Group {
    fn tell(&mut self, patch: &mut Fields) {
        let (saved, view) = (self.session.saved(), self.session.view());
        let (field, saved, view) = (saved.field, changed_fields(&mut self.saved, saved.value), changed_fields(&mut self.view, view));
        if saved.is_some() || view.is_some() {
            let mut group = json!({ "field": field });
            if let Some(saved) = saved { group["saved"] = saved; }
            if let Some(view) = view { group["view"] = view; }
            patch.insert("group".into(), group);
        }

        let mut before = std::mem::take(&mut self.talks);
        let order: Vec<String> = before.iter().map(|talk| talk.id.clone()).collect();
        let mut set = Vec::new();
        for member in self.session.members() {
            // Si su asistente se volvió a arrancar es otra conversación: se cuenta entera.
            let known = before.iter().position(|talk| talk.id == member.id && Arc::ptr_eq(&talk.session, &member.session)).map(|at| before.swap_remove(at));
            let mut told = Map::new();
            let mut talk = match known {
                Some(mut talk) => { for changes in &mut talk.changes { changes.mark_unchanged(); } talk }
                None => {
                    told.insert("fresh".into(), Value::Bool(true));
                    told.insert("provider".into(), json!(member.session.provider()));
                    Talk { id: member.id, label: String::new(), changes: changes_of(&*member.session), session: member.session, told: Told::default() }
                }
            };
            if talk.label != member.label { told.insert("label".into(), json!(member.label)); talk.label = member.label; }
            let state = talk.session.read(without_items);
            talk.told.tell(&*talk.session, state, &mut told);
            if !told.is_empty() { told.insert("id".into(), json!(talk.id)); set.push(Value::Object(told)); }
            self.talks.push(talk);
        }
        let now: Vec<&String> = self.talks.iter().map(|talk| &talk.id).collect();
        if !set.is_empty() || !now.iter().copied().eq(&order) { patch.insert("members".into(), json!({ "order": now, "set": set })); }
    }
}

/// Lo que cambió entre dos objetos, campo a campo. De una lista que solo creció (el orden del hilo de una sala,
/// que puede tener miles de entradas) viaja lo que se añadió.
fn changed_fields(known: &mut Fields, now: Value) -> Option<Value> {
    let Value::Object(now) = now else { return None };
    if *known == now { return None; }
    let (mut set, mut more) = (Map::new(), Map::new());
    for (name, value) in &now {
        match (known.get(name), value) {
            (Some(before), value) if before == value => {}
            (Some(Value::Array(before)), Value::Array(value)) if !before.is_empty() && value.starts_with(before) => { more.insert(name.clone(), json!(value[before.len()..])); }
            _ => { set.insert(name.clone(), value.clone()); }
        }
    }
    let gone: Vec<&String> = known.keys().filter(|name| !now.contains_key(*name)).collect();
    let mut changed = Map::new();
    if !gone.is_empty() { changed.insert("gone".into(), json!(gone)); }
    if !set.is_empty() { changed.insert("set".into(), Value::Object(set)); }
    if !more.is_empty() { changed.insert("more".into(), Value::Object(more)); }
    *known = now;
    Some(Value::Object(changed))
}

fn object(state: &ChatState) -> Map<String, Value> {
    let Ok(Value::Object(mut fields)) = serde_json::to_value(state) else { return Map::new() };
    fields.shift_remove("items");
    fields
}

/// Campo a campo a propósito: uno nuevo en [`ChatState`] no compila hasta que alguien decide aquí si viaja.
fn without_items(state: &ChatState) -> ChatState {
    ChatState {
        items: Vec::new(),
        pending_turns: state.pending_turns,
        pending_message_ids: state.pending_message_ids.clone(),
        interrupted_message_ids: state.interrupted_message_ids.clone(),
        active_message_ids: state.active_message_ids.clone(),
        completed_turn_ids: state.completed_turn_ids.clone(),
        last_completion: state.last_completion.clone(),
        turn_item_start: state.turn_item_start,
        turn_started_at: state.turn_started_at,
        session_id: state.session_id.clone(),
        turn_id: state.turn_id.clone(),
        turn_diff: state.turn_diff.clone(),
        model: state.model.clone(),
        models: state.models.clone(),
        model_choice: state.model_choice.clone(),
        effort: state.effort.clone(),
        effort_choice: state.effort_choice.clone(),
        fast: state.fast,
        fast_choice: state.fast_choice,
        permission_mode: state.permission_mode.clone(),
        mode_choice: state.mode_choice.clone(),
        commands: state.commands.clone(),
        agents: state.agents.clone(),
        skills: state.skills.clone(),
        usage: state.usage.clone(),
        plan: state.plan.clone(),
        cost_usd: state.cost_usd,
        api_usage: state.api_usage.clone(),
        turn_usage_base: state.turn_usage_base.clone(),
        stream: state.stream.clone(),
        queued_after_interrupt: state.queued_after_interrupt.clone(),
        history_count: state.history_count,
        process: state.process,
        exit_code: state.exit_code,
        stderr: state.stderr.clone(),
    }
}

/// Pone `known` al día y dice qué cambió. Del texto que va llegando solo viaja lo nuevo.
fn changed_items(known: &mut Vec<ChatItem>, now: &[ChatItem]) -> Option<Value> {
    let (mut set, mut grow, shorter) = (Vec::new(), Vec::new(), known.len() > now.len());
    known.truncate(now.len());
    for (at, item) in now.iter().enumerate() {
        match known.get_mut(at) {
            Some(before) if before == item => {}
            Some(before) => match more_text(before, item) {
                Some(more) => { grow.push(json!([at, more])); text_of(before).expect("tiene texto").text.push_str(more); }
                None => { set.push(json!([at, item])); *before = item.clone(); }
            },
            None => { set.push(json!([at, item])); known.push(item.clone()); }
        }
    }
    if set.is_empty() && grow.is_empty() && !shorter { return None; }
    let mut changed = json!({ "length": now.len() });
    if !set.is_empty() { changed["set"] = json!(set); }
    if !grow.is_empty() { changed["grow"] = json!(grow); }
    Some(changed)
}

fn text_of(item: &mut ChatItem) -> Option<&mut TextItem> {
    match item { ChatItem::Text(item) | ChatItem::Thinking(item) => Some(item), _ => None }
}

/// Lo que se añadió al final, si es lo único distinto.
fn more_text<'a>(before: &ChatItem, now: &'a ChatItem) -> Option<&'a str> {
    let (before, now) = match (before, now) {
        (ChatItem::Text(before), ChatItem::Text(now)) | (ChatItem::Thinking(before), ChatItem::Thinking(now)) => (before, now),
        _ => return None,
    };
    if before.id != now.id || before.message_id != now.message_id || before.done != now.done { return None; }
    now.text.strip_prefix(before.text.as_str())
}

fn changed_children(known: &mut Vec<NativeChild>, now: &[NativeChild]) -> Option<Value> {
    if known == now { return None; }
    let set: Vec<&NativeChild> = now.iter().filter(|child| !known.contains(child)).collect();
    let changed = json!({ "order": now.iter().map(|child| &child.id).collect::<Vec<_>>(), "set": set });
    *known = now.to_vec();
    Some(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Tone;

    fn text(id: &str, text: &str, done: bool) -> ChatItem { ChatItem::Text(TextItem { id: id.into(), message_id: "m".into(), text: text.into(), done }) }

    #[test]
    fn only_what_is_new_of_a_growing_text_travels() {
        let mut known = Vec::new();
        assert_eq!(changed_items(&mut known, &[]), None);
        let first = [text("a", "Hola", false)];
        assert_eq!(changed_items(&mut known, &first), Some(json!({ "length": 1, "set": [[0, first[0]]] })));
        assert_eq!(changed_items(&mut known, &first), None);
        let grown = [text("a", "Hola, ¿qué tal?", false)];
        assert_eq!(changed_items(&mut known, &grown), Some(json!({ "length": 1, "grow": [[0, ", ¿qué tal?"]] })));
        assert_eq!(known, grown);
        // Al terminar, o si el texto se rehace, viaja entero.
        for now in [text("a", "Hola, ¿qué tal?", true), text("a", "Adiós", true)] {
            assert_eq!(changed_items(&mut known, std::slice::from_ref(&now)), Some(json!({ "length": 1, "set": [[0, now]] })));
        }
    }

    #[test]
    fn of_a_list_that_only_grew_travels_what_was_added() {
        let mut known = Map::new();
        assert_eq!(changed_fields(&mut known, json!({ "phase": "idle", "order": ["a"], "plan": 1 })), Some(json!({ "set": { "phase": "idle", "order": ["a"], "plan": 1 } })));
        assert_eq!(changed_fields(&mut known, json!({ "phase": "idle", "order": ["a"], "plan": 1 })), None);
        assert_eq!(changed_fields(&mut known, json!({ "phase": "idle", "order": ["a", "b", "c"] })), Some(json!({ "gone": ["plan"], "more": { "order": ["b", "c"] } })));
        assert_eq!(changed_fields(&mut known, json!({ "phase": "planning", "order": ["a", "c"] })), Some(json!({ "set": { "phase": "planning", "order": ["a", "c"] } })));
    }

    #[test]
    fn a_shorter_thread_is_cut_and_an_inserted_item_moves_the_rest() {
        let (a, b, c) = (text("a", "1", true), text("b", "2", true), ChatItem::notice("c", Tone::Info, "3"));
        let mut known = vec![a.clone(), c.clone()];
        assert_eq!(changed_items(&mut known, std::slice::from_ref(&a)), Some(json!({ "length": 1 })));
        known.push(c.clone());
        assert_eq!(changed_items(&mut known, &[a.clone(), b.clone(), c.clone()]), Some(json!({ "length": 3, "set": [[1, b], [2, c]] })));
    }
}
