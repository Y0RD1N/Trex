//! Las líneas que se mandan al CLI y la lectura de sus modelos y sus herramientas. De `scripts/trex-chat.test.mjs`.
use serde_json::{json, Value};

use crate::chat::describe::describe_tool;
use crate::chat::{input_diff, ModelInfo};
use crate::json::{Fields, Json};
use crate::trex::protocol::*;

fn object(value: Value) -> Json { value.as_object().unwrap().clone() }
fn values(models: &[ModelInfo]) -> Vec<&str> { models.iter().map(|model| model.value.as_str()).collect() }

#[test]
fn a_request_is_a_json_rpc_line_and_answers_keep_the_id_as_it_came() {
    let request: Value = serde_json::from_str(&trex_request("id", "session/start", &json!({ "mode": "plan" }))).unwrap();
    assert_eq!(request, json!({ "jsonrpc": "2.0", "id": "id", "method": "session/start", "params": { "mode": "plan" } }));
    assert_eq!(trex_result(&json!(7), &json!({ "messages": [] })), r#"{"jsonrpc":"2.0","id":7,"result":{"messages":[]}}"#);
    assert_eq!(trex_error(&json!("7"), "no"), r#"{"jsonrpc":"2.0","id":"7","error":{"code":-32000,"message":"no"}}"#);
}

#[test]
fn models_keep_only_known_efforts_and_unique_safe_ids() {
    let models = parse_trex_models(&json!([{ "id": "deepseek/model", "name": "DeepSeek", "efforts": ["high", "max", "high", "invented"], "contextWindow": 1000 },
        { "id": "deepseek/model" }, { "id": "bad model" }, { "id": "minimax", "efforts": [] }]));
    assert_eq!(values(&models), ["deepseek/model", "minimax"]);
    assert_eq!((models[0].efforts.clone(), models[0].context_window), (vec!["high".to_string(), "max".into()], Some(1000)));
    assert_eq!((models[1].efforts.len(), models[1].display_name.as_str()), (0, "minimax"));
    for wrong in [json!(-1), json!(1.5), json!("1000000"), json!(9_007_199_254_740_992_u64), json!(0)] {
        assert_eq!(parse_trex_models(&json!([{ "id": "m", "contextWindow": wrong }]))[0].context_window, None, "{wrong}");
    }
}

#[test]
fn what_a_model_accepts_is_only_known_if_the_catalog_says_it() {
    let models = parse_trex_models(&json!([{ "id": "vision", "inputModalities": ["text", "image", 42, null], "tools": [{ "name": "PRIVATE" }] },
        { "id": "text-only", "inputModalities": ["text"] }, { "id": "unspecified" }]));
    let accepted: Vec<_> = models.iter().map(|model| json!(model.input_modalities)).collect();
    assert_eq!(accepted, [json!(["text", "image"]), json!(["text"]), Value::Null]);
    assert!(!json!(models).to_string().contains("PRIVATE"));
}

#[test]
fn a_plan_is_the_same_task_list_as_in_the_other_assistants() {
    assert_eq!(trex_tool_name("update_plan"), "TodoWrite");
    let input = trex_tool_input("update_plan", object(json!({ "plan": [{ "step": "Read", "status": "completed" }, { "step": "Check", "status": "in_progress" }] })));
    assert_eq!(json!(input), json!({ "todos": [{ "content": "Read", "status": "completed" }, { "content": "Check", "status": "in_progress" }] }));
}

#[test]
fn a_patch_shows_every_file_it_touches() {
    let patch = json!({ "files": [{ "path": "src/a.ts", "before": "old", "after": "new" }, { "path": "src/b.ts", "before": null, "after": "created" }] }).to_string();
    let input = trex_tool_input("apply_patch", object(json!({ "patch": patch })));
    let kinds: Vec<_> = input.list("files").iter().map(|file| (file.text("file_path"), file.text("changeKind"))).collect();
    assert_eq!(kinds, [("src/a.ts", "edit"), ("src/b.ts", "add")]);
    assert_eq!(describe_tool("TrexPatch", &input, "D:/project", false).target, "src/a.ts, src/b.ts");
    assert!(input_diff("TrexPatch", &input).unwrap().iter().any(|line| line.text == "src/b.ts"));
    let write = trex_tool_input("write_file", object(json!({ "path": "a.ts", "content": "test" })));
    assert_eq!(describe_tool("Write", &write, "D:/project", false).target, "a.ts");
}
