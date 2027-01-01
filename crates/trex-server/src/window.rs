//! La ventana de Trex de este equipo: qué le pide al servidor y qué pasa cuando se cierra.
//!
//! Mientras está conectada, ella atiende a los móviles y al navegador y muestra los chats, que viven aquí
//! (`trex_engine::chats`). En cuanto su conexión se corta, porque se cerró o porque falló, el servidor sigue
//! él solo con lo mismo; al volver a abrirse, ella lo retoma donde esté.
use std::collections::HashMap;
use std::sync::{Arc, Mutex as Lock, MutexGuard, Weak};
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use trex_core::Core;
use trex_engine::chats::{ChatAction, Chats, Entry, HandOff, Mirror, NewChat, Plan};
use trex_engine::launch::profiles::launch_for_profile;
use trex_engine::{Backend, Failure};
use trex_protocol::server::Link;
use trex_protocol::{
    ActOnChat, Acted, Alert, AnswerDesk, AskImages, AttendDesk, Away, BrowserDesk, Call, ChangeProject, ChangeSettings, CloseChat, Desk, FaceDesk, FollowChat, FollowTerminal, ForgetMemory, GetHome, HandOffChat, Home, HomeChat, MoveChat,
    MoveProject, NewTerminal, OpenChat, PackChat, FindFiles, FindText, Found, PastChat, PastChats, PlanChat, ResizeTerminal, RestartTerminal, ReviewDesk, RunCommand, SeenTerminal, StartChat, SyncDesk, UnfollowChat, UnfollowTerminal,
    WriteTerminal, ShowDesk, ALERT, CHAT, IMAGES, SHOW,
};

use crate::control::{run, unknown, Answer};
use crate::log::Log;
use crate::daemon::session_status;
use crate::relay::Relay;
use crate::terminals::Terminals;

/// Una ventana que se recarga o se vuelve a conectar enseguida no se ha ido.
const GRACE: Duration = Duration::from_millis(1_500);
/// Lo que se espera a la ventana que arrancó este servidor antes de empezar sin ella.
const FIRST: Duration = Duration::from_secs(15);
/// Las conversaciones que se enseñan de un proyecto para retomar una.
const MOST_PAST: usize = 500;
/// Los cambios seguidos de un chat viajan juntos.
const BATCH: Duration = Duration::from_millis(50);
/// Sin ventana, sin nada en marcha y sin móviles que atender, lo que tarda en irse el que arrancó la ventana.
const ALONE: Duration = Duration::from_secs(300);

pub struct Window {
    me: Weak<Self>,
    core: Core,
    chats: Arc<Chats>,
    relay: Arc<Relay>,
    log: Arc<Log>,
    /// Quién está a cargo. Los cambios van de uno en uno: cada relevo suelta y toma los mismos puertos.
    charge: Mutex<Charge>,
    /// Las ventanas conectadas, por orden de llegada. Lo normal es una; en desarrollo puede haber otra.
    windows: Lock<Vec<Link>>,
    /// Las que solo enseñan lo de aquí, y si la persona las tiene delante: se les cuenta lo que merece atención.
    viewers: Lock<Vec<(Link, bool)>>,
    following: Lock<HashMap<(u64, String), Following>>,
    terminals: Terminals,
}

/// Lo que la ventana puede pedir de las imágenes. El permiso de cada chat para crearlas lo da el servidor.
const PICTURES: [&str; 6] = ["images_jobs", "images_create", "images_decide", "images_library", "images_import", "images_native"];

/// Lo que contesta la búsqueda, con la forma que espera una ventana.
fn found(list: Vec<Value>) -> Answer<Vec<Found>> { list.into_iter().map(serde_json::from_value).collect::<Result<_, _>>().map_err(|error| format!("La búsqueda respondió algo que no se entiende: {error}")) }

/// Lo que puede pedir cualquier ventana, aunque el servidor no sea el de su equipo.
pub const SHARED: [&str; 28] = [ShowDesk::METHOD, FaceDesk::METHOD, AskImages::METHOD, FindText::METHOD, FindFiles::METHOD, PlanChat::METHOD, PackChat::METHOD, HandOffChat::METHOD, GetHome::METHOD, ChangeSettings::METHOD, RunCommand::METHOD, StartChat::METHOD, PastChats::METHOD, OpenChat::METHOD, CloseChat::METHOD, FollowChat::METHOD,
    UnfollowChat::METHOD, ActOnChat::METHOD, MoveChat::METHOD, ChangeProject::METHOD, MoveProject::METHOD, NewTerminal::METHOD, FollowTerminal::METHOD, UnfollowTerminal::METHOD,
    SeenTerminal::METHOD, WriteTerminal::METHOD, ResizeTerminal::METHOD, RestartTerminal::METHOD];

/// Los comandos del núcleo que usa una ventana. Quedan fuera los que guardan la configuración, los que son de los
/// asistentes (su cola, su memoria, sus herramientas) y los que lanzan programas: de todo eso se ocupa el servidor.
const COMMANDS: &[&str] = &[
    "app_info", "detect_claude", "detect_codex", "list_project_folders", "project_icon", "project_requests_snapshot", "project_request_cancel", "project_request_reassign", "project_requests_delivered",
    "detect_account_dir", "antigravity_runtime", "antigravity_install", "antigravity_update_status", "codex_context_windows", "claude_update_channel", "cli_latest", "update_cli",
    "integration_dependencies", "github_connection_status",
    "trex_cli_installed", "trex_cli_status", "blender_bridge", "hyperframes_admin", "trex_desktop_status", "trex_a11y_status", "trex_a11y_windows", "trex_a11y_save_scope",
    "trex_cli_profiles", "trex_cli_models", "trex_cli_save_profile", "trex_cli_remove_profile", "trex_cli_conversations",
    "list_conversations", "read_conversation", "chat_workspace_index", "chat_workspace_search", "chat_workspace_history", "chat_workspace_files",
    "memory_enabled", "memory_overview", "memory_set_enabled", "memory_read", "memory_write", "memory_forget", "memory_approve", "memory_move", "memory_restore",
    "skill_overview", "skill_set_mode", "skill_change",
    "images_check", "images_jobs", "images_create", "images_decide", "images_library", "images_import", "images_native",
    "read_image_file", "read_file_part", "attach_file_part", "file_info", "save_file_copy", "save_file_data", "list_project_files",
    "git_branch", "git_turn_state", "git_turn_committed", "git_branches", "git_switch_branch", "git_create_branch", "git_project_history", "git_project_status", "git_project_diff",
    "git_project_action", "github_pull_request", "github_branch_pull_requests", "worktree_list", "worktree_cleanup", "worktree_directory_available",
    "coordination_sync", "coordination_release",
    "browser_bridge_status", "browser_bridge_configure", "browser_bridge_pairing_start", "browser_bridge_pairing_cancel", "browser_bridge_revoke", "browser_lab",
    "voice_think", "voice_recent_commits", "remote_publish_theme",
];

/// La cuota de la cuenta de un perfil. No es del núcleo: la lee el motor, que ya la comparte con los equipos.
const ACCOUNT: &str = "account_usage";
/// Los modelos que ofrece un perfil. Tampoco: se los pregunta el motor a su asistente.
const MODELS: &str = "profile_models";

/// Los que cambian lo que recuerda un proyecto: sus asistentes lo tienen que saber.
const REMEMBERING: [&str; 7] = ["memory_write", "memory_forget", "memory_approve", "memory_move", "memory_restore", "skill_set_mode", "skill_change"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charge {
    /// Se espera a la ventana que lo arrancó.
    Nobody,
    Server,
    Window(u64),
}

#[derive(Clone)]
struct Following { link: Link, stream: u64, mirror: Arc<Mutex<Mirror>>, stop: CancellationToken }

impl Window {
    pub fn new(core: Core, chats: Arc<Chats>, relay: Arc<Relay>, log: Arc<Log>) -> Arc<Self> {
        let terminals = Terminals::new(core.clone(), chats.clone());
        Arc::new_cyclic(|me| Self { me: me.clone(), terminals, core, chats, relay, log, charge: Mutex::new(Charge::Nobody), windows: Lock::default(), viewers: Lock::default(), following: Lock::default() })
    }

    pub fn terminals(&self) -> &Terminals { &self.terminals }

    fn windows(&self) -> MutexGuard<'_, Vec<Link>> { self.windows.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    fn viewers(&self) -> MutexGuard<'_, Vec<(Link, bool)>> { self.viewers.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    fn follows(&self) -> MutexGuard<'_, HashMap<(u64, String), Following>> { self.following.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    /// Empieza a atender. Si lo arrancó una ventana, le da tiempo a ponerse a cargo.
    pub async fn start(&self, for_window: bool) {
        if for_window { tokio::time::sleep(FIRST).await; }
        let mut charge = self.charge.lock().await;
        if *charge == Charge::Nobody { *charge = Charge::Server; self.core.start(); }
    }

    /// Termina cuando el servidor lleva un rato sin nada que hacer.
    pub async fn idle(&self) {
        let mut since = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(ALONE / 10).await;
            let alone = *self.charge.lock().await == Charge::Server && self.viewers().is_empty() && self.chats.working() == 0 && !self.terminals.busy() && !self.core.remote().summary().enabled;
            if !alone { since = tokio::time::Instant::now(); } else if since.elapsed() >= ALONE { return; }
        }
    }

    pub async fn answer(&self, link: Link, method: &str, params: Value) -> Answer<Value> {
        match method {
            AttendDesk::METHOD => run(params, |call: AttendDesk| self.attend(link, call.config)).await,
            SyncDesk::METHOD => run(params, |call: SyncDesk| async move { self.chats.absorb(call.config) }).await,
            ReviewDesk::METHOD => run(params, |_: ReviewDesk| async {
                let (chats, away) = self.chats.review();
                Ok(Away { chats: chats.iter().map(|chat| json!(chat)).collect(), working: self.chats.busy(), closed: away.closed, favorites: away.favorites,
                    projects: away.projects.iter().map(|project| json!(project)).collect() })
            }).await,
            ForgetMemory::METHOD => run(params, |call: ForgetMemory| async move {
                match call.project { Some(project) => self.chats.launcher().memory_changed(&project), None => self.chats.launcher().reset_session_context() }
                Ok(())
            }).await,
            BrowserDesk::METHOD => run(params, |_: BrowserDesk| async { self.chats.launcher().refresh_chrome().await; Ok(()) }).await,
            AnswerDesk::METHOD => run(params, |call: AnswerDesk| async move {
                self.relay.answered(call.id, match call.error { Some(error) => Err(error), None => Ok(call.result) });
                Ok(())
            }).await,
            AskImages::METHOD => run(params, |call: AskImages| async move {
                if !PICTURES.contains(&&*call.command) { return Err(format!("«{}» no se puede pedir desde la ventana.", call.command)); }
                self.core.call(&call.command, call.args).await.map_err(|error| Failure(error).to_string())
            }).await,
            ShowDesk::METHOD => run(params, |_: ShowDesk| async {
                let viewers = self.viewers().clone();
                let some = !viewers.is_empty();
                for (window, _) in viewers { tokio::spawn(async move { window.push(SHOW, ()).await }); }
                Ok(some)
            }).await,
            FaceDesk::METHOD => run(params, |call: FaceDesk| async move {
                let id = link.id();
                self.viewed_by(link);
                if let Some((_, front)) = self.viewers().iter_mut().find(|(known, _)| known.id() == id) { *front = call.front; }
                Ok(())
            }).await,
            GetHome::METHOD => run(params, |_: GetHome| async { self.viewed_by(link); self.home() }).await,
            ChangeSettings::METHOD => run(params, |call: ChangeSettings| async move {
                let Value::Object(changes) = call.changes else { return Err("Los ajustes que cambian van por su nombre.".into()) };
                self.chats.change_settings(changes)
            }).await,
            RunCommand::METHOD => run(params, |call: RunCommand| self.command(call)).await,
            StartChat::METHOD => run(params, |call: StartChat| async move {
                let StartChat { project, profile, conversation, model, effort, fast, mode } = call;
                self.chats.open(NewChat { project, profile, conversation, model, effort, fast, mode }).map(|chat| chat.id().to_string())
            }).await,
            PastChats::METHOD => run(params, |call: PastChats| async move {
                let past = self.chats.past(&call.project, &call.profile, MOST_PAST).await?;
                Ok(past.into_iter().map(|one| PastChat { id: one.id, title: one.title, updated_at: one.updated_at }).collect::<Vec<_>>())
            }).await,
            FindText::METHOD => run(params, |call: FindText| async move { found(self.chats.find_text(&call.query).await?) }).await,
            FindFiles::METHOD => run(params, |call: FindFiles| async move { found(self.chats.find_files(&call.project).await?) }).await,
            OpenChat::METHOD => run(params, |call: OpenChat| async move { self.open(call) }).await,
            CloseChat::METHOD => run(params, |call: CloseChat| async move {
                self.follows().retain(|(_, chat), following| { if *chat == call.chat { following.stop.cancel(); } *chat != call.chat });
                self.chats.close(&call.chat).await?;
                self.terminals.tidy();
                Ok(())
            }).await,
            PlanChat::METHOD => run(params, |call: PlanChat| async move {
                let plan: Plan = serde_json::from_value(call.plan).map_err(|error| format!("Lo que se pide no se entiende: {error}"))?;
                let id = self.chats.plan(&call.project, call.chat.as_deref(), plan).await?.id().to_string();
                self.follow_again(&id);
                Ok(id)
            }).await,
            PackChat::METHOD => run(params, |call: PackChat| async move { self.chats.pack(&call.chat).await.map(|packed| json!(packed)) }).await,
            HandOffChat::METHOD => run(params, |call: HandOffChat| async move {
                let HandOffChat { chat, package, profile, model, instruction } = call;
                self.chats.hand_off(HandOff { chat, package, profile, model, instruction }).map(|chat| chat.id().to_string())
            }).await,
            MoveChat::METHOD => run(params, |call: MoveChat| async move { self.chats.move_chat(&call.chat, &call.beside, call.after) }).await,
            ChangeProject::METHOD => run(params, |call: ChangeProject| async move {
                if let Some(name) = &call.name { self.chats.rename_project(&call.id, name)?; }
                if let Some(favorite) = call.favorite { self.chats.set_favorite(&call.id, favorite)?; }
                Ok(())
            }).await,
            MoveProject::METHOD => run(params, |call: MoveProject| async move { self.chats.move_project(&call.id, &call.beside, call.after) }).await,
            FollowChat::METHOD => run(params, |call: FollowChat| async move { self.follow(link, call.chat, call.stream) }).await,
            UnfollowChat::METHOD => run(params, |call: UnfollowChat| async move { self.unfollow(link.id(), &call.chat, call.stream); Ok(()) }).await,
            ActOnChat::METHOD => run(params, |call: ActOnChat| self.act(link, call)).await,
            NewTerminal::METHOD => run(params, |call: NewTerminal| async move { self.chats.open_terminal(&call.project) }).await,
            FollowTerminal::METHOD => run(params, |call: FollowTerminal| async move { self.terminals.follow(link, call) }).await,
            UnfollowTerminal::METHOD => run(params, |call: UnfollowTerminal| async move { self.terminals.unfollow(link.id(), &call.terminal, call.stream); Ok(()) }).await,
            SeenTerminal::METHOD => run(params, |call: SeenTerminal| async move { self.terminals.seen(link.id(), &call.terminal, call.stream, call.seen); Ok(()) }).await,
            WriteTerminal::METHOD => run(params, |call: WriteTerminal| async move { self.terminals.write(link.id(), &call.terminal, call.data) }).await,
            ResizeTerminal::METHOD => run(params, |call: ResizeTerminal| async move { self.terminals.resize(link.id(), &call.terminal, call.cols, call.rows) }).await,
            RestartTerminal::METHOD => run(params, |call: RestartTerminal| async move { self.terminals.restart(&call.terminal) }).await,
            _ => Err(unknown(method)),
        }
    }

    fn viewed_by(&self, link: Link) {
        let mut viewers = self.viewers();
        if viewers.iter().any(|(known, _)| known.id() == link.id()) { return; }
        viewers.push((link.clone(), false));
        let me = self.me.clone();
        tokio::spawn(async move {
            link.closed().await;
            if let Some(window) = me.upgrade() { window.viewers().retain(|(known, _)| known.id() != link.id()); }
        });
    }

    /// La persona tiene Trex delante en algún equipo: no hace falta avisarla en el móvil.
    pub fn in_front(&self) -> bool { self.viewers().iter().any(|(_, front)| *front) }

    /// Un chat merece la atención de la persona.
    pub fn alert(&self, alert: &Alert) {
        let viewers = self.viewers().clone();
        for (window, _) in viewers { let alert = alert.clone(); tokio::spawn(async move { window.push(ALERT, alert).await }); }
    }

    /// Cambiaron las imágenes de un chat: quien lo esté enseñando las vuelve a pedir.
    pub fn images_changed(&self, chat: &str) {
        let following: Vec<Link> = self.follows().iter().filter(|((_, followed), _)| followed == chat).map(|(_, following)| following.link.clone()).collect();
        let mut told: Vec<Link> = self.windows().clone();
        for link in following { if !told.iter().any(|known| known.id() == link.id()) { told.push(link); } }
        for window in told { let chat = chat.to_string(); tokio::spawn(async move { window.push(IMAGES, chat).await }); }
    }

    // --- El relevo ---------------------------------------------------------------------------------

    async fn attend(&self, link: Link, config: Value) -> Answer<Desk> {
        let mut charge = self.charge.lock().await;
        self.chats.attend(config)?;
        // Al contestar, los puertos ya están libres para la ventana.
        self.core.step_aside().await;
        self.relay.attach(link.clone());
        *charge = Charge::Window(link.id());
        self.windows().push(link.clone());
        self.log.info("Trex está abierto: atiende él");
        let me = self.me.clone();
        tokio::spawn(async move {
            link.closed().await;
            if let Some(window) = me.upgrade() { window.windows().retain(|open| open.id() != link.id()); }
            tokio::time::sleep(GRACE).await;
            if let Some(window) = me.upgrade() { window.take_over(link.id()).await; }
        });
        Ok(Desk { grants: self.relay.grants().iter().map(|grant| json!(grant)).collect(), working: self.chats.working() as u32 })
    }

    async fn take_over(&self, link: u64) {
        let mut charge = self.charge.lock().await;
        // Volvió antes con otra conexión.
        if *charge != Charge::Window(link) { return; }
        // Queda otra ventana, que ya estaba atendiendo antes que ella.
        let other = self.windows().last().cloned();
        if let Some(other) = other { *charge = Charge::Window(other.id()); self.relay.attach(other); return; }
        *charge = Charge::Server;
        self.relay.detach();
        self.chats.release();
        for grant in self.relay.grants() { self.core.bridge().adopt(&grant); }
        self.core.start();
        let working = self.chats.working();
        self.log.info(if working == 0 { "Trex se cerró: atiende el servidor".into() } else { format!("Trex se cerró con {working} chats trabajando: siguen aquí") });
    }

    // --- Lo que dibuja una ventana ---------------------------------------------------------------------

    fn home(&self) -> Answer<Home> {
        Ok(Home {
            projects: self.chats.projects().iter().map(|project| json!(project)).collect(),
            profiles: self.chats.profiles().iter().map(|profile| json!(profile)).collect(),
            settings: json!(self.chats.settings()),
            ui: self.chats.ui(),
            chats: self.chats.entries().iter().map(|entry| {
                let chat = match entry { Entry::Chat(chat) => chat, Entry::Terminal(tab) => return self.terminals.summary(tab) };
                let summary = chat.summary();
                HomeChat { tab: json!(chat.tab().for_window()), title: summary.title.clone(), provider: summary.provider.name().into(), status: session_status(&summary), waits: summary.need.as_ref().and_then(|need| json!(need.kind).as_str().map(String::from)), activity: summary.need.map(|need| need.label).or(summary.activity), updated_at: summary.updated_at, branches: chat.branches().iter().map(|branch| json!(branch)).collect() }
            }).collect(),
        })
    }

    /// Lo que se le pregunta a la cuenta de un perfil. `profile`: de quién. `project`: en qué carpeta se arranca su asistente; sin él, en
    /// la personal. `within`: cuántos ms vale una lectura anterior de su cuota.
    async fn account(&self, what: &str, args: Value) -> Answer<Value> {
        let settings = self.chats.settings();
        // Los de Trex CLI y Antigravity pueden no estar entre los guardados.
        let known = || self.chats.profiles().into_iter().find(|profile| args["profile"] == *profile.id);
        let profile = settings.profiles.iter().find(|profile| args["profile"] == *profile.id).cloned().or_else(known).ok_or("Ese perfil ya no existe. Guarda los ajustes y vuelve a intentarlo.")?;
        let project = args["project"].as_str().and_then(|id| self.chats.project(id)).map(|project| project.path);
        let folder = project.or_else(|| Some(std::env::home_dir()?.to_string_lossy().into_owned())).ok_or("No se sabe cuál es tu carpeta personal.")?;
        let launcher = self.chats.launcher();
        if what == MODELS { return launcher.load_profile_models(&profile, &settings, &folder).await.map(|models| json!(models)); }
        let reading = launcher.account_reading(profile.provider, &launch_for_profile(&settings, Some(&profile)), &folder, args["within"].as_u64().unwrap_or(0)).await;
        serde_json::to_value(reading).map_err(|error| error.to_string())
    }

    async fn command(&self, call: RunCommand) -> Answer<Value> {
        if [ACCOUNT, MODELS].contains(&&*call.command) { return self.account(&call.command, call.args).await; }
        if call.command == trex_engine::voice::COMMAND { return self.chats.voice(call.args); }
        let name = COMMANDS.iter().find(|name| **name == call.command).ok_or_else(|| format!("«{}» no se puede pedir desde la ventana.", call.command))?;
        let project = call.args["project"].as_str().map(String::from);
        let answer = self.relay.call(name, call.args).await.map_err(|error| error.to_string())?;
        let launcher = self.chats.launcher();
        match project {
            _ if *name == "memory_set_enabled" => launcher.reset_session_context(),
            Some(project) if REMEMBERING.contains(name) => launcher.memory_changed(&project),
            _ => {}
        }
        Ok(answer)
    }

    // --- Los chats que enseña ------------------------------------------------------------------------

    fn open(&self, call: OpenChat) -> Answer<()> {
        let tab = serde_json::from_value(call.tab).map_err(|error| format!("El chat no se entiende: {error}"))?;
        let project = call.project.map(serde_json::from_value).transpose().map_err(|error| format!("El proyecto del chat no se entiende: {error}"))?;
        self.chats.open_tab(&tab, project, call.fast).map(|_| ())
    }

    fn follow(&self, link: Link, chat: String, stream: u64) -> Answer<()> {
        let mirror = Mirror::new(self.chats.get(&chat).ok_or("Ese chat ya no está abierto.")?);
        let following = Following { link: link.clone(), stream, mirror: Arc::new(Mutex::new(mirror)), stop: CancellationToken::new() };
        // Una ventana que se recargó vuelve a seguirlo: el seguimiento anterior ya no lo lee nadie.
        if let Some(before) = self.follows().insert((link.id(), chat.clone()), following.clone()) { before.stop.cancel(); }
        let me = self.me.clone();
        tokio::spawn(async move {
            while tell(&link, &chat, &following).await.is_some() {
                let mut changes = following.mirror.lock().await.changes();
                tokio::select! {
                    () = following.stop.cancelled() => break,
                    () = link.closed() => break,
                    () = Mirror::changed(&mut changes) => {}
                }
                tokio::time::sleep(BATCH).await;
            }
            if let Some(window) = me.upgrade() { window.forget(link.id(), &chat, &following); }
        });
        Ok(())
    }

    /// El chat es otro con el mismo id: quien lo seguía lo recibe entero.
    fn follow_again(&self, chat: &str) {
        let following: Vec<(Link, u64)> = self.follows().iter().filter(|((_, followed), _)| followed == chat).map(|(_, following)| (following.link.clone(), following.stream)).collect();
        for (link, stream) in following { let _ = self.follow(link, chat.into(), stream); }
    }

    fn unfollow(&self, link: u64, chat: &str, stream: u64) {
        let mut follows = self.follows();
        let key = (link, chat.to_string());
        if follows.get(&key).is_some_and(|following| following.stream == stream) { if let Some(following) = follows.remove(&key) { following.stop.cancel(); } }
    }

    /// Se acabó este seguimiento. Si ya hay otro del mismo chat, ese sigue.
    fn forget(&self, link: u64, chat: &str, ended: &Following) {
        let mut follows = self.follows();
        let key = (link, chat.to_string());
        if follows.get(&key).is_some_and(|following| Arc::ptr_eq(&following.mirror, &ended.mirror)) { follows.remove(&key); }
    }

    async fn act(&self, link: Link, call: ActOnChat) -> Answer<Acted> {
        let action: ChatAction = serde_json::from_value(call.action).map_err(|error| format!("La acción no se entiende: {error}"))?;
        if self.terminals.has(&call.chat) {
            let ChatAction::Title { value } = action else { return Err("Eso no se le puede pedir a una terminal.".into()) };
            return self.chats.rename_terminal(&call.chat, &value).map(|()| Acted::default());
        }
        let chat = self.chats.get(&call.chat).ok_or("Ese chat ya no está abierto.")?;
        let result = chat.act(call.member.as_deref(), action).await?;
        // Quien lo pidió sabe por `seen` cuándo ve ya su efecto.
        let following = self.follows().get(&(link.id(), call.chat.clone())).cloned();
        let seen = match following { Some(following) => tell(&link, &call.chat, &following).await.unwrap_or(0), None => 0 };
        Ok(Acted { result, seen })
    }
}

/// Manda lo que haya cambiado y dice cuántos envíos van; `None` si ya no hay a quién.
async fn tell(link: &Link, chat: &str, following: &Following) -> Option<u64> {
    let mut mirror = following.mirror.lock().await;
    if following.stop.is_cancelled() { return None; }
    if let Some(patch) = mirror.next() {
        let mut data = Map::new();
        data.insert("chat".into(), json!(chat));
        data.insert("stream".into(), json!(following.stream));
        if let Value::Object(patch) = patch { data.extend(patch); }
        if !link.push(CHAT, data).await { return None; }
    }
    Some(mirror.seen())
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_a_window_can_ask_exists_in_the_core() {
        for name in super::COMMANDS { assert!(trex_core::commands::find(name).is_some(), "{name}"); }
        for name in super::REMEMBERING.iter().chain(&super::PICTURES) { assert!(super::COMMANDS.contains(name), "{name}"); }
    }
}
