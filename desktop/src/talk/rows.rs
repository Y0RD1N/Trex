//! Qué filas tiene el hilo: no hay una por elemento. Los avisos se juntan, los comandos seguidos se pliegan, una herramienta que
//! espera permiso cede su sitio a la tarjeta y lo de cada subagente va en la suya. Es lo que hacía `rows` en `ChatView.tsx`.
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui_kit::SharedString;
use trex_engine::chat::content::needs_answer;
use trex_engine::chat::notices::{notice_layout, NoticeRow};
use trex_engine::chat::state::{ChatItem, Decision, UserItem};
use trex_engine::chat::tasks::{chat_display_groups, ChatAttribution};
use trex_engine::coordination::peer_turn_notes;
use trex_engine::requests::{answer_turn, change_turn, message_turn};
use trex_engine::Provider;

use super::studio::Shown;

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    User { editable: bool },
    /// `origin`: el mensaje que la pidió, si se puede volver a pedir. `actions`: ya se puede copiar.
    Text { origin: Option<String>, actions: bool },
    Thinking,
    /// `whole`: se ve abierta sin pulsarla. `implement`: es un plan que se puede poner en marcha.
    Tool { whole: bool, implement: bool },
    Permission,
    Notice(NoticeRow),
    Turn { from: usize },
    Commands,
    Worker { author: ChatAttribution, live: bool, attention: bool },
    /// Lo que se le pidió a Codex en ese punto. `under`: va bajo la herramienta que lo pidió.
    Images { jobs: Vec<Shown>, under: bool },
    Working,
    Ended,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: SharedString,
    /// Los elementos que enseña; vacío si no es de ninguno.
    pub items: Range<usize>,
    pub what: What,
    /// La última de una racha de herramientas cierra el árbol; las demás se pegan a la siguiente.
    pub closes: bool,
}

impl Row {
    pub fn is_tool(&self) -> bool { matches!(self.what, What::Tool { whole: false, .. }) }
}

/// Lo que hace falta saber del chat para decidir las filas.
pub struct Scene<'a> {
    pub items: &'a [ChatItem],
    pub labels: &'a HashMap<String, ChatAttribution>,
    pub provider: Provider,
    pub running: bool,
    /// El proceso terminó o no llegó a arrancar.
    pub ended: bool,
    pub history: usize,
    /// Las tareas ya se ven en su panel.
    pub tasks: bool,
    pub planning: bool,
    pub read_only: bool,
    pub target: Option<&'a str>,
}

/// Un mensaje que se puede cambiar y volver a enviar desde su sitio.
pub fn editable(user: &UserItem, provider: Provider) -> bool {
    let origin = if provider == Provider::Codex { user.provider_turn_id.as_deref().is_some_and(|turn| !turn.is_empty()) }
        else { user.id.len() == 36 && user.id.chars().all(|letter| letter == '-' || letter.is_ascii_hexdigit()) };
    origin && user.from_queue != Some(true) && peer_turn_notes(&user.text).is_none() && answer_turn(&user.text).is_none() && change_turn(&user.text).is_none() && message_turn(&user.text).is_none()
}

pub fn rows(scene: &Scene) -> Vec<Row> {
    let items = scene.items;
    let waiting: HashSet<&str> = items.iter().filter_map(ChatItem::as_permission).filter(|item| item.state == Decision::Pending).filter_map(|item| item.tool_use_id.as_deref()).collect();
    let asked = |id: &str| waiting.contains(id) || id.split_once('#').is_some_and(|(id, _)| waiting.contains(id));
    let notices = notice_layout(items, scene.labels, scene.target);
    let latest = |name: &str| items.iter().rposition(|item| item.as_tool().is_some_and(|tool| tool.name == name));
    let todos = latest("TodoWrite").filter(|_| !scene.tasks);
    let plan = latest("ExitPlanMode").filter(|_| scene.provider == Provider::Codex);
    let ready = plan.is_some_and(|plan| scene.planning && !scene.running && !scene.read_only && !items[plan + 1..].iter().any(|item| matches!(item, ChatItem::User(_))));
    let mut starts = HashMap::new();
    for (turn, start) in trex_engine::chat::work::turn_starts(items, scene.history) { starts.insert(turn, start); }

    let mut origin: Option<&UserItem> = None;
    let mut origins = Vec::with_capacity(items.len());
    for item in items { if let ChatItem::User(user) = item { origin = Some(user); } origins.push(origin); }

    let single = |at: usize| -> Option<What> {
        match notices.get(&at) { Some(None) => return None, Some(Some(row)) => return Some(What::Notice(row.clone())), None => {} }
        Some(match &items[at] {
            ChatItem::User(user) => What::User { editable: !scene.read_only && editable(user, scene.provider) },
            ChatItem::Text(text) => {
                if text.text.trim().is_empty() { return None; }
                let origin = origins[at].filter(|user| !scene.read_only && user.images == user.previews.len() && editable(user, scene.provider)).map(|user| user.id.clone());
                let settled = match items.get(at + 1) { Some(next) => matches!(next, ChatItem::Turn(_) | ChatItem::User(_)), None => !scene.running };
                What::Text { origin, actions: text.done && settled }
            }
            ChatItem::Thinking(text) => if text.text.trim().is_empty() { return None } else { What::Thinking },
            ChatItem::Tool(tool) => if asked(&tool.id) { return None } else { What::Tool { whole: todos == Some(at) || plan == Some(at), implement: ready && plan == Some(at) } },
            // Las preguntas se contestan en el panel que ocupa el sitio del compositor.
            ChatItem::Permission(item) => if item.state != Decision::Pending || (item.tool_name == "AskUserQuestion" && needs_answer(&item.tool_name)) { return None } else { What::Permission },
            ChatItem::Notice(_) => return None,
            ChatItem::Turn(_) => What::Turn { from: starts.get(&at).copied().unwrap_or(0) },
        })
    };

    let mut rows: Vec<Row> = Vec::new();
    let mut push = |key: String, items: Range<usize>, what: What| rows.push(Row { key: key.into(), items, what, closes: true });
    for group in chat_display_groups(items, scene.labels, scene.target) {
        let (range, first) = (group.start..group.end, items[group.start].id());
        if let Some(author) = group.author {
            let member = |item: &ChatItem| scene.labels.get(item.id()).is_some_and(|label| label.member_id == author.member_id);
            let live = author.busy && !items[group.end..].iter().any(member);
            let attention = items.iter().any(|item| item.as_permission().is_some_and(|permission| permission.state == Decision::Pending) && member(item));
            push(format!("subagente-{first}"), range, What::Worker { author: author.clone(), live, attention });
        } else if range.len() > 1 { push(format!("comandos-{first}"), range, What::Commands); }
        else if let Some(what) = single(group.start) { push(first.to_string(), range, what); }
    }
    let end = items.len()..items.len();
    if scene.running { push("trabajando".into(), end, What::Working); } else if scene.ended { push("terminado".into(), end, What::Ended); }
    for at in 1..rows.len() { if rows[at - 1].is_tool() && rows[at].is_tool() { rows[at - 1].closes = false; } }
    rows
}

/// Cómo se pasa de unas filas a otras: el tramo que cambia y las que hay que volver a medir, ya en las nuevas.
#[derive(Debug, PartialEq)]
pub struct Shift { pub replaced: Range<usize>, pub with: usize, pub remeasure: Vec<usize> }

pub fn shift(before: &[Row], after: &[Row], touched: &[usize]) -> Shift {
    let same = before.iter().zip(after).take_while(|(before, after)| before.key == after.key).count();
    let tail = before[same..].iter().rev().zip(after[same..].iter().rev()).take_while(|(before, after)| before.key == after.key).count();
    let (replaced, with) = (same..before.len() - tail, after.len() - tail - same);
    let kept = (0..same).map(|at| (at, at)).chain((0..tail).map(|back| (before.len() - 1 - back, after.len() - 1 - back)));
    let mut remeasure: Vec<usize> = kept.filter(|(old, new)| before[*old].what != after[*new].what || before[*old].closes != after[*new].closes || before[*old].items.len() != after[*new].items.len()
        || touched.iter().any(|item| after[*new].items.contains(item))).map(|(_, new)| new).collect();
    remeasure.sort_unstable();
    Shift { replaced, with, remeasure }
}

/// Los números seguidos de una lista ordenada, juntos.
pub fn ranges(rows: &[usize]) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    for row in rows { match found.last_mut() { Some(last) if last.end == *row => last.end += 1, _ => found.push(*row..row + 1) } }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const USER: &str = "3f0c1f7a-1111-4222-8333-444455556666";

    fn item(value: Value) -> ChatItem {
        let mut whole = match value["kind"].as_str().unwrap() {
            "user" => json!({ "text": "Hola", "images": 0, "previews": [] }),
            "text" | "thinking" => json!({ "messageId": "m", "text": "Buenas", "final": true }),
            "tool" => json!({ "name": "Read", "input": {}, "status": "done", "output": null, "patch": null }),
            "permission" => json!({ "toolName": "Bash", "toolUseId": null, "input": {}, "description": "", "suggestions": [], "state": "pending" }),
            "notice" => json!({ "tone": "info", "text": "Aviso" }),
            _ => json!({ "durationMs": 1000 }),
        };
        whole.as_object_mut().unwrap().extend(value.as_object().unwrap().clone());
        serde_json::from_value(whole).unwrap()
    }

    fn items(list: Value) -> Vec<ChatItem> { list.as_array().unwrap().iter().cloned().map(item).collect() }

    fn seen(list: &[ChatItem], change: impl FnOnce(&mut Scene)) -> Vec<Row> {
        let labels = HashMap::new();
        let mut scene = Scene { items: list, labels: &labels, provider: Provider::Claude, running: false, ended: false, history: 0, tasks: false, planning: false, read_only: false, target: None };
        change(&mut scene);
        rows(&scene)
    }

    fn keys(rows: &[Row]) -> Vec<&str> { rows.iter().map(|row| row.key.as_ref()).collect() }

    #[test]
    fn what_is_empty_or_waiting_for_an_answer_has_no_row() {
        let list = items(json!([
            { "kind": "user", "id": USER }, { "kind": "thinking", "id": "p", "text": " " }, { "kind": "text", "id": "v", "text": "" },
            { "kind": "tool", "id": "t1", "name": "Bash" }, { "kind": "permission", "id": "a", "toolUseId": "t1" }, { "kind": "permission", "id": "b", "state": "allowed" },
            { "kind": "tool", "id": "t2#1", "name": "AskUserQuestion", "status": "running" }, { "kind": "permission", "id": "c", "toolName": "AskUserQuestion", "toolUseId": "t2" },
        ]));
        assert_eq!(keys(&seen(&list, |scene| scene.running = true)), [USER, "a", "trabajando"]);
    }

    #[test]
    fn a_finished_answer_can_be_copied_and_asked_again() {
        let list = items(json!([{ "kind": "user", "id": USER }, { "kind": "text", "id": "r" }, { "kind": "turn", "id": "f" }, { "kind": "user", "id": "local" }, { "kind": "text", "id": "s" }]));
        let rows = seen(&list, |_| {});
        assert_eq!(rows[1].what, What::Text { origin: Some(USER.into()), actions: true });
        assert_eq!(rows[2].what, What::Turn { from: 0 });
        assert_eq!((&rows[3].what, &rows[4].what), (&What::User { editable: false }, &What::Text { origin: None, actions: true }));
        // Mientras trabaja, lo último aún puede seguir.
        assert_eq!(seen(&list, |scene| scene.running = true)[4].what, What::Text { origin: None, actions: false });
        assert_eq!(seen(&list, |scene| scene.read_only = true)[0].what, What::User { editable: false });
    }

    #[test]
    fn tools_in_a_row_form_a_tree_and_commands_fold() {
        let list = items(json!([{ "kind": "tool", "id": "a" }, { "kind": "tool", "id": "b" }, { "kind": "text", "id": "r" }, { "kind": "tool", "id": "c", "name": "Bash" }, { "kind": "tool", "id": "d", "name": "Bash" }, { "kind": "tool", "id": "e" }]));
        let rows = seen(&list, |_| {});
        assert_eq!(rows.iter().map(|row| (row.key.as_ref(), row.closes)).collect::<Vec<_>>(), [("a", false), ("b", true), ("r", true), ("comandos-c", true), ("e", true)]);
        assert_eq!((rows[3].items.clone(), &rows[3].what), (3..5, &What::Commands));
    }

    #[test]
    fn repeated_notices_share_a_row() {
        let list = items(json!([{ "kind": "notice", "id": "a" }, { "kind": "notice", "id": "b" }, { "kind": "notice", "id": "c", "text": "Otro" }]));
        let rows = seen(&list, |scene| scene.ended = true);
        assert_eq!(keys(&rows), ["a", "c", "terminado"]);
        assert_eq!(rows[0].what, What::Notice(NoticeRow::Standard { count: 2 }));
    }

    #[test]
    fn a_plan_of_codex_can_start_while_it_is_the_last_word() {
        let mut list = items(json!([{ "kind": "tool", "id": "viejo", "name": "ExitPlanMode" }, { "kind": "tool", "id": "plan", "name": "ExitPlanMode" }, { "kind": "tool", "id": "t", "name": "TodoWrite" }]));
        let codex = |scene: &mut Scene| { scene.provider = Provider::Codex; scene.planning = true; };
        let rows = seen(&list, codex);
        assert_eq!(rows.iter().map(|row| row.what.clone()).collect::<Vec<_>>(), [(false, false), (true, true), (true, false)].map(|(whole, implement)| What::Tool { whole, implement }));
        list.push(item(json!({ "kind": "user", "id": "u" })));
        assert_eq!(seen(&list, codex)[1].what, What::Tool { whole: true, implement: false });
    }

    #[test]
    fn only_what_changed_is_measured_again() {
        let list = items(json!([{ "kind": "user", "id": USER }, { "kind": "tool", "id": "a" }, { "kind": "text", "id": "r" }]));
        let before = seen(&list[..2], |scene| scene.running = true);
        let after = seen(&list, |scene| scene.running = true);
        // El texto entra antes de «trabajando», que sigue siendo la misma fila.
        assert_eq!(shift(&before, &after, &[2]), Shift { replaced: 2..2, with: 1, remeasure: vec![] });
        assert_eq!(shift(&after, &after, &[2]), Shift { replaced: 4..4, with: 0, remeasure: vec![2] });
        let done = seen(&list, |_| {});
        assert_eq!(shift(&after, &done, &[]), Shift { replaced: 3..4, with: 0, remeasure: vec![2] }, "la respuesta gana sus botones");
        assert_eq!(shift(&done, &[], &[]), Shift { replaced: 0..3, with: 0, remeasure: vec![] });
    }

    #[test]
    fn rows_in_a_row_are_measured_together() { assert_eq!(ranges(&[1, 2, 3, 7, 9, 10]), [1..4, 7..8, 9..11]); }
}
