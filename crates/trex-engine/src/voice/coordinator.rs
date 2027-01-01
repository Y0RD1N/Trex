//! Encargos a varios agentes dichos de viva voz. De `src/voiceCoordinator.ts`.
//!
//! Un envío sobrevive a la llamada y nunca se repite: si no se sabe si llegó, se dice. Cada cambio sale por [`Coordinator::news`].
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::context::{Said, Snapshot};
use super::{excerpt, fold, Desk, Profile, Refs, World};
use crate::chat::{CompletionStatus, ProcessState};
use crate::chats::Sent;
use crate::handoff::sanitize_handoff_text;
use crate::text::{head, len16, one_line, trim};

/// Encargos de una frase, los que pueden estar en marcha y los que se recuerdan de una llamada.
const MOST_TASKS: usize = 8;
const MOST_WATCHED: usize = 64;
const MOST_RECENT: usize = 32;
const MOST_TEXT: usize = 12_000;
/// A quién se le encarga algo cuando el chat es un equipo.
pub const TEAM: &str = "equipo";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus { Sent, Queued, Accepted, Running, Needs, Failed, Interrupted, Completed, Uncertain }

impl JobStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sent => "Enviando", Self::Queued => "En cola", Self::Accepted => "Aceptado", Self::Running => "En curso", Self::Needs => "Requiere atención",
            Self::Failed => "Falló", Self::Interrupted => "Interrumpido", Self::Completed => "Turno terminado", Self::Uncertain => "Sin confirmar",
        }
    }
    /// Su nombre en los datos.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sent => "sent", Self::Queued => "queued", Self::Accepted => "accepted", Self::Running => "running", Self::Needs => "needs",
            Self::Failed => "failed", Self::Interrupted => "interrupted", Self::Completed => "completed", Self::Uncertain => "uncertain",
        }
    }
    fn is_final(self) -> bool { matches!(self, Self::Completed | Self::Interrupted | Self::Failed | Self::Uncertain) }
    /// Merece contárselo a la persona.
    pub fn matters(self) -> bool { self.is_final() || self == Self::Needs }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: u64,
    pub session: String,
    pub project: String,
    /// El asistente, con su nombre en los datos, o [`TEAM`].
    pub agent: String,
    pub status: JobStatus,
    pub text: String,
    pub created: u64,
    /// Se encargó junto con otros.
    pub multiple: bool,
}

/// Un encargo que todavía no ha terminado.
struct Watch {
    job: Job,
    /// Los mensajes que ya había en el chat: ninguno de ellos es este encargo.
    baseline: HashSet<String>,
    message: Option<String>,
    /// Aún no se ha enviado.
    waiting: bool,
    evidence: Vec<String>,
    team_running: bool,
}

struct Target { session: Option<String>, project: String, profile: Option<Profile>, agent: String, text: String }

fn destination(task: &Value, world: &World, refs: &Refs) -> Result<Target, String> {
    let data = task.as_object().ok_or("Encargo inválido.")?;
    if data.iter().any(|(name, value)| !["session", "project", "agent", "profile", "text"].contains(&&**name) || !value.is_string()) { return Err("El encargo contiene un parámetro inválido.".into()); }
    let field = |name: &str| trim(data.get(name).and_then(Value::as_str).unwrap_or_default());
    let (session, project, agent, profile, text) = (field("session"), field("project"), field("agent"), field("profile"), field("text").to_string());
    if len16(&text) > MOST_TEXT || text.contains('\0') { return Err("La instrucción no es válida o es demasiado larga.".into()); }
    if !session.is_empty() {
        if text.is_empty() || !project.is_empty() || !agent.is_empty() || !profile.is_empty() { return Err("Usa solo el alias del chat y el texto.".into()); }
        let session = refs.id(session).and_then(|id| world.session(id)).filter(|session| session.status != super::Status::Exited).ok_or("El chat no está disponible. Actualiza el directorio.")?;
        if session.team.as_ref().is_some_and(|team| team.phase == "paused" || team.phase == "failed") { return Err("Reanuda el equipo en Trex antes de continuar.".into()); }
        let agent = if session.team.is_some() { TEAM } else { session.provider.name() };
        return Ok(Target { session: Some(session.id.clone()), project: session.project.id.clone(), profile: None, agent: agent.into(), text });
    }
    let mut named = world.projects.iter().filter(|known| fold(trim(&known.name)) == fold(project));
    let (Some(project), None) = (named.next(), named.next()) else { return Err("Indica un proyecto exacto y sin ambigüedad.".into()) };
    let agent: String = fold(agent).chars().filter(|letter| !['-', '_', ' '].contains(letter)).collect();
    let agent = match &*agent { "trexcli" => "trex", "claudecode" => "claude", agent => agent };
    let profiles: Vec<&Profile> = world.profiles.iter().filter(|known| known.place.as_ref() == world.places.get(&project.id) && known.provider.name() == agent && (profile.is_empty() || fold(trim(&known.name)) == fold(profile))).collect();
    match &*profiles {
        [] => Err("Ese agente o perfil de chat no está disponible. Consulta get_status.".into()),
        [one] => Ok(Target { session: None, project: project.id.clone(), profile: Some((*one).clone()), agent: one.provider.name().into(), text }),
        several => Err(format!("Hay varias cuentas. Pregunta cuál usar: {}", several.iter().map(|one| label(&one.name)).collect::<Vec<_>>().join(", "))),
    }
}

fn label(text: &str) -> String { head(&one_line(&sanitize_handoff_text(text)), 180).into() }

#[derive(Default)]
pub struct Coordinator {
    last: u64,
    watching: Vec<Watch>,
    /// Los de esta llamada, para contarlos.
    recent: Vec<Job>,
    /// Lo que ya se encargó en este turno: la misma orden dos veces es un error.
    issued: HashSet<String>,
    /// Lo que espera cada chat para recibirlo en orden. Está mientras alguien lo reparte.
    lines: HashMap<String, VecDeque<u64>>,
    news: Vec<Job>,
}

impl Coordinator {
    pub fn new_turn(&mut self) { self.issued.clear(); }

    /// Los encargos siguen; lo que se cuenta en la próxima llamada empieza de cero.
    pub fn end_call(&mut self) { self.new_turn(); self.recent.clear(); }

    pub fn belongs_to_call(&self, id: u64) -> bool { self.recent.iter().any(|job| job.id == id) }

    #[cfg(test)]
    pub fn recent_ids(&self) -> Vec<u64> { self.recent.iter().map(|job| job.id).collect() }

    /// Los encargos que cambiaron desde la última vez, en orden.
    pub fn news(&mut self) -> Vec<Job> { std::mem::take(&mut self.news) }

    /// Los chats que hay que seguir mirando.
    pub fn watched(&self) -> Vec<String> {
        let mut chats: Vec<String> = Vec::new();
        for watch in self.watching.iter().filter(|watch| !watch.waiting) { if !chats.contains(&watch.job.session) { chats.push(watch.job.session.clone()); } }
        chats
    }

    pub fn directory(&self, world: &World, refs: &mut Refs) -> Value {
        let teams: Vec<Value> = world.sessions.iter().filter_map(|session| {
            let team = session.team.as_ref()?;
            let members: Vec<Value> = team.workers.iter().map(|worker| json!({ "agente": worker.agent, "rol": worker.role })).collect();
            Some(json!({ "session": refs.of(&session.id), "proyecto": label(&session.project.name), "estado": team.phase, "principal": team.master, "miembros": members }))
        }).collect();
        let jobs: Vec<Value> = self.recent.iter().rev().take(12).map(|job| json!({
            "id": job.id, "agent": job.agent, "estado": job.status.label(), "session": world.session(&job.session).map(|session| refs.of(&session.id)),
        })).collect();
        json!({
            "perfiles": world.profiles.iter().map(|profile| {
                let mut told = json!({ "agent": profile.provider, "profile": label(&profile.name) });
                if let Some(place) = &profile.place { told["equipo"] = json!(label(place)); }
                told
            }).collect::<Vec<_>>(),
            "equipos": teams,
            "encargos": jobs,
        })
    }

    /// Comprueba todo el lote antes de abrir el primer chat.
    fn prepare(&mut self, tasks: &Value, world: &World, refs: &Refs) -> Result<Vec<Target>, String> {
        let tasks = tasks.as_array().filter(|tasks| (1..=MOST_TASKS).contains(&tasks.len())).ok_or("Indica entre uno y ocho encargos.")?;
        let targets = tasks.iter().map(|task| destination(task, world, refs)).collect::<Result<Vec<_>, _>>()?;
        let keys: Vec<String> = targets.iter().map(|target| json!([target.project, target.session, target.profile.as_ref().map(|profile| &profile.id), target.text]).to_string()).collect();
        if keys.iter().enumerate().any(|(at, key)| keys[..at].contains(key) || self.issued.contains(key)) { return Err("Hay una orden repetida. Consulta el estado antes de repetirla.".into()); }
        if self.watching.len() + targets.len() > MOST_WATCHED { return Err("Hay demasiados encargos pendientes.".into()); }
        self.issued.extend(keys);
        Ok(targets)
    }

    fn add(&mut self, target: Target, session: String, multiple: bool, now: u64) -> Job {
        self.last += 1;
        let job = Job { id: self.last, session, project: target.project, agent: target.agent, status: JobStatus::Sent, text: target.text, created: now, multiple };
        if self.recent.len() == MOST_RECENT { self.recent.remove(0); }
        self.recent.push(job.clone());
        self.watching.push(Watch { job: job.clone(), baseline: HashSet::new(), message: None, waiting: true, evidence: Vec::new(), team_running: false });
        self.news.push(job.clone());
        job
    }

    fn update(&mut self, id: u64, status: JobStatus) {
        let Some(at) = self.watching.iter().position(|watch| watch.job.id == id) else { return };
        let job = &mut self.watching[at].job;
        if job.status == status { return; }
        job.status = status;
        let job = job.clone();
        if status.is_final() { self.watching.remove(at); }
        if let Some(known) = self.recent.iter_mut().find(|known| known.id == id) { known.status = status; }
        self.news.push(job);
    }

    /// Mira cómo van los encargos de un chat. Sin nada que mirar, el chat se cerró y no se sabe qué fue de ellos.
    pub fn observe(&mut self, chat: &str, snapshot: Option<&Snapshot>) {
        let ids: Vec<u64> = self.watching.iter().filter(|watch| !watch.waiting && watch.job.session == chat).map(|watch| watch.job.id).collect();
        for id in ids {
            let status = match (snapshot, self.watching.iter_mut().find(|watch| watch.job.id == id)) { (Some(now), Some(watch)) => watch.look(now), _ => Some(JobStatus::Uncertain) };
            if let Some(status) = status { self.update(id, status); }
        }
    }
}

impl Watch {
    fn look(&mut self, now: &Snapshot) -> Option<JobStatus> {
        if self.message.is_none() {
            let mine = |said: &&Said| !self.baseline.contains(&said.id) && (said.text == self.job.text || said.text.split("\n\n").any(|part| part == self.job.text));
            if let Some(said) = now.said.iter().find(mine) {
                self.message = Some(said.id.clone());
                // Lo que salió de la cola viaja dentro de otro mensaje: cuenta el turno que lo lleva.
                self.evidence = if said.from_queue { if now.active.is_empty() { now.waiting.clone() } else { now.active.clone() } } else { vec![said.id.clone()] };
                self.baseline.clear();
            }
        }
        let matched = now.last.as_ref().filter(|(_, ids)| ids.iter().any(|id| self.evidence.contains(id)));
        let phase = now.team.as_ref().map(|team| &*team.phase);
        if phase == Some("running") && self.message.is_some() { self.team_running = true; }
        let ended = |status: CompletionStatus| match status { CompletionStatus::Completed => JobStatus::Completed, CompletionStatus::Interrupted => JobStatus::Interrupted, CompletionStatus::Failed => JobStatus::Failed };
        match (phase, matched) {
            (Some("completed"), _) if self.team_running => return Some(JobStatus::Completed),
            (Some("failed"), _) => return Some(JobStatus::Failed),
            (Some("paused"), _) => return Some(JobStatus::Interrupted),
            (None, Some((status, _))) => return Some(ended(*status)),
            _ => {}
        }
        if matches!(now.process, ProcessState::Failed | ProcessState::Exited) { return Some(JobStatus::Uncertain); }
        if now.pending.is_some() { return Some(JobStatus::Needs); }
        if self.message.is_some() && (self.team_running || self.evidence.iter().any(|id| now.waiting.contains(id))) { return (self.job.status != JobStatus::Sent).then_some(JobStatus::Running); }
        (self.job.status == JobStatus::Needs).then_some(JobStatus::Queued)
    }
}

/// Abre los chats que hagan falta y deja los encargos listos. Contesta lo que se le dice al modelo y los chats a los que hay que
/// llamar [`deliver`]: ahí se envían de verdad, cada uno a su ritmo.
pub async fn delegate(all: &RefCell<Coordinator>, tasks: &Value, world: &World, refs: &RefCell<Refs>, desk: &impl Desk) -> Result<(Value, Vec<String>), String> {
    let targets = { let refs = refs.borrow(); all.borrow_mut().prepare(tasks, world, &refs)? };
    let multiple = targets.len() > 1;
    let (mut told, mut chats) = (Vec::new(), Vec::new());
    for target in targets {
        let agent = target.agent.clone();
        let chat = match (&target.session, &target.profile) {
            (Some(chat), _) => Ok(chat.clone()),
            (None, profile) => desk.open(&target.project, profile.as_ref().map(|profile| &*profile.id)).await,
        };
        let Ok(chat) = chat else { told.push(json!({ "error": "No se pudo abrir el chat.", "agent": agent })); continue };
        let name = refs.borrow_mut().of(&chat);
        if target.text.is_empty() { told.push(json!({ "session": name, "agent": agent, "estado": "Chat abierto sin enviar una orden" })); continue; }
        let mut all = all.borrow_mut();
        let job = all.add(target, chat.clone(), multiple, world.now);
        // Un chat recibe sus correcciones en orden. Los demás arrancan a la vez.
        match all.lines.get_mut(&chat) { Some(line) => line.push_back(job.id), None => { all.lines.insert(chat.clone(), VecDeque::from([job.id])); chats.push(chat); } }
        told.push(json!({ "id": job.id, "session": name, "agent": agent, "estado": job.status.label() }));
    }
    Ok((json!({ "encargos": told }), chats))
}

/// Envía, uno tras otro, lo que espera un chat.
pub async fn deliver(all: &RefCell<Coordinator>, chat: &str, desk: &impl Desk) {
    loop {
        let (id, text) = {
            let mut all = all.borrow_mut();
            let Some(id) = all.lines.get_mut(chat).and_then(VecDeque::pop_front) else { all.lines.remove(chat); return };
            let Some(watch) = all.watching.iter().find(|watch| watch.job.id == id) else { continue };
            (id, watch.job.text.clone())
        };
        let status = send(all, id, chat, &text, desk).await.unwrap_or(JobStatus::Failed);
        {
            let mut all = all.borrow_mut();
            // Mientras se enviaba ya pudo saberse algo más.
            if all.watching.iter().any(|watch| watch.job.id == id && watch.job.status == JobStatus::Sent) { all.update(id, status); }
        }
        let now = desk.snapshots(&[chat.to_string()]).await;
        all.borrow_mut().observe(chat, now.get(chat));
    }
}

async fn send(all: &RefCell<Coordinator>, id: u64, chat: &str, text: &str, desk: &impl Desk) -> Option<JobStatus> {
    if !desk.ready(chat).await { return None; }
    let now = desk.snapshots(&[chat.to_string()]).await.remove(chat)?;
    if let Some(watch) = all.borrow_mut().watching.iter_mut().find(|watch| watch.job.id == id) {
        watch.baseline = now.said.into_iter().map(|said| said.id).collect();
        watch.waiting = false;
    }
    Some(match desk.send(chat, text).await.ok()? { Sent::Queued => JobStatus::Queued, Sent::Accepted => JobStatus::Accepted })
}

/// Cómo se le cuenta a la persona en un aviso.
pub fn told(job: &Job, project: Option<&str>) -> String { format!("{} · {} · #{} · {}", job.agent, project.map_or("Trex".into(), |name| excerpt(name, 60)), job.id, job.status.label()) }
