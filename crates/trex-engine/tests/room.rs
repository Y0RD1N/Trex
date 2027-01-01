//! Los casos grabados de las salas, repetidos con la de Rust y sesiones simuladas. Cómo se leen los fallos: `support/group.rs`.
mod support;

use serde_json::json;
use support::group::{case, open, run_all};
use trex_engine::group::GroupSession;
use trex_engine::room::RoomSession;
use trex_engine::{ChatSession, Provider};

#[test]
fn matches_the_reference() { run_all("room", RoomSession::new); }

/// Lo que ven de una sala los demás: el registro del proyecto, el móvil y la lista de chats.
#[tokio::test(start_paused = true)]
async fn a_room_looks_like_a_chat_from_outside() {
    let (room, _events) = open(&case("room", "plan-a-ejecutor"), RoomSession::new);
    let session = room.session.clone();
    let members = session.members();
    let known: Vec<_> = members.iter().map(|member| (member.id.as_str(), member.label.as_str(), member.peer.as_str())).collect();
    assert_eq!(known, [("planner", "Claude 1 · planificación", "t-room-1-planner"), ("executor", "Codex 1 · ejecución", "t-room-1-executor")]);
    assert_eq!((session.agent(), session.provider(), session.locked()), ("Claude 1".into(), Provider::Claude, None));

    room.step(json!({ "show": true })).await;
    room.step(json!({ "backend": { "prepare_handoff": { "delay": 50 } } })).await;
    room.step(json!({ "do": "beforeSend", "text": "Haz que el buscador ignore las tildes" })).await;
    assert_eq!(session.locked().as_deref(), Some("Un flujo de trabajo controla esta sesión ahora mismo."));
    room.step(json!({ "advance": 60 })).await;
    let todos = json!({ "todos": [{ "content": "Normalizar el índice", "status": "pending" }] });
    room.step(json!({ "member": "planner", "items": [{ "kind": "tool", "id": "t1", "name": "TodoWrite", "input": todos, "status": "done", "output": "ok", "patch": null }] })).await;
    let tasks = session.tasks().expect("lleva sus tareas");
    assert_eq!(tasks.iter().map(|task| (task.title.as_str(), task.owner.as_str())).collect::<Vec<_>>(), [("Normalizar el índice", "Claude 1")]);

    let changes = session.changes();
    let before = *changes.borrow();
    session.rename("Tildes");
    session.rename("Tildes");
    assert_eq!(*changes.borrow(), before + 1, "avisa una vez, y solo si cambia");
    assert!(session.clone().group().is_some());
}

/// La sala no necesita una ventana: con las dos sesiones en marcha, el plan pasa solo aunque nadie la mire.
#[tokio::test(start_paused = true)]
async fn nobody_has_to_look_for_the_plan_to_move_on() {
    let (room, _events) = open(&case("room", "plan-a-ejecutor"), RoomSession::new);
    for name in ["planner", "executor"] { room.step(json!({ "member": name, "running": true })).await; }
    room.step(json!({ "do": "beforeSend", "text": "Haz que el buscador ignore las tildes" })).await;
    room.step(json!({ "member": "planner", "items": [{ "kind": "text", "id": "p1", "messageId": "p1", "text": "<trex_plan>Normalizar.</trex_plan>", "final": true }], "end": "completed" })).await;
    let saved = room.session.saved().value;
    assert_eq!((&saved["phase"], &saved["active"], &saved["pending"]), (&json!("executing"), &json!("executor"), &json!(null)));
}

/// Cerrar la sala suelta todo: ni las sesiones ni las tareas la mantienen viva.
#[tokio::test(start_paused = true)]
async fn a_closed_room_goes_away() {
    let (room, _events) = open(&case("room", "plan-a-ejecutor"), RoomSession::new);
    room.step(json!({ "show": true })).await;
    let session = std::sync::Arc::downgrade(&room.session);
    room.step(json!({ "do": "close" })).await;
    room.step(json!({ "member": "planner", "state": { "pendingTurns": 1 } })).await;
    drop(room);
    support::assistant::settle(50).await;
    assert!(session.upgrade().is_none());
}
