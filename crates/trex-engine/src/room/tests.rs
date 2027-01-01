//! Compara las reglas de una sala con las de `src/agentRoom.ts` y `src/agentWorkflow.ts` (`scripts/motor/salas.mjs` las
//! graba) y repasa lo que solo pasa aquí. La sala en marcha se compara en `tests/room.rs`.
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::model::{room_delivery, room_request_text, route_room_message, RoomDelivery};
use super::thread::Thread;
use super::workflow::{completed_workflow_plan, extract_workflow_plan, workflow_clarifications, workflow_plan_context};
use super::*;
use crate::backend::{Backend, BoxFuture, Failure};
use crate::chat::{ChatItem, ChatState};
use crate::queue::{ChatQueue, QueueAnswer, QueueParts, QueueSnapshot, QueuedMessage};
use crate::AgentEvent;

fn reference() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference/room.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("node scripts/motor/salas.mjs")).expect("JSON")
}
fn cases(name: &str) -> Vec<Value> { reference()[name].as_array().cloned().expect("casos") }
fn read<T: DeserializeOwned>(value: &Value) -> T { serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{error}: {value}")) }

/// Sin los `null` ni un `delivered` vacío: es lo mismo que no estar.
fn tidy(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields.iter().filter(|(key, value)| !value.is_null() && !(*key == "delivered" && **value == json!({}))).map(|(key, value)| (key.clone(), tidy(value))).collect(),
        Value::Array(items) => items.iter().map(tidy).collect(),
        other => other.clone(),
    }
}

fn saved_room() -> Value { cases("rooms").into_iter().map(|case| case["raw"].clone()).find(|raw| raw["order"] == json!([]) && raw["phase"] == "idle").expect("la sala de siempre") }
fn room(changes: Value) -> AgentRoom {
    let mut raw = saved_room();
    for (key, value) in changes.as_object().expect("cambios") { raw[key] = value.clone(); }
    normalize_agent_room(&raw).unwrap_or_else(|| panic!("sala: {raw}"))
}

// --- Lo guardado --------------------------------------------------------------------------------------

#[test]
fn reads_and_restores_the_same_rooms() {
    for case in cases("rooms") {
        let (raw, or) = (&case["raw"], |value: &Value, same: &Value| if value == "igual" { same.clone() } else { value.clone() });
        let expected = or(&case["room"], raw);
        assert_eq!(tidy(&json!(normalize_agent_room(raw))), tidy(&expected), "{raw}");
        assert_eq!(tidy(&json!(restore_agent_room(raw))), tidy(&or(&case["restored"], &expected)), "al recuperar {raw}");
    }
}

#[test]
fn keeps_what_another_version_saved() {
    let mut raw = saved_room();
    (raw["novedad"], raw["planner"]["color"], raw["executor"]["agent"]["extra"]) = (json!({ "a": 1 }), json!("azul"), json!([true]));
    let saved = json!(normalize_agent_room(&raw).expect("sala"));
    assert_eq!((&saved["novedad"], &saved["planner"]["color"], &saved["executor"]["agent"]["extra"]), (&json!({ "a": 1 }), &json!("azul"), &json!([true])));
    assert_eq!(json!(normalize_agent_room(&saved)), saved, "volver a leerla no cambia nada");
}

// --- El hilo --------------------------------------------------------------------------------------------

/// `[elementos, cuántos son del historial]`.
fn state(own: &Value) -> Option<ChatState> {
    let items = own.as_array()?;
    let mut state = ChatState::new(None, None, None, None);
    (state.items, state.history_count) = (read(&items[0]), items.get(1).and_then(Value::as_u64).unwrap_or_default() as usize);
    Some(state)
}

#[test]
fn merges_the_same_thread_from_scratch_and_as_it_changes() {
    for case in cases("threads") {
        let name = &case["name"];
        let (mut thread, mut order, mut items): (Thread, Vec<String>, Vec<ChatItem>) = (Thread::default(), read(&case["order"]), Vec::new());
        for (index, step) in case["steps"].as_array().expect("pasos").iter().enumerate() {
            let own = [state(&step["planner"]), state(&step["executor"])];
            let states = [own[0].as_ref(), own[1].as_ref()];
            let (mut fresh, mut fresh_order, mut fresh_items) = (Thread::default(), order.clone(), Vec::new());
            fresh.update(&states, [true; 2], &mut fresh_order, &mut fresh_items);
            thread.update(&states, [true; 2], &mut order, &mut items);
            assert_eq!(json!(order), step["order"], "{name}, paso {index}: orden");
            let owners: Vec<Value> = items.iter().map(|item| {
                let (role, at) = thread.owner(&items, item.id()).expect("tiene dueño");
                json!([item.id(), own[role as usize].as_ref().expect("tiene sesión").items[at].id()])
            }).collect();
            assert_eq!(json!(owners), step["owners"], "{name}, paso {index}: de quién es cada uno");
            assert_eq!((&fresh_order, json!(fresh_items)), (&order, json!(items)), "{name}, paso {index}: desde el principio sale otra cosa");
            if let Some(expected) = step.get("items") { assert_eq!(tidy(&json!(items)), tidy(expected), "{name}, paso {index}: elementos"); }
        }
    }
}

#[test]
fn a_growing_text_only_touches_its_own_item() {
    let text = |id: &str, text: &str, done: bool| json!({ "kind": "text", "id": id, "messageId": id, "text": text, "final": done });
    let long = "x".repeat(100_000);
    let before = [state(&json!([[text("a", &long, true), text("b", "Ho", false)]])), state(&json!([[text("c", &long, true)]]))];
    let after = state(&json!([[text("a", &long, true), text("b", "Hola", true)]]));
    let (mut thread, mut order, mut items) = (Thread::default(), Vec::new(), Vec::new());
    thread.update(&[before[0].as_ref(), before[1].as_ref()], [true; 2], &mut order, &mut items);
    let where_is = |items: &[ChatItem]| items.iter().map(|item| match item { ChatItem::Text(text) => text.text.as_ptr(), _ => unreachable!() }).collect::<Vec<_>>();
    let places = where_is(&items);
    thread.update(&[after.as_ref(), before[1].as_ref()], [true, false], &mut order, &mut items);
    assert_eq!((where_is(&items)[0], where_is(&items)[2]), (places[0], places[2]), "los largos ni se copian ni se mueven");
    assert_eq!(json!(items[1]), text("planner::b", "Hola", true).as_object().map(|item| { let mut item = item.clone(); item["messageId"] = json!("planner::b"); json!(item) }).unwrap());
}

// --- Entregas, destinos y planes --------------------------------------------------------------------------

#[test]
fn delivers_only_what_each_agent_lacks() {
    let reference = reference();
    let (order, items): (Vec<String>, Vec<ChatItem>) = (read(&reference["deliveries"]["order"]), read(&reference["deliveries"]["items"]));
    for case in reference["deliveries"]["cases"].as_array().expect("casos") {
        let mut room = room(json!({ "delivered": case["delivered"] }));
        room.order.clone_from(&order);
        let RoomDelivery { full, items, cursor, peer_work } = room_delivery(&room, &items, read(&case["role"]), case["own"] == true);
        let items: Vec<&str> = items.iter().map(ChatItem::id).collect();
        assert_eq!(json!({ "full": full, "items": items, "cursor": cursor, "peerWork": peer_work }), json!({ "full": case["full"], "items": case["items"], "cursor": case["cursor"], "peerWork": case["peerWork"] }), "{case}");
    }
    for case in cases("requests") { assert_eq!(json!(room_request_text(case["content"].as_str().unwrap())), case["request"], "{}", case["content"]); }
}

#[test]
fn sends_each_message_to_the_same_agent() {
    for case in cases("routes") {
        let mut room = room(json!({ "active": case["active"], "phase": case["phase"] }));
        for (at, role) in RoomRole::BOTH.into_iter().enumerate() { room.participant_mut(role).agent.provider = read(&case["providers"][at]); }
        let route = route_room_message(case["text"].as_str().unwrap(), &room);
        assert_eq!(json!({ "kind": if route.plan { "plan" } else { "message" }, "role": route.role, "text": route.text }), case["route"], "{case}");
    }
}

#[test]
fn finds_the_same_plans_and_clarifications() {
    for case in cases("plans") {
        // Lo que no es un texto tampoco llega así de un asistente: aquí basta con que no sea un plan.
        let items: Vec<ChatItem> = read(&case["items"]);
        assert_eq!(json!(extract_workflow_plan(items.iter())), case["plan"], "{}", case["items"]);
        assert_eq!(json!(workflow_clarifications(&items)), case["clarifications"], "{}", case["items"]);
        for ended in case["completed"].as_array().expect("finales") {
            assert_eq!(json!(completed_workflow_plan(&items, &read(&ended["completion"]))), ended["plan"], "{} con {}", case["items"], ended["completion"]);
        }
    }
}

#[test]
fn hands_over_the_whole_plan_or_none_of_it() {
    let source = read(&reference()["source"]);
    for case in cases("contexts") {
        let plan = case["plan"].as_str().map_or_else(|| {
            let part = |at: usize| case["plan"][at].as_str().expect("trozo");
            part(0).repeat(case["plan"][1].as_u64().expect("veces") as usize) + part(2)
        }, str::to_string);
        match workflow_plan_context(&plan, case["original"].as_str().unwrap(), &source, &read::<Vec<_>>(&case["tasks"]), 5) {
            Err(error) => assert_eq!(json!(error), case["error"]),
            Ok(context) if case["bytes"].is_u64() => assert_eq!((json!(context.content.len()), context.truncated), (case["bytes"].clone(), false)),
            Ok(context) => assert_eq!((json!(context.content), context.message_count, context.created_at), (case["content"].clone(), 2, 5)),
        }
    }
}

// --- La cola conjunta ------------------------------------------------------------------------------------

struct Nobody;
impl Backend for Nobody {
    fn call(&self, command: &str, _args: Value) -> BoxFuture<Result<Value, Failure>> { panic!("una cola conjunta no pide nada a Trex: {command}") }
    fn spawn_agent(&self, _request: Value, _events: tokio::sync::mpsc::UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> { unreachable!() }
    fn now(&self) -> u64 { 7 }
    fn uuid(&self) -> String { "id-1".into() }
}

#[derive(Default)]
struct Parts(Mutex<Vec<(&'static str, Value)>>);
impl QueueParts for Parts {
    fn run(&self, command: &'static str, args: Value) -> QueueAnswer {
        self.0.lock().unwrap().push((command, args));
        Box::pin(async { Err("No se puede.".into()) })
    }
}

#[tokio::test]
async fn a_joined_queue_passes_its_operations_on_and_shows_what_it_is_told() {
    let parts = Arc::new(Parts::default());
    let queue = ChatQueue::joined(Arc::new(Nobody), "t-room", parts.clone());
    let message = queue.message("Hola", Vec::new(), Vec::new(), None);
    drop(queue.enqueue(message.clone()));
    assert_eq!(queue.remove("planner::q1").await.unwrap_err().to_string(), "No se puede.");
    let asked = std::mem::take(&mut *parts.0.lock().unwrap());
    assert_eq!(asked, [("enqueue", json!({ "message": message })), ("remove", json!({ "messageId": "planner::q1" }))], "empiezan al pedirlas, aunque nadie espere");
    assert_eq!((queue.ready(), queue.error()), (false, None), "un fallo lo cuenta quien la junta");

    let changes = queue.changes();
    let waiting = || QueueSnapshot { messages: vec![QueuedMessage { id: "planner::q1".into(), ..QueuedMessage::default() }], ..QueueSnapshot::default() };
    queue.show(waiting(), true, None);
    assert_eq!((*changes.borrow(), queue.ready(), queue.snapshot()), (1, true, waiting()));
    queue.show(waiting(), true, None);
    assert_eq!(*changes.borrow(), 1, "lo mismo no avisa");
}
