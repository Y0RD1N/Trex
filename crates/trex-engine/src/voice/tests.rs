//! Las mismas comprobaciones que hacían `scripts/voice-*.test.mjs` y `scripts/dictation-draft.test.mjs`.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;

use serde_json::{json, Value};

use super::brain::{self, Action, Target};
use super::context::{self, Focus, Match, MatchedIn, Said, Snapshot, TeamView, TeamWorker, View};
use super::coordinator::{self, Coordinator, Job, JobStatus};
use super::draft::{self, Draft, Heard, Live};
use super::memory::{Memory, Options};
use super::tools::{self, Talk, Team};
use super::*;
use crate::chat::tasks::{ChatTask, TaskState};
use crate::chat::{ChatItem, ChatState, CompletionStatus, ProcessState, TextItem, ToolStatus};

const NOW: u64 = 1_600_000;

fn project(id: &str, name: &str) -> Project { Project { id: id.into(), name: name.into(), path: format!("D:/projects/{name}") } }
fn projects() -> Vec<Project> { vec![project("p1", "mangi"), project("p2", "trex"), project("p3", "Trex Docs")] }
fn session(id: &str, of: Project, updated_at: u64) -> Session {
    Session { id: id.into(), title: "Arreglar el lector".into(), project: of, provider: Provider::Claude, agent: "Claude Code".into(), model: Some("Opus".into()), status: Status::Working, need: None, updated_at, team: None }
}

/// Un equipo de mentira: apunta lo que se le pide.
#[derive(Default)]
struct Fake { world: RefCell<World>, calls: RefCell<Vec<String>>, chats: RefCell<HashMap<String, Snapshot>>, broken: Cell<Option<&'static str>>, slow: RefCell<Vec<String>>, queues: Cell<bool>, found: Vec<Match> }

fn fresh() -> Snapshot { Snapshot { ready: true, process: ProcessState::Ready, pending: None, team: None, said: vec![], active: vec![], waiting: vec![], last: None } }

impl Fake {
    fn new() -> Self {
        let fake = Self::default();
        *fake.world.borrow_mut() = World { now: NOW, projects: projects(), sessions: vec![session("tab-1", project("p1", "mangi"), 1_000_000)], project: Some("p2".into()), session: Some("tab-1".into()),
            profiles: [Provider::Codex, Provider::Claude, Provider::Antigravity, Provider::Trex].map(|provider| Profile { id: provider.name().into(), name: provider.name().into(), provider, place: None }).into(), ..World::default() };
        fake.chats.borrow_mut().insert("tab-1".into(), fresh());
        fake
    }
    fn call(&self, what: impl Into<String>) { self.calls.borrow_mut().push(what.into()); }
    fn calls(&self) -> Vec<String> { std::mem::take(&mut *self.calls.borrow_mut()) }
    fn chat(&self, id: &str, change: impl FnOnce(&mut Snapshot)) -> Snapshot { let mut chats = self.chats.borrow_mut(); let chat = chats.get_mut(id).unwrap(); change(chat); chat.clone() }
}

impl Desk for Fake {
    async fn world(&self) -> Result<World, String> { Ok(self.world.borrow().clone()) }
    fn select(&self, project: &str) { self.call(format!("select {project}")); }
    async fn open(&self, to: &str, profile: Option<&str>) -> Result<String, String> {
        self.call(format!("open {to}"));
        let mut world = self.world.borrow_mut();
        let id = format!("new-{}", world.sessions.len());
        let (of, agent) = (world.projects.iter().find(|one| one.id == to).unwrap().clone(), world.profiles.iter().find(|one| Some(&*one.id) == profile).map_or(Provider::Claude, |one| one.provider));
        world.sessions.push(Session { provider: agent, ..session(&id, of, 2_000_000) });
        self.chats.borrow_mut().insert(id.clone(), fresh());
        Ok(id)
    }
    async fn ready(&self, chat: &str) -> bool { !self.slow.borrow().iter().any(|slow| slow == chat) }
    async fn send(&self, chat: &str, text: &str) -> Result<Sent, String> {
        if let Some(why) = self.broken.get() { return Err(why.into()); }
        self.call(format!("send {chat} {text}"));
        Ok(if self.queues.get() { Sent::Queued } else { Sent::Accepted })
    }
    async fn interrupt(&self, chat: &str) -> Result<(), String> { self.call(format!("interrupt {chat}")); Ok(()) }
    async fn commits(&self, project: &Project, hours: u32) -> Vec<String> { self.call(format!("commits {} {hours}", project.id)); if project.id == "p1" { vec!["fix: lector (hace 3 horas)".into()] } else { vec![] } }
    async fn details(&self, chats: &[String]) -> HashMap<String, Detail> { self.call(format!("details {}", chats.join(","))); chats.iter().map(|id| (id.clone(), Detail { instruction: Some("Revisa el visor".into()), ..Detail::default() })).collect() }
    async fn snapshots(&self, chats: &[String]) -> HashMap<String, Snapshot> { chats.iter().filter_map(|id| Some((id.clone(), self.chats.borrow().get(id)?.clone()))).collect() }
    async fn page(&self, chat: &str, _: View, cursor: usize) -> Value { json!({ "datos": format!("{chat} {cursor}") }) }
    async fn search(&self, _: &Project, _: &str) -> Result<Vec<Match>, String> { Ok(self.found.clone()) }
}

fn only(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> { let pairs: Vec<(String, String)> = pairs.iter().map(|(name, id)| (name.to_string(), id.to_string())).collect(); move |name| pairs.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, id)| id.clone()) }
fn error(value: &Value) -> &str { value["error"].as_str().unwrap_or_default() }

// --- El modo local --------------------------------------------------------------------------------

#[test]
fn a_reply_is_validated_and_anything_malformed_is_dropped() {
    let schema: Value = serde_json::from_str(&brain::schema()).unwrap();
    for tool in schema["properties"]["actions"]["items"]["properties"]["tool"]["enum"].as_array().unwrap() {
        assert!(brain::action(tool.as_str().unwrap(), &json!({ "project": "p", "text": "t", "session": if *tool == "inspect_work" { Value::Null } else { json!("s1") } })).is_some(), "{tool}");
    }
    let reply = brain::reply(&json!({ "say": "  Abro mangi.  ", "actions": [
        { "tool": "select_project", "project": "mangi" }, { "tool": "open_session", "project": "mangi", "message": " corre los tests " }, { "tool": "send_message", "session": "s1" },
        { "tool": "delete_everything", "project": "mangi" }, { "tool": "summarize", "hours": 9999 }, "basura",
    ] }));
    assert_eq!(reply.say, "Abro mangi.");
    assert_eq!(reply.actions, [Action::Select { project: "mangi".into() }, Action::Open { project: "mangi".into(), message: Some("corre los tests".into()) }, Action::Summarize { hours: 336, project: None }]);
    for broken in [json!(null), json!({ "say": 5, "actions": "no" })] { assert_eq!(brain::reply(&broken), brain::Reply::default()); }
}

#[test]
fn projects_match_by_name_and_are_never_guessed() {
    let all = projects();
    let found = |name: &str| brain::match_project(name, &all).map(|project| &*project.id);
    assert_eq!(["Mangi", "TREX", "trex docs", "el proyecto mangi", "docs", "tre", "otro", ""].map(found), [Some("p1"), Some("p2"), Some("p3"), Some("p1"), Some("p3"), None, None, None]);
}

#[tokio::test]
async fn actions_are_done_in_order_and_what_fails_is_said() {
    let (desk, all) = (Fake::new(), projects());
    let refs = only(&[("s1", "tab-1")]);
    let outcome = brain::run(&[Action::Open { project: "mangi".into(), message: Some("corre los tests".into()) }], &all, &refs, &desk).await;
    assert_eq!((desk.calls(), outcome), (vec!["open p1".into(), "send new-1 corre los tests".into()], brain::Outcome::default()));
    let outcome = brain::run(&[Action::Select { project: "fantasma".into() }, Action::Send { session: "s9".into(), text: "hola".into() }, Action::Send { session: "S1".into(), text: "sigue".into() }, Action::Interrupt { session: "s1".into() }], &all, &refs, &desk).await;
    assert_eq!((desk.calls(), outcome.problems), (vec!["send tab-1 sigue".into(), "interrupt tab-1".into()], vec!["No encontré el proyecto fantasma.".into(), "No encontré esa sesión.".into()]));

    desk.broken.set(Some("El agente está bloqueado por un workflow."));
    let outcome = brain::run(&[Action::Send { session: "s1".into(), text: "sigue".into() }, Action::Select { project: "trex".into() }, Action::Summarize { hours: 12, project: Some("mangi".into()) }], &all, &refs, &desk).await;
    assert_eq!(desk.calls(), ["select p2"]);
    assert_eq!(brain::spoken("Listo.", &outcome.problems), "Listo. El agente está bloqueado por un workflow.");
    assert_eq!(outcome.summary, Some((12, Some(all[0].clone()))));

    // Un chat que no llega a estar listo no recibe el mensaje.
    desk.slow.borrow_mut().push("new-2".into());
    let outcome = brain::run(&[Action::Open { project: "trex".into(), message: Some("hola".into()) }], &all, &refs, &desk).await;
    assert_eq!((desk.calls(), outcome.problems.len()), (vec!["open p2".to_string()], 1));
}

#[test]
fn the_list_puts_the_chat_in_sight_first_without_saying_what_it_runs() {
    let mut waits = session("tab-new", project("p1", "mangi"), 1_000_000);
    (waits.status, waits.need) = (Status::Needs, Some(Need { kind: "permission".into(), label: "Permiso para ejecutar npm test".into() }));
    let old = Session { status: Status::Idle, ..session("tab-old", project("p1", "mangi"), 400_000) };
    let mut refs = Refs::default();
    let told = brain::listed(&[old.clone(), waits.clone()], &mut refs, NOW, Some("tab-old"));
    assert_eq!((refs.id("s1"), refs.id("S2"), refs.id("s3"), refs.id("x")), (Some("tab-old"), Some("tab-new"), None, None));
    assert_eq!(told[0].status, "en reposo");
    assert_eq!(json!(told[1]), json!({ "ref": "s2", "projectId": "p1", "project": "mangi", "title": "Arreglar el lector", "provider": "claude", "agent": "Claude Code · Opus", "status": "esperando tu respuesta", "needs": "permission", "minutesAgo": 10 }));
    // «s2» sigue siendo el mismo chat aunque cambie el orden y aparezca otro.
    let later = brain::listed(&[old, waits, session("tab-c", project("p1", "mangi"), 700_000)], &mut refs, NOW, None);
    assert_eq!(later.iter().map(|one| &*one.name).collect::<Vec<_>>(), ["s2", "s3", "s1"]);
}

#[test]
fn the_question_carries_the_state_and_no_folders() {
    let all = projects();
    let history = [brain::Exchange { you: "hola".into(), trex: "Dime.".into() }];
    let text = brain::prompt(brain::Question { now: NOW, projects: &all, project: Some("trex"), session: None, sessions: &[], history: &history, command: "¿cómo va Claude en mangi?" });
    for part in ["\"proyectos\": [\n  \"mangi\",\n  \"trex\",\n  \"Trex Docs\"\n ]", "\"proyecto_a_la_vista\": \"trex\"", "- Persona: hola\n  trex: Dime.", "\"sesiones_abiertas\": []"] { assert!(text.contains(part), "{part} en {text}"); }
    assert!(text.ends_with("La persona acaba de decir: «¿cómo va Claude en mangi?»") && !text.contains("D:/projects"));
    let worked = |name: &str, commits: &[&str]| brain::Worked { name: name.into(), commits: commits.iter().map(|one| one.to_string()).collect(), sessions: vec![] };
    assert!(brain::summary_prompt(12, &[worked("mangi", &[])]).contains("No hay commits ni sesiones"));
    let summary = brain::summary_prompt(72, &[worked("mangi", &["fix: lector (hace 3 horas)"]), worked("trex", &[])]);
    assert!(summary.contains("los últimos 3 días") && summary.contains("\"proyecto\": \"mangi\"") && !summary.contains("\"trex\""));
}

#[test]
fn goodbyes_end_the_talk_without_asking_anyone() {
    for phrase in ["Gracias", "gracias, trex", "Eso es todo.", "nada más", "Adiós"] { assert!(brain::is_goodbye(phrase), "{phrase}"); }
    for phrase in ["gracias por abrir mangi, ahora corre los tests", "abre mangi", ""] { assert!(!brain::is_goodbye(phrase), "{phrase}"); }
}

// --- Qué pasa en un chat ----------------------------------------------------------------------------

fn item(value: Value) -> ChatItem { serde_json::from_value(value).unwrap() }
fn user(id: &str, text: &str) -> ChatItem { item(json!({ "kind": "user", "id": id, "text": text, "images": 0, "previews": [] })) }
fn said(id: &str, text: &str, done: bool) -> ChatItem { ChatItem::Text(TextItem { id: id.into(), message_id: id.into(), text: text.into(), done }) }

#[tokio::test]
async fn a_question_reads_only_what_was_asked_and_keeps_the_subject() {
    let desk = Fake::new();
    desk.world.borrow_mut().sessions.push(session("tab-2", project("p2", "trex"), 900_000));
    let (talk, none) = (Talk::default(), Target::default());
    for id in ["tab-1", "tab-2"] { talk.refs.borrow_mut().of(id); }
    let world = desk.world.borrow().clone();
    let ask = async |target: Target, world: &World| tools::inspect(&target, &talk, world, &desk).await;
    assert_eq!(ask(none.clone(), &world).await.unwrap()["chats"][0]["project"], "mangi");
    assert_eq!(ask(Target { session: Some("s2".into()), project: None }, &world).await.unwrap()["chats"][0]["detail"]["instruction"], "Revisa el visor");
    assert_eq!(*talk.focus.borrow(), Some(Focus::Chat("tab-2".into())));
    assert_eq!(ask(none.clone(), &world).await.unwrap()["chats"][0]["project"], "trex");
    let closed = World { sessions: world.sessions[..1].to_vec(), ..world.clone() };
    assert_eq!(ask(none, &closed).await.unwrap_err(), "Ese chat ya no está abierto. Indícame cuál quieres consultar.");
    assert_eq!(ask(Target { session: None, project: Some("mangi".into()) }, &world).await.unwrap()["openChats"], 1);
    assert_eq!(desk.calls(), ["details tab-1", "details tab-2", "details tab-2", "details tab-1"]);
}

#[test]
fn what_a_chat_does_is_told_without_its_commands_or_outputs() {
    let mut state = ChatState::new(None, None, None, None);
    (state.pending_turns, state.turn_item_start) = (1, Some(2));
    state.last_completion = Some(serde_json::from_value(json!({ "id": "c", "status": "completed", "messageIds": [], "itemIds": [] })).unwrap());
    state.items = vec![
        item(json!({ "kind": "turn", "id": "previous", "durationMs": 1 })), user("u", "Comprueba el visor"),
        item(json!({ "kind": "tool", "id": "t", "name": "Bash", "input": { "command": "npm test -- password=secret-test" }, "status": "running", "output": "private tool output", "patch": null })),
        said("x", "Todavía estoy verificando.", false),
    ];
    let task = |title: &str, status| ChatTask { id: title.into(), title: title.into(), status, owner: "Codex".into(), member_id: None, source_id: None, report: None, started_at: None, completed_at: None, approximate: None };
    let detail = context::detail(&state, "D:/projects/trex", &[task("Hecho", TaskState::Completed), task("Pruebas", TaskState::InProgress)], &["src/precios.ts".into()], &[]);
    assert_eq!((detail.instruction.as_deref(), detail.outcome, detail.agent_report.as_deref(), detail.partial_report.as_deref()), (Some("Comprueba el visor"), None, None, Some("Todavía estoy verificando.")));
    assert_eq!((&*detail.tools[0].action, detail.tools[0].status), ("Pruebas", ToolStatus::Running));
    assert_eq!((detail.tasks.iter().map(|task| &*task.title).collect::<Vec<_>>(), detail.tasks_completed, detail.tasks_total), (vec!["Pruebas", "Hecho"], 1, 2));
    let text = json!(detail).to_string();
    assert!(!text.contains("secret-test") && !text.contains("private tool output"), "{text}");
    assert_eq!(serde_json::from_str::<Detail>(&text).unwrap(), detail, "viaja entero");
}

#[test]
fn a_chat_is_read_in_pages_without_its_reasoning_tools_or_secrets() {
    let items = [user("u", "pedido"), ChatItem::Thinking(TextItem { id: "p".into(), message_id: "p".into(), text: "oculto".into(), done: true }), said("x", &format!("{}\napi_key=secret_value", "Informe ".repeat(700)), true)];
    let part = context::page(&items, View::Report, 0);
    assert_eq!(part["cursor"], 4000);
    let rest = context::page(&items, View::Report, 4000);
    assert!(rest["cursor"].is_null() && !rest["datos"].as_str().unwrap().contains("secret_value") && !rest["datos"].as_str().unwrap().contains("pedido"));
    let history = context::page(&items, View::History, 4000)["datos"].as_str().unwrap().to_string();
    assert!(history.contains("pedido") && !history.contains("oculto") && !history.contains("secret_value"));
    assert!(!error(&context::page(&items, View::History, 90_000)).is_empty());
}

// --- La llamada en directo ----------------------------------------------------------------------------

#[tokio::test]
async fn a_call_asks_for_the_same_actions_with_the_same_checks() {
    let (desk, talk) = (Fake::new(), Talk::default());
    let run = async |name: &str, args: Value| tools::run(name, &args, &talk, None, &desk).await;
    // Aunque no haya preguntado por el estado, «s1» ya es un chat.
    assert_eq!(run("interrupt", json!({ "session": "s1" })).await, json!({ "ok": true }));
    let status = run("get_status", json!({})).await;
    assert_eq!((&status["proyectos"], &status["proyecto_a_la_vista"], &status["sesion_a_la_vista"], &status["sesiones_abiertas"][0]["ref"]), (&json!(["mangi", "trex", "Trex Docs"]), &json!("trex"), &json!("s1"), &json!("s1")));
    assert!(status.get("perfiles").is_none());
    assert_eq!(run("select_project", json!({ "project": "Mangi" })).await, json!({ "ok": true }));
    assert_eq!(run("open_session", json!({ "project": "trex", "message": "revisa el README" })).await, json!({ "ok": true }));
    assert_eq!(desk.calls(), ["interrupt tab-1", "select p1", "open p2", "send new-1 revisa el README"]);
    for (name, args, why) in [("select_project", json!({ "project": "fantasma" }), "No encontré el proyecto fantasma."), ("send_message", json!({ "session": "s9", "text": "hola" }), "No encontré esa sesión."),
        ("send_message", json!({ "session": "s1" }), "Esa acción no existe o le faltan datos."), ("borrar_todo", json!({}), "Esa acción no existe o le faltan datos."), ("summarize", json!({}), "Esa acción no existe o le faltan datos."),
        ("select_project", json!(null), "Esa acción no existe o le faltan datos."), ("delegate_tasks", json!({}), "La coordinación por voz está apagada.")] { assert_eq!(run(name, args).await, json!({ "error": why }), "{name}"); }
    desk.broken.set(Some("El agente está bloqueado."));
    assert_eq!(run("send_message", json!({ "session": "s1", "text": "hola" })).await, json!({ "error": "El agente está bloqueado." }));
    // Después de leer un chat, ese turno ya no da órdenes.
    assert!(run("inspect_work", json!({})).await["datos_de_la_consulta"]["chats"][0].is_object());
    assert!(error(&run("send_message", json!({ "session": "s1", "text": "otra orden" })).await).contains("turno es de consulta"));
}

#[tokio::test]
async fn recent_work_tells_only_the_projects_with_something() {
    let (desk, talk) = (Fake::new(), Talk::default());
    desk.world.borrow_mut().projects.pop();
    let all = tools::run("recent_work", &json!({ "hours": 12 }), &talk, None, &desk).await;
    assert_eq!((&all["horas"], all["proyectos"].as_array().unwrap().len(), &all["proyectos"][0]["commits"]), (&json!(12), 1, &json!(["fix: lector (hace 3 horas)"])));
    assert_eq!(desk.calls(), ["details tab-1", "commits p1 12", "commits p2 12"]);
    assert_eq!(tools::run("recent_work", &json!({ "hours": 9999, "project": "trex" }), &talk, None, &desk).await, json!({ "horas": 336, "proyectos": [] }));
    assert_eq!(tools::run("recent_work", &json!({ "hours": 5, "project": "fantasma" }), &talk, None, &desk).await, json!({ "error": "No encontré el proyecto fantasma." }));
}

#[test]
fn only_odd_endings_are_explained() {
    let ended = |more: Value| { let mut event = json!({ "state": "ended", "durationSeconds": 125 }); event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); (tools::summary(&event), tools::end_message(&event)) };
    for (event, told, message) in [(json!({ "reason": "idle" }), "Cierre por silencio", "La llamada se cerró por silencio."), (json!({ "reason": "hangup" }), "Cierre manual", ""), (json!({ "reason": "goodbye" }), "Despedida", ""),
        (json!({ "error": "texto privado" }), "Error de conexión o servicio", "texto privado"), (json!({ "reason": "stopped" }), "Captura de audio interrumpida", "Se interrumpió la captura de audio.")] {
        assert_eq!(ended(event), (format!("2 min 5 s · {told}"), message.into()));
    }
}

// --- Encargos a varios agentes ---------------------------------------------------------------------------

/// Una llamada con la coordinación encendida.
struct Call { desk: Fake, talk: Talk, all: RefCell<Coordinator>, memory: RefCell<Memory>, waiting: RefCell<Vec<String>> }

impl Call {
    fn new() -> Self {
        let desk = Fake::new();
        desk.world.borrow_mut().sessions.clear();
        let options = Options { coordinate: true, remember: true, ..Options::default() };
        let mut memory = Memory::default();
        memory.configure(options);
        Self { desk, talk: Talk::default(), all: RefCell::default(), memory: RefCell::new(memory), waiting: RefCell::default() }
    }
    async fn run(&self, name: &str, args: Value) -> Value {
        let team = Team { coordinator: &self.all, memory: &self.memory, current: &|| true, deliver: &|chat| self.waiting.borrow_mut().push(chat) };
        tools::run(name, &args, &self.talk, Some(team), &self.desk).await
    }
    async fn delegate(&self, tasks: Value) -> Value {
        let told = self.run("delegate_tasks", json!({ "tasks": tasks })).await;
        for chat in self.waiting.take() { coordinator::deliver(&self.all, &chat, &self.desk).await; }
        told
    }
    fn observe(&self, chat: &str, change: impl FnOnce(&mut Snapshot)) { let now = self.desk.chat(chat, change); self.all.borrow_mut().observe(chat, Some(&now)); }
    fn statuses(&self) -> Vec<JobStatus> { self.all.borrow_mut().news().into_iter().map(|job| job.status).collect() }
    fn world(&self, change: impl FnOnce(&mut World)) { change(&mut self.desk.world.borrow_mut()) }
}

fn task(agent: &str) -> Value { json!({ "project": "Trex", "agent": agent, "text": format!("Revisa {agent}") }) }
fn message(id: &str, text: &str) -> Said { Said { id: id.into(), text: text.into(), from_queue: false } }

#[tokio::test]
async fn one_phrase_reaches_four_assistants_and_is_never_sent_twice() {
    let call = Call::new();
    let tasks = json!(["Codex", "Claude Code", "Antigravity", "Trex CLI"].map(task));
    let told = call.delegate(tasks.clone()).await;
    assert_eq!(told["encargos"].as_array().unwrap().iter().map(|one| one["agent"].as_str().unwrap()).collect::<Vec<_>>(), ["codex", "claude", "antigravity", "trex"]);
    assert!(error(&call.delegate(tasks).await).contains("repetida"));
    call.all.borrow_mut().new_turn();
    call.delegate(json!([{ "session": "s3", "text": "Mejor revisa los ajustes" }])).await;
    let sent: Vec<String> = call.desk.calls().into_iter().filter(|call| call.starts_with("send")).map(|call| call.split(' ').nth(1).unwrap().into()).collect();
    assert_eq!((sent, call.desk.world.borrow().sessions.len()), (["new-0", "new-1", "new-2", "new-3", "new-2"].map(String::from).to_vec(), 4));
}

/// Un proyecto de otro equipo se abre con los asistentes de allí, y uno de aquí con los de aquí.
#[tokio::test]
async fn each_computer_uses_its_own_assistants() {
    let call = Call::new();
    call.world(|world| {
        world.places.insert("p1".into(), "servidor".into());
        world.profiles.push(Profile { id: "lejos".into(), name: "codex".into(), provider: Provider::Codex, place: Some("servidor".into()) });
    });
    let on = |project: &str, agent: &str| json!([{ "project": project, "agent": agent }]);
    assert!(error(&call.delegate(on("mangi", "claude")).await).contains("no está disponible"));
    call.delegate(on("mangi", "codex")).await;
    call.delegate(on("trex", "codex")).await;
    let opened: Vec<String> = call.desk.calls().into_iter().filter(|call| call.starts_with("open")).collect();
    assert_eq!(opened, ["open p1", "open p2"]);
}

#[tokio::test]
async fn a_doubtful_destination_stops_the_whole_batch() {
    let call = Call::new();
    call.world(|world| world.profiles.push(Profile { id: "b".into(), name: "Otra cuenta".into(), provider: Provider::Codex, place: None }));
    for (tasks, why) in [(json!([task("claude"), task("codex")]), "varias cuentas"), (json!([task("inventado")]), "no está disponible"), (json!([{ "project": "Trex", "agent": "claude", "mode": "auto" }]), "inválido"),
        (json!([{ "session": "s1", "text": "ahora" }]), "no está disponible"), (json!([{ "project": "nada", "agent": "claude" }]), "proyecto exacto"), (json!([]), "entre uno y ocho")] {
        assert!(error(&call.delegate(tasks.clone()).await).contains(why), "{tasks}");
    }
    assert!(call.desk.calls().is_empty());
    call.delegate(json!([{ "project": "trex", "agent": "codex", "profile": "otra cuenta", "text": "ya" }])).await;
    assert_eq!(call.desk.calls(), ["open p2", "send new-0 ya"]);
}

#[tokio::test]
async fn reading_a_chat_never_gives_orders_in_that_turn() {
    let call = Call::new();
    call.talk.refs.borrow_mut().of("tab-1");
    assert_eq!(call.run("read_context", json!({ "session": "s1", "view": "report", "cursor": 2.0 })).await["datos"], "tab-1 2");
    assert!(error(&call.delegate(json!([task("codex")])).await).contains("consulta"));
    assert!(error(&call.run("send_message", json!({ "session": "s1", "text": "x" })).await).contains("delegate_tasks"));
    for args in [json!({ "session": "s1" }), json!({ "session": "s9", "view": "report" }), json!({ "session": "s1", "view": "report", "cursor": -1 })] { assert!(!error(&call.run("read_context", args).await).is_empty()); }
}

#[tokio::test]
async fn a_task_ends_with_its_own_turn_and_not_with_another() {
    use JobStatus::*;
    let call = Call::new();
    call.delegate(json!([task("codex")])).await;
    call.observe("new-0", |chat| { chat.said.push(message("q", "Revisa codex")); chat.waiting = vec!["q".into()]; });
    call.observe("new-0", |chat| chat.last = Some((CompletionStatus::Completed, vec!["otro".into()])));
    for _ in 0..2 { call.observe("new-0", |chat| chat.pending = Some("permission".into())); }
    for _ in 0..2 { call.observe("new-0", |chat| { chat.pending = None; chat.waiting.clear(); chat.last = Some((CompletionStatus::Completed, vec!["q".into()])); }); }
    assert_eq!(call.statuses(), [Sent, Accepted, Running, Needs, Completed]);
    assert!(call.all.borrow().watched().is_empty());
}

#[tokio::test]
async fn a_team_is_done_when_its_coordinator_says_so() {
    let call = Call::new();
    let team = |phase: &str| Some(TeamView { phase: phase.into(), master: Provider::Claude, workers: vec![TeamWorker { agent: Provider::Codex, role: "review".into() }] });
    call.world(|world| world.sessions.push(Session { team: team("running"), ..session("tab-1", project("p2", "trex"), 1) }));
    call.desk.chat("tab-1", |chat| chat.team = team("running"));
    assert_eq!(call.run("get_status", json!({})).await["equipos"][0], json!({ "session": "s1", "proyecto": "trex", "estado": "running", "principal": "claude", "miembros": [{ "agente": "codex", "rol": "review" }] }));
    call.delegate(json!([{ "session": "s1", "text": "Coordina la revisión" }])).await;
    call.observe("tab-1", |chat| { chat.said = vec![message("m::1", "Coordina la revisión")]; chat.last = Some((CompletionStatus::Completed, vec!["m::1".into()])); });
    assert_eq!(call.statuses().last(), Some(&JobStatus::Running));
    call.observe("tab-1", |chat| chat.team = team("completed"));
    assert_eq!(call.statuses().last(), Some(&JobStatus::Completed));
    call.world(|world| world.sessions[0].team = team("paused"));
    assert!(error(&call.delegate(json!([{ "session": "s1", "text": "Sigue" }])).await).contains("Reanuda el equipo"));
}

#[tokio::test]
async fn a_queued_task_does_not_take_an_older_answer_and_outlives_the_call() {
    use JobStatus::*;
    let call = Call::new();
    call.world(|world| world.sessions.push(session("tab-1", project("p2", "trex"), 1)));
    call.talk.refs.borrow_mut().of("tab-1");
    call.desk.chat("tab-1", |chat| chat.said = vec![message("old", "Ajusta la navegación")]);
    call.desk.queues.set(true);
    call.delegate(json!([{ "session": "s1", "text": "Ajusta la navegación" }])).await;
    let id = call.all.borrow().recent_ids()[0];
    assert!(call.all.borrow().belongs_to_call(id));
    call.all.borrow_mut().end_call();
    assert!(!call.all.borrow().belongs_to_call(id));
    call.observe("tab-1", |chat| chat.last = Some((CompletionStatus::Completed, vec!["old".into()])));
    call.observe("tab-1", |chat| { chat.waiting = vec!["new".into()]; chat.said.push(message("new", "Ajusta la navegación")); });
    call.observe("tab-1", |chat| chat.last = Some((CompletionStatus::Failed, vec!["new".into()])));
    assert_eq!(call.statuses(), [Sent, Queued, Running, Failed]);
}

#[tokio::test]
async fn a_closed_chat_gets_no_retries_and_the_others_go_on() {
    let call = Call::new();
    call.desk.slow.borrow_mut().push("new-0".into());
    call.delegate(json!([task("trex"), task("claude")])).await;
    assert_eq!(call.desk.calls(), ["open p2", "open p2", "send new-1 Revisa claude"]);
    for _ in 0..2 { call.all.borrow_mut().observe("new-1", None); }
    let news = call.all.borrow_mut().news();
    assert!(news.iter().any(|job| job.session == "new-0" && job.status == JobStatus::Failed));
    assert_eq!(news.last().map(|job| (&*job.session, job.status)), Some(("new-1", JobStatus::Uncertain)));
}

#[tokio::test]
async fn a_search_gives_only_clean_pieces_of_the_project_that_was_asked() {
    let one = |project: &str, role: &str, snippet: &str| Match { location: MatchedIn { project_id: project.into(), title: "Pruebas".into() }, role: role.into(), snippet: snippet.into() };
    let mut call = Call::new();
    call.desk.found = vec![one("p2", "user", "revisión del menú\npassword=privado"), one("p2", "user", "revisión del menú\npassword=privado"), one("p2", "tool", "oculto"), one("p1", "user", "otro proyecto")];
    let found = call.run("search_chats", json!({ "project": "trex", "query": "menú" })).await;
    assert_eq!(found["coincidencias"].as_array().unwrap().len(), 1);
    for hidden in ["oculto", "privado", "otro proyecto"] { assert!(!found.to_string().contains(hidden)); }
    assert!(!error(&call.run("search_chats", json!({ "project": "otro", "query": "menú" })).await).is_empty());
    call.memory.borrow_mut().configure(Options { coordinate: true, ..Options::default() });
    assert!(error(&call.run("search_chats", json!({ "project": "trex", "query": "menú" })).await).contains("Activa la memoria"));
}

// --- La memoria ------------------------------------------------------------------------------------------

#[test]
fn what_is_remembered_is_optional_short_and_never_moves_to_another_chat() {
    const DAY: u64 = 86_400_000;
    let now = 1_796_000_000_000;
    assert_eq!(Options::read(&json!(null)), Options::default());
    assert_eq!(Options::read(&json!({ "remember": true, "compact": 1, "idleMinutes": 30 })), Options::default());
    for minutes in [json!(0.5), json!("5"), json!(true), json!(-1)] { assert_eq!(Options::read(&json!({ "idleMinutes": minutes })).idle_minutes, 0); }
    let mut memory = Memory::default();
    for minutes in [1, 5, 10, 15, 0] { memory.configure(Options { idle_minutes: minutes, ..Options::default() }); assert_eq!(Options::read(&json!(memory.options())).idle_minutes, minutes); }
    assert!(!memory.remember("No conservar", "p", None, now));

    memory.configure(Options { coordinate: true, remember: true, ..Options::default() });
    let (shop, mut open) = ([project("p", "Tienda")], vec![Session { provider: Provider::Codex, ..session("chat", project("p", "Tienda"), 1) }]);
    for turn in 0..41 { assert!(memory.remember(&format!("Navegación en tienda {turn}"), "p", Some("chat"), now)); }
    assert_eq!(memory.topics().len(), 40);
    let recall = |memory: &Memory, input: Value, open: &[Session]| memory.recall(&input, &shop, open, &mut Refs::default(), now)["recuerdos"].as_array().cloned().unwrap_or_default();
    assert_eq!((recall(&memory, json!({ "query": "navegacion" }), &open).len(), recall(&memory, json!({ "daysAgo": 10 }), &open).len()), (6, 0));
    assert!(memory.recall(&json!({ "daysAgo": 30 }), &shop, &open, &mut Refs::default(), now)["error"].is_string());

    let job = Job { id: 2, session: "chat".into(), project: "p".into(), agent: "codex".into(), status: JobStatus::Sent, text: "Probar pago\napi_key=confidencial".into(), created: now - DAY, multiple: false };
    assert!(memory.remember_job(&job, now));
    assert_eq!(recall(&memory, json!({ "daysAgo": 1.0 }), &open)[0]["session"], "s1");
    assert!(!json!(memory.topics()).to_string().contains("confidencial"));
    assert_eq!(memory.last_destination(&open, &mut Refs::default(), now).unwrap()["session"], "s1");
    // Con un encargo a varios, «dile que siga» no tiene un solo destino, y el final del anterior no cambia eso.
    memory.remember_job(&Job { id: 3, created: now, multiple: true, ..job.clone() }, now);
    memory.remember_job(&Job { status: JobStatus::Completed, ..job.clone() }, now);
    assert_eq!(memory.last_destination(&open, &mut Refs::default(), now), None);
    open.clear();
    assert!(recall(&memory, json!({ "query": "pago" }), &open)[0]["session"].is_null());

    let kept = Memory::read(&json!(memory.options()), &json!(memory.topics()), now);
    assert_eq!(kept.topics(), memory.topics());
    assert!(Memory::read(&json!(memory.options()), &json!(memory.topics()), now + 15 * DAY).topics().is_empty(), "a las dos semanas se olvida");
    memory.forget();
    assert!(!memory.remember_job(&Job { status: JobStatus::Completed, ..job }, now) && memory.topics().is_empty());
    memory.configure(Options { coordinate: false, remember: true, ..Options::default() });
    assert!(!memory.options().remember);
}

// --- El dictado ---------------------------------------------------------------------------------------------

fn at(point: usize) -> Range<usize> { point..point }
/// Dónde empieza `what` en `text`.
fn place(text: &str, what: &str) -> usize { text.find(what).unwrap() }
fn start(text: &str, point: Range<usize>) -> Draft { Draft { text: text.into(), live: Some(Live::at(point.clone())), selection: point } }
fn hears(from: Draft, text: &str) -> Draft { draft::hear(from, Heard { segment: 0, text, done: false }) }
fn ends(from: Draft, text: &str) -> Draft { draft::hear(from, Heard { segment: 0, text, done: true }) }
fn types(from: Draft, text: &str, selection: Range<usize>) -> Draft { Draft { live: from.live.map(|live| draft::edited(live, &from.text, text)), text: text.into(), selection } }

#[test]
fn a_phrase_lands_at_the_cursor_with_the_spaces_it_needs() {
    let put = |text: &str, point: Range<usize>, said: &str| draft::insert(text, point, said);
    assert_eq!(put("", at(0), " Corre los tests. "), ("Corre los tests.".into(), at(16)));
    assert_eq!((put("Hola.", at(5), "Corre los tests.").0, put("Hola. ", at(6), "Sigue.").0, put("Lista:\n", at(7), "primero").0), ("Hola. Corre los tests.".into(), "Hola. Sigue.".into(), "Lista:\nprimero".into()));
    assert_eq!(put("abre archivo", at(4), "el"), ("abre el archivo".into(), at(7)));
    assert_eq!((put("revisa esto.", at(11), "bien").0, put("borra ESTO ya", 6..10, "eso")), ("revisa esto bien.".into(), ("borra eso ya".into(), at(9))));
    assert_eq!((put("igual", at(2), "   "), put("corto", at(99), "fin").0), (("igual".into(), at(2)), "corto fin".into()));
}

#[test]
fn a_phrase_changes_in_its_place_until_it_ends() {
    let mut now = start("Pon [??] en la lista", 5..9);
    for (said, text) in [("la", "Pon [ la en la lista"), ("la versión.", "Pon [ la versión. en la lista")] { now = hears(now, said); assert_eq!(now.text, text); }
    now = ends(now, "la versión.");
    assert!(now.text == "Pon [ la versión. en la lista" && !now.live.unwrap().preview);
}

#[test]
fn a_corrected_word_stays_when_the_recognizer_changes_its_mind() {
    let now = hears(start("", at(0)), "abre kit hub");
    let now = hears(types(now, "abre GitHub", at(7)), "abre GitHub y revisa");
    assert_eq!((&*now.text, now.selection.clone()), ("abre GitHub y revisa", at(7)));
    let mut now = ends(now, "abre GitHub y revisa el error.");
    assert_eq!(now.text, "abre GitHub y revisa el error.");
    now.selection = at(now.text.len());
    assert_eq!(draft::hear(now, Heard { segment: 1, text: "después corre las pruebas.", done: true }).text, "abre GitHub y revisa el error. después corre las pruebas.");
}

#[test]
fn what_was_deleted_is_not_written_again() {
    let now = hears(start("", at(0)), "Hola ruido");
    let now = hears(types(now, "Hola", at(4)), "Hola ruido abre el visor");
    assert_eq!(now.text, "Hola abre el visor");
    assert_eq!(ends(types(now, "Hola abre el panel", at(18)), "Hola ruido abre el visor y haz una prueba").text, "Hola abre el panel y haz una prueba");
}

#[test]
fn both_sides_can_be_edited_and_a_cursor_elsewhere_stays() {
    let now = hears(start("usa esto", at(4)), "para");
    assert_eq!(now.text, "usa para esto");
    let now = hears(types(now, "primero usa para esto", at(1)), "para probar");
    assert_eq!((&*now.text, now.selection.clone()), ("primero usa para probar esto", at(1)));
    let after = format!("{} ahora", now.text);
    let now = hears(types(now, &after, at(after.len())), "para verificar");
    assert_eq!((&*now.text, now.selection.clone()), ("primero usa para verificar esto ahora", at(now.text.len())));
}

#[test]
fn an_empty_end_gives_back_what_was_selected() {
    let first = start("hola", 0..4);
    assert_eq!(ends(first.clone(), "").text, "hola");
    let seen = hears(first, "quizá");
    assert_eq!((&*seen.text, ends(seen.clone(), "").text), ("quizá", "hola".into()));
    assert_eq!(ends(types(seen, "sí", at(3)), "").text, "sí");
}

#[test]
fn a_selection_inside_the_phrase_survives_what_comes_next() {
    let first = hears(start("", at(0)), "Corrige esta");
    for chosen in [0..7, 8..12] { let next = hears(Draft { selection: chosen.clone(), ..first.clone() }, "Corrige esta frase"); assert_eq!((next.selection, &next.text[chosen.clone()]), (chosen.clone(), &"Corrige esta"[chosen])); }
}

#[test]
fn the_next_phrase_follows_the_dictation_and_not_the_cursor() {
    let now = types(hears(start("", at(0)), "Abre el visor"), "Abre el editor", at(8));
    let now = ends(now, "Abre el visor de imágenes.");
    assert_eq!((&*now.text, now.selection.clone()), ("Abre el editor de imágenes.", at(8)));
    let now = draft::hear(now, Heard { segment: 1, text: "Luego busca el informe", done: false });
    assert_eq!((&*now.text, now.selection), ("Abre el editor de imágenes. Luego busca el informe", at(8)));
    // Con tildes por medio las posiciones siguen cayendo entre letras.
    let now = hears(start("canción  más", at(place("canción  más", " más"))), "con ñandú");
    assert_eq!(now.text, "canción con ñandú más");
}
