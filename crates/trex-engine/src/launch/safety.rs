//! Restricciones de los chats que solo planifican o leen: el plan lo ejecuta otro. De `src/workflowSafety.ts`.
use std::ops::Range;

use serde_json::{json, Value};

use crate::chat::normalize_model_choice;
use crate::json::{stringify, Fields, Json};
use crate::text::{is_space, trim};

pub const WORKFLOW_PLAN_INSTRUCTIONS: &str = "This is the planning tab of an automated workflow. Only research and produce a plan; do not implement it. The completed plan will be handed automatically to a separate executor. Return the complete final plan inside <trex_plan> and </trex_plan> in your final response; use these markers only when the plan is ready for automatic execution, never for drafts or questions. Do not wait for approval to implement it.";

pub fn assert_claude_planning_mode(mode: Option<&str>) -> Result<(), String> {
    if mode == Some("plan") { Ok(()) } else { Err("Claude no confirmó el modo plan. No se enviarán mensajes desde esta pestaña de planificación.".into()) }
}

// --- Claude -------------------------------------------------------------------

struct Argument { range: Range<usize>, value: String }

/// Separa los argumentos como lo hace `trex-core` al lanzar el asistente, y conserva dónde estaba cada uno para no volver a
/// citarlos. En Windows la barra invertida es parte del texto; en un shell POSIX, un escape.
fn arguments_of(input: &str, windows: bool) -> Result<Vec<Argument>, String> {
    let mut result = Vec::new();
    let mut letters = input.char_indices().peekable();
    while let Some(&(start, first)) = letters.peek() {
        if is_space(first) { letters.next(); continue; }
        let mut value = String::new();
        while let Some((_, letter)) = letters.next_if(|(_, letter)| !is_space(*letter)) {
            match letter {
                '\'' | '"' => loop {
                    let (_, inner) = letters.next().ok_or("Hay una comilla sin cerrar en los argumentos del perfil de planificación.")?;
                    if inner == letter { break; }
                    let escaped = if letter == '"' && inner == '\\' && !windows { letters.next_if(|(_, next)| matches!(next, '"' | '\\')) } else { None };
                    value.push(escaped.map_or(inner, |(_, next)| next));
                },
                '\\' if !windows => value.extend(letters.next().map(|(_, next)| next)),
                _ => value.push(letter),
            }
        }
        result.push(Argument { range: start..letters.peek().map_or(input.len(), |(at, _)| *at), value });
    }
    Ok(result)
}

const PERMISSION_FLAGS: [&str; 3] = ["--permission-mode", "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"];
const CONVERSATION_VALUES: [&str; 5] = ["--resume", "-r", "--session-id", "--resume-session-at", "--resume-drops-turn"];
const CONVERSATION_FLAGS: [&str; 3] = ["--continue", "-c", "--fork-session"];
/// Un texto del sistema o el valor de otra opción puede contener literalmente el nombre de un permiso.
const VALUE_FLAGS: [&str; 22] = [
    "--append-system-prompt", "--append-system-prompt-file", "--system-prompt", "--system-prompt-file",
    "--model", "--effort", "--agent", "--agents", "--settings", "--setting-sources", "--json-schema",
    "--permission-prompt-tool", "--input-format", "--output-format", "--resume", "-r", "--session-id",
    "--resume-session-at", "--resume-drops-turn", "--max-turns", "--max-budget-usd", "--fallback-model",
];

/// El nombre de una opción y su valor, si lo lleva pegado (`--model=opus`).
fn option(value: &str) -> (&str, Option<&str>) { value.split_once('=').map_or((value, None), |(name, value)| (name, Some(value))) }

/// La opción lleva su valor en el argumento siguiente.
fn takes_value(name: &str) -> bool { VALUE_FLAGS.contains(&name) || name == "--mcp-config" }

/// Con qué permisos arranca un perfil mientras nadie elija un modo en el chat.
pub fn claude_profile_permission_mode(profile_args: Option<&str>, windows: bool) -> Result<Option<String>, String> {
    let (mut mode, mut bypass) = (None, false);
    let arguments = arguments_of(profile_args.unwrap_or(""), windows)?;
    let mut rest = arguments.iter().map(|argument| argument.value.as_str());
    while let Some(argument) = rest.next() {
        match option(argument) {
            ("--", _) => break,
            ("--dangerously-skip-permissions", _) => bypass = true,
            ("--permission-mode", value) => mode = value.or_else(|| rest.next()),
            (name, None) if takes_value(name) => { rest.next(); }
            _ => {}
        }
    }
    if bypass { return Ok(Some("bypassPermissions".into())); }
    Ok(mode.filter(|mode| ["default", "acceptEdits", "bypassPermissions", "plan", "dontAsk", "auto"].contains(mode)).map(str::to_string))
}

/// Quita del perfil todos los modos y permisos y deja lo demás tal como estaba escrito, comillas incluidas.
/// `new_conversation` quita también la conversación que elija, e `isolated_tools`, sus servidores de herramientas.
pub fn claude_planning_args(profile_args: Option<&str>, windows: bool, new_conversation: bool, isolated_tools: bool) -> Result<Option<String>, String> {
    let Some(profile_args) = profile_args else { return Ok(None) };
    let (mut kept, mut copied) = (String::new(), 0);
    let mut remove = |range: &Range<usize>| { kept.push_str(&profile_args[copied..range.start]); copied = range.end; };
    let arguments = arguments_of(profile_args, windows)?;
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let (name, value) = option(&argument.value);
        if name == "--" { return Err("El perfil de planificación no admite argumentos después de --.".into()); }
        let tools = isolated_tools && name == "--mcp-config";
        let conversation = new_conversation && (CONVERSATION_VALUES.contains(&name) || CONVERSATION_FLAGS.contains(&name));
        if tools || conversation || PERMISSION_FLAGS.contains(&name) {
            remove(&argument.range);
            if value.is_none() && (tools || name == "--permission-mode" || CONVERSATION_VALUES.contains(&name)) {
                let value = rest.next().filter(|value| !value.value.starts_with("--"));
                remove(&value.ok_or_else(|| format!("Falta el valor de {name} en el perfil de planificación."))?.range);
            }
        } else if value.is_none() && takes_value(name) { rest.next(); }
    }
    kept.push_str(&profile_args[copied..]);
    Ok(Some(trim(&kept).to_string()).filter(|kept| !kept.is_empty()))
}

/// Las opciones de un chat normal (`claude_chat_flags`) sin sus permisos y siempre en modo plan.
pub fn claude_planning_flags(flags: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    let mut rest = flags.iter();
    while let Some(flag) = rest.next() {
        let (name, value) = option(flag);
        if PERMISSION_FLAGS.contains(&name) {
            if name == "--permission-mode" && value.is_none() { rest.next(); }
            continue;
        }
        result.push(flag.clone());
        if VALUE_FLAGS.contains(&name) && value.is_none() { result.extend(rest.next().cloned()); }
    }
    result.extend(["--permission-mode".into(), "plan".into()]);
    result
}

/// Denegar `ExitPlanMode` mantiene el proceso en plan; el texto evita que espere una aprobación humana.
pub fn claude_planning_exit_response(request_id: &str, instruction: Option<&str>) -> String {
    let response = json!({ "behavior": "deny", "message": instruction.unwrap_or(WORKFLOW_PLAN_INSTRUCTIONS) });
    stringify(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } }))
}

// --- Codex --------------------------------------------------------------------

/// Se aplica al final de `thread/start`, `resume` y `fork`, por encima de las opciones del perfil.
pub fn codex_planning_thread(overrides: &Json, policy: Option<&str>) -> Json {
    let policy = policy.unwrap_or(WORKFLOW_PLAN_INSTRUCTIONS);
    let mut config = overrides.record("config").cloned().unwrap_or_default();
    for (key, value) in [("sandbox_mode", json!("read-only")), ("approval_policy", json!("on-request")), ("include_collaboration_mode_instructions", json!(true))] {
        config.insert(key.into(), value);
    }
    let own = overrides.text("developerInstructions");
    let instructions = if own.contains(policy) { own.to_string() } else if own.is_empty() { policy.to_string() } else { format!("{own}\n\n{policy}") };
    let mut thread = overrides.clone();
    for (key, value) in [("sandbox", json!("read-only")), ("approvalPolicy", json!("on-request")), ("config", Value::Object(config)), ("developerInstructions", json!(instructions))] {
        thread.insert(key.into(), value);
    }
    thread
}

/// Una reanudación ya activa puede ignorar lo que se le pide: no se le manda trabajo si no lo confirmó.
pub fn assert_codex_planning_thread(response: &Json) -> Result<(), String> {
    let sandbox = Some(response.field("sandboxPolicy")).filter(|sandbox| !sandbox.is_null()).unwrap_or(response.field("sandbox"));
    let kind = sandbox.as_str().unwrap_or(sandbox.text("type"));
    if matches!(kind, "readOnly" | "read-only") && response.text("approvalPolicy") == "on-request" { return Ok(()); }
    Err("Codex no confirmó sandbox de solo lectura y aprobación on-request para el planificador.".into())
}

/// Planificar exige el sandbox de solo lectura y también el modo de colaboración real, que necesita saber el modelo.
pub fn codex_planning_turn(overrides: &Json, model: Option<&str>, effort: Option<&str>, policy: Option<&str>) -> Result<Json, String> {
    let model = normalize_model_choice(model).ok_or("No se conoce el modelo de Codex para planificar. Selecciona un modelo antes de enviar el mensaje.")?;
    let settings = json!({ "model": model, "reasoning_effort": effort, "developer_instructions": policy });
    let mut turn = overrides.clone();
    for (key, value) in [("model", json!(model)), ("approvalPolicy", json!("on-request")), ("sandboxPolicy", json!({ "type": "readOnly", "networkAccess": false })),
        ("collaborationMode", json!({ "mode": "plan", "settings": settings }))] {
        turn.insert(key.into(), value);
    }
    Ok(turn)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planning(args: &str, windows: bool) -> Option<String> { claude_planning_args(Some(args), windows, false, false).unwrap() }
    fn flags(values: &[&str]) -> Vec<String> { values.iter().map(|value| value.to_string()).collect() }
    fn object(value: Value) -> Json { value.as_object().unwrap().clone() }

    #[test]
    fn planners_lose_every_mode_and_bypass_flag_in_any_order_or_quoting() {
        for args in [
            "--permission-mode bypassPermissions --dangerously-skip-permissions --permission-mode=acceptEdits --allow-dangerously-skip-permissions",
            r#"--dangerously-skip-permissions --permission-mode "plan" "--permission-mode"=default --allow-dangerously-skip-permissions=true"#,
            "'--permission-mode=bypassPermissions' '--dangerously-skip-permissions' '--allow-dangerously-skip-permissions'",
        ] { assert_eq!(planning(args, true), None, "{args}"); }
        let chat = flags(&["-p", "--permission-prompt-tool", "stdio", "--allow-dangerously-skip-permissions", "--resume", "saved", "--permission-mode", "bypassPermissions"]);
        let safe = claude_planning_flags(&chat);
        assert_eq!(safe, ["-p", "--permission-prompt-tool", "stdio", "--resume", "saved", "--permission-mode", "plan"]);
        assert_eq!(claude_planning_flags(&safe), safe);
    }

    #[test]
    fn unrelated_arguments_keep_their_original_quoting() {
        let keep = r#"--model 'claude-opus-5-5' --effort high --add-dir "C:\my work\project" --settings '{"x":"y z"}' --append-system-prompt 'keep --permission-mode bypassPermissions here' --agent """#;
        assert_eq!(planning(&format!("--permission-mode=bypassPermissions {keep} --dangerously-skip-permissions"), true).as_deref(), Some(keep));
        assert_eq!(planning(keep, true).as_deref(), Some(keep));
        assert_eq!((claude_planning_args(None, true, false, false).unwrap(), planning("  ", true)), (None, None));
        assert_eq!(planning(r#"--append-system-prompt "--permission-mode" --permission-mode plan"#, true).as_deref(), Some(r#"--append-system-prompt "--permission-mode""#));
    }

    #[test]
    fn posix_escapes_and_windows_backslashes_are_read_differently() {
        let keep = r#"--append-system-prompt "say \"--permission-mode bypassPermissions\"" --add-dir '/tmp/a b'"#;
        assert_eq!(planning(&format!("{keep} --permission-mode default"), false).as_deref(), Some(keep));
        let windows = r#"--add-dir "C:\one two\three" --model opus"#;
        assert_eq!(planning(&format!("{windows} --permission-mode default"), true).as_deref(), Some(windows));
        assert_eq!(planning(r"--permission\-mode bypassPermissions --model opus", false).as_deref(), Some("--model opus"));
        let values = |input: &str, windows| arguments_of(input, windows).unwrap().into_iter().map(|argument| argument.value).collect::<Vec<_>>();
        assert_eq!(values(r#"a\ b "c\"d\\e\f" 'g\"h' ñ\🦖 \"#, false), ["a b", r#"c"d\e\f"#, r#"g\"h"#, "ñ🦖", ""]);
        assert_eq!(values("a\\ b \"c\\\" d\u{a0}e", true), ["a\\", "b", "c\\", "d", "e"]);
    }

    #[test]
    fn malformed_arguments_fail_instead_of_changing_their_meaning() {
        for (args, reason) in [(r#"--model "unclosed"#, "comilla"), ("--model 'unclosed", "comilla"), ("--permission-mode", "Falta el valor de --permission-mode"),
            ("--permission-mode --model opus", "Falta"), ("-- --dangerously-skip-permissions", "después de --")] {
            assert!(claude_planning_args(Some(args), true, false, false).unwrap_err().contains(reason), "{args}");
        }
        assert!(claude_profile_permission_mode(Some("'x"), true).is_err());
    }

    #[test]
    fn a_new_conversation_also_loses_the_one_the_profile_chose() {
        let keep = r#"--model opus --add-dir 'C:\one two\three' --append-system-prompt 'a "quoted" prompt'"#;
        let args = format!("--resume old --permission-mode acceptEdits {keep} --fork-session --session-id=other --resume-session-at before");
        let resumed = planning(&args, true).unwrap();
        assert!(resumed.starts_with("--resume old ") && resumed.contains("--session-id=other"));
        let fresh = |args: &str| claude_planning_args(Some(args), true, true, false).unwrap();
        assert_eq!((fresh(&args).as_deref(), fresh(keep).as_deref()), (Some(keep), Some(keep)));
        let tools = r#"--mcp-config '{"a":1}' --model opus"#;
        assert_eq!(claude_planning_args(Some(tools), true, false, true).unwrap().as_deref(), Some("--model opus"));
        assert_eq!(planning(tools, true).as_deref(), Some(tools));
        assert_eq!(planning("--mcp-config --dangerously-skip-permissions", true).as_deref(), Some("--mcp-config --dangerously-skip-permissions"), "es el valor de la opción");
    }

    #[test]
    fn a_system_prompt_that_looks_like_a_flag_is_kept() {
        let chat = flags(&["--append-system-prompt", "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions", "--permission-mode", "acceptEdits"]);
        assert_eq!(claude_planning_flags(&chat), ["--append-system-prompt", "--dangerously-skip-permissions", "--permission-mode", "plan"]);
        assert_eq!(claude_planning_flags(&flags(&["--permission-mode=auto", "--model=x", "--settings"])), ["--model=x", "--settings", "--permission-mode", "plan"]);
    }

    #[test]
    fn the_browser_and_the_desktop_know_the_mode_the_profile_starts_with() {
        let mode = |args: &str| claude_profile_permission_mode(Some(args), true).unwrap();
        for (args, expected) in [("--permission-mode plan", Some("plan")), ("--permission-mode=acceptEdits", Some("acceptEdits")), ("--dangerously-skip-permissions", Some("bypassPermissions")),
            ("--permission-mode plan --dangerously-skip-permissions", Some("bypassPermissions")), ("--append-system-prompt '--permission-mode plan'", None),
            ("--append-system-prompt --permission-mode plan", None), ("--permission-mode raro", None), ("--permission-mode", None), ("-- --permission-mode plan", None), ("", None),
            ("--mcp-config --dangerously-skip-permissions --permission-mode auto", Some("auto")), ("--permission-mode plan --permission-mode default", Some("default"))] {
            assert_eq!(mode(args).as_deref(), expected, "{args}");
        }
        assert_eq!(claude_profile_permission_mode(None, false).unwrap(), None);
    }

    #[test]
    fn claude_must_confirm_plan_mode_and_cannot_leave_it() {
        assert!(assert_claude_planning_mode(Some("plan")).is_ok());
        for mode in [None, Some("default"), Some("bypassPermissions")] { assert!(assert_claude_planning_mode(mode).unwrap_err().contains("no confirmó el modo plan")); }
        assert_eq!(claude_planning_exit_response("request-42", Some("Termina.")),
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"request-42","response":{"behavior":"deny","message":"Termina."}}}"#);
        assert!(claude_planning_exit_response("r", None).contains("inside <trex_plan> and </trex_plan> in your final response"));
    }

    #[test]
    fn codex_threads_are_read_only_whatever_the_profile_says() {
        let original = object(json!({ "sandbox": "danger-full-access", "approvalPolicy": "never", "model": "custom-model", "cwd": "D:/project", "developerInstructions": "Existing instructions",
            "config": { "sandbox_mode": "danger-full-access", "mcp_servers": { "inbox": { "command": "reader" } }, "include_collaboration_mode_instructions": false } }));
        let safe = codex_planning_thread(&original, None);
        assert_eq!(json!(safe).to_string(), json!({ "sandbox": "read-only", "approvalPolicy": "on-request", "model": "custom-model", "cwd": "D:/project",
            "developerInstructions": format!("Existing instructions\n\n{WORKFLOW_PLAN_INSTRUCTIONS}"),
            "config": { "sandbox_mode": "read-only", "mcp_servers": { "inbox": { "command": "reader" } }, "include_collaboration_mode_instructions": true, "approval_policy": "on-request" } }).to_string());
        assert_eq!(codex_planning_thread(&safe, None), safe);
        assert_eq!(codex_planning_thread(&object(json!({ "config": [] })), Some("Solo lee.")), object(json!({ "sandbox": "read-only", "approvalPolicy": "on-request",
            "config": { "sandbox_mode": "read-only", "approval_policy": "on-request", "include_collaboration_mode_instructions": true }, "developerInstructions": "Solo lee." })));
        for confirmed in [json!({ "sandbox": { "type": "readOnly" } }), json!({ "sandbox": "read-only" }), json!({ "sandboxPolicy": { "type": "readOnly" }, "sandbox": "workspace-write" })] {
            let mut response = object(confirmed);
            assert!(assert_codex_planning_thread(&response).unwrap_err().contains("no confirmó sandbox"), "falta la aprobación");
            response.insert("approvalPolicy".into(), json!("on-request"));
            assert_eq!(assert_codex_planning_thread(&response), Ok(()));
        }
        for wrong in [json!({}), json!({ "sandbox": { "type": "workspaceWrite" }, "approvalPolicy": "on-request" })] { assert!(assert_codex_planning_thread(&object(wrong)).is_err()); }
    }

    #[test]
    fn codex_planning_turns_keep_the_model_the_effort_and_the_speed() {
        let overrides = object(json!({ "model": "different-default", "effort": "high", "serviceTier": "priority", "sandboxPolicy": { "type": "workspaceWrite" } }));
        assert_eq!(json!(codex_planning_turn(&overrides, Some(" selected-model "), Some("high"), None).unwrap()), json!({ "model": "selected-model", "effort": "high", "serviceTier": "priority",
            "sandboxPolicy": { "type": "readOnly", "networkAccess": false }, "approvalPolicy": "on-request",
            "collaborationMode": { "mode": "plan", "settings": { "model": "selected-model", "reasoning_effort": "high", "developer_instructions": null } } }));
        let long = "m".repeat(257);
        for model in [None, Some(""), Some(" "), Some("two models"), Some("\n"), Some(&*long)] {
            assert!(codex_planning_turn(&Json::new(), model, None, None).unwrap_err().contains("No se conoce el modelo"));
        }
        let own = codex_planning_turn(&Json::new(), Some("m"), None, Some("Solo lee.")).unwrap();
        assert_eq!(own["collaborationMode"]["settings"], json!({ "model": "m", "reasoning_effort": null, "developer_instructions": "Solo lee." }));
    }
}
