//! Lo propio de una sala o de un equipo, leído una vez por cada cambio que cuenta el servidor: quiénes son, en qué están y qué se
//! puede pedir ahora. Lo guardado tiene la forma de `crates/trex-engine/src/{room,team}/model.rs`; lo demás, la de sus vistas.
use std::collections::{BTreeMap, HashMap};

use gpui_kit::SharedString;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use trex_engine::chat::models::{current_model, model_name};
use trex_engine::chat::tasks::{room_tasks, tasks_of, team_tasks, ChatAttribution, ChatTask};
use trex_engine::chat::token_usage::UsageTotals;
use trex_engine::chat::ChatItem;
use trex_engine::group::Said;
use trex_engine::room::workflow::WorkflowAgent;
use trex_engine::room::{normalize_agent_room, AgentRoom, RoomPhase, RoomRole};
use trex_engine::team::model::{AgentTeam, TeamPhase, TeamSnapshot};
use trex_engine::team::normalize_agent_team;
use trex_engine::Provider;

use crate::chat::Member;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RoomView {
    pub working: bool,
    /// El próximo mensaje empieza un ciclo.
    pub plan_intent: bool,
    pub locked: bool,
    pub busy: bool,
    /// Hay algo en alguna de las dos colas.
    pub queued: bool,
    pub send_reasons: HashMap<RoomRole, String>,
    said: Option<Said>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TeamView {
    pub snapshot: Option<TeamSnapshot>,
    pub starting: bool,
    /// Se prepara el contexto del primer mensaje.
    pub preparing: bool,
    pub busy: bool,
    pub locked: bool,
    pub usage: Usage,
    pub permissions_locked: Option<String>,
    send_reason: String,
    said: Option<Said>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Usage { pub total: UsageTotals, pub members: BTreeMap<String, Spent> }

/// Lo que gastó un miembro, lo llena que está su conversación y cómo va su cuenta.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Spent { pub usage: Option<UsageTotals>, pub context_percent: Option<f64>, pub quota: Option<Quota> }

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Quota { pub five_hour: Option<Share>, pub week: Option<Share>, pub peak: Option<f64> }

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Share { pub percent: f64 }

pub struct Room { pub room: AgentRoom, pub view: RoomView }
pub struct Team { pub team: AgentTeam, pub view: TeamView, tasks: Vec<ChatTask> }
pub enum Crew { Room(Box<Room>), Team(Box<Team>) }

/// De quién es algo del hilo conjunto: `planner::m-1`.
pub fn owner(item: &str) -> Option<&str> { item.split_once("::").map(|(member, _)| member) }

impl Crew {
    /// `None` si no está completo o es de un servidor más nuevo: se ve como un chat cualquiera.
    pub fn read(field: &str, saved: &Map<String, Value>, view: &Map<String, Value>) -> Option<Self> {
        // El orden del hilo ya viene en los elementos y puede ser muy largo.
        let saved: Map<String, Value> = saved.iter().filter(|(name, _)| *name != "order").map(|(name, value)| (name.clone(), value.clone())).chain([("order".into(), json!([]))]).collect();
        let (saved, view) = (Value::Object(saved), Value::Object(view.clone()));
        match field {
            "agentRoom" => Some(Self::Room(Box::new(Room { room: normalize_agent_room(&saved)?, view: serde_json::from_value(view).unwrap_or_default() }))),
            "agentTeam" => {
                let team = normalize_agent_team(&saved)?;
                let members: Vec<Value> = team.members().map(|member| json!({ "id": member.id, "name": member.name })).collect();
                let tasks = team_tasks(&view["snapshot"], &members);
                Some(Self::Team(Box::new(Team { team, tasks, view: serde_json::from_value(view).unwrap_or_default() })))
            }
            _ => None,
        }
    }

    pub fn team(&self) -> Option<&Team> { if let Self::Team(team) = self { Some(team) } else { None } }

    /// Quien recibe lo que se escribe: el agente con el turno o el principal.
    pub fn agent(&self) -> &WorkflowAgent {
        match self { Self::Room(crew) => &crew.room.participant(crew.room.active).agent, Self::Team(crew) => &crew.team.master.agent }
    }

    pub fn provider(&self) -> Provider { self.agent().provider }

    pub fn locked(&self) -> bool { match self { Self::Room(crew) => crew.view.locked, Self::Team(crew) => crew.view.locked || crew.view.preparing } }

    pub fn said(&self) -> Option<&Said> { match self { Self::Room(crew) => crew.view.said.as_ref(), Self::Team(crew) => crew.view.said.as_ref() } }

    /// Por qué un mensaje de la cola no se puede enviar ya.
    pub fn send_reason(&self, message: &str) -> Option<&str> {
        match self {
            Self::Room(crew) => crew.view.send_reasons.get(&RoomRole::split(message).map_or(crew.room.active, |(role, _)| role)).map(String::as_str),
            Self::Team(crew) => Some(&crew.view.send_reason),
        }
    }

    pub fn placeholder(&self) -> &'static str {
        match self {
            Self::Room(crew) if crew.room.active == RoomRole::Planner => "Escribe tu idea para preparar el plan…",
            Self::Room(_) => "Escribe una indicación para el ejecutor…",
            Self::Team(_) => "Escribe tu idea para que el principal prepare el plan…",
        }
    }

    /// Quién firma lo de cada miembro en el hilo.
    pub fn authors(&self, members: &[Member]) -> HashMap<String, ChatAttribution> {
        match self {
            Self::Room(crew) => RoomRole::BOTH.into_iter().map(|role| {
                let agent = &crew.room.participant(role).agent;
                (role.name().to_string(), ChatAttribution { provider: agent.provider, label: format!("{} · {}", role.label(), agent.profile_name), profile: None, member_id: None, role: None, model: None, effort: None, worker: false, busy: false })
            }).collect(),
            Self::Team(crew) => crew.team.members().map(|member| {
                let state = members.iter().find(|known| known.id == member.id).map(|known| &known.talk.state);
                let model = state.and_then(|state| current_model(&state.models, state.model.as_deref(), state.model_choice.as_deref())).map(model_name).or_else(|| member.agent.model.clone());
                let effort = state.and_then(|state| state.effort_choice.clone().or_else(|| state.effort.clone())).or_else(|| member.agent.effort.clone());
                (member.id.clone(), ChatAttribution { provider: member.agent.provider, label: member.name.clone(), profile: Some(member.agent.profile_name.clone()), member_id: Some(member.id.clone()), role: Some(member.role.name().into()), model, effort,
                    worker: member.id != crew.team.master.id, busy: state.is_some_and(|state| state.pending_turns > 0) })
            }).collect(),
        }
    }

    /// Sus tareas y a nombre de quién van. En un equipo son las del reparto; si aún no hay, las que se apuntó el principal.
    pub fn tasks(&self, items: &[ChatItem]) -> (Vec<ChatTask>, SharedString) {
        match self {
            Self::Room(crew) => {
                let tasks = room_tasks(items, &crew.room.planner.agent.profile_name, &crew.room.executor.agent.profile_name);
                let author = tasks.first().map_or_else(|| self.agent().profile_name.clone(), |task| task.owner.clone());
                (tasks, author.into())
            }
            Self::Team(crew) => {
                let master = &crew.team.master;
                let author = format!("{} · Principal", master.name).into();
                if crew.tasks.is_empty() { return (tasks_of(items.iter().filter(|item| owner(item.id()) == Some(&master.id)), &master.name), author); }
                // Un encargo se busca por lo último que hizo quien lo tiene.
                let last = |member: &str| items.iter().rev().map(ChatItem::id).find(|item| owner(item) == Some(member)).map(String::from);
                (crew.tasks.iter().map(|task| ChatTask { source_id: task.member_id.as_deref().and_then(last), ..task.clone() }).collect(), author)
            }
        }
    }
}

/// En qué está una sala.
pub fn phase_name(phase: RoomPhase) -> &'static str {
    match phase {
        RoomPhase::Idle => "Listo", RoomPhase::Planning => "Planificando", RoomPhase::Waiting => "Espera tu respuesta", RoomPhase::Transferring => "Preparando contexto",
        RoomPhase::Executing => "Ejecutando", RoomPhase::Completed => "Completado", RoomPhase::Paused => "Pausado", RoomPhase::Failed => "Revisar error",
    }
}

impl Team {
    /// Cuántos encargos tiene ya un subagente.
    pub fn issued(&self) -> usize { self.view.snapshot.iter().flat_map(|snapshot| &snapshot.tasks).filter(|task| task.status.is_issued()).count() }

    pub fn status(&self) -> &'static str {
        if self.team.phase.stopped() { "En pausa" } else if self.team.setup.is_some() && !self.view.busy { "Listo para tu idea" } else if self.team.phase == TeamPhase::Completed { "Completado" } else { "Equipo activo" }
    }
}

#[cfg(test)]
pub mod samples {
    use serde_json::{json, Map, Value};

    use super::Crew;

    fn agent(id: &str, provider: &str) -> Value {
        json!({ "profileId": id, "profileName": format!("Cuenta {id}"), "provider": provider, "model": null, "launch": { "profileId": id, "profileName": format!("Cuenta {id}"), "command": provider, "shell": "default" } })
    }

    fn read(field: &str, saved: Value, view: Value) -> Crew { let fields = |value: Value| -> Map<String, Value> { value.as_object().unwrap().clone() }; Crew::read(field, &fields(saved), &fields(view)).expect("se entiende") }

    pub fn room(active: &str, phase: &str, view: Value) -> Crew {
        let seat = |id: &str, provider: &str, mode: Value| json!({ "agent": agent(id, provider), "conversationId": null, "mode": mode });
        read("agentRoom", json!({ "id": "r1", "planner": seat("uno", "claude", json!("plan")), "executor": seat("dos", "codex", json!("auto")), "active": active, "phase": phase, "cycle": 2, "pending": null, "order": ["planner::a"], "plan": null, "error": null }), view)
    }

    pub fn team(phase: &str, view: Value) -> Crew {
        let member = |id: &str, name: &str, role: &str, write: bool, profile: &str, provider: &str| json!({ "id": id, "name": name, "role": role, "instructions": "", "canWrite": write, "agent": agent(profile, provider), "conversationId": null });
        read("agentTeam", json!({ "id": "e1", "epoch": "ep", "master": member("master", "Principal", "coordinator", false, "uno", "claude"),
            "workers": [member("w1", "Obrero", "implementation", true, "dos", "codex"), member("w2", "Revisor", "review", false, "uno", "claude")],
            "phase": phase, "order": [], "initial": null, "error": null, "budget": { "teamTokens": 1000, "memberTokens": null }, "usage": { "w1": { "newTokens": 900 } } }), view)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use trex_engine::chat::tasks::TaskState;

    use super::*;

    fn said(id: &str) -> ChatItem { serde_json::from_value(json!({ "kind": "text", "id": id, "messageId": "m", "text": "hola", "final": true })).unwrap() }

    #[test]
    fn a_room_says_who_receives_what_is_written_and_who_signs_each_thing() {
        let crew = samples::room("executor", "paused", json!({ "queued": true, "sendReasons": { "planner": "Es del otro" }, "de otra versión": 1 }));
        assert_eq!((crew.provider(), crew.locked()), (Provider::Codex, false));
        assert_eq!((crew.send_reason("planner::m"), crew.send_reason("executor::m")), (Some("Es del otro"), None));
        assert_eq!(crew.authors(&[])["planner"].label, "Planificador · Cuenta uno");
        assert_eq!(crew.tasks(&[]).1, "Cuenta dos");
    }

    #[test]
    fn the_tasks_of_a_team_lead_to_the_last_thing_its_member_did() {
        let task = json!({ "id": "t", "epoch": "ep", "key": "k", "memberId": "w1", "instruction": "Haz el pie", "status": "running", "report": null, "createdAt": 5, "updatedAt": 5 });
        let crew = samples::team("running", json!({ "busy": true, "sendReason": "En cola", "snapshot": { "id": "e1", "epoch": "ep", "phase": "running", "tasks": [task] } }));
        let (tasks, author) = crew.tasks(&[said("master::1"), said("w1::1"), said("w1::2"), said("w2::1")]);
        assert_eq!((tasks[0].title.as_str(), tasks[0].status, tasks[0].owner.as_str(), tasks[0].source_id.as_deref(), author.as_ref()), ("Haz el pie", TaskState::InProgress, "Obrero", Some("w1::2"), "Principal · Principal"));
        assert_eq!((crew.team().unwrap().issued(), crew.team().unwrap().status(), crew.send_reason("m")), (1, "Equipo activo", Some("En cola")));
        let authors = crew.authors(&[]);
        assert_eq!((authors["master"].worker, authors["w2"].worker, authors["w2"].role.as_deref()), (false, true, Some("Revisión de código")));
    }

    #[test]
    fn something_that_is_not_understood_is_an_ordinary_chat() {
        assert!(Crew::read("agentRoom", &Map::new(), &Map::new()).is_none() && Crew::read("agentSwarm", &Map::new(), &Map::new()).is_none());
    }
}
