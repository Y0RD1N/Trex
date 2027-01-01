//! Las tarjetas de permiso y de preguntas, en un chat corriente y en uno de planificación. De la parte de Codex de
//! `scripts/workflow-permissions.test.mjs`.
use serde_json::{json, Value};

use super::harness::*;
use crate::chat::{Decision, QuestionChoice};
use crate::json::Fields;
use crate::queue::INBOX_TOOL;
use crate::session::ChatSession;

async fn planner() -> Harness { chat().options(|options| (options.planning_only, options.mode) = (true, Some("full".into()))).ready().await }

/// Codex pide algo en el hilo abierto.
async fn ask(h: &Harness, id: Value, method: &str, mut params: Value) {
    params["threadId"] = json!(h.conversation());
    h.line(json!({ "id": id, "method": format!("item/{method}"), "params": params }));
    h.pump().await;
}

fn assert_plan(h: &Harness) {
    let state = h.state();
    assert_eq!((state.permission_mode.as_deref(), state.mode_choice.as_deref()), (Some("plan"), Some("plan")));
}

#[tokio::test(start_paused = true)]
async fn a_planner_refuses_every_permission_that_is_not_reading() {
    let unsafe_permissions = [
        json!({ "fileSystem": { "write": ["D:/project"] } }), json!({ "fileSystem": { "read": ["D:/docs"], "write": ["D:/project"] } }),
        json!({ "fileSystem": { "write": "all" } }), json!({ "fileSystem": { "entries": [{ "path": { "type": "path", "path": "D:/project" }, "access": "write" }] } }),
        json!({ "fileSystem": { "entries": [{ "access": "unknown" }] } }), json!({ "fileSystem": { "read": "unrestricted" } }),
        json!({ "fileSystem": { "read": [], "unrestricted": true } }), json!({ "fileSystem": "unrestricted" }), json!({ "filesystem": { "write": ["D:/project"] } }),
        json!({ "network": { "enabled": true } }), json!({ "network": { "enabled": false, "unknown": true } }), json!({ "unknown": { "enabled": true } }), json!([]), Value::Null,
    ];
    for permissions in unsafe_permissions {
        let h = planner().await;
        ask(&h, json!(0), "permissions/requestApproval", json!({ "permissions": permissions })).await;
        let refusal = json!({ "id": 0, "result": { "permissions": {}, "scope": "turn" } });
        assert_eq!((h.card().state, h.replies()), (Decision::Denied, vec![refusal.clone()]), "{permissions}");
        for remember in [false, true] { h.answer(&h.card().id, true, remember); }
        h.pump().await;
        assert_eq!(h.replies(), vec![refusal; 3], "{permissions}: aprobarla tarde no la concede");
        assert_plan(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn a_planner_refuses_to_run_or_edit() {
    let amendment = json!({ "acceptWithExecpolicyAmendment": { "execpolicy_amendment": ["rm"] } });
    for (method, params, decision) in [
        ("fileChange/requestApproval", json!({ "grantRoot": "D:/project" }), "decline"),
        ("commandExecution/requestApproval", json!({ "command": "echo changed > file", "availableDecisions": ["accept", "acceptForSession", "decline"] }), "decline"),
        ("commandExecution/requestApproval", json!({ "command": "rm file", "availableDecisions": ["accept", amendment, "cancel"] }), "cancel"),
        ("commandExecution/requestApproval", json!({ "command": "cat README.md; touch file", "commandActions": [{ "type": "read", "path": "README.md" }] }), "decline"),
        ("commandExecution/requestApproval", json!({ "command": "ls" }), "decline"),
    ] {
        let h = planner().await;
        ask(&h, json!("approval-id"), method, params.clone()).await;
        h.answer(&h.card().id, true, true);
        h.pump().await;
        assert_eq!((h.card().state, h.replies()), (Decision::Denied, vec![json!({ "id": "approval-id", "result": { "decision": decision } }); 2]), "{params}");
        assert_plan(&h);
    }
}

#[tokio::test(start_paused = true)]
async fn a_planner_can_be_allowed_to_read_but_only_for_the_turn() {
    for permissions in [
        json!({ "fileSystem": { "read": ["D:/docs"], "write": [] }, "network": null }), json!({ "fileSystem": { "read": ["D:/docs"], "write": null }, "network": { "enabled": false } }),
        json!({ "fileSystem": { "entries": [{ "path": { "type": "path", "path": "D:/docs" }, "access": "read" }], "globScanMaxDepth": 5 } }),
    ] {
        for allowed in [true, false] {
            let h = planner().await;
            ask(&h, json!(0), "permissions/requestApproval", json!({ "permissions": permissions })).await;
            assert_eq!((h.card().state, h.replies().len()), (Decision::Pending, 0), "{permissions}");
            h.answer(&h.card().id, allowed, true);
            h.pump().await;
            let granted = if allowed { permissions.clone() } else { json!({}) };
            assert_eq!(h.replies(), [json!({ "id": 0, "result": { "permissions": granted, "scope": "turn" } })]);
            assert_plan(&h);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_planner_answers_questions_reads_the_queue_and_refuses_other_tools() {
    for allowed in [true, false] {
        let h = planner().await;
        ask(&h, json!(0), "tool/requestUserInput", json!({ "questions": [{ "id": "region", "question": "Where?", "header": "Region", "options": [{ "label": "Lima", "description": "" }] }] })).await;
        assert_eq!((h.card().state, h.replies().len()), (Decision::Pending, 0));
        h.session.clone().answer(&h.card().id, allowed, true, Some(vec![QuestionChoice { question: "Where?".into(), selected: vec!["Lima".into()], other: String::new() }]));
        h.pump().await;
        let answers = if allowed { json!({ "region": { "answers": ["Lima"] } }) } else { json!({}) };
        assert_eq!((h.card().state, &h.replies()[0]["result"]), (Decision::Allowed, &json!({ "answers": answers })));
        assert_plan(&h);
    }
    let h = planner().await;
    ask(&h, json!(0), "tool/call", json!({ "tool": INBOX_TOOL, "arguments": {} })).await;
    ask(&h, json!(1), "tool/call", json!({ "tool": "custom_write", "arguments": { "path": "file" } })).await;
    let replies = h.replies();
    assert_eq!((replies.len(), &replies[0]["result"]["success"], &replies[1]["id"], replies[1].get("result")), (2, &json!(true), &json!(1), None));
    assert!(!replies[1].field("error").text("message").is_empty());
}

#[tokio::test(start_paused = true)]
async fn nothing_unlocks_a_planner() {
    let h = planner().await;
    h.session.configure(&mut |options| options.planning_only = false);
    h.mode("full");
    ask(&h, json!(0), "permissions/requestApproval", json!({ "permissions": { "fileSystem": { "write": ["D:/project"] } } })).await;
    h.answer(&h.card().id, true, true);
    assert_eq!(h.card().state, Decision::Denied);
    assert_plan(&h);
}

#[tokio::test(start_paused = true)]
async fn an_ordinary_chat_can_remember_and_a_chat_with_everything_allowed_does_not_ask() {
    let mode = |mode: &'static str| chat().options(move |options| options.mode = Some(mode.into())).ready();
    let h = mode("auto").await;
    let permissions = json!({ "fileSystem": { "write": ["D:/project"] } });
    ask(&h, json!(0), "permissions/requestApproval", json!({ "permissions": permissions })).await;
    h.answer(&h.card().id, true, true);
    ask(&h, json!(1), "commandExecution/requestApproval", json!({ "command": "touch file", "availableDecisions": ["accept", "acceptForSession", "decline"] })).await;
    h.answer(&h.card().id, true, true);
    h.pump().await;
    assert_eq!(h.replies(), [json!({ "id": 0, "result": { "permissions": permissions, "scope": "session" } }), json!({ "id": 1, "result": { "decision": "acceptForSession" } })]);

    let h = mode("full").await;
    ask(&h, json!(0), "fileChange/requestApproval", json!({})).await;
    assert_eq!(h.replies(), [json!({ "id": 0, "result": { "decision": "accept" } })]);
}
