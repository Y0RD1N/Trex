//! Contenido de las herramientas: resultados, diffs, tareas y preguntas.
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::state::{ChangeStats, ChatItem, Decision, DiffKind, DiffLine, PermissionItem, QuestionChoice};
use crate::json::{list, record, text, Fields, Json};
use crate::text::{clip, split_lines, trim, OUTPUT_LIMIT, SPACE};

/// Texto de un resultado de herramienta (cadena o lista de bloques).
pub fn result_text(content: &Value) -> String { result_text_up_to(content, OUTPUT_LIMIT) }

pub fn result_text_up_to(content: &Value, limit: usize) -> String {
    if let Some(value) = content.as_str() { return clip(value, limit); }
    let parts: Vec<&str> = list(content).iter().map(|part| match part.text("type") {
        "text" => part.text("text"),
        "image" => "[imagen]",
        _ => "",
    }).filter(|part| !part.is_empty()).collect();
    clip(&parts.join("\n"), limit)
}

fn limit_lines(mut lines: Vec<DiffLine>, max: usize) -> Vec<DiffLine> {
    if lines.len() > max {
        let rest = lines.len() - max;
        lines.truncate(max);
        lines.push(DiffLine::new(DiffKind::Gap, format!("… {rest} líneas más")));
    }
    lines
}

/// Vista previa de una edición antes de tener el parche (permisos, historial).
pub fn input_diff(name: &str, input: &Json) -> Option<Vec<DiffLine>> { input_diff_up_to(name, input, 400) }

/// Lo mismo entero, para contar lo que cambió.
pub fn input_diff_whole(name: &str, input: &Json) -> Option<Vec<DiffLine>> { input_diff_up_to(name, input, usize::MAX) }

fn input_diff_up_to(name: &str, input: &Json, max: usize) -> Option<Vec<DiffLine>> {
    let mut lines = Vec::new();
    if name == "TrexPatch" {
        for file in input.list("files").iter().filter_map(record) {
            lines.push(DiffLine::new(DiffKind::Gap, file.text("file_path")));
            lines.extend(input_diff_up_to("Edit", file, max).unwrap_or_default());
        }
        return (!lines.is_empty()).then(|| limit_lines(lines, max));
    }
    let edits: Vec<&Json> = match name {
        "MultiEdit" => input.list("edits").iter().filter_map(record).collect(),
        "Edit" => vec![input],
        _ => Vec::new(),
    };
    for (index, edit) in edits.into_iter().enumerate() {
        if index > 0 { lines.push(DiffLine::new(DiffKind::Gap, "…")); }
        lines.extend(split_lines(edit.text("old_string")).into_iter().map(|line| DiffLine::new(DiffKind::Del, line)));
        lines.extend(split_lines(edit.text("new_string")).into_iter().map(|line| DiffLine::new(DiffKind::Add, line)));
    }
    if name == "Write" {
        if let Some(content) = input.field("content").as_str() { lines.extend(split_lines(content).into_iter().map(|line| DiffLine::new(DiffKind::Add, line))); }
    }
    (!lines.is_empty()).then(|| limit_lines(lines, max))
}

/// Diff unificado (`@@ … @@`) en líneas. Sin cabeceras de bloque es el contenido entero de un archivo
/// nuevo o eliminado, según `whole`.
pub fn unified_diff_lines(diff: &str, whole: DiffKind) -> Option<Vec<DiffLine>> { unified_diff_lines_up_to(diff, whole, 2000) }

pub fn unified_diff_lines_up_to(diff: &str, whole: DiffKind, max: usize) -> Option<Vec<DiffLine>> {
    if trim(diff).is_empty() { return None; }
    let raw = split_lines(diff);
    if !raw.iter().any(|line| line.starts_with("@@")) {
        return Some(limit_lines(raw.into_iter().map(|line| DiffLine::new(whole, line)).collect(), max));
    }
    let (mut lines, mut in_hunk, mut hunks) = (Vec::new(), false, 0);
    for line in raw {
        if line.starts_with("diff --git") { in_hunk = false; continue; }
        if line.starts_with("@@") {
            if hunks > 0 { lines.push(DiffLine::new(DiffKind::Gap, "…")); }
            (in_hunk, hunks) = (true, hunks + 1);
            continue;
        }
        if !in_hunk || line.starts_with('\\') { continue; }
        lines.push(match line.chars().next() {
            Some('+') => DiffLine::new(DiffKind::Add, &line[1..]),
            Some('-') => DiffLine::new(DiffKind::Del, &line[1..]),
            Some(first) => DiffLine::new(DiffKind::Ctx, &line[first.len_utf8()..]),
            None => DiffLine::new(DiffKind::Ctx, ""),
        });
    }
    (!lines.is_empty()).then(|| limit_lines(lines, max))
}

pub fn diff_stats(lines: Option<&[DiffLine]>) -> ChangeStats {
    let count = |kind| lines.unwrap_or(&[]).iter().filter(|line| line.kind == kind).count();
    ChangeStats { added: count(DiffKind::Add), removed: count(DiffKind::Del) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus { Pending, InProgress, Completed }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    pub content: String,
    pub status: TodoStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_form: Option<String>,
}

pub fn todo_items(input: &Json) -> Vec<TodoItem> {
    input.list("todos").iter().filter_map(record).filter(|todo| todo.field("content").is_string()).map(|todo| TodoItem {
        content: todo.text("content").to_string(),
        status: match todo.text("status") { "completed" => TodoStatus::Completed, "in_progress" => TodoStatus::InProgress, _ => TodoStatus::Pending },
        active_form: todo.field("activeForm").as_str().map(str::to_string),
    }).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    /// Etiqueta tal como la escribió el asistente: es lo que se le responde.
    pub label: String,
    /// Etiqueta para mostrar, sin la marca de recomendada.
    pub title: String,
    pub description: String,
    /// Contenido para comparar opciones (Claude Code): código, un boceto…
    pub preview: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuestionKind { Choice, Text, Number }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NumberRange {
    #[serde(with = "crate::json::number::option")]
    pub min: Option<f64>,
    #[serde(with = "crate::json::number::option")]
    pub max: Option<f64>,
    #[serde(with = "crate::json::number::option")]
    pub step: Option<f64>,
    #[serde(with = "crate::json::number::option")]
    pub initial: Option<f64>,
    pub unit: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    pub question: String,
    pub header: String,
    /// «choice» elige entre opciones; «text» y «number» piden un valor.
    pub kind: QuestionKind,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    /// Línea de ayuda bajo la pregunta.
    pub description: String,
    pub placeholder: String,
    /// Admite una respuesta propia además de las opciones.
    pub other: bool,
    /// La respuesta no debe verse (una contraseña que pide Codex).
    pub secret: bool,
    pub number: Option<NumberRange>,
}

/// Marca con la que el asistente señala la opción que recomienda.
static RECOMMENDED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i){SPACE}*\((recommended|recomendad[oa])\){SPACE}*$")).expect("expresión fija"));

/// Preguntas de AskUserQuestion (Claude Code) o de request_user_input (Codex). Codex marca si admite
/// otra respuesta (`isOther`) y si es secreta (`isSecret`).
pub fn questions_of(input: &Json) -> Vec<Question> {
    input.list("questions").iter().filter_map(record).filter(|question| question.field("question").is_string()).enumerate().map(|(index, question)| {
        let options: Vec<QuestionOption> = question.list("options").iter().filter_map(record).filter(|option| option.field("label").is_string()).map(|option| {
            let label = option.text("label");
            let title = RECOMMENDED.replace(label, "");
            QuestionOption { label: label.to_string(), title: if title.is_empty() { label.to_string() } else { title.into_owned() },
                description: option.text("description").to_string(), preview: option.text("preview").to_string(), recommended: RECOMMENDED.is_match(label) }
        }).collect();
        let kind = match question.text("kind") {
            "text" => QuestionKind::Text,
            "number" => QuestionKind::Number,
            _ if options.is_empty() => QuestionKind::Text,
            _ => QuestionKind::Choice,
        };
        let choice = kind == QuestionKind::Choice;
        let id = question.text("id");
        Question {
            id: if id.is_empty() { index.to_string() } else { id.to_string() },
            question: question.text("question").to_string(),
            header: question.text("header").to_string(),
            kind,
            options: if choice { options } else { Vec::new() },
            multi_select: choice && question.flag("multiSelect"),
            description: question.text("description").to_string(),
            placeholder: question.text("placeholder").to_string(),
            other: !choice || question.field("isOther") != &Value::Bool(false),
            secret: question.flag("isSecret"),
            number: (kind == QuestionKind::Number).then(|| NumberRange { min: question.number("min"), max: question.number("max"), step: question.number("step"),
                initial: question.number("defaultValue"), unit: question.text("unit").to_string() }),
        }
    }).collect()
}

/// Encabezado opcional sobre las preguntas («Antes de preparar la presentación»).
pub fn questions_title(input: &Json) -> &str { input.text("title") }

/// Respuesta elegida en una pregunta: opciones marcadas y texto libre.
pub fn choice_answers(choice: &QuestionChoice) -> Vec<String> {
    choice.selected.iter().map(String::as_str).chain([trim(&choice.other)]).filter(|answer| !answer.is_empty()).map(str::to_string).collect()
}

/// Respuestas que ya conoce el hilo: pregunta → respuesta, en el orden en que llegaron.
pub fn answers_of(input: &Json) -> Vec<(String, String)> {
    input.record("answers").into_iter().flatten().filter_map(|(question, answer)| {
        let value = match answer.as_array() {
            Some(parts) => parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            None => text(answer).to_string(),
        };
        (!value.is_empty()).then(|| (question.clone(), value))
    }).collect()
}

// --- Permisos -------------------------------------------------------------------

/// Modos en los que se permite todo: Claude Code sin permisos y Codex con acceso total.
pub fn allows_all(mode: Option<&str>) -> bool { matches!(mode, Some("bypassPermissions" | "full")) }

/// Preguntas y planes esperan una respuesta, no un permiso: nunca se aceptan solos.
pub fn needs_answer(tool_name: &str) -> bool { matches!(tool_name, "AskUserQuestion" | "ExitPlanMode") }

pub fn pending_permissions(items: &[ChatItem]) -> impl Iterator<Item = &PermissionItem> {
    items.iter().filter_map(ChatItem::as_permission).filter(|item| item.state == Decision::Pending)
}

/// Permisos pendientes que se aceptan solos al pasar a un modo que lo permite todo.
pub fn auto_allowed(items: &[ChatItem]) -> Vec<PermissionItem> {
    pending_permissions(items).filter(|item| !needs_answer(&item.tool_name)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> Json { value.as_object().cloned().unwrap_or_default() }

    /// Las líneas como en un parche: `+`, `-`, espacio o `~` para un salto.
    fn drawn(lines: Option<Vec<DiffLine>>) -> Vec<String> {
        let mark = |kind| match kind { DiffKind::Add => '+', DiffKind::Del => '-', DiffKind::Ctx => ' ', DiffKind::Gap => '~' };
        lines.unwrap_or_default().iter().map(|line| format!("{}{}", mark(line.kind), line.text)).collect()
    }

    #[test]
    fn a_result_is_the_text_of_its_blocks() {
        assert_eq!(result_text(&json!("hola")), "hola");
        assert_eq!(result_text(&json!([{ "type": "text", "text": "uno" }, { "type": "image" }, { "type": "text" }, null, { "type": "otro", "text": "no" }, { "type": "text", "text": "dos" }])), "uno\n[imagen]\ndos");
        assert_eq!(result_text(&Value::Null), "");
        assert_eq!(result_text_up_to(&json!("abcdef"), 3), "abc…");
    }

    #[test]
    fn an_edit_is_previewed_before_its_patch_arrives() {
        assert_eq!(drawn(input_diff("Write", &object(json!({ "content": "a\nb\n" })))), ["+a", "+b"]);
        assert_eq!(drawn(input_diff("Edit", &object(json!({ "old_string": "dos", "new_string": "2" })))), ["-dos", "+2"]);
        assert_eq!(drawn(input_diff("MultiEdit", &object(json!({ "edits": [{ "old_string": "a", "new_string": "b" }, null, { "old_string": "c", "new_string": "d" }] })))), ["-a", "+b", "~…", "-c", "+d"]);
        let patch = json!({ "files": [{ "file_path": "src/a.ts", "old_string": "old", "new_string": "new" }, "raro", { "file_path": "src/b.ts", "new_string": "created" }] });
        assert_eq!(drawn(input_diff("TrexPatch", &object(patch))), ["~src/a.ts", "-old", "+new", "~src/b.ts", "-", "+created"]);
        assert_eq!(input_diff("Bash", &object(json!({ "command": "ls" }))), None);
        let long = drawn(input_diff("Write", &object(json!({ "content": "a\n".repeat(500) }))));
        assert_eq!((long.len(), long[400].as_str()), (401, "~… 100 líneas más"));
    }

    #[test]
    fn a_unified_diff_keeps_only_its_lines() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n linea uno\n-linea dos\n+línea dos\n\\ No newline at end of file\n@@ -9 +9 @@\n\n";
        let lines = unified_diff_lines(diff, DiffKind::Add);
        assert_eq!(diff_stats(lines.as_deref()), ChangeStats { added: 1, removed: 1 });
        assert_eq!(drawn(lines), [" linea uno", "-linea dos", "+línea dos", "~…", " "]);
        assert_eq!(drawn(unified_diff_lines("adiós\n", DiffKind::Del)), ["-adiós"]);
        assert_eq!(unified_diff_lines(" \n\u{feff}", DiffKind::Add), None);
        assert_eq!(drawn(unified_diff_lines_up_to("a\nb\nc", DiffKind::Add, 1)), ["+a", "~… 2 líneas más"]);
        assert_eq!(diff_stats(None), ChangeStats { added: 0, removed: 0 });
    }

    #[test]
    fn tasks_with_an_unknown_status_are_pending() {
        let todos = todo_items(&object(json!({ "todos": [{ "content": "a", "status": "in_progress", "activeForm": "Haciendo a" }, { "content": "b", "status": "raro" }, { "nope": 1 }] })));
        assert_eq!(serde_json::to_value(todos).unwrap(), json!([{ "content": "a", "status": "in_progress", "activeForm": "Haciendo a" }, { "content": "b", "status": "pending" }]));
    }

    #[test]
    fn questions_bring_their_options_kind_and_limits() {
        let input = object(json!({ "title": "Antes de la presentación", "questions": [
            { "question": "¿Qué color prefieres?", "header": "Color", "multiSelect": false, "options": [{ "label": "Rojo", "description": "Cálido" }, { "label": "Azul" }] },
            { "nope": true },
            { "question": "¿Qué tests?", "multiSelect": true, "options": [{ "label": "Unitarios" }, { "label": "E2E" }] },
            { "question": "¿Cuántas diapositivas?", "header": "Tamaño", "kind": "number", "min": 5, "max": 30, "step": 5, "defaultValue": 10, "unit": "diapositivas" },
            { "question": "¿Algo más?", "kind": "text", "placeholder": "Opcional", "description": "Cuéntame lo que quieras", "options": [{ "label": "sobra" }] },
            { "question": "¿Qué diseño?", "options": [{ "label": "Oscuro (Recommended)", "preview": "###" }, { "label": "Claro\u{a0}(recomendado) " }, { "label": "(recommended)" }] },
        ] }));
        assert_eq!(questions_title(&input), "Antes de la presentación");
        let [color, tests, count, extra, layout] = <[Question; 5]>::try_from(questions_of(&input)).unwrap();
        assert_eq!(serde_json::to_value(&color).unwrap(), json!({ "id": "0", "question": "¿Qué color prefieres?", "header": "Color", "kind": "choice", "options": [
            { "label": "Rojo", "title": "Rojo", "description": "Cálido", "preview": "", "recommended": false }, { "label": "Azul", "title": "Azul", "description": "", "preview": "", "recommended": false }],
            "multiSelect": false, "description": "", "placeholder": "", "other": true, "secret": false, "number": null }));
        assert_eq!((tests.id.as_str(), tests.multi_select), ("1", true));
        assert_eq!(serde_json::to_value(&count.number).unwrap(), json!({ "min": 5, "max": 30, "step": 5, "initial": 10, "unit": "diapositivas" }));
        assert_eq!((extra.kind, extra.placeholder.as_str(), extra.description.as_str(), extra.options.len()), (QuestionKind::Text, "Opcional", "Cuéntame lo que quieras", 0));
        assert_eq!(layout.options.iter().map(|option| (option.title.as_str(), option.recommended)).collect::<Vec<_>>(), [("Oscuro", true), ("Claro", true), ("(recommended)", true)]);
    }

    #[test]
    fn codex_says_if_a_question_is_open_or_secret() {
        let input = object(json!({ "questions": [{ "id": "token", "question": "¿Cuál es tu token?", "isOther": false, "isSecret": true, "options": null },
            { "id": "env", "question": "¿Dónde despliego?", "isOther": false, "isSecret": false, "options": [{ "label": "Staging" }] }] }));
        let read: Vec<_> = questions_of(&input).into_iter().map(|question| (question.id, question.kind, question.secret, question.other)).collect();
        assert_eq!(read, [("token".into(), QuestionKind::Text, true, true), ("env".into(), QuestionKind::Choice, false, false)], "sin opciones se responde escribiendo");
    }

    #[test]
    fn answers_are_what_was_marked_and_what_was_written() {
        let choice = |selected: &[&str], other: &str| QuestionChoice { question: "¿?".into(), selected: selected.iter().map(|label| label.to_string()).collect(), other: other.into() };
        assert_eq!(choice_answers(&choice(&["Unitarios", "E2E"], "  y de tipos ")), ["Unitarios", "E2E", "y de tipos"]);
        assert!(choice_answers(&choice(&[""], "\u{feff}")).is_empty());
        let input = object(json!({ "answers": { "z": "Azul", "a": ["uno", 2, "tres"], "vacía": "", "número": 3 } }));
        assert_eq!(answers_of(&input), [("z".to_string(), "Azul".to_string()), ("a".into(), "uno, tres".into())]);
        assert!(answers_of(&Json::new()).is_empty());
    }

    #[test]
    fn only_real_permissions_are_accepted_on_their_own() {
        let permission = |id: &str, tool_name: &str, state| ChatItem::Permission(PermissionItem { id: id.into(), tool_name: tool_name.into(), tool_use_id: None, input: Json::new(),
            description: String::new(), suggestions: vec![], state, patch: None, request: None });
        let items = [permission("a", "Bash", Decision::Pending), permission("b", "AskUserQuestion", Decision::Pending), permission("c", "ExitPlanMode", Decision::Pending),
            permission("d", "Edit", Decision::Allowed)];
        assert_eq!(auto_allowed(&items).iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert_eq!(pending_permissions(&items).count(), 3);
        assert_eq!([Some("bypassPermissions"), Some("full"), Some("acceptEdits"), Some("auto"), None].map(allows_all), [true, true, false, false, false]);
    }
}
