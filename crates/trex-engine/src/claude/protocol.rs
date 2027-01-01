//! Protocolo de Claude Code en modo chat (`claude -p` con stream-json). De `src/claudeChat.ts`.
//!
//! El CLI se ejecuta sin terminal: recibe un JSON por línea y contesta con eventos JSON, uno por línea. Aquí
//! están las opciones con las que se lanza, las líneas que se le mandan y la lectura de sus catálogos. Lo que
//! va contando de la conversación se aplica al estado en `reducer`, y cada mensaje, en `items`.
use serde_json::{json, Value};

use crate::chat::questions::question_instructions;
use crate::chat::references::{image_reference, FILE_SHARING_INSTRUCTIONS};
use crate::chat::tasks::task_instructions;
use crate::chat::{choice_answers, ContextPart, ContextUsage, DiffKind, DiffLine, FastSpeed, ModelInfo, OutgoingImage, QuestionChoice};
use crate::coordination::PEER_INSTRUCTIONS;
use crate::json::{list, record, text, Fields, Json};
use crate::launch::integrations::{integration_instructions, IntegrationContext};
use crate::launch::memory::{claude_memory_instructions, claude_memory_settings, SessionMemory};
use crate::queue::{InboxPart, INBOX_INSTRUCTIONS};
use crate::session::Provider;
use crate::text::{is_space, one_line};

/// Modos de permisos que conoce el CLI.
pub const PERMISSION_MODES: [&str; 7] = ["default", "acceptEdits", "plan", "bypassPermissions", "dontAsk", "auto", "manual"];

// --- Lanzamiento --------------------------------------------------------------

/// El perfil lleva alguna de estas opciones, suelta o con su valor pegado (`--model=opus`).
pub(super) fn has_option(profile_args: Option<&str>, names: &[&str]) -> bool {
    profile_args.unwrap_or("").split(is_space).any(|word| names.contains(&word.split('=').next().unwrap_or(word)))
}

/// Un perfil con su propio prompt de sistema conserva la precedencia: entonces no se añade el de Trex.
pub fn claude_appends_instructions(profile_args: Option<&str>) -> bool {
    !has_option(profile_args, &["--system-prompt", "--append-system-prompt", "--system-prompt-file", "--append-system-prompt-file"])
}

/// Lo elegido para esta sesión, que se repite cada vez que se lanza el CLI.
#[derive(Debug, Clone, Default)]
pub struct LaunchChoices<'a> {
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub integrations: IntegrationContext,
    /// La política de un papel de solo lectura en un equipo.
    pub role_policy: Option<&'a str>,
    pub memory: Option<&'a SessionMemory>,
    pub shell: Option<&'a str>,
}

/// Opciones que convierten el CLI en un proceso de chat por stdin y stdout.
pub fn claude_chat_flags(profile_args: Option<&str>, conversation_id: Option<&str>, choices: &LaunchChoices) -> Vec<String> {
    let has = |names: &[&str]| has_option(profile_args, names);
    let filled = |value: Option<&str>| value.filter(|value| !value.is_empty()).map(str::to_string);
    // Los permisos y las preguntas con opciones llegan como peticiones que responde el chat.
    let mut flags: Vec<String> = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages",
        "--permission-prompt-tool", "stdio"].map(str::to_string).into();
    // «Permitir todo» solo se puede elegir en mitad de la sesión si el CLI arrancó con esta opción.
    let restricted = has(&["--restricted"]);
    let allowed = has(&["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"]);
    if !restricted && !allowed { flags.push("--allow-dangerously-skip-permissions".into()); }
    let mut set = |name: &str, value: String| flags.extend([name.to_string(), value]);
    if claude_appends_instructions(profile_args) {
        // Un papel de solo lectura acaba con su informe y no pidiendo salir del modo plan, que Trex rechaza: su
        // política va en el prompt y se retira ExitPlanMode. El modo plan y sus comprobaciones siguen igual.
        let role_policy = choices.role_policy.map(|policy| one_line(policy).replace('"', "'")).unwrap_or_default();
        let reports = !role_policy.is_empty();
        // Van una sola vez: el servidor MCP de Trex solo repite una línea.
        let prompt = [FILE_SHARING_INSTRUCTIONS.to_string(), question_instructions(Provider::Claude), INBOX_INSTRUCTIONS.to_string(),
            task_instructions(Provider::Claude), PEER_INSTRUCTIONS.to_string(), integration_instructions(Provider::Claude, &choices.integrations),
            role_policy, claude_memory_instructions(choices.memory)];
        set("--append-system-prompt", prompt.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" "));
        if reports { set("--disallowedTools", "ExitPlanMode".into()); }
    }
    // La memoria automática del proyecto es la carpeta que comparten los demás asistentes, salvo que el perfil
    // ya traiga sus propios ajustes.
    let settings = claude_memory_settings(choices.memory, choices.shell).filter(|_| !has(&["--settings"]));
    if let Some(settings) = settings { set("--settings", settings); }
    let chooses_conversation = has(&["--resume", "-r", "--continue", "-c", "--session-id"]);
    if let Some(id) = filled(conversation_id).filter(|_| !chooses_conversation) { set("--resume", id); }
    if let Some(model) = filled(choices.model) { set("--model", model); }
    if let Some(effort) = filled(choices.effort) { set("--effort", effort); }
    let chooses_mode = has(&["--permission-mode", "--dangerously-skip-permissions"]);
    let mode = choices.mode.filter(|mode| *mode != "manual" && PERMISSION_MODES.contains(mode) && !(restricted && *mode == "bypassPermissions"));
    if let Some(mode) = mode.filter(|_| !chooses_mode) { set("--permission-mode", mode.to_string()); }
    flags
}

// --- Mensajes hacia el CLI ----------------------------------------------------

fn image_block(image: &OutgoingImage) -> Value {
    json!({ "type": "image", "source": { "type": "base64", "media_type": image.media_type, "data": image.data } })
}

fn user_line(content: Value, uuid: Option<&str>) -> String {
    let mut line = json!({ "type": "user", "message": { "role": "user", "content": content } });
    if let Some(uuid) = uuid.filter(|uuid| !uuid.is_empty()) { line["uuid"] = json!(uuid); }
    line.to_string()
}

pub fn user_message_line(text: &str, images: &[OutgoingImage], uuid: Option<&str>) -> String {
    if images.is_empty() { return user_line(json!(text), uuid); }
    let mut content: Vec<Value> = images.iter().enumerate()
        .flat_map(|(index, image)| [json!({ "type": "text", "text": image_reference(index) }), image_block(image)]).collect();
    if !text.is_empty() { content.push(json!({ "type": "text", "text": text })); }
    user_line(Value::Array(content), uuid)
}

/// Mensajes de la cola entregados como un solo turno, cada imagen junto a su mensaje.
pub fn inbox_delivery_line(parts: &[InboxPart], uuid: Option<&str>) -> String {
    let content = parts.iter().map(|part| match part {
        InboxPart::Text { text } => json!({ "type": "text", "text": text }),
        InboxPart::Image { image } => image_block(image),
    });
    user_line(content.collect(), uuid)
}

pub fn control_line(request_id: &str, request: &Value) -> String {
    crate::json::stringify(&json!({ "type": "control_request", "request_id": request_id, "request": request }))
}

/// Respuesta a una petición del CLI.
pub fn control_success_line(request_id: &str, response: &Value) -> String {
    crate::json::stringify(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } }))
}

pub fn control_error_line(request_id: &str, error: &str) -> String {
    json!({ "type": "control_response", "response": { "subtype": "error", "request_id": request_id, "error": error } }).to_string()
}

pub fn permission_line(request_id: &str, allowed: bool, input: &Json, remember: &[Value]) -> String {
    if !allowed { return control_success_line(request_id, &json!({ "behavior": "deny", "message": "El usuario denegó este permiso." })); }
    let mut response = json!({ "behavior": "allow", "updatedInput": input });
    if !remember.is_empty() { response["updatedPermissions"] = json!(remember); }
    control_success_line(request_id, &response)
}

/// Respuestas en el formato que espera el CLI: pregunta → texto elegido. Sin respuestas, Claude sabe que la
/// persona no quiso contestar y sigue a su criterio.
pub fn answered_input(input: &Json, choices: &[QuestionChoice]) -> Json {
    let answers: Json = choices.iter().map(|choice| (choice.question.clone(), choice_answers(choice).join(", ")))
        .filter(|(_, value)| !value.is_empty()).map(|(question, value)| (question, json!(value))).collect();
    let mut input = input.clone();
    input.insert("answers".into(), Value::Object(answers));
    input
}

// --- Lectura de sus datos -----------------------------------------------------

/// Diff legible a partir del parche que devuelven Edit y Write.
pub fn patch_lines(patch: &Value) -> Option<Vec<DiffLine>> {
    let hunks = list(patch);
    if hunks.is_empty() { return None; }
    let mut lines = Vec::new();
    for (index, hunk) in hunks.iter().enumerate() {
        if index > 0 { lines.push(DiffLine::new(DiffKind::Gap, "…")); }
        for line in hunk.list("lines") {
            let mut rest = text(line).chars();
            let kind = match rest.next() { Some('+') => DiffKind::Add, Some('-') => DiffKind::Del, _ => DiffKind::Ctx };
            lines.push(DiffLine::new(kind, rest.as_str()));
        }
    }
    Some(lines)
}

/// Nombres de las partes del contexto que mide Claude Code.
fn context_part(name: &str) -> &str {
    match name {
        "System prompt" => "Instrucciones del sistema",
        "System tools" => "Herramientas",
        "MCP tools" => "Herramientas MCP",
        "MCP server instructions" => "Instrucciones de MCP",
        "Custom agents" => "Subagentes",
        "Memory files" => "Memoria (CLAUDE.md)",
        other => other,
    }
}

/// Qué es cada parte. Los CLI anteriores no lo decían.
fn context_kind(entry: &Json) -> &str {
    match (entry.text("kind"), entry.text("name")) {
        ("", _) if entry.flag("isDeferred") => "deferred",
        ("", "Free space") => "free",
        ("", "Autocompact buffer") => "buffer",
        ("", _) => "used",
        (kind, _) => kind,
    }
}

/// Uso del contexto según `get_context_usage`. Los mensajes no se guardan: son lo que falta hasta `used`.
pub fn parse_context_usage(raw: &Value) -> Option<ContextUsage> {
    let positive = |value: &dyn Fields, key: &str| value.number(key).filter(|tokens| *tokens > 0.0).map(|tokens| tokens as u64);
    let parts: Vec<(&Json, u64)> = raw.list("categories").iter().filter_map(record).filter_map(|entry| Some((entry, positive(entry, "tokens")?))).collect();
    Some(ContextUsage {
        used: raw.number("totalTokens")? as u64,
        window: positive(raw, "maxTokens"),
        parts: parts.iter().filter(|(entry, _)| context_kind(entry) == "used" && entry.text("name") != "Messages")
            .map(|(entry, tokens)| ContextPart { name: context_part(entry.text("name")).to_string(), tokens: *tokens }).collect(),
        reserve: parts.iter().find(|(entry, _)| context_kind(entry) == "buffer").map(|(_, tokens)| *tokens),
        ..ContextUsage::default()
    })
}

/// Alias del CLI: van en la lista principal; las versiones concretas, aparte.
const MAIN_MODELS: [&str; 5] = ["default", "fable", "opus", "sonnet", "haiku"];

/// Catálogo de modelos de la respuesta a `initialize`.
pub fn parse_models(raw: &Value) -> Vec<ModelInfo> {
    list(raw).iter().filter(|model| !model.text("value").is_empty()).map(|model| {
        let value = model.text("value");
        let or_value = |key: &str| match model.text(key) { "" => value, own => own }.to_string();
        ModelInfo {
            value: value.to_string(),
            resolved_model: or_value("resolvedModel"),
            display_name: or_value("displayName"),
            description: model.text("description").to_string(),
            efforts: if model.field("supportsEffort") == &Value::Bool(false) { Vec::new() }
                else { model.list("supportedEffortLevels").iter().filter_map(Value::as_str).map(str::to_string).collect() },
            featured: MAIN_MODELS.contains(&value),
            fast: model.flag("supportsFastMode")
                .then(|| FastSpeed { tier: "fast".into(), hint: "Mismo modelo, respuestas más rápidas; se cobra como uso extra.".into() }),
            ..ModelInfo::default()
        }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::memory::{SkillCatalog, SkillEntry, SkillScope, MEMORY_OFF};

    const ID: &str = "550e8400-e29b-41d4-a716-446655440000";
    fn flags(profile_args: &str, choices: LaunchChoices) -> Vec<String> { claude_chat_flags(Some(profile_args), None, &choices) }
    fn prompt(flags: &[String]) -> Option<&str> { flags.iter().position(|flag| flag == "--append-system-prompt").map(|at| flags[at + 1].as_str()) }
    fn has(flags: &[String], name: &str) -> bool { flags.iter().any(|flag| flag == name) }
    fn read(line: &str) -> Value { assert!(!line.contains('\n')); serde_json::from_str(line).unwrap() }
    fn image(kind: &str, data: &str) -> OutgoingImage { OutgoingImage { media_type: format!("image/{kind}"), data: data.into() } }
    fn choice(question: &str, selected: &[&str], other: &str) -> QuestionChoice {
        QuestionChoice { question: question.into(), selected: selected.iter().map(|label| label.to_string()).collect(), other: other.into() }
    }

    #[test]
    fn the_flags_keep_the_cli_on_stdin_and_stdout_and_resume_without_repeating_options() {
        let resumed = claude_chat_flags(Some("--model opus"), Some(ID), &LaunchChoices::default());
        assert_eq!(resumed[..6], ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
        assert!(resumed.join(" ").contains("--permission-prompt-tool stdio"));
        assert_eq!(resumed[resumed.len() - 2..], ["--resume", ID]);
        for own in ["--resume abc", "--continue", "-r=abc", "-c", "--session-id abc"] {
            assert!(!has(&claude_chat_flags(Some(own), Some(ID), &LaunchChoices::default()), "--resume"), "{own}");
        }
        let plain = claude_chat_flags(None, None, &LaunchChoices::default());
        assert!(!has(&plain, "--resume") && !has(&plain, "AskUserQuestion"), "las preguntas con opciones tienen interfaz propia");
        assert!(prompt(&plain).unwrap().contains("attach it"), "sabe adjuntar archivos al chat");
        assert!(prompt(&plain).unwrap().contains(INBOX_INSTRUCTIONS));
        for own in ["--append-system-prompt 'mío'", "--system-prompt-file p.md", "--system-prompt=x"] {
            assert_eq!(prompt(&flags(own, LaunchChoices::default())), None, "no pisa las instrucciones del perfil: {own}");
        }
        assert!(prompt(&flags("--system-prompts x", LaunchChoices::default())).is_some(), "otra opción que empieza igual");
    }

    #[test]
    fn what_was_chosen_in_the_chat_is_repeated_on_every_launch() {
        let chosen = flags("--model sonnet", LaunchChoices { model: Some("fable"), effort: Some("max"), ..LaunchChoices::default() });
        assert_eq!(chosen[chosen.len() - 4..], ["--model", "fable", "--effort", "max"]);
        assert!(!has(&flags("--model sonnet", LaunchChoices::default()), "--model"));
        let mode = |profile_args: &str, mode| {
            let flags = flags(profile_args, LaunchChoices { mode: Some(mode), ..LaunchChoices::default() });
            flags.iter().position(|flag| flag == "--permission-mode").map(|at| flags[at + 1].clone())
        };
        assert_eq!(mode("", "acceptEdits").as_deref(), Some("acceptEdits"));
        assert_eq!(mode("", "bypassPermissions").as_deref(), Some("bypassPermissions"));
        for (profile_args, chosen) in [("--dangerously-skip-permissions", "plan"), ("--permission-mode=default", "plan"), ("", "manual"), ("", "inventado"),
            ("--restricted", "bypassPermissions")] { assert_eq!(mode(profile_args, chosen), None, "{profile_args} {chosen}"); }
    }

    #[test]
    fn everything_can_be_allowed_later_unless_the_profile_restricts_it() {
        let allowed = |profile_args: &str| flags(profile_args, LaunchChoices::default()).iter().filter(|flag| flag.contains("skip-permissions")).cloned().collect::<Vec<_>>();
        assert_eq!(allowed(""), ["--allow-dangerously-skip-permissions"]);
        for own in ["--restricted", "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"] { assert!(allowed(own).is_empty(), "{own}"); }
        assert_eq!(flags("", LaunchChoices::default())[9], "--allow-dangerously-skip-permissions");
    }

    #[test]
    fn a_reading_role_reports_instead_of_leaving_plan_mode() {
        let role = |profile_args: &str, role_policy| flags(profile_args, LaunchChoices { mode: Some("plan"), role_policy, ..LaunchChoices::default() });
        let policy = role("", Some("Say \"done\"\n  then stop."));
        assert!(prompt(&policy).unwrap().contains(" Say 'done' then stop."));
        assert_eq!(policy.iter().position(|flag| flag == "--disallowedTools").map(|at| policy[at + 1].as_str()), Some("ExitPlanMode"));
        for policy in [None, Some(""), Some(" \n ")] { assert!(!has(&role("", policy), "--disallowedTools")); }
        assert!(!has(&role("--system-prompt-file p.md", Some("Solo leer")), "--disallowedTools"));
    }

    #[test]
    fn the_shared_memory_is_the_automatic_memory_of_the_project() {
        let memory = SessionMemory { project_dir: "/datos/memoria".into(), global_brief: "- Responde en español".into(),
            skills: Some(SkillCatalog { automatic: false, entries: vec![SkillEntry { name: "publicar".into(), description: "Cómo se publica".into(), scope: SkillScope::Project, rule: None }] }),
            ..SessionMemory::default() };
        let with = |profile_args: &str, memory| flags(profile_args, LaunchChoices { memory: Some(memory), ..LaunchChoices::default() });
        let shared = with("", &memory);
        assert_eq!(shared.iter().position(|flag| flag == "--settings").map(|at| shared[at + 1].as_str()), Some(r#"{"autoMemoryDirectory":"/datos/memoria"}"#));
        assert!(prompt(&shared).unwrap().contains("- Responde en español") && prompt(&shared).unwrap().contains("project/publicar — Cómo se publica"));
        assert!(!has(&with("--settings ./mis-ajustes.json", &memory), "--settings"), "los ajustes del perfil mandan");
        let off = with("", &MEMORY_OFF);
        assert!(!has(&off, "--settings") && !prompt(&off).unwrap().contains("trex_memory"));
        assert_eq!(off, flags("", LaunchChoices::default()), "sin memoria no cambia nada");
    }

    #[test]
    fn messages_are_single_json_lines_in_the_shape_the_cli_accepts() {
        assert_eq!(user_message_line("hola\nmundo", &[], None), r#"{"type":"user","message":{"role":"user","content":"hola\nmundo"}}"#);
        assert_eq!(user_message_line("a", &[], Some("u1")), r#"{"type":"user","message":{"role":"user","content":"a"},"uuid":"u1"}"#);
        assert_eq!(read(&user_message_line("¿qué ves?", &[image("png", "AAAA")], None))["message"]["content"], json!([
            { "type": "text", "text": "[Imagen 1]" },
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } },
            { "type": "text", "text": "¿qué ves?" },
        ]));
        let only_images = read(&user_message_line("", &[image("jpeg", "BBBB"), image("png", "CCCC")], None));
        assert_eq!(list(&only_images["message"]["content"]).len(), 4, "cada imagen con su etiqueta y sin un texto vacío");
        let parts = [InboxPart::Text { text: "uno".into() }, InboxPart::Image { image: image("png", "AAAA") }, InboxPart::Text { text: "dos".into() }];
        let queued = read(&inbox_delivery_line(&parts, Some("u2")));
        assert_eq!((list(&queued["message"]["content"]).len(), queued["message"]["content"][2]["text"].as_str(), queued.text("uuid")), (3, Some("dos"), "u2"));
        assert_eq!(control_line("r1", &json!({ "subtype": "interrupt" })), r#"{"type":"control_request","request_id":"r1","request":{"subtype":"interrupt"}}"#);
    }

    #[test]
    fn answers_to_the_cli_repeat_its_request() {
        let input = Json::from_iter([("file_path".to_string(), json!("/a"))]);
        let allow = read(&permission_line("p1", true, &input, &[json!({ "type": "setMode", "mode": "acceptEdits" })]));
        assert_eq!(allow["response"], json!({ "subtype": "success", "request_id": "p1",
            "response": { "behavior": "allow", "updatedInput": { "file_path": "/a" }, "updatedPermissions": [{ "type": "setMode", "mode": "acceptEdits" }] } }));
        assert_eq!(permission_line("p1", true, &input, &[]),
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"p1","response":{"behavior":"allow","updatedInput":{"file_path":"/a"}}}}"#);
        assert_eq!(permission_line("p1", false, &Json::new(), &[json!({})]),
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"p1","response":{"behavior":"deny","message":"El usuario denegó este permiso."}}}"#);
        assert_eq!(control_error_line("p1", "no"), r#"{"type":"control_response","response":{"subtype":"error","request_id":"p1","error":"no"}}"#);
    }

    #[test]
    fn questions_are_answered_with_the_text_that_was_chosen() {
        let input = json!({ "questions": [{ "question": "¿Qué color prefieres?" }, { "question": "¿Qué tests?" }] });
        let answered = answered_input(record(&input).unwrap(), &[choice("¿Qué color prefieres?", &["Azul"], ""), choice("¿Qué tests?", &["Unitarios", "E2E"], "  y de tipos ")]);
        assert_eq!(answered["answers"], json!({ "¿Qué color prefieres?": "Azul", "¿Qué tests?": "Unitarios, E2E, y de tipos" }));
        assert_eq!(answered["questions"], input["questions"]);
        // Se responde con la etiqueta original, que es la que reconoce Claude, y lo que se dejó en blanco no va.
        let partial = answered_input(&Json::new(), &[choice("¿Cuántas?", &[], "15"), choice("¿Algo más?", &[], ""), choice("¿Qué diseño?", &["Oscuro (Recommended)"], "")]);
        assert_eq!(partial["answers"], json!({ "¿Cuántas?": "15", "¿Qué diseño?": "Oscuro (Recommended)" }));
        assert_eq!(answered_input(record(&input).unwrap(), &[])["answers"], json!({}), "sin respuestas, Claude sigue a su criterio");
    }

    #[test]
    fn the_catalog_brings_versions_descriptions_and_effort_levels() {
        let models = parse_models(&json!([
            { "value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)", "description": "Opus 5.5 · Best for everyday, complex tasks",
              "supportsEffort": true, "supportedEffortLevels": ["low", "medium", 3, "max"], "supportsFastMode": true },
            { "value": "claude-haiku-4-5-20251001" },
            { "value": "sonnet", "supportsEffort": false, "supportedEffortLevels": ["low"] },
            { "nope": true }, null, { "value": "" },
        ]));
        assert_eq!(models.iter().map(|model| (model.value.as_str(), model.featured)).collect::<Vec<_>>(),
            [("default", true), ("claude-haiku-4-5-20251001", false), ("sonnet", true)]);
        assert_eq!((models[0].resolved_model.as_str(), models[0].efforts.join(" ")), ("claude-opus-5-5", "low medium max".to_string()));
        assert_eq!(models[0].fast.as_ref().map(|fast| fast.tier.as_str()), Some("fast"));
        assert_eq!((models[1].display_name.as_str(), models[1].resolved_model.as_str(), &models[1].fast), ("claude-haiku-4-5-20251001", "claude-haiku-4-5-20251001", &None));
        assert!(models[2].efforts.is_empty());
    }

    #[test]
    fn the_context_measure_keeps_its_fixed_parts() {
        let usage = parse_context_usage(&json!({
            "categories": [
                { "name": "System prompt", "tokens": 3234, "kind": "used" }, { "name": "System tools", "tokens": 8259, "kind": "used" },
                { "name": "MCP tools (deferred)", "tokens": 13586, "isDeferred": true, "kind": "deferred" }, { "name": "Skills", "tokens": 5289, "kind": "used" },
                { "name": "Messages", "tokens": 4553, "kind": "used" }, { "name": "Autocompact buffer", "tokens": 33000, "kind": "buffer" },
                { "name": "Free space", "tokens": 945034, "kind": "free" }, { "name": "Custom agents", "tokens": 0, "kind": "used" },
            ],
            "totalTokens": 21335, "maxTokens": 1000000, "percentage": 2,
        })).unwrap();
        assert_eq!((usage.used, usage.window, usage.reserve, usage.total), (21335, Some(1_000_000), Some(33000), None));
        assert_eq!(usage.parts.iter().map(|part| (part.name.as_str(), part.tokens)).collect::<Vec<_>>(),
            [("Instrucciones del sistema", 3234), ("Herramientas", 8259), ("Skills", 5289)]);
        // Un CLI anterior no dice qué es cada parte.
        let older = parse_context_usage(&json!({ "categories": [{ "name": "MCP tools", "tokens": 5 }, { "name": "Free space", "tokens": 9 },
            { "name": "Autocompact buffer", "tokens": 7 }, { "name": "Otra", "tokens": 2, "isDeferred": true }], "totalTokens": 5, "maxTokens": 0 })).unwrap();
        assert_eq!((older.parts.len(), older.parts[0].name.as_str(), older.reserve, older.window), (1, "Herramientas MCP", Some(7), None));
        assert_eq!(parse_context_usage(&json!({ "error": "x" })), None);
    }
}
