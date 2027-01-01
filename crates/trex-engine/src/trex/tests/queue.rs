//! La cola: lo que lee el CLI, lo que se le entrega y cuándo se confirma. De `scripts/trex-session.test.mjs` y `scripts/queue-send-now.test.mjs`.
use serde_json::json;

use super::harness::*;
use crate::chat::{ChatItem, Tone};
use crate::json::Fields;
use crate::queue::INBOX_WAKE;
use crate::session::{ChatSession, Delivery};

fn acks(h: &Harness) -> Vec<String> { h.args_of("message_queue_ack").iter().map(|args| args.text("receiptId").to_string()).collect() }

#[tokio::test(start_paused = true)]
async fn a_receipt_is_confirmed_only_when_the_cli_says_the_model_has_it() {
    let h = chat().ready().await;
    let turn = h.working().await;
    h.line(json!({ "jsonrpc": "2.0", "id": "inbox-1", "method": "inbox/read", "params": { "sessionId": "session", "messageId": turn } })).await;
    assert_eq!(acks(&h), [""; 0]);
    let answer = h.writes().into_iter().find(|write| write.message["id"] == "inbox-1").expect("una respuesta");
    assert_eq!(answer.message["result"]["receiptId"], "receipt-1");
    h.event("inbox/consumed", "unrelated-turn", json!({ "receiptId": "receipt-1" })).await;
    assert_eq!(acks(&h), [""; 0], "otro mensaje no confirma este recibo");
    h.event("inbox/consumed", &turn, json!({ "receiptId": "receipt-1" })).await;
    assert_eq!(acks(&h), ["receipt-1"]);
    assert!(h.state().items.iter().any(|item| matches!(item, ChatItem::User(user) if user.id == "queued-1" && user.from_queue == Some(true))));
}

#[tokio::test(start_paused = true)]
async fn a_closed_chat_does_not_answer_the_cli() {
    let h = chat().ready().await;
    let turn = h.working().await;
    h.leave("close");
    h.line(json!({ "jsonrpc": "2.0", "id": "inbox-1", "method": "inbox/read", "params": { "sessionId": "session", "messageId": turn } })).await;
    assert!(!h.writes().iter().any(|write| write.message["id"] == "inbox-1"));
    assert_eq!(h.queue_calls(), [""; 0]);
}

#[tokio::test(start_paused = true)]
async fn the_queue_travels_as_a_turn_and_is_confirmed_once_it_is_accepted() {
    let h = chat().hold(&["turn/start"]).ready().await;
    let mut delivered = h.send(INBOX_WAKE);
    h.pump().await;
    let turn = h.last_request("turn/start");
    assert!(turn.params().text("text").ends_with("Mensaje 1 (queued-1):\nPreserva los archivos"));
    assert_eq!((turn.params().text("display"), acks(&h).len()), ("Preserva los archivos", 0));
    h.respond(&turn, json!({ "accepted": true }));
    assert_eq!((delivered.outcome().await, acks(&h)), (Some(true), vec!["receipt-1".to_string()]));
}

#[tokio::test(start_paused = true)]
async fn it_tells_its_own_turn_that_messages_are_waiting_without_sending_them() {
    let h = chat().ready().await;
    let notify = |h: &Harness| h.session.clone().notify_inbox();
    assert_eq!(notify(&h).await, Err("Sin turno activo.".into()));
    let turn = h.working().await;
    assert!(h.session.reads_inbox());
    assert_eq!(notify(&h).await, Ok(()));
    let last = h.writes().pop().unwrap();
    assert_eq!((last.method(), last.params()), ("inbox/available", &json!({ "sessionId": "session", "messageId": turn })));
    assert_eq!((h.queue_calls().len(), h.requests("turn/interrupt").len()), (0, 0));

    h.hold("inbox/available");
    let late = tokio::spawn(notify(&h));
    h.pump().await;
    h.respond(&h.last_request("inbox/available"), json!({ "notified": false }));
    assert_eq!(late.await.unwrap(), Err("El turno ya terminó.".into()));
    h.complete(&turn, "completed").await;
    assert_eq!(notify(&h).await, Err("Sin turno activo.".into()));
    assert_eq!(h.session.clone().steer(outgoing("texto")).await, Delivery::Defer, "no se puede añadir texto a un turno");
}

#[tokio::test(start_paused = true)]
async fn an_uncertain_action_needs_an_explicit_review() {
    let h = chat().opened(json!({ "recoveryRequired": true })).ready().await;
    assert!(!h.sends("Continue").await);
    assert_eq!((h.user_writes().len(), h.requests("session/recover").len()), (0, 0));
    assert!(h.run("recover"));
    h.pump().await;
    assert_eq!(h.last_request("session/recover").params(), &json!({ "sessionId": "session", "action": "acknowledge" }));
    assert!(h.sends("Continue after review").await);
}

#[tokio::test(start_paused = true)]
async fn a_turn_that_ends_uncertain_says_at_once_how_to_continue_and_only_once() {
    let h = chat().ready().await;
    let turn = h.working().await;
    h.event("turn/completed", &turn, json!({ "status": "failed", "recoveryRequired": true })).await;
    let advice: Vec<_> = h.state().items.into_iter().filter_map(|item| match item { ChatItem::Notice(notice) if notice.text.contains("/recover") => Some(notice.tone), _ => None }).collect();
    assert_eq!(advice, [Tone::Warn], "antes de escribir nada");
    assert!(!h.sends("puedes continuar").await);
    assert_eq!((h.user_writes().len(), h.requests("session/recover").len()), (1, 0), "nunca se confirma solo");
    assert!(h.told("Escribe /recover"));
}

#[tokio::test(start_paused = true)]
async fn compacting_needs_a_cli_that_can_and_a_quiet_chat() {
    let h = chat().opened(json!({ "contextManagement": {} })).ready().await;
    assert_eq!(h.session.extras().supports_compact, Some(true));
    assert!(h.run("compact"));
    h.pump().await;
    let compact = h.last_request("session/compact");
    assert_eq!(compact.params(), &json!({ "sessionId": "session" }));
    let usage = json!({ "contextModel": "deepseek", "apiUsage": { "requests": 2, "inputTokens": 100, "outputTokens": 20, "totalTokens": 120, "costUsd": null } });
    h.respond(&compact, json!({ "sessionId": "session", "mode": "ask", "model": "deepseek", "effort": "high", "items": [], "contextManagement": { "archivedMessages": 8 }, "usage": usage }));
    h.pump().await;
    let state = h.state();
    assert_eq!((state.api_usage.unwrap().total_tokens, state.models[1].value.as_str(), state.usage.unwrap().measured), (Some(120), "mini", Some(false)));
    h.working().await;
    h.run("compact");
    h.pump().await;
    assert_eq!(h.requests("session/compact").len(), 1);
    assert!(!h.run("init"), "otra orden no es suya");
    let old = chat().ready().await;
    old.run("compact");
    assert!(old.told("Actualiza Trex CLI para resumir"));
}
