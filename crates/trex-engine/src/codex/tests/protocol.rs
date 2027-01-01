//! Lo que se le escribe a Codex y lo que se lee de su catálogo, sin sesión.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::chat::references::without_image_labels;
use crate::chat::{OutgoingImage, QuestionChoice};
use crate::codex::protocol::*;
use crate::json::{parse, Fields, Json};
use crate::launch::auto_compact::{codex_auto_compact, codex_auto_compact_flags};
use crate::queue::{codex_inbox_content, QueueReceipt, QueuedMessage};
use crate::session::{AutoCompactRule, AutoCompactSettings};

const QUESTIONS: [&str; 2] = ["--enable", QUESTIONS_FEATURE];

fn launch(args: &str) -> CodexLaunch { codex_launch(Some(args)).unwrap_or_else(|| panic!("{args} no abre un chat")) }
fn thread(args: &str) -> Value { Value::Object(launch(args).thread) }
fn image(media_type: &str, data: &str) -> OutgoingImage { OutgoingImage { media_type: media_type.into(), data: data.into() } }
fn label(text: &str) -> Value { json!({ "type": "text", "text": text, "text_elements": [] }) }
fn choices(mode: Option<&str>, model: Option<&str>, effort: Option<&str>, fast: Option<bool>) -> Choices {
    Choices { mode: mode.map(str::to_string), model: model.map(str::to_string), effort: effort.map(str::to_string), fast }
}

#[test]
fn profile_arguments_become_server_options_or_keep_the_terminal() {
    assert_eq!(codex_launch(None), Some(CodexLaunch { flags: ["app-server", QUESTIONS[0], QUESTIONS[1]].map(String::from).to_vec(), ..CodexLaunch::default() }));
    let full = launch(r#"-m gpt-6-luna -s read-only -c model_reasoning_summary="detailed" --enable foo --search"#);
    assert_eq!(Value::Object(full.thread), json!({ "model": "gpt-6-luna", "sandbox": "read-only" }));
    assert_eq!(full.flags, ["app-server", "-c", "model_reasoning_summary=detailed", "--enable", "foo", "-c", "web_search=\"live\"", QUESTIONS[0], QUESTIONS[1]]);
    assert_eq!(launch("--disable default_mode_request_user_input").flags, ["app-server", "--disable", QUESTIONS_FEATURE], "apagarlas en el perfil manda");
    assert_eq!(launch("--enable=default_mode_request_user_input").flags, ["app-server", QUESTIONS[0], QUESTIONS[1]]);
    assert_eq!(thread("--yolo"), json!({ "sandbox": "danger-full-access", "approvalPolicy": "never" }));
    assert_eq!(thread("--full-auto -a untrusted"), json!({ "sandbox": "workspace-write", "approvalPolicy": "untrusted" }));
    assert_eq!(launch("resume 01a12b9e-9814-76c3-a700-94397efd7727").resume_id.as_deref(), Some("01a12b9e-9814-76c3-a700-94397efd7727"));
    assert_eq!(launch("-i captura.png --no-alt-screen").ignored, ["-i captura.png"]);
    for args in ["exec", "--profile trabajo", "--remote ws://x", "--sandbox raro", "\"arregla el test\"", "-m 'sin cerrar"] { assert!(!codex_chat_supported(Some(args)), "{args}"); }
    assert!(codex_chat_supported(Some("--model gpt-6-sol")));
    let split = split_profile_args(r#"-c 'a=1 2' --config="b \"c\"" C:\work\app"#).unwrap();
    assert_eq!(split, ["-c", "a=1 2", r#"--config=b "c""#, r"C:\work\app"]);
    assert_eq!(split_profile_args(r#"-c "abierta"#), None);
}

#[test]
fn the_compaction_limit_of_a_profile_wins_over_the_one_of_the_app() {
    let settings = AutoCompactSettings { codex: AutoCompactRule { enabled: true, tokens: 250_000 }, ..AutoCompactSettings::default() };
    let own = launch("-c model_auto_compact_token_limit=120000").flags;
    assert_eq!(own[..3], ["app-server", "-c", "model_auto_compact_token_limit=120000"]);
    assert!(codex_auto_compact_flags(codex_auto_compact(Some(&settings), &own)).is_empty());
    let plain = launch("").flags;
    assert_eq!(plain[0], "app-server");
    assert_eq!(codex_auto_compact_flags(codex_auto_compact(Some(&settings), &plain)), ["-c", "model_auto_compact_token_limit=250000"]);
}

#[test]
fn outgoing_messages_are_lines_with_images_as_data_urls() {
    assert_eq!(request_line(3, "turn/start", &json!({ "threadId": "th" })), r#"{"id":3,"method":"turn/start","params":{"threadId":"th"}}"#);
    assert_eq!(notification_line("initialized", None), r#"{"method":"initialized"}"#);
    assert_eq!(result_line(&json!(0), &json!({ "decision": "accept" })), r#"{"id":0,"result":{"decision":"accept"}}"#);
    assert_eq!(parse(&error_line(&json!(7), "no")).unwrap()["error"]["message"], "no");
    assert_eq!(user_input("¿de qué color es?", &[image("image/png", "AAAA")], &[]),
        [label("[Imagen 1]"), json!({ "type": "image", "url": "data:image/png;base64,AAAA" }), label("¿de qué color es?")]);
    assert_eq!(user_input("", &[image("image/jpeg", "BB")], &[]), [label("[Imagen 1]"), json!({ "type": "image", "url": "data:image/jpeg;base64,BB" })]);
}

#[test]
fn each_image_travels_behind_its_own_label() {
    let text = "Cambia [Imagen 2] para que se vea como [Imagen 1].";
    let input = user_input(text, &[image("image/png", "AAAA"), image("image/jpeg", "BBBB")], &[]);
    assert_eq!(input, [label("[Imagen 1]"), json!({ "type": "image", "url": "data:image/png;base64,AAAA" }), label("[Imagen 2]"),
        json!({ "type": "image", "url": "data:image/jpeg;base64,BBBB" }), label(text)]);
    let shown = without_image_labels(input.iter().filter_map(Value::as_object).collect());
    assert_eq!(shown.iter().filter(|part| part.text("type") == "text").map(|part| part.text("text")).collect::<Vec<_>>(), [text]);
}

#[test]
fn an_inbox_answer_keeps_the_request_id_and_hides_previews() {
    let message = |id: &str, images: Vec<OutgoingImage>| QueuedMessage { id: id.into(), text: format!("texto {id}"), images, previews: vec!["DO_NOT_SEND_PREVIEW".into()], created_at: 0, delivery: None };
    let receipt = QueueReceipt { id: "recibo".into(), messages: vec![message("a", vec![image("image/png", "cG5n"), image("image/jpeg", "anBlZw==")]), message("b", vec![image("image/webp", "d2VicA==")])] };
    for id in [json!(0), json!(19), json!("codex-request")] {
        let line = result_line(&id, &json!({ "contentItems": codex_inbox_content(Some(&receipt)), "success": true }));
        assert!(!line.contains('\n') && !line.contains("DO_NOT_SEND_PREVIEW"));
        let parsed = parse(&line).unwrap();
        assert_eq!((&parsed["id"], &parsed["result"]["success"], parsed.as_object().map(Json::len)), (&id, &json!(true), Some(2)));
        let content = parsed["result"].list("contentItems");
        assert_eq!(content.iter().map(|part| part.text("type")).collect::<Vec<_>>(), ["inputText", "inputText", "inputImage", "inputImage", "inputText", "inputImage"]);
        assert_eq!(content[3], json!({ "type": "inputImage", "imageUrl": "data:image/jpeg;base64,anBlZw==" }));
    }
    assert_eq!(codex_inbox_content(None), [json!({ "type": "inputText", "text": "No hay mensajes pendientes en la cola." })]);
}

#[test]
fn a_shell_wrapper_is_not_part_of_the_command() {
    assert_eq!(shell_command(r#"/bin/zsh -lc "printf 'hola' > a.txt && ls""#), "printf 'hola' > a.txt && ls");
    assert_eq!(shell_command(r"/bin/bash -lc 'echo '\''hola'\'''"), "echo 'hola'");
    assert_eq!(shell_command("ls -la"), "ls -la");
}

#[test]
fn everything_allowed_accepts_permissions_but_never_questions() {
    assert_eq!(auto_approval("item/commandExecution/requestApproval", &json!({ "availableDecisions": ["accept", "acceptForSession", "cancel"] })), Some(json!({ "decision": "accept" })));
    assert_eq!(auto_approval("item/fileChange/requestApproval", &json!({})), Some(json!({ "decision": "accept" })));
    let network = json!({ "permissions": { "network": { "enabled": true } } });
    assert_eq!(auto_approval("item/permissions/requestApproval", &network), Some(json!({ "permissions": { "network": { "enabled": true } }, "scope": "turn" })));
    assert_eq!(auto_approval("item/tool/requestUserInput", &json!({ "questions": [] })), None);
    assert_eq!(auto_approval("mcpServer/elicitation/request", &json!({})), None);
}

#[test]
fn answers_use_the_decisions_codex_offers() {
    let amendment = json!({ "acceptWithExecpolicyAmendment": { "execpolicy_amendment": ["rm", "-rf", "build"] } });
    let command = json!({ "availableDecisions": ["accept", amendment, "cancel"] });
    let answer = |method: &str, input: &Value, allowed, remember| answer_result(method, input, allowed, remember, &[]);
    assert_eq!(answer("item/commandExecution/requestApproval", &command, true, false), json!({ "decision": "accept" }));
    assert_eq!(answer("item/commandExecution/requestApproval", &command, false, false), json!({ "decision": "cancel" }), "sin «decline» se cancela");
    assert_eq!(answer("item/commandExecution/requestApproval", &command, true, true), json!({ "decision": amendment }));
    assert_eq!(answer("item/fileChange/requestApproval", &json!({}), true, true), json!({ "decision": "acceptForSession" }));
    assert_eq!(answer("item/fileChange/requestApproval", &json!({}), false, false), json!({ "decision": "decline" }));
}

#[test]
fn unanswered_questions_are_not_sent() {
    let input = json!({ "questions": [{ "id": "token", "question": "¿Token?" }, { "id": "env", "question": "¿Dónde?" }] });
    let said = |question: &str, selected: &[&str], other: &str| QuestionChoice { question: question.into(), selected: selected.iter().map(|text| text.to_string()).collect(), other: other.into() };
    let answer = |allowed, choices: &[QuestionChoice]| answer_result("item/tool/requestUserInput", &input, allowed, false, choices);
    assert_eq!(answer(true, &[said("¿Token?", &["Inglés"], " y algo de español "), said("¿Dónde?", &[], "")]), json!({ "answers": { "token": { "answers": ["Inglés", "y algo de español"] } } }));
    assert_eq!(answer(false, &[]), json!({ "answers": {} }));
}

#[test]
fn a_turn_carries_what_was_chosen_in_the_chat() {
    let current = Current { model: Some("gpt-6-luna"), effort: Some("low"), fast_tier: None };
    assert!(turn_overrides(&Choices::default(), current).is_empty());
    let plan = turn_overrides(&choices(Some("plan"), None, Some("high"), None), current);
    assert_eq!(plan["collaborationMode"], json!({ "mode": "plan", "settings": { "model": "gpt-6-luna", "reasoning_effort": "high", "developer_instructions": null } }));
    assert_eq!(plan["effort"], "high");
    let full = turn_overrides(&choices(Some("full"), Some("gpt-6-sol"), None, None), Current::default());
    assert_eq!([&full["approvalPolicy"], &full["sandboxPolicy"], &full["model"], &full["collaborationMode"]["mode"]],
        [&json!("never"), &json!({ "type": "dangerFullAccess" }), &json!("gpt-6-sol"), &json!("default")]);
    assert_eq!(turn_overrides(&choices(Some("read-only"), None, None, None), Current::default())["sandboxPolicy"]["type"], "readOnly");
}

#[test]
fn the_fast_tier_is_sent_with_each_turn_once_chosen() {
    let tier = |fast, fast_tier| turn_overrides(&choices(None, None, None, fast), Current { fast_tier, ..Current::default() }).get("serviceTier").cloned();
    assert_eq!(tier(None, Some("priority")), None, "sin elegir, se hereda");
    assert_eq!(tier(Some(true), Some("priority")), Some(json!("priority")));
    assert_eq!(tier(Some(false), Some("priority")), Some(json!("default")));
    assert_eq!(tier(Some(true), None), Some(json!("default")), "un modelo sin velocidad rápida va a la estándar");
}

#[test]
fn the_catalog_says_which_models_are_fast() {
    let models = parse_codex_models(&json!([
        { "id": "gpt-6.1-sol", "serviceTiers": [{ "id": "priority", "name": "Fast", "description": "2x speed, increased usage" }] },
        { "id": "gpt-6-sol", "serviceTiers": [{ "id": "priority", "name": "Fast", "description": "1.5x speed" }] },
        { "id": "old", "additionalSpeedTiers": ["fast"] }, { "id": "plain" },
    ]), &BTreeMap::new());
    let fast: Vec<_> = models.iter().map(|model| model.fast.as_ref().map(|fast| (fast.tier.as_str(), fast.hint.as_str()))).collect();
    assert_eq!(fast, [Some(("priority", "2× más rápido; gasta más uso del plan.")), Some(("priority", "1,5× más rápido.")), Some(("fast", "Respuestas más rápidas.")), None]);
}

#[test]
fn only_a_clear_answer_confirms_native_permissions() {
    let confirmed = |response: Value| NativePermissions::confirmed(&response).map(|permissions| (permissions.sandbox, permissions.approval_policy));
    assert_eq!(confirmed(json!({ "sandbox": { "type": "readOnly" }, "approvalPolicy": "on-request" })), Some(("read-only", "on-request")));
    assert_eq!(confirmed(json!({ "sandboxPolicy": { "type": "dangerFullAccess" }, "sandbox": "read-only", "approvalPolicy": "never" })), Some(("danger-full-access", "never")));
    for response in [json!({}), json!({ "sandbox": "workspace-write" }), json!({ "sandbox": "otro", "approvalPolicy": "never" }), json!({ "sandbox": "read-only", "approvalPolicy": "siempre" })] {
        assert_eq!(confirmed(response.clone()), None, "{response}");
    }
}
