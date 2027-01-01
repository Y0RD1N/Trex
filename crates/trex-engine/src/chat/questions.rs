//! Preguntas del asistente. De `src/chatQuestions.ts`.
//!
//! Las que llegan por el protocolo son un permiso más; aquí se recuperan las que el asistente escribe como
//! una lista en Markdown, para que también se contesten eligiendo.
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use super::content::choice_answers;
use super::state::{ChatItem, Decision, PermissionItem, QuestionChoice};
use crate::json::Json;
use crate::session::Provider;
use crate::text::{is_space, len16, script_regex, trim};

pub fn question_instructions(provider: Provider) -> String {
    let tool = if provider == Provider::Claude { "AskUserQuestion" } else { "request_user_input" };
    format!("To get an answer or a choice from the user, use {tool} (trex shows selectable options and a custom answer); never offer options only as plain text or a Markdown list.")
}

/// Un elemento de lista: guion, número o letra.
static LIST_ITEM: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^ {0,3}(?:[-+*]|[0-9]{1,2}[.)]|[a-hA-H][.)])\s+(.+)$"));
/// Lo que distingue pedir una elección de preguntar cualquier otra cosa.
static CHOICE_QUESTION: LazyLock<Regex> = LazyLock::new(|| script_regex(concat!(r"(?i)prefier|prefer|elig|elij|escog|opci[oó]n|decid|seleccion|quieres|te parece|cu[aá]l|",
    r"qu[eé] (?:estilo|tipo|formato|modo|enfoque|versi[oó]n|diseño|color)|c[oó]mo (?:lo |te |quieres|prefieres|proced)|which|",
    r"what (?:style|type|format|mode|approach|version|design|color)|choose|select|pick|would you|do you want|(?:shall|should) (?:i|we)")));
static LINK: LazyLock<Regex> = LazyLock::new(|| script_regex(r"\[([^\]]+)\]\([^)]*\)"));
static EMPHASIS: LazyLock<Regex> = LazyLock::new(|| script_regex(r"\*\*|__|`"));
static OPTIONS_HEADING: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?i)^(?:opciones|options)\s*:?$"));
static HEADING_MARK: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^ {0,3}#{1,6}\s+"));
/// «**Vertical** — Para el Short»: la opción y su descripción.
static DESCRIBED: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^\*\*(.+?)\*\*\s*[:—–-]\s*(.+)$"));
static TASK_BOX: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^\[[ xX]\]\s"));

fn plain_label(value: &str) -> String { trim(&EMPHASIS.replace_all(&LINK.replace_all(value, "$1"), "")).to_string() }

fn asks(value: &str) -> bool { value.contains(['?', '？']) }

fn spaces(line: &str) -> usize { line.len() - line.trim_start_matches(' ').len() }

/// La marca de un bloque de código (tres o más comillas o virgulillas), con tres espacios de sangría como mucho.
fn fence_mark(line: &str) -> Option<(char, usize)> {
    let rest = line.trim_start_matches(' ');
    let mark = rest.chars().next().filter(|mark| matches!(mark, '`' | '~'))?;
    let length = rest.chars().take_while(|letter| *letter == mark).count();
    (length >= 3 && spaces(line) <= 3).then_some((mark, length))
}

/// Sangría de cuatro, tabulador o cita: no es texto del mensaje.
fn quoted_or_code(line: &str) -> bool { line.starts_with("    ") || line.starts_with('\t') || (spaces(line) <= 3 && line.trim_start_matches(' ').starts_with('>')) }

struct Choice { label: String, description: String }

/// Las opciones que empiezan en la primera línea, cuántas líneas ocupan y si son de verdad una lista de opciones.
fn read_options(lines: &[&str]) -> (Vec<Choice>, usize, bool) {
    let (mut options, mut valid, mut end) = (Vec::<Choice>::new(), true, 0);
    while end < lines.len() {
        let line = lines[end];
        if let Some(entry) = LIST_ITEM.captures(line).and_then(|parts| parts.get(1)).map(|entry| entry.as_str()) {
            valid &= !TASK_BOX.is_match(entry) && spaces(line) == spaces(lines[0]);
            let described = DESCRIBED.captures(entry);
            let part = |group| described.as_ref().and_then(|parts| parts.get(group)).map(|part| part.as_str());
            options.push(Choice { label: plain_label(part(1).unwrap_or(entry)), description: part(2).unwrap_or("").to_string() });
        } else if trim(line).is_empty() {
            if !lines.get(end + 1).is_some_and(|next| LIST_ITEM.is_match(next)) { break; }
        } else {
            // Una línea con sangría sigue la descripción de la opción anterior.
            let text = trim(line);
            let continues = spaces(line) >= 2 && !line.trim_start_matches(' ').starts_with(is_space) && !text.starts_with('>') && !text.starts_with("```") && !text.starts_with("~~~");
            let Some(option) = options.last_mut().filter(|_| continues) else { break };
            if !option.description.is_empty() { option.description.push(' '); }
            option.description.push_str(text);
        }
        end += 1;
    }
    (options, end, valid)
}

/// Recupera elecciones explícitas, no listas de tareas, ejemplos ni bloques de código. Solo se aplica a mensajes completos; el
/// protocolo nativo tiene prioridad.
pub fn text_questions(value: &str) -> Vec<Value> {
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = value.split('\n').collect();
    let (mut questions, mut paragraph): (Vec<Value>, Vec<String>) = (Vec::new(), Vec::new());
    let (mut separated, mut fence, mut at) = (false, None::<(char, usize)>, 0);
    while at < lines.len() {
        let line = lines[at];
        at += 1;
        let mark = fence_mark(line);
        if let Some((open, length)) = fence {
            if mark.is_some_and(|(mark, size)| mark == open && size >= length) { fence = None; }
            paragraph.clear();
            continue;
        }
        if mark.is_some() { fence = mark; paragraph.clear(); continue; }
        if trim(line).is_empty() { separated = true; continue; }
        if !LIST_ITEM.is_match(line) {
            if quoted_or_code(line) { paragraph.clear(); continue; }
            if separated && OPTIONS_HEADING.is_match(&plain_label(line)) && asks(&paragraph.join(" ")) { continue; }
            if separated { paragraph.clear(); }
            paragraph.push(trim(&HEADING_MARK.replace(line, "")).to_string());
            separated = false;
            continue;
        }
        let (options, length, valid) = read_options(&lines[at - 1..]);
        let question = paragraph.join(" ");
        let labels: HashSet<&str> = options.iter().map(|option| option.label.as_str()).collect();
        if valid && len16(&question) <= 1000 && asks(&question) && CHOICE_QUESTION.is_match(&question) && (2..=12).contains(&options.len())
            && options.iter().all(|option| !option.label.is_empty() && len16(&option.label) <= 400) && labels.len() == options.len() {
            let options: Vec<Value> = options.iter().map(|option| json!({ "label": option.label, "description": option.description })).collect();
            questions.push(json!({ "id": questions.len().to_string(), "question": question, "options": options, "multiSelect": false, "isOther": true }));
        }
        at += length - 1;
        paragraph.clear();
        separated = false;
    }
    questions
}

/// La última pregunta escrita como texto, si la persona no ha respondido después ni hay una pregunta nativa.
pub fn pending_text_question(items: &[ChatItem]) -> Option<PermissionItem> {
    let recent = &items[items.iter().rposition(|item| item.as_user().is_some()).map_or(0, |at| at + 1)..];
    let native = |item: &ChatItem| match item {
        ChatItem::Tool(tool) => tool.name == "AskUserQuestion",
        ChatItem::Permission(permission) => permission.tool_name == "AskUserQuestion",
        _ => false,
    };
    if recent.iter().any(native) { return None; }
    recent.iter().rev().find_map(|item| {
        let ChatItem::Text(message) = item else { return None };
        let questions = if message.done { text_questions(&message.text) } else { Vec::new() };
        (!questions.is_empty()).then(|| PermissionItem { id: format!("text-question:{}", message.id), tool_name: "AskUserQuestion".into(), tool_use_id: None,
            input: Json::from_iter([("questions".to_string(), Value::Array(questions))]), description: String::new(), suggestions: Vec::new(), state: Decision::Pending, patch: None, request: None })
    })
}

/// Las preguntas escritas como texto se contestan con un mensaje: no hay ninguna petición del protocolo a la que responder.
pub fn text_question_answer(choices: &[QuestionChoice]) -> String {
    let answers: Vec<String> = choices.iter().filter_map(|choice| {
        let values = choice_answers(choice);
        (!values.is_empty()).then(|| format!("{}\n→ {}", choice.question, values.join(", ")))
    }).collect();
    answers.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::content::questions_of;
    use crate::chat::state::{TextItem, ToolItem, ToolStatus, UserItem};
    use crate::json::Fields;

    const SCREENSHOT: &str = "¿Qué estilo prefieres para el Short? Mientras reviso las imágenes, puedo avanzar con un edit cinematográfico de unos 35–45 segundos.\n\n- Edit con música, zooms y frases breves\n- Resumen con narración en español";

    fn message(id: &str, text: &str, done: bool) -> ChatItem { ChatItem::Text(TextItem { id: id.into(), message_id: id.into(), text: text.into(), done }) }
    fn user(id: &str) -> ChatItem {
        ChatItem::User(UserItem { id: id.into(), text: "Haz un Short".into(), images: 0, previews: Vec::new(), provider_turn_id: None, from_queue: None, at: None })
    }
    fn tool(id: &str, name: &str) -> ChatItem {
        ChatItem::Tool(ToolItem { id: id.into(), name: name.into(), input: Json::new(), status: ToolStatus::Running, output: None, patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None })
    }
    fn asked(state: Decision) -> ChatItem {
        ChatItem::Permission(PermissionItem { id: "p".into(), tool_name: "AskUserQuestion".into(), tool_use_id: None, input: Json::new(), description: String::new(), suggestions: Vec::new(), state, patch: None, request: None })
    }
    fn pending(items: &[ChatItem]) -> Option<String> { pending_text_question(items).map(|card| card.id) }
    fn labels(question: &Value) -> Vec<&str> { question.list("options").iter().map(|option| option.text("label")).collect() }
    fn choice(question: &str, selected: &[&str], other: &str) -> QuestionChoice {
        QuestionChoice { question: question.into(), selected: selected.iter().map(|label| label.to_string()).collect(), other: other.into() }
    }

    #[test]
    fn a_written_question_offers_its_options_and_a_custom_answer() {
        let card = pending_text_question(&[message("m1", SCREENSHOT, true)]).unwrap();
        let question = &questions_of(&card.input)[0];
        assert_eq!(question.question, SCREENSHOT.split('\n').next().unwrap());
        assert_eq!(question.options.iter().map(|option| option.title.as_str()).collect::<Vec<_>>(), ["Edit con música, zooms y frases breves", "Resumen con narración en español"]);
        assert!(question.other && card.request.is_none(), "es un mensaje, no una petición del proveedor");
        assert_eq!(text_question_answer(&[choice(&question.question, &[&question.options[1].label], "")]), format!("{}\n→ Resumen con narración en español", question.question));
    }

    #[test]
    fn several_questions_numbered_lists_recommendations_and_descriptions() {
        let found = text_questions("¿Qué formato prefieres?\n\n1. **Vertical (Recommended)** — Para el Short\n2. **Horizontal** — Para YouTube\n\nWhich color should I use?\n\nA) Blue\nB) Green");
        let questions = questions_of(json!({ "questions": found }).as_object().unwrap());
        let options = |index: usize| questions[index].options.iter().map(|option| (option.title.as_str(), option.description.as_str(), option.recommended)).collect::<Vec<_>>();
        assert_eq!(questions.len(), 2);
        assert_eq!(options(0), [("Vertical", "Para el Short", true), ("Horizontal", "Para YouTube", false)]);
        assert_eq!(options(1), [("Blue", "", false), ("Green", "", false)]);
        assert_eq!((questions[1].id.as_str(), questions[1].question.as_str()), ("1", "Which color should I use?"));
        assert_eq!(labels(&text_questions("¿Quieres continuar?\n\n**Opciones:**\n  - Sí\n  - No")[0]), ["Sí", "No"]);
        let long = &text_questions("## ¿Cuál [enlace](http://x)?\r\n- `Uno`\r\n  sigue aquí\r\n  y aquí\r\n\r\n- Dos: x\r\n\r\nFin")[0];
        assert_eq!((long.text("question"), long.list("options")[0].text("description")), ("¿Cuál [enlace](http://x)?", "sigue aquí y aquí"));
        assert_eq!(labels(long), ["Uno", "Dos: x"]);
    }

    #[test]
    fn code_quotes_tasks_and_ordinary_lists_are_not_questions() {
        for value in [
            "Cambios realizados:\n- Color azul\n- Color verde", "¿Qué cambié?\n- Color azul\n- Color verde", "¿Qué formato prefieres?\n- [x] Leer\n- [ ] Editar",
            "```md\n¿Qué formato prefieres?\n- Azul\n- Verde\n```", "~~~md\n¿Qué formato prefieres?\n- Azul\n- Verde\n~~~", "> ¿Qué formato prefieres?\n> - Azul\n> - Verde",
            "    ¿Qué formato prefieres?\n    - Azul\n    - Verde", "¿Qué formato prefieres?\n- Una sola opción", "¿Qué formato prefieres?\n- Azul\n- Azul",
            "¿Qué formato prefieres?\n- Azul\n  - Detalle\n- Verde", "¿Qué formato prefieres?\n\nOtra cosa.\n- Azul\n- Verde", "",
        ] { assert_eq!(text_questions(value), Vec::<Value>::new(), "{value}"); }
    }

    #[test]
    fn the_question_waits_for_the_whole_message_and_stays_while_the_agent_works() {
        assert_eq!(pending(&[user("u1"), message("m1", SCREENSHOT, false)]), None);
        let working = [user("u1"), message("m1", SCREENSHOT, true), tool("t1", "Bash"), message("m2", "Voy revisando las imágenes.", true)];
        let and = |next: ChatItem| pending(&[&working[..], &[next]].concat());
        assert_eq!(pending(&working).as_deref(), Some("text-question:m1"));
        assert_eq!(and(user("u2")), None);
        assert_eq!(and(message("m3", "¿Qué color prefieres?\n- Azul\n- Verde", true)).as_deref(), Some("text-question:m3"));
    }

    #[test]
    fn a_native_question_has_priority_and_is_not_repeated_once_answered() {
        for state in [Decision::Pending, Decision::Allowed, Decision::Denied] {
            assert_eq!(pending(&[user("u1"), message("m1", SCREENSHOT, true), asked(state)]), None);
            assert_eq!(pending(&[user("u1"), asked(state), message("m1", SCREENSHOT, true)]), None);
        }
        assert_eq!(pending(&[user("u1"), message("m1", SCREENSHOT, true), tool("t", "AskUserQuestion")]), None);
        assert_eq!(pending(&[asked(Decision::Allowed), user("u1"), message("m1", SCREENSHOT, true)]).as_deref(), Some("text-question:m1"), "la de antes ya no cuenta");
    }

    #[test]
    fn free_and_multiple_answers_keep_their_question() {
        let answer = text_question_answer(&[choice("¿Formato?", &[], "  Cuadrado  "), choice("¿Colores?", &["Azul", "Verde"], "Rojo"), choice("¿Música?", &[], " ")]);
        assert_eq!(answer, "¿Formato?\n→ Cuadrado\n\n¿Colores?\n→ Azul, Verde, Rojo");
        assert_eq!(text_question_answer(&[]), "");
    }

    #[test]
    fn the_instructions_ask_for_the_tool_of_each_assistant() {
        assert!(question_instructions(Provider::Codex).contains("use request_user_input (trex shows"));
        assert!(question_instructions(Provider::Claude).contains("use AskUserQuestion (trex shows"));
    }
}
