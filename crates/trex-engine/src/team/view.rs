//! Lo que se ve de un equipo, además de lo guardado y de las conversaciones de sus miembros, y lo que se le puede pedir.
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::{TaskStatus, TeamBudget, TeamSnapshot};
use super::session::{Inner, TeamSession, COMMANDS, STOPPED};
use super::usage::{team_usage_view, Readings, TeamUsageView};
use crate::chat::subagents::NativeStatus;
use crate::group::Said;

/// Por qué un mensaje de la cola nunca se adelanta.
pub(super) const SEND_REASON: &str = "El equipo incorpora las aclaraciones desde la cola; no se interrumpe una delegación para enviarlas directamente.";

/// Lo que se le puede pedir a un equipo además de lo que admite cualquier chat: `{ "do": "resume" }`. Lo que no se puede
/// hacer ahora se dice en `said`, como todo lo que un equipo le dice a la persona.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TeamRequest {
    /// Detiene a todos y deja el equipo en pausa.
    Stop,
    /// Sigue con un equipo en pausa, después de revisar las tareas y las conversaciones.
    Resume,
    /// Cuántos tokens pueden gastar el equipo y cada miembro; sin valor, sin límite.
    Budget { budget: Option<TeamBudget> },
    /// Cambia los permisos de un miembro. En pausa valen al reanudar; si el equipo está quieto, se vuelve a abrir con ellos.
    Permission { member: String, mode: String },
    /// Carga la conversación de un subagente para verla, aunque aún no haya trabajado. Si su asistente se cerró, lo arranca.
    Load { member: String },
    /// Detiene a un subagente y deja el equipo en pausa.
    StopMember { member: String },
    /// La persona revisó las operaciones que Trex CLI dejó sin confirmar en esa conversación.
    Recover { member: String },
    /// El contexto con el que empezó el chat ya se entregó.
    HandoffConsumed { id: String },
}

/// Lo que se ve de un equipo y no está en lo guardado ni en sus sesiones.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamView {
    /// Las tareas y el plan, como están en el reparto guardado. El latido va a cero: cambia en cada consulta.
    pub snapshot: Option<TeamSnapshot>,
    /// La época actual está abierta. Si no, y el equipo está en pausa, las conversaciones solo se leen.
    pub opened: bool,
    /// Se abre o se reanuda el equipo.
    pub starting: bool,
    /// Se prepara el contexto del primer mensaje.
    pub preparing: bool,
    /// Alguien trabaja.
    pub busy: bool,
    /// No se puede escribir: el equipo está en pausa o se está abriendo.
    pub locked: bool,
    /// Estaba en pausa al abrir el chat.
    pub restored: bool,
    /// Lo consumido entre todos y, de cada uno, lo consumido, lo llena que está su conversación y la cuota de su cuenta.
    pub usage: TeamUsageView,
    /// Por qué no se pueden cambiar ahora los permisos.
    pub permissions_locked: Option<&'static str>,
    /// Cómo está cada subagente que recibió alguna tarea.
    pub agents: BTreeMap<String, NativeStatus>,
    /// Por qué un mensaje de la cola no se envía directamente.
    pub send_reason: &'static str,
    /// Los comandos que se pueden ejecutar ahora y por qué no los demás.
    pub commands: &'static [&'static str],
    pub command_reason: &'static str,
    pub said: Option<Said>,
}

impl Inner {
    /// El contexto y la cuota que dice la sesión de cada miembro.
    pub fn readings(&self) -> Readings<'_> { self.seats.iter().map(|seat| (seat.id.as_str(), (seat.context.as_ref(), seat.plan.as_ref()))).collect() }

    fn agents(&self) -> BTreeMap<String, NativeStatus> {
        let mut statuses = BTreeMap::new();
        for task in self.snapshot.iter().flat_map(|snapshot| &snapshot.tasks) {
            let status = match task.status {
                TaskStatus::Queued | TaskStatus::Claimed => NativeStatus::Starting,
                TaskStatus::Running => NativeStatus::Running,
                TaskStatus::Completed => NativeStatus::Completed,
                TaskStatus::Failed => NativeStatus::Failed,
                TaskStatus::Cancelled => NativeStatus::Interrupted,
                TaskStatus::Uncertain => NativeStatus::Unknown,
            };
            // Una tarea de otra época solo cuenta si no hay otra.
            if self.snapshot.as_ref().is_some_and(|snapshot| snapshot.epoch == task.epoch) || !statuses.contains_key(&task.member_id) { statuses.insert(task.member_id.clone(), status); }
        }
        statuses
    }
}

impl TeamSession {
    pub(super) fn look(&self, inner: &Inner) -> TeamView {
        let busy = inner.busy();
        TeamView {
            snapshot: inner.snapshot.clone(), opened: inner.is_open(), starting: inner.starting, preparing: inner.preparing, busy, locked: inner.locked(), restored: self.restored,
            usage: team_usage_view(&inner.team, &inner.readings(), &inner.plans), permissions_locked: inner.permissions_locked(), agents: inner.agents(),
            send_reason: SEND_REASON,
            commands: if busy { &[] } else { &COMMANDS }, command_reason: "Usa los controles del equipo para cambiar o detener el flujo.",
            said: inner.said.clone(),
        }
    }

    /// Hace lo que pide la persona. Lo que tarda sigue por su cuenta: se ve en el estado.
    pub(super) fn act(self: &Arc<Self>, action: Value) -> Result<(), String> {
        let request: TeamRequest = serde_json::from_value(action).map_err(|error| format!("No se entiende lo que se pide al equipo: {error}"))?;
        let mut inner = self.enter();
        match request {
            TeamRequest::Stop => self.stop(&mut inner, STOPPED),
            TeamRequest::Resume => self.resume(&mut inner, None),
            TeamRequest::Budget { budget } => inner.change(|team| team.budget = budget),
            TeamRequest::Permission { member, mode } => self.set_member_mode(&mut inner, &member, &mode),
            TeamRequest::Load { member } => self.load(&mut inner, &member),
            TeamRequest::StopMember { member } => {
                let Some(name) = inner.team.worker(&member).map(|member| member.name.clone()) else { return Ok(()) };
                if let Some(seat) = inner.seat(&member) { seat.session.clone().interrupt(); }
                self.stop(&mut inner, &format!("Se detuvo a {name}. Revisa su tarea antes de reanudar el equipo."));
            }
            TeamRequest::Recover { member } => self.recover_member(&inner, &member),
            TeamRequest::HandoffConsumed { id } => {
                if inner.team.initial.as_ref().is_some_and(|initial| initial.id == id) { inner.change(|team| if let Some(initial) = &mut team.initial { initial.pending = false; }); }
            }
        }
        Ok(())
    }

    /// Lee sin gastar tokens la cuota de las cuentas del equipo. Después manda la que diga cada sesión.
    pub(super) fn read_quotas(&self, inner: &Inner) {
        let mut accounts = HashSet::new();
        for agent in inner.team.members().map(|member| &member.agent).filter(|agent| accounts.insert(&agent.profile_id)) {
            let (launcher, provider, launch, cwd) = (self.context.launcher.clone(), agent.provider, agent.launch.clone(), inner.options.cwd.clone());
            let (profile, epoch) = (agent.profile_id.clone(), inner.team.epoch.clone());
            let read = Box::pin(async move { launcher.account_usage(provider, &launch, &cwd).await });
            self.then(read, move |_, inner, plan| if inner.mounted && inner.is_open() && inner.team.epoch == epoch { inner.set_plan(profile, plan); });
        }
    }
}
