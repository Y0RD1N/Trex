//! Lo que se piden los proyectos (`trex_ask_project`, `trex_request_change`, `trex_message_project`…). De
//! `ProjectRequestsHost.tsx` y del reparto que hacía `App`.
//!
//! Todo pasa por el diario (`project_requests.rs` de `trex-core`), que comparten la ventana y este servidor. Aquí se
//! leen las novedades y se reparten:
//!   - Una **pregunta** la contesta un chat aparte, de solo lectura, en la carpeta del otro proyecto ([`aside`]).
//!     Siempre lo hace el servidor, haya ventana o no: cerrarla no corta la respuesta.
//!   - A un **encargo** o un **mensaje** se le busca el chat que lo recibe. Con la ventana delante lo hace ella.
//!
//! Lo que recibe cada chat se lo entrega `deliveries.rs`.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::aside::{ask, Question, Reply};
use super::peers::accompany;
use super::{Chat, Chats, Peers, Tab};
use crate::chat::describe::AgentActivity;
use crate::chat::permissions::default_agent_permission;
use crate::chat::ChatItem;
use crate::config::{LauncherProfile, Project};
use crate::coordination::peer_turn_notes;
use crate::launch::profiles::launch_for_profile;
use crate::requests::{
    answer_display, answer_prompt, answer_turn, change_turn, default_change_chat, message_turn, persist, project_key, project_request_assign, project_request_claim,
    project_request_finish, project_request_prepare_project, project_request_retry, project_request_workspace, project_requests_recover, project_requests_snapshot,
    ProjectAnswer, ProjectChat, ProjectRequest, ProjectRequestKind, ProjectRequestStatus, ANSWER_POLICY,
};
use crate::session::{ChatSession, Outgoing, Provider, SessionOptions};

const TICK: Duration = Duration::from_millis(1_500);
/// Lo que puede tardar en arrancar un agente (Claude con muchas herramientas tarda) y en contestar.
const STARTS_WITHIN: Duration = Duration::from_secs(3 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(20 * 60);
const MAX_ACTIVE: usize = 4;
/// Cada cuántas vueltas se mira si Trex CLI se instaló o se quitó.
const LOOK_FOR_TREX: u64 = 20;

/// El diario como quedó en la última vuelta.
pub(super) type Journal = Arc<Vec<ProjectRequest>>;

/// Quién está contestando una pregunta.
struct Runner { session: String, stop: CancellationToken, task: tokio::task::JoinHandle<()> }

/// Lo que se recuerda de una vuelta a la siguiente.
#[derive(Default)]
struct Desk {
    runners: HashMap<String, Runner>,
    /// El chat que se abrió o se eligió para cada encargo, por si hay que volver a apuntarlo; nada si no hubo con quién.
    given: HashMap<String, Option<String>>,
    /// Encargos cuyo chat no estaba en la vuelta anterior, y los que ya se dieron por cortados.
    missing: HashSet<String>,
    ended: HashSet<String>,
}

/// Lo último que recibió este chat se lo dio Trex, no una persona: desde ahí no se encadenan más encargos.
fn automatic(session: &Arc<dyn ChatSession>) -> bool {
    session.read(|state| state.items.iter().rev().find_map(|item| if let ChatItem::User(user) = item { Some(&user.text) } else { None })
        .is_some_and(|text| peer_turn_notes(text).is_some() || answer_turn(text).is_some() || change_turn(text).is_some() || message_turn(text).is_some()))
}

impl Chats {
    pub(super) fn requests(&self) -> watch::Receiver<Journal> { self.requests.subscribe() }

    /// `restored`: los chats que ya estaban al arrancar. Lo que hicieran se cortó cuando se cerró el servidor.
    pub(super) async fn errands_loop(self: Arc<Self>, restored: Vec<String>) {
        let backend = self.backend.clone();
        let _ = project_requests_recover(&*backend, false).await;
        let mut desk = Desk::default();
        let mut first = true;
        for round in 1_u64.. {
            tokio::time::sleep(TICK).await;
            if self.lock().closed { for runner in desk.runners.values() { runner.stop.cancel(); } return; }
            if round.is_multiple_of(LOOK_FOR_TREX) { self.look_for_trex().await; }
            let Ok(all) = project_requests_snapshot(&*backend).await else { continue };
            if std::mem::take(&mut first) {
                for request in all.iter().filter(|request| request.kind == ProjectRequestKind::Change && request.status == ProjectRequestStatus::Running
                    && request.to_session.as_ref().is_some_and(|session| restored.contains(session))) {
                    self.fail(request, format!("Trex se cerró mientras «{}» trabajaba en el encargo. Revisa ese chat para ver qué llegó a hacer.", request.to_name)).await;
                    desk.ended.insert(request.id.clone());
                }
            }
            let all = Arc::new(all);
            self.requests.send_if_modified(|known| { let news = **known != *all; if news { known.clone_from(&all); } news });
            if self.attended() { desk.missing.clear(); } else {
                self.create_projects(&all).await;
                self.place_changes(&mut desk, &all).await;
                self.place_messages(&all).await;
                self.end_abandoned(&mut desk, &all).await;
            }
            self.answer_questions(&mut desk, &all).await;
        }
    }

    async fn fail(&self, request: &ProjectRequest, why: impl AsRef<str>) {
        let answer = || ProjectAnswer { report: Some(why.as_ref()), ..ProjectAnswer::default() };
        let _ = persist(|| project_request_finish(&*self.backend, &request.id, ProjectRequestStatus::Failed, answer())).await;
    }

    // --- Preguntas ---------------------------------------------------------------------------

    /// La cuenta que contesta: la predeterminada si puede; si no, la primera que pueda. Antigravity no tiene modo de solo lectura.
    fn answering_profile(&self) -> Option<LauncherProfile> {
        let settings = self.settings();
        let mut usable = self.profiles().into_iter().filter(|profile| profile.provider != Provider::Antigravity && !profile.command.trim().is_empty()).collect::<Vec<_>>();
        let at = usable.iter().position(|profile| profile.id == settings.default_profile_id).unwrap_or(0);
        (!usable.is_empty()).then(|| usable.swap_remove(at))
    }

    async fn answer_questions(self: &Arc<Self>, desk: &mut Desk, all: &Journal) {
        desk.runners.retain(|id, runner| {
            let wanted = all.iter().any(|request| request.id == *id && request.status == ProjectRequestStatus::Running && request.answer_session.as_deref() == Some(&*runner.session));
            // La persona la canceló, o se cerró desde otro sitio.
            if !wanted { runner.stop.cancel(); }
            wanted && !runner.task.is_finished()
        });
        let mut waiting: Vec<&ProjectRequest> = all.iter().filter(|request| request.status == ProjectRequestStatus::Queued).collect();
        waiting.sort_by_key(|request| request.created_at);
        for request in waiting {
            if desk.runners.len() >= MAX_ACTIVE { return; }
            let project = self.project(&request.to_project_id);
            let (project, profile) = match (project, self.answering_profile()) {
                (Some(project), Some(profile)) => (project, profile),
                (None, _) => { self.fail(request, format!("«{}» no puede contestar: ya no está en trex.", request.to_name)).await; continue }
                (_, None) => { self.fail(request, format!("«{}» no puede contestar: no hay ninguna cuenta que pueda contestar en solo lectura (Antigravity no puede).", request.to_name)).await; continue }
            };
            // La cola exige el prefijo «t-». Cada intento tiene su sesión: el proceso del anterior puede estar cerrándose.
            let session = format!("t-pr-{}-{}", request.id, request.attempts + 1);
            let Ok(Some(claimed)) = project_request_claim(&*self.backend, &request.id, &session, Some(&profile.id)).await else { continue };
            let stop = CancellationToken::new();
            let task = tokio::spawn(self.clone().answer_one(claimed, project, profile, session.clone(), stop.clone()));
            desk.runners.insert(request.id.clone(), Runner { session, stop, task });
        }
    }

    async fn answer_one(self: Arc<Self>, request: ProjectRequest, project: Project, profile: LauncherProfile, session_id: String, stop: CancellationToken) {
        let settings = self.settings();
        let launch = launch_for_profile(&settings, Some(&profile));
        let label = format!("Pregunta de {}", request.from_name);
        let question = Question {
            provider: profile.provider,
            options: SessionOptions {
                session_id: session_id.clone(), cwd: project.path.clone(), chat_label: Some(format!("{} · {label}", profile.name)), mode: Some("plan".into()),
                command: launch.command, args: launch.args, shell: launch.shell, env: launch.env,
                planning_only: true, planning_instruction: Some(ANSWER_POLICY.into()),
                integrations: Some(settings.integrations), auto_compact: Some(settings.auto_compact), ..SessionOptions::default()
            },
            message: Outgoing { text: answer_prompt(&request), display: Some(answer_display(&request)), ..Outgoing::default() },
            starts_within: STARTS_WITHIN,
            answers_within: ANSWERS_WITHIN,
        };
        // Una sesión más del proyecto que contesta: sus compañeros la ven en «Sesiones».
        let left = CancellationToken::new();
        let mut peers = None;
        let told = ask(&self, question, &stop, |session| {
            let here = Arc::new(Peers::new(self.hub.clone(), self.backend.clone(), session, session_id, project.path, false));
            tokio::spawn(accompany(here.clone(), session.clone(), label, left.clone()));
            peers = Some(here);
        }).await;
        left.cancel();
        if let Some(peers) = peers { peers.leave(); }
        let Some(told) = told else { return };

        let name = &request.to_name;
        let (status, report) = match told.reply {
            // Solo lee: si se cortó a medias se puede repetir una vez.
            Reply::Cut(text) if text.is_empty() => return self.retry(&request, "Se cortó antes de terminar de contestar.".into()).await,
            Reply::Cut(text) => return self.retry(&request, format!("Se cortó antes de terminar. Lo que llegó a escribir:\n\n{text}")).await,
            Reply::Closed(said) => {
                let why = if said.is_empty() { ".".into() } else { format!(": {}", said.chars().take(300).collect::<String>()) };
                return self.retry(&request, format!("El agente de «{name}» se cerró antes de contestar{why}")).await;
            }
            Reply::Done(text) if text.is_empty() => (ProjectRequestStatus::Failed, "El agente terminó sin escribir una respuesta.".into()),
            Reply::Done(text) => (ProjectRequestStatus::Answered, text),
            Reply::Broken(error) => (ProjectRequestStatus::Failed, format!("No se pudo preparar el chat que contesta: {error}")),
            Reply::NotReady => (ProjectRequestStatus::Failed, format!("El agente de «{name}» no arrancó a tiempo.")),
            Reply::Refused => (ProjectRequestStatus::Failed, "El agente no aceptó la pregunta.".into()),
            Reply::TooLong => (ProjectRequestStatus::Failed, format!("No terminó de contestar en {} minutos.", ANSWERS_WITHIN.as_secs() / 60)),
        };
        let answer = || ProjectAnswer { report: Some(&report), conversation: told.conversation.as_deref(), usage: told.usage.as_ref(), files: None };
        let _ = persist(|| project_request_finish(&*self.backend, &request.id, status, answer())).await;
    }

    async fn retry(&self, request: &ProjectRequest, why: String) { let _ = persist(|| project_request_retry(&*self.backend, &request.id, &why)).await; }

    // --- Encargos y mensajes -----------------------------------------------------------------

    /// Los chats a los que se les puede dar algo: ni salas, ni equipos, ni los de un flujo entre agentes.
    fn free_hands(&self) -> Vec<(Arc<Chat>, ProjectChat)> {
        self.all().into_iter().filter_map(|chat| {
            let tab = chat.tab();
            if tab.exited || tab.group().is_some() || tab.rest.contains_key("workflow") { return None; }
            let hand = ProjectChat { session: tab.id.clone(), project_id: tab.project_id.clone(), label: tab.label(), provider: tab.provider, busy: tab.activity != AgentActivity::Idle };
            Some((chat, hand))
        }).collect()
    }

    /// Abre un chat en ese proyecto con la cuenta que se usó allí por última vez o, si es para algo nuevo, con la predeterminada.
    fn open_project_chat(self: &Arc<Self>, project_id: &str, named: Option<(String, String)>) -> Option<Arc<Chat>> {
        let project = self.project(project_id)?;
        let (settings, profiles) = (self.settings(), self.profiles());
        let recent = self.free_hands().into_iter().rev().find(|(_, hand)| hand.project_id == project_id).and_then(|(chat, _)| chat.tab().launch.profile_id).filter(|_| named.is_none());
        let profile = profiles.iter().find(|profile| Some(&profile.id) == recent.as_ref())
            .or_else(|| profiles.iter().find(|profile| profile.id == settings.default_profile_id)).or_else(|| profiles.first())?;
        let (id, title) = named.unwrap_or_else(|| (self.new_session_id(), self.next_title(project_id, profile)));
        let chat = self.start(Tab::new(id, &project.id, profile, &settings, title, self.backend.now()))?;
        self.changed(None);
        Some(chat)
    }

    /// `trex_create_project`: crea la carpeta, la añade a Trex y abre el chat que hará el encargo.
    async fn create_projects(self: &Arc<Self>, all: &Journal) {
        for request in all.iter().filter(|request| request.create_project && request.status == ProjectRequestStatus::Approved && request.to_session.is_none()) {
            if let Err(why) = self.create_project(request).await { self.fail(request, why).await; }
        }
    }

    async fn create_project(self: &Arc<Self>, request: &ProjectRequest) -> Result<(), String> {
        let id = match request.project_launch_revision { Some(revision) if revision > 0 => format!("t-{}-{revision}", request.id), _ => format!("t-{}", request.id) };
        if self.get(&request.from_session).is_some_and(|source| source.tab().mode.as_deref() == Some("plan") || automatic(source.session())) {
            return Err("Pide la creación del proyecto con un mensaje en un chat en modo de trabajo.".into());
        }
        let registered = project_request_prepare_project(&*self.backend, &request.id).await.map_err(|error| error.to_string())?;
        match registered {
            None => return Ok(()),
            Some(true) => {}
            Some(false) => {
                let path = project_key(&request.to_project);
                if let Some(existing) = self.projects().into_iter().find(|project| project_key(&project.path) == path) {
                    return if existing.id == request.to_project_id { Ok(()) } else { Err("La carpeta ya está registrada en Trex con otro proyecto.".into()) };
                }
                self.register(Project { id: request.to_project_id.clone(), name: request.to_name.clone(), path: request.to_project.clone(), created_at: request.created_at, ..Project::default() });
                // Al guardarse queda en la lista que comparten los proyectos: la próxima vuelta abre el chat.
                return Ok(());
            }
        }
        let chat = self.get(&id).or_else(|| self.open_project_chat(&request.to_project_id, Some((id, request.to_name.clone()))))
            .ok_or("El proyecto ya está añadido. Trex necesita un perfil de agente compatible para abrir el chat.")?;
        // Si no se pudo apuntar, la próxima vuelta usa el mismo chat.
        let _ = project_request_assign(&*self.backend, &request.id, chat.id(), chat.tab().launch.profile_id.as_deref()).await;
        Ok(())
    }

    /// Un encargo llega sin tarjeta de aprobación: lo frenan, si acaso, los permisos del chat que lo recibe.
    async fn place_changes(self: &Arc<Self>, desk: &mut Desk, all: &Journal) {
        for request in all.iter().filter(|request| request.kind == ProjectRequestKind::Change && request.status == ProjectRequestStatus::Approved && request.to_session.is_none() && !request.create_project) {
            let chosen = match desk.given.get(&request.id) {
                Some(None) => continue,
                Some(chosen) => chosen.clone(),
                None if request.chat_title.is_some() => match self.open_delegated(request).await {
                    Ok(id) => Some(id),
                    Err(why) => { self.fail(request, why).await; None }
                },
                None => {
                    let hands: Vec<ProjectChat> = self.free_hands().into_iter().map(|(_, hand)| hand).collect();
                    let free = default_change_chat(&hands, &request.to_project_id).filter(|_| !request.new_chat).map(|hand| hand.session.clone());
                    free.or_else(|| self.open_project_chat(&request.to_project_id, None).map(|chat| chat.id().into()))
                }
            };
            desk.given.insert(request.id.clone(), chosen.clone());
            let Some(chosen) = chosen else { continue };
            let profile = self.get(&chosen).and_then(|chat| chat.tab().launch.profile_id).filter(|_| request.chat_title.is_some());
            let _ = project_request_assign(&*self.backend, &request.id, &chosen, profile.as_deref()).await;
        }
    }

    /// `trex_open_chat`: otro chat del mismo proyecto, con la cuenta, el modelo y los permisos del que lo pide.
    async fn open_delegated(self: &Arc<Self>, request: &ProjectRequest) -> Result<String, String> {
        let id = format!("t-{}", request.id);
        if self.get(&id).is_some() { return Ok(id); }
        let source = self.free_hands().into_iter().find(|(chat, hand)| hand.session == request.from_session && hand.project_id == request.to_project_id && chat.tab().launch.profile_id.is_some())
            .map(|(chat, _)| chat).ok_or("El chat de origen ya no está disponible para abrir el encargo con su cuenta.")?;
        if automatic(source.session()) { return Err("Abre chats nuevos desde un encargo que hayas pedido en el chat de origen.".into()); }
        let mut tab = source.tab();
        if request.isolated {
            tab.workspace = Some(project_request_workspace(&*self.backend, &request.id, &self.settings().worktree_root).await.map_err(|error| error.to_string())?);
        }
        if tab.mode.is_none() {
            tab.mode = self.lock().config.ui.chat_mode(tab.provider).or_else(|| default_agent_permission(tab.provider)).map(String::from);
        }
        tab.id.clone_from(&id);
        tab.title = request.chat_title.clone().unwrap_or_default();
        (tab.conversation_id, tab.exit_code, tab.cut_short, tab.activity) = (None, None, false, AgentActivity::Idle);
        tab.created_at = self.backend.now();
        tab.rest = serde_json::Map::new();
        self.start(tab).ok_or("La cuenta del chat de origen ya no está disponible.")?;
        self.changed(None);
        Ok(id)
    }

    /// Un mensaje va al chat que tiene sentido: el que mandó el que contesta, el que ya habló con quien escribe o el
    /// libre de ese proyecto. Si se cerró, pasa a otro. Sin ninguno abierto espera: no se arranca un agente solo para leerlo.
    async fn place_messages(self: &Arc<Self>, all: &Journal) {
        let hands: Vec<ProjectChat> = self.free_hands().into_iter().map(|(_, hand)| hand).collect();
        let open = |session: Option<&String>| session.filter(|session| hands.iter().any(|hand| hand.session == **session)).cloned();
        for request in all.iter().filter(|request| request.kind == ProjectRequestKind::Message && request.status == ProjectRequestStatus::Approved) {
            if open(request.to_session.as_ref()).is_some() { continue; }
            let original = request.reply_to.as_ref().and_then(|id| all.iter().find(|entry| entry.id == *id)).and_then(|entry| open(Some(&entry.from_session)));
            let talked = || all.iter().rev().filter(|entry| entry.kind == ProjectRequestKind::Message && entry.to_session.as_ref() == Some(&request.from_session)
                && project_key(&entry.from_project) == project_key(&request.to_project)).find_map(|entry| open(Some(&entry.from_session)));
            let worked = || all.iter().rev().filter(|entry| entry.from_session == request.from_session && entry.to_project_id == request.to_project_id).find_map(|entry| open(entry.to_session.as_ref()));
            let Some(chosen) = original.or_else(talked).or_else(worked).or_else(|| default_change_chat(&hands, &request.to_project_id).map(|hand| hand.session.clone())) else { continue };
            let _ = project_request_assign(&*self.backend, &request.id, &chosen, None).await;
        }
    }

    /// El chat que hacía un encargo, o iba a hacerlo, lleva dos vueltas sin estar.
    async fn end_abandoned(&self, desk: &mut Desk, all: &Journal) {
        let mut missing = HashSet::new();
        for request in all.iter().filter(|request| request.kind == ProjectRequestKind::Change && matches!(request.status, ProjectRequestStatus::Approved | ProjectRequestStatus::Running)) {
            let Some(session) = &request.to_session else { continue };
            if desk.ended.contains(&request.id) || self.get(session).is_some() { continue; }
            missing.insert(request.id.clone());
            if !desk.missing.contains(&request.id) { continue; }
            desk.ended.insert(request.id.clone());
            self.fail(request, if request.status == ProjectRequestStatus::Running {
                format!("El chat de «{}» se cerró mientras hacía el encargo. Revisa ese proyecto para ver qué llegó a cambiar.", request.to_name)
            } else {
                format!("El chat de «{}» que iba a hacerlo se cerró antes de empezar. Pídelo de nuevo si sigue haciendo falta.", request.to_name)
            }).await;
        }
        desk.missing = missing;
    }
}
