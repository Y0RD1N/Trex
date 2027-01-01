//! El chat entero contra un servidor simulado. De `scripts/antigravity-session.test.mjs`.
use serde_json::{json, Value};

use super::harness::*;
use super::usage::REPORT;
use crate::chat::references::PLAN_DIAGRAM_INSTRUCTIONS;
use crate::chat::{ChatItem, CompletionStatus, Decision, ProcessState};
use crate::json::Fields;
use crate::launch::fake::settle;
use crate::launch::lock;
use crate::queue::QueueReceipt;
use crate::session::{ApplicationIntegrations, ChatSession, Delivery, Outgoing, SessionOptions};

const LOGIN: &str = "Iniciar sesión con Google";

fn receipt(id: &str, messages: Vec<crate::queue::QueuedMessage>) -> Option<QueueReceipt> { Some(QueueReceipt { id: id.into(), messages }) }

/// Un chat conectado con esos mensajes en la cola.
async fn waiting(server: Server, receipt: Option<QueueReceipt>) -> Harness {
    let h = open_with(options(), server, receipt, false);
    h.start().await;
    h
}

fn acks(h: &Harness) -> Vec<String> { h.backend.args("message_queue_ack").iter().map(|args| args.text("receiptId").to_string()).collect() }
fn names(servers: &[Value]) -> Vec<&str> { servers.iter().map(|server| server.text("name")).collect() }
fn blocks(prompt: &Value) -> Vec<Value> { prompt["params"].list("prompt").to_vec() }
/// Lo que lee el modelo en el último bloque de cada mensaje.
fn last_texts(h: &Harness) -> Vec<String> { h.prompts().iter().map(|prompt| blocks(prompt).last().unwrap().text("text").to_string()).collect() }
/// Si cada mensaje llevaba el contexto de Trex.
fn contexts(h: &Harness) -> Vec<bool> {
    h.prompts().iter().map(|prompt| blocks(prompt).iter().any(|block| block.text("text").starts_with("<trex_context>"))).collect()
}
fn context(h: &Harness) -> String { blocks(&h.prompts()[0])[0].text("text").to_string() }
fn choice(id: &str, name: &str, kind: &str) -> Value { json!({ "optionId": id, "name": name, "kind": kind }) }

/// Algo que se pide y tarda: sigue solo mientras la prueba hace de servidor.
fn later<T: Send + 'static>(asked: impl std::future::Future<Output = T> + Send + 'static) -> tokio::task::JoinHandle<T> { tokio::spawn(asked) }

#[tokio::test]
async fn the_image_bridge_of_this_chat_is_included_when_the_conversation_is_created() {
    let h = started(SessionOptions { images: true, ..options() }, Server::default()).await;
    let images: Vec<Value> = h.servers().into_iter().filter(|server| server.text("name") == "trex_images").collect();
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].text("command"), &images[0]["args"]), ("C:/Trex/trex.exe", &json!(["--trex-images-mcp", "15555"])));
    assert_eq!(images[0]["env"], json!([{ "name": "TREX_IMAGES_TOKEN", "value": "test-only" }]));
}

#[tokio::test]
async fn starting_sends_nothing_to_the_model_and_connects_only_the_tools_of_this_chat() {
    let h = started(SessionOptions { desktop_enabled: true, ..options() }, Server::default()).await;
    assert!(h.prompts().is_empty());
    let servers = h.servers();
    assert_eq!(names(&servers), ["trex_inbox", "trex_desktop"]);
    assert_eq!(servers[1]["args"], json!(["mcp"]));
    let queue = h.backend.args("message_queue_mcp_config");
    assert_eq!(queue.iter().map(|args| (args.text("queueId"), args.flag("tasksOnly"))).collect::<Vec<_>>(), [("t-tab-one", true)]);
    assert_eq!(h.backend.count("browser_bridge_mcp_stdio"), 0, "sin «Tu navegador» no se pide nada");
    let modes: Vec<String> = h.session.extras().modes.unwrap().into_iter().map(|mode| mode.value).collect();
    assert_eq!(modes, ["ask"]);
}

#[tokio::test]
async fn connected_applications_get_full_access_and_the_context_says_how_to_use_them() {
    for (more, apps) in [(false, "blender"), (true, "blender,hyperframes,github")] {
        let integrations = Some(ApplicationIntegrations { blender: true, hyperframes: more, github: more });
        let h = started(SessionOptions { integrations, ..options() }, Server::default()).await;
        let servers = h.servers();
        assert_eq!(names(&servers), ["trex_inbox", "trex_apps"]);
        assert_eq!(servers[1]["args"], json!(["apps-mcp", "--mode", "full", "--cwd", CWD, "--apps", apps]));
        assert!(h.send("Make a video").await);
        let context = context(&h);
        for (app, on) in [("blender", true), ("hyperframes", more), ("github", more)] {
            assert_eq!(context.contains(&format!("connected trex_apps MCP tools ({app}_*)")), on, "{app}");
        }
        assert!(!context.contains("not an open window"));
    }
}

#[tokio::test]
async fn usage_known_while_starting_is_kept_and_reading_the_quota_never_enters_the_chat() {
    for late_commands in [false, true] {
        let h = started(options(), Server { usage: Some(REPORT), late_commands, ..Server::default() }).await;
        let state = h.state();
        let usage = state.usage.unwrap();
        assert_eq!((usage.window, usage.used), (Some(1_048_576), 0));
        assert_eq!(state.plan.unwrap().windows[0].percent, 5.0);
        assert!(state.items.is_empty() && state.last_completion.is_none());
        assert_eq!(h.prompts().iter().map(blocks).collect::<Vec<_>>(), [[json!({ "type": "text", "text": "/usage" })]]);
    }
}

#[tokio::test]
async fn a_message_waits_for_the_usage_command_and_never_overlaps_it() {
    let h = started(options(), Server { usage: Some(REPORT), hold: vec!["session/prompt"], ..Server::default() }).await;
    let sent = later(h.session.clone().send(message("Real message")));
    h.pump().await;
    assert_eq!(h.prompts().len(), 1);
    h.says(REPORT);
    h.end().await;
    assert!(sent.await.unwrap());
    assert_eq!(h.prompts().len(), 2);
    assert_eq!(h.users().iter().map(|user| user.text.as_str()).collect::<Vec<_>>(), ["Real message"]);
}

#[tokio::test]
async fn a_message_carries_its_files_and_images_and_ends_only_with_the_final_answer() {
    let h = started(options(), Server::default()).await;
    let text = "Mira [Imagen 1]\nArchivos adjuntos:\n[Archivo 1]: C:/test.txt";
    assert!(h.send_all(Outgoing { images: vec![image("aGVsbG8=")], previews: vec!["data:image/png;base64,aGVsbG8=".into()], ..message(text) }).await);
    let sent = blocks(&h.prompts()[0]);
    assert!(sent.iter().any(|block| block.text("type") == "image" && block.text("data") == "aGVsbG8="));
    assert!(sent.iter().any(|block| block.text("text").contains("C:/test.txt")));
    h.says("Revisado");
    settle().await;
    assert_eq!((h.state().pending_turns, h.outcome()), (1, None));
    h.end().await;
    assert_eq!(h.outcome(), Some(CompletionStatus::Completed));
}

#[tokio::test]
async fn queued_messages_keep_their_images_files_order_and_receipt_until_the_turn_ends() {
    let messages = vec![queued("q1", "Primera [Imagen 1]", &["b25l"]), queued("q2", "Segunda [Imagen 1]\n[Archivo 1]: C:/second.txt", &["dHdv"])];
    let h = waiting(Server::default(), receipt("receipt-a", messages)).await;
    assert!(h.deliver().await);
    let sent = blocks(&h.prompts()[0]);
    let at = |text: &str| sent.iter().position(|block| block.text("text").contains(text)).unwrap();
    let (first, second) = (at("Mensaje 1"), at("Mensaje 2"));
    assert_eq!((sent[first + 1].text("data"), sent[second + 1].text("data")), ("b25l", "dHdv"));
    assert!(sent[second].text("text").contains("C:/second.txt"));
    assert_eq!(acks(&h), [""; 0]);
    h.end().await;
    assert_eq!(acks(&h), ["receipt-a"]);
    assert_eq!(h.users().iter().map(|user| (user.id.as_str(), user.from_queue)).collect::<Vec<_>>(), [("q1", Some(true)), ("q2", Some(true))]);
}

#[tokio::test]
async fn stopping_cancels_the_turn_keeps_the_receipt_and_never_answers_a_question_for_the_person() {
    let h = waiting(Server::default(), receipt("retained", vec![queued("q", "Keep", &[])])).await;
    h.deliver().await;
    h.asks(json!(80), SESSION, json!({ "toolCallId": "interaction_1", "title": "Elige un color" }), json!([choice("blue", "Azul", "allow_once"), choice("red", "Rojo", "allow_once")]));
    h.pump().await;
    assert_eq!(h.card().tool_name, "AskUserQuestion");
    h.session.clone().interrupt();
    h.pump().await;
    assert_eq!(h.asked("session/cancel").len(), 1);
    assert_eq!(h.answer_to(json!(80)), Some(json!({ "outcome": "cancelled" })));
    h.complete(json!({ "stopReason": "cancelled" })).await;
    assert_eq!((h.outcome(), acks(&h)), (Some(CompletionStatus::Interrupted), Vec::new()));
}

#[tokio::test]
async fn a_permission_is_answered_with_the_option_id_of_the_server() {
    let h = started(options(), Server::default()).await;
    h.send("Run tests").await;
    let call = json!({ "toolCallId": "run", "title": "npm test", "rawInput": { "command": "npm test" } });
    h.asks(json!("p"), SESSION, call, json!([choice("server-allow", "Allow", "allow_once"), choice("server-deny", "Deny", "reject_once")]));
    h.pump().await;
    h.session.clone().answer(&h.card().id, true, false, None);
    assert_eq!(h.answer_to(json!("p")), Some(json!({ "outcome": "selected", "optionId": "server-allow" })));
}

#[tokio::test]
async fn signing_in_opens_the_conversation_without_sending_any_message() {
    let h = started(options(), Server { login_for: Some("session/new"), ..Server::default() }).await;
    assert_eq!(h.notices(), ["Authentication required"]);
    assert_eq!(h.session.extras().setup.unwrap().actions, [LOGIN]);
    let signed = later(h.session.clone().run_setup(LOGIN));
    h.pump().await;
    signed.await.unwrap();
    assert_eq!((h.state().process, h.asked("authenticate").len(), h.prompts().len()), (ProcessState::Ready, 1, 0));
    assert_eq!(h.session.extras().setup, None);
}

#[tokio::test]
async fn an_account_asked_for_with_the_first_message_also_offers_to_sign_in() {
    let h = started(options(), Server { login_for: Some("session/prompt"), ..Server::default() }).await;
    h.send("Preserve this request").await;
    assert_eq!(h.outcome(), Some(CompletionStatus::Failed));
    assert_eq!(h.session.extras().setup.unwrap().actions, [LOGIN]);
    let signed = later(h.session.clone().run_setup(LOGIN));
    h.pump().await;
    signed.await.unwrap();
    assert_eq!(h.state().process, ProcessState::Ready);
}

#[tokio::test]
async fn a_planning_role_is_refused_before_starting_any_process() {
    let h = started(SessionOptions { planning_only: true, ..options() }, Server::default()).await;
    assert!(h.notices()[0].contains("solo lectura"));
    assert_eq!((h.state().process, h.backend.count("agent_spawn")), (ProcessState::Failed, 0));
}

#[tokio::test]
async fn a_message_that_cannot_be_written_is_not_sent_and_confirms_nothing() {
    let h = waiting(Server { broken: true, ..Server::default() }, receipt("r", vec![queued("q", "Keep", &[])])).await;
    assert!(!h.deliver().await);
    assert_eq!((h.outcome(), acks(&h)), (Some(CompletionStatus::Failed), Vec::new()));
}

#[tokio::test]
async fn a_closed_chat_never_confirms_a_receipt() {
    let h = waiting(Server::default(), receipt("r", vec![queued("q", "Keep", &[])])).await;
    h.deliver().await;
    let turn = h.prompts()[0].clone();
    h.session.clone().close();
    h.reply(&turn, json!({ "stopReason": "end_turn" }));
    h.pump().await;
    assert_eq!((acks(&h), h.backend.count("agent_kill")), (Vec::new(), 1));
}

#[tokio::test]
async fn an_extra_message_joins_the_running_turn_and_never_cancels_it() {
    let h = started(options(), Server::default()).await;
    let extra = || Outgoing { images: vec![image("aGVsbG8=")], previews: vec!["preview".into()], ..message("Extra") };
    assert_eq!(h.session.clone().steer(extra()).await, Delivery::Defer);
    h.send("A").await;
    let joined = later(h.session.clone().steer(extra()));
    h.pump().await;
    let (original, follow) = (h.prompts()[0].clone(), h.prompts()[1].clone());
    assert_ne!(original["id"], follow["id"]);
    assert_eq!(original["params"]["sessionId"], follow["params"]["sessionId"]);
    assert_eq!(blocks(&follow).iter().find(|block| block.text("type") == "image").unwrap().text("data"), "aGVsbG8=");
    h.end().await;
    assert_eq!(joined.await.unwrap(), Delivery::Accepted);
    assert_eq!(h.state().pending_turns, 1);
    assert_eq!(h.users().iter().filter(|user| user.text == "Extra").count(), 1);
    h.reply(&original, json!({ "stopReason": "end_turn" }));
    h.pump().await;
    assert_eq!((h.state().pending_turns, h.asked("session/cancel").len()), (0, 0));
}

#[tokio::test]
async fn a_busy_server_leaves_the_message_for_the_next_turn() {
    let h = started(options(), Server::default()).await;
    h.send("A").await;
    let joined = later(h.session.clone().steer(message("B")));
    h.pump().await;
    h.refuse(&h.prompts()[1], -32600, "Agent busy");
    assert_eq!(joined.await.unwrap(), Delivery::Defer);
    assert_eq!((h.state().pending_turns, h.asked("session/cancel").len()), (1, 0));
}

#[tokio::test]
async fn sending_now_waits_for_the_cancelled_turn_before_its_replacement() {
    let h = started(options(), Server::default()).await;
    h.send("Old").await;
    let replaced = later(h.session.clone().send_now(message("Replacement")));
    h.pump().await;
    assert_eq!((last_texts(&h), h.asked("session/cancel").len()), (vec!["Old".to_string()], 1));
    h.complete(json!({ "stopReason": "cancelled" })).await;
    assert!(replaced.await.unwrap());
    assert_eq!(last_texts(&h), ["Old", "Replacement"]);
    h.end().await;
    assert_eq!(h.outcome(), Some(CompletionStatus::Completed));
}

#[tokio::test]
async fn two_chats_at_once_keep_their_browser_queue_answers_and_stops_apart() {
    let chat = |id: &str, label: &str| open_with(SessionOptions { session_id: id.into(), chat_label: Some(label.into()), ..options() }, Server::default(), None, true);
    let (one, two) = (chat("one", "Antigravity · Uno"), chat("two", "Antigravity · Dos"));
    tokio::join!(one.start(), two.start());
    tokio::join!(one.send("One"), two.send("Two"));
    for (h, id, label) in [(&one, "one", "Antigravity · Uno"), (&two, "two", "Antigravity · Dos")] {
        // Cada chat pide su propia sesión, con su nombre (su grupo de pestañas) y limitada a su proyecto.
        let asked = h.backend.args("browser_bridge_mcp_stdio");
        assert_eq!(asked.iter().map(|args| (args.text("session"), args.text("label"), args.text("cwd"))).collect::<Vec<_>>(), [(id, label, CWD)]);
        let chrome = h.servers().into_iter().find(|server| server.text("name") == "trex_chrome").unwrap();
        let token = format!("token-{id}");
        assert_eq!(chrome["env"], json!([{ "name": "TREX_CHROME_TOKEN", "value": token }]));
        assert!(!chrome["args"].to_string().contains(&token), "el token no va en la línea de comandos");
        assert_eq!(h.backend.args("message_queue_mcp_config")[0].text("queueId"), format!("t-{id}"));
    }
    one.says("Only one");
    one.session.clone().interrupt();
    tokio::join!(one.pump(), two.pump());
    assert_eq!((one.state().items.len(), two.state().items.len()), (2, 1));
    assert_eq!((one.asked("session/cancel").len(), two.asked("session/cancel").len()), (1, 0));
}

#[tokio::test]
async fn stopping_while_the_conversation_opens_never_sends_that_message_later() {
    let h = open(options(), Server { hold: vec!["session/new"], ..Server::default() });
    let sent = later(h.session.clone().send(message("Do not deliver")));
    h.pump().await;
    h.session.clone().interrupt();
    assert!(!sent.await.unwrap());
    h.reply(&h.asked("session/new")[0], json!({ "sessionId": SESSION }));
    h.pump().await;
    assert!(h.prompts().is_empty());
}

#[tokio::test]
async fn images_the_server_refuses_and_an_unclear_ending_keep_the_receipt() {
    let kept = || receipt("never-drop", vec![queued("q", "Image", &["aW1hZ2U="])]);
    let unsupported = waiting(Server { without_images: true, ..Server::default() }, kept()).await;
    assert!(!unsupported.deliver().await);
    assert_eq!((unsupported.prompts().len(), acks(&unsupported)), (0, Vec::new()));
    let unclear = waiting(Server::default(), kept()).await;
    unclear.deliver().await;
    unclear.complete(json!({})).await;
    assert_eq!((unclear.outcome(), acks(&unclear)), (Some(CompletionStatus::Failed), Vec::new()));
}

#[tokio::test]
async fn what_a_replaced_process_still_had_to_say_does_not_touch_the_recovered_conversation() {
    let h = started(options(), Server::default()).await;
    h.update(json!({ "sessionUpdate": "current_mode_update", "currentModeId": "WRONG" }));
    h.start().await;
    assert_ne!(h.state().permission_mode.as_deref(), Some("WRONG"));
    let killed = h.backend.args("agent_kill");
    assert_eq!(killed, [json!({ "id": h.backend.args("agent_spawn")[0]["id"] })]);
    assert_eq!(h.asked("session/load")[0]["params"].text("sessionId"), SESSION);
}

#[tokio::test]
async fn a_finished_turn_is_already_free_for_whoever_was_waiting_for_it() {
    let h = started(options(), Server::default()).await;
    h.send("First").await;
    let (session, mut changes) = (h.session.clone(), h.session.changes());
    let next = later(async move {
        while ChatSession::state(&*session).last_completion.is_none() { changes.changed().await.unwrap(); }
        session.send(message("Next queued message")).await
    });
    h.end().await;
    assert!(next.await.unwrap());
    assert_eq!(h.prompts().len(), 2);
}

#[tokio::test]
async fn the_context_goes_once_per_conversation_and_again_after_reconnecting() {
    let h = started(options(), Server::default()).await;
    for text in ["Primero", "Segundo"] { h.send(text).await; h.end().await; }
    assert_eq!(contexts(&h), [true, false]);
    let context = context(&h);
    assert!(context.contains(PLAN_DIAGRAM_INSTRUCTIONS));
    assert_eq!((context.matches("trex-map").count(), context.matches("offline without JS").count()), (1, 1));
    h.start().await;
    h.send("Tras reconectar").await;
    assert_eq!(contexts(&h), [true, false, true]);
}

#[tokio::test]
async fn a_history_that_already_has_the_same_context_does_not_get_it_again() {
    let h = started(options(), Server::default()).await;
    h.send("Primero").await;
    h.end().await;
    lock(&h.server).replay = Some(format!("{}Primero", context(&h)));
    h.start().await;
    h.send("Tras reconectar").await;
    h.end().await;
    assert_eq!(contexts(&h), [true, false]);
    // Si el contexto cambió (otras integraciones), se manda el nuevo.
    lock(&h.server).replay = Some("<trex_context>\nanterior\n</trex_context>Hola".into());
    h.start().await;
    h.send("Con otro contexto").await;
    assert_eq!(contexts(&h), [true, false, true]);
}

#[tokio::test]
async fn a_first_message_that_fails_leaves_the_context_for_the_next_one() {
    let h = started(options(), Server::default()).await;
    h.send("Falla").await;
    h.complete(json!({})).await;
    assert_eq!(h.outcome(), Some(CompletionStatus::Failed));
    h.send("Reintento").await;
    assert_eq!(contexts(&h), [true, true]);
}

#[tokio::test]
async fn the_context_is_short_and_never_mentions_the_removed_browser() {
    let h = started(options(), Server::default()).await;
    h.send("Hola").await;
    let context = context(&h);
    assert!(!context.contains("Trex Browser") && !context.contains("browser_navigate"));
    assert!(context.len() < 2_000, "{} bytes", context.len());
}

#[tokio::test]
async fn a_live_subagent_owns_its_messages_and_keeps_its_permission_after_the_main_turn() {
    let h = started(options(), Server::default()).await;
    h.send("Delegate").await;
    let child = "acp-worker";
    h.update(json!({ "sessionUpdate": "subagent_update", "sessionId": child, "title": "Worker", "state": { "state": "running" } }));
    h.update_of(child, json!({ "sessionUpdate": "agent_message_chunk", "messageId": "child-message", "content": { "type": "text", "text": "Child only" } }));
    h.asks(json!("child-approval"), child, json!({ "title": "Read project", "toolCallId": "child-tool" }), json!([choice("accept", "Allow", "allow_once")]));
    h.end().await;
    assert!(h.asked("initialize")[0]["params"]["clientCapabilities"].get("subagents").is_some());
    let said = |entry: &crate::chat::subagents::NativeEntry| entry.text == "Child only";
    assert!(h.session.subagents().unwrap().inspect(|children| children[0].entries.iter().any(said)));
    assert!(!h.state().items.iter().any(|item| matches!(item, ChatItem::Text(text) if text.text == "Child only")));
    let card = h.card();
    assert_eq!(card.state, Decision::Pending);
    h.session.clone().answer(&card.id, true, false, None);
    assert_eq!(h.answer_to(json!("child-approval")), Some(json!({ "outcome": "selected", "optionId": "accept" })));
}
