//! El paso de un plan de un agente a otro: quiénes son, qué se les pide y qué se entrega. De `src/agentWorkflow.ts`.
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::chat::tasks::{ChatTask, TaskState};
use crate::chat::{answers_of, normalize_effort_choice, normalize_model_choice, questions_of, ChatCompletion, ChatItem, CompletionStatus, ToolStatus};
use crate::config::{SessionLaunch, TabKind};
use crate::handoff::{sanitize_handoff_text, without_git_snapshot, HandoffContext, HandoffSource};
use crate::json::{Fields, Json};
use crate::launch::profiles::normalize_launch;
use crate::session::Provider;
use crate::text::{len16, script_regex, trim};

/// Un agente de una sala o de un equipo: su cuenta, su modelo y cómo se lanza.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowAgent {
    pub profile_id: String,
    pub profile_name: String,
    pub provider: Provider,
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Velocidad rápida elegida; sin valor, la del perfil.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
    pub launch: SessionLaunch,
    /// Lo que guardó otra versión y esta no conoce.
    #[serde(flatten)]
    pub rest: Json,
}

/// Lo que queda de un objeto guardado al quitarle los campos conocidos.
pub(crate) fn unknown_fields(raw: &Json, known: &[&str]) -> Json {
    raw.iter().filter(|(key, _)| !known.contains(&key.as_str())).map(|(key, value)| (key.clone(), value.clone())).collect::<Map<_, _>>()
}

impl WorkflowAgent {
    /// El agente guardado, si sus datos están completos: nunca se sustituye en silencio por otra cuenta.
    pub fn read(raw: &Value) -> Option<Self> {
        let value = raw.as_object()?;
        let named = |key: &str| value.field(key).as_str().filter(|text| !trim(text).is_empty() && len16(text) <= 200).map(str::to_string);
        let (profile_id, profile_name) = (named("profileId")?, named("profileName")?);
        let provider = serde_json::from_value::<Provider>(value.field("provider").clone()).ok()?;
        let launch = normalize_launch(value.field("launch"), TabKind::from(provider)).filter(|launch| launch.profile_id.as_ref() == Some(&profile_id))?;
        let (model, effort) = (normalize_model_choice(value.field("model").as_str()), normalize_effort_choice(value.field("effort").as_str()));
        let (fast, chosen) = (value.field("fast"), |key: &str| !value.field(key).is_null());
        if chosen("model") && model.is_none() || chosen("effort") && effort.is_none() || !fast.is_null() && !fast.is_boolean() { return None; }
        let rest = unknown_fields(value, &["profileId", "profileName", "provider", "model", "effort", "fast", "launch"]);
        Some(Self { profile_id, profile_name, provider, model, effort, fast: fast.as_bool(), launch, rest })
    }
}

impl<'de> Deserialize<'de> for WorkflowAgent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::read(&Value::deserialize(deserializer)?).ok_or_else(|| serde::de::Error::custom("Los datos del agente no están completos."))
    }
}

// --- Qué se le pide a cada uno ------------------------------------------------------------

macro_rules! planning_instruction {
    ($stage:literal, $next:literal) => {
        concat!($stage, " Si necesitas aclaraciones, pregunta y espera. Antes de entregar el plan, usa tus herramientas de tareas disponibles para publicar una lista breve de pasos concretos para el ejecutor, incluidos cambios y validación; mantenlos pendientes porque todavía no se han implementado. Si no están disponibles, incluye esos pasos en el plan e indica la limitación; no afirmes que publicaste tareas. Cuando tengas el plan definitivo, tu respuesta final debe contener solamente TODO el plan dentro de <trex_plan> y </trex_plan>, incluyendo objetivo, archivos, pasos y validación. Esas etiquetas significan que el plan está listo para implementarse automáticamente; no las uses en borradores o preguntas. ", $next)
    };
}
pub const PLANNING_INSTRUCTION: &str = planning_instruction!("Tu única etapa es planificar. Investiga el proyecto sin modificar archivos ni implementar.",
    "Otro agente ejecutará el plan; no cambies a modo de implementación ni solicites aprobar ExitPlanMode.");
const WRITABLE_PLANNING_INSTRUCTION: &str = planning_instruction!("Tu etapa es preparar el plan. Puedes modificar archivos con los permisos elegidos por el usuario, cuando sea necesario para preparar o validar el plan. Comprueba los cambios actuales, conserva el trabajo existente y documenta los cambios que realices para que el ejecutor no los repita.",
    "Otro agente continuará el plan con sus propios permisos. Distingue los pasos ya realizados de los pendientes.");
pub const IMPLEMENTATION_INSTRUCTION: &str = "Implementa el plan definitivo transferido en este proyecto. Revisa el plan y las tareas transferidas; son de otra sesión y sus identificadores o estados no se comparten automáticamente. Antes de implementar, publica en tus herramientas de tareas disponibles una lista propia basada en ellas o, si faltan, en los pasos del plan. Comprueba primero los archivos y cambios actuales, respeta las instrucciones del usuario y del proyecto, marca cada tarea en curso al iniciarla y completada solo tras verificarla, manteniendo pendientes las demás. Actualiza la lista conforme avance el trabajo. Si no dispones de herramientas de tareas, indica la limitación y no afirmes haberlas publicado. Al finalizar explica lo implementado y los resultados de la validación. Si hay un bloqueo que cambia el alcance del plan, pregunta antes de improvisar.";
/// En el mismo ciclo la instrucción completa ya está en la conversación de ese agente.
pub const PLANNING_REMINDER: &str = "Sigues en la etapa de planificación, con los permisos elegidos. Cuando el plan sea definitivo, tu respuesta final debe contener solamente TODO el plan dentro de <trex_plan> y </trex_plan>; no uses esas etiquetas en borradores o preguntas.";
pub const IMPLEMENTATION_REMINDER: &str = "Continúa la implementación con esta indicación: comprueba el estado actual, mantén al día tu lista de tareas y marca cada tarea completada solo tras verificarla. Si cambia el alcance del plan, pregunta antes de improvisar.";

pub fn workflow_planning_instruction(can_write: bool) -> &'static str { if can_write { WRITABLE_PLANNING_INSTRUCTION } else { PLANNING_INSTRUCTION } }

// --- El plan que entrega el planificador -----------------------------------------------------

fn found(text: &str) -> Option<String> { Some(sanitize_handoff_text(text)).filter(|text| !text.is_empty()) }

/// Solo acepta el plan definitivo del turno más reciente, nunca pensamientos ni borradores.
pub fn extract_workflow_plan<'a>(items: impl DoubleEndedIterator<Item = &'a ChatItem>) -> Option<String> {
    static PLAN: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^\s*<trex_plan>\s*(\p{any}+?)\s*</trex_plan>\s*$"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| script_regex("</?trex_plan>"));
    let starts = |item: &ChatItem| matches!(item, ChatItem::User(_)) || matches!(item, ChatItem::Tool(tool) if tool.name == "AskUserQuestion" && tool.status == ToolStatus::Done);
    for item in items.rev().take_while(|item| !starts(item)) {
        match item {
            ChatItem::Tool(tool) if tool.name == "ExitPlanMode" && tool.status == ToolStatus::Done && !trim(tool.input.text("plan")).is_empty() => return found(tool.input.text("plan")),
            ChatItem::Text(text) if text.done => {
                if let Some(plan) = PLAN.captures(&text.text).filter(|plan| !TAG.is_match(&plan[1])) { return found(&plan[1]); }
                // Una pregunta o revisión posterior invalida la candidatura anterior del mismo turno.
                if !trim(&text.text).is_empty() { return None; }
            }
            _ => {}
        }
    }
    None
}

/// Conserva los límites de las instrucciones aunque el resultado solo atribuya elementos del asistente.
pub fn completed_workflow_plan(items: &[ChatItem], completion: &ChatCompletion) -> Option<String> {
    if completion.status != CompletionStatus::Completed { return None; }
    let ids: HashSet<&str> = completion.item_ids.iter().map(String::as_str).collect();
    extract_workflow_plan(items.iter().filter(|item| matches!(item, ChatItem::User(_)) || ids.contains(item.id())))
}

/// Las respuestas estructuradas son instrucciones de la persona; las secretas se omiten.
pub fn workflow_clarifications<'a>(items: impl IntoIterator<Item = &'a ChatItem>) -> String {
    let mut found: Vec<String> = Vec::new();
    for item in items {
        match item {
            ChatItem::User(user) if !user.text.contains("<!-- trex-handoff:") => found.push(sanitize_handoff_text(&user.text)),
            ChatItem::Tool(tool) if tool.name == "AskUserQuestion" && tool.status == ToolStatus::Done => {
                let (questions, answers) = (questions_of(&tool.input), answers_of(&tool.input));
                for (question, answer) in &answers {
                    let known = questions.iter().find(|entry| entry.question == *question || entry.id == *question);
                    let hidden = trim(answer);
                    if known.is_some_and(|entry| entry.secret) || !hidden.is_empty() && hidden.chars().all(|letter| matches!(letter, '•' | '*')) { continue; }
                    found.push(sanitize_handoff_text(&format!("{}\nRespuesta del usuario: {answer}", known.map_or(question, |entry| &entry.question))));
                }
                if let (true, Some(response), false) = (answers.is_empty(), tool.input.field("response").as_str(), questions.iter().any(|question| question.secret)) {
                    found.push(sanitize_handoff_text(&format!("Respuesta del usuario: {response}")));
                }
            }
            _ => {}
        }
    }
    found.retain(|text| !text.is_empty());
    found.join("\n\n")
}

fn status_name(status: TaskState) -> &'static str {
    match status {
        TaskState::Pending => "pending",
        TaskState::InProgress => "in_progress",
        TaskState::Completed => "completed",
        TaskState::Failed => "failed",
        TaskState::Cancelled => "cancelled",
        TaskState::Uncertain => "uncertain",
    }
}

/// El plan pasa completo: si no cabe, se pide reducirlo en vez de implementar un extracto.
///
/// `original` es la petición de la persona y sus aclaraciones, nunca el historial que ya recibió el planificador: el
/// ejecutor revisa el estado actual con sus herramientas.
pub fn workflow_plan_context(plan: &str, original: &str, source: &HandoffSource, tasks: &[ChatTask], now: u64) -> Result<HandoffContext, String> {
    let (text, request) = (sanitize_handoff_text(plan), sanitize_handoff_text(without_git_snapshot(original)));
    let list: Vec<String> = tasks.iter().map(|task| format!("- [{}] {}", status_name(task.status), sanitize_handoff_text(&task.title))).collect();
    let transferred = if list.is_empty() { String::new() } else {
        format!("\n\n## Tareas publicadas por el planificador\n\n{}\n\nSon registros de la sesión de planificación; verifica el trabajo antes de darlo por completado y publica tu propia lista.", list.join("\n"))
    };
    let content = format!("# Plan definitivo para implementar\n\n{text}{transferred}\n\n## Solicitud original del usuario\n\n{request}");
    if text.is_empty() || content.len() > 64 * 1024 {
        return Err("El plan y su contexto superan 64 KiB. Pide al planificador una versión más breve antes de implementar.".into());
    }
    Ok(HandoffContext { source: source.clone(), content, created_at: now, message_count: 2, truncated: false, images_omitted: 0 })
}
