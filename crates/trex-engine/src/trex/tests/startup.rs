//! El arranque: qué se le ofrece a la conversación y qué tiene que confirmar el CLI. De `scripts/trex-session.test.mjs`.
use serde_json::{json, Value};

use super::harness::*;
use crate::json::Fields;
use crate::session::{ApplicationIntegrations, ChatSession};

const A11Y: &str = "trex_a11y_mcp_config";

/// El motor de accesibilidad de este equipo, con esos permisos.
fn engine(args: &[&str]) -> Result<Value, &'static str> {
    let args = [&["a11y-mcp", "--mode", "full"], args].concat();
    Ok(json!({ "command": "trex-agent", "args": args }))
}
fn accessible() -> Setup { chat().options(|options| options.a11y_enabled = true) }
fn methods(h: &Harness) -> Vec<String> { h.writes().iter().map(|write| write.method().to_string()).collect() }

#[tokio::test(start_paused = true)]
async fn it_starts_without_a_model_turn_and_with_the_exact_profile_model_and_effort() {
    let h = chat().ready().await;
    assert_eq!(methods(&h), ["initialize", "models/list", "session/start"]);
    assert_eq!((h.spawns()[0].text("profileArgs"), &h.spawns()[0]["flags"], &h.spawns()[0]["env"]), ("--profile TREX1", &json!(["app-server"]), &Value::Null));
    let turn = h.working().await;
    let params = h.user_writes()[0].params().clone();
    assert_eq!((params.text("model"), params.text("effort")), ("deepseek", "high"));
    h.complete(&turn, "completed").await;
    assert_eq!(h.state().pending_turns, 0);
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_instructions_stop_the_chat_before_any_message() {
    for answer in [Value::Null, json!(false), json!("sí")] {
        let h = chat().opened(json!({ "instructionsApplied": answer })).ready().await;
        assert!(h.told("no confirmó las instrucciones"), "{answer}");
        assert!(!h.sends("Control Windows").await);
        assert_eq!(h.user_writes().len(), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn the_instructions_come_once_and_do_not_change_the_mode() {
    for mode in ["ask", "full"] {
        let h = chat().options(|options| options.mode = Some(mode.into())).ready().await;
        let instructions = h.conversation().text("instructions").to_string();
        for part in ["Skip task lists for simple questions", "absolute local path on a line of its own", "Blender", "HyperFrames", "GitHub"] { assert!(instructions.contains(part), "{part}"); }
        assert_eq!(instructions.matches("trex-map").count(), 1);
        assert_eq!((h.conversation().text("mode"), h.user_writes().len()), (mode, 0));
    }
}

#[tokio::test(start_paused = true)]
async fn planning_is_for_life_and_the_cli_confirms_it() {
    let planning = || chat().options(|options| (options.planning_only, options.mode) = (true, Some("full".into())));
    let h = planning().ready().await;
    assert_eq!(h.conversation().text("mode"), "plan");
    h.session.clone().set_mode("full");
    assert_eq!(h.state().mode_choice.as_deref(), Some("plan"));
    let h = planning().opened(json!({ "mode": "ask" })).ready().await;
    assert!(h.told("no confirmó el modo de planificación"));
    assert!(!h.sends("Planea").await);
}

#[tokio::test(start_paused = true)]
async fn applications_turned_off_are_restricted_and_never_announced() {
    let some = |blender: bool| chat().options(|options| options.integrations = Some(ApplicationIntegrations { github: false, blender, hyperframes: false }));
    let h = some(true).ready().await;
    let conversation = h.conversation();
    assert_eq!(conversation["settings"], json!({ "tools": { "github": false, "hyperframes": false } }));
    let instructions = conversation.text("instructions");
    assert!(instructions.contains("Blender") && !instructions.contains("GitHub") && !instructions.contains("HyperFrames"));
    let h = some(false).opened(json!({ "applicationIntegrations": null })).ready().await;
    assert!(h.told("no confirmó las integraciones"));
    assert_eq!(h.user_writes().len(), 0);
}

// --- Accesibilidad ----------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_accessibility_engine_is_requested_only_where_it_can_run() {
    let h = accessible().command(A11Y, engine(&[])).ready().await;
    assert_eq!(h.conversation()["accessibility"], true, "el motor lo arranca el propio CLI");
    assert!(h.conversation().text("instructions").contains("Accessibility control (experimental)"));
    assert_eq!(h.args_of(A11Y), [json!({ "mode": "full", "sessionId": "tab" })], "el modo de la sesión lo aplica el CLI");
    assert_eq!(h.notices(), [""; 0]);

    let missing = accessible().command(A11Y, Err("solo está disponible en Windows")).ready().await;
    assert_eq!(missing.conversation().get("accessibility"), None);
    assert!(!missing.conversation().text("instructions").contains("Accessibility control"));
    assert!(missing.told("solo está disponible en Windows"));

    let off = chat().command(A11Y, engine(&[])).ready().await;
    assert_eq!((off.conversation().get("accessibility"), off.args_of(A11Y).len()), (None, 0));
}

#[tokio::test(start_paused = true)]
async fn the_cli_receives_only_what_the_engine_may_do() {
    for (args, grant) in [(vec!["--keyboard"], json!({ "keyboard": true })), (vec!["--window-capture"], json!({ "windowCapture": true })), (vec!["--fast"], json!({ "fast": true })),
        (vec!["--window-scope", "X:/Trex/tab.json"], json!({ "windowScope": "X:/Trex/tab.json" }))] {
        assert_eq!(accessible().command(A11Y, engine(&args)).ready().await.conversation()["accessibility"], grant);
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_accessibility_connection_is_a_notice_unless_it_limits_the_windows() {
    let failed = accessible().command(A11Y, engine(&[])).opened(json!({ "accessibilityEnabled": false })).ready().await;
    assert!(failed.told("no pudo conectarse"));
    assert!(failed.sends("Sigue").await);
    let old = accessible().command(A11Y, engine(&["--window-scope", "X:/Trex/tab.json"])).opened(json!({ "accessibilityWindowScope": null })).ready().await;
    assert!(old.told("no confirmó la selección de ventanas"));
    assert!(!old.sends("Sigue").await);
}

// --- Coordinación, navegador e imágenes -------------------------------------------

#[tokio::test(start_paused = true)]
async fn it_talks_with_the_other_chats_through_a_server_only_for_that() {
    let h = chat().options(|options| options.queue_id = Some("t-queue".into())).ready().await;
    assert_eq!(h.conversation()["coordination"], json!({ "command": "C:/Trex/trex.exe",
        "args": ["--trex-inbox-mcp", "C:/Trex/data", "t-queue", "--peers-only", "--peer", "t-queue", CWD] }), "la misma identidad que el chat");
    assert_eq!(h.notices(), [""; 0]);

    let failed = chat().opened(json!({ "coordinationEnabled": false, "unavailableMcpServers": ["trex_coordination"] })).ready().await;
    assert_eq!(failed.notices(), ["No se pudo conectar la coordinación con las otras sesiones del proyecto; el chat sigue sin ella."]);
    assert!(failed.sends("Sigue").await);
    assert!(chat().opened(json!({ "coordinationEnabled": null })).ready().await.told("no reconoce la coordinación"));

    let missing = chat().command("message_queue_mcp_config", Err("sin datos")).ready().await;
    assert_eq!(missing.conversation().get("coordination"), None);
    assert!(missing.told("no está disponible en este chat"));
}

#[tokio::test(start_paused = true)]
async fn the_browser_of_the_person_travels_only_in_the_environment() {
    let token = "a".repeat(64);
    let bridge = json!({ "url": "http://127.0.0.1:7341/mcp", "token": token, "mode": "ask", "connected": true });
    let with = || chat().chrome().command("browser_bridge_mcp_session", Ok(bridge.clone()));
    let h = with().options(|options| options.chat_label = Some("Trex CLI · Revisar la web".into())).ready().await;
    assert_eq!(h.spawns()[0]["env"], json!({ "TREX_CHROME_URL": "http://127.0.0.1:7341/mcp", "TREX_CHROME_TOKEN": token }));
    let asked = h.args_of("browser_bridge_mcp_session");
    assert_eq!((asked.len(), asked[0].text("session"), asked[0].text("label"), asked[0].text("cwd")), (1, "tab", "Trex CLI · Revisar la web", CWD));
    assert_eq!(h.conversation().get("chrome"), None, "el CLI se conecta él mismo");
    assert!(!json!(h.writes().iter().map(|write| &write.message).collect::<Vec<_>>()).to_string().contains(&token));

    for off in [chat(), with().options(|options| options.peer_reply = true), with().options(|options| options.shell = "wsl".into()), chat().chrome()] {
        let off = off.ready().await;
        assert_eq!((&off.spawns()[0]["env"], off.requests("session/start").len()), (&Value::Null, 1));
    }
}

#[tokio::test(start_paused = true)]
async fn the_images_bring_their_key_in_the_environment_or_a_notice() {
    let images = || chat().options(|options| options.images = true);
    let server = json!({ "command": "C:/Trex/trex.exe", "args": ["--trex-images-mcp", "15555"] });
    let mut bridge = server.clone();
    bridge["token"] = json!("test-only");
    let h = images().command("images_mcp", Ok(bridge)).ready().await;
    assert_eq!((h.args_of("images_mcp").len(), &h.spawns()[0]["env"], &h.conversation()["imageServer"]), (1, &json!({ "TREX_IMAGES_TOKEN": "test-only" }), &server));
    assert!(!h.conversation().to_string().contains("test-only"));
    // Sin ellas el chat arranca igual y lo cuenta.
    let failed = images().command("images_mcp", Err("Falta Codex")).ready().await;
    assert_eq!(failed.notices(), ["No se conectaron las imágenes. Falta Codex"]);
    assert!(failed.conversation().get("imageServer").is_none() && failed.sends("Sigue").await);
}

// --- Modelos y reinicios ----------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_choice_reaches_the_very_next_message_if_the_model_admits_it() {
    let h = chat().ready().await;
    h.session.clone().set_model("mini");
    assert_eq!(h.state().effort_choice.as_deref(), Some(""), "ese modelo no admite el esfuerzo que había");
    for effort in ["max", "low"] { h.session.clone().set_effort(effort); }
    h.working().await;
    let params = h.user_writes()[0].params().clone();
    assert_eq!((params.text("model"), params.text("effort")), ("mini", "low"));
}

fn usage(model: &str, context: u64, input: u64) -> Value {
    json!({ "status": "completed", "usage": { "contextModel": model, "contextTokens": context, "inputTokens": input, "outputTokens": 200 } })
}

#[tokio::test(start_paused = true)]
async fn a_model_chosen_while_it_restarts_uses_its_own_window() {
    let h = chat().ready().await;
    h.session.clone().set_mode("full");
    h.hold("session/start");
    let mut sending = h.send("Use B after startup");
    h.pump().await;
    let start = h.last_request("session/start");
    assert_eq!(start.params().text("model"), "deepseek");
    h.session.clone().set_model("mini");
    h.respond(&start, json!({ "sessionId": "session", "mode": "full", "model": "deepseek", "contextWindow": 1_000_000, "items": [], "instructionsApplied": true,
        "applicationIntegrations": { "github": false, "blender": false, "hyperframes": false } }));
    assert_eq!(sending.outcome().await, Some(true));
    let first = h.user_writes()[0].clone();
    assert_eq!(first.params().text("model"), "mini");
    let window = || h.state().usage.unwrap();
    h.event("turn/completed", &first.user(), usage("mini", 1_000, 800)).await;
    assert_eq!(window().window, Some(32_000));
    h.session.clone().set_model("deepseek");
    assert_eq!((window().window, window().measured), (Some(1_000_000), Some(false)));
    assert!(h.sends("Return to A").await);
    h.event("turn/completed", &h.user_writes()[1].user(), usage("deepseek", 2_000, 1_800)).await;
    assert_eq!((window().window, window().used), (Some(1_000_000), 2_000));
}

#[tokio::test(start_paused = true)]
async fn a_restart_without_a_usage_summary_keeps_what_was_spent() {
    let h = chat().ready().await;
    let turn = h.working().await;
    h.event("turn/completed", &turn, usage("deepseek", 1_000, 800)).await;
    let spent = || h.state().usage.unwrap();
    assert_eq!(spent().total, Some(1_000));
    h.session.clone().set_mode("full");
    h.session.clone().start().await;
    assert_eq!((spent().total, spent().measured, h.spawns().len()), (Some(1_000), Some(false), 2));
    assert_eq!(h.conversation().text("conversationId"), "session", "retoma la misma conversación");
    assert!(h.sends("Second turn").await);
    h.event("turn/completed", &h.user_writes()[1].user(), usage("deepseek", 2_000, 1_800)).await;
    assert_eq!(spent().total, Some(3_000));
}

#[tokio::test(start_paused = true)]
async fn looking_at_a_chat_that_closed_starts_it_again() {
    let h = chat().open();
    h.session.clone().show();
    h.session.clone().show();
    h.pump().await;
    assert_eq!(h.spawns().len(), 1, "mientras sigue en marcha no hace nada");
    h.exit(Some(0));
    h.pump().await;
    h.session.clone().show();
    h.pump().await;
    assert_eq!((h.spawns().len(), h.conversation().text("conversationId")), (2, "session"));
}
