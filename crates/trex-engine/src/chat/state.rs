//! `ChatState` y las acciones que entienden todos los asistentes.
//!
//! Se escribe en JSON con los mismos nombres que usaba la ventana. Los campos `Option` sin
//! `skip_serializing_if` salen como `null`; los que lo llevan, si están vacíos no aparecen.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::plan_usage::PlanUsage;
use super::token_usage::ApiUsage;
use crate::json::Json;
use crate::text::{is_space, len16, trim};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolStatus { Running, Done, Error }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffKind { Add, Del, Ctx, Gap }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine { pub kind: DiffKind, pub text: String }

impl DiffLine {
    pub fn new(kind: DiffKind, text: impl Into<String>) -> Self { Self { kind, text: text.into() } }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone { Info, Warn, Error }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision { Pending, Allowed, Denied }

/// Imagen lista para enviar: base64 sin prefijo y su tipo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingImage { pub media_type: String, pub data: String }

/// Lo que eligió la persona en cada pregunta: opciones marcadas y texto propio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionChoice { pub question: String, pub selected: Vec<String>, pub other: String }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum A11yOutcome { Done, Verified, Error, Pending }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A11yEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<String>,
    pub window_id: String,
    pub title: String,
    pub app: String,
    pub tool: String,
    pub reference: String,
    pub control: String,
    pub outcome: A11yOutcome,
    pub area: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeStats { pub added: usize, pub removed: usize }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserItem {
    pub id: String,
    pub text: String,
    pub images: usize,
    pub previews: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_queue: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

/// Texto o razonamiento del asistente.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextItem {
    pub id: String,
    pub message_id: String,
    pub text: String,
    /// Falso mientras sigue llegando por partes.
    #[serde(rename = "final")]
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolItem {
    pub id: String,
    pub name: String,
    pub input: Json,
    pub status: ToolStatus,
    pub output: Option<String>,
    pub patch: Option<Vec<DiffLine>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_stats: Option<ChangeStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a11y_events: Option<Vec<A11yEvent>>,
    /// Cuándo apareció (ms desde epoch); de aquí sale lo que duró una tarea.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

/// Petición del proveedor a la que responde una tarjeta. El `id` se devuelve tal como llegó.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderRequest { pub id: Value, pub method: String }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionItem {
    pub id: String,
    pub tool_name: String,
    pub tool_use_id: Option<String>,
    pub input: Json,
    pub description: String,
    pub suggestions: Vec<Value>,
    pub state: Decision,
    /// Cambios que se van a aplicar, cuando el proveedor no los manda en `input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<Vec<DiffLine>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<ProviderRequest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoticeItem { pub id: String, pub tone: Tone, pub text: String }

/// Cierre de una respuesta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnItem {
    pub id: String,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// Tokens que el proveedor informó para esta respuesta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<ApiUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ChatItem {
    User(UserItem),
    Text(TextItem),
    Thinking(TextItem),
    Tool(ToolItem),
    Permission(PermissionItem),
    Notice(NoticeItem),
    Turn(TurnItem),
}

impl ChatItem {
    pub fn id(&self) -> &str {
        match self {
            Self::User(item) => &item.id,
            Self::Text(item) | Self::Thinking(item) => &item.id,
            Self::Tool(item) => &item.id,
            Self::Permission(item) => &item.id,
            Self::Notice(item) => &item.id,
            Self::Turn(item) => &item.id,
        }
    }

    pub fn notice(id: impl Into<String>, tone: Tone, text: impl Into<String>) -> Self {
        Self::Notice(NoticeItem { id: id.into(), tone, text: text.into() })
    }

    pub fn as_permission(&self) -> Option<&PermissionItem> { if let Self::Permission(item) = self { Some(item) } else { None } }
    pub fn as_tool(&self) -> Option<&ToolItem> { if let Self::Tool(item) = self { Some(item) } else { None } }
    pub fn as_user(&self) -> Option<&UserItem> { if let Self::User(item) = self { Some(item) } else { None } }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompletionStatus { Completed, Interrupted, Failed }

/// Resultado terminal de un envío en directo; el historial nunca publica uno.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCompletion {
    /// Identidad estable: las notificaciones repetidas no producen otro resultado.
    pub id: String,
    pub status: CompletionStatus,
    /// Envíos locales consumidos por esta respuesta (Claude puede agruparlos).
    pub message_ids: Vec<String>,
    /// Textos, herramientas y permisos de esta respuesta; sobreviven a la carga del historial.
    pub item_ids: Vec<String>,
}

/// Una parte fija de lo que ocupa el contexto: instrucciones, herramientas, skills…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextPart { pub name: String, pub tokens: u64 }

/// Lo que ocupa la conversación en la ventana de contexto del modelo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextUsage {
    pub used: u64,
    pub window: Option<u64>,
    /// El límite puede conocerse antes de disponer de una medición de esta conversación.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<bool>,
    /// Partes fijas medidas por el asistente (Claude Code); los mensajes son el resto hasta `used`.
    pub parts: Vec<ContextPart>,
    /// Margen que se guarda para resumir la conversación antes de llenar la ventana.
    pub reserve: Option<u64>,
    /// Tokens procesados en toda la conversación (Codex).
    pub total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandInfo { pub name: String, pub description: String, pub hint: String }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInfo { pub name: String, pub description: String }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo { pub name: String, pub description: String, pub path: String }

/// Velocidad rápida de un modelo: el nivel que la activa y qué supone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastSpeed { pub tier: String, pub hint: String }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub value: String,
    pub resolved_model: String,
    pub display_name: String,
    pub description: String,
    pub efforts: Vec<String>,
    /// Se muestra en la lista principal; el resto va en «Otras versiones».
    pub featured: bool,
    /// Esfuerzo que usa el modelo si no se elige otro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// Tokens que caben en su ventana de contexto, si se conocen antes de usarlo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// `remote` o `documented`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast: Option<FastSpeed>,
}

/// Bloques del mensaje en curso: índice del bloque → id del elemento.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stream { pub message_id: Option<String>, pub blocks: BTreeMap<u32, String> }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcessState { Starting, Ready, Exited, Failed }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatState {
    pub items: Vec<ChatItem>,
    /// Mensajes enviados cuya respuesta no ha terminado.
    pub pending_turns: usize,
    /// Mensajes aún no consumidos; Claude puede agrupar varios en un solo turno.
    pub pending_message_ids: Vec<String>,
    /// Envíos ya escritos cuya interrupción aún espera el terminal del proveedor.
    pub interrupted_message_ids: Vec<String>,
    pub active_message_ids: Vec<String>,
    /// Terminales ya recibidos: una notificación tardía no vuelve a abrirlos.
    pub completed_turn_ids: Vec<String>,
    pub last_completion: Option<ChatCompletion>,
    /// Inicio de los elementos de la respuesta en curso, sin los de turnos anteriores.
    pub turn_item_start: Option<usize>,
    pub turn_started_at: Option<u64>,
    /// Conversación del proveedor (sesión de Claude Code o hilo de Codex).
    pub session_id: Option<String>,
    /// Turno en curso, cuando el proveedor lo identifica (Codex).
    pub turn_id: Option<String>,
    /// Diff neto del turno, cuando el proveedor lo informa.
    pub turn_diff: Option<String>,
    /// Modelo real en uso (id completo).
    pub model: Option<String>,
    /// Modelos que ofrece el CLI, con su descripción y sus niveles de esfuerzo.
    pub models: Vec<ModelInfo>,
    /// Modelo, esfuerzo y modo elegidos en esta sesión: se repiten al reanudar el proceso.
    pub model_choice: Option<String>,
    pub effort: Option<String>,
    pub effort_choice: Option<String>,
    /// Velocidad rápida: Fast mode en Claude Code, nivel de servicio prioritario en Codex.
    pub fast: bool,
    pub fast_choice: Option<bool>,
    pub permission_mode: Option<String>,
    pub mode_choice: Option<String>,
    /// Comandos `/`, subagentes y skills que ofrece el asistente.
    pub commands: Vec<CommandInfo>,
    pub agents: Vec<AgentInfo>,
    pub skills: Vec<SkillInfo>,
    /// Contexto en uso y tamaño de la ventana, si se conocen.
    pub usage: Option<ContextUsage>,
    /// Uso del plan de la cuenta (sesión de 5 horas, semana…), si el asistente lo da.
    pub plan: Option<PlanUsage>,
    #[serde(with = "crate::json::number::option")]
    pub cost_usd: Option<f64>,
    /// Consumo informado por la API en esta conversación; no es el saldo de la cuenta.
    pub api_usage: Option<ApiUsage>,
    /// Consumo al empezar la respuesta en curso; la diferencia es el de la respuesta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_usage_base: Option<ApiUsage>,
    pub stream: Stream,
    /// Mensajes que el CLI confirmó que sobrevivían a una interrupción.
    pub queued_after_interrupt: Option<Vec<String>>,
    /// Elementos del principio que vienen del historial guardado.
    pub history_count: usize,
    pub process: ProcessState,
    pub exit_code: Option<i32>,
    pub stderr: Vec<String>,
}

/// Un mensaje que ya leyó el asistente desde la cola.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedRead { pub id: String, pub text: String, pub previews: Vec<String> }

/// Acciones que entienden todos los proveedores.
#[derive(Debug, Clone, PartialEq)]
pub enum BaseAction {
    Send { id: String, text: String, previews: Vec<String>, now: u64 },
    /// Un envío local cancelado antes de que el proveedor confirme su recepción.
    CancelSend { id: String },
    /// Conserva la atribución de un envío ya escrito hasta que llegue su terminal.
    InterruptSend { id: String },
    QueuedRead { messages: Vec<QueuedRead> },
    BindTurn { id: String, turn_id: String },
    /// Conserva el prefijo anterior al mensaje reemplazado, en la conversación regenerada.
    Rewind { id: String, session_id: String },
    Answer { id: String, allowed: bool },
    Notice { id: String, tone: Tone, text: String },
    Model(String),
    Effort(String),
    Fast(bool),
    Mode(String),
    /// Conversación nueva: vacía el hilo y conserva modelo, modo y catálogos.
    Reset,
    Spawned,
    SpawnFailed { message: String },
    Stderr(String),
    Exit(Option<i32>),
}

/// Un modelo guardado es un identificador del CLI, nunca argumentos ni texto de control.
pub fn normalize_model_choice(value: Option<&str>) -> Option<String> {
    let value = trim(value?);
    let valid = !value.is_empty() && len16(value) <= 256 && !value.chars().any(|letter| is_space(letter) || letter <= '\u{1f}' || letter == '\u{7f}');
    valid.then(|| value.to_string())
}

pub const EFFORTS: [&str; 8] = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

/// Solo niveles reconocidos del protocolo, nunca argumentos ni opciones arbitrarias.
pub fn normalize_effort_choice(value: Option<&str>) -> Option<String> {
    let value = trim(value?);
    EFFORTS.contains(&value).then(|| value.to_string())
}

/// Cierra los textos que seguían llegando por partes.
pub fn finalize(items: &mut [ChatItem]) {
    for item in items { if let ChatItem::Text(text) | ChatItem::Thinking(text) = item { text.done = true; } }
}

/// Aviso nuevo, salvo que acabe de mostrarse el mismo.
pub fn add_notice(items: &mut Vec<ChatItem>, tone: Tone, value: &str, prefix: &str) {
    let recent = items.iter().rev().take(6).any(|item| matches!(item, ChatItem::Notice(notice) if notice.text == value));
    if !recent { items.push(ChatItem::notice(format!("{prefix}-{}", items.len()), tone, value)); }
}

impl ChatState {
    /// Estado inicial con las elecciones guardadas antes de arrancar el proceso.
    pub fn new(mode: Option<&str>, model: Option<&str>, effort: Option<&str>, fast: Option<bool>) -> Self {
        let effort = normalize_effort_choice(effort);
        Self {
            items: Vec::new(), pending_turns: 0, pending_message_ids: Vec::new(), interrupted_message_ids: Vec::new(), active_message_ids: Vec::new(),
            completed_turn_ids: Vec::new(), last_completion: None, turn_item_start: None, turn_started_at: None, session_id: None, turn_id: None,
            turn_diff: None, model: None, models: Vec::new(), model_choice: normalize_model_choice(model), effort: effort.clone(), effort_choice: effort,
            fast: fast == Some(true), fast_choice: fast, permission_mode: mode.map(str::to_string), mode_choice: mode.map(str::to_string),
            commands: Vec::new(), agents: Vec::new(), skills: Vec::new(), usage: None, plan: None, cost_usd: None, api_usage: None, turn_usage_base: None,
            stream: Stream::default(), queued_after_interrupt: None, history_count: 0, process: ProcessState::Starting, exit_code: None, stderr: Vec::new(),
        }
    }

    /// Solo atribuye terminales a envíos aún pendientes, nunca a turnos reproducidos.
    pub fn live_completion(&self, id: &str, status: CompletionStatus, message_ids: &[String]) -> Option<ChatCompletion> {
        let mut seen = HashSet::new();
        let consumed: Vec<String> = message_ids.iter().filter(|id| self.pending_message_ids.contains(id) && seen.insert(id.as_str())).cloned().collect();
        let previous = self.last_completion.as_ref();
        if consumed.is_empty() || previous.is_some_and(|last| last.id == id) { return previous.cloned(); }
        let status = if consumed.iter().any(|id| self.interrupted_message_ids.contains(id)) { CompletionStatus::Interrupted } else { status };
        // Un resultado contradictorio posterior no convierte una cancelación o fallo en éxito.
        if status == CompletionStatus::Completed && previous.is_some_and(|last| last.status != CompletionStatus::Completed
            && consumed.iter().any(|id| last.message_ids.contains(id))) { return previous.cloned(); }
        let from = self.turn_item_start.unwrap_or(self.history_count).min(self.items.len());
        let item_ids = self.items[from..].iter()
            .filter(|item| matches!(item, ChatItem::Text(_) | ChatItem::Thinking(_) | ChatItem::Tool(_) | ChatItem::Permission(_)))
            .map(|item| item.id().to_string()).collect();
        Some(ChatCompletion { id: id.to_string(), status, message_ids: consumed, item_ids })
    }

    /// Acciones comunes; cada proveedor añade las suyas encima.
    pub fn apply(&mut self, action: BaseAction) {
        match action {
            BaseAction::QueuedRead { messages } => {
                let mut ids: HashSet<String> = self.items.iter().map(|item| item.id().to_string()).collect();
                for message in messages {
                    if !ids.insert(message.id.clone()) { continue; }
                    self.items.push(ChatItem::User(UserItem { id: message.id, text: message.text, images: message.previews.len(), previews: message.previews,
                        provider_turn_id: None, from_queue: Some(true), at: None }));
                }
            }
            BaseAction::Send { id, text, previews, now } => {
                if self.pending_message_ids.contains(&id) { return; }
                self.turn_item_start.get_or_insert(self.items.len() + 1);
                self.items.push(ChatItem::User(UserItem { id: id.clone(), text, images: previews.len(), previews, provider_turn_id: None, from_queue: None, at: None }));
                self.pending_turns += 1;
                let pending = &self.pending_message_ids;
                self.interrupted_message_ids.retain(|id| pending.contains(id));
                if let Some(queued) = &mut self.queued_after_interrupt { queued.push(id.clone()); }
                self.pending_message_ids.push(id);
                self.turn_started_at.get_or_insert(now);
            }
            BaseAction::BindTurn { id, turn_id } => {
                for item in &mut self.items {
                    if let ChatItem::User(user) = item { if user.id == id { user.provider_turn_id = Some(turn_id.clone()); } }
                }
            }
            BaseAction::CancelSend { id } => {
                if !self.pending_message_ids.contains(&id) { return; }
                self.last_completion = self.live_completion(&format!("cancel:{id}"), CompletionStatus::Interrupted, std::slice::from_ref(&id));
                for ids in [&mut self.pending_message_ids, &mut self.interrupted_message_ids, &mut self.active_message_ids] { ids.retain(|other| *other != id); }
                if let Some(queued) = &mut self.queued_after_interrupt { queued.retain(|other| *other != id); }
                self.pending_turns = self.pending_turns.min(self.pending_message_ids.len());
                if self.pending_message_ids.is_empty() { self.turn_item_start = None; self.turn_started_at = None; }
            }
            BaseAction::InterruptSend { id } => {
                if !self.pending_message_ids.contains(&id) || self.interrupted_message_ids.contains(&id) { return; }
                self.last_completion = self.live_completion(&format!("cancel:{id}"), CompletionStatus::Interrupted, std::slice::from_ref(&id));
                self.interrupted_message_ids.push(id);
            }
            BaseAction::Rewind { id, session_id } => {
                let Some(index) = self.items.iter().position(|item| item.as_user().is_some_and(|user| user.id == id)) else { return };
                self.items.truncate(index);
                self.history_count = self.history_count.min(index);
                self.session_id = Some(session_id);
                self.pending_turns = 0;
                for ids in [&mut self.pending_message_ids, &mut self.interrupted_message_ids, &mut self.active_message_ids, &mut self.completed_turn_ids] { ids.clear(); }
                (self.turn_started_at, self.turn_item_start) = (None, None);
                (self.turn_id, self.turn_diff, self.last_completion) = (None, None, None);
                (self.usage, self.cost_usd, self.api_usage) = (None, None, None);
                (self.stream, self.queued_after_interrupt) = (Stream::default(), None);
            }
            BaseAction::Answer { id, allowed } => {
                for item in &mut self.items {
                    if let ChatItem::Permission(permission) = item {
                        if permission.id == id { permission.state = if allowed { Decision::Allowed } else { Decision::Denied }; }
                    }
                }
            }
            BaseAction::Notice { id, tone, text } => self.items.push(ChatItem::notice(id, tone, text)),
            BaseAction::Model(model) => {
                if let Some(known) = self.models.iter().find(|known| known.value == model) { self.model = Some(known.resolved_model.clone()); }
                self.model_choice = Some(model);
            }
            BaseAction::Effort(effort) => { self.effort = Some(effort.clone()); self.effort_choice = Some(effort); }
            BaseAction::Fast(fast) => { self.fast = fast; self.fast_choice = Some(fast); }
            BaseAction::Mode(mode) => { self.permission_mode = Some(mode.clone()); self.mode_choice = Some(mode); }
            BaseAction::Reset => {
                let old = std::mem::replace(self, Self::new(None, None, None, None));
                *self = Self {
                    process: old.process, models: old.models, model: old.model, model_choice: old.model_choice, effort: old.effort, effort_choice: old.effort_choice,
                    fast: old.fast, fast_choice: old.fast_choice, permission_mode: old.permission_mode, mode_choice: old.mode_choice, commands: old.commands,
                    agents: old.agents, skills: old.skills, plan: old.plan, ..Self::new(None, None, None, None)
                };
            }
            BaseAction::Spawned => {
                self.process = ProcessState::Ready;
                self.exit_code = None;
                self.stderr.clear();
                if self.last_completion.as_ref().is_some_and(|last| last.status != CompletionStatus::Interrupted) { self.last_completion = None; }
                if self.pending_turns == 0 { self.turn_item_start = None; }
            }
            BaseAction::SpawnFailed { message } => {
                let pending = self.pending_message_ids.clone();
                self.last_completion = self.live_completion(&format!("spawn:{}", ids_json(&pending)), CompletionStatus::Failed, &pending);
                self.items.push(ChatItem::notice(format!("f-{}", self.items.len()), Tone::Error, message));
                self.process = ProcessState::Failed;
                self.close_turn();
            }
            BaseAction::Stderr(line) => {
                self.stderr.push(line);
                let extra = self.stderr.len().saturating_sub(40);
                self.stderr.drain(..extra);
            }
            BaseAction::Exit(code) => {
                // Las peticiones pendientes ya no pueden responderse.
                finalize(&mut self.items);
                for item in &mut self.items {
                    match item {
                        ChatItem::Permission(permission) if permission.state == Decision::Pending => permission.state = Decision::Denied,
                        ChatItem::Tool(tool) if tool.status == ToolStatus::Running => tool.status = ToolStatus::Error,
                        _ => {}
                    }
                }
                let pending = self.pending_message_ids.clone();
                let status = if code.is_some_and(|code| code != 0) { CompletionStatus::Failed } else { CompletionStatus::Interrupted };
                self.last_completion = self.live_completion(&format!("exit:{}", ids_json(&pending)), status, &pending);
                self.process = ProcessState::Exited;
                self.exit_code = code;
                self.close_turn();
                self.queued_after_interrupt = None;
            }
        }
    }

    /// Ya no queda ningún envío esperando respuesta.
    fn close_turn(&mut self) {
        self.pending_turns = 0;
        self.pending_message_ids.clear();
        self.active_message_ids.clear();
        (self.turn_started_at, self.turn_id, self.turn_item_start) = (None, None, None);
    }
}

fn ids_json(ids: &[String]) -> String { serde_json::to_string(ids).unwrap_or_default() }

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fresh() -> ChatState { ChatState::new(None, None, None, None) }

    fn run(mut state: ChatState, actions: impl IntoIterator<Item = BaseAction>) -> ChatState {
        for action in actions { state.apply(action); }
        state
    }

    fn send(id: &str) -> BaseAction { BaseAction::Send { id: id.into(), text: format!("texto de {id}"), previews: vec![], now: 100 } }

    fn cancel(id: &str) -> BaseAction { BaseAction::CancelSend { id: id.into() } }

    fn interrupt(id: &str) -> BaseAction { BaseAction::InterruptSend { id: id.into() } }

    fn rewind(id: &str, session: &str) -> BaseAction { BaseAction::Rewind { id: id.into(), session_id: session.into() } }

    fn read(messages: &[(&str, &str)]) -> BaseAction {
        BaseAction::QueuedRead { messages: messages.iter().map(|(id, text)| QueuedRead { id: (*id).into(), text: (*text).into(), previews: vec!["data:image/png;base64,AAAA".into()] }).collect() }
    }

    fn user(id: &str) -> ChatItem {
        ChatItem::User(UserItem { id: id.into(), text: "mensaje".into(), images: 0, previews: vec![], provider_turn_id: None, from_queue: None, at: None })
    }

    fn tool(id: &str, status: ToolStatus) -> ChatItem {
        ChatItem::Tool(ToolItem { id: id.into(), name: "Edit".into(), input: Json::new(), status, output: None, patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None })
    }

    fn text(id: &str, done: bool) -> ChatItem { ChatItem::Text(TextItem { id: id.into(), message_id: id.into(), text: "respuesta".into(), done }) }

    fn permission(id: &str) -> ChatItem {
        ChatItem::Permission(PermissionItem { id: id.into(), tool_name: "Bash".into(), tool_use_id: None, input: Json::new(), description: String::new(), suggestions: vec![],
            state: Decision::Pending, patch: None, request: None })
    }

    fn turn(id: &str) -> ChatItem { ChatItem::Turn(TurnItem { id: id.into(), duration_ms: 1000, diff: None, started_at: None, ended_at: None, usage: None }) }

    fn ids(state: &ChatState) -> Vec<&str> { state.items.iter().map(ChatItem::id).collect() }

    #[test]
    fn a_saved_model_is_an_identifier_and_an_effort_a_known_level() {
        let long = "a".repeat(257);
        for wrong in ["", " ", &long, "opus --extra", "opus\0", "modelo\targumento", "a\u{feff}b", "a\u{7f}"] { assert_eq!(normalize_model_choice(Some(wrong)), None, "{wrong:?}"); }
        assert_eq!(normalize_model_choice(None), None);
        for (value, expected) in [("  opus  ", "opus"), ("provider/model:version", "provider/model:version"), ("\u{feff}opus\u{a0}", "opus")] {
            assert_eq!(normalize_model_choice(Some(value)).as_deref(), Some(expected));
        }
        for level in EFFORTS { assert_eq!(normalize_effort_choice(Some(level)).as_deref(), Some(level)); }
        for wrong in ["", "HIGH", "high --extra", "constructor"] { assert_eq!(normalize_effort_choice(Some(wrong)), None); }
    }

    #[test]
    fn the_initial_state_carries_the_choices_made_before_the_process_starts() {
        let state = ChatState::new(Some("plan"), Some("opus"), Some(" high "), Some(true));
        assert_eq!(serde_json::to_value(&state).unwrap(), json!({
            "items": [], "pendingTurns": 0, "pendingMessageIds": [], "interruptedMessageIds": [], "activeMessageIds": [], "completedTurnIds": [], "lastCompletion": null,
            "turnItemStart": null, "turnStartedAt": null, "sessionId": null, "turnId": null, "turnDiff": null, "model": null, "models": [], "modelChoice": "opus", "effort": "high",
            "effortChoice": "high", "fast": true, "fastChoice": true, "permissionMode": "plan", "modeChoice": "plan", "commands": [], "agents": [], "skills": [], "usage": null,
            "plan": null, "costUsd": null, "apiUsage": null, "stream": { "messageId": null, "blocks": {} }, "queuedAfterInterrupt": null, "historyCount": 0, "process": "starting",
            "exitCode": null, "stderr": [] }));
        assert_eq!(serde_json::from_value::<ChatState>(serde_json::to_value(&state).unwrap()).unwrap(), state);
        assert_eq!((fresh().effort_choice, fresh().fast, fresh().fast_choice), (None, false, None));
    }

    #[test]
    fn sending_opens_a_turn_once() {
        let image = BaseAction::Send { id: "u1".into(), text: String::new(), previews: vec!["data:image/png;base64,AAAA".into()], now: 5 };
        let state = run(fresh(), [image, send("u2"), send("u2")]);
        assert_eq!(serde_json::to_value(&state.items[0]).unwrap(), json!({ "kind": "user", "id": "u1", "text": "", "images": 1, "previews": ["data:image/png;base64,AAAA"] }));
        assert_eq!((ids(&state), state.pending_turns, state.turn_item_start, state.turn_started_at), (vec!["u1", "u2"], 2, Some(1), Some(5)));
        let bound = run(state, [BaseAction::BindTurn { id: "u1".into(), turn_id: "provider-turn".into() }]);
        assert_eq!(bound.items.iter().filter_map(ChatItem::as_user).map(|user| user.provider_turn_id.as_deref()).collect::<Vec<_>>(), [Some("provider-turn"), None]);
    }

    #[test]
    fn editing_a_message_keeps_what_came_before_and_the_choices() {
        let state = ChatState { process: ProcessState::Ready, session_id: Some("old".into()), model_choice: Some("modelo".into()), mode_choice: Some("full".into()), fast_choice: Some(true),
            items: vec![user("a"), tool("t1", ToolStatus::Done), turn("done1"), user("b"), tool("t2", ToolStatus::Done), turn("done2"), user("c")],
            history_count: 7, usage: Some(ContextUsage { used: 100, window: Some(200), ..Default::default() }), turn_diff: Some("old diff".into()), ..fresh() };
        assert_eq!(run(state.clone(), [rewind("missing", "new")]), state);
        assert_eq!(run(state.clone(), [rewind("t1", "new")]), state, "solo se vuelve a un mensaje de la persona");
        let state = run(state, [rewind("b", "new")]);
        assert_eq!((ids(&state), state.session_id.as_deref(), state.history_count), (vec!["a", "t1", "done1"], Some("new"), 3));
        assert_eq!((&state.usage, &state.turn_diff), (&None, &None));
        assert_eq!((state.model_choice.as_deref(), state.mode_choice.as_deref(), state.fast_choice), (Some("modelo"), Some("full"), Some(true)));
        let state = run(state, [send("edited")]);
        assert_eq!((state.items.last().map(ChatItem::id), state.pending_turns), (Some("edited"), 1));
        assert!(run(state, [rewind("a", "fresh")]).items.is_empty());
    }

    #[test]
    fn queued_messages_appear_once_and_do_not_touch_the_turn() {
        for busy in [false, true] {
            let mut state = fresh();
            if busy {
                state = ChatState { active_message_ids: vec!["sent".into()], turn_id: Some("active-turn".into()), completed_turn_ids: vec!["older-turn".into()],
                    queued_after_interrupt: Some(vec!["sent".into()]), ..run(state, [send("sent")]) };
            }
            let next = run(state.clone(), [read(&[("first", "uno"), ("second", "dos"), ("first", "repetido")])]);
            assert_eq!(ChatState { items: state.items.clone(), ..next.clone() }, state);
            assert_eq!(serde_json::to_value(&next.items[state.items.len()..]).unwrap(), json!([
                { "kind": "user", "id": "first", "text": "uno", "images": 1, "previews": ["data:image/png;base64,AAAA"], "fromQueue": true },
                { "kind": "user", "id": "second", "text": "dos", "images": 1, "previews": ["data:image/png;base64,AAAA"], "fromQueue": true }]));
            assert_eq!(run(next.clone(), [read(&[("first", "no sustituye lo entregado")])]), next);
        }
    }

    #[test]
    fn a_cancelled_send_is_settled_once_and_alone() {
        let cancelled = run(fresh(), [send("cancelled"), cancel("cancelled")]);
        assert_eq!((cancelled.pending_turns, cancelled.turn_started_at, cancelled.turn_item_start), (0, None, None));
        let completion = cancelled.last_completion.clone().unwrap();
        assert_eq!((completion.id.as_str(), completion.status, completion.message_ids), ("cancel:cancelled", CompletionStatus::Interrupted, vec!["cancelled".to_string()]));
        assert_eq!(run(cancelled.clone(), [cancel("cancelled")]), cancelled);
        assert_eq!(cancelled.live_completion("late", CompletionStatus::Completed, &["cancelled".into()]), cancelled.last_completion, "un éxito tardío ya no es de nadie");
        let state = run(cancelled, [send("remaining"), cancel("cancelled")]);
        assert_eq!((state.pending_message_ids, state.pending_turns), (vec!["remaining".to_string()], 1));
    }

    #[test]
    fn a_result_belongs_to_the_sends_still_pending() {
        let mut state = run(fresh(), [send("u1"), send("u2"), interrupt("u2"), interrupt("u2")]);
        assert_eq!((state.pending_message_ids.len(), state.interrupted_message_ids.clone()), (2, vec!["u2".to_string()]));
        state.items.extend([text("t", true), tool("e", ToolStatus::Done), ChatItem::notice("n", Tone::Info, "aviso"), permission("p")]);
        let done = |state: &ChatState, id: &str, messages: &[&str]| state.live_completion(id, CompletionStatus::Completed, &messages.iter().map(|id| id.to_string()).collect::<Vec<_>>());
        let completion = done(&state, "r1", &["u1", "u1", "otro"]).unwrap();
        assert_eq!((completion.status, completion.message_ids), (CompletionStatus::Completed, vec!["u1".to_string()]));
        assert_eq!(completion.item_ids, ["t", "e", "p"], "solo lo que hizo el asistente desde el envío");
        assert_eq!(done(&state, "r2", &["u1", "u2"]).unwrap().status, CompletionStatus::Interrupted);
        assert_eq!(done(&state, "cancel:u2", &["u1"]), state.last_completion, "un identificador repetido no da otro resultado");
        assert_eq!(done(&state, "r3", &["otro"]), state.last_completion);
        // Un resultado contradictorio posterior no convierte un fallo en éxito.
        state.interrupted_message_ids.clear();
        state.last_completion = Some(ChatCompletion { id: "r1".into(), status: CompletionStatus::Failed, message_ids: vec!["u1".into()], item_ids: vec![] });
        assert_eq!(done(&state, "r2", &["u1"]), state.last_completion);
        assert_eq!(done(&state, "r2", &["u2"]).unwrap().status, CompletionStatus::Completed);
    }

    #[test]
    fn the_process_lifecycle_closes_what_can_no_longer_be_answered() {
        let mut state = run(fresh(), [BaseAction::Spawned, send("u1")]);
        assert_eq!(state.process, ProcessState::Ready);
        state.items.extend([text("t", false), tool("e", ToolStatus::Running), permission("p1")]);
        let state = run(state, [BaseAction::Stderr("Error: not logged in".into()), BaseAction::Exit(Some(1))]);
        assert_eq!((state.process, state.exit_code, state.stderr.clone()), (ProcessState::Exited, Some(1), vec!["Error: not logged in".to_string()]));
        assert!(matches!(&state.items[1..], [ChatItem::Text(text), ChatItem::Tool(tool), ChatItem::Permission(permission)]
            if text.done && tool.status == ToolStatus::Error && permission.state == Decision::Denied));
        assert_eq!((state.pending_turns, state.pending_message_ids.len(), state.turn_started_at), (0, 0, None));
        let completion = state.last_completion.clone().unwrap();
        assert_eq!((completion.id.as_str(), completion.status), (r#"exit:["u1"]"#, CompletionStatus::Failed));
        assert_eq!(run(state, [BaseAction::Spawned]).last_completion, None, "un fallo anterior no se arrastra al proceso nuevo");
        let stopped = run(fresh(), [send("u1"), BaseAction::Exit(None)]);
        assert_eq!(stopped.last_completion.as_ref().map(|last| last.status), Some(CompletionStatus::Interrupted));
        assert_eq!(run(stopped.clone(), [BaseAction::Spawned]).last_completion, stopped.last_completion);
        let failed = run(fresh(), [send("u1"), BaseAction::SpawnFailed { message: "No se encontró claude".into() }]);
        assert_eq!((failed.process, failed.pending_turns, ids(&failed)), (ProcessState::Failed, 0, vec!["u1", "f-1"]));
        assert_eq!(failed.last_completion.unwrap().id, r#"spawn:["u1"]"#);
        let noisy = run(fresh(), (0..50).map(|line| BaseAction::Stderr(line.to_string())));
        assert_eq!((noisy.stderr.len(), noisy.stderr[0].as_str()), (40, "10"));
    }

    #[test]
    fn a_new_conversation_keeps_the_choices_and_the_catalogs() {
        let model = ModelInfo { value: "opus".into(), resolved_model: "claude-opus-5-5".into(), ..Default::default() };
        let mut state = ChatState { process: ProcessState::Ready, models: vec![model], session_id: Some("s".into()), history_count: 1, cost_usd: Some(1.5),
            skills: vec![SkillInfo { name: "pdf".into(), description: String::new(), path: String::new() }], ..fresh() };
        state = run(state, [BaseAction::Model("opus".into()), BaseAction::Effort("max".into()), BaseAction::Fast(true), BaseAction::Mode("plan".into()), send("u1")]);
        assert_eq!((state.model.as_deref(), state.model_choice.as_deref()), (Some("claude-opus-5-5"), Some("opus")));
        let reset = run(state.clone(), [BaseAction::Reset]);
        assert_eq!(reset, ChatState { process: ProcessState::Ready, models: state.models.clone(), model: state.model.clone(), skills: state.skills.clone(),
            ..ChatState::new(Some("plan"), Some("opus"), Some("max"), Some(true)) });
        assert_eq!(run(reset, [BaseAction::Model("otro".into())]).model.as_deref(), Some("claude-opus-5-5"), "un modelo desconocido no cambia el que está en uso");
    }

    #[test]
    fn a_notice_just_shown_is_not_repeated() {
        let mut items = vec![user("a")];
        add_notice(&mut items, Tone::Warn, "cuidado", "n");
        add_notice(&mut items, Tone::Warn, "cuidado", "n");
        assert_eq!(items[1..], [ChatItem::notice("n-1", Tone::Warn, "cuidado")]);
        items.extend((0..6).map(|index| user(&index.to_string())));
        add_notice(&mut items, Tone::Warn, "cuidado", "x");
        assert_eq!(items.last().map(ChatItem::id), Some("x-8"));
    }
}
