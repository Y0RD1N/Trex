//! Las instrucciones y los permisos con los que se abre un hilo de Codex. De `src/hooks/useCodexChat.ts`.
//!
//! Las pasarelas de Trex (escritorio, accesibilidad y aplicaciones) se conectan con los permisos del chat. Antes
//! del primer turno, Codex tiene que confirmar esos permisos y que el hilo recibió justo esas herramientas: ni
//! faltan ni, al solo mirar, sobra alguna que actúe.
use std::sync::{Arc, LazyLock};

use serde_json::{json, Value};

use super::protocol::{filled, NativePermissions};
use super::session::{CodexSession, Inner, Problem};
use crate::chat::questions::question_instructions;
use crate::chat::references::FILE_SHARING_INSTRUCTIONS;
use crate::chat::tasks::task_instructions;
use crate::coordination::PEER_INSTRUCTIONS;
use crate::json::{list, record, Fields, Json};
use crate::launch::accessibility::{accessibility_window_capture, A11Y_ACTION_TOOLS, A11Y_KEYBOARD_TOOLS, A11Y_READ_TOOLS, A11Y_SCREENSHOT_TOOL, A11Y_SERVER};
use crate::launch::apps::{app_tools_for, apps_from_args, AppId, APPS_SERVER};
use crate::launch::browser::{browser_mode, BrowserMode};
use crate::launch::integrations::{integration_context, integration_instructions, ConnectedTools, DESKTOP_INPUT_TOOLS, DESKTOP_READ_TOOLS};
use crate::launch::memory::memory_instructions;
use crate::launch::safety::codex_planning_thread;
use crate::queue::INBOX_INSTRUCTIONS;
use crate::session::Provider;

pub(super) const DESKTOP_SERVER: &str = "trex_desktop";

static CHAT_INSTRUCTIONS: LazyLock<String> = LazyLock::new(|| {
    let (questions, tasks) = (question_instructions(Provider::Codex), task_instructions(Provider::Codex));
    format!("{FILE_SHARING_INSTRUCTIONS} {questions} {INBOX_INSTRUCTIONS} {tasks} {PEER_INSTRUCTIONS}")
});

/// Los permisos con los que se conectaron las pasarelas de este proceso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Gateway {
    pub mode: BrowserMode,
    /// Todavía se están preparando.
    pub pending: bool,
}

/// El hilo que confirmó esos permisos. Sin él no se manda ningún mensaje.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GatewayThread { pub id: String, pub process: Option<String>, pub generation: u64 }

/// Las herramientas que tiene que haber recibido un hilo de cada pasarela.
pub(super) struct ToolCheck { thread: String, process: Option<String>, generation: u64, confirmed: Option<GatewayThread>, servers: Vec<Expected> }

struct Expected { server: &'static str, label: &'static str, tools: Vec<&'static str>, forbidden: Vec<&'static str> }

/// Lo que puede hacer una pasarela con ese sandbox de Codex.
pub(super) fn sandbox_mode(sandbox: &str) -> BrowserMode {
    match sandbox { "read-only" => BrowserMode::Observe, "danger-full-access" => BrowserMode::Full, _ => BrowserMode::Qa }
}

/// El modo del chat que le corresponde.
pub(super) fn chat_mode(mode: BrowserMode) -> &'static str {
    match mode { BrowserMode::Observe => "read-only", BrowserMode::Full => "full", BrowserMode::Qa => "auto" }
}

impl Expected {
    /// Al solo mirar (`acts` falso), las que actúan no pueden estar.
    fn new(server: &'static str, label: &'static str, mut tools: Vec<&'static str>, actions: &[&'static str], acts: bool) -> Self {
        let mut forbidden = Vec::new();
        let list = if acts { &mut tools } else { &mut forbidden };
        list.extend(actions);
        Self { server, label, tools, forbidden }
    }

    fn received(&self, response: &Value) -> bool {
        let Some(server) = response.list("data").iter().find(|server| server.field("name") == self.server) else { return false };
        let has = |tool: &&str| server.field("tools").record(tool).is_some();
        let connected = server.get("runtimeStatus").is_none_or(|status| status == "connected");
        connected && server.field("toolsError").is_null() && server.field("tools").is_object() && self.tools.iter().all(has) && !self.forbidden.iter().any(has)
    }
}

impl Inner {
    fn attached(&self, server: &str) -> bool { self.tools.flag(&format!("mcp_servers.{server}.enabled")) }

    fn arguments(&self, server: &str) -> &Value { self.tools.field(&format!("mcp_servers.{server}.args")) }

    /// Las aplicaciones con las que arrancó su servidor.
    fn attached_apps(&self) -> Vec<AppId> { if self.attached(APPS_SERVER) { apps_from_args(self.arguments(APPS_SERVER)) } else { Vec::new() } }

    /// Lo que hay que comprobar de un hilo recién confirmado.
    pub fn tool_check(&self, thread: &str, process: Option<&str>) -> ToolCheck {
        let mut servers = Vec::new();
        if let Some(gateway) = &self.gateway {
            let acts = gateway.mode != BrowserMode::Observe;
            if self.attached(DESKTOP_SERVER) {
                servers.push(Expected::new(DESKTOP_SERVER, "el control de computadora", DESKTOP_READ_TOOLS.to_vec(), &DESKTOP_INPUT_TOOLS, acts));
            }
            if self.attached(A11Y_SERVER) {
                let mut expected = Expected::new(A11Y_SERVER, "el control por accesibilidad", A11Y_READ_TOOLS.to_vec(), &A11Y_ACTION_TOOLS, acts);
                if !acts { expected.forbidden.extend(A11Y_KEYBOARD_TOOLS); }
                let captures = accessibility_window_capture(self.arguments(A11Y_SERVER));
                let list = if captures { &mut expected.tools } else { &mut expected.forbidden };
                list.push(A11Y_SCREENSHOT_TOOL);
                servers.push(expected);
            }
            if self.attached(APPS_SERVER) {
                let tools = app_tools_for(&self.attached_apps());
                servers.push(Expected::new(APPS_SERVER, "las aplicaciones (Blender, HyperFrames)", tools.read, &tools.action, acts));
            }
        }
        ToolCheck { thread: thread.into(), process: process.map(str::to_string), generation: self.thread_generation, confirmed: self.gateway_thread.clone(), servers }
    }
}

impl CodexSession {
    /// Las instrucciones de Trex para un hilo; las de `AGENTS.md` las pone Codex aparte. La memoria es la que se cargó al arrancar.
    pub(super) fn chat_instructions(&self, inner: &Inner, cwd: &str) -> String {
        let arguments = list(inner.arguments(A11Y_SERVER));
        let tools = ConnectedTools {
            available: inner.available,
            a11y: inner.attached(A11Y_SERVER),
            a11y_fast: arguments.iter().any(|argument| argument == "--fast") && !arguments.iter().any(|argument| argument == "plan"),
            apps: inner.attached_apps(),
        };
        let integrations = integration_instructions(Provider::Codex, &integration_context(&inner.options, tools));
        let memory = memory_instructions(self.launcher.loaded_memory(cwd).as_ref());
        [CHAT_INSTRUCTIONS.as_str(), &integrations, &memory].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" ")
    }

    /// Añade a los ajustes de un hilo los que no dependen del perfil: los del planificador, o los del modo elegido
    /// si hay pasarelas conectadas, que se abrieron con esos permisos.
    pub(super) fn thread_overrides(&self, inner: &Inner, mut overrides: Json, cwd: &str) -> Json {
        let mut config = overrides.record("config").cloned().unwrap_or_default();
        if self.planning_only {
            if inner.options.peer_reply {
                config.insert("mcp_servers".into(), json!({}));
                overrides.insert("cwd".into(), json!(cwd));
                overrides.insert("config".into(), Value::Object(config));
            }
            if let Some(model) = filled(&inner.choices.model) { overrides.insert("model".into(), json!(model)); }
            return codex_planning_thread(&overrides, inner.options.planning_instruction.as_deref());
        }
        let Some(mode) = filled(&inner.choices.mode).filter(|_| inner.gateway.is_some()) else { return overrides };
        let permissions = NativePermissions::of_mode(mode);
        config.insert("sandbox_mode".into(), json!(permissions.sandbox));
        config.insert("approval_policy".into(), json!(permissions.approval_policy));
        overrides.insert("sandbox".into(), json!(permissions.sandbox));
        overrides.insert("approvalPolicy".into(), json!(permissions.approval_policy));
        overrides.insert("config".into(), Value::Object(config));
        overrides
    }

    /// Comprueba los permisos con los que Codex abrió el hilo. Sin pasarelas no hay nada que comprobar.
    pub(super) fn confirm_permissions(&self, inner: &mut Inner, response: &Value, thread: &str, process: Option<&str>) -> Result<(), Problem> {
        let Some(gateway) = inner.gateway else { return Ok(()) };
        let actual = NativePermissions::confirmed(response).filter(|_| !gateway.pending).ok_or_else(|| {
            Problem::Permissions("Codex no confirmó sus permisos nativos para las herramientas conectadas. No se enviarán mensajes.".into())
        })?;
        let mode = filled(&inner.choices.mode);
        let expected = if self.planning_only { Some(NativePermissions::of_mode("read-only")) } else { mode.map(NativePermissions::of_mode) };
        if expected.is_some_and(|expected| expected != actual) {
            return Err(Problem::Permissions("Codex no confirmó los permisos elegidos para las herramientas conectadas. No se enviarán mensajes.".into()));
        }
        let effective = if mode.is_some() { browser_mode(mode, self.planning_only) } else { sandbox_mode(actual.sandbox) };
        if gateway.mode != effective { return Err(Problem::Reconnect(effective)); }
        let process = process.map(str::to_string).or_else(|| inner.ready_process.clone());
        inner.gateway_thread = Some(GatewayThread { id: thread.into(), process, generation: inner.thread_generation });
        Ok(())
    }

    /// Que la aplicación esté instalada no basta: se comprueba que este hilo recibió las herramientas antes de
    /// que pueda mandarse un mensaje.
    pub(super) async fn confirm_tools(self: &Arc<Self>, check: ToolCheck) -> Result<(), Problem> {
        for expected in &check.servers {
            let params = json!({ "threadId": check.thread, "serverName": expected.server, "detail": "toolsAndAuthOnly", "limit": 100 });
            let reply = self.request(&mut self.lock(), "mcpServerStatus/list", params, check.process.as_deref());
            let response = {
                let (inner, response) = self.answered(reply).await;
                self.check_thread(&inner, check.generation, check.process.as_deref())?;
                if inner.gateway_thread != check.confirmed { return Err(Problem::Cancelled); }
                response
            };
            let Ok(response) = response else { return Err(Problem::Connection(format!("Codex no pudo confirmar la conexión con {}.", expected.label))) };
            if !expected.received(&response) {
                return Err(Problem::Connection(format!("Codex no recibió las herramientas de {}. Reinicia esta conversación.", expected.label)));
            }
        }
        Ok(())
    }

    /// Lo que impide mandar algo ahora mismo.
    pub(super) fn check_delivery(&self, inner: &Inner) -> Result<(), Problem> {
        if inner.stop.requested { return Err("Espera a que termine el turno detenido antes de volver a enviar.".into()); }
        let Some(gateway) = inner.gateway else { return Ok(()) };
        let confirmed = !gateway.pending && inner.gateway_thread.as_ref().is_some_and(|thread| {
            thread.process == inner.ready_process && Some(&thread.id) == inner.active_thread.as_ref() && thread.generation == inner.thread_generation
        });
        if confirmed { return Ok(()); }
        Err(Problem::Permissions("Codex todavía no confirmó los permisos de las herramientas conectadas. No se enviarán mensajes.".into()))
    }
}

/// Aprobar algo no puede debilitar el solo lectura de quien planifica, ni siquiera para una sesión.
pub(super) fn planning_approval_allowed(method: Option<&str>, input: &impl Fields) -> bool {
    match method {
        Some("item/tool/requestUserInput") => true,
        // Lo que Codex dice que hará un comando es una ayuda para enseñarlo, no una prueba de que solo lea.
        Some("item/permissions/requestApproval") => input.record("permissions").is_some_and(only_reads),
        _ => false,
    }
}

fn only(value: &Json, keys: &[&str]) -> bool { value.keys().all(|key| keys.contains(&key.as_str())) }

/// Un campo que falta no pide nada.
fn absent_or(value: &Value, accepts: impl Fn(&Value) -> bool) -> bool { value.is_null() || accepts(value) }

fn only_reads(permissions: &Json) -> bool {
    only(permissions, &["fileSystem", "network"]) && absent_or(permissions.field("network"), stays_offline) && absent_or(permissions.field("fileSystem"), reads_files)
}

fn stays_offline(network: &Value) -> bool {
    record(network).is_some_and(|network| only(network, &["enabled"]) && absent_or(network.field("enabled"), |enabled| enabled == &Value::Bool(false)))
}

fn reads_files(files: &Value) -> bool {
    let entry = |entry: &Value| record(entry).is_some_and(|entry| only(entry, &["path", "access"]) && matches!(entry.text("access"), "read" | "deny"));
    let depth = |depth: f64| depth.fract() == 0.0 && (0.0..9_007_199_254_740_992.0).contains(&depth);
    record(files).is_some_and(|files| {
        only(files, &["read", "write", "entries", "globScanMaxDepth"])
            && absent_or(files.field("read"), |paths| paths.as_array().is_some_and(|paths| paths.iter().all(Value::is_string)))
            && absent_or(files.field("write"), |paths| paths.as_array().is_some_and(Vec::is_empty))
            && absent_or(files.field("entries"), |entries| entries.as_array().is_some_and(|entries| entries.iter().all(entry)))
            && absent_or(files.field("globScanMaxDepth"), |max| max.as_f64().is_some_and(depth))
    })
}
