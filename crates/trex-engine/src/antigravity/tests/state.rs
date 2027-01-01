//! Lo que cuenta el servidor, aplicado al estado.
use serde_json::{json, Value};

use crate::antigravity::usage::{acp_context, parse_antigravity_usage};
use crate::antigravity::AntigravityAction;
use crate::chat::models::context_percent;
use crate::chat::tasks::{chat_tasks, TaskState};
use crate::chat::{BaseAction, ChatItem, ChatState, CompletionStatus};
use crate::coordination::{with_notes, NoteKind, PeerNote, PEER_WAKE};
use crate::json::record;

const SESSION: &str = "opaque/session-1";

/// Lo mismo que hacen las pruebas originales con una lista de acciones, encadenado.
impl ChatState {
    fn acp(mut self, action: AntigravityAction) -> Self { self.apply_antigravity(action); self }
    fn sends(self, id: &str) -> Self { self.acp(BaseAction::Send { id: id.into(), text: "Revisa esto".into(), previews: vec![], now: 100 }.into()) }
    fn hears(self, session: &str, turn: Option<&str>, replay: bool, update: Value) -> Self {
        self.acp(AntigravityAction::Update { session, update: record(&update).unwrap(), turn, replay })
    }
    fn live(self, turn: &str, update: Value) -> Self { self.hears(SESSION, Some(turn), false, update) }
    fn replays(self, kind: &str, message: &str, content: Value) -> Self {
        self.hears(SESSION, None, true, json!({ "sessionUpdate": kind, "messageId": message, "content": content }))
    }
    fn ends(self, id: &str, result: Value) -> Self {
        self.acp(AntigravityAction::Finished { id, outcome: Ok(record(&result).unwrap()), now: 200, retained: vec![] })
    }
    fn texts(&self) -> Vec<&str> { self.items.iter().filter_map(|item| match item { ChatItem::Text(text) => Some(text.text.as_str()), _ => None }).collect() }
    fn tasks(&self) -> Vec<(String, TaskState)> { chat_tasks(&self.items, "Google").into_iter().map(|task| (task.title, task.status)).collect() }
    fn ended(&self) -> Option<CompletionStatus> { self.last_completion.as_ref().map(|last| last.status) }
}

fn ready() -> ChatState { ChatState::new(None, None, None, None).acp(AntigravityAction::Ready { session: SESSION, result: &Default::default(), history: false }) }
fn sent() -> ChatState { ready().sends("u1") }
fn words(value: &str) -> Value { json!({ "type": "text", "text": value }) }
fn says(value: &str) -> Value { json!({ "sessionUpdate": "agent_message_chunk", "content": words(value) }) }

#[test]
fn streams_are_scoped_to_the_current_session_and_cannot_append_text_to_the_previous_turn() {
    let state = sent();
    assert_eq!(state.clone().hears("another-session", Some("u1"), false, says("WRONG")), state);
    let state = state.live("u1", says("first")).live("u1", says(" part")).ends("u1", json!({ "stopReason": "end_turn" }));
    assert_eq!((state.texts(), state.ended()), (vec!["first part"], Some(CompletionStatus::Completed)));
    assert_eq!(state.sends("u2").live("u2", says("second")).texts(), ["first part", "second"]);
}

#[test]
fn replay_resets_history_without_producing_live_completions_or_duplicate_turns() {
    let state = sent().ends("u1", json!({ "stopReason": "end_turn" })).acp(AntigravityAction::HistoryStart { session: SESSION })
        .replays("user_message_chunk", "history-user", words("Before")).replays("agent_message_chunk", "history-agent", words("Answer"));
    assert_eq!((state.ended(), state.items.len()), (None, 2));
    assert_eq!(state.acp(AntigravityAction::Ready { session: SESSION, result: &Default::default(), history: true }).history_count, 2);
}

#[test]
fn recovered_images_remain_attached_to_the_matching_historical_message() {
    let state = ready().replays("user_message_chunk", "past", words("Mira [Imagen 1]"))
        .replays("user_message_chunk", "past", json!({ "type": "image", "mimeType": "image/png", "data": "aW1hZ2U=" }));
    let user = state.items[0].as_user().unwrap();
    assert_eq!((state.items.len(), user.images, &user.previews[..]), (1, 1, &["data:image/png;base64,aW1hZ2U=".to_string()][..]));
}

#[test]
fn notes_from_other_chats_leave_a_recovered_message_once_it_is_complete() {
    // El historial repite cada mensaje a trozos cortados por cualquier sitio: se arregla cuando llega lo siguiente.
    let note = |id: &str| PeerNote {
        id: id.into(), to: "chat".into(), from: "me".into(), from_label: "Claude · Yo".into(), kind: NoteKind::Message, path: None, text: "Estoy en pagos".into(), at: 2,
        can_delegate: false,
    };
    let (asked, wake) = (with_notes(&[note("n1")], "Cobra en euros"), with_notes(&[note("n2")], PEER_WAKE));
    let mut state = ready();
    for (id, text, answer) in [("past", &asked, "Hecho."), ("woken", &wake, "Respondido.")] {
        let cut = text.char_indices().nth(text.chars().count() / 3).unwrap().0;
        for chunk in [&text[..cut], &text[cut..]] { state = state.replays("user_message_chunk", id, words(chunk)); }
        state = state.replays("agent_message_chunk", &format!("{id}-answer"), words(answer));
    }
    let users: Vec<&str> = state.items.iter().filter_map(ChatItem::as_user).map(|user| user.text.as_str()).collect();
    assert_eq!((users[0], state.texts()), ("Cobra en euros", vec!["Hecho.", "Respondido."]));
    assert_eq!(users[1], crate::coordination::without_notes(&wake));
}

fn plan(status: &str) -> Value { json!({ "plan": [{ "step": "Verify result", "status": status }] }) }
fn call(id: &str, title: &str, status: &str, input: Value) -> Value {
    json!({ "sessionUpdate": "tool_call", "toolCallId": id, "title": title, "rawInput": input, "status": status })
}
fn finished(id: &str, output: Value) -> Value { json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed", "rawOutput": output }) }

#[test]
fn task_updates_require_completed_tools_and_interruption_cannot_complete_the_plan() {
    let state = sent().live("u1", call("plan-tool", "trex_inbox/trex_update_tasks", "in_progress", plan("in_progress")));
    assert_eq!(state.tasks(), []);
    let state = state.live("u1", finished("plan-tool", json!({ "structuredContent": plan("in_progress") })));
    assert_eq!(state.tasks(), [("Verify result".into(), TaskState::InProgress)]);
    let state = state.acp(BaseAction::InterruptSend { id: "u1".into() }.into()).ends("u1", json!({ "stopReason": "end_turn" }));
    assert_eq!((state.ended(), state.tasks()), (Some(CompletionStatus::Interrupted), vec![("Verify result".into(), TaskState::InProgress)]));
}

#[test]
fn failed_task_calls_and_malformed_plans_cannot_publish_or_erase_the_accepted_list() {
    let native = |entries: Value| json!({ "sessionUpdate": "plan", "entries": entries });
    let state = sent().live("u1", native(json!([{ "content": "Keep this task", "status": "pending" }])));
    let before = state.tasks();
    assert_eq!(before, [("Keep this task".into(), TaskState::Pending)]);
    let state = state.live("u1", call("failed-plan", "trex_inbox/trex_update_tasks", "in_progress", json!({ "plan": [] }))).live("u1", finished("failed-plan", json!({ "isError": true })));
    assert_eq!(state.tasks(), before);
    let two_at_once = native(json!([{ "content": "One", "status": "in_progress" }, { "content": "Two", "status": "in_progress" }]));
    assert_eq!(state.clone().live("u1", two_at_once), state);
}

#[test]
fn accepted_task_results_survive_friendly_titles_without_trusting_an_unconfirmed_call() {
    let state = sent().live("u1", call("friendly", "Publish task list", "in_progress", plan("pending"))).live("u1", finished("friendly", json!({ "structuredContent": plan("pending") })));
    assert_eq!(state.tasks(), [("Verify result".into(), TaskState::Pending)]);
    assert_eq!(sent().live("u1", call("missing", "trex_update_tasks", "completed", plan("pending"))).tasks(), []);
}

#[test]
fn context_snapshots_are_accepted_while_idle_and_reject_other_sessions() {
    let used = |used: u64| json!({ "sessionUpdate": "usage_update", "used": used, "size": 1000 });
    let state = ready().hears(SESSION, None, false, used(800));
    assert_eq!(context_percent(state.usage.as_ref()), Some(80.0));
    let state = state.hears(SESSION, None, false, used(200));
    assert_eq!(context_percent(state.usage.as_ref()), Some(20.0));
    assert_eq!(state.clone().hears("other", None, false, used(900)), state);
    for value in [json!(-1), json!(1.5), json!(null), json!("200")] { assert_eq!(acp_context(record(&json!({ "used": value, "size": 1000 })).unwrap()), None); }
    assert_eq!(context_percent(state.acp(BaseAction::Model("other-model".into()).into()).usage.as_ref()), None);
}

#[test]
fn a_usage_report_is_an_absolute_snapshot_and_cannot_double_the_totals_of_a_turn() {
    let usage = json!({ "inputTokens": 13138, "outputTokens": 6, "thoughtTokens": 80, "totalTokens": 13224, "cachedReadTokens": 0, "cachedWriteTokens": 0 });
    let report = parse_antigravity_usage(super::usage::REPORT, None).unwrap();
    let snapshot = |state: ChatState| state.acp(AntigravityAction::UsageSnapshot { session: SESSION, report: report.clone() });
    let state = snapshot(sent().ends("u1", json!({ "stopReason": "end_turn", "usage": usage })));
    let known = state.api_usage.clone().unwrap();
    assert_eq!((known.total_tokens, known.cached_read_tokens, state.items.iter().filter(|item| item.as_user().is_some()).count()), (Some(13224), Some(0), 1));
    assert_eq!(snapshot(state).api_usage, Some(known));
}
