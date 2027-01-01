//! Lo que un chat recibe de otros proyectos: la respuesta a lo que preguntó, mensajes y encargos. De `ChatView`,
//! `useIncomingChanges.ts` y `useSessionRequests.ts`.
//!
//! Cada cosa llega en un turno propio, cuando el chat está libre. Respuestas y mensajes cuentan como charla entre
//! agentes: con ella en pausa, o si la persona detuvo el chat, esperan. Un encargo no: se pidió de una en una. Al
//! acabar su turno, el mensaje final es el informe, con los archivos que editó y lo que gastó.
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use super::errands::Journal;
use crate::backend::Backend;
use crate::chat::token_usage::{subtract_api_usage, usage_totals, ApiUsage, UsageTotals};
use crate::chat::{ChatItem, ChatState, CompletionStatus, ProcessState, Tone};
use crate::coordination::{edit_paths, CoordinationHub, WAKE_LIMIT};
use crate::handoff::sanitize_handoff_text;
use crate::requests::{
    answers_message, change_display, change_prompt, change_turn, final_reply, messages_turn, persist, project_request_begin, project_request_finish, project_request_sent,
    project_requests_delivered, project_requests_snapshot, ProjectAnswer, ProjectRequest, ProjectRequestKind, ProjectRequestStatus, TrexTurn,
};
use crate::session::{ChatSession, Outgoing};

/// Si el diario no deja empezar un encargo (aún guarda el anterior), se vuelve a probar al rato.
const RETRY: Duration = Duration::from_secs(2);

pub(super) struct Deliveries {
    id: String,
    project: String,
    hub: Arc<CoordinationHub>,
    backend: Arc<dyn Backend>,
    session: Arc<dyn ChatSession>,
    data: Mutex<Data>,
    /// Sube al terminar de entregar algo: puede haber otra cosa esperando.
    changes: watch::Sender<u64>,
}

#[derive(Default)]
struct Data {
    /// Se está entregando algo: lo demás espera.
    sending: bool,
    answers: Batch,
    messages: Batch,
    /// El encargo que está haciendo.
    task: Option<Task>,
    /// Encargos y mensajes que ya se le dieron: el diario tarda una vuelta en reflejarlo.
    handled: HashSet<String>,
    /// Se está guardando el informe del anterior.
    saving: bool,
    retry_at: Option<Instant>,
}

/// Lo que se intentó entregar y lo que se avisó que espera, por los ids que lo forman.
#[derive(Default)]
struct Batch { attempted: String, announced: String }

/// `usage`: lo gastado hasta empezarlo; nada si se retomó a medias, y entonces no se sabe cuánto gastó.
struct Task { id: String, to: String, usage: Option<Option<ApiUsage>>, sending: bool }

enum Kind { Answers, Messages }

/// Qué hacer con lo que espera.
enum Turn { Nothing, Wait { first: bool }, Go }

/// El mensaje con el que llegó un encargo al hilo: su turno es el que lo termina.
fn change_item<'a>(items: &'a [ChatItem], id: &str) -> Option<&'a str> {
    items.iter().find_map(|item| if let ChatItem::User(user) = item { change_turn(&user.text).filter(|turn| turn.id == id).map(|_| user.id.as_str()) } else { None })
}

fn from_all<'a>(names: impl Iterator<Item = &'a String>) -> String {
    let mut seen: Vec<String> = Vec::new();
    for name in names { let name = format!("«{name}»"); if !seen.contains(&name) { seen.push(name); } }
    seen.join(", ")
}

impl Deliveries {
    pub(super) fn new(hub: Arc<CoordinationHub>, backend: Arc<dyn Backend>, session: &Arc<dyn ChatSession>, id: String, project: String) -> Arc<Self> {
        Arc::new(Self { id, project, hub, backend, session: session.clone(), data: Mutex::default(), changes: watch::channel(0).0 })
    }

    fn lock(&self) -> MutexGuard<'_, Data> { self.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }
    fn touch(&self) { self.changes.send_modify(|version| *version += 1); }

    pub(super) fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    pub(super) fn sending(&self) -> bool { self.lock().sending }

    /// La ventana se ocupa ahora: ella retoma lo que esté a medias desde lo que dice el hilo.
    pub(super) fn hand_over(&self) {
        let mut data = self.lock();
        (data.answers, data.messages, data.task) = (Batch::default(), Batch::default(), None);
        data.handled.clear();
    }

    /// `free`: puede recibir un turno ahora. `stopped`: lo último se detuvo o falló. Devuelve si hay algo esperando
    /// a que la persona intervenga que ella todavía no sabe.
    pub(super) fn observe(self: &Arc<Self>, journal: &Journal, free: bool, stopped: bool) -> bool {
        let mine = |wanted: &dyn Fn(&ProjectRequest) -> bool| -> Vec<ProjectRequest> { journal.iter().filter(|request| wanted(request)).cloned().collect() };
        let here = |request: &ProjectRequest| request.to_session.as_deref() == Some(&*self.id);
        let answers = mine(&|request| request.from_session == self.id && request.deliverable());
        let (messages, changes) = {
            let data = self.lock();
            if answers.is_empty() && data.task.is_none() && !journal.iter().any(|request| here(request) && request.open()) { return false; }
            (mine(&|request| request.kind == ProjectRequestKind::Message && request.status == ProjectRequestStatus::Approved && here(request) && !data.handled.contains(&request.id)),
             mine(&|request| request.kind == ProjectRequestKind::Change && matches!(request.status, ProjectRequestStatus::Approved | ProjectRequestStatus::Running) && here(request) && !data.handled.contains(&request.id)))
        };
        // Un chat que nadie ha mirado no tiene asistente: lo que llega lo arranca.
        let waiting = !answers.is_empty() || !messages.is_empty() || changes.iter().any(|change| change.status == ProjectRequestStatus::Approved);
        if waiting && self.session.read(|state| state.process == ProcessState::Starting) { self.session.clone().show(); }

        self.finish_change(journal);
        let told = self.deliver(Kind::Answers, answers, free, stopped);
        self.begin_change(&changes, free);
        self.deliver(Kind::Messages, messages, free, stopped) || told
    }

    // --- Respuestas y mensajes ---------------------------------------------------------------

    fn turn(&self, kind: &Kind, key: &str, free: bool, stopped: bool) -> Turn {
        let mut data = self.lock();
        let sending = data.sending;
        let batch = match kind { Kind::Answers => &mut data.answers, Kind::Messages => &mut data.messages };
        if key.is_empty() || sending || batch.attempted == key || !free { return Turn::Nothing; }
        if stopped || !self.hub.spend_wake(&self.project) { return Turn::Wait { first: std::mem::replace(&mut batch.announced, key.into()) != key }; }
        batch.attempted = key.into();
        data.sending = true;
        Turn::Go
    }

    fn deliver(self: &Arc<Self>, kind: Kind, requests: Vec<ProjectRequest>, free: bool, stopped: bool) -> bool {
        let key = requests.iter().map(|request| request.id.as_str()).collect::<Vec<_>>().join(",");
        match self.turn(&kind, &key, free, stopped) {
            Turn::Nothing => false,
            Turn::Wait { first: false } => false,
            Turn::Wait { first: true } => {
                let (what, pass, whose) = match kind {
                    Kind::Answers => ("la respuesta", "se la pasará", from_all(requests.iter().map(|request| &request.to_name))),
                    Kind::Messages => ("un mensaje", "se lo pasará", from_all(requests.iter().map(|request| &request.from_name))),
                };
                self.session.notice(Tone::Info, &if stopped { format!("Llegó {what} de {whose}. Trex {pass} al agente cuando termine tu próximo mensaje.") } else {
                    format!("Llegó {what} de {whose}, pero los agentes están en pausa tras {WAKE_LIMIT} turnos automáticos seguidos. Escribe aquí para que siga.")
                });
                true
            }
            Turn::Go => {
                let me = self.clone();
                tokio::spawn(async move {
                    let accepted = match kind { Kind::Answers => me.give_answers(requests).await, Kind::Messages => me.give_messages(requests).await };
                    {
                        let mut data = me.lock();
                        data.sending = false;
                        // Sin entregar: se vuelve a intentar cuando el chat cambie.
                        if !accepted { match kind { Kind::Answers => data.answers.attempted.clear(), Kind::Messages => data.messages.attempted.clear() } }
                    }
                    if accepted { me.touch(); }
                });
                false
            }
        }
    }

    async fn say(&self, turn: TrexTurn) -> bool { self.session.clone().send(Outgoing { text: turn.text, display: Some(turn.display), ..Outgoing::default() }).await }

    async fn give_answers(&self, answers: Vec<ProjectRequest>) -> bool {
        // El diario manda: si el agente ya las leyó con `trex_project_requests`, no se le dan otra vez.
        let pending: Vec<ProjectRequest> = match project_requests_snapshot(&*self.backend).await {
            Ok(fresh) => answers.into_iter().filter(|answer| fresh.iter().any(|entry| entry.id == answer.id && entry.deliverable())).collect(),
            Err(_) => answers,
        };
        if pending.is_empty() { return true; }
        if !self.say(answers_message(&pending)).await { return false; }
        let ids: Vec<String> = pending.into_iter().map(|answer| answer.id).collect();
        let _ = persist(|| project_requests_delivered(&*self.backend, &ids)).await;
        true
    }

    async fn give_messages(&self, messages: Vec<ProjectRequest>) -> bool {
        if !self.say(messages_turn(&messages)).await { return false; }
        for message in messages {
            self.lock().handled.insert(message.id.clone());
            let _ = persist(|| project_request_sent(&*self.backend, &message.id, &self.id)).await;
        }
        true
    }

    // --- Encargos ----------------------------------------------------------------------------

    fn begin_change(self: &Arc<Self>, changes: &[ProjectRequest], free: bool) {
        let (process, failed) = self.session.read(|state| (state.process, matches!(state.process, ProcessState::Failed | ProcessState::Exited)));
        let mut data = self.lock();
        if data.sending || data.task.is_some() || data.saving { return; }
        // En marcha y sin que nadie lo siga: lo empezó la ventana. Se retoma desde su mensaje; hasta que aparezca, se espera.
        if let Some(lost) = changes.iter().find(|change| change.status == ProjectRequestStatus::Running) {
            if !self.session.read(|state| change_item(&state.items, &lost.id).is_some()) { return; }
            data.handled.insert(lost.id.clone());
            data.task = Some(Task { id: lost.id.clone(), to: lost.to_name.clone(), usage: None, sending: false });
            drop(data);
            return self.touch();
        }
        let Some(next) = changes.iter().find(|change| change.status == ProjectRequestStatus::Approved) else { return };
        if next.create_project && failed {
            data.handled.insert(next.id.clone());
            let (me, next) = (self.clone(), next.clone());
            tokio::spawn(async move { me.report(&next.id, ProjectRequestStatus::Failed, &format!("El agente de «{}» se cerró antes de empezar el encargo.", next.to_name), None, None).await; });
            return;
        }
        if !free || process != ProcessState::Ready || data.retry_at.is_some_and(|at| Instant::now() < at) { return; }
        data.handled.insert(next.id.clone());
        data.sending = true;
        data.task = Some(Task { id: next.id.clone(), to: next.to_name.clone(), usage: Some(self.session.read(|state| state.api_usage.clone())), sending: true });
        drop(data);
        let (me, id) = (self.clone(), next.id.clone());
        tokio::spawn(async move { me.start_change(id).await; });
    }

    async fn start_change(self: Arc<Self>, id: String) {
        let Ok(Some(begun)) = project_request_begin(&*self.backend, &id, &self.id).await else {
            // Ya no le toca, o el diario no estaba listo: si sigue aprobado, se vuelve a intentar.
            {
                let mut data = self.lock();
                (data.sending, data.task, data.retry_at) = (false, None, Some(Instant::now() + RETRY));
                data.handled.remove(&id);
            }
            tokio::time::sleep(RETRY).await;
            return self.touch();
        };
        let accepted = self.say(TrexTurn { text: change_prompt(&begun), display: change_display(&begun) }).await;
        {
            let mut data = self.lock();
            data.sending = false;
            if accepted { if let Some(task) = data.task.as_mut().filter(|task| task.id == id) { task.sending = false; } } else { data.task = None; }
        }
        if !accepted { self.report(&id, ProjectRequestStatus::Failed, "El chat no aceptó el encargo (quizá se estaba cerrando).", None, None).await; }
        self.touch();
    }

    async fn report(&self, id: &str, status: ProjectRequestStatus, report: &str, usage: Option<UsageTotals>, files: Option<Vec<String>>) {
        let conversation = self.session.read(|state| state.session_id.clone());
        let answer = || ProjectAnswer { report: Some(report), conversation: conversation.as_deref(), usage: usage.as_ref(), files: files.as_deref() };
        let _ = persist(|| project_request_finish(&*self.backend, id, status, answer())).await;
    }

    /// Termina cuando acaba el turno del mensaje que trajo el encargo, no otro que llegara a la vez.
    fn finish_change(self: &Arc<Self>, journal: &Journal) {
        let mut data = self.lock();
        let Some(task) = data.task.as_ref().filter(|task| !task.sending) else { return };
        // Se canceló desde el chat que lo pidió: el turno sigue, porque eso lo decide la persona, pero ya no se informa.
        if journal.iter().any(|request| request.id == task.id && !matches!(request.status, ProjectRequestStatus::Running | ProjectRequestStatus::Approved)) { data.task = None; return; }
        let Some((status, report, usage, files)) = self.session.read(|state| outcome(state, task)) else { return };
        let id = task.id.clone();
        data.task = None;
        data.saving = true;
        drop(data);
        let me = self.clone();
        tokio::spawn(async move {
            me.report(&id, status, &report, usage, files).await;
            me.lock().saving = false;
            me.touch();
        });
    }
}

type Outcome = (ProjectRequestStatus, String, Option<UsageTotals>, Option<Vec<String>>);

fn outcome(state: &ChatState, task: &Task) -> Option<Outcome> {
    if matches!(state.process, ProcessState::Failed | ProcessState::Exited) {
        return Some((ProjectRequestStatus::Failed, format!("El chat de «{}» se cerró mientras hacía el encargo. Revisa ese chat para ver qué llegó a hacer.", task.to), None, None));
    }
    let item = change_item(&state.items, &task.id)?;
    let done = state.last_completion.as_ref().filter(|done| done.message_ids.iter().any(|id| id == item))?;
    let ids: HashSet<String> = done.item_ids.iter().cloned().collect();
    let text = sanitize_handoff_text(&final_reply(&state.items, &ids)).trim().to_string();
    let mut files: Vec<String> = Vec::new();
    for item in &state.items {
        let ChatItem::Tool(tool) = item else { continue };
        if !ids.contains(&tool.id) { continue; }
        for path in edit_paths(&tool.name, &tool.input) { if !files.contains(&path) { files.push(path); } }
    }
    let usage = task.usage.as_ref().and_then(|before| usage_totals(subtract_api_usage(state.api_usage.as_ref(), before.as_ref()).as_ref()));
    let (status, report) = match done.status {
        CompletionStatus::Completed => (ProjectRequestStatus::Answered, if text.is_empty() { "Terminó sin escribir un informe.".into() } else { text }),
        _ if text.is_empty() => (ProjectRequestStatus::Failed, "Se interrumpió antes de terminar.".into()),
        _ => (ProjectRequestStatus::Failed, format!("Se interrumpió antes de terminar. Lo que llegó a escribir:\n\n{text}")),
    };
    Some((status, report, usage, Some(files)))
}
