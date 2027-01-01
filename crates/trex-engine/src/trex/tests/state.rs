//! Lo que cuenta el CLI, aplicado al estado. De `scripts/trex-chat.test.mjs`, `scripts/context-usage.test.mjs` y `scripts/provider-usage.test.mjs`.
use std::ops::Deref;

use serde_json::{json, Value};

use crate::chat::models::{context_percent, context_tokens_label, shown_usage};
use crate::chat::{BaseAction, ChatItem, ChatState, CompletionStatus, ContextUsage, Decision, ModelInfo, ToolItem, ToolStatus};
use crate::coordination::{with_notes, PeerNote};
use crate::json::Fields;
use crate::trex::protocol::parse_trex_models;
use crate::trex::TrexAction;

const FLASH: &str = "MiniMax-M3.1-Flash";

fn catalog() -> Vec<ModelInfo> {
    parse_trex_models(&json!([{ "id": FLASH, "contextWindow": 1_000_000, "contextWindowSource": "documented" },
        { "id": "small", "contextWindow": 32_000, "contextWindowSource": "remote" }, { "id": "unknown" }]))
}

fn history() -> Value { json!([{ "kind": "text", "id": "old", "messageId": "old", "text": "Historical answer", "final": true }]) }

/// Lo mismo que hacen las pruebas originales con una lista de acciones, encadenado.
#[derive(Debug, Clone, PartialEq)]
struct Chat(ChatState);

impl Deref for Chat {
    type Target = ChatState;
    fn deref(&self) -> &ChatState { &self.0 }
}

impl Chat {
    fn with(mut self, action: impl for<'a> FnOnce(&'a mut ChatState)) -> Self { action(&mut self.0); self }
    fn base(self, action: BaseAction) -> Self { self.with(|state| state.apply_trex(action.into())) }
    fn sent(self, id: &str) -> Self { self.base(BaseAction::Send { id: id.into(), text: "Hello".into(), previews: vec![], now: 100 }) }
    fn model(self, model: &str) -> Self { self.base(BaseAction::Model(model.into())) }
    /// Una conversación abierta: la de siempre, con los cambios de `result`.
    fn ready(self, models: Vec<ModelInfo>, result: Value) -> Self {
        let mut opened = json!({ "sessionId": "session", "model": FLASH, "items": [] });
        for (key, value) in result.as_object().unwrap() { opened[key] = value.clone(); }
        self.with(|state| state.apply_trex(TrexAction::Ready { result: &opened, models }))
    }
    fn event(self, method: &str, message: &str, params: Value) -> Self {
        let mut all = json!({ "sessionId": "session", "messageId": message });
        for (key, value) in params.as_object().unwrap() { all[key] = value.clone(); }
        self.with(|state| state.apply_trex(TrexAction::Event { method, params: &all, now: 200 }))
    }
    fn says(self, method: &str, params: Value) -> Self { self.event(method, "user-1", params) }
    fn done(self, id: &str, usage: Value) -> Self { self.event("turn/completed", id, json!({ "status": "completed", "usage": usage })) }
    fn item(&self, id: &str) -> &ChatItem { self.items.iter().find(|item| item.id() == id).unwrap_or_else(|| panic!("falta {id}")) }
    fn tool(&self, id: &str) -> &ToolItem { self.item(id).as_tool().expect("una herramienta") }
    fn measured(&self) -> &ContextUsage { self.usage.as_ref().expect("un uso") }
    fn window(&self) -> Option<u64> { shown_usage(self).and_then(|usage| usage.window) }
    fn percent(&self) -> Option<f64> { context_percent(self.usage.as_ref()) }
}

fn new() -> Chat { Chat(ChatState::new(Some("ask"), None, None, None)) }
fn open() -> Chat { new().ready(catalog(), json!({})) }
fn working() -> Chat { open().sent("user-1") }

// --- Turnos -----------------------------------------------------------------------

#[test]
fn text_and_thinking_arrive_in_pieces_and_close_with_the_turn() {
    let state = working().says("message/delta", json!({ "id": "think", "kind": "thinking", "text": "Analizando" }))
        .says("message/delta", json!({ "id": "answer", "text": "Primer" })).says("message/delta", json!({ "id": "answer", "text": " paso" }));
    assert!(matches!(state.item("answer"), ChatItem::Text(text) if text.text == "Primer paso" && !text.done));
    assert!(matches!(state.item("think"), ChatItem::Thinking(_)));
    assert_eq!(state.last_completion, None);
    let state = state.done("user-1", json!({ "inputTokens": 300, "outputTokens": 50, "contextWindow": 1000, "costUsd": 0.01 }));
    let last = state.last_completion.as_ref().unwrap();
    assert_eq!((state.pending_turns, last.status, last.message_ids.as_slice()), (0, CompletionStatus::Completed, ["user-1".to_string()].as_slice()));
    assert!(last.item_ids.iter().any(|id| id == "answer"));
    assert!(matches!(state.item("answer"), ChatItem::Text(text) if text.done));
    assert_eq!((state.measured().used, state.measured().total, state.cost_usd), (300, Some(350), Some(0.01)));
}

#[test]
fn another_conversation_another_message_or_a_repeated_ending_change_nothing() {
    let state = working();
    for params in [json!({ "sessionId": "old", "status": "completed" }), json!({ "messageId": "wrong", "status": "completed" })] {
        assert_eq!(state.clone().says("turn/completed", params), state);
    }
    let state = state.says("turn/completed", json!({ "status": "completed" }));
    assert_eq!(state.clone().done("user-1", json!({ "inputTokens": 5 })), state);
    let next = state.sent("user-2");
    assert_eq!(next.clone().says("turn/completed", json!({ "status": "completed" })), next);
}

#[test]
fn a_stopped_turn_ends_interrupted_even_if_the_cli_says_it_finished() {
    let state = working().says("message/delta", json!({ "id": "answer", "text": "Old plan" })).base(BaseAction::InterruptSend { id: "user-1".into() })
        .says("turn/completed", json!({ "status": "completed" }));
    assert_eq!(state.last_completion.as_ref().unwrap().status, CompletionStatus::Interrupted);
    assert!(!state.items.iter().any(|item| matches!(item, ChatItem::Turn(_))), "un final que llega tarde no despierta a la cola");
}

#[test]
fn a_failed_turn_closes_its_tools_and_its_cards() {
    let state = working().says("tool/start", json!({ "id": "edit-1", "toolName": "write_file", "input": { "path": "a.ts", "content": "test" } }))
        .says("permission/request", json!({ "id": "approve-1", "toolUseId": "edit-1", "toolName": "write_file", "input": { "path": "a.ts" } }));
    let card = |state: &Chat| state.item("approve-1").as_permission().unwrap().state;
    assert_eq!((card(&state), state.tool("edit-1").name.as_str()), (Decision::Pending, "Write"));
    let state = state.says("tool/result", json!({ "id": "edit-1", "output": "Denied", "isError": true })).says("turn/completed", json!({ "status": "failed", "error": "Request failed" }));
    assert_eq!((card(&state), state.tool("edit-1").status), (Decision::Denied, ToolStatus::Error));
    assert_eq!(state.last_completion.as_ref().unwrap().status, CompletionStatus::Failed);
}

#[test]
fn the_history_keeps_a_message_on_its_way_and_is_not_a_new_answer() {
    let state = working().ready(vec![], json!({ "items": history() }));
    assert_eq!((state.history_count, state.items.iter().map(ChatItem::id).collect::<Vec<_>>()), (1, vec!["old", "user-1"]));
    assert_eq!((state.pending_turns, &state.last_completion), (1, &None));
}

#[test]
fn notes_from_other_chats_are_not_part_of_what_the_person_wrote() {
    let note: PeerNote = serde_json::from_value(json!({ "id": "n1", "to": "me", "from": "otro", "fromLabel": "Codex · Web", "kind": "message", "path": null, "text": "Ya terminé", "at": 1 })).unwrap();
    let sent = with_notes(&[note], "Sigue con el IVA");
    assert_ne!(sent, "Sigue con el IVA");
    let state = new().ready(vec![], json!({ "items": [{ "kind": "user", "id": "u", "text": sent, "images": 0, "previews": [] }] }));
    assert_eq!(state.item("u").as_user().unwrap().text, "Sigue con el IVA");
}

// --- Capturas y ventanas ----------------------------------------------------------

#[test]
fn a_capture_is_kept_by_its_id_and_never_by_its_bytes() {
    let artifact = json!({ "id": "opaque_Broker_id-7", "sha256": "a".repeat(64), "mimeType": "image/png", "sizeBytes": 42, "kind": "screenshot", "storage": "broker",
        "provenance": { "projectId": "project", "profile": "default" } });
    let state = working().says("tool/start", json!({ "id": "desktop", "toolName": "desktop_screenshot", "input": {} }))
        .says("tool/result", json!({ "id": "desktop", "artifacts": [artifact], "output": { "text": "Screenshot captured", "artifacts": [artifact] } }));
    assert_eq!((state.tool("desktop").status, state.tool("desktop").artifacts.as_ref().unwrap()), (ToolStatus::Done, &vec![artifact.clone()]));

    let bytes = "OFFLINE_SECRET_BASE64_IMAGE_BYTES";
    let state = state.says("tool/start", json!({ "id": "window", "toolName": "mcp_trex_a11y_a11y_screenshot_1a2b3c4d", "input": { "window_id": "wABC" } }))
        .says("tool/result", json!({ "id": "window", "artifacts": [artifact], "output": { "text": "Window wABC" }, "windowPreview": { "type": "image", "data": bytes, "mimeType": "image/png" } }));
    assert_eq!(state.tool("window").artifacts.as_ref().unwrap()[0]["kind"], "capture");
    assert!(!json!(state.items).to_string().contains(bytes));
}

#[test]
fn what_was_done_in_a_window_is_kept_apart_from_its_text() {
    let activity = json!([{ "window_id": "wABC", "title": "Pedidos", "app": "orders.exe", "tool": "click", "reference": "@s2:e1", "control": "Abrir", "outcome": "verified" }]);
    let state = working().says("tool/start", json!({ "id": "batch", "toolName": "mcp_trex_a11y_a11y_batch_1a2b3c4d", "input": { "guard_window": "wABC" } }))
        .says("tool/result", json!({ "id": "batch", "output": { "text": "Batch completed (1 steps)", "structuredContent": { "trexA11yActivity": activity } } }));
    let events = json!(state.tool("batch").a11y_events);
    assert_eq!(state.tool("batch").output.as_deref(), Some("Batch completed (1 steps)"));
    assert_eq!((events[0].text("windowId"), events[0].text("control"), events[0].text("outcome")), ("wABC", "Abrir", "verified"));
}

// --- Contexto y uso ---------------------------------------------------------------

#[test]
fn the_window_of_the_catalog_serves_until_one_is_measured() {
    let state = working().done("user-1", json!({ "inputTokens": 1_300, "outputTokens": 200, "contextTokens": 1_500, "contextModel": FLASH }));
    let shown = shown_usage(&state).unwrap();
    assert_eq!((shown.used, shown.window, context_percent(Some(&shown))), (1_500, Some(1_000_000), Some(0.15)));
    assert_eq!(context_tokens_label(&shown), "1,5 k de 1 M tokens");
    // La que mide el CLI manda, también en los turnos que no la repiten.
    let state = working().done("user-1", json!({ "contextTokens": 1_500, "contextWindow": 500_000, "contextModel": FLASH })).sent("next")
        .done("next", json!({ "contextTokens": 2_000, "contextModel": FLASH }));
    assert_eq!(state.measured().window, Some(500_000));
}

#[test]
fn the_limit_is_known_before_the_first_turn() {
    for (model, window) in [(FLASH, Some(1_000_000)), ("small", Some(32_000)), ("unknown", None)] {
        assert_eq!(new().ready(catalog(), json!({ "model": model })).window(), window, "{model}");
    }
    let state = new().ready(catalog(), json!({ "contextWindow": 500_000, "contextWindowSource": "remote" }));
    assert_eq!((state.window(), state.models[0].context_window_source.as_deref()), (Some(500_000), Some("remote")));
    assert_eq!(new().ready(vec![], json!({ "contextWindow": 1_000_000, "contextWindowSource": "documented" })).window(), Some(1_000_000));
}

#[test]
fn a_late_start_with_another_model_does_not_lend_its_window() {
    let late = json!({ "contextWindow": 1_000_000 });
    for (model, window) in [("small", Some(32_000)), ("unknown", None)] {
        let state = working().model(model).ready(catalog(), late.clone());
        assert_eq!(state.window(), window, "{model}");
        let state = state.sent("B").done("B", json!({ "contextModel": model, "contextTokens": 1_000, "inputTokens": 800, "outputTokens": 200 }));
        assert_eq!(state.measured().window, window, "{model}");
    }
    // Un catálogo nuevo que ya no trae el modelo elegido.
    let selected = working().model("small");
    assert_eq!(selected.clone().ready(catalog()[..1].to_vec(), late.clone()).window(), Some(32_000));
    let forgotten = selected.with(|state| state.models.clear()).ready(catalog()[..1].to_vec(), late);
    assert_eq!(shown_usage(&forgotten), None);
}

#[test]
fn going_back_to_the_first_model_forgets_what_the_other_measured() {
    for refreshed in [catalog(), catalog()[..1].to_vec()] {
        let state = working().model("small").ready(refreshed, json!({ "contextWindow": 1_000_000 })).sent("B")
            .done("B", json!({ "contextModel": "small", "contextTokens": 1_000, "inputTokens": 800, "outputTokens": 200 }));
        assert_eq!(state.measured().window, Some(32_000));
        let state = state.model(FLASH);
        assert_eq!((state.measured().window, state.percent()), (Some(1_000_000), None));
        let state = state.sent("A").done("A", json!({ "contextModel": FLASH, "contextTokens": 2_000, "inputTokens": 1_800, "outputTokens": 200 }));
        assert_eq!((state.measured().window, state.percent()), (Some(1_000_000), Some(0.2)));
    }
}

#[test]
fn saved_usage_is_a_total_and_the_next_turn_adds_to_it() {
    let state = new().ready(catalog(), json!({ "items": history(), "contextWindow": 1_000_000,
        "usage": { "contextTokens": 1_500, "contextWindow": 1_000_000, "contextModel": FLASH, "totalTokens": 42_000 } }));
    assert_eq!((state.measured().used, state.measured().total, &state.last_completion), (1_500, Some(42_000), &None));
    let state = state.sent("next").done("next", json!({ "inputTokens": 3_000, "outputTokens": 500, "contextTokens": 3_500, "contextModel": FLASH }));
    assert_eq!(state.measured().total, Some(45_500));
}

#[test]
fn a_restart_that_does_not_say_the_usage_keeps_the_total_and_not_the_measurement() {
    let measured = working().done("user-1", json!({ "contextTokens": 1_000, "contextModel": FLASH, "inputTokens": 800, "outputTokens": 200 }));
    for usage in [Value::Null, json!({ "contextModel": FLASH })] {
        let restored = measured.clone().ready(catalog(), json!({ "items": history(), "usage": usage }));
        assert_eq!((restored.measured().total, restored.percent()), (Some(1_000), None));
        let next = restored.sent("next").done("next", json!({ "contextTokens": 2_000, "contextModel": FLASH, "inputTokens": 1_800, "outputTokens": 200 }));
        assert_eq!(next.measured().total, Some(3_000));
    }
    let other = measured.clone().ready(catalog(), json!({ "sessionId": "other", "items": history() }));
    assert_eq!(other.measured().total, None);
    assert_eq!(measured.ready(catalog(), json!({ "items": history(), "usage": { "totalTokens": 500 } })).measured().total, Some(500));
}

#[test]
fn a_history_without_a_measurement_shows_only_the_limit() {
    for usage in [Value::Null, json!({ "contextModel": FLASH, "totalTokens": 42_000 })] {
        let shown = shown_usage(&new().ready(catalog(), json!({ "items": history(), "usage": usage }))).unwrap();
        assert_eq!((shown.measured, context_percent(Some(&shown)), context_tokens_label(&shown).as_str()), (Some(false), None, "Límite: 1 M tokens"));
    }
}

#[test]
fn another_model_invalidates_the_measurement_and_keeps_the_total() {
    let measured = working().done("user-1", json!({ "contextTokens": 1_500, "contextWindow": 1_000_000, "inputTokens": 1_300, "outputTokens": 200 }));
    let changed = measured.clone().model("small");
    assert_eq!((changed.measured().window, changed.measured().total, changed.percent()), (Some(32_000), Some(1_500), None));
    let next = changed.sent("next").done("next", json!({ "contextTokens": 2_000, "contextModel": "small", "inputTokens": 1_800, "outputTokens": 200 }));
    assert_eq!((next.measured().window, next.percent()), (Some(32_000), Some(6.25)));
    assert_eq!(measured.model("unknown").window(), None, "nunca se hereda el límite de otro");
    // Un turno que empezó con el modelo anterior tampoco repone su ventana.
    let late = working().model("small").done("user-1", json!({ "contextTokens": 1_500, "contextWindow": 1_000_000, "contextModel": FLASH, "inputTokens": 1_300, "outputTokens": 200 }));
    assert_eq!((late.measured().window, late.measured().total, late.percent()), (Some(32_000), Some(1_500), None));
}

#[test]
fn a_missing_or_impossible_measurement_is_unknown() {
    let state = working().done("user-1", json!({ "inputTokens": 20_000, "outputTokens": 1_000, "contextModel": FLASH }));
    assert_eq!((state.measured().total, state.measured().measured, state.percent()), (Some(21_000), Some(false), None));
    for wrong in [json!(-1), json!(1.5), json!("1000000"), json!(9_007_199_254_740_992_u64)] {
        let state = working().done("user-1", json!({ "contextModel": FLASH, "contextTokens": wrong, "contextWindow": wrong, "totalTokens": wrong }));
        assert_eq!((state.measured().window, state.measured().measured, state.percent()), (Some(1_000_000), Some(false), None), "{wrong}");
    }
}

#[test]
fn live_totals_are_absolute_and_a_cost_of_zero_is_a_cost() {
    let metrics = json!({ "inputTokens": 150, "outputTokens": 30, "totalTokens": 180, "cachedReadTokens": 80, "reasoningTokens": 18, "requests": 2, "costUsd": 0,
        "partial": false, "costPartial": false });
    let usage = json!({ "contextModel": FLASH, "contextTokens": 60, "contextWindow": 1000, "inputTokens": 150, "outputTokens": 30, "apiUsage": metrics });
    let params = json!({ "usage": usage, "apiUsage": metrics, "status": "completed" });
    let state = working().says("usage/updated", params.clone()).says("turn/completed", params);
    assert_eq!((state.measured().total, state.measured().used, state.cost_usd), (Some(180), 60, Some(0.0)));
    assert_eq!(state.api_usage.as_ref().unwrap().requests, Some(2));
    let mut saved = usage;
    saved["totalTokens"] = json!(180);
    let restored = state.clone().ready(vec![], json!({ "usage": saved }));
    assert_eq!((&restored.api_usage, restored.cost_usd), (&state.api_usage, Some(0.0)));
    let fresh = restored.ready(vec![], json!({ "sessionId": "new" }));
    assert_eq!((&fresh.api_usage, fresh.cost_usd), (&None, None));
}
