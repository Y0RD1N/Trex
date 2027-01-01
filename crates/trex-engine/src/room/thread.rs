//! El hilo conjunto de una sala: los mensajes de los dos agentes, intercalados. De `mergeRoomItems` (`src/agentRoom.ts`).
//!
//! El orden se guarda con la sala, así que no cambia aunque un asistente vuelva a cargar su historial. Un hilo puede
//! tener miles de elementos y megas de texto y se consulta mucho: se conserva ya mezclado y, cuando cambia un agente,
//! [`Thread`] toca solo lo que es distinto.
use std::collections::{HashMap, HashSet};

use super::model::RoomRole;
use crate::chat::{ChatItem, ChatState, NoticeItem, PermissionItem, TextItem, ToolItem, TurnItem, UserItem};
use crate::text::{is_space, len16};

/// Los ids son de los asistentes: UUID y también identificadores compuestos con dos puntos.
fn item_id(id: &str) -> bool { !id.is_empty() && len16(id) <= 512 && !id.chars().any(|letter| is_space(letter) || letter <= '\u{1f}' || letter == '\u{7f}') }

/// Un sitio del hilo guardado: el papel y el id de un elemento.
pub fn ledger_id(id: &str) -> bool { RoomRole::split(id).is_some_and(|(_, id)| item_id(id)) }

/// Quita un `:número` del final.
fn without_number(id: &str) -> Option<&str> {
    let (rest, digits) = id.rsplit_once(':')?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then_some(rest)
}

/// El grupo de un id que se dio contando bloques: `planner::m1:text` en `planner::m1:text:0` y en `planner::m1:text:0:2`.
fn counted_group(id: &str) -> Option<&str> {
    let group = |id: &str| [":text", ":thinking"].iter().any(|kind| RoomRole::split(id).and_then(|(_, id)| id.strip_suffix(kind)).is_some_and(|id| !id.is_empty()));
    let once = without_number(id)?;
    if group(once) { return Some(once); }
    without_number(once).filter(|id| group(id))
}

/// Deja un sitio por elemento. El ordinal cuenta los bloques de un tipo: los registros de Claude pueden dividirlos.
pub fn normalize_order(order: &[&str]) -> Vec<String> { normalize_with(order.iter().copied(), &HashSet::new()) }

fn normalize_with<'a>(order: impl Iterator<Item = &'a str>, native: &HashSet<String>) -> Vec<String> {
    let (mut result, mut seen, mut emitted) = (Vec::new(), HashSet::new(), HashSet::<String>::new());
    let mut counts = HashMap::<&str, usize>::new();
    for original in order.filter(|id| ledger_id(id)) {
        if !seen.insert(original) { continue; }
        let group = counted_group(original).filter(|_| !native.contains(original));
        // Otro nombre de un bloque que ya está con el suyo definitivo.
        if group.is_some() && emitted.contains(original) { continue; }
        let id = match group {
            Some(group) => { let count = counts.entry(group).or_default(); *count += 1; format!("{group}:{}", *count - 1) }
            None => original.to_string(),
        };
        if emitted.insert(id.clone()) { result.push(id); }
    }
    result
}

/// El id con el que se ve cada elemento de un agente. Los bloques de texto llevan su posición entre los de su mensaje.
fn presentation_ids(items: &[ChatItem], role: RoomRole) -> Vec<String> {
    let (mut counts, mut originals) = (HashMap::<String, usize>::new(), HashMap::<String, String>::new());
    items.iter().map(|item| {
        let raw = role.own(item.id());
        let (text, kind) = match item { ChatItem::Text(text) => (text, "text"), ChatItem::Thinking(text) => (text, "thinking"), _ => return raw };
        if !item_id(&text.id) || text.id == text.message_id { return raw; }
        let prefix = format!("{}:{kind}:", text.message_id);
        let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        let counted = text.id.strip_prefix(&prefix).is_some_and(|rest| match rest.split_once(':') { Some((block, part)) => digits(block) && digits(part), None => digits(rest) });
        if !counted { return raw; }
        originals.entry(raw).or_insert_with(|| {
            let count = counts.entry(prefix.clone()).or_default();
            *count += 1;
            role.own(&format!("{prefix}{}", *count - 1))
        }).clone()
    }).collect()
}

/// El estado de cada agente que ya tiene sesión: el planificador y el ejecutor.
pub type States<'a> = [Option<&'a ChatState>; 2];

fn items_of<'a>(states: &States<'a>, role: usize) -> &'a [ChatItem] { states[role].map_or(&[], |state| &state.items) }

/// Dónde está en el estado de su agente un elemento del hilo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place { role: usize, index: usize }

/// La posición de `id` en el orden, empezando a mirar por `near`: los elementos de un agente van casi siempre seguidos.
fn position(order: &[String], id: &str, near: usize) -> Option<usize> {
    let near = near.min(order.len());
    order[near..].iter().position(|entry| entry == id).map(|at| at + near).or_else(|| order[..near].iter().position(|entry| entry == id))
}

/// El orden con lo nuevo en su sitio, y dónde está cada elemento que existe. Lo que falta conserva su sitio, pero no se enseña.
fn arrange(states: &States, order: &[String]) -> (Vec<String>, Vec<(String, Place)>) {
    let mut native = HashSet::new();
    for role in RoomRole::BOTH {
        for item in items_of(states, role as usize) {
            if let ChatItem::Text(text) | ChatItem::Thinking(text) = item { if text.id == text.message_id { native.insert(role.own(&text.id)); } }
        }
    }
    let mut ledger = normalize_with(order.iter().map(String::as_str), &native);
    let mut known: HashSet<String> = ledger.iter().cloned().collect();
    let mut places = HashMap::<String, Place>::new();
    for role in RoomRole::BOTH {
        let (at_role, items) = (role as usize, items_of(states, role as usize));
        let keys = presentation_ids(items, role);
        let history = states[at_role].map_or(0, |state| state.history_count);
        // Solo los elementos presentes en este historial pueden servir de referencia a uno recuperado.
        let mut following = vec![None; items.len()];
        let mut next = None;
        for index in (0..items.len()).rev() {
            following[index] = next;
            if item_id(items[index].id()) && known.contains(&keys[index]) { next = Some(index); }
        }
        let (mut previous, mut near) = (None, 0);
        for (index, item) in items.iter().enumerate().filter(|(_, item)| item_id(item.id())) {
            let key = &keys[index];
            places.insert(key.clone(), Place { role: at_role, index });
            if !known.contains(key) {
                let at = if index < history {
                    // Codex cambia los ids locales de los mensajes por los suyos al recuperar el historial.
                    let before = following[index].filter(|_| previous.is_none() || !matches!(item, ChatItem::Turn(turn) if turn.id.starts_with("history-t-")));
                    let find = |index: usize, near| position(&ledger, &keys[index], near);
                    before.and_then(|index| find(index, near)).or_else(|| Some(find(previous?, near)? + 1)).unwrap_or(ledger.len())
                } else { ledger.len() };
                ledger.insert(at, key.clone());
                known.insert(key.clone());
                near = at;
            }
            previous = Some(index);
        }
    }
    let shown = ledger.iter().filter_map(|id| places.get(id).map(|place| (id.clone(), *place))).collect();
    (ledger, shown)
}

/// Un elemento de un agente con los ids de la sala. Los originales no se tocan.
fn room_item(item: &ChatItem, role: RoomRole, id: &str) -> ChatItem {
    let mut shown = item.clone();
    match &mut shown {
        ChatItem::Text(text) | ChatItem::Thinking(text) => (text.id, text.message_id) = (id.into(), role.own(&text.message_id)),
        ChatItem::Permission(permission) => {
            permission.id = id.into();
            permission.tool_use_id = permission.tool_use_id.as_ref().map(|tool| role.own(tool));
        }
        ChatItem::User(UserItem { id: own, .. }) | ChatItem::Tool(ToolItem { id: own, .. }) | ChatItem::Notice(NoticeItem { id: own, .. }) | ChatItem::Turn(TurnItem { id: own, .. }) => *own = id.into(),
    }
    shown
}

/// Si lo que se enseña sigue siendo lo que tiene el agente, sin contar los ids, que ya se saben iguales.
fn same_content(shown: &ChatItem, item: &ChatItem) -> bool {
    match (shown, item) {
        (ChatItem::User(a), ChatItem::User(b)) => {
            let UserItem { id: _, text, images, previews, provider_turn_id, from_queue, at } = a;
            *text == b.text && *images == b.images && *previews == b.previews && *provider_turn_id == b.provider_turn_id && *from_queue == b.from_queue && *at == b.at
        }
        (ChatItem::Text(a), ChatItem::Text(b)) | (ChatItem::Thinking(a), ChatItem::Thinking(b)) => {
            let TextItem { id: _, message_id: _, text, done } = a;
            *text == b.text && *done == b.done
        }
        (ChatItem::Tool(a), ChatItem::Tool(b)) => {
            let ToolItem { id: _, name, input, status, output, patch, change_stats, artifacts, a11y_events, at } = a;
            *status == b.status && *name == b.name && *output == b.output && *input == b.input && *patch == b.patch && *change_stats == b.change_stats
                && *artifacts == b.artifacts && *a11y_events == b.a11y_events && *at == b.at
        }
        (ChatItem::Permission(a), ChatItem::Permission(b)) => {
            let PermissionItem { id: _, tool_name, tool_use_id: _, input, description, suggestions, state, patch, request } = a;
            *state == b.state && *tool_name == b.tool_name && *input == b.input && *description == b.description && *suggestions == b.suggestions
                && *patch == b.patch && *request == b.request
        }
        (ChatItem::Notice(a), ChatItem::Notice(b)) => a.tone == b.tone && a.text == b.text,
        (ChatItem::Turn(a), ChatItem::Turn(b)) => {
            let TurnItem { id: _, duration_ms, diff, started_at, ended_at, usage } = a;
            *duration_ms == b.duration_ms && *diff == b.diff && *started_at == b.started_at && *ended_at == b.ended_at && *usage == b.usage
        }
        _ => false,
    }
}

/// Pone al día un elemento ya mezclado.
fn refresh(shown: &mut ChatItem, item: &ChatItem, role: RoomRole) {
    if same_content(shown, item) { return; }
    // Un texto que está llegando crece por el final: basta con añadir lo nuevo.
    if let (ChatItem::Text(a), ChatItem::Text(b)) | (ChatItem::Thinking(a), ChatItem::Thinking(b)) = (&mut *shown, item) {
        if let Some(added) = b.text.strip_prefix(a.text.as_str()) {
            a.text.push_str(added);
            a.done = b.done;
            return;
        }
    }
    *shown = room_item(item, role, shown.id());
}

/// Lo que decide el id y el sitio de un elemento. Si nada de esto cambia, el hilo tiene la misma forma.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shape { id: String, message: Option<String>, tool: Option<String>, kind: std::mem::Discriminant<ChatItem> }

impl Shape {
    fn parts(item: &ChatItem) -> (&str, Option<&str>, Option<&str>) {
        match item {
            ChatItem::Text(text) | ChatItem::Thinking(text) => (&text.id, Some(&text.message_id), None),
            ChatItem::Permission(permission) => (&permission.id, None, permission.tool_use_id.as_deref()),
            other => (other.id(), None, None),
        }
    }
    fn of(item: &ChatItem) -> Self {
        let (id, message, tool) = Self::parts(item);
        Self { id: id.into(), message: message.map(str::to_string), tool: tool.map(str::to_string), kind: std::mem::discriminant(item) }
    }
    fn matches(&self, item: &ChatItem) -> bool {
        (self.id.as_str(), self.message.as_deref(), self.tool.as_deref()) == Self::parts(item) && self.kind == std::mem::discriminant(item)
    }
}

/// Cómo está hecho el hilo conjunto. Los elementos están en el estado de la sala, que es donde los mira todo el mundo.
#[derive(Debug, Default)]
pub struct Thread {
    places: Vec<Place>,
    /// Qué forma tenían los hilos de cada agente la última vez, y cuántos elementos eran del historial.
    shapes: [Vec<Shape>; 2],
    history: [usize; 2],
    order_len: usize,
}

impl Thread {
    /// De quién es el elemento `id` de `items` y qué posición tiene en su conversación.
    pub fn owner(&self, items: &[ChatItem], id: &str) -> Option<(RoomRole, usize)> {
        let place = self.places.get(items.iter().rposition(|item| item.id() == id)?)?;
        Some((RoomRole::BOTH[place.role], place.index))
    }

    fn keeps_shape(&self, states: &States, fresh: [bool; 2], order: &[String]) -> bool {
        self.order_len == order.len() && [0, 1].into_iter().filter(|role| fresh[*role]).all(|role| {
            let items = items_of(states, role);
            self.history[role] == states[role].map_or(0, |state| state.history_count) && self.shapes[role].len() == items.len()
                && self.shapes[role].iter().zip(items).all(|(shape, item)| shape.matches(item))
        })
    }

    /// Pone al día `items` y su orden con lo que tiene ahora cada agente. `fresh` dice cuáles cambiaron desde la última vez.
    pub fn update(&mut self, states: &States, fresh: [bool; 2], order: &mut Vec<String>, items: &mut Vec<ChatItem>) {
        if !self.keeps_shape(states, fresh, order) { return self.rearrange(states, order, items); }
        for (shown, place) in items.iter_mut().zip(&self.places).filter(|(_, place)| fresh[place.role]) {
            refresh(shown, &items_of(states, place.role)[place.index], RoomRole::BOTH[place.role]);
        }
    }

    /// Coloca los elementos según los ids de ahora. Los que ya estaban se mueven, sin copiarlos.
    fn rearrange(&mut self, states: &States, order: &mut Vec<String>, items: &mut Vec<ChatItem>) {
        // El orden que sale vuelve a entrar la próxima vez: se repite hasta que no cambia.
        let mut shown = Vec::new();
        for _ in 0..4 {
            let (next, places) = arrange(states, order);
            shown = places;
            if next == *order { break; }
            *order = next;
        }
        let mut known: HashMap<String, ChatItem> = items.drain(..).map(|item| (item.id().to_string(), item)).collect();
        self.places.clear();
        for (id, place) in shown {
            let (item, role) = (&items_of(states, place.role)[place.index], RoomRole::BOTH[place.role]);
            // Lo que cambió de mensaje o de herramienta lleva dentro otros ids: se hace de nuevo.
            let inside = |item: &ChatItem, own: &dyn Fn(&str) -> String| { let (_, message, tool) = Shape::parts(item); (message.map(own), tool.map(own)) };
            let kept = known.remove(&id).filter(|shown| inside(shown, &str::to_string) == inside(item, &|id| role.own(id)));
            items.push(match kept {
                Some(mut shown) => { refresh(&mut shown, item, role); shown }
                None => room_item(item, role, &id),
            });
            self.places.push(place);
        }
        for role in [0, 1] {
            self.shapes[role] = items_of(states, role).iter().map(Shape::of).collect();
            self.history[role] = states[role].map_or(0, |state| state.history_count);
        }
        self.order_len = order.len();
    }
}
