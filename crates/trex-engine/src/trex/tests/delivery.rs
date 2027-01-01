//! Enviar mientras el CLI trabaja, arranca o se detiene. De la parte de Trex CLI de `scripts/queue-send-now.test.mjs` y de `scripts/trex-session.test.mjs`.
//!
//! En todas, lo que espera en la cola no se toca y nada se vuelve a enviar solo por mucho que pase el tiempo.
use serde_json::{json, Value};

use super::harness::*;
use crate::chat::CompletionStatus::*;
use crate::json::Fields;
use crate::session::ChatSession;

fn assert_queue_untouched(h: &Harness) { assert_eq!(h.queue_calls(), [""; 0]); }

/// El mensaje llegó entero al CLI y al hilo.
fn assert_complete(h: &Harness, write: &Write) {
    let (sent, params) = (full_message(), write.params());
    assert_eq!((params.text("text"), params.text("display")), (sent.text.as_str(), "Complete request"));
    assert_eq!(params["images"], json!([{ "mediaType": "image/png", "data": "aW1nLTE=" }, { "mediaType": "image/webp", "data": "aW1nLTI=" }]));
    let user = h.user("Complete request");
    assert_eq!((user.images, user.previews), (2, sent.previews));
}

#[tokio::test(start_paused = true)]
async fn an_immediate_message_with_nothing_running_is_a_normal_one() {
    let h = chat().open();
    assert_eq!(h.send_now(full_message()).outcome().await, Some(true));
    assert_eq!(h.requests("turn/interrupt").len(), 0);
    assert_complete(&h, &h.user_writes()[0]);
    h.complete(&h.user_writes()[0].user(), "completed").await;
    assert_eq!(h.state().pending_turns, 0);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn an_immediate_message_waits_for_the_real_end_of_the_turn() {
    let h = chat().ready().await;
    let old = h.working().await;
    let mut pending = h.send_now(full_message());
    assert_eq!(h.state().interrupted_message_ids, [old.as_str()], "se marca antes de esperar a nada");
    assert_eq!(pending.outcome().await, None, "que acepte la interrupción no es que haya terminado");
    assert_eq!(h.last_request("turn/interrupt").params(), &json!({ "sessionId": "session", "messageId": old }));
    for params in [json!({ "sessionId": "foreign-conversation", "status": "completed" }), json!({ "messageId": "unknown-message", "status": "completed" })] {
        h.event("turn/completed", &old, params).await;
    }
    h.event("tool/result", &old, json!({ "id": "tool", "output": "done" })).await;
    h.event("turn/started", &old, json!({ "turnId": "old-turn" })).await;
    assert_eq!((pending.outcome().await, h.user_writes().len()), (None, 1));
    h.complete(&old, "completed").await;
    assert_eq!(pending.outcome().await, Some(true));
    assert_eq!((h.last(), h.state().pending_message_ids), (Interrupted, vec![h.user_writes()[1].user()]), "lo que se detuvo aquí acaba detenido");
    assert_complete(&h, &h.user_writes()[1]);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_message_without_confirmation_may_have_started_and_is_interrupted_too() {
    let h = chat().hold(&["turn/start"]).ready().await;
    let mut old = h.send("old pending IPC");
    h.pump().await;
    let request = h.user_writes()[0].clone();
    let mut pending = h.send_now(full_message());
    assert_eq!((old.outcome().await, pending.outcome().await), (Some(false), None));
    h.release("turn/start");
    h.complete(&request.user(), "interrupted").await;
    assert_eq!(pending.outcome().await, Some(true));
    h.reject(&request, "late failure of obsolete RPC");
    h.pump().await;
    assert_eq!((h.user_writes().len(), h.state().pending_turns, h.notices().len()), (2, 1, 0));
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_message_that_waits_for_the_start_is_not_replaced_and_its_failure_is_seen() {
    for stage in ["spawn", "initialize", "session/start"] {
        let h = chat().open();
        h.hold(stage);
        let mut original = h.send("original send that will fail during startup");
        h.pump().await;
        assert_eq!(h.send_now(full_message()).outcome().await, Some(false), "{stage}");
        assert_eq!(h.state().interrupted_message_ids.len(), 0);
        if stage == "spawn" { h.spawned(Err("original spawn failed")); } else { h.reject(&h.last_request(stage), "original start failed"); }
        assert_eq!((original.outcome().await, h.last(), h.user_writes().len()), (Some(false), Failed, 0), "{stage}");
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn only_one_immediate_message_can_wait() {
    let h = chat().ready().await;
    let old = h.working().await;
    let mut first = h.send_now(outgoing("first replacement"));
    assert_eq!(h.send_now(outgoing("concurrent replacement")).outcome().await, Some(false));
    assert_eq!(h.requests("turn/interrupt").len(), 1);
    h.stop();
    assert_eq!(first.outcome().await, Some(false));
    h.complete(&old, "interrupted").await;
    assert_eq!(h.user_writes().len(), 1);
    assert_queue_untouched(&h);
}

// --- Detener ----------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn stopping_a_message_that_waits_for_the_start_means_it_never_leaves() {
    for stage in ["spawn", "initialize", "session/start"] {
        for immediate in [false, true] {
            let h = chat().open();
            h.hold(stage);
            let mut pending = if immediate { h.send_now(full_message()) } else { h.send("Do not deliver") };
            h.pump().await;
            h.stop();
            assert_eq!((pending.outcome().await, h.state().pending_turns, h.last()), (Some(false), 0, Interrupted), "{stage}");
            h.release(stage);
            match stage {
                "spawn" => h.spawned(Ok(())),
                "initialize" => h.respond(&h.last_request(stage), json!({ "protocolVersion": 1 })),
                _ => h.respond(&h.last_request(stage), json!({ "sessionId": "conversation-late", "mode": "ask", "items": [], "instructionsApplied": true })),
            }
            h.pump().await;
            assert_eq!(h.user_writes().len(), 0, "{stage}");
            assert_queue_untouched(&h);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn stopping_a_message_already_written_keeps_its_turn_until_it_ends() {
    for immediate in [false, true] {
        let h = chat().hold(&["turn/start"]).ready().await;
        let mut sent = if immediate { h.send_now(outgoing("Old request")) } else { h.send("Old request") };
        h.pump().await;
        h.stop();
        assert_eq!(sent.outcome().await, Some(false));
        assert!(!h.sends("Replacement").await);
        let old = h.user_writes()[0].clone();
        h.respond(&old, json!({ "accepted": true }));
        h.complete(&old.user(), "completed").await;
        assert_eq!((h.last(), h.user_writes().len(), h.notices().len()), (Interrupted, 1, 0));
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn stopping_an_immediate_message_that_waits_retires_it_for_good() {
    let h = chat().ready().await;
    let old = h.working().await;
    let mut pending = h.send_now(full_message());
    h.pump().await;
    h.stop();
    assert_eq!(pending.outcome().await, Some(false));
    h.complete(&old, "interrupted").await;
    assert_eq!(h.user_writes().len(), 1);
    assert_queue_untouched(&h);
    assert_eq!(h.send_now(full_message()).outcome().await, Some(true), "otro intento sí puede salir");
    assert_complete(&h, &h.user_writes()[1]);
}

#[tokio::test(start_paused = true)]
async fn leaving_cancels_an_immediate_message_even_if_the_answer_comes_later() {
    for how in ["restart", "exit", "close"] {
        for starting in [false, true] {
            let h = if starting { chat().hold(&["initialize"]).open() } else { chat().ready().await };
            let old = if starting { None } else { Some(h.working().await) };
            let mut pending = h.send_now(full_message());
            h.pump().await;
            let (greeting, issued) = (h.last_request("initialize"), h.user_writes().len());
            h.leave(how);
            assert_eq!(pending.outcome().await, Some(false), "{how}");
            h.release("initialize");
            match old { Some(old) => h.complete(&old, "completed").await, None => h.respond(&greeting, json!({ "protocolVersion": 1 })) }
            h.pump().await;
            assert_eq!(h.user_writes().len(), issued, "{how}");
            assert_queue_untouched(&h);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_closed_chat_neither_starts_nor_writes() {
    let h = chat().ready().await;
    h.working().await;
    h.leave("close");
    let before = (h.writes().len(), h.spawns().len());
    assert_eq!((h.send_now(full_message()).outcome().await, h.sends("Hola").await), (Some(false), false));
    h.session.clone().start().await;
    assert_eq!((h.writes().len(), h.spawns().len()), before);
    assert_queue_untouched(&h);
}

// --- Lo que no se confirma --------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_previous_turn_has_thirty_seconds_to_end() {
    let h = chat().ready().await;
    let old = h.working().await;
    let mut pending = h.send_now(full_message());
    h.pump().await;
    h.advance(29_999).await;
    assert_eq!((pending.outcome().await, h.user_writes().len()), (None, 1));
    h.advance(1).await;
    assert_eq!(pending.outcome().await, Some(false));
    assert!(h.told("no confirmó el fin del turno anterior"));
    h.complete(&old, "interrupted").await;
    assert_eq!(h.user_writes().len(), 1, "un final que llega después ya no lo manda");
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_refused_interruption_retires_the_immediate_message() {
    let h = chat().hold(&["turn/interrupt"]).ready().await;
    let old = h.working().await;
    let mut pending = h.send_now(full_message());
    h.pump().await;
    h.reject(&h.last_request("turn/interrupt"), "native interrupt rejected");
    assert_eq!(pending.outcome().await, Some(false));
    assert!(h.told("native interrupt rejected"));
    h.complete(&old, "interrupted").await;
    assert_eq!(h.user_writes().len(), 1);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_failed_message_is_never_sent_again_by_itself() {
    for answer in [Err("provider rejected request"), Ok(json!({ "accepted": true })), Ok(json!({}))] {
        let h = chat().hold(&["turn/start"]).ready().await;
        let mut pending = h.send_now(full_message());
        h.pump().await;
        let request = h.user_writes()[0].clone();
        let accepted = answer.as_ref().is_ok_and(|answer: &Value| answer.flag("accepted"));
        match answer { Ok(answer) => h.respond(&request, answer), Err(reason) => h.reject(&request, reason) }
        assert_eq!(pending.outcome().await, Some(accepted));
        if accepted { h.complete(&request.user(), "failed").await; }
        assert_eq!((h.last(), h.state().pending_turns), (Failed, 0));
        h.advance(60_000).await;
        assert_eq!(h.user_writes().len(), 1);
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn an_uncertain_action_blocks_the_message_that_was_waiting() {
    let h = chat().ready().await;
    let old = h.working().await;
    let mut pending = h.send_now(full_message());
    h.pump().await;
    h.event("turn/completed", &old, json!({ "status": "interrupted", "recoveryRequired": true })).await;
    assert_eq!((pending.outcome().await, h.user_writes().len(), h.state().pending_turns), (Some(false), 1, 0));
    assert_eq!(h.send_now(full_message()).outcome().await, Some(false), "insistir no es confirmar");
    assert_eq!(h.requests("session/recover").len(), 0);
    assert_queue_untouched(&h);
}
