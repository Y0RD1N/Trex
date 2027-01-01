//! Lo que se le escribe al servidor y lo que se lee de sus opciones.
use serde_json::{json, Value};

use crate::antigravity::items::acp_output_text;
use crate::antigravity::protocol::{acp_configs, acp_mcp_server, acp_models, acp_modes, acp_prompt, same_acp_cwd};
use crate::chat::OutgoingImage;
use crate::launch::browser::BrowserConfig;

fn image(data: &str) -> OutgoingImage { OutgoingImage { media_type: "image/png".into(), data: data.into() } }

#[test]
fn images_remain_real_blocks_with_explicit_capability_and_format_validation() {
    let prompt = acp_prompt("[Imagen 1]", &[image("aGVsbG8=")], true).unwrap();
    assert_eq!(prompt, [json!({ "type": "text", "text": "[Imagen 1]" }), json!({ "type": "image", "mimeType": "image/png", "data": "aGVsbG8=" })]);
    assert!(acp_prompt("", &[image("aGVsbG8=")], false).unwrap_err().contains("no admite imágenes"));
    assert!(acp_prompt("", &[image("not base64")], true).unwrap_err().contains("formato"));
    assert_eq!(acp_prompt("Solo texto", &[], false).unwrap(), [json!({ "type": "text", "text": "Solo texto" })]);
}

#[test]
fn a_tool_server_keeps_its_token_out_of_the_command_line() {
    let config = BrowserConfig { command: "C:/Program Files/Trex/trex.exe".into(), args: vec!["--trex-desktop-mcp".into(), "full".into()] };
    assert_eq!(acp_mcp_server("trex_desktop", &config, &[]).unwrap()["env"], json!([]));
    let server = acp_mcp_server("trex_chrome", &config, &[("TREX_CHROME_TOKEN", "secreto")]).unwrap();
    assert_eq!(server, json!({ "name": "trex_chrome", "command": config.command, "args": config.args, "env": [{ "name": "TREX_CHROME_TOKEN", "value": "secreto" }] }));
    assert!(acp_mcp_server("Trex", &config, &[]).is_err() && acp_mcp_server("trex", &BrowserConfig { command: String::new(), args: vec![] }, &[]).is_err());
}

#[test]
fn history_paths_respect_windows_normalization_and_linux_case_sensitivity() {
    assert!(same_acp_cwd("D:/Projects/Trex/", r"d:\projects\trex"));
    assert!(!same_acp_cwd("/work/Trex", "/work/trex"));
    assert!(same_acp_cwd("/work/trex/", "/work/trex"));
}

#[test]
fn tool_outputs_never_dump_image_bytes_into_the_transcript() {
    let blocks = json!({ "content": [{ "type": "text", "text": "Screenshot captured" }, { "type": "image", "mimeType": "image/png", "data": "BASE64_IMAGE_PAYLOAD" }] });
    let output = acp_output_text(&blocks).unwrap();
    assert!(output.contains("Screenshot captured") && !output.contains("BASE64_IMAGE_PAYLOAD"));
    let nested = acp_output_text(&json!({ "shot": { "type": "image", "mimeType": "image/png", "data": "BASE64_IMAGE_PAYLOAD" } })).unwrap();
    assert!(nested.contains("image/png") && !nested.contains("BASE64_IMAGE_PAYLOAD"));
    assert_eq!(acp_output_text(&Value::Null), None);
}

#[test]
fn model_and_effort_selectors_use_advertised_ids_and_omit_unverified_planning_modes() {
    let configs = acp_configs(&json!([
        { "id": "model", "type": "select", "category": "model", "currentValue": "model-A", "options": [{ "group": "g", "options": [{ "value": "model-A", "name": "Account model" }] }] },
        { "id": "effort", "type": "select", "currentValue": "high", "options": [{ "value": "high", "name": "High" }, { "value": "imaginary", "name": "Fake" }] },
    ]));
    let models: Vec<_> = acp_models(&configs, &Value::Null).into_iter().map(|model| (model.value, model.efforts)).collect();
    assert_eq!(models, [("model-A".to_string(), vec!["high".to_string()])]);
    let modes = acp_modes(&json!({ "availableModes": [{ "id": "ask", "name": "Ask" }, { "id": "plan", "name": "Plan" }] }));
    assert_eq!(modes.iter().map(|mode| mode.value.as_str()).collect::<Vec<_>>(), ["ask"]);
}
