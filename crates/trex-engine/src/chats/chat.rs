//! Un chat abierto que no necesita una ventana: lo que hacía `ChatView` además de pintarse.
//!
//! La sesión habla con el asistente; aquí se decide lo que pasa alrededor: qué nombre toma, cuándo se
//! entrega la cola, qué se guarda, qué avisa y qué ve el móvil. En la ventana eran efectos que corrían
//! tras cada cambio; aquí los hace una tarea por chat ([`Chat::watch`]) que mira el estado y decide.
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::deliveries::Deliveries;
use super::carry::{left, Carried};
use super::errands::Journal;
use super::observed::{Observed, Outcome};
use super::peers::{MemberPeers, Peers};
use super::pictures::{self, Pictures};
use super::replies::Replies;
use super::tab::Tab;
use super::{Chats, ChatNotice};
use crate::chat::commands::parse_command;
use crate::chat::describe::{chat_activity, conversation_title, AgentActivity};
use crate::chat::models::{current_model, model_name};
use crate::chat::permissions::default_agent_permission;
use crate::chat::references::{base_name, with_attached_files};
use crate::chat::remote::{
    current_activity, last_activity_at, pending_item, remote_detail, remote_need, remote_status, DetailInput, RemoteAction, RemoteDetail, RemoteFile,
    RemoteProject, RemoteSession,
};
use crate::chat::subagents::Branch;
use crate::chat::tasks::chat_tasks;
use crate::chat::{ChatItem, CompletionStatus, Decision, OutgoingImage, ProcessState, QuestionChoice, Tone};
use crate::config::Settings;
use crate::coordination::with_notes;
use crate::group::{BeforeSend, GroupSession};
use crate::launch::images::{image_preferences, ImageConfirm, ImageGrant};
use crate::queue::delivery::TurnDelivery;
use crate::queue::dispatch_queued_message;
use crate::session::{ChatSession, Outgoing, SessionEvent};
use crate::text::clip;

/// Imágenes y archivos por mensaje, igual que en la ventana.
const MAX_IMAGES: usize = 10;
const MAX_FILES: usize = 10;
/// Un turno más corto que esto no avisa de que terminó.
const MIN_WORK_MS: u64 = 1_500;
/// Mientras llega texto se mira el chat por tandas, como hacía la ventana.
const BATCH: Duration = Duration::from_millis(50);

/// Qué pasó con un mensaje.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Sent { Accepted, Queued }

/// Cuándo entregar lo que se escribe con el asistente trabajando.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum When {
    /// Lo que digan los ajustes: dentro de la respuesta en curso, o en la cola hasta que el asistente la lea.
    #[default]
    Usual,
    /// Cuando termine.
    After,
    /// Ya, aunque haya que interrumpirlo.
    Now,
}

/// Lo que escribe una persona en el compositor, en la ventana o en el móvil.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Written {
    pub text: String,
    pub images: Vec<OutgoingImage>,
    /// Rutas en el equipo del servidor. Van al final del mensaje.
    pub files: Vec<String>,
    pub when: When,
}

pub struct Chat {
    id: String,
    chats: Weak<Chats>,
    /// Carpeta donde trabaja: la de su proyecto o la de su worktree.
    cwd: String,
    session: Arc<dyn ChatSession>,
    delivery: Arc<TurnDelivery>,
    company: Company,
    deliveries: Arc<Deliveries>,
    replies: Replies,
    images: ImageGrant,
    pictures: Pictures,
    requests: watch::Receiver<Journal>,
    tab: Mutex<Tab>,
    flow: Mutex<Flow>,
    /// El contexto de otro chat que le falta por entregar (`carry.rs`).
    pub(super) carriage: Mutex<Option<Carried>>,
    /// Lo que cambió en su carpeta durante cada respuesta (`observed.rs`).
    pub(super) observed: Observed,
    /// Sube cuando cambia lo que se ve de él fuera de su sesión: su nombre, esa entrega o esos cambios.
    pub(super) notes: watch::Sender<u64>,
    /// Se están enseñando los envíos sin confirmar: cada uno, una sola vez.
    revealing: tokio::sync::Mutex<()>,
    /// Dos móviles pueden contestar lo mismo a la vez: solo cuenta el primero.
    answering: Mutex<()>,
    closed: CancellationToken,
}

/// Quién aparece en el registro del proyecto: el chat o, si es una sala o un equipo, cada uno de sus agentes.
enum Company { Alone(Peers), Group(Arc<dyn GroupSession>, MemberPeers) }

/// Las fases en las que una sala o un equipo no hacen nada por su cuenta: su asistente se puede cerrar.
const RESTING: [&str; 4] = ["idle", "completed", "failed", "paused"];

/// Lo que recuerda de una mirada a la siguiente.
#[derive(Default)]
struct Flow {
    /// Ya tiene nombre: el de su conversación o el de su primer mensaje.
    titled: bool,
    activity: AgentActivity,
    permissions: usize,
    wake: Wake,
    /// Se está guardando un mensaje en la cola: que nada se entregue a medias.
    saving: bool,
    /// Hasta dónde se apuntó el hilo para poder buscarlo.
    indexed: Option<String>,
    /// Los subagentes que ya se contaron en la lista.
    branches: Vec<Branch>,
}

/// Lo que se espera a que un chat recién abierto lea su cola antes de rechazar lo que se le escribe.
const LOADING: Duration = Duration::from_secs(10);

/// Un solo turno automático por tanda de mensajes en cola tras una respuesta que terminó bien. Si la
/// persona detuvo el chat o falló, esperan a que vuelva a escribir.
#[derive(Default)]
struct Wake { armed: bool, attempted: String, sending: bool }

/// Lo que hace falta del estado para decidir, sacado de una sola mirada.
struct Glance {
    activity: AgentActivity,
    permissions: usize,
    process: ProcessState,
    running: bool,
    conversation: Option<String>,
    mode: Option<String>,
    /// El que está usando el asistente, aunque nadie lo eligiera.
    permissions_mode: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    ending: Ending,
    completed: Option<bool>,
    outcome: Option<Outcome>,
    /// Lo último del hilo cuando nadie trabaja: si cambia, hay algo nuevo que se podrá buscar.
    last: Option<String>,
}

/// Cómo acaba el hilo ahora mismo.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending { Error, Turn { duration_ms: u64 }, FromQueue, Other }

impl Chat {
    pub(super) fn open(chats: &Arc<Chats>, tab: Tab, project_path: &str, session: Arc<dyn ChatSession>, events: mpsc::UnboundedReceiver<SessionEvent>) -> Arc<Self> {
        let cwd = tab.workspace.clone().unwrap_or_else(|| project_path.into());
        let (hub, backend) = (chats.hub().clone(), chats.backend().clone());
        let deliveries = Deliveries::new(hub.clone(), backend.clone(), &session, tab.id.clone(), cwd.clone());
        let (images, carriage) = (ImageGrant::new(backend.clone(), &tab.id), left(&tab));
        let company = match session.clone().group() {
            Some(group) => Company::Group(group, MemberPeers::new(hub, backend, cwd.clone())),
            None => Company::Alone(Peers::new(hub, backend, &session, tab.id.clone(), cwd.clone(), true)),
        };
        let chat = Arc::new(Self {
            id: tab.id.clone(),
            chats: Arc::downgrade(chats),
            delivery: TurnDelivery::new(&session),
            cwd,
            company,
            deliveries,
            replies: Replies::default(),
            images,
            pictures: Pictures::default(),
            requests: chats.requests(),
            flow: Mutex::new(Flow { titled: tab.conversation_id.is_some(), ..Flow::default() }),
            tab: Mutex::new(tab),
            notes: watch::channel(0).0,
            session,
            carriage: Mutex::new(carriage),
            observed: Observed::default(),
            revealing: tokio::sync::Mutex::default(),
            answering: Mutex::default(),
            closed: CancellationToken::new(),
        });
        tokio::spawn(chat.clone().watch(events));
        chat
    }

    pub fn id(&self) -> &str { &self.id }
    pub fn session(&self) -> &Arc<dyn ChatSession> { &self.session }
    pub(super) fn cwd(&self) -> &str { &self.cwd }
    pub(super) fn backend(&self) -> Option<Arc<dyn crate::Backend>> { Some(self.chats.upgrade()?.backend().clone()) }
    /// Si es una sala o un equipo.
    pub fn group(&self) -> Option<&Arc<dyn GroupSession>> { if let Company::Group(group, _) = &self.company { Some(group) } else { None } }
    pub(super) fn replies(&self) -> &Replies { &self.replies }
    /// Se cancela al cerrar el chat.
    pub(super) fn closing(&self) -> &CancellationToken { &self.closed }
    pub(super) fn peers(&self) -> Option<&Peers> { if let Company::Alone(peers) = &self.company { Some(peers) } else { None } }
    pub fn tab(&self) -> Tab { self.lock_tab().clone() }
    pub fn title(&self) -> String { self.lock_tab().title.clone() }
    pub(super) fn notes(&self) -> watch::Receiver<u64> { self.notes.subscribe() }

    fn lock_tab(&self) -> MutexGuard<'_, Tab> { self.tab.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }
    fn lock_flow(&self) -> MutexGuard<'_, Flow> { self.flow.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    /// Cambia lo que se guarda del chat; si algo cambió, se guarda y se avisa a quien lo muestra.
    pub(super) fn update(&self, change: impl FnOnce(&mut Tab)) {
        let (changed, title) = {
            let mut tab = self.lock_tab();
            let before = tab.clone();
            change(&mut tab);
            (*tab != before, Some((tab.label(), tab.title.clone())).filter(|(label, _)| *label != before.label()))
        };
        if let Some((label, title)) = title {
            match self.group() {
                Some(group) => group.rename(&title),
                None => self.session.configure(&mut |options| options.chat_label = Some(label.clone())),
            }
            self.notes.send_modify(|version| *version += 1);
        }
        if changed { if let Some(chats) = self.chats.upgrade() { chats.changed(Some(&self.id)); } }
    }

    pub(super) fn apply_settings(&self, settings: &Settings) {
        let tab = self.tab();
        self.session.configure(&mut |options| tab.share(settings, options));
    }

    /// El nombre que tiene en la ventana.
    pub(super) fn rename(&self, title: &str) {
        self.update(|tab| tab.title = title.trim().into());
    }

    /// No hace nada ni lo dejó haciendo: su asistente se puede cerrar y volver a arrancar cuando haga falta.
    pub(super) fn rests(&self) -> bool {
        let busy = { let flow = self.lock_flow(); flow.saving || flow.wake.sending };
        let live = |session: &Arc<dyn ChatSession>| session.terminals().is_some_and(|terminals| terminals.snapshot().entries.iter().any(|terminal| terminal.state.is_live()));
        let background = live(&self.session) || self.group().is_some_and(|group| {
            // Uno que está entre dos pasos sigue solo en cuanto acabe lo que espera.
            !group.saved().value["phase"].as_str().is_some_and(|phase| RESTING.contains(&phase)) || group.members().iter().any(|member| live(&member.session))
        });
        // Uno que nadie abrió todavía ni siquiera ha arrancado.
        !busy && !background && self.session.read(|state| state.process != ProcessState::Starting && chat_activity(state) == AgentActivity::Idle)
    }

    pub fn running(&self) -> bool { self.session.read(|state| state.pending_turns > 0) }

    /// Cierra el asistente y deja de vigilarlo. La conversación sigue guardada en su cuenta.
    pub(super) fn close(&self) {
        self.closed.cancel();
        self.delivery.close();
        match &self.company { Company::Alone(peers) => peers.leave(), Company::Group(_, members) => members.leave() }
        self.session.clone().close();
    }

    // --- Vigilancia ----------------------------------------------------------------------

    async fn watch(self: Arc<Self>, mut events: mpsc::UnboundedReceiver<SessionEvent>) {
        let queue = self.session.queue();
        let (mut state, mut queued, mut notes) = (self.session.changes(), queue.changes(), self.peers().map(Peers::changes));
        let (mut requests, mut delivered) = (self.requests.clone(), self.deliveries.changes());
        let noted = async |notes: &mut Option<watch::Receiver<u64>>| match notes { Some(notes) => notes.changed().await, None => std::future::pending().await };
        let moved = async |children: &mut Option<watch::Receiver<u64>>| if match children { Some(children) => children.changed().await.is_err(), None => true } { std::future::pending().await };
        let Some(mut attended) = self.chats.upgrade().map(|chats| chats.attended.subscribe()) else { return };
        let mut only_branches = false;
        loop {
            // Un equipo puede estrenar sesión, y con ella otros subagentes: se pregunta cada vez, antes de mirar.
            let mut children = self.session.subagents().map(|children| children.changes());
            if std::mem::take(&mut only_branches) { self.count_branches(); } else { self.observe(); }
            tokio::select! {
                () = self.closed.cancelled() => return,
                () = moved(&mut children) => only_branches = true,
                changed = state.changed() => if changed.is_err() { return },
                changed = queued.changed() => if changed.is_err() { return },
                changed = noted(&mut notes) => if changed.is_err() { return },
                changed = attended.changed() => if changed.is_err() { return },
                changed = requests.changed() => if changed.is_err() { return },
                changed = delivered.changed() => if changed.is_err() { return },
                Some(event) = events.recv() => self.process_changed(event),
            }
            tokio::select! {
                () = self.closed.cancelled() => return,
                () = tokio::time::sleep(BATCH) => {}
            }
        }
    }

    /// Los subagentes que se ven debajo de este chat: los que lanzó su asistente y, si es un equipo, los suyos.
    pub fn branches(&self) -> Vec<Branch> {
        let own = self.session.subagents().map(|children| children.inspect(|children| children.iter().map(Branch::from).collect::<Vec<_>>())).unwrap_or_default();
        own.into_iter().chain(self.group().map(|group| group.workers()).unwrap_or_default()).collect()
    }

    /// Avisa a la lista si apareció un subagente o cambió cómo va. Lo que escriben no le importa.
    fn count_branches(&self) {
        let now = self.branches();
        { let mut flow = self.lock_flow(); if flow.branches == now { return; } flow.branches = now; }
        if let Some(chats) = self.chats.upgrade() { chats.changed(Some(&self.id)); }
    }

    fn process_changed(&self, event: SessionEvent) {
        self.update(|tab| match event {
            SessionEvent::Running => { tab.exited = false; tab.exit_code = None; }
            SessionEvent::Titled(title) => { tab.name_automatically(&title); }
            SessionEvent::Exited(code) => { tab.exited = true; tab.exit_code = code; tab.activity = AgentActivity::Idle; }
        });
    }

    fn glance(&self) -> Glance {
        self.session.read(|state| {
            let completed = state.last_completion.as_ref().map(|completion| completion.status == CompletionStatus::Completed);
            let has_messages = state.items.iter().any(|item| matches!(item, ChatItem::User(_)));
            let activity = chat_activity(state);
            Glance {
                activity,
                last: state.items.last().filter(|_| activity == AgentActivity::Idle && has_messages).map(|item| item.id().to_string()),
                permissions: crate::chat::content::pending_permissions(&state.items).count(),
                process: state.process,
                running: state.pending_turns > 0,
                // Se guarda en cuanto tiene un mensaje: Codex abre el hilo antes.
                conversation: state.session_id.clone().filter(|_| has_messages),
                mode: state.mode_choice.clone(),
                permissions_mode: state.permission_mode.clone(),
                model: state.model_choice.clone(),
                effort: state.effort_choice.clone(),
                ending: match state.items.last() {
                    Some(ChatItem::Notice(notice)) if notice.tone == Tone::Error => Ending::Error,
                    Some(ChatItem::Turn(turn)) => Ending::Turn { duration_ms: turn.duration_ms },
                    Some(ChatItem::User(user)) if user.from_queue == Some(true) => Ending::FromQueue,
                    _ => Ending::Other,
                },
                completed,
                outcome: state.last_completion.as_ref().map(|completion| Outcome { id: completion.id.clone(), completed: completion.status == CompletionStatus::Completed,
                    turn: state.items.last().and_then(|item| if let ChatItem::Turn(turn) = item { Some(turn.id.clone()) } else { None }) }),
            }
        })
    }

    /// Con la ventana de Trex a cargo, ella entrega la cola, avisa de lo dudoso y habla con las demás sesiones,
    /// como siempre; aquí se guarda el chat y se deja todo listo para seguir si ella se cierra.
    fn observe(self: &Arc<Self>) {
        let Some(chats) = self.chats.upgrade() else { return };
        let attended = chats.attended();
        let mut now = self.glance();
        // Los agentes de un grupo trabajan a la vez: no se sabría de quién es cada cambio.
        if self.group().is_none() { self.follow_folder(now.running, now.outcome.take()); }
        self.tell_it_was_cut_short(&now);
        self.remember(&chats, &now);
        self.announce(&chats, &now, attended);
        let settings = chats.settings();
        let busy = self.lock_flow().saving;
        self.delivery.observe(self.delivers(&settings), busy);
        if !attended { self.reveal_uncertain(&now, busy); }
        self.deliver_waiting(&now, attended);
        self.follow_carriage(now.process, now.running, attended);
        match &self.company {
            Company::Alone(peers) => {
                self.allow_images(&settings, &now);
                if attended { peers.hand_over(); self.deliveries.hand_over(); } else { self.listen(&chats, peers, &now); }
            }
            // La ventana solo enseña los grupos: sus agentes están en el registro desde aquí, haya ventana o no.
            Company::Group(group, members) => members.follow(group.members()),
        }
        self.count_branches();
        chats.phone().changed(&self.id);
    }

    /// Tras un corte de luz o un reinicio nadie retoma el trabajo por su cuenta: la persona decide.
    fn tell_it_was_cut_short(&self, now: &Glance) {
        if now.process != ProcessState::Ready || !std::mem::take(&mut self.lock_tab().cut_short) { return; }
        self.session.notice(Tone::Warn, "El servidor se cerró mientras este chat trabajaba, así que la respuesta quedó a medias. Escribe para que siga.");
        if let Some(chats) = self.chats.upgrade() { chats.changed(Some(&self.id)); }
    }

    /// Lo que se escribe entra solo en la respuesta en curso. Un grupo reparte él sus mensajes: van siempre a la cola.
    fn delivers(&self, settings: &Settings) -> bool { settings.auto_deliver_messages && self.group().is_none() }

    /// Lo que se elige en el chat queda guardado con él: sigue igual al reabrirlo.
    fn remember(&self, chats: &Arc<Chats>, now: &Glance) {
        if let Some(group) = self.group() {
            let saved = group.saved();
            // La conversación, el modelo y los permisos son de cada agente y van en lo que guarda el grupo.
            self.update(|tab| { tab.activity = now.activity; tab.rest.insert(saved.field.into(), saved.value); });
            return;
        }
        self.update(|tab| {
            tab.activity = now.activity;
            if now.conversation.is_some() { tab.conversation_id.clone_from(&now.conversation); }
            if now.mode.is_some() { tab.mode.clone_from(&now.mode); }
            tab.model.clone_from(&now.model);
            tab.effort.clone_from(&now.effort);
        });
        // Planificar es pasajero: los chats nuevos heredan el último modo de trabajo.
        if let Some(mode) = now.mode.as_deref().filter(|mode| *mode != "plan") { chats.remember_mode(self.session.provider(), mode); }
    }

    fn announce(&self, chats: &Arc<Chats>, now: &Glance, attended: bool) {
        let (activity, permissions) = {
            let mut flow = self.lock_flow();
            (std::mem::replace(&mut flow.activity, now.activity), std::mem::replace(&mut flow.permissions, now.permissions))
        };
        if now.permissions > permissions { chats.notify(self, ChatNotice::Attention); }
        // No se mira si se le vio trabajar: una respuesta inmediata empieza y acaba entre dos avisos.
        if !attended && now.last.is_some() && std::mem::replace(&mut self.lock_flow().indexed, now.last.clone()) != now.last { self.index(chats); }
        if activity == AgentActivity::Idle || now.activity != AgentActivity::Idle { return; }
        if !attended { chats.launcher().sync_memory_soon(&self.cwd); }
        if now.process == ProcessState::Exited { return; }
        match now.ending {
            Ending::Error => chats.notify(self, ChatNotice::Error),
            Ending::Turn { duration_ms } if duration_ms >= MIN_WORK_MS => chats.notify(self, ChatNotice::Ready),
            _ => {}
        }
    }

    // --- Cola ------------------------------------------------------------------------------

    fn deliver_waiting(self: &Arc<Self>, now: &Glance, attended: bool) {
        let queue = self.session.queue();
        let (pending, direct) = queue.inspect(|snapshot| {
            let unread: Vec<&str> = snapshot.messages.iter().map(|message| message.id.as_str()).collect();
            // El recibo sin confirmar forma parte de la clave: lo que llegó detrás de él también tiene su turno.
            let receipt = snapshot.receipt.as_ref().map(|receipt| receipt.id.as_str()).unwrap_or_default();
            ((!unread.is_empty()).then(|| format!("{receipt}|{}", unread.join(","))), !snapshot.outbox.is_empty())
        });
        {
            let mut flow = self.lock_flow();
            if now.running && pending.is_some() { flow.wake.armed = true; }
            // Lo que pase al terminar lo decide la ventana: si se cierra después, no se entrega dos veces.
            if attended { if !now.running { flow.wake.armed = false; } return; }
            let Some(pending) = pending else { return };
            if now.running || flow.saving || direct || !flow.wake.armed || flow.wake.attempted == pending || now.process != ProcessState::Ready { return; }
            flow.wake.armed = false;
            // Una parada o un error nunca cuentan como un turno que terminó bien.
            if now.completed == Some(false) { return; }
            let ended = match now.ending {
                Ending::Turn { .. } => true,
                Ending::FromQueue => now.completed == Some(true),
                _ => false,
            };
            if !ended { return; }
            flow.wake.attempted = pending;
        }
        self.wake_queue();
    }

    /// Entrega todo lo que haya en la cola como el siguiente turno.
    fn wake_queue(self: &Arc<Self>) {
        let queue = self.session.queue();
        let direct = queue.inspect(|snapshot| !snapshot.outbox.is_empty());
        let running = self.running();
        {
            let mut flow = self.lock_flow();
            if flow.wake.sending || flow.saving || direct || running || !queue.ready() { return; }
            flow.wake.sending = true;
        }
        let chat = self.clone();
        tokio::spawn(async move {
            chat.session.clone().deliver_queued().await;
            chat.lock_flow().wake.sending = false;
        });
    }

    /// Cuando el asistente queda libre ya no va a confirmar lo que se le mandó durante el turno.
    fn reveal_uncertain(self: &Arc<Self>, now: &Glance, busy: bool) {
        let queue = self.session.queue();
        if now.running || busy || now.process == ProcessState::Starting || !queue.ready() || self.delivery.sending().is_some() { return; }
        if queue.inspect(|snapshot| snapshot.outbox.is_empty()) || self.revealing.try_lock().is_err() { return; }
        let chat = self.clone();
        tokio::spawn(async move { chat.set_aside_uncertain().await; });
    }

    /// Un envío directo que no se confirmó bloquea la cola hasta que alguien lo revisa, y aquí no hay una
    /// ventana donde hacerlo: se deja a la vista en el chat, con su texto, y la cola sigue.
    async fn set_aside_uncertain(self: &Arc<Self>) {
        let _revealing = self.revealing.lock().await;
        let queue = self.session.queue();
        for (id, text) in queue.inspect(|snapshot| snapshot.outbox.iter().map(|entry| (entry.id.clone(), entry.message.text.clone())).collect::<Vec<_>>()) {
            if queue.ack_direct(&id).await.is_err() { continue; }
            self.session.notice(Tone::Warn, &format!("No se pudo confirmar si el asistente recibió este mensaje. Si no lo tuvo en cuenta, envíalo otra vez:\n{}", clip(&text, 2_000)));
        }
    }

    // --- Otras sesiones y otros proyectos -------------------------------------------------------

    /// Quien crea las imágenes es siempre el servidor: las que estén en marcha siguen si se cierra la ventana.
    fn allow_images(&self, settings: &Settings, now: &Glance) {
        let tab = self.tab();
        let provider = self.session.provider();
        let mode = match now.permissions_mode.as_deref().or(now.mode.as_deref()) { Some("manual") => "default", Some(mode) => mode, None => default_agent_permission(provider).unwrap_or_default() };
        let request = self.images.update(settings, provider, &tab.image_scope(&self.cwd), mode, false);
        tokio::spawn(async move { let _ = request.await; });
    }

    /// Cambió alguna de las imágenes que creó este chat.
    pub(super) async fn images_changed(&self) {
        let _reading = self.pictures.reading.lock().await;
        let Some(chats) = self.chats.upgrade() else { return };
        let Ok(jobs) = chats.backend().call("images_jobs", json!({ "session": self.id })).await else { return };
        let for_all = image_preferences(chats.settings().image_generation.as_ref()).confirm == ImageConfirm::Session;
        let Some(fresh) = self.pictures.set(&jobs, for_all) else { return };
        chats.phone().changed(&self.id);
        if fresh { chats.notify(self, ChatNotice::Attention); }
    }

    fn listen(self: &Arc<Self>, chats: &Arc<Chats>, peers: &Peers, now: &Glance) {
        let label = self.lock_tab().label();
        peers.observe(&label);
        if now.running && now.process == ProcessState::Ready { self.replies.observe(chats, self, peers); }
        let queue = self.session.queue();
        let has_queued = queue.inspect(|snapshot| !snapshot.messages.is_empty() || snapshot.receipt.is_some() || !snapshot.outbox.is_empty());
        let free = !now.running && self.carried().is_none() && now.process == ProcessState::Ready && !has_queued && queue.ready() && !self.lock_flow().saving;
        let stopped = now.completed == Some(false);
        // Cada cosa en su turno: lo que ya se está entregando va antes.
        peers.wake_if_free(free && !self.deliveries.sending(), stopped);
        let journal = self.requests.borrow().clone();
        if self.deliveries.observe(&journal, free && !peers.sending(), stopped) { chats.notify(self, ChatNotice::Waiting); }
    }

    // --- Lo que pide una persona ------------------------------------------------------------

    /// Lo que se escriba ahora irá a la cola: el asistente está trabajando.
    fn queues(&self) -> bool { self.running() }

    /// Lo que manda el móvil.
    pub async fn send(self: &Arc<Self>, text: &str, files: Vec<RemoteFile>) -> Result<Sent, String> {
        let chats = self.chats.upgrade().ok_or("El chat ya no está abierto.")?;
        // Lo que sube el móvil ya está guardado en este equipo y ya viene reducido: las imágenes se
        // leen y el resto viaja como ruta al final del mensaje.
        let (mut pictures, mut documents) = (Vec::new(), Vec::new());
        for file in files {
            if file.image && pictures.len() < MAX_IMAGES { pictures.push(file) } else if documents.len() < MAX_FILES { documents.push(file) }
        }
        let mut images = Vec::new();
        for picture in &pictures {
            let read = chats.backend().call("read_image_file", json!({ "path": picture.path, "project": null })).await
                .ok().and_then(|data| serde_json::from_value::<OutgoingImage>(data).ok());
            images.push(read.ok_or_else(|| format!("No se pudo abrir «{}».", picture.name))?);
        }
        self.write(Written { text: text.into(), images, files: documents.into_iter().map(|file| file.path).collect(), when: When::Usual }).await
    }

    /// Entrega lo que escribió la persona: como mensaje nuevo o, con el asistente trabajando, como haya elegido.
    pub async fn write(self: &Arc<Self>, Written { text, images, files, when }: Written) -> Result<Sent, String> {
        let chats = self.chats.upgrade().ok_or("El chat ya no está abierto.")?;
        let queue = self.session.queue();
        if !queue.loaded(LOADING).await { return Err("La cola de la sesión aún se está cargando. Prueba en unos segundos.".into()); }
        if let Some(reason) = self.group().and_then(|group| group.locked()) { return Err(reason); }
        if self.carried().is_some() { return Err("Espera a que termine de entregarse el contexto.".into()); }
        if text.trim().is_empty() && images.is_empty() && files.is_empty() { return Err("El mensaje está vacío.".into()); }

        let previews: Vec<String> = images.iter().map(|image| format!("data:{};base64,{}", image.media_type, image.data)).collect();
        let message = with_attached_files(text.trim(), &files);
        if let Some(group) = self.group() {
            match group.clone().before_send(Outgoing { text: message.clone(), images: images.clone(), previews: previews.clone(), display: None }).await {
                BeforeSend::Accepted => return Ok(Sent::Accepted),
                BeforeSend::Blocked(reason) => return Err(reason),
                BeforeSend::Continue => {}
            }
        }
        // La persona interviene: la conversación entre agentes vuelve a tener margen.
        if let Some(peers) = self.peers() { peers.person_spoke(); }

        let waiting = queue.inspect(|snapshot| !snapshot.messages.is_empty() || snapshot.receipt.is_some() || !snapshot.outbox.is_empty());
        let turn = || self.session.read(|state| state.pending_message_ids.first().cloned());
        // Un grupo reparte él sus mensajes: nada se adelanta a su cola.
        let now = when == When::Now && self.group().is_none();
        if (self.queues() || waiting) && !now {
            let running = self.queues();
            {
                let mut flow = self.lock_flow();
                if running { flow.wake.armed = true; }
                flow.saving = true;
            }
            let saved = if when == When::After { self.delivery.enqueue_after(message, images, previews).await }
                else { self.delivery.enqueue(message, images, previews, self.delivers(&chats.settings())).await };
            self.lock_flow().saving = false;
            saved.map_err(|error| error.to_string())?;
            // Con el chat parado, escribir es pedirle que siga: recibe lo que esperaba y esto, en orden.
            if !running {
                self.set_aside_uncertain().await;
                self.wake_queue();
            }
            return Ok(if running { Sent::Queued } else { Sent::Accepted });
        }

        // Un comando no da nombre a la conversación: se lo dará el primer mensaje de verdad.
        let command = images.is_empty() && files.is_empty() && parse_command(&text).is_some();
        if !command && !std::mem::replace(&mut self.lock_flow().titled, true) {
            let title = match text.trim() {
                "" if files.len() == 1 && images.is_empty() => base_name(&files[0]).to_string(),
                "" if !files.is_empty() => "Archivos adjuntos".into(),
                "" if images.len() == 1 => "Imagen".into(),
                "" => "Imágenes".into(),
                text => text.to_string(),
            };
            let title = conversation_title(&title);
            self.update(|tab| { tab.name_automatically(&title); });
        }
        let running = turn();
        // Un comando del asistente va tal cual, sin avisos delante.
        let notes = match self.peers() { Some(peers) if !command => peers.pending().await, _ => Vec::new() };
        if now && turn() != running { return Err("El turno cambió. Revisa el mensaje antes de enviarlo de nuevo.".into()); }
        let display = (!notes.is_empty()).then(|| message.clone());
        let outgoing = Outgoing { text: with_notes(&notes, &message), images, previews, display };
        let accepted = if now && running.is_some() { self.session.clone().send_now(outgoing).await } else { self.session.clone().send(outgoing).await };
        if !accepted { return Err("El asistente no aceptó el mensaje. Vuelve a intentarlo.".into()); }
        if let Some(peers) = self.peers() { peers.delivered(notes.into_iter().map(|note| note.id).collect()); }
        Ok(Sent::Accepted)
    }

    /// Manda ya uno de los mensajes que esperan, aunque haya que interrumpir al asistente. Si no se sabe si llegó, se queda
    /// apartado para que lo revise la persona.
    pub async fn deliver_now(self: &Arc<Self>, id: &str) -> Result<(), String> {
        // Un grupo reparte él sus mensajes y dice cuál se puede adelantar.
        if let Some(reason) = self.group().and_then(|group| group.send_reason(id)) { return Err(reason); }
        let queue = self.session.queue();
        if !queue.loaded(LOADING).await { return Err("La cola de la sesión aún se está cargando. Prueba en unos segundos.".into()); }
        if queue.inspect(|snapshot| !snapshot.outbox.is_empty()) { return Err("Revisa el envío directo pendiente antes de enviar otro mensaje de la cola.".into()); }
        let message = queue.inspect(|snapshot| snapshot.messages.iter().find(|message| message.id == id).cloned()).ok_or("Ese mensaje ya no está en la cola.")?;
        self.lock_flow().wake.armed = false;
        let session = self.session.clone();
        dispatch_queued_message(&queue, &message, |message| async move { Ok(session.send_now(message.into()).await) }, || true).await.map_err(|error| error.to_string())
    }

    /// Detiene la respuesta en curso. Los mensajes en cola se quedan esperando.
    pub fn stop(&self) {
        self.delivery.stop();
        self.session.clone().interrupt();
    }

    /// Lo que se contesta a una petición de crear imágenes.
    async fn answer_picture(&self, card: &str, job: &str, allowed: bool) -> Result<(), String> {
        if !self.pictures.waits(card) { return Err("Esa petición ya se respondió.".into()); }
        let chats = self.chats.upgrade().ok_or("El chat ya no está abierto.")?;
        chats.backend().call("images_decide", json!({ "session": self.id, "id": job, "approve": allowed })).await.map(|_| ()).map_err(|error| error.to_string())
    }

    pub fn answer(&self, item: &str, allowed: bool, remember: bool, choices: Option<Vec<QuestionChoice>>) -> Result<(), String> {
        let _answering = self.answering.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let pending = self.session.read(|state| state.items.iter().filter_map(ChatItem::as_permission).any(|card| card.id == item && card.state == Decision::Pending));
        if !pending { return Err("Esa petición ya se respondió.".into()); }
        if let Some(reason) = self.group().and_then(|group| group.locked()) { return Err(reason); }
        self.session.clone().answer(item, allowed, remember, choices);
        Ok(())
    }

    /// Ejecuta una orden del móvil; el error se le enseña tal cual.
    pub async fn run(self: &Arc<Self>, action: RemoteAction) -> Result<(), String> {
        match action {
            RemoteAction::Send { text, files } => self.send(&text, files).await.map(|_| ()),
            RemoteAction::Interrupt => {
                if !self.running() { return Err("La sesión ya no está trabajando.".into()); }
                self.stop();
                Ok(())
            }
            RemoteAction::Answer { item, allowed, remember, choices } => if let Some(job) = pictures::job(&item) { self.answer_picture(&item, job, allowed).await } else { self.answer(&item, allowed, remember, choices) },
        }
    }

    // --- Lo que ve el móvil --------------------------------------------------------------------

    pub fn summary(&self) -> RemoteSession {
        let tab = self.tab();
        let chats = self.chats.upgrade();
        let (name, path) = chats.as_ref().and_then(|chats| chats.project(&tab.project_id)).map(|project| (project.name, project.path)).unwrap_or_default();
        let cwd = tab.workspace.clone().unwrap_or(path);
        let order = chats.map_or(usize::MAX, |chats| chats.project_order(&tab.project_id));
        // Antes de leer: lo que contesta un grupo pide el mismo candado.
        let (provider, agent) = (self.session.provider(), self.agent(&tab));
        self.session.read(|state| self.pictures.read(state, |state| {
            let model = current_model(&state.models, state.model.as_deref(), state.model_choice.as_deref());
            RemoteSession {
                id: self.id.clone(),
                title: if tab.title.is_empty() { "Sesión nueva".into() } else { tab.title.clone() },
                project: RemoteProject { id: tab.project_id.clone(), name, path: cwd.clone(), order: order as u64 },
                provider,
                agent,
                model: model.map(model_name).or_else(|| state.model.clone()),
                status: remote_status(state),
                need: remote_need(pending_item(&state.items), &cwd),
                activity: current_activity(&state.items, &cwd),
                updated_at: last_activity_at(state, 0),
            }
        }))
    }

    fn agent(&self, tab: &Tab) -> String {
        self.group().map(|group| group.agent()).filter(|name| !name.is_empty()).unwrap_or_else(|| tab.agent().into())
    }

    pub fn detail(&self) -> RemoteDetail {
        let tab = self.tab();
        let queued = self.session.queue().inspect(|snapshot| snapshot.messages.len());
        let (tasks, locked, agent) = (self.group().and_then(|group| group.tasks()), self.group().and_then(|group| group.locked()), self.agent(&tab));
        self.session.read(|state| self.pictures.read(state, |state| {
            let tasks = tasks.unwrap_or_else(|| chat_tasks(&state.items, &agent));
            remote_detail(DetailInput {
                id: &self.id,
                state,
                cwd: &self.cwd,
                tasks: &tasks,
                queues: state.pending_turns > 0,
                queued,
                // Aquí el historial se carga en cuanto alguien mira el chat.
                dormant: false,
                locked,
            })
        }))
    }
}
