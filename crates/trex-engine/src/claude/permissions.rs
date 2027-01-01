//! Lo que Claude pregunta antes de hacer: herramientas, preguntas y su plan. De `src/hooks/useClaudeChat.ts`.
use std::sync::Arc;

use serde_json::{json, Value};

use super::protocol::{answered_input, control_error_line, control_success_line, permission_line};
use super::reducer::ClaudeAction;
use super::session::{ClaudeSession, Inner};
use super::startup::DESKTOP_SERVER;
use crate::chat::tasks::TASK_TOOL;
use crate::chat::{allows_all, needs_answer, BaseAction, PermissionItem, QuestionChoice};
use crate::coordination::is_coordination_tool;
use crate::json::Fields;
use crate::launch::accessibility::{A11Y_READ_TOOLS, A11Y_SCREENSHOT_TOOL, A11Y_SERVER};
use crate::launch::apps::{apps_read_tools, APPS_SERVER};
use crate::launch::browser::{CHROME_READ_TOOLS, CHROME_SERVER, LAB_READ_TOOLS};
use crate::launch::integrations::DESKTOP_READ_TOOLS;
use crate::launch::memory::is_memory_tool;
use crate::launch::safety::claude_planning_exit_response;
use crate::launch::team::{TEAM_SERVER, TEAM_TOOLS};
use crate::queue::{INBOX_SERVER, INBOX_TOOL};
use crate::requests::is_project_request_tool;

const NATIVE_READ_TOOLS: [&str; 13] = ["Read", "Glob", "Grep", "LS", "NotebookRead", "WebFetch", "WebSearch", "AskUserQuestion", "TodoWrite",
    "TaskCreate", "TaskUpdate", "TaskList", "TaskGet"];

/// El servidor y la herramienta de un nombre `mcp__servidor__herramienta`.
fn mcp_tool(name: &str) -> Option<(&str, &str)> { name.strip_prefix("mcp__")?.split_once("__") }

/// Lo único que se puede aprobar al planificar: aprobar la consola o una herramienta desconocida sería salir del modo plan.
fn planning_allows(name: &str, in_team: bool) -> bool {
    let Some((server, tool)) = mcp_tool(name) else { return NATIVE_READ_TOOLS.contains(&name) };
    match server {
        INBOX_SERVER => matches!(tool, INBOX_TOOL | TASK_TOOL | "trex_peers" | "trex_skill_search" | "trex_skill_read"),
        DESKTOP_SERVER => DESKTOP_READ_TOOLS.contains(&tool),
        A11Y_SERVER => A11Y_READ_TOOLS.contains(&tool) || tool == A11Y_SCREENSHOT_TOOL,
        APPS_SERVER => apps_read_tools().contains(&tool),
        CHROME_SERVER => CHROME_READ_TOOLS.contains(&tool) || LAB_READ_TOOLS.contains(&tool),
        TEAM_SERVER => in_team && TEAM_TOOLS.contains(&tool),
        _ => false,
    }
}

/// Las herramientas de Trex (cola, tareas, coordinación, memoria) no ejecutan nada ni tocan el proyecto: no piden permiso.
fn is_own_tool(name: &str) -> bool {
    mcp_tool(name).is_some_and(|(server, tool)| server == INBOX_SERVER
        && (matches!(tool, INBOX_TOOL | TASK_TOOL) || is_coordination_tool(tool) || is_memory_tool(tool) || is_project_request_tool(tool)))
}

fn planning_denied_line(request: &str) -> String {
    let message = "Esta pestaña de planificación solo permite herramientas de lectura y preguntas; no puede conceder permisos de escritura o ejecución.";
    control_success_line(request, &json!({ "behavior": "deny", "message": message }))
}

impl ClaudeSession {
    /// Lo que se contesta en un chat de planificación sin consultar a la persona, si toca.
    fn planning_refusal(&self, inner: &Inner, id: &str, tool: &str) -> Option<String> {
        if !self.planning_only { return None; }
        if tool == "ExitPlanMode" { return Some(claude_planning_exit_response(id, inner.options.planning_instruction.as_deref())); }
        (!planning_allows(tool, inner.options.team.is_some())).then(|| planning_denied_line(id))
    }

    /// Contesta a algo que pregunta el CLI. Es `false` si lo tiene que decidir la persona, con una tarjeta.
    pub(super) fn handle_request(self: &Arc<Self>, inner: &mut Inner, event: &Value, id: &str, process: &str) -> bool {
        let request = event.field("request");
        let tool = request.text("tool_name");
        if request.text("subtype") == "mcp_message" && request.text("server_name") == INBOX_SERVER {
            if let Some(request) = request.as_object() { self.answer_inbox(inner, id, request, process); }
            return true;
        }
        if request.text("subtype") != "can_use_tool" {
            // Lo que el chat aún no atiende se rechaza para no bloquear al CLI.
            self.write_or_report(inner, control_error_line(id, "trex no admite esta petición."));
            return true;
        }
        if let Some(refusal) = self.planning_refusal(inner, id, tool) {
            self.dispatch(inner, ClaudeAction::Line { event, now: self.backend.now() });
            self.dispatch(inner, BaseAction::Answer { id: id.into(), allowed: false });
            self.write_or_report(inner, refusal);
            return true;
        }
        // Con «Permitir todo», lo que el CLI aún consulte se acepta sin mostrar la tarjeta.
        let accepted = is_own_tool(tool) || (!self.planning_only && allows_all(inner.state.permission_mode.as_deref()) && !needs_answer(tool));
        if accepted { self.write_or_report(inner, permission_line(id, true, &request.record("input").cloned().unwrap_or_default(), &[])); }
        accepted
    }

    /// Contesta a una tarjeta. Quien planifica solo puede aprobar lo que lee, y nunca para siempre.
    pub(super) fn answer_card(self: &Arc<Self>, inner: &mut Inner, card: &PermissionItem, allowed: bool, remember: bool, choices: &[QuestionChoice]) {
        let id = card.id.as_str();
        let refusal = self.planning_refusal(inner, id, &card.tool_name);
        // Omitir unas preguntas no es denegar un permiso: Claude sigue a su criterio, sin respuestas.
        let question = refusal.is_none() && card.tool_name == "AskUserQuestion";
        self.dispatch(inner, BaseAction::Answer { id: id.into(), allowed: question || (allowed && refusal.is_none()) });
        let line = refusal.unwrap_or_else(|| {
            if question { return permission_line(id, true, &answered_input(&card.input, if allowed { choices } else { &[] }), &[]); }
            permission_line(id, allowed, &card.input, if remember && !self.planning_only { &card.suggestions } else { &[] })
        });
        self.write_or_report(inner, line);
    }
}
