//! Lo que guarda la pestaña de una sala (`agentRoom` en `config.json`) y las reglas que salen de ello: qué se entrega
//! a cada agente y a quién va un mensaje. De `src/agentRoom.ts`.
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::thread::{ledger_id, normalize_order};
use super::workflow::{unknown_fields, WorkflowAgent};
use crate::chat::permissions::valid_agent_permission;
use crate::chat::ChatItem;
use crate::handoff::{normalize_handoff_reference, sanitize_handoff_text, HandoffReference};
use crate::json::{Fields, Json};
use crate::launch::profiles::{valid_acp_id, valid_conversation_id};
use crate::queue::{QueueDispatch, QueueReceipt, QueueSnapshot, QueuedMessage};
use crate::session::Provider;
use crate::text::{script_regex, trim};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoomRole { Planner, Executor }

impl RoomRole {
    pub const BOTH: [Self; 2] = [Self::Planner, Self::Executor];
    pub fn name(self) -> &'static str { match self { Self::Planner => "planner", Self::Executor => "executor" } }
    /// Cómo se llama en los textos para la persona.
    pub fn label(self) -> &'static str { match self { Self::Planner => "Planificador", Self::Executor => "Ejecutor" } }
    pub fn peer(self) -> Self { match self { Self::Planner => Self::Executor, Self::Executor => Self::Planner } }
    /// El papel y el id propio de algo de la sala: `planner::m-1`.
    pub fn split(id: &str) -> Option<(Self, &str)> {
        Self::BOTH.into_iter().find_map(|role| Some((role, id.strip_prefix(role.name())?.strip_prefix("::")?)))
    }
    pub fn own(self, id: &str) -> String { format!("{}::{id}", self.name()) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoomPhase { Idle, Planning, Waiting, Transferring, Executing, Completed, Paused, Failed }

/// Un agente de la sala, con su propia conversación.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomParticipant {
    pub agent: WorkflowAgent,
    pub conversation_id: Option<String>,
    pub mode: Option<String>,
    #[serde(flatten)]
    pub rest: Json,
}

/// Una entrega preparada que todavía no aceptó nadie.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingDelivery {
    pub id: String,
    pub role: RoomRole,
    pub reference: HandoffReference,
    /// Pasa a `delivered` cuando el asistente acepta la entrega. Las de antes no lo llevan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRoom {
    pub id: String,
    pub planner: RoomParticipant,
    pub executor: RoomParticipant,
    pub active: RoomRole,
    pub phase: RoomPhase,
    pub cycle: u64,
    pub pending: Option<PendingDelivery>,
    /// Un chat anterior que hereda la sala: lo gasta el primer mensaje de la persona.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_context: Option<HandoffReference>,
    /// Quién recibe ese chat. El otro reanuda la conversación original y ya lo tiene. Sin valor, el primero que envíe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_role: Option<RoomRole>,
    /// Lo último del hilo que cada uno tiene ya en su conversación: suyo o entregado. Quien no está aquí recibe una vez el
    /// contexto completo; `None` es que lo recibió cuando el hilo estaba vacío.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub delivered: BTreeMap<RoomRole, Option<String>>,
    /// El orden del hilo conjunto, con el papel delante de cada id.
    pub order: Vec<String>,
    pub plan: Option<HandoffReference>,
    pub error: Option<String>,
    /// Lo que guardó otra versión y esta no conoce.
    #[serde(flatten)]
    pub rest: Json,
}

fn valid_id(id: &str) -> bool { (1..=100).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')) }

fn valid_mode(provider: Provider, mode: &str) -> bool {
    match provider {
        Provider::Claude => matches!(mode, "default" | "acceptEdits" | "plan" | "bypassPermissions" | "auto" | "dontAsk" | "manual"),
        Provider::Codex => matches!(mode, "read-only" | "auto" | "plan" | "full"),
        Provider::Trex => matches!(mode, "plan" | "ask" | "auto" | "full"),
        Provider::Antigravity => valid_agent_permission(provider, mode),
    }
}

impl RoomParticipant {
    fn read(raw: &Value, role: RoomRole) -> Option<Self> {
        let value = raw.as_object()?;
        let agent = WorkflowAgent::read(value.field("agent"))?;
        // Hay que decir que no tiene conversación: una sala sin ese campo está a medias.
        let conversation_id = match value.get("conversationId")? {
            Value::Null => None,
            Value::String(id) if if agent.provider == Provider::Antigravity { valid_acp_id(id) } else { valid_conversation_id(id) } => Some(id.clone()),
            _ => return None,
        };
        let mode = match value.field("mode") {
            Value::Null => (role == RoomRole::Planner).then(|| "plan".to_string()),
            Value::String(mode) if valid_mode(agent.provider, mode) => Some(mode.clone()),
            _ => return None,
        };
        Some(Self { agent, conversation_id, mode, rest: unknown_fields(value, &["agent", "conversationId", "mode"]) })
    }
}

/// `null` o un sitio del hilo; lo demás no se puede leer.
fn cursor(value: Option<&Value>) -> Option<Option<String>> {
    match value? { Value::Null => Some(None), Value::String(id) if ledger_id(id) => Some(Some(id.clone())), _ => None }
}

/// Una referencia que hay que poder leer si está; `None` si no.
fn required_reference(value: &Value) -> Option<Option<HandoffReference>> {
    if value.is_null() { return Some(None); }
    normalize_handoff_reference(value).filter(|reference| valid_id(&reference.id)).map(Some)
}

/// La sala guardada, si está completa. `None`: no se puede abrir.
pub fn normalize_agent_room(raw: &Value) -> Option<AgentRoom> {
    const KNOWN: [&str; 13] = ["id", "planner", "executor", "active", "phase", "cycle", "pending", "setupContext", "setupRole", "delivered", "order", "plan", "error"];
    let value = raw.as_object()?;
    let role = |raw: &Value| serde_json::from_value::<RoomRole>(raw.clone()).ok();
    let id = value.field("id").as_str().filter(|id| valid_id(id))?.to_string();
    let (active, phase) = (role(value.field("active"))?, serde_json::from_value(value.field("phase").clone()).ok()?);
    let cycle = value.number("cycle").filter(|cycle| cycle.fract() == 0.0 && (0.0..(1u64 << 53) as f64).contains(cycle))? as u64;
    let order: Vec<&str> = value.field("order").as_array()?.iter().filter_map(Value::as_str).collect();
    let (planner, executor) = (RoomParticipant::read(value.field("planner"), RoomRole::Planner)?, RoomParticipant::read(value.field("executor"), RoomRole::Executor)?);
    let pending = match value.field("pending") {
        Value::Null => None,
        pending => Some(PendingDelivery {
            id: pending.field("id").as_str().filter(|id| valid_id(id))?.to_string(), role: role(pending.field("role"))?,
            reference: required_reference(pending.field("reference"))??, cursor: cursor(pending.get("cursor")),
        }),
    };
    // Un sitio que no se puede leer solo cuesta una entrega completa; nunca invalida la sala.
    let delivered = RoomRole::BOTH.into_iter().filter_map(|role| Some((role, cursor(value.record("delivered")?.get(role.name()))?))).collect();
    Some(AgentRoom {
        id, planner, executor, active, phase, cycle, pending, setup_context: required_reference(value.field("setupContext"))?, setup_role: role(value.field("setupRole")), delivered,
        order: normalize_order(&order), plan: required_reference(value.field("plan")).flatten(),
        error: value.field("error").as_str().map(|error| sanitize_handoff_text(error).chars().take(1200).collect()), rest: unknown_fields(value, &KNOWN),
    })
}

/// Cómo se abre una sala tras cerrar Trex: no reenvía nada, y una entrega que quizá salió se queda para que alguien la revise.
pub fn restore_agent_room(raw: &Value) -> Option<Value> {
    let mut room = normalize_agent_room(raw)?;
    let pending = room.pending.is_some() || room.plan.as_ref().is_some_and(|plan| plan.pending);
    if pending || !matches!(room.phase, RoomPhase::Idle | RoomPhase::Completed | RoomPhase::Failed | RoomPhase::Paused) {
        room.phase = RoomPhase::Paused;
        room.error = Some(if pending { "Entrega pendiente al recuperar la sala. Revisa ambos historiales antes de reanudar; no se ha vuelto a enviar." }
            else { "Sala pausada al recuperar la sesión. Revisa las conversaciones antes de reanudar." }.into());
    }
    Some(json!(room))
}

impl AgentRoom {
    pub fn participant(&self, role: RoomRole) -> &RoomParticipant { match role { RoomRole::Planner => &self.planner, RoomRole::Executor => &self.executor } }
    pub fn participant_mut(&mut self, role: RoomRole) -> &mut RoomParticipant { match role { RoomRole::Planner => &mut self.planner, RoomRole::Executor => &mut self.executor } }
}

// --- La cola conjunta --------------------------------------------------------------------------

/// Lo que espera en la cola de un papel, con el papel delante de cada id.
pub fn room_queue_snapshot(role: RoomRole, snapshot: &QueueSnapshot) -> QueueSnapshot {
    let message = |message: &QueuedMessage| QueuedMessage { id: role.own(&message.id), ..message.clone() };
    QueueSnapshot {
        messages: snapshot.messages.iter().map(message).collect(),
        receipt: snapshot.receipt.as_ref().map(|receipt| QueueReceipt { id: role.own(&receipt.id), messages: receipt.messages.iter().map(message).collect() }),
        outbox: snapshot.outbox.iter().map(|entry| QueueDispatch {
            id: role.own(&entry.id), message: message(&entry.message), predecessors: entry.predecessors.iter().map(|id| role.own(id)).collect(),
        }).collect(),
    }
}

// --- Qué se entrega -----------------------------------------------------------------------------

/// Lo que le falta a un agente antes de trabajar.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomDelivery {
    /// La primera entrega a ese papel, o su conversación es nueva: le falta el contexto desde el principio.
    pub full: bool,
    /// Lo que hay que pasarle: todo si su conversación es nueva; si no, solo lo del otro.
    pub items: Vec<ChatItem>,
    /// Hasta dónde habrá leído cuando acepte la entrega.
    pub cursor: Option<String>,
    /// El otro usó herramientas o cambió archivos desde la última entrega.
    pub peer_work: bool,
}

/// Cada participante conserva su conversación, así que una entrega lleva solo lo que le falta: lo del otro papel después
/// de su sitio. Sin sitio (primera entrega o una sala antigua) o sin historial propio, va una vez el contexto completo.
pub fn room_delivery(room: &AgentRoom, thread: &[ChatItem], role: RoomRole, own_history: bool) -> RoomDelivery {
    let known = room.delivered.get(&role);
    let position: HashMap<&str, usize> = room.order.iter().enumerate().map(|(index, id)| (id.as_str(), index)).collect();
    // Cuántos elementos del hilo leyó ya.
    let read = match known { None => None, Some(None) => Some(0), Some(Some(cursor)) => position.get(cursor.as_str()).map(|at| at + 1) };
    let full = !own_history || read.is_none();
    let theirs = |item: &ChatItem| RoomRole::split(item.id()).is_some_and(|(owner, _)| owner == role.peer());
    let missing = |item: &&ChatItem| !own_history || theirs(item) && (full || position.get(item.id()).copied() >= read);
    let items: Vec<ChatItem> = thread.iter().filter(missing).cloned().collect();
    let peer_work = items.iter().any(|item| theirs(item) && match item {
        ChatItem::Tool(_) => true,
        ChatItem::Turn(turn) => turn.diff.as_ref().is_some_and(|diff| !diff.is_empty()),
        _ => false,
    });
    RoomDelivery { full, items, cursor: room.order.last().cloned(), peer_work }
}

/// La petición de la persona al principio de una entrega, sin el contexto que la acompaña.
pub fn room_request_text(content: &str) -> Option<String> {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^# Solicitud (?:actual del usuario|del usuario)\s*\n+"));
    const ENDS: [&str; 5] = ["## Contexto de la entrega pendiente que se revisa\n", "## Contexto anterior del chat\n", "## Novedades de ", "# Continuidad del proyecto\n", "---\n## Estado del proyecto capturado por TREX\n"];
    let rest = &content[HEADING.find(content)?.end()..];
    let end = rest.match_indices("\n\n").find(|(at, _)| ENDS.iter().any(|end| rest[at + 2..].starts_with(end))).map_or(rest.len(), |(at, _)| at);
    Some(trim(&rest[..end])).filter(|text| !text.is_empty()).map(str::to_string)
}

// --- A quién va un mensaje --------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route { pub plan: bool, pub role: RoomRole, pub text: String }

/// El prefijo que dirige un mensaje, en minúsculas, y lo que viene después.
fn directed(text: &str) -> Option<(String, &str)> {
    static DIRECTED: LazyLock<Regex> = LazyLock::new(|| {
        script_regex(r"^\s*(?i:(/(?:planificar|plan)|@(?:planificador|planner|ejecutor|executor|claude|codex|trex|antigravity)))(?:\s+|$)(\p{any}*)$")
    });
    let found = DIRECTED.captures(text)?;
    Some((found[1].to_lowercase(), found.get(2)?.as_str()))
}

/// Un prefijo solo, sin la tarea.
pub fn is_bare_prefix(text: &str) -> bool { directed(text).is_some_and(|(_, rest)| trim(rest).is_empty()) }

/// Solo los prefijos explícitos cambian el destino; quien llama decide si se puede enviar.
pub fn route_room_message(text: &str, room: &AgentRoom) -> Route {
    let ordinary = || Route { plan: false, role: room.active, text: text.into() };
    let Some((word, rest)) = directed(text).filter(|(_, rest)| !trim(rest).is_empty()) else { return ordinary() };
    let role = match word.as_str() {
        "@ejecutor" | "@executor" => RoomRole::Executor,
        "@claude" | "@codex" | "@trex" | "@antigravity" => {
            let mut matches = RoomRole::BOTH.into_iter().filter(|role| room.participant(*role).agent.provider.name() == &word[1..]);
            match (matches.next(), matches.next()) { (Some(role), None) => role, _ => return ordinary() }
        }
        _ => RoomRole::Planner,
    };
    Route { plan: role == RoomRole::Planner && !matches!(room.phase, RoomPhase::Planning | RoomPhase::Waiting), role, text: trim(rest).into() }
}
