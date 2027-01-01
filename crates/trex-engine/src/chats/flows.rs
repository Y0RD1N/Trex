//! Chats que salen de otro: una sala o un equipo, desde cero o a partir de un chat que ya existe, y la continuación de un
//! trabajo con otra cuenta. De `startWorkflow`, `startTeam` y `continueHandoff` en `src/App.tsx`.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{Chat, Chats, Tab};
use crate::chat::describe::{chat_activity, AgentActivity};
use crate::chat::permissions::{default_agent_permission, valid_agent_permission};
use crate::chat::{normalize_effort_choice, normalize_model_choice, ChatItem};
use crate::config::Project;
use crate::handoff::{create_handoff_context, prepare_handoff, sanitize_handoff_instruction, sanitize_handoff_text, GitSnapshot, HandoffContext, HandoffReference, HandoffSource};
use crate::launch::profiles::{launch_for_profile, target_reason};
use crate::launch::safety::claude_planning_args;
use crate::room::RoomRole;
use crate::session::Provider;
use crate::team::model::{normalize_agent_team, team_configuration_text, TeamRole, TeamSetup};

/// Lo que la persona eligió para un agente. Sin modo, el de su función.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seat {
    pub profile: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub fast: Option<bool>,
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamSeat {
    pub id: String,
    pub name: String,
    pub role: TeamRole,
    pub instructions: String,
    #[serde(flatten)]
    pub seat: Seat,
}

/// Quién planea y quién hace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Plan {
    Room { planner: Seat, executor: Seat },
    Team { master: TeamSeat, workers: Vec<TeamSeat>, #[serde(default)] budget: Value },
}

/// El contexto de un chat, guardado y listo para otra cuenta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Packed { pub id: String, pub content: String, pub message_count: usize, pub truncated: bool, pub images_omitted: usize }

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HandOff { pub chat: String, pub package: String, pub profile: String, pub model: Option<String>, pub instruction: String }

/// El chat del que sale otro, como estaba al empezar.
struct Origin { chat: Arc<Chat>, tab: Tab, context: HandoffContext, items: Vec<String> }

const CHANGED: &str = "Este chat cambió mientras configurabas el equipo. Espera a que termine y vuelve a intentarlo.";
const NO_PROJECT: &str = "El proyecto ya no está disponible.";

fn idle(chat: &Chat) -> bool { chat.session().read(|state| chat_activity(state) == AgentActivity::Idle) }

/// Por qué no se puede sacar otro chat de este ahora; nada si se puede.
fn unsettled(chat: &Chat) -> Option<&'static str> {
    let queue = chat.session().queue();
    let spoken = || chat.session().read(|state| state.items.iter().any(|item| matches!(item, ChatItem::User(_) | ChatItem::Text(_))));
    if !idle(chat) { return Some("Espera a que termine la respuesta o detenla antes de continuar en otro perfil."); }
    if chat.carried().is_some() { return Some("Espera a que termine de entregarse el contexto."); }
    if !queue.ready() { return Some("Cargando los mensajes pendientes de esta conversación."); }
    if queue.inspect(|queue| !queue.messages.is_empty() || queue.receipt.is_some() || !queue.outbox.is_empty()) { return Some("Lee o cancela los mensajes en cola antes de cambiar de asistente."); }
    (!spoken()).then_some("Envía un mensaje para poder continuar este trabajo con otro asistente.")
}

fn reference(id: String, label: &str) -> HandoffReference { HandoffReference { id, source_label: label.into(), pending: false, instruction: None } }

/// Los argumentos de un agente de un grupo: su modo lo pone el grupo, no el perfil.
fn without_mode(provider: Provider, args: Option<String>, shell: &str) -> Result<Option<String>, String> {
    if provider != Provider::Claude { return Ok(args); }
    claude_planning_args(args.as_deref(), cfg!(windows) && shell != "wsl", false, false)
}

impl Chats {
    fn origin(&self, id: &str) -> Result<Origin, String> {
        let chat = self.get(id).ok_or("Ese chat ya no está abierto.")?;
        if chat.group().is_some() { return Err("Este chat ya es de varios agentes.".into()); }
        if let Some(reason) = unsettled(&chat) { return Err(reason.into()); }
        let tab = chat.tab();
        let project = self.project(&tab.project_id).ok_or(NO_PROJECT)?;
        let source = HandoffSource { session_id: tab.id.clone(), provider: tab.provider, profile_id: tab.launch.profile_id.clone(), profile_name: tab.agent().into(), title: tab.title.clone(),
            project_id: project.id, project_name: project.name, cwd: tab.workspace.clone().unwrap_or(project.path) };
        let now = self.backend().now();
        let (context, items) = chat.session().read(|state| (create_handoff_context(&state.items, &source, now), state.items.iter().map(|item| item.id().to_string()).collect()));
        Ok(Origin { chat, tab, context, items })
    }

    /// Guarda el contexto de un chat para seguirlo con otra cuenta. Quien siga no tendrá este historial: lleva también las
    /// diferencias pendientes.
    pub async fn pack(&self, chat: &str) -> Result<Packed, String> {
        let context = self.origin(chat)?.context;
        let prepared = prepare_handoff(&**self.backend(), &context, GitSnapshot::Full).await.map_err(|error| error.to_string())?;
        Ok(Packed { id: prepared.id, content: prepared.content, message_count: context.message_count, truncated: context.truncated, images_omitted: context.images_omitted })
    }

    /// Sigue un chat en otro nuevo, con otra cuenta. El original se queda como está.
    pub fn hand_off(self: &Arc<Self>, HandOff { chat, package, profile, model, instruction }: HandOff) -> Result<Arc<Chat>, String> {
        const GONE: &str = "El proyecto o el perfil ya no está disponible.";
        let source = self.get(&chat).ok_or("Ese chat ya no está abierto.")?;
        let (tab, settings) = (source.tab(), self.settings());
        let profile = self.profiles().into_iter().find(|known| known.id == profile).ok_or(GONE)?;
        self.project(&tab.project_id).ok_or(GONE)?;
        if let Some(reason) = target_reason(&profile, tab.launch.profile_id.as_deref(), &settings) { return Err(reason.into()); }
        if !idle(&source) { return Err("Detén la respuesta del origen antes de continuar.".into()); }
        let label = tab.agent();
        let mut next = Tab::new(self.new_session_id(), &tab.project_id, &profile, &settings, format!("{} · continuación de {label}", profile.name), self.backend().now());
        // Sigue en la misma carpeta, aunque sea un worktree.
        (next.model, next.workspace) = (normalize_model_choice(model.as_deref()), tab.workspace.clone());
        next.rest.insert("handoff".into(), json!(HandoffReference { pending: true, instruction: Some(sanitize_handoff_instruction(&instruction)), ..reference(package, label) }));
        let next = self.start(next).ok_or(GONE)?;
        next.carry();
        self.opened(&next);
        Ok(next)
    }

    /// Abre una sala o un equipo, o convierte en uno el chat `source`, que conserva su sitio y su conversación.
    pub async fn plan(self: &Arc<Self>, project: &str, source: Option<&str>, plan: Plan) -> Result<Arc<Chat>, String> {
        let project = self.project(project).filter(|project| !super::is_general(&project.id)).ok_or(NO_PROJECT)?;
        let origin = source.map(|id| self.origin(id)).transpose()?;
        if origin.as_ref().is_some_and(|origin| origin.tab.project_id != project.id) { return Err(CHANGED.into()); }
        let tab = match plan {
            Plan::Room { planner, executor } => self.room_tab(&project, origin.as_ref(), planner, executor).await?,
            Plan::Team { master, workers, budget } => self.team_tab(&project, origin.as_ref(), master, workers, budget).await?,
        };
        let Some(Origin { chat, tab: before, .. }) = origin else {
            let chat = self.start(tab).ok_or(NO_PROJECT)?;
            self.opened(&chat);
            return Ok(chat);
        };
        // Mientras se preparaba pudo escribir alguien.
        if unsettled(&chat).is_some() || chat.tab().conversation_id != before.conversation_id { return Err(CHANGED.into()); }
        let chat = self.swap(&chat, tab).ok_or(CHANGED)?;
        self.opened(&chat);
        Ok(chat)
    }

    /// Un agente con lo que se eligió, en la forma en que lo guardan las salas y los equipos.
    fn agent(&self, seat: &Seat) -> Result<(Provider, Value), String> {
        let settings = self.settings();
        let profile = self.profiles().into_iter().find(|profile| profile.id == seat.profile).ok_or("El perfil elegido ya no está disponible.")?;
        if let Some(reason) = target_reason(&profile, None, &settings) { return Err(reason.into()); }
        let (model, effort) = (normalize_model_choice(seat.model.as_deref()), normalize_effort_choice(seat.effort.as_deref()));
        if seat.model.is_some() && model.is_none() { return Err("El modelo elegido no es válido.".into()); }
        if seat.effort.is_some() && effort.is_none() { return Err("El nivel de esfuerzo elegido no es válido.".into()); }
        if seat.mode.as_deref().is_some_and(|mode| !valid_agent_permission(profile.provider, mode)) { return Err("El modo de permisos no es válido para este asistente.".into()); }
        let mut launch = launch_for_profile(&settings, Some(&profile));
        launch.args = without_mode(profile.provider, launch.args, &launch.shell)?;
        let mut agent = json!({ "profileId": profile.id, "profileName": profile.name, "provider": profile.provider, "model": model, "effort": effort, "launch": launch });
        if let Some(fast) = seat.fast { agent["fast"] = json!(fast); }
        Ok((profile.provider, agent))
    }

    async fn room_tab(&self, project: &Project, origin: Option<&Origin>, planner: Seat, executor: Seat) -> Result<Tab, String> {
        let seats = [(RoomRole::Planner, planner), (RoomRole::Executor, executor)];
        let mut agents = Vec::new();
        for (role, seat) in &seats {
            let (provider, agent) = self.agent(seat)?;
            if *role == RoomRole::Planner && provider == Provider::Antigravity { return Err("Antigravity todavía no puede planificar en solo lectura.".into()); }
            agents.push((*role, seat, provider, agent));
        }
        // Quien ya tenía este chat lo sigue; si los dos usan su cuenta, el que hace.
        let kept = origin.map(|origin| {
            agents.iter().rev().find(|(_, seat, provider, _)| origin.held_by(&seat.profile, *provider)).map(|(role, ..)| *role).ok_or("Para conservar esta conversación, elige su perfil actual en una de las dos etapas.")
        }).transpose()?;
        let seat = |role: RoomRole| -> Result<Value, String> {
            let (_, seat, provider, agent) = agents.iter().find(|(known, ..)| *known == role).expect("los dos papeles");
            let mine = origin.filter(|_| kept == Some(role));
            let usual = || if role == RoomRole::Planner { Some("plan".to_string()) } else { mine.and_then(|origin| origin.tab.mode.clone()).or_else(|| default_agent_permission(*provider).map(Into::into)) };
            let mut agent = agent.clone();
            if let Some(origin) = mine { origin.resume(&mut agent)?; }
            Ok(json!({ "agent": agent, "conversationId": mine.and_then(|origin| origin.tab.conversation_id.clone()), "mode": seat.mode.clone().or_else(usual) }))
        };
        // Solo lo recibe quien no tenía el chat, con el estado de Git de cuando se le entregue.
        let inherited = match origin { Some(origin) => Some(self.inherit(origin, GitSnapshot::None).await?.0), None => None };
        let order: Vec<String> = kept.zip(origin).map(|(role, origin)| origin.items.iter().map(|item| role.own(item)).collect()).unwrap_or_default();
        let mut room = json!({ "id": format!("room-{}", self.backend().uuid()), "planner": seat(RoomRole::Planner)?, "executor": seat(RoomRole::Executor)?, "active": "planner", "phase": "idle", "cycle": 0,
            "pending": null, "setupContext": inherited, "order": order, "plan": null, "error": null });
        if let Some(kept) = kept { room["setupRole"] = json!(kept.peer()); }
        let room = json!(crate::room::normalize_agent_room(&room).ok_or("La configuración de los agentes no es válida.")?);
        self.group_tab(project, origin, "agentRoom", "Chat de equipo", &room["planner"], &room)
    }

    async fn team_tab(&self, project: &Project, origin: Option<&Origin>, master: TeamSeat, workers: Vec<TeamSeat>, budget: Value) -> Result<Tab, String> {
        let principal = master.id.clone();
        let mut members = Vec::new();
        for (at, one) in std::iter::once(master).chain(workers).enumerate() {
            let (provider, agent) = self.agent(&one.seat)?;
            let role = if at == 0 { TeamRole::Coordinator } else { one.role };
            let mode = one.seat.mode.clone().or_else(|| if role.writes() { default_agent_permission(provider).map(Into::into) } else { Some("plan".into()) });
            members.push((one.seat.profile, provider, json!({ "id": one.id, "name": sanitize_handoff_text(&one.name), "role": role, "instructions": sanitize_handoff_text(&one.instructions),
                "canWrite": mode.as_deref() != Some("plan"), "mode": mode, "agent": agent, "conversationId": null })));
        }
        let mut order = Vec::new();
        let mut inherits = false;
        if let Some(origin) = origin {
            let (.., member) = members.iter_mut().find(|(profile, provider, _)| origin.held_by(profile, *provider)).ok_or("Conserva la cuenta de este chat en el principal o en uno de los subagentes para mantener su historial.")?;
            member["conversationId"] = json!(origin.tab.conversation_id);
            origin.resume(&mut member["agent"])?;
            let id = member["id"].as_str().unwrap_or_default();
            order = origin.items.iter().map(|item| format!("{id}::{item}")).collect();
            // Si el principal ya tenía el chat no hay nada que contarle.
            inherits = id != principal;
        }
        let mut members = members.into_iter().map(|(.., member)| member);
        let team = json!({ "id": format!("team-{}", self.backend().uuid()), "epoch": self.backend().uuid(), "master": members.next(), "workers": members.collect::<Vec<_>>(), "phase": "running",
            "order": order, "initial": null, "setup": { "context": null }, "error": null, "budget": budget });
        let mut team = normalize_agent_team(&team).ok_or("La configuración del equipo no es válida.")?;
        let prior = match origin.filter(|_| inherits) {
            Some(origin) => { let (context, content) = self.inherit(origin, GitSnapshot::Status).await?; team.setup = Some(TeamSetup { context: Some(context) }); Some(content) }
            None => None,
        };
        team_configuration_text(&team, prior.as_deref())?;
        let team = json!(team);
        let mut tab = self.group_tab(project, origin, "agentTeam", "Equipo delegado", &team["master"], &team)?;
        tab.mode = Some("plan".into());
        Ok(tab)
    }

    async fn inherit(&self, origin: &Origin, git: GitSnapshot) -> Result<(HandoffReference, String), String> {
        let prepared = prepare_handoff(&**self.backend(), &origin.context, git).await.map_err(|error| error.to_string())?;
        Ok((reference(prepared.id, &prepared.source_label), prepared.content))
    }

    /// La pestaña de un grupo. `first` es quien habla con la persona: su cuenta es la de la pestaña.
    fn group_tab(&self, project: &Project, origin: Option<&Origin>, field: &str, title: &str, first: &Value, group: &Value) -> Result<Tab, String> {
        let agent = &first["agent"];
        let read = |field: &str| agent[field].as_str().map(String::from);
        let launch = serde_json::from_value(agent["launch"].clone()).map_err(|error| error.to_string())?;
        let provider = serde_json::from_value(agent["provider"].clone()).map_err(|error| error.to_string())?;
        let mut tab = match origin {
            Some(origin) => Tab { launch, provider, ..origin.tab.clone() },
            None => {
                let profile = self.profiles().into_iter().find(|profile| agent["profileId"] == *profile.id).ok_or("El perfil elegido ya no está disponible.")?;
                Tab { launch, ..Tab::new(self.new_session_id(), &project.id, &profile, &self.settings(), title.into(), self.backend().now()) }
            }
        };
        (tab.model, tab.effort, tab.fast, tab.mode) = (read("model"), read("effort"), None, None);
        tab.conversation_id = first["conversationId"].as_str().map(String::from);
        for old in ["workflow", "handoff"] { tab.rest.shift_remove(old); }
        tab.rest.insert(field.into(), group.clone());
        Ok(tab)
    }
}

impl Origin {
    fn held_by(&self, profile: &str, provider: Provider) -> bool { self.tab.launch.profile_id.as_deref() == Some(profile) && self.tab.provider == provider }

    /// Quien sigue la conversación la abre como estaba abierta.
    fn resume(&self, agent: &mut Value) -> Result<(), String> {
        let mut launch = self.tab.launch.clone();
        launch.args = without_mode(self.tab.provider, launch.args, &launch.shell)?;
        if let Some(name) = &launch.profile_name { agent["profileName"] = json!(name); }
        agent["launch"] = json!(launch);
        Ok(())
    }
}
