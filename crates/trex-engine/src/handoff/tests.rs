//! Compara con lo que hace `src/handoff.ts` (`scripts/motor/relevos.mjs` lo graba) y repasa los límites.
use serde_json::Value;

use super::*;

fn reference() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference/handoff.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("node scripts/motor/relevos.mjs")).expect("JSON")
}

fn cases(name: &str) -> Vec<Value> { reference()[name].as_array().cloned().expect("casos") }
fn items(case: &Value) -> Vec<ChatItem> { serde_json::from_value(case["items"].clone()).expect("elementos") }

/// El primer sitio donde dos textos se separan: el resto no cabe en un mensaje de error.
fn same(what: &str, expected: &str, actual: &str) {
    if expected == actual { return; }
    let at = expected.char_indices().zip(actual.char_indices()).find(|(a, b)| a.1 != b.1).map_or(expected.len().min(actual.len()), |(a, _)| a.0);
    let near = |text: &str| suffix(prefix(text, at), 60).to_string() + "▶" + &text.get(at..).unwrap_or("").chars().take(80).collect::<String>();
    panic!("{what} (byte {at})\n  esperado: {:?}\n  obtenido: {:?}", near(expected), near(actual));
}

#[test]
fn cleans_the_same_as_the_window() {
    for (index, case) in cases("clean").iter().enumerate() {
        same(&format!("texto {index}: {:?}", prefix(case["text"].as_str().unwrap(), 120)), case["clean"].as_str().unwrap(), &sanitize_handoff_text(case["text"].as_str().unwrap()));
    }
}

#[test]
fn writes_the_same_contexts_and_updates() {
    for case in cases("contexts") {
        let source: HandoffSource = serde_json::from_value(case["source"].clone()).unwrap();
        let limit = case["limit"].as_u64().map_or(CONTEXT_LIMIT, |limit| limit as usize);
        let (items, name) = (items(&case), case["name"].as_str().unwrap());
        let made = create_handoff_context_up_to(&items, &source, 1234, limit);
        same(name, case["context"]["content"].as_str().unwrap(), &made.content);
        assert_eq!(serde_json::to_value(&made).unwrap(), case["context"], "{name}");
        let made = room_updates(&items, &UpdateLabels { user: "Usuario → Plan", agent: "Plan" }, limit.min(24 * 1024));
        same(&format!("{name}, novedades"), case["updates"]["text"].as_str().unwrap(), &made.text);
        assert_eq!(made.truncated, case["updates"]["truncated"], "{name}");
    }
}

#[test]
fn writes_the_same_prompts() {
    for case in cases("prompts") {
        let prepared: PreparedHandoff = serde_json::from_value(case["prepared"].clone()).unwrap();
        same("entrega", case["prompt"].as_str().unwrap(), &build_handoff_prompt(&prepared, case["instruction"].as_str().unwrap()).unwrap());
    }
}

#[test]
fn reads_the_same_references() {
    for case in cases("references") {
        assert_eq!(serde_json::to_value(normalize_handoff_reference(&case["raw"])).unwrap(), case["reference"], "{}", case["raw"]);
    }
}

#[test]
fn a_package_needs_a_safe_id_and_counts_only_once_sent() {
    let user = |text: &str| serde_json::from_value::<ChatItem>(serde_json::json!({ "kind": "user", "id": "u", "text": text, "images": 0, "previews": [] })).unwrap();
    let reply = |text: &str| serde_json::from_value::<ChatItem>(serde_json::json!({ "kind": "text", "id": "t", "messageId": "t", "text": text, "final": true })).unwrap();
    let mut prepared: PreparedHandoff = serde_json::from_value(cases("prompts")[0]["prepared"].clone()).unwrap();
    prepared.id = "handoff-001".into();
    let prompt = build_handoff_prompt(&prepared, "Continúa.").unwrap();
    assert_eq!(handoff_already_sent(&[reply(&prompt)], "handoff-001"), Ok(false));
    assert_eq!(handoff_already_sent(&[user(&prompt)], "handoff-001"), Ok(true));
    assert_eq!(handoff_already_sent(&[user(&prompt)], "handoff-002"), Ok(false));
    prepared.id = "../forged -->".into();
    assert_eq!(build_handoff_prompt(&prepared, "x"), Err("La transferencia necesita un identificador válido.".into()));
}

#[test]
fn a_task_has_a_size() {
    let source: HandoffSource = serde_json::from_value(cases("contexts")[0]["source"].clone()).unwrap();
    assert_eq!(planning_context("  Mejora el buscador ", &source, 7).unwrap().content, "# Solicitud del usuario\n\nMejora el buscador");
    assert!(planning_context(" \n", &source, 7).is_err() && planning_context(&"hola ".repeat(5_000), &source, 7).is_err());
}
