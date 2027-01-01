//! Enviar mientras Codex trabaja, arranca o se detiene. De la parte de Codex de `scripts/queue-send-now.test.mjs`.
//!
//! En todas, lo que espera en la cola no se toca y nada se vuelve a enviar solo por mucho que pase el tiempo.
use serde_json::{json, Value};

use super::harness::*;
use crate::chat::{ChatItem, CompletionStatus::*};
use crate::json::Fields;
use crate::queue::{inbox_content, QueueReceipt, QueueSnapshot, QueuedMessage, INBOX_TOOL, INBOX_WAKE};
use crate::session::{ChatSession, Delivery};

fn assert_queue_untouched(h: &Harness) { assert_eq!(h.queue_calls(), [""; 0]); }

/// El mensaje llegó entero a Codex y al hilo.
fn assert_complete(h: &Harness, write: &Write) {
    let (sent, input) = (full_message(), write.params().list("input"));
    let images: Vec<_> = input.iter().filter(|part| part["type"] == "image").map(|part| part.text("url")).collect();
    assert_eq!(images, ["data:image/png;base64,aW1nLTE=", "data:image/webp;base64,aW1nLTI="]);
    assert_eq!(input.last().map(|part| part.text("text")), Some(sent.text.as_str()));
    let user = h.user("Complete request");
    assert_eq!((user.images, user.previews), (2, sent.previews));
}

#[tokio::test(start_paused = true)]
async fn a_message_starts_a_turn_or_joins_the_running_one() {
    let h = chat().ready().await;
    assert!(h.sends("first turn").await);
    let turn = h.turn();
    assert_eq!(h.send(full_message()).outcome().await, Some(true));
    let writes = h.user_writes();
    assert_eq!((writes[0].method(), writes[1].method(), writes[1].params().text("expectedTurnId")), ("turn/start", "turn/steer", turn.as_str()));
    assert_eq!((h.spawns().len(), h.requests("turn/interrupt").len()), (1, 0));
    assert_complete(&h, &writes[1]);
    h.complete(&turn, "completed").await;
    assert_eq!(h.state().pending_turns, 0);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn an_automatic_message_only_joins_the_expected_turn() {
    let h = chat().ready().await;
    let steer = |h: &Harness| h.session.clone().steer(full_message());
    assert_eq!(steer(&h).await, Delivery::Defer, "sin turno no hay a qué sumarse");
    assert!(h.sends("A").await);
    let turn = h.turn();
    assert_eq!(steer(&h).await, Delivery::Accepted);
    let write = h.user_writes().pop().unwrap();
    assert_eq!((write.method(), write.params().text("expectedTurnId")), ("turn/steer", turn.as_str()));
    assert_eq!(h.state().items.iter().filter(|item| item.id() == write.user()).count(), 1);
    h.complete(&turn, "completed").await;
    assert_eq!((h.state().pending_turns, steer(&h).await, h.user_writes().len()), (0, Delivery::Defer, 2));

    assert!(h.sends("B").await);
    h.hold("turn/steer");
    let refused = steer(&h);
    h.pump().await;
    let write = h.last_request("turn/steer");
    h.reject(&write, "no active turn");
    assert_eq!(refused.await, Delivery::Defer);
    assert!(!h.state().items.iter().any(|item| item.id() == write.user()));
    assert_eq!((h.user_writes().len(), h.requests("turn/interrupt").len()), (4, 0));
}

#[tokio::test(start_paused = true)]
async fn leaving_cancels_a_message_that_waits_for_the_start() {
    for how in ["stop", "restart", "reset", "exit", "close"] {
        let h = chat().hold(&["initialize"]).open();
        h.restart();
        h.pump().await;
        let greeting = h.last_request("initialize");
        let mut sent = h.send(full_message());
        assert_eq!(sent.outcome().await, None);
        h.leave(how);
        assert_eq!(sent.outcome().await, Some(false), "{how}");
        h.respond(&greeting, json!({}));
        h.pump().await;
        assert_eq!(h.user_writes().len(), 0, "{how}");
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn a_closed_chat_does_not_send_or_start() {
    let h = chat().ready().await;
    let before = h.writes().len();
    h.leave("close");
    assert_eq!(h.send(full_message()).outcome().await, Some(false));
    assert_eq!((h.spawns().len(), h.writes().len()), (1, before));
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn leaving_cancels_a_message_that_waits_for_the_previous_one() {
    for how in ["stop", "restart", "reset", "exit", "close"] {
        let h = chat().ready().await;
        h.hold("turn/start");
        let mut old = h.say("issued but not acknowledged");
        h.pump().await;
        let request = h.last_request("turn/start");
        let mut waiting = h.send(full_message());
        assert_eq!((waiting.outcome().await, h.user_writes().len()), (None, 1), "van de una en una");
        h.leave(how);
        assert_eq!(waiting.outcome().await, Some(false), "{how}");
        h.respond(&request, json!({ "turn": { "id": "obsolete-turn" } }));
        assert_ne!(old.outcome().await, Some(true), "{how}");
        assert_eq!(h.user_writes().len(), 1, "{how}");
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn a_late_write_failure_does_not_touch_the_request_with_the_same_number() {
    let h = chat().hold(&["escribir initialize"]).open();
    h.restart();
    h.pump().await;
    let old = h.last_request("initialize");
    h.release("escribir initialize");
    h.hold("initialize");
    h.restart();
    h.pump().await;
    let new = h.last_request("initialize");
    assert!(new.process != old.process && new.message["id"] == old.message["id"]);
    h.finish("escribir initialize", Err("obsolete initialize IPC failure"));
    h.pump().await;
    h.release("initialize");
    h.respond(&new, json!({}));
    assert_eq!(h.send(full_message()).outcome().await, Some(true));
    assert_eq!((h.user_writes().len(), &h.user_writes()[0].process), (1, &new.process));
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn stopping_invalidates_a_message_being_added_to_the_turn() {
    let h = chat().ready().await;
    assert!(h.sends("active turn").await);
    let turn = h.turn();
    h.hold("turn/steer");
    let mut added = h.send(full_message());
    h.pump().await;
    h.stop();
    h.respond(&h.last_request("turn/steer"), json!({ "turnId": turn }));
    assert_eq!(added.outcome().await, Some(false));
    h.complete(&turn, "interrupted").await;
    assert_eq!(h.user_writes().len(), 2);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_new_conversation_never_inherits_the_turn_of_the_old_one() {
    let h = chat().ready().await;
    h.hold("turn/start");
    let mut first = h.say("A on the old thread");
    h.pump().await;
    let request = h.last_request("turn/start");
    h.hold("thread/start");
    h.reset();
    h.pump().await;
    let opening = h.last_request("thread/start");
    h.line(json!({ "method": "turn/started", "params": { "threadId": request.params()["threadId"], "turn": { "id": "obsolete" } } }));
    h.pump().await;
    assert_eq!(h.turn_id(), None, "los avisos del hilo anterior ya no cuentan");
    let mut third = h.say("C on the new thread");
    h.respond(&opening, json!({ "thread": { "id": "replacement" }, "model": "offline-model" }));
    h.release("turn/start");
    assert_eq!((third.outcome().await, h.user_writes().len()), (None, 1), "C espera a que acabe la entrega de A");
    h.respond(&request, json!({ "turn": { "id": "obsolete" } }));
    assert_eq!((first.outcome().await, third.outcome().await), (Some(false), Some(true)));
    let write = h.user_writes().pop().unwrap();
    assert_eq!((write.method(), write.params().text("threadId"), write.params().get("expectedTurnId")), ("turn/start", "replacement", None));
    assert_eq!(h.turn_id(), Some(h.turn()));
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_clear_rejection_frees_a_stopped_chat_and_a_lost_write_does_not() {
    let h = chat().ready().await;
    h.hold("turn/start");
    let mut first = h.say("A rejected before having a turn");
    h.pump().await;
    h.stop();
    assert!(!h.sends("B before the rejection").await);
    h.reject(&h.last_request("turn/start"), "start definitively rejected");
    assert_eq!(first.outcome().await, Some(false));
    assert_eq!((h.pending().len(), h.state().pending_turns, h.state().completed_turn_ids.len()), (0, 0, 0));
    h.release("turn/start");
    assert!(h.sends("B after the rejection").await);
    assert_eq!((h.user_writes().len(), h.requests("turn/interrupt").len()), (2, 0));

    let h = chat().ready().await;
    h.hold("escribir turn/start");
    let mut first = h.say("A with uncertain delivery");
    h.pump().await;
    h.stop();
    h.finish("escribir turn/start", Err("uncertain IPC transport failure"));
    assert_eq!(first.outcome().await, Some(false));
    assert!(!h.sends("B must not join an unknown turn").await);
    h.advance(60_000).await;
    assert!(!h.sends("time does not settle it").await);
    assert_eq!(h.user_writes().len(), 1);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn stopping_before_anything_was_sent_blocks_nothing() {
    let h = chat().hold(&["initialize"]).open();
    let mut first = h.say("cancelled during the start");
    h.pump().await;
    h.stop();
    assert_eq!(first.outcome().await, Some(false));
    h.release("initialize");
    h.respond(&h.last_request("initialize"), json!({}));
    assert!(h.sends("sent after the start").await);
    assert_eq!((h.user_writes().len(), h.user_writes()[0].method()), (1, "turn/start"));
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_success_that_crosses_a_stop_counts_as_interrupted() {
    let h = chat().ready().await;
    assert!(h.sends("stopped immediately").await);
    let (turn, user) = (h.turn(), h.user_writes()[0].user());
    h.stop();
    assert!(!h.sends("rejected until it ends").await);
    h.complete(&turn, "completed").await;
    assert_eq!(h.last(), (Interrupted, vec![user]));
    assert!(!h.state().items.iter().any(|item| matches!(item, ChatItem::Turn(_))));
    assert_eq!(h.user_writes().len(), 1);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn a_stop_stays_on_its_turn_until_it_ends() {
    for timing in ["known turn", "notification first", "answer first"] {
        let h = chat().ready().await;
        if timing != "known turn" { h.hold("turn/start"); }
        let mut first = h.say("A must remain stopped");
        h.pump().await;
        let request = h.last_request("turn/start");
        let turn = if timing == "known turn" { h.turn() } else { "stopped-before-ack".into() };
        h.stop();
        assert_eq!(h.say("B after the stop").outcome().await, Some(false), "{timing}");
        if timing != "known turn" {
            let started = json!({ "method": "turn/started", "params": { "threadId": h.conversation(), "turn": { "id": turn } } });
            if timing == "notification first" { h.line(started.clone()); h.pump().await; }
            h.respond(&request, json!({ "turn": { "id": turn } }));
            h.pump().await;
            if timing == "answer first" { h.line(started); }
            assert_eq!(first.outcome().await, Some(false), "{timing}");
        }
        h.pump().await;
        let stops = h.requests("turn/interrupt");
        assert!(!stops.is_empty() && stops.iter().all(|write| write.params().text("turnId") == turn), "{timing}: {stops:?}");
        assert_eq!(h.user_writes().len(), 1, "{timing}");
        h.release("turn/start");
        h.complete(&turn, "interrupted").await;
        assert!(h.sends("sent after it ended").await, "{timing}");
        let writes = h.user_writes();
        assert_eq!((writes.len(), writes[1].method()), (2, "turn/start"), "{timing}");
        assert_ne!(h.turn(), turn);
        h.complete(&h.turn(), "completed").await;
        h.advance(60_000).await;
        assert_eq!(h.user_writes().len(), 2, "{timing}");
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn the_end_of_a_turn_leaves_what_was_not_sent_to_it() {
    let h = chat().ready().await;
    assert!(h.sends("A").await);
    let (turn_a, a) = (h.turn(), h.user_writes()[0].user());
    h.hold("turn/steer");
    let mut second = h.say("B");
    h.pump().await;
    let request = h.last_request("turn/steer");
    let b = request.user();
    let mut third = h.say("C");
    assert_eq!(third.outcome().await, None);
    let c = h.user("C").id;
    assert_eq!(h.pending(), [&*a, &*b, &*c]);
    h.complete(&turn_a, "completed").await;
    assert_eq!((h.last(), h.pending()), ((Completed, vec![a.clone(), b.clone()]), vec![c.clone()]));
    assert_eq!((third.outcome().await, h.user_writes().len()), (None, 2));

    h.respond(&request, json!({ "turnId": turn_a }));
    assert_eq!((second.outcome().await, third.outcome().await), (Some(true), Some(true)));
    let write = h.user_writes().pop().unwrap();
    assert_eq!((write.method(), write.user()), ("turn/start", c.clone()));
    let turn_c = h.turn();
    assert_eq!((h.user("C").provider_turn_id, h.turn_id(), h.last().1), (Some(turn_c.clone()), Some(turn_c.clone()), vec![a, b]));
    h.complete(&turn_a, "completed").await;
    assert_eq!(h.pending(), [&*c], "un final repetido no se lleva a C");
    h.complete(&turn_c, "completed").await;
    assert_eq!((h.last(), h.state().pending_turns), ((Completed, vec![c]), 0));
    h.advance(60_000).await;
    assert_eq!(h.user_writes().len(), 3);
    assert_queue_untouched(&h);
}

#[tokio::test(start_paused = true)]
async fn an_image_codex_makes_goes_to_the_library_and_a_failed_one_does_not() {
    let h = chat().ready().await;
    assert!(h.sends("Dibuja un faro").await);
    let turn = h.turn();
    let end = |item: Value| h.line(json!({ "method": "item/completed", "params": { "threadId": h.conversation(), "turnId": turn, "item": item } }));
    let made = json!({ "type": "imageGeneration", "id": "ig-1", "status": "completed", "revisedPrompt": "Un faro", "result": "AAAA" });
    end(made.clone());
    end(json!({ "type": "imageGeneration", "id": "ig-2", "status": "failed", "failure": { "type": "usageLimitExceeded" } }));
    h.pump().await;
    let kept = h.args_of("images_import");
    assert_eq!((kept.len(), &kept[0]["item"]), (1, &made));
    assert_eq!(kept[0]["session"], h.session.session_id);
}

#[tokio::test(start_paused = true)]
async fn a_rejected_addition_fails_alone_and_the_turn_goes_on() {
    for waiting in [false, true] {
        let h = chat().ready().await;
        assert!(h.sends("A").await);
        let (turn, a) = (h.turn(), h.user_writes()[0].user());
        let delta = |text: &str| h.line(json!({ "method": "item/agentMessage/delta", "params": { "threadId": h.conversation(), "turnId": turn, "itemId": "live", "delta": text } }));
        delta("A is still responding");
        h.hold("turn/steer");
        let mut second = h.say("B");
        h.pump().await;
        let request = h.last_request("turn/steer");
        let mut third = waiting.then(|| h.say("C"));
        h.pump().await;
        h.reject(&request, "B was rejected; A is still running");
        assert_eq!(second.outcome().await, Some(false));
        assert_eq!((h.turn_id(), h.last()), (Some(turn.clone()), (Failed, vec![request.user()])));
        assert!(h.pending().contains(&a) && !h.pending().contains(&request.user()));
        let mut third = third.take().unwrap_or_else(|| h.say("C"));
        h.pump().await;
        let write = h.last_request("turn/steer");
        assert_eq!((h.user_writes().len(), write.params().text("expectedTurnId")), (3, turn.as_str()));
        h.respond(&write, json!({ "turnId": turn }));
        assert_eq!(third.outcome().await, Some(true));
        assert_eq!((h.user("C").provider_turn_id, h.pending()), (Some(turn.clone()), vec![a.clone(), write.user()]));
        delta("; C was accepted");
        h.complete(&turn, "completed").await;
        assert_eq!((h.last(), h.pending().len(), h.state().pending_turns), ((Completed, vec![a, write.user()]), 0, 0));
        let live = h.state().items.into_iter().find_map(|item| match item { ChatItem::Text(text) if text.id == "live" => Some(text), _ => None }).unwrap();
        assert_eq!((live.text.as_str(), live.done), ("A is still responding; C was accepted", true));
        h.advance(60_000).await;
        assert_eq!((h.user_writes().len(), h.requests("turn/interrupt").len()), (3, 0));
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn a_rejection_after_the_end_of_the_turn_corrects_only_its_message() {
    for waiting in [false, true] {
        let h = chat().ready().await;
        assert!(h.sends("A").await);
        let turn = h.turn();
        h.hold("turn/steer");
        let mut second = h.say("B");
        h.pump().await;
        let (request, third) = (h.last_request("turn/steer"), waiting.then(|| h.say("C")));
        h.complete(&turn, "completed").await;
        assert!(h.last().0 == Completed && h.last().1.contains(&request.user()));
        h.reject(&request, "rejected although A already ended");
        assert_eq!(second.outcome().await, Some(false));
        assert_eq!((h.last(), h.user("B").provider_turn_id), ((Failed, vec![request.user()]), None));
        assert!(h.state().last_completion.unwrap().item_ids.is_empty(), "no se queda con la respuesta de A");
        if let Some(mut third) = third {
            assert_eq!(third.outcome().await, Some(true));
            let write = h.last_request("turn/start");
            assert_eq!(h.pending(), [write.user()]);
            h.complete(&h.turn(), "completed").await;
            assert_eq!(h.last(), (Completed, vec![write.user()]));
        }
        h.advance(60_000).await;
        assert_eq!((h.pending().len(), h.user_writes().len()), (0, if waiting { 3 } else { 2 }));
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn a_stop_after_the_end_waits_for_the_message_still_on_its_way() {
    for reply in ["rejected", "accepted", "lost"] {
        let h = chat().ready().await;
        assert!(h.sends("A").await);
        let (turn, a) = (h.turn(), h.user_writes()[0].user());
        h.hold(if reply == "lost" { "escribir turn/steer" } else { "turn/steer" });
        let mut second = h.say("B");
        h.pump().await;
        let request = h.last_request("turn/steer");
        h.complete(&turn, "completed").await;
        h.stop();
        assert!(!h.sends("C before knowing about B").await, "{reply}");
        assert_eq!((h.turn_id(), h.pending().len(), h.last().1), (None, 0, vec![a, request.user()]));
        match reply {
            "rejected" => h.reject(&request, "B definitively rejected"),
            "accepted" => h.respond(&request, json!({ "turnId": turn })),
            _ => h.finish("escribir turn/steer", Err("B delivery uncertain")),
        }
        assert_eq!(second.outcome().await, Some(false), "{reply}");
        assert_eq!((h.turn_id(), h.state().pending_turns, h.requests("turn/interrupt").len(), h.user_writes().len()), (None, 0, 0, 2), "{reply}");
        if reply == "lost" {
            h.advance(60_000).await;
            assert!(!h.sends("still blocked").await);
            continue;
        }
        assert_eq!(h.last().0, if reply == "rejected" { Failed } else { Completed });
        h.release("turn/steer");
        assert_eq!(h.send(full_message()).outcome().await, Some(true), "{reply}");
        let write = h.user_writes().pop().unwrap();
        assert_eq!((write.method(), write.params().get("expectedTurnId")), ("turn/start", None));
        assert_complete(&h, &write);
        h.complete(&turn, "completed").await;
        assert_eq!(h.pending(), [write.user()]);
        h.complete(&h.turn(), "completed").await;
        assert_eq!(h.last(), (Completed, vec![write.user()]));
        h.advance(60_000).await;
        assert_eq!(h.user_writes().len(), 3);
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn the_last_of_two_new_conversations_wins() {
    for order in [[1, 0], [0, 1]] {
        let h = chat().ready().await;
        h.hold("thread/start");
        h.reset();
        h.pump().await;
        h.reset();
        h.pump().await;
        let openings = h.requests("thread/start").split_off(1);
        assert!(openings.len() == 2 && openings[0].process == openings[1].process);
        for index in order {
            let (thread, model) = [("obsolete", "obsolete-model"), ("latest", "latest-model")][index];
            h.respond(&openings[index], json!({ "thread": { "id": thread }, "model": model }));
            h.pump().await;
            assert_ne!(h.thread_id().as_deref(), Some("obsolete"));
        }
        assert_eq!((h.thread_id().as_deref(), h.state().model.as_deref()), (Some("latest"), Some("latest-model")));
        assert_eq!(h.notices().len(), 0, "lo que ya no hace falta no es un fallo");
        assert_eq!(h.send(full_message()).outcome().await, Some(true));
        let (write, turn) = (h.last_request("turn/start"), h.turn());
        assert_eq!(write.params()["threadId"], "latest");
        h.complete_in("obsolete", &turn, "completed").await;
        assert_eq!(h.pending(), [write.user()]);
        h.complete_in("latest", &turn, "completed").await;
        assert_eq!(h.last(), (Completed, vec![write.user()]));
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn stopping_what_was_not_sent_leaves_the_new_conversation_free() {
    for old in ["rejected after the stop", "rejected before the stop", "none"] {
        let h = chat().ready().await;
        let first = if old == "none" { None } else {
            h.hold("turn/start");
            let sent = h.say("A on the old thread");
            h.pump().await;
            Some((sent, h.last_request("turn/start")))
        };
        if old != "rejected after the stop" { h.hold("thread/start"); }
        h.reset();
        h.pump().await;
        if let ("rejected before the stop", Some((_, request))) = (old, &first) { h.reject(request, "obsolete"); }
        h.pump().await;
        h.release("turn/start");
        let before = h.user_writes().len();
        let mut third = h.say("C cancelled before being sent");
        h.pump().await;
        h.stop();
        assert_eq!(third.outcome().await, Some(false), "{old}");
        if let ("rejected after the stop", Some((_, request))) = (old, &first) { h.reject(request, "obsolete"); } else {
            h.release("thread/start");
            h.respond(&h.last_request("thread/start"), json!({ "thread": { "id": "replacement" }, "model": "offline-model" }));
        }
        if let Some((mut sent, _)) = first { assert_eq!(sent.outcome().await, Some(false)); }
        h.pump().await;
        let thread = h.thread_id().unwrap();
        assert!(h.sends("D").await, "{old}");
        let write = h.last_request("turn/start");
        assert_eq!((h.user_writes().len(), write.params().text("threadId"), h.requests("turn/interrupt").len()), (before + 1, thread.as_str(), 0));
        assert_eq!(h.pending(), [write.user()]);
        h.complete_in(&thread, &h.turn(), "completed").await;
        assert_eq!(h.last(), (Completed, vec![write.user()]));
        assert_queue_untouched(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn the_first_message_can_be_stopped_too() {
    let h = chat().hold(&["turn/start"]).open();
    let mut first = h.say("starts the process");
    h.pump().await;
    assert_eq!((h.spawns().len(), h.user_writes().len()), (1, 1));
    h.stop();
    assert!(!h.sends("cannot bypass the stop").await);
    h.respond(&h.last_request("turn/start"), json!({ "turn": { "id": "first" } }));
    assert_eq!(first.outcome().await, Some(false));
    assert_eq!(h.last_request("turn/interrupt").params()["turnId"], "first");
    h.complete("first", "interrupted").await;
    h.release("turn/start");
    assert!(h.sends("after it ended").await);
    assert_eq!(h.user_writes().len(), 2);
    assert_queue_untouched(&h);
}

// --- La cola ----------------------------------------------------------------------------

fn receipt(id: &str, message: &str) -> QueueReceipt {
    let sent = full_message();
    let message = QueuedMessage { id: message.into(), text: sent.text, images: sent.images, previews: sent.previews, created_at: 1, delivery: None };
    QueueReceipt { id: id.into(), messages: vec![message] }
}
fn only(receipt: Option<QueueReceipt>) -> QueueSnapshot { QueueSnapshot { receipt, ..QueueSnapshot::default() } }
fn shown(h: &Harness, id: &str) -> usize { h.state().items.iter().filter(|item| item.id() == id).count() }

#[tokio::test(start_paused = true)]
async fn a_read_of_the_queue_is_confirmed_once_it_is_written_and_never_repeated() {
    let mut setup = chat();
    setup.hold = &["escribir "];
    let h = setup.ready().await;
    assert!(h.sends("Original work").await);
    h.set_queue(only(Some(receipt("r-first", "queued"))));
    let request = json!({ "id": "queue-read", "method": "item/tool/call", "params": { "threadId": h.conversation(), "tool": INBOX_TOOL, "arguments": {} } });
    h.line(request.clone());
    h.pump().await;
    assert_eq!((h.replies().len(), h.queue_calls(), shown(&h, "queued")), (1, vec!["read".to_string()], 0), "sin terminar de escribirse no se confirma");
    h.release("escribir ");
    h.finish("escribir ", Ok(()));
    h.pump().await;
    let content = h.replies()[0]["result"].list("contentItems").to_vec();
    assert_eq!(content.iter().filter(|part| part["type"] == "inputImage").count(), 2);
    assert!(json!(content).to_string().contains("informe final ñ.csv") && !json!(content).to_string().contains("preview-one"));
    assert_eq!((h.queue_calls(), shown(&h, "queued")), (vec!["read".to_string(), "ack".into()], 1));

    h.set_queue(only(Some(receipt("r-later", "later"))));
    h.line(request);
    h.pump().await;
    assert_eq!(h.queue_calls().iter().filter(|call| *call == "read").count(), 1, "la misma petición no lee lo que llegó después");
    assert_eq!((shown(&h, "queued"), shown(&h, "later")), (1, 0));
    assert!(h.args_of("message_queue_ack").iter().all(|args| args["receiptId"] == "r-first"));
}

#[tokio::test(start_paused = true)]
async fn a_read_that_could_not_be_answered_is_answered_again_from_its_receipt() {
    let mut setup = chat();
    setup.hold = &["escribir "];
    let h = setup.ready().await;
    assert!(h.sends("Original work").await);
    h.set_queue(only(Some(receipt("r-first", "queued"))));
    let request = json!({ "id": "queue-read", "method": "item/tool/call", "params": { "threadId": h.conversation(), "tool": INBOX_TOOL, "arguments": {} } });
    h.line(request.clone());
    h.pump().await;
    h.finish("escribir ", Err("offline pipe failure"));
    h.pump().await;
    assert_eq!((h.queue_calls(), shown(&h, "queued")), (vec!["read".to_string()], 0));
    h.release("escribir ");
    h.line(request);
    h.pump().await;
    assert_eq!((h.queue_calls(), shown(&h, "queued")), (vec!["read".to_string(), "ack".into()], 1));
    assert!(h.replies().last().unwrap().to_string().contains("informe final ñ.csv"));
}

#[tokio::test(start_paused = true)]
async fn a_native_read_is_confirmed_only_if_the_model_saw_the_content() {
    let h = chat().ready().await;
    let receipt = receipt("r-native", "queued");
    h.set_queue(only(Some(receipt.clone())));
    let read = |structured: Option<Value>| {
        let mut result = json!({ "content": inbox_content(Some(&receipt)), "_meta": { "trex/receiptId": "r-native" } });
        if let Some(structured) = structured { result["structuredContent"] = structured; }
        json!({ "method": "item/completed", "params": { "threadId": h.conversation(), "item": { "type": "mcpToolCall", "id": "native-read", "server": "trex_inbox", "tool": INBOX_TOOL, "status": "completed", "result": result } } })
    };
    h.line(read(Some(json!({ "receiptId": "r-native" }))));
    h.pump().await;
    assert_eq!((h.queue_calls().len(), shown(&h, "queued")), (0, 0));
    h.line(read(None));
    h.pump().await;
    assert_eq!((h.queue_calls(), shown(&h, "queued")), (vec!["ack".to_string()], 1));
}

#[tokio::test(start_paused = true)]
async fn waking_the_chat_sends_the_queue_as_the_next_turn() {
    let h = chat().ready().await;
    h.set_queue(only(Some(receipt("r-delivery", "queued"))));
    assert!(h.sends(INBOX_WAKE).await);
    h.pump().await;
    let writes = h.user_writes();
    let input = writes[0].params().list("input");
    let text = input.iter().map(|part| part.text("text")).collect::<Vec<_>>().join("\n");
    assert_eq!(writes.len(), 1);
    assert!(text.contains("Recibo: r-delivery. Procesa este recibo una sola vez.") && text.contains("informe final ñ.csv") && !text.contains("Consulta la herramienta"), "{text}");
    assert_eq!(input.iter().filter(|part| part["type"] == "image").count(), 2);
    assert!(!writes[0].message.to_string().contains("preview-one"));
    assert_eq!((h.queue_calls(), h.user(&full_message().text).previews), (vec!["read".to_string(), "ack".into()], full_message().previews));
}

#[tokio::test(start_paused = true)]
async fn a_queue_that_is_empty_or_not_accepted_is_not_confirmed() {
    let h = chat().ready().await;
    h.set_queue(only(None));
    assert!(h.sends(INBOX_WAKE).await);
    assert_eq!((h.user_writes().len(), h.queue_calls()), (0, vec!["read".to_string()]));

    let mut setup = chat();
    setup.refuse = Some(|line| line["method"] == "turn/start");
    let h = setup.ready().await;
    h.set_queue(only(Some(receipt("r-delivery", "queued"))));
    assert!(!h.sends(INBOX_WAKE).await);
    h.pump().await;
    assert_eq!(h.queue_calls(), ["read"]);
}
