//! Abrir, reanudar y cambiar de hilo, y las herramientas que se conectan con los permisos del chat. De
//! `scripts/codex-effective-mode.test.mjs` y la parte de Codex de `queue-send-now`, `tool-binding-session` y
//! `chat-tasks-session`.
//!
//! Los permisos con los que se conecta una herramienta no cambian: si cambian los del chat, hace falta otro
//! proceso antes de mandar nada, y Codex tiene que confirmar que los suyos son esos.
use serde_json::{json, Value};

use super::harness::*;
use crate::chat::references::PLAN_DIAGRAM_INSTRUCTIONS;
use crate::chat::tasks::task_instructions;
use crate::chat::{ChatItem, CompletionStatus, ProcessState};
use crate::json::Fields;
use crate::launch::accessibility::{A11Y_ACTION_TOOLS, A11Y_KEYBOARD_TOOLS, A11Y_READ_TOOLS};
use crate::queue::INBOX_INSTRUCTIONS;
use crate::session::{ChatSession, Provider, SessionOptions};

const READ_ONLY: &str = "--sandbox read-only";

fn methods(h: &Harness) -> Vec<String> { h.threads().iter().map(|write| write.method().to_string()).collect() }
/// Lo que pide el turno: permisos y si pregunta.
fn turn_permissions(write: &Write) -> (&str, &str) { (write.params().field("sandboxPolicy").text("type"), write.params().text("approvalPolicy")) }
fn planner(options: &mut SessionOptions) { options.planning_only = true; }
fn shows(h: &Harness, id: &str) -> bool { h.state().items.iter().any(|item| item.id() == id) }

// --- El modo de las herramientas ------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn changing_the_permissions_reconnects_the_tools_before_the_next_message() {
    for (args, initial) in [("--yolo", "full"), (READ_ONLY, "observe")] {
        let h = desktop(None).args(args).ready().await;
        let thread = h.thread_id().unwrap();
        assert_eq!(h.bound().as_deref(), Some(initial));
        h.mode("auto");
        assert!(h.sends("Explicit user request").await);
        assert_eq!((h.spawns().len(), h.bound().as_deref()), (2, Some("qa")), "{args}");
        let resumed = h.threads().pop().unwrap();
        assert_eq!((resumed.method(), resumed.params().text("threadId")), ("thread/resume", thread.as_str()));
        assert_eq!([&resumed.params()["sandbox"], resumed.config("sandbox_mode"), &resumed.params()["approvalPolicy"]], ["workspace-write", "workspace-write", "on-request"]);
        let writes = h.user_writes();
        assert_eq!((writes.len(), &writes[0].process, turn_permissions(&writes[0]).0), (1, &h.spawns()[1].text("id").to_string(), "workspaceWrite"));
    }
}

#[tokio::test(start_paused = true)]
async fn the_permissions_of_the_tools_do_not_change_during_a_turn() {
    for (args, initial) in [("--yolo", "full"), (READ_ONLY, "observe")] {
        let h = desktop(None).args(args).ready().await;
        assert!(h.sends("Explicit user request").await);
        h.mode("auto");
        assert_eq!((h.state().mode_choice, h.spawns().len(), h.bound().as_deref()), (None, 1, Some(initial)));
        assert!(h.told("herramientas conectadas"));
    }
    let h = desktop(Some("ask")).ready().await;
    let mut sent = h.say("still on its way");
    h.mode("plan");
    assert_eq!((sent.outcome().await, h.state().mode_choice.as_deref(), h.prepared().len()), (Some(true), Some("ask"), 1));
}

#[tokio::test(start_paused = true)]
async fn permissions_of_the_profile_or_of_codex_are_kept() {
    let configured = [desktop(None).args("--config 'sandbox_mode=\"read-only\"'"), desktop(None).args("-c 'sandbox_mode=\"read-only\"'"), Setup { native: ("read-only", "on-request"), ..desktop(None) }];
    for setup in configured {
        let h = setup.ready().await;
        assert_eq!((h.bound().as_deref(), h.spawns().len(), h.threads()[0].params().get("sandbox")), (Some("observe"), 1, None));
        assert_eq!(h.state().permission_mode.as_deref(), Some("read-only"));
        assert!(h.sends("Explicit user request").await);
        assert_eq!(h.user_writes()[0].params().get("sandboxPolicy"), None, "sin elegir nada, manda Codex");
    }
    let quoted = desktop(None).args("--config 'note=\"--sandbox read-only\"'").ready().await;
    assert_eq!((quoted.bound().as_deref(), quoted.threads()[0].params().get("sandbox")), (Some("qa"), None), "un texto entre comillas no es una opción");
    assert_eq!(quoted.spawns()[0].list("flags")[2], "note=\"--sandbox read-only\"");
}

#[tokio::test(start_paused = true)]
async fn tools_only_look_until_codex_confirms_what_it_allows() {
    for (sandbox, mode) in [("workspace-write", "qa"), ("danger-full-access", "full")] {
        let h = Setup { native: (sandbox, "on-request"), ..desktop(None) }.open();
        assert!(h.sends("Explicit user request").await);
        assert_eq!((h.prepared(), h.spawns().len(), methods(&h)), (vec!["observe".to_string(), mode.into()], 2, vec!["thread/start".to_string(), "thread/resume".into()]));
        let resumed = h.threads().pop().unwrap();
        assert_eq!((resumed.params().text("threadId"), resumed.params().get("sandbox")), ("thread-1", None));
        let writes = h.user_writes();
        assert_eq!((writes.len(), writes[0].process.as_str()), (1, h.spawns()[1].text("id")));
        assert_eq!(h.queue_calls().len(), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_is_sent_if_codex_does_not_confirm_its_permissions() {
    let answers: [fn(&Value, Value) -> Value; 5] = [|_, _| json!({}), |_, _| json!({ "sandboxPolicy": { "type": "readOnly" } }), |_, _| json!({ "approvalPolicy": "on-request" }),
        |_, _| json!({ "sandboxPolicy": { "type": "externalSandbox" }, "approvalPolicy": "never" }), |_, _| json!({ "sandboxPolicy": { "type": "readOnly" }, "approvalPolicy": "unknown" })];
    for confirm in answers {
        let h = Setup { confirm: Some(confirm), ..desktop(None) }.ready().await;
        assert!(!h.sends("Explicit user request").await);
        assert_eq!((h.user_writes().len(), h.spawns().len()), (0, 1));
        assert!(h.told("no confirmó"), "{:?}", h.notices());
    }
    let saved = Setup { confirm: Some(|_, _| json!({})), ..desktop(Some("ask")) }.options(|options| options.conversation_id = Some("saved-thread".into())).ready().await;
    assert!(!saved.sends("Explicit user request").await);
    assert_eq!((methods(&saved), saved.user_writes().len()), (vec!["thread/resume".to_string()], 0), "no se cambia por una conversación vacía");

    let other = Setup { confirm: Some(|_, _| json!({ "sandboxPolicy": { "type": "readOnly" }, "approvalPolicy": "on-request" })), ..desktop(Some("full")) }.args(READ_ONLY).ready().await;
    assert_eq!(other.threads()[0].params()["sandbox"], "danger-full-access");
    assert!(!other.sends("Explicit user request").await);
    assert_eq!((other.user_writes().len(), other.spawns().len()), (0, 1));
}

#[tokio::test(start_paused = true)]
async fn permissions_that_keep_changing_are_retried_only_once() {
    let changing = |message: &Value, _| json!({ "sandboxPolicy": { "type": if message["method"] == "thread/start" { "workspaceWrite" } else { "readOnly" } }, "approvalPolicy": "on-request" });
    let h = Setup { confirm: Some(changing), ..desktop(None) }.open();
    assert!(!h.sends("Explicit user request").await);
    assert_eq!((h.spawns().len(), h.user_writes().len()), (2, 0));
}

#[tokio::test(start_paused = true)]
async fn without_tools_the_mode_changes_during_the_turn() {
    let h = Setup { confirm: Some(|_, _| json!({})), ..chat() }.ready().await;
    assert!(h.sends("Explicit user request").await);
    h.mode("full");
    assert_eq!((h.state().mode_choice.as_deref(), h.spawns().len(), h.bound()), (Some("full"), 1, None));
    h.complete(&h.turn(), "completed").await;
    assert!(h.sends("Explicit user request").await);
    assert_eq!(turn_permissions(&h.user_writes()[1]), ("dangerFullAccess", "never"));
    assert_eq!((h.prepared().len(), h.requests("mcpServerStatus/list").len()), (0, 0));
}

#[tokio::test(start_paused = true)]
async fn the_chosen_mode_reaches_the_thread_its_branch_and_the_turn() {
    for (mode, sandbox, policy, approval, tools) in [("full", "danger-full-access", "dangerFullAccess", "never", "full"), ("auto", "workspace-write", "workspaceWrite", "on-request", "qa"),
        ("plan", "workspace-write", "workspaceWrite", "on-request", "observe"), ("read-only", "read-only", "readOnly", "on-request", "observe")] {
        let h = desktop(Some(mode)).args(READ_ONLY).saved("saved-thread").ready().await;
        h.edit("old-user", "Edited request").await.unwrap();
        assert_eq!(methods(&h), ["thread/resume", "thread/fork"]);
        for write in h.threads() {
            assert_eq!([&write.params()["sandbox"], write.config("sandbox_mode"), &write.params()["approvalPolicy"], write.config("approval_policy")], [sandbox, sandbox, approval, approval], "{mode}");
        }
        let writes = h.user_writes();
        assert_eq!((h.bound().as_deref(), writes.len(), turn_permissions(&writes[0]), h.spawns().len()), (Some(tools), 1, (policy, approval), 1), "{mode}");
        if mode == "plan" { assert_eq!(writes[0].params()["collaborationMode"]["mode"], "plan"); }
    }
}

#[tokio::test(start_paused = true)]
async fn a_branch_needs_its_own_confirmation() {
    let confirm = |message: &Value, native: Value| if message["method"] == "thread/fork" { json!({}) } else { native };
    let h = Setup { confirm: Some(confirm), ..desktop(Some("ask")) }.saved("saved-thread").ready().await;
    let problem = h.edit("old-user", "Edited request").await.unwrap_err();
    assert!(problem.contains("no confirmó") && h.user_writes().is_empty(), "{problem}");
}

#[tokio::test(start_paused = true)]
async fn editing_after_changing_the_mode_uses_the_new_process() {
    let h = Setup { native: ("read-only", "on-request"), ..desktop(None) }.saved("saved-thread").ready().await;
    h.mode("full");
    h.edit("old-user", "Edited request").await.unwrap();
    assert_eq!((h.spawns().len(), h.prepared()), (2, vec!["observe".to_string(), "full".into()]));
    for write in &h.threads()[1..] { assert_eq!([&write.params()["sandbox"], &write.params()["approvalPolicy"]], ["danger-full-access", "never"]); }
    assert_eq!(turn_permissions(&h.user_writes()[0]).0, "dangerFullAccess");

    for (mode, tools, spawns) in [("plan", "observe", 2), ("auto", "qa", 2), ("bypassPermissions", "full", 1)] {
        let h = desktop(Some("full")).ready().await;
        assert!(h.sends("Offline tool request").await);
        let original = h.user("Offline tool request");
        h.complete(&h.turn(), "completed").await;
        h.mode(mode);
        h.edit(&original.id, "Regenerated").await.unwrap();
        let (fork, turns) = (h.last_request("thread/fork"), h.requests("turn/start"));
        assert_eq!((h.spawns().len(), h.bound().as_deref(), turns.len()), (spawns, Some(tools), 2), "{mode}");
        assert_eq!(Some(fork.params().text("beforeTurnId")), original.provider_turn_id.as_deref());
        assert_eq!((fork.process.as_str(), &turns[1].process), (h.spawns()[spawns - 1].text("id"), &fork.process));
        assert_ne!(turns[1].params()["threadId"], turns[0].params()["threadId"]);
        h.user("Regenerated");
    }
}

#[tokio::test(start_paused = true)]
async fn a_start_with_the_old_permissions_is_abandoned() {
    // Mientras se preparan las herramientas…
    let h = desktop(None).hold(&["trex_desktop_mcp_config"]).open();
    h.restart();
    h.pump().await;
    h.mode("full");
    let mut sent = h.say("Explicit user request");
    h.pump().await;
    h.finish("trex_desktop_mcp_config", Ok(()));
    assert_eq!((sent.outcome().await, h.spawns().len(), h.bound().as_deref()), (Some(true), 1, Some("full")));
    assert_eq!(h.prepared(), ["observe", "full"]);

    // …mientras arranca el proceso…
    let h = desktop(Some("ask")).hold(&["spawn"]).open();
    h.restart();
    h.pump().await;
    h.mode("plan");
    let mut sent = h.say("Explicit user request");
    h.pump().await;
    h.finish("spawn", Ok(()));
    assert_eq!((sent.outcome().await, h.spawns().len(), h.bound().as_deref()), (Some(true), 2, Some("observe")));
    assert_eq!(h.user_writes()[0].process, h.spawns()[1].text("id"));

    // …y mientras Codex dice qué herramientas tiene.
    let h = desktop(Some("ask")).hold(&["mcpServerStatus/list"]).open();
    h.restart();
    h.pump().await;
    let old = h.last_request("mcpServerStatus/list");
    h.mode("plan");
    h.respond(&old, inventory("trex_desktop", &["desktop_screenshot"]));
    h.release("mcpServerStatus/list");
    assert!(h.sends("Explicit user request").await);
    assert_eq!((h.spawns().len(), h.bound().as_deref(), h.user_writes().len()), (2, Some("observe"), 1));
}

#[tokio::test(start_paused = true)]
async fn a_mode_with_the_same_tools_keeps_the_process() {
    let h = desktop(Some("ask")).ready().await;
    h.mode("auto");
    assert!(h.sends("Offline tool request").await);
    assert_eq!((h.spawns().len(), h.prepared()), (1, vec!["qa".to_string()]));

    let h = desktop(Some("full")).args(READ_ONLY).ready().await;
    h.reset();
    h.pump().await;
    assert!(h.sends("after a new conversation").await);
    assert_eq!((h.spawns().len(), h.bound().as_deref(), &h.threads().pop().unwrap().params()["sandbox"]), (1, Some("full"), &json!("danger-full-access")));
}

#[tokio::test(start_paused = true)]
async fn a_planner_keeps_reading_whatever_changes() {
    for saved in [false, true] {
        let setup = Setup { native: ("danger-full-access", "on-request"), ..desktop(Some("full")) }.args("--yolo").options(planner);
        let h = if saved { setup.saved("saved-thread") } else { setup }.ready().await;
        h.session.configure(&mut |options| (options.planning_only, options.mode) = (false, Some("full".into())));
        h.mode("full");
        if saved { h.edit("old-user", "Edited request").await.unwrap(); } else { assert!(h.sends("Explicit user request").await); }
        assert_eq!((h.bound().as_deref(), h.spawns().len(), h.state().mode_choice.as_deref()), (Some("observe"), 1, Some("plan")));
        for write in h.threads() { assert_eq!([&write.params()["sandbox"], &write.params()["approvalPolicy"]], ["read-only", "on-request"]); }
        let write = h.user_writes().pop().unwrap();
        assert_eq!((turn_permissions(&write), &write.params()["collaborationMode"]["mode"]), (("readOnly", "on-request"), &json!("plan")));
    }
}

// --- Las herramientas del hilo ----------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_tools_of_the_thread_are_checked_before_the_first_message() {
    let h = desktop(Some("ask")).hold(&["mcpServerStatus/list"]).open();
    let mut sent = h.say("Offline tool request");
    h.pump().await;
    let probe = h.last_request("mcpServerStatus/list");
    assert_eq!((probe.params().text("threadId"), probe.params().text("serverName"), h.user_writes().len()), (h.conversation().as_str(), "trex_desktop", 0));
    let thread = h.last_request("thread/start");
    let server = |key: &str| thread.config(&format!("mcp_servers.trex_desktop.{key}")).clone();
    assert_eq!([server("required"), server("enabled"), server("tool_timeout_sec"), server("env"), server("command")], [json!(true), json!(true), json!(120), json!({ "TREX_AURA_AGENT": "codex" }), json!("offline-desktop")]);
    assert_eq!((server("default_tools_approval_mode"), thread.config("mcp_servers.trex_inbox.command")), (json!("prompt"), &json!("trex-inbox")));
    let tools = [&crate::launch::integrations::DESKTOP_READ_TOOLS[..], &crate::launch::integrations::DESKTOP_INPUT_TOOLS[..]].concat();
    h.respond(&probe, inventory("trex_desktop", &tools));
    assert_eq!(sent.outcome().await, Some(true));
}

#[tokio::test(start_paused = true)]
async fn nothing_is_sent_without_the_promised_tools() {
    let tools = [&crate::launch::integrations::DESKTOP_READ_TOOLS[..], &crate::launch::integrations::DESKTOP_INPUT_TOOLS[..]].concat();
    let changed = |key: &str, value: Value| { let mut inventory = inventory("trex_desktop", &tools); inventory["data"][0][key] = value; inventory };
    for inventory in [json!({ "data": [] }), changed("runtimeStatus", json!("failed")), changed("runtimeStatus", Value::Null), changed("tools", json!({ "desktop_click": {} })), changed("tools", json!([]))] {
        let h = Setup { inventory: Some(inventory.clone()), ..desktop(Some("ask")) }.open();
        assert!(!h.sends("Offline tool request").await, "{inventory}");
        assert_eq!((h.user_writes().len(), h.state().process), (0, ProcessState::Failed));
        assert!(h.told("el control de computadora"), "{:?}", h.notices());
    }
    // A quien planifica tampoco se le aceptan herramientas de más.
    for extra in ["desktop_click", "desktop_move"] {
        let tools = [&crate::launch::integrations::DESKTOP_READ_TOOLS[..], &[extra]].concat();
        let h = Setup { inventory: Some(inventory("trex_desktop", &tools)), ..desktop(None) }.options(planner).open();
        assert!(!h.sends("Offline tool request").await && h.user_writes().is_empty(), "{extra}");
    }
    let h = desktop(Some("ask")).hold(&["trex_desktop_mcp_config"]).open();
    let mut sent = h.say("Offline tool request");
    h.pump().await;
    h.finish("trex_desktop_mcp_config", Err("Synthetic prepare failure"));
    assert_eq!((sent.outcome().await, h.user_writes().len()), (Some(false), 0));
}

#[tokio::test(start_paused = true)]
async fn accessibility_is_bound_to_the_mode_on_its_own() {
    let accessible = |mode: Option<&str>| { let mode = mode.map(str::to_string); chat().options(|options| (options.a11y_enabled, options.mode) = (true, mode)) };
    let all = [&A11Y_READ_TOOLS[..], &A11Y_ACTION_TOOLS[..], &A11Y_KEYBOARD_TOOLS[..]].concat();
    let h = Setup { inventory: Some(inventory("trex_a11y", &all)), ..accessible(Some("ask")) }.ready().await;
    assert!(h.sends("Offline tool request").await);
    let thread = &h.threads()[0];
    assert_eq!(thread.config("mcp_servers.trex_a11y.args"), &json!(["a11y-mcp", "--mode", "qa"]));
    assert_eq!((thread.config("mcp_servers.trex_a11y.default_tools_approval_mode"), thread.config("mcp_servers.trex_desktop.enabled")), (&json!("prompt"), &Value::Null));
    assert!(thread.params().text("developerInstructions").contains("Accessibility control (experimental)"));
    assert_eq!(h.last_request("mcpServerStatus/list").params()["serverName"], "trex_a11y");
    let planner = Setup { inventory: Some(inventory("trex_a11y", &A11Y_READ_TOOLS)), ..accessible(None) }.options(planner).open();
    assert!(planner.sends("Offline tool request").await);
    assert_eq!(planner.args_of("trex_a11y_mcp_config")[0]["mode"], "observe");
}

#[tokio::test(start_paused = true)]
async fn stopping_an_edit_keeps_the_original_thread() {
    let h = desktop(Some("ask")).saved("original-thread").ready().await;
    h.hold("mcpServerStatus/list");
    let before = h.requests("mcpServerStatus/list").len();
    let edited = tokio::spawn(h.session.clone().edit("old-user".into(), outgoing("Edited")));
    h.pump().await;
    assert_eq!(h.requests("mcpServerStatus/list").len(), before + 1);
    h.stop();
    h.release("mcpServerStatus/list");
    h.respond(&h.last_request("mcpServerStatus/list"), inventory("trex_desktop", &["desktop_screenshot"]));
    let _ = edited.await.unwrap();
    assert!(h.sends("Offline tool request").await);
    let writes = h.user_writes();
    assert_eq!((writes.len(), writes[0].params().text("threadId")), (1, "original-thread"));
}

#[tokio::test(start_paused = true)]
async fn an_automatic_reply_opens_a_new_thread_that_only_reads() {
    let reply = |inventory: Value| Setup { inventory: Some(inventory), ..chat() }.args("--cd D:/wrong-project")
        .options(|options| (options.peer_reply, options.planning_only, options.conversation_id) = (true, true, Some("main-thread".into())));
    let h = reply(json!({ "data": [] })).open();
    assert!(h.sends("Offline tool request").await);
    let threads = h.threads();
    assert_eq!((threads.len(), threads[0].method(), threads[0].params().text("cwd"), threads[0].params().text("sandbox")), (1, "thread/start", CWD, "read-only"));
    assert_eq!((threads[0].config("mcp_servers"), threads[0].config("mcp_servers.trex_inbox.command")), (&json!({}), &Value::Null));
    let h = reply(json!({ "data": [{ "name": "configured-server" }] })).open();
    assert!(!h.sends("Offline tool request").await && h.user_writes().is_empty());
}

#[tokio::test(start_paused = true)]
async fn image_bytes_of_the_tools_of_trex_never_reach_the_chat() {
    let bytes = "SU1BR0VfQllURVM=";
    let content = json!([{ "type": "image", "data": bytes, "mimeType": "image/png" }, { "type": "text", "text": "Human explanation" }]);
    let envelope = json!({ "content": content }).to_string();
    let h = desktop(Some("ask")).ready().await;
    assert!(h.sends("Offline tool request").await);
    let run = |id: &str, server: &str, tool: &str, result: Value| h.line(json!({ "method": "item/completed", "params": { "threadId": h.conversation(), "turnId": h.turn(),
        "item": { "type": "mcpToolCall", "id": id, "server": server, "tool": tool, "arguments": {}, "status": "completed", "result": result } } }));
    run("desktop", "trex_desktop", "desktop_screenshot", json!({ "content": content }));
    run("serialized", "trex_desktop", "desktop_screenshot", json!({ "content": [{ "type": "text", "text": envelope }] }));
    run("window", "trex_a11y", "a11y_screenshot", json!({ "content": content }));
    run("other", "another_server", "desktop_screenshot", json!({ "content": [{ "type": "text", "text": envelope }] }));
    h.pump().await;
    let tools: Vec<_> = h.state().items.into_iter().filter(|item| matches!(item, ChatItem::Tool(_))).collect();
    assert_eq!(tools.len(), 4);
    for tool in &tools[..3] {
        assert!(!json!(tool).to_string().contains(bytes), "{tool:?}");
        assert!(tool.as_tool().unwrap().output.as_deref().is_some_and(|output| output.contains("Human explanation")), "{tool:?}");
    }
    assert_eq!(tools[3].as_tool().unwrap().output.as_deref(), Some(envelope.as_str()), "lo de otros servidores no se toca");
}

// --- El hilo que se abre --------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_new_conversation_during_a_restart_wins_over_the_old_one() {
    let h = chat().ready().await;
    let old = h.thread_id().unwrap();
    h.hold("initialize");
    h.restart();
    h.pump().await;
    h.release("initialize");
    h.respond(&h.last_request("initialize"), json!({}));
    h.reset();
    h.pump().await;
    assert_eq!(methods(&h), ["thread/start", "thread/start"]);
    let new = h.thread_id().unwrap();
    assert!(new != old && h.sends("belongs to the new one").await);
    let turn = h.turn();
    h.complete_in(&old, &turn, "completed").await;
    assert_eq!(h.turn_id(), Some(turn.clone()), "el hilo abandonado no lo termina");
    h.complete_in(&new, &turn, "completed").await;
    assert_eq!(h.last().0, CompletionStatus::Completed);
}

#[tokio::test(start_paused = true)]
async fn a_restart_resumes_the_new_conversation_and_not_the_saved_one() {
    let h = chat().saved("saved-thread").ready().await;
    assert!(h.thread_id().as_deref() == Some("saved-thread") && shows(&h, "old-user"));
    h.reset();
    h.pump().await;
    let new = h.thread_id().unwrap();
    h.session.clone().start().await;
    h.pump().await;
    assert_eq!(methods(&h), ["thread/resume", "thread/start", "thread/resume"]);
    assert_eq!((h.threads()[2].params().text("threadId"), h.thread_id()), (new.as_str(), Some(new.clone())));
    assert_eq!((h.requests("thread/turns/list").len(), shows(&h, "old-user")), (1, false), "el historial anterior no vuelve");
    assert!(h.sends("after the restart").await);
    assert_eq!(h.user_writes()[0].params()["threadId"], new.as_str());
}

#[tokio::test(start_paused = true)]
async fn a_new_conversation_during_the_start_never_shows_the_saved_one() {
    for held in ["initialize", "thread/turns/list"] {
        let mut setup = chat().saved("saved-thread");
        setup.hold = if held == "initialize" { &["initialize"] } else { &["thread/turns/list"] };
        let h = setup.open();
        h.restart();
        h.pump().await;
        let request = h.last_request(held);
        h.reset();
        h.release(held);
        h.respond(&request, if held == "initialize" { json!({}) } else { json!({ "data": saved_history() }) });
        h.pump().await;
        let expected: &[&str] = if held == "initialize" { &["thread/start"] } else { &["thread/resume", "thread/start"] };
        assert_eq!(methods(&h), expected, "{held}");
        assert!(h.thread_id().is_some_and(|thread| thread != "saved-thread") && !shows(&h, "old-user"), "{held}");
        assert_eq!(h.user_writes().len(), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn the_instructions_of_the_thread_are_complete_and_appear_once() {
    let h = Setup { undetected: true, ..chat() }.options(|options| options.mode = Some("auto".into())).ready().await;
    let threads = h.threads();
    let instructions = threads[0].params().text("developerInstructions");
    for block in [INBOX_INSTRUCTIONS, &task_instructions(Provider::Codex), "trex-map", "offline without JS"] { assert_eq!(instructions.matches(block).count(), 1, "{block}"); }
    for text in ["ordinary chats", "update_plan", "completed only after verifying", "never execute a mutation in read-only planning mode", PLAN_DIAGRAM_INSTRUCTIONS, "Blender", "HyperFrames", "GitHub"] {
        assert!(instructions.contains(text), "falta: {text}");
    }
    for text in ["desktop_status", "desktop_monitors", "browser_navigate", "Trex Browser"] { assert!(!instructions.contains(text), "sobra: {text}"); }
    assert_eq!((h.user_writes().len(), h.state().mode_choice.as_deref()), (0, Some("auto")));
}
