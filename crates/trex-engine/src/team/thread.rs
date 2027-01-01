//! El hilo conjunto del equipo: los de todos sus miembros en uno, en el orden en que se vieron. De `mergeTeamItems` y
//! `teamCombinedState`, en `src/agentTeam.ts`.
//!
//! Cada elemento lleva delante el id de su miembro («principal::m1»): dos asistentes pueden usar los mismos ids. El orden se
//! guarda con el equipo, porque al recuperar los historiales cada uno trae solo el suyo.
//!
//! El hilo puede tener miles de elementos y se consulta con cada palabra que llega. Por eso está siempre mezclado y, cuando
//! cambia un miembro, solo se tocan los elementos distintos. Si cambió algo más que el final (se cargó un historial, se
//! empezó otra conversación), se vuelve a mezclar entero.
use std::collections::{HashMap, HashSet};
use std::mem::discriminant;
use std::sync::LazyLock;

use regex::Regex;

use crate::chat::{ChatCompletion, ChatItem, ChatState, PermissionItem};
use crate::text::{is_space, len16};

/// Elementos nuevos de una vez a partir de los que compensa mezclarlo todo.
const MANY: usize = 64;
/// Un elemento que no se enseña: su id no vale o hay otro después con el mismo.
const HIDDEN: usize = usize::MAX;

/// Un bloque de texto: su número cambia al recargar el historial, así que en el hilo cuenta el orden y no el número.
static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^:]+::.+:(?:text|thinking)):[0-9]+(?::[0-9]+)?$").expect("expresión fija"));

/// Un elemento de un miembro, tal como se vio la última vez.
struct Record {
    /// El id que tiene en su sesión.
    id: String,
    /// El que tiene en el hilo conjunto.
    key: String,
    /// Dónde está en el hilo conjunto.
    at: usize,
    /// Es un bloque de texto numerado.
    block: bool,
    /// Es un texto que se llama igual que su mensaje, aunque parezca un bloque.
    native: bool,
    /// El final de una respuesta del historial, que va detrás de lo que cierra.
    history_turn: bool,
}

/// La parte de un miembro.
#[derive(Default)]
struct Lane {
    member: String,
    records: Vec<Record>,
    history_count: usize,
    pending_turns: usize,
    pending: Vec<String>,
    active: Vec<String>,
    interrupted: Vec<String>,
}

pub struct JointThread {
    /// El estado del principal con el hilo y la actividad de todos.
    state: ChatState,
    lanes: Vec<Lane>,
    /// El último resultado del principal, con los ids de su sesión.
    completion: Option<ChatCompletion>,
    /// Un subagente trabaja mientras el principal, que también edita, espera: el chat sigue ocupado.
    held: bool,
}

impl JointThread {
    /// Un hilo vacío. El primer miembro es el principal.
    pub fn new<'a>(members: impl Iterator<Item = &'a str>) -> Self {
        let lanes = members.map(|member| Lane { member: member.into(), ..Lane::default() }).collect();
        Self { state: ChatState::new(None, None, None, None), lanes, completion: None, held: false }
    }

    pub fn state(&self) -> &ChatState { &self.state }

    /// De quién es un elemento y cómo se llama en su sesión.
    pub fn owner(&self, item: &str) -> Option<(&str, &str)> {
        let lane = self.lanes.iter().find(|lane| of_member(item, &lane.member).is_some())?;
        let record = lane.records.iter().find(|record| record.at != HIDDEN && record.key == item)?;
        Some((&lane.member, &record.id))
    }

    /// Cuenta que hay un encargo en marcha; `true` si el hilo cambió.
    pub fn hold(&mut self, held: bool) -> bool {
        self.held = held;
        self.count()
    }

    /// Pone al día lo de un miembro y el orden guardado. `true` si algo cambió.
    pub fn absorb(&mut self, member: &str, now: &ChatState, order: &mut Vec<String>) -> bool {
        let Some(at) = self.lanes.iter().position(|lane| lane.member == member) else { return false };
        let updated = self.update(at, now, order);
        let mut changed = updated.unwrap_or(true);
        if updated.is_none() { self.rebuild(at, now, order); }

        let lane = &mut self.lanes[at];
        lane.pending_turns = now.pending_turns;
        for (known, ids) in [(&mut lane.pending, &now.pending_message_ids), (&mut lane.active, &now.active_message_ids), (&mut lane.interrupted, &now.interrupted_message_ids)] {
            known.clear();
            known.extend(ids.iter().map(|id| in_thread(member, id)));
        }
        if at == 0 { changed |= self.copy_master(now, updated.is_none()); }
        changed | self.count()
    }

    /// Los cambios de siempre: un texto que crece, un elemento que termina, otros nuevos al final. `None` si es otra cosa.
    fn update(&mut self, at: usize, now: &ChatState, order: &mut Vec<String>) -> Option<bool> {
        let (lane, items) = (&mut self.lanes[at], &mut self.state.items);
        let known = lane.records.len();
        let more = now.items.get(known..)?;
        if now.history_count != lane.history_count || known < lane.history_count && !more.is_empty() || more.len() > MANY { return None; }
        let mut changed = false;
        for (record, item) in lane.records.iter_mut().zip(&now.items) {
            if record.id != item.id() { return None; }
            let Some(shown) = items.get_mut(record.at) else { continue };
            changed |= refresh(shown, item, &lane.member, record)?;
        }
        for item in more {
            let mut record = Record::new(&lane.member, item);
            if valid_item(&record.id) {
                if lane.records.iter().any(|known| known.id == record.id) { return None; }
                if record.block { record.number(lane.records.iter().filter(|known| known.block && same_block(&known.key, &record.key)).count()); }
                // Ya tenía un sitio en el orden, o parece un bloque y no lo es.
                if order.contains(&record.key) || !record.block && !record.native && BLOCK.is_match(&record.key) { return None; }
                record.at = items.len();
                items.push(presented(item, &lane.member, &record.key));
                order.push(record.key.clone());
            }
            lane.records.push(record);
            changed = true;
        }
        Some(changed)
    }

    fn rebuild(&mut self, at: usize, now: &ChatState, order: &mut Vec<String>) {
        let lane = &mut self.lanes[at];
        lane.history_count = now.history_count;
        lane.records = records(&lane.member, &now.items);
        // El orden mezclado vuelve a entrar hasta que ya no cambia: así lo guardado es siempre lo que se ve.
        for _ in 0..3 {
            let merged = merge_order(&self.lanes, order);
            let settled = merged == *order;
            *order = merged;
            if settled { break; }
        }

        let mut shown: Vec<Option<ChatItem>> = std::mem::take(&mut self.state.items).into_iter().map(Some).collect();
        let mut current = HashMap::new();
        for (index, lane) in self.lanes.iter().enumerate() {
            for (position, record) in lane.records.iter().enumerate() { if valid_item(&record.id) { current.insert(record.key.clone(), (index, position)); } }
        }
        let places: Vec<(usize, usize)> = order.iter().filter_map(|key| current.remove(key)).collect();
        let mut items = Vec::with_capacity(places.len());
        for &(index, position) in &places {
            let (lane, record) = (&self.lanes[index], &self.lanes[index].records[position]);
            let kept = if index == at { None } else { shown.get_mut(record.at).and_then(Option::take) };
            items.push(kept.or_else(|| (index == at).then(|| presented(&now.items[position], &lane.member, &record.key))));
        }
        for record in self.lanes.iter_mut().flat_map(|lane| &mut lane.records) { record.at = HIDDEN; }
        for (item, (index, position)) in items.into_iter().zip(places) {
            let Some(item) = item else { continue };
            self.lanes[index].records[position].at = self.state.items.len();
            self.state.items.push(item);
        }
    }

    /// Lo que cuentan entre todos.
    fn count(&mut self) -> bool {
        let state = &mut self.state;
        let turns = self.lanes.iter().map(|lane| lane.pending_turns).sum::<usize>().max(usize::from(self.held));
        let history = self.lanes.iter().map(|lane| lane.history_count).sum::<usize>().min(state.items.len());
        let mut changed = set(&mut state.pending_turns, &turns) | set(&mut state.history_count, &history);
        let all = |ids: fn(&Lane) -> &Vec<String>| self.lanes.iter().flat_map(ids).cloned().collect::<Vec<_>>();
        changed |= set(&mut state.pending_message_ids, &all(|lane| &lane.pending));
        changed |= set(&mut state.active_message_ids, &all(|lane| &lane.active));
        changed | set(&mut state.interrupted_message_ids, &all(|lane| &lane.interrupted))
    }

    /// Lo demás es del principal. Campo a campo a propósito: uno nuevo no compila hasta que alguien decide aquí de quién es.
    fn copy_master(&mut self, now: &ChatState, rebuilt: bool) -> bool {
        let ChatState {
            items: _, pending_turns: _, pending_message_ids: _, interrupted_message_ids: _, active_message_ids: _, history_count: _,
            completed_turn_ids, last_completion, turn_item_start, turn_started_at, session_id, turn_id, turn_diff, model, models, model_choice, effort, effort_choice,
            fast, fast_choice, permission_mode, mode_choice, commands, agents, skills, usage, plan, cost_usd, api_usage, turn_usage_base, stream, queued_after_interrupt,
            process, exit_code, stderr,
        } = now;
        let state = &mut self.state;
        let mut changed = set(&mut state.completed_turn_ids, completed_turn_ids) | set(&mut state.turn_item_start, turn_item_start) | set(&mut state.turn_started_at, turn_started_at)
            | set(&mut state.session_id, session_id) | set(&mut state.turn_id, turn_id) | set(&mut state.turn_diff, turn_diff) | set(&mut state.model, model)
            | set(&mut state.models, models) | set(&mut state.model_choice, model_choice) | set(&mut state.effort, effort) | set(&mut state.effort_choice, effort_choice)
            | set(&mut state.fast, fast) | set(&mut state.fast_choice, fast_choice) | set(&mut state.permission_mode, permission_mode) | set(&mut state.mode_choice, mode_choice)
            | set(&mut state.commands, commands) | set(&mut state.agents, agents) | set(&mut state.skills, skills) | set(&mut state.usage, usage) | set(&mut state.plan, plan)
            | set(&mut state.cost_usd, cost_usd) | set(&mut state.api_usage, api_usage) | set(&mut state.turn_usage_base, turn_usage_base) | set(&mut state.stream, stream)
            | set(&mut state.queued_after_interrupt, queued_after_interrupt) | set(&mut state.process, process) | set(&mut state.exit_code, exit_code) | set(&mut state.stderr, stderr);
        if set(&mut self.completion, last_completion) || rebuilt {
            let lane = &self.lanes[0];
            let completion = last_completion.as_ref().map(|completion| {
                let done: HashSet<&str> = completion.item_ids.iter().map(String::as_str).collect();
                ChatCompletion {
                    id: in_thread(&lane.member, &completion.id),
                    status: completion.status,
                    message_ids: completion.message_ids.iter().map(|id| in_thread(&lane.member, id)).collect(),
                    item_ids: lane.records.iter().filter(|record| record.at != HIDDEN && done.contains(record.id.as_str())).map(|record| record.key.clone()).collect(),
                }
            });
            changed |= set(&mut state.last_completion, &completion);
        }
        changed
    }
}

/// Copia un valor si es distinto.
fn set<T: Clone + PartialEq>(known: &mut T, now: &T) -> bool {
    let changed = known != now;
    if changed { known.clone_from(now); }
    changed
}

fn in_thread(member: &str, id: &str) -> String { format!("{member}::{id}") }

/// El id que tiene en su sesión algo de ese miembro.
fn of_member<'a>(key: &'a str, member: &str) -> Option<&'a str> { key.strip_prefix(member)?.strip_prefix("::") }

fn valid_item(id: &str) -> bool { !id.is_empty() && len16(id) <= 512 && !id.contains(|letter: char| is_space(letter) || letter <= '\u{1f}' || letter == '\u{7f}') }

/// `3` o `3:1`, el número de un bloque.
fn block_number(text: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match text.split_once(':') { Some((first, second)) => digits(first) && digits(second), None => digits(text) }
}

/// Dos bloques del mismo mensaje y del mismo tipo: solo cambia el número del final.
fn same_block(a: &str, b: &str) -> bool { a.rsplit_once(':').map(|(name, _)| name) == b.rsplit_once(':').map(|(name, _)| name) }

impl Record {
    /// El número de un bloque queda por poner: depende de los que tiene delante.
    fn new(member: &str, item: &ChatItem) -> Self {
        let id = item.id().to_string();
        let mut record = Self { key: in_thread(member, &id), at: HIDDEN, block: false, native: false, history_turn: matches!(item, ChatItem::Turn(_)) && id.starts_with("history-t-"), id };
        let (text, kind) = match item { ChatItem::Text(text) => (text, "text"), ChatItem::Thinking(text) => (text, "thinking"), _ => return record };
        if !valid_item(&record.id) { return record; }
        record.native = record.id == text.message_id;
        let number = record.id.strip_prefix(text.message_id.as_str()).and_then(|rest| rest.strip_prefix(':')).and_then(|rest| rest.strip_prefix(kind)).and_then(|rest| rest.strip_prefix(':'));
        record.block = !record.native && number.is_some_and(block_number);
        if record.block { record.key = format!("{member}::{}:{kind}:", text.message_id); }
        record
    }

    fn number(&mut self, ordinal: usize) { self.key += &ordinal.to_string(); }
}

fn records(member: &str, items: &[ChatItem]) -> Vec<Record> {
    let (mut counts, mut numbered) = (HashMap::<String, usize>::new(), HashMap::<String, String>::new());
    items.iter().map(|item| {
        let mut record = Record::new(member, item);
        if !record.block { return record; }
        match numbered.get(&record.id) {
            Some(key) => record.key.clone_from(key),
            None => {
                let count = counts.entry(record.key.clone()).or_default();
                record.number(*count);
                *count += 1;
                numbered.insert(record.id.clone(), record.key.clone());
            }
        }
        record
    }).collect()
}

/// Dónde va cada elemento: los que ya tenían sitio lo conservan, los de un historial se colocan junto a sus vecinos y los
/// nuevos van al final. Conserva también el sitio de los que ahora no están: su historial puede no haberse cargado aún.
fn merge_order(lanes: &[Lane], order: &[String]) -> Vec<String> {
    let native: HashSet<&str> = lanes.iter().flat_map(|lane| &lane.records).filter(|record| record.native).map(|record| record.key.as_str()).collect();
    let (mut originals, mut seen, mut counts) = (HashSet::new(), HashSet::new(), HashMap::<&str, usize>::new());
    let mut ledger: Vec<String> = Vec::with_capacity(order.len());
    for raw in order {
        // Sin «::» JavaScript miraba desde la segunda letra.
        let (member, id) = raw.split_once("::").unwrap_or_else(|| (raw, raw.char_indices().nth(1).map_or("", |(at, _)| &raw[at..])));
        if !lanes.iter().any(|lane| lane.member == member) || !valid_item(id) || !originals.insert(raw.as_str()) { continue; }
        let block = if native.contains(raw.as_str()) { None } else { BLOCK.captures(raw).and_then(|parts| parts.get(1)) };
        if block.is_some() && seen.contains(raw) { continue; }
        let key = match block {
            Some(name) => {
                let count = counts.entry(name.as_str()).or_default();
                *count += 1;
                format!("{}:{}", name.as_str(), *count - 1)
            }
            None => raw.clone(),
        };
        if seen.insert(key.clone()) { ledger.push(key); }
    }
    for lane in lanes {
        let mut next = None;
        let mut next_known = vec![None; lane.records.len()];
        for (index, record) in lane.records.iter().enumerate().rev() {
            next_known[index] = next;
            if valid_item(&record.id) && seen.contains(&record.key) { next = Some(record.key.as_str()); }
        }
        // El anterior y dónde quedó, si se acaba de colocar: así un historial entero no se busca elemento a elemento.
        let mut previous: Option<(&str, Option<usize>)> = None;
        for (index, record) in lane.records.iter().enumerate().filter(|(_, record)| valid_item(&record.id)) {
            let mut place = None;
            if seen.insert(record.key.clone()) {
                let find = |key: &str| ledger.iter().position(|known| known == key);
                let before = next_known[index].filter(|_| !(record.history_turn && previous.is_some()));
                let at = if index >= lane.history_count { ledger.len() } else {
                    match (before, previous) {
                        (Some(before), _) => find(before).unwrap_or(ledger.len()),
                        (None, Some((_, Some(at)))) => at + 1,
                        (None, Some((key, None))) => find(key).map_or(ledger.len(), |at| at + 1),
                        (None, None) => ledger.len(),
                    }
                };
                ledger.insert(at, record.key.clone());
                place = Some(at);
            }
            previous = Some((&record.key, place));
        }
    }
    ledger
}

/// Un elemento con los ids del hilo conjunto.
fn presented(item: &ChatItem, member: &str, key: &str) -> ChatItem {
    let mut item = item.clone();
    match &mut item {
        ChatItem::Text(text) | ChatItem::Thinking(text) => text.message_id = in_thread(member, &text.message_id),
        ChatItem::Permission(permission) => permission.tool_use_id = permission.tool_use_id.as_deref().filter(|id| !id.is_empty()).map(|id| in_thread(member, id)),
        ChatItem::User(_) | ChatItem::Tool(_) | ChatItem::Notice(_) | ChatItem::Turn(_) => {}
    }
    *id_of(&mut item) = key.into();
    item
}

fn id_of(item: &mut ChatItem) -> &mut String {
    match item {
        ChatItem::User(item) => &mut item.id,
        ChatItem::Text(item) | ChatItem::Thinking(item) => &mut item.id,
        ChatItem::Tool(item) => &mut item.id,
        ChatItem::Permission(item) => &mut item.id,
        ChatItem::Notice(item) => &mut item.id,
        ChatItem::Turn(item) => &mut item.id,
    }
}

/// Pone al día un elemento que sigue siendo el mismo: `Some(false)` si ya lo estaba y `None` si ahora es otro. Del texto que
/// va llegando solo se copia lo nuevo.
fn refresh(shown: &mut ChatItem, item: &ChatItem, member: &str, record: &mut Record) -> Option<bool> {
    if discriminant(shown) != discriminant(item) { return None; }
    let same = match (&mut *shown, item) {
        (ChatItem::Text(shown), ChatItem::Text(item)) | (ChatItem::Thinking(shown), ChatItem::Thinking(item)) => {
            if of_member(&shown.message_id, member) != Some(&item.message_id) { return None; }
            let finished = std::mem::replace(&mut shown.done, item.done) != item.done;
            match item.text.strip_prefix(shown.text.as_str()) {
                Some("") => return Some(finished),
                Some(more) => shown.text.push_str(more),
                None => shown.text.clone_from(&item.text),
            }
            return Some(true);
        }
        (ChatItem::Permission(shown), ChatItem::Permission(item)) => {
            let PermissionItem { id: _, tool_name, tool_use_id, input, description, suggestions, state, patch, request } = item;
            shown.state == *state && shown.tool_name == *tool_name && shown.tool_use_id.as_deref().and_then(|id| of_member(id, member)) == tool_use_id.as_deref().filter(|id| !id.is_empty())
                && shown.description == *description && shown.input == *input && shown.suggestions == *suggestions && shown.patch == *patch && shown.request == *request
        }
        (shown, item) => {
            // Con el id de su sesión se puede comparar entero, sin copiarlo.
            std::mem::swap(id_of(shown), &mut record.id);
            let same = shown == item;
            std::mem::swap(id_of(shown), &mut record.id);
            same
        }
    };
    if !same { *shown = presented(item, member, &record.key); }
    Some(!same)
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::chat::{CompletionStatus, ContextUsage, Tone};

    const MEMBERS: [&str; 3] = ["principal", "implement", "review"];

    fn state(items: Value) -> ChatState { ChatState { items: serde_json::from_value(items).unwrap(), ..ChatState::new(None, None, None, None) } }
    fn history(items: Value) -> ChatState { let state = state(items); ChatState { history_count: state.items.len(), ..state } }
    fn user(id: &str) -> Value { json!({ "kind": "user", "id": id, "text": id, "images": 0, "previews": [] }) }
    fn text(id: &str, message: &str, body: &str) -> Value { json!({ "kind": "text", "id": id, "messageId": message, "text": body, "final": true }) }
    fn said(id: &str) -> Value { text(id, id, id) }
    fn permission(state: &str) -> Value {
        json!({ "kind": "permission", "id": "same", "toolUseId": "tool", "toolName": "Write", "input": { "file_path": "a.ts" }, "state": state, "suggestions": [], "description": "" })
    }

    fn thread() -> JointThread { JointThread::new(MEMBERS.into_iter()) }
    fn merged(sessions: &[(&str, &ChatState)], order: &mut Vec<String>) -> JointThread {
        let mut thread = thread();
        for (member, state) in sessions { thread.absorb(member, state, order); }
        thread
    }
    fn ids(thread: &JointThread) -> Vec<&str> { thread.state().items.iter().map(ChatItem::id).collect() }
    fn owned(ids: &[&str]) -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() }

    #[test]
    fn three_assistants_can_use_the_same_ids() {
        let own = state(json!([user("user"), permission("pending"), said("answer")]));
        let mut order = Vec::new();
        let thread = merged(&MEMBERS.map(|member| (member, &own)), &mut order);
        assert_eq!(thread.state().items.len(), 9);
        for member in MEMBERS {
            let id = format!("{member}::same");
            assert_eq!(thread.owner(&id), Some((member, "same")));
            let shown = thread.state().items.iter().find(|item| item.id() == id).and_then(ChatItem::as_permission).unwrap();
            assert_eq!(shown.tool_use_id, Some(format!("{member}::tool")));
        }
        assert_eq!((thread.owner("principal::otro"), thread.owner("nadie::same"), thread.owner("principal")), (None, None, None));
        let again = merged(&MEMBERS.map(|member| (member, &own)), &mut order.clone());
        assert_eq!(again.state(), thread.state());
    }

    #[test]
    fn a_history_that_arrives_late_takes_its_place() {
        let mut order = owned(&["principal::old-user", "principal::plan", "implement::local-user", "implement::result", "review::findings", "principal::close"]);
        let (main, late, review) = (state(json!([said("plan"), said("close")])), history(json!([user("native-user"), said("result")])), state(json!([said("findings")])));
        let thread = merged(&[("principal", &main), ("implement", &late), ("review", &review)], &mut order);
        assert_eq!(ids(&thread), ["principal::plan", "implement::native-user", "implement::result", "review::findings", "principal::close"]);
        assert!(order.contains(&"implement::local-user".to_string()));
        let before = order.clone();
        merged(&[("principal", &main), ("implement", &late), ("review", &review)], &mut order);
        assert_eq!(order, before);
    }

    #[test]
    fn a_reloaded_conversation_keeps_its_place_with_other_block_numbers() {
        let block = |n: u32, body: &str| text(&format!("msg-1:text:{n}"), "msg-1", body);
        let thinking = json!({ "kind": "thinking", "id": "msg-1:thinking:0", "messageId": "msg-1", "text": "Pienso", "final": true });
        let live = state(json!([user("local"), thinking, block(1, "A"), block(3, "B")]));
        let mut order = Vec::new();
        let thread = merged(&[("principal", &live), ("implement", &state(json!([said("hecho")])))], &mut order);
        assert_eq!(ids(&thread), ["principal::local", "principal::msg-1:thinking:0", "principal::msg-1:text:0", "principal::msg-1:text:1", "implement::hecho"]);
        let turn = json!({ "kind": "turn", "id": "history-t-1", "durationMs": 5 });
        let reloaded = history(json!([user("native"), thinking, text("msg-1:text:1:0", "msg-1", "A"), text("msg-1:text:2:0", "msg-1", "B"), turn]));
        let thread = merged(&[("principal", &reloaded), ("implement", &state(json!([said("hecho")])))], &mut order);
        assert_eq!(ids(&thread), ["principal::native", "principal::msg-1:thinking:0", "principal::msg-1:text:0", "principal::msg-1:text:1", "principal::history-t-1", "implement::hecho"]);
        assert_eq!(thread.owner("principal::msg-1:text:1"), Some(("principal", "msg-1:text:2:0")));
    }

    #[test]
    fn the_context_is_of_the_principal_and_the_activity_of_all() {
        let usage = Some(ContextUsage { used: 400, window: Some(1000), ..ContextUsage::default() });
        let done = ChatCompletion { id: "c".into(), status: CompletionStatus::Completed, message_ids: owned(&["same"]), item_ids: owned(&["answer"]) };
        let busy = |turns| ChatState { pending_turns: turns, pending_message_ids: owned(&["same"]), history_count: 1, ..state(json!([user("same"), said("answer")])) };
        let main = ChatState { usage: usage.clone(), last_completion: Some(done), ..busy(1) };
        let worker = ChatState { usage: Some(ContextUsage { used: 900, ..ContextUsage::default() }), ..busy(2) };
        let mut thread = merged(&[("principal", &main), ("implement", &worker)], &mut Vec::new());
        let joint = thread.state();
        assert_eq!((&joint.usage, joint.pending_turns, joint.history_count), (&usage, 3, 2));
        assert_eq!(joint.pending_message_ids, ["principal::same", "implement::same"]);
        let completion = joint.last_completion.clone().unwrap();
        assert_eq!((completion.id, completion.message_ids, completion.item_ids), ("principal::c".into(), owned(&["principal::same"]), owned(&["principal::answer"])));
        assert!(!thread.hold(true) && thread.state().pending_turns == 3);
        let mut quiet = merged(&[("principal", &state(json!([])))], &mut Vec::new());
        assert!(quiet.hold(true) && quiet.state().pending_turns == 1 && quiet.hold(false) && quiet.state().pending_turns == 0);
    }

    #[test]
    fn nothing_changes_when_nothing_changed() {
        let mut order = Vec::new();
        let mut thread = thread();
        let own = state(json!([user("u"), permission("pending"), said("a"), { "kind": "notice", "id": "sin sitio", "tone": "info", "text": "x" }]));
        assert!(thread.absorb("review", &own, &mut order));
        assert!(!thread.absorb("review", &own, &mut order) && !thread.absorb("nadie", &own, &mut order));
        assert_eq!(order, ["review::u", "review::same", "review::a"], "un id con espacios no entra en el hilo");
        assert!(thread.absorb("review", &state(json!([user("u"), permission("allowed"), said("a")])), &mut order));
        assert_eq!(thread.state().items[1].as_permission().unwrap().state, crate::chat::Decision::Allowed);
    }

    /// Un generador con semilla: el mismo recorrido en cada ejecución.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % sides
        }
    }

    #[test]
    fn updating_only_what_changed_gives_the_same_thread_as_merging_it_whole() {
        let mut dice = Dice(7);
        for round in 0..60 {
            let mut states = [state(json!([])), state(json!([])), state(json!([]))];
            let (mut quick, mut quick_order, mut whole_order) = (thread(), Vec::new(), Vec::new());
            for step in 0..60 {
                let member = dice.roll(3);
                let own = &mut states[member];
                let message = format!("m{}", dice.roll(6));
                match dice.roll(9) {
                    0 | 1 => own.items.push(serde_json::from_value(user(&format!("u{step}"))).unwrap()),
                    2 | 3 => {
                        let number = own.items.len();
                        own.items.push(serde_json::from_value(text(&format!("{message}:text:{number}"), &message, "")).unwrap());
                    }
                    4 => own.items.push(serde_json::from_value(said(&format!("s{step}"))).unwrap()),
                    5 | 6 => for item in &mut own.items { if let ChatItem::Text(text) = item { text.text += "más "; } },
                    7 => own.items.push(ChatItem::notice(format!("n{}", dice.roll(8)), Tone::Info, "aviso")),
                    _ => match dice.roll(4) {
                        0 => { own.items.clear(); own.history_count = 0; }
                        1 => { own.items.pop(); own.history_count = own.history_count.min(own.items.len()); }
                        2 => { own.items.insert(0, serde_json::from_value(user(&format!("h{step}"))).unwrap()); own.history_count += 1; }
                        _ => own.history_count = own.items.len(),
                    },
                }
                quick.absorb(MEMBERS[member], &states[member], &mut quick_order);
                let mut whole = thread();
                for (lane, own) in whole.lanes.iter_mut().zip(&states) { lane.records = records(&lane.member, &own.items); lane.history_count = own.history_count; }
                for (index, own) in states.iter().enumerate() { whole.rebuild(index, own, &mut whole_order); }
                assert_eq!(quick_order, whole_order, "vuelta {round}, paso {step}");
                let shown: Vec<&str> = whole_order.iter().map(String::as_str).filter(|key| whole.owner(key).is_some()).collect();
                assert_eq!(ids(&quick), shown, "vuelta {round}, paso {step}");
                for key in shown {
                    let (member, id) = quick.owner(key).unwrap();
                    let own = &states[MEMBERS.iter().position(|known| *known == member).unwrap()];
                    let original = own.items.iter().rev().find(|item| item.id() == id).unwrap();
                    assert_eq!(quick.state().items.iter().find(|item| item.id() == key), Some(&presented(original, member, key)));
                }
            }
        }
    }
}
