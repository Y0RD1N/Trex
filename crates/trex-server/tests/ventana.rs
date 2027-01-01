//! El relevo entre la ventana de Trex y el servidor de su equipo, con los dos de verdad: el servidor es el
//! programa entero y la ventana, un núcleo como el suyo que habla con él igual que `src-tauri/src/engine.rs`.
#![cfg(feature = "motor")]
mod comun;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use trex_core::browser_bridge::BridgeGrant;
use trex_core::{Core, Host};
use trex_protocol::client::Client;
use trex_protocol::*;

use comun::{assistant, ended, launch, Home, Phone, Server, PATIENCE};

const DESKTOP: &str = "com.trex.prueba";

/// Las carpetas de un Trex de escritorio que no es el de este equipo.
struct Desk { home: Home, data: PathBuf, local: PathBuf, config_dir: PathBuf }

impl Desk {
    fn new() -> Self {
        let home = Home::new();
        let root = home.folder.path().join("pc");
        let (data, local, config_dir) = if cfg!(windows) { (root.join("roaming"), root.join("local"), root.join("roaming")) }
            else if cfg!(target_os = "macos") { let all = root.join("Library/Application Support"); (all.clone(), all.clone(), all) }
            else { (root.join("datos"), root.join("datos"), root.join("ajustes")) };
        let [data, local, config_dir] = [data, local, config_dir].map(|folder| folder.join(DESKTOP));
        for folder in [&data, &local, &config_dir] { std::fs::create_dir_all(folder).unwrap(); }
        let desk = Self { home, data, local, config_dir };
        std::fs::write(desk.config_dir.join("config.json"), desk.config().to_string()).unwrap();
        desk
    }

    fn config(&self) -> Value {
        let mut config: Value = serde_json::from_str(&std::fs::read_to_string(self.home.data().join("config.json")).unwrap()).unwrap();
        config["projects"] = json!([{ "id": "p1", "name": "tienda", "path": self.home.folder.path().join("tienda"), "createdAt": 1 }]);
        config["settings"]["localServer"] = json!(true);
        config
    }

    /// Un chat tal como lo guarda la ventana.
    fn tab(&self, id: &str, title: &str) -> Value {
        json!({ "id": id, "projectId": "p1", "kind": "claude", "subtitle": title, "launch": { "profileId": "claude-default", "profileName": "Claude Code",
            "command": assistant(), "args": "", "shell": "", "launchMode": "arg", "env": { "CLAUDE_CONFIG_DIR": self.home.folder.path().join("claude") } } })
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut program = Command::new(env!("CARGO_BIN_EXE_trex-server"));
        let root = self.home.folder.path().join("pc");
        program.args(args).args(["--desktop", DESKTOP]).env("APPDATA", root.join("roaming")).env("LOCALAPPDATA", root.join("local"))
            .env("XDG_DATA_HOME", root.join("datos")).env("XDG_CONFIG_HOME", root.join("ajustes"));
        if cfg!(target_os = "macos") { program.env("HOME", &root); }
        program
    }

    async fn server(&self) -> (Server, Client) { launch(self.command(&["run", "--for-window"]), &self.data.join("server")).await }

    async fn window(&self) -> Window {
        struct Here { data: PathBuf, local: PathBuf, config: PathBuf }
        impl Host for Here {
            fn data_dir(&self) -> Result<PathBuf, String> { Ok(self.data.clone()) }
            fn config_dir(&self) -> Result<PathBuf, String> { Ok(self.config.clone()) }
            fn local_data_dir(&self) -> Result<PathBuf, String> { Ok(self.local.clone()) }
            fn emit(&self, _: &str, _: Value) {}
        }
        trex_core::runtime::use_handle(tokio::runtime::Handle::current());
        let core = Core::new(Here { data: self.data.clone(), local: self.local.clone(), config: self.config_dir.clone() });
        let client = Client::connect(&self.data.join("server")).await.unwrap();
        let mut pushes = client.pushes();
        let chats: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
        let images: Arc<Mutex<usize>> = Arc::default();
        let asks: Arc<Mutex<Vec<String>>> = Arc::default();
        let (seen, answering, asked, pictures, heard) = (chats.clone(), client.clone(), core.clone(), images.clone(), asks.clone());
        let listening = tokio::spawn(async move {
            while let Some(push) = pushes.recv().await {
                if push.push == CHAT { apply(seen.lock().unwrap().entry(push.data["chat"].as_str().unwrap().into()).or_insert_with(|| json!({ "state": { "items": [] } })), &push.data); continue; }
                if push.push == IMAGES { *pictures.lock().unwrap() += 1; continue; }
                let ask: Ask = serde_json::from_value(push.data).unwrap();
                heard.lock().unwrap().push(ask.command.clone());
                let (result, error) = match asked.call(&ask.command, ask.args).await { Ok(result) => (result, None), Err(error) => (Value::Null, Some(error)) };
                let _ = answering.call(AnswerDesk { id: ask.id, result, error }).await;
            }
        });
        let found = client.call(AttendDesk { config: self.config() }).await.unwrap();
        for grant in &found.grants { core.bridge().adopt(&serde_json::from_value::<BridgeGrant>(grant.clone()).unwrap()); }
        core.start();
        Window { core, client, chats, images, asks, found, listening }
    }
}

fn apply(seen: &mut Value, patch: &Value) {
    if let Some(state) = patch["state"].as_object() { for (name, value) in state { seen["state"][name] = value.clone(); } }
    if patch["items"].is_object() {
        let mut items = seen["state"]["items"].as_array().cloned().unwrap();
        items.resize(patch["items"]["length"].as_u64().unwrap() as usize, Value::Null);
        for entry in patch["items"]["set"].as_array().into_iter().flatten() { items[entry[0].as_u64().unwrap() as usize] = entry[1].clone(); }
        for entry in patch["items"]["grow"].as_array().into_iter().flatten() {
            let item = &mut items[entry[0].as_u64().unwrap() as usize];
            item["text"] = json!(format!("{}{}", item["text"].as_str().unwrap(), entry[1].as_str().unwrap()));
        }
        seen["state"]["items"] = json!(items);
    }
    for part in ["saved", "view"] {
        let change = &patch["group"][part];
        for (name, value) in change["set"].as_object().into_iter().flatten() { seen["group"][part][name] = value.clone(); }
        for (name, more) in change["more"].as_object().into_iter().flatten() { seen["group"][part][name].as_array_mut().unwrap().extend(more.as_array().unwrap().iter().cloned()); }
    }
    for member in patch["members"]["set"].as_array().into_iter().flatten() {
        let id = member["id"].as_str().unwrap();
        if member["fresh"] == true { seen["members"][id] = json!({}); }
        for (name, value) in member["state"].as_object().into_iter().flatten() { seen["members"][id]["state"][name] = value.clone(); }
    }
    seen["seen"] = patch["seen"].clone();
}

struct Window { core: Core, client: Client, chats: Arc<Mutex<HashMap<String, Value>>>, images: Arc<Mutex<usize>>, asks: Arc<Mutex<Vec<String>>>, found: trex_protocol::Desk, listening: tokio::task::JoinHandle<()> }

impl Window {
    async fn act(&self, chat: &str, action: Value) -> Value {
        let acted = self.client.call(ActOnChat { chat: chat.into(), member: None, action }).await.unwrap();
        self.until(chat, "que se vea lo que se pidió", |chat| chat["seen"].as_u64() >= Some(acted.seen)).await;
        acted.result
    }

    async fn send(&self, chat: &str, text: &str) { assert_eq!(self.act(chat, json!({ "do": "send", "message": { "text": text } })).await, true); }

    /// Como lo manda su compositor: primero decide la sala o el equipo y, si no es cosa suya, va a quien toca.
    async fn write(&self, chat: &str, text: &str) {
        let taken = self.act(chat, json!({ "do": "beforeSend", "message": { "text": text } })).await;
        if taken == "continue" { self.send(chat, text).await; } else { assert_eq!(taken, "accepted"); }
    }

    fn chat(&self, id: &str) -> Value { self.chats.lock().unwrap().get(id).cloned().unwrap_or_default() }

    async fn until(&self, chat: &str, what: &str, ready: impl Fn(&Value) -> bool) {
        let started = Instant::now();
        while !ready(&self.chat(chat)) {
            assert!(started.elapsed() < PATIENCE, "no pasó: {what}. {}", self.chat(chat));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn texts(&self, chat: &str) -> Vec<String> {
        self.chat(chat)["state"]["items"].as_array().into_iter().flatten().filter(|item| item["kind"] == "text").filter_map(|item| item["text"].as_str().map(Into::into)).collect()
    }

    /// Se cierra de golpe: el sistema suelta sus puertos y su conexión.
    async fn crash(self) {
        self.listening.abort();
        let _ = self.listening.await;
        self.core.step_aside().await;
        self.core.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_work_goes_on_when_the_window_closes_and_the_window_finds_it_when_it_returns() {
    let desk = Desk::new();
    let (server, person) = desk.server().await;
    let window = desk.window().await;
    assert_eq!(window.found, trex_protocol::Desk::default());

    // La ventana atiende al móvil; quien mira el servidor desde una terminal ve lo mismo que ella.
    window.core.call("browser_bridge_status", json!({})).await.unwrap();
    let token = desk.home.pair(&person).await;
    assert!(window.core.remote().summary().running, "el puerto lo tiene la ventana");

    for (id, title) in [("t-1-uno", "Claude Code"), ("t-1-dos", "Otro chat")] { window.client.call(OpenChat { tab: desk.tab(id, title), project: None, fast: None }).await.unwrap(); }
    window.client.call(FollowChat { chat: "t-1-uno".into(), stream: 1 }).await.unwrap();
    window.act("t-1-uno", json!({ "do": "show" })).await;
    window.until("t-1-uno", "que arranque", |chat| chat["state"]["process"] == "ready").await;
    window.send("t-1-uno", "Hola").await;
    // El nombre lo pone ella.
    window.act("t-1-uno", json!({ "do": "title", "value": "Hola" })).await;
    window.until("t-1-uno", "que conteste", |chat| chat["state"]["pendingTurns"] == 0 && chat["state"]["lastCompletion"]["status"] == "completed").await;
    assert_eq!(window.texts("t-1-uno"), ["Recibido: Hola"]);
    // Una ventana que se recarga vuelve a seguirlo por la misma conexión, y le siguen llegando los cambios.
    window.client.call(FollowChat { chat: "t-1-uno".into(), stream: 1 }).await.unwrap();
    window.send("t-1-uno", "Esto tarda 6 segundos").await;
    assert_eq!(window.chat("t-1-uno")["state"]["pendingTurns"], 1, "al volver de pedirlo ya se ve");
    window.until("t-1-uno", "que vaya escribiendo", |chat| chat["state"]["items"].as_array().unwrap().iter().any(|item| item["text"].as_str().is_some_and(|text| text.starts_with("Paso 1. Paso 2.")))).await;

    // Falla a mitad de la respuesta. El móvil vuelve a conectarse, sin vincularse otra vez, y ve cómo termina.
    window.crash().await;
    desk.home.listening(&person).await;
    let mut phone = Phone::connect(desk.home.port, &token).await;
    phone.watch("t-1-uno").await;
    assert_eq!(phone.detail["running"], true);
    phone.until("que termine", |phone| phone.detail["running"] == false).await;
    assert!(phone.texts("text").last().unwrap().ends_with("Terminado."), "{:?}", phone.texts("text"));
    phone.command("t-1-uno", json!({ "kind": "send", "text": "¿Sigues ahí?", "attachments": [] })).await.unwrap();
    phone.until("que conteste", |phone| phone.texts("text").contains(&"Recibido: ¿Sigues ahí?".to_string()) && phone.detail["running"] == false).await;
    let opened = phone.open("p1", "claude-default", "Desde el móvil").await;
    phone.request(json!({ "kind": "close", "session": "t-1-dos" })).await.unwrap();
    phone.request(json!({ "kind": "favorite", "project": "p1", "favorite": true })).await.unwrap();

    // La ventana vuelve: es el mismo chat, con todo lo que pasó.
    let window = desk.window().await;
    let away = window.client.call(ReviewDesk {}).await.unwrap();
    let chats: Vec<(&str, &str)> = away.chats.iter().map(|chat| (chat["id"].as_str().unwrap(), chat["subtitle"].as_str().unwrap())).collect();
    assert_eq!(chats, [("t-1-uno", "Hola"), (opened.as_str(), "Desde el móvil")]);
    assert!(away.chats[0]["conversationId"].is_string());
    assert_eq!((away.closed, away.favorites.get("p1")), (vec!["t-1-dos".to_string()], Some(&true)));
    window.client.call(FollowChat { chat: "t-1-uno".into(), stream: 1 }).await.unwrap();
    window.until("t-1-uno", "la conversación", |chat| chat["state"]["items"].as_array().is_some_and(|items| items.len() > 5)).await;
    let texts = window.texts("t-1-uno");
    assert!(texts.len() == 3 && texts[1].ends_with("Terminado.") && texts[2] == "Recibido: ¿Sigues ahí?", "{texts:?}");
    desk.home.listening(&person).await;
    let mut phone = Phone::connect(desk.home.port, &token).await;
    phone.until("que lo atienda la ventana", |phone| phone.ready["type"] == "ready").await;
    assert!(window.core.remote().summary().connected == 1);

    window.client.call(CloseChat { chat: "t-1-uno".into() }).await.unwrap();
    assert_eq!(window.client.call(GetSessions {}).await.unwrap().len(), 1);
    assert!(person.call(AddProject { path: ".".into(), name: None }).await.is_err(), "los proyectos son los de la ventana");
    person.call(Stop { wait: true }).await.unwrap();
    assert!(ended(server).await.success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_access_given_by_the_window_still_works_after_it_closes() {
    let desk = Desk::new();
    let (_server, person) = desk.server().await;
    // Un puerto libre para el puente: el de siempre puede ser el del Trex de este equipo.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    std::fs::write(desk.data.join("browser-bridge.json"), json!({ "enabled": true, "port": port }).to_string()).unwrap();
    let window = desk.window().await;
    let listens = |core: Core| async move {
        let started = Instant::now();
        loop {
            let status = core.call("browser_bridge_status", json!({})).await.unwrap();
            if status["running"] == true { return; }
            assert!(started.elapsed() < PATIENCE, "el puente no se abre: {status}"); tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    listens(window.core.clone()).await;
    window.client.call(BrowserDesk {}).await.unwrap();
    window.client.call(OpenChat { tab: desk.tab("t-1-uno", "Mira la web"), project: None, fast: None }).await.unwrap();
    window.client.call(FollowChat { chat: "t-1-uno".into(), stream: 1 }).await.unwrap();
    window.act("t-1-uno", json!({ "do": "show" })).await;
    window.until("t-1-uno", "que arranque", |chat| chat["state"]["process"] == "ready").await;
    window.send("t-1-uno", "Esto tarda 20 segundos").await;
    window.crash().await;

    // Lo que queda dicho a la siguiente ventana es el mismo acceso.
    let started = Instant::now();
    while person.call(GetLog { lines: 20 }).await.unwrap().iter().all(|line| !line.text.contains("siguen aquí")) { assert!(started.elapsed() < PATIENCE); tokio::time::sleep(Duration::from_millis(50)).await; }
    let window = desk.window().await;
    assert_eq!((window.found.working, window.found.grants.len()), (1, 1));
    assert_eq!((&window.found.grants[0]["session"], window.found.grants[0]["token"].as_str().unwrap().len()), (&json!("t-1-uno"), 64));
    listens(window.core.clone()).await;
    person.call(Stop { wait: false }).await.unwrap();
}

/// Sus imágenes las crea el servidor: la ventana las pide y ve cómo van, pero no decide qué chat puede crearlas.
#[tokio::test(flavor = "multi_thread")]
async fn the_images_of_a_chat_are_made_by_the_server() {
    let desk = Desk::new();
    let (_server, _person) = desk.server().await;
    let window = desk.window().await;
    let ask = |command: &str, args: Value| window.client.call(AskImages { command: command.into(), args });
    window.client.call(OpenChat { tab: desk.tab("t-1-uno", "Dibuja"), project: None, fast: None }).await.unwrap();
    let request = json!({ "session": "t-1-uno", "request": { "prompt": "Un gato", "requestId": "uno" } });
    assert!(ask("images_create", request.clone()).await.is_err(), "están apagadas");
    assert!(ask("images_bind", json!({ "session": "t-1-uno", "scope": null })).await.is_err(), "eso no lo decide la ventana");

    let mut config = desk.config();
    config["settings"]["profiles"].as_array_mut().unwrap().push(json!({ "id": "dibujo", "name": "Codex", "provider": "codex", "command": "codex-que-no-existe" }));
    config["settings"]["imageGeneration"] = json!({ "enabled": true, "profileId": "dibujo", "agents": ["claude"], "confirm": "always", "limit": 2 });
    window.client.call(SyncDesk { config }).await.unwrap();
    let started = Instant::now();
    while ask("images_create", request.clone()).await.is_err() { assert!(started.elapsed() < PATIENCE, "no se le dio permiso"); tokio::time::sleep(Duration::from_millis(20)).await; }
    loop {
        let jobs = ask("images_jobs", json!({ "session": "t-1-uno" })).await.unwrap();
        if jobs[0]["status"] == "failed" { assert_eq!(jobs[0]["prompt"], "Un gato"); break; }
        assert!(started.elapsed() < PATIENCE, "no acaba: {jobs}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(*window.images.lock().unwrap() >= 2, "se avisó al pedirla y al acabar");
}

/// Un agente de una sala o de un equipo, tal como lo guarda la ventana.
fn agent(desk: &Desk, provider: &str) -> Value {
    let (id, name, account) = (format!("{provider}-default"), if provider == "claude" { "Claude Code" } else { "Codex" }, if provider == "claude" { "CLAUDE_CONFIG_DIR" } else { "CODEX_HOME" });
    json!({ "profileId": id, "profileName": name, "provider": provider, "model": null, "effort": null, "fast": null, "launch": { "profileId": id, "profileName": name,
        "command": assistant(), "args": "", "shell": "", "launchMode": "arg", "env": { account: desk.home.folder.path().join(provider) } } })
}

/// Una sala entera: el planificador entrega su plan, el ejecutor pide un permiso y lo termina. La ventana se cierra
/// en cuanto se lo pide, y el permiso se da desde el móvil.
#[tokio::test(flavor = "multi_thread")]
async fn a_room_goes_from_the_plan_to_the_result_with_the_window_closed() {
    let desk = Desk::new();
    let (_server, person) = desk.server().await;
    let window = desk.window().await;
    let token = desk.home.pair(&person).await;
    let member = |provider: &str, mode: Option<&str>| json!({ "agent": agent(&desk, provider), "conversationId": null, "mode": mode });
    let mut tab = desk.tab("t-1-sala", "Sala");
    tab["agentRoom"] = json!({ "id": "sala-1", "planner": member("claude", Some("plan")), "executor": member("codex", None), "active": "planner", "phase": "idle", "cycle": 0, "pending": null, "order": [] });
    window.client.call(OpenChat { tab, project: None, fast: None }).await.unwrap();
    window.client.call(FollowChat { chat: "t-1-sala".into(), stream: 1 }).await.unwrap();
    window.act("t-1-sala", json!({ "do": "show" })).await;
    window.until("t-1-sala", "que arranquen los dos", |chat| ["planner", "executor"].iter().all(|role| chat["members"][role]["state"]["process"] == "ready")).await;
    window.write("t-1-sala", "/plan Ponle precios a la tienda, con permiso para las pruebas").await;
    window.crash().await;

    desk.home.listening(&person).await;
    let mut phone = Phone::connect(desk.home.port, &token).await;
    phone.watch("t-1-sala").await;
    phone.until("que el ejecutor pida permiso", |phone| phone.detail["pending"]["kind"] == "permission").await;
    assert!(phone.detail["pending"]["item"].as_str().unwrap().starts_with("executor::"), "{}", phone.detail["pending"]);
    let item = phone.detail["pending"]["item"].clone();
    phone.command("t-1-sala", json!({ "kind": "answer", "item": item, "allowed": true })).await.unwrap();
    phone.until("que termine", |phone| phone.detail["running"] == false && phone.texts("text").iter().any(|text| text == "Las 112 pruebas pasan.")).await;

    // La ventana que vuelve encuentra la sala terminada, con lo que dijo cada uno.
    let window = desk.window().await;
    window.client.call(FollowChat { chat: "t-1-sala".into(), stream: 1 }).await.unwrap();
    window.until("t-1-sala", "la sala terminada", |chat| chat["group"]["saved"]["phase"] == "completed").await;
    let chat = window.chat("t-1-sala");
    assert_eq!((&chat["group"]["saved"]["cycle"], &chat["group"]["saved"]["pending"]), (&json!(1), &Value::Null), "{}", chat["group"]);
    let away = window.client.call(ReviewDesk {}).await.unwrap();
    assert_eq!(away.chats[0]["agentRoom"]["phase"], "completed", "la pestaña guarda lo mismo");
    person.call(Stop { wait: false }).await.unwrap();
}

/// Un equipo entero: el principal reparte con sus herramientas de verdad, el subagente trabaja y su informe vuelve.
#[tokio::test(flavor = "multi_thread")]
async fn a_team_shares_the_work_and_gets_the_report_with_the_window_closed() {
    let desk = Desk::new();
    let (_server, person) = desk.server().await;
    let window = desk.window().await;
    let token = desk.home.pair(&person).await;
    let member = |id: &str, name: &str, role: &str, provider: &str, writes: bool| json!({ "id": id, "name": name, "role": role, "instructions": "", "canWrite": writes, "mode": if writes { Value::Null } else { json!("plan") },
        "agent": agent(&desk, provider), "conversationId": null });
    let mut tab = desk.tab("t-1-equipo", "Equipo");
    tab["agentTeam"] = json!({ "id": "equipo-1", "epoch": "epoca-1", "phase": "running", "master": member("principal", "Principal", "coordinator", "claude", false),
        "workers": [member("precios", "Precios", "implementation", "codex", true)], "order": [], "initial": null, "error": null });
    window.client.call(OpenChat { tab, project: None, fast: None }).await.unwrap();
    window.client.call(FollowChat { chat: "t-1-equipo".into(), stream: 1 }).await.unwrap();
    window.act("t-1-equipo", json!({ "do": "show" })).await;
    window.until("t-1-equipo", "que arranque el principal", |chat| chat["members"]["principal"]["state"]["process"] == "ready").await;
    window.write("t-1-equipo", "Ponle precios a la tienda y repártelo").await;
    window.crash().await;

    desk.home.listening(&person).await;
    let mut phone = Phone::connect(desk.home.port, &token).await;
    phone.watch("t-1-equipo").await;
    // Lo que pide un subagente también se contesta desde el móvil.
    phone.until("que el subagente pida permiso", |phone| phone.detail["pending"]["kind"] == "permission").await;
    let item = phone.detail["pending"]["item"].clone();
    assert!(item.as_str().unwrap().starts_with("precios::"), "{item}");
    // Debajo del chat se ve quién hace qué, y que ese espera a la persona.
    let branches = async || person.call(GetHome {}).await.unwrap().chats[0].branches.clone();
    assert_eq!(branches().await, [json!({ "id": "precios", "parent": "", "title": "Precios", "status": "waiting", "team": true })]);
    phone.command("t-1-equipo", json!({ "kind": "answer", "item": item, "allowed": true })).await.unwrap();
    phone.until("el informe del subagente", |phone| phone.detail["running"] == false && phone.texts("text").iter().any(|text| text.starts_with("Informe del subagente"))).await;
    assert!(phone.texts("text").contains(&"Informe del subagente: completed.".to_string()), "{:?}", phone.texts("text"));
    assert_eq!(branches().await[0]["status"], "completed");

    let window = desk.window().await;
    window.client.call(FollowChat { chat: "t-1-equipo".into(), stream: 1 }).await.unwrap();
    window.until("t-1-equipo", "la tarea hecha", |chat| chat["group"]["view"]["snapshot"]["tasks"][0]["status"] == "completed").await;
    let chat = window.chat("t-1-equipo");
    assert!(chat["group"]["view"]["snapshot"]["tasks"][0]["report"].as_str().unwrap().contains("Las 112 pruebas pasan."), "{}", chat["group"]);
    assert!(chat["members"].as_object().unwrap().values().all(|member| member["state"]["pendingTurns"] == 0), "{}", chat["members"]);
    person.call(Stop { wait: false }).await.unwrap();
}

/// En desarrollo puede haber dos ventanas con los mismos datos: al cerrarse la última sigue a cargo la otra.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_window_gives_way_to_the_first_one_when_it_closes() {
    let desk = Desk::new();
    let (_server, person) = desk.server().await;
    let _first = desk.window().await;
    desk.window().await.crash().await;
    tokio::time::sleep(Duration::from_millis(2_000)).await;
    assert!(person.call(AddProject { path: ".".into(), name: None }).await.is_err(), "los proyectos siguen siendo de la ventana");
    let log = person.call(GetLog { lines: 20 }).await.unwrap();
    assert!(!log.is_empty() && log.iter().all(|line| !line.text.contains("se cerró")), "{log:?}");
    person.call(Stop { wait: false }).await.unwrap();
}

/// Con Trex delante en el PC no se avisa al móvil. Al pasar a otra cosa o al cerrarlo, sí.
#[tokio::test(flavor = "multi_thread")]
async fn the_phones_are_told_only_while_nobody_has_a_window_in_front() {
    let desk = Desk::new();
    let (_server, person) = desk.server().await;
    let window = desk.window().await;
    let looking = Client::connect(&desk.data.join("server")).await.unwrap();
    window.client.call(OpenChat { tab: desk.tab("t-1-uno", "Claude Code"), project: None, fast: None }).await.unwrap();
    window.client.call(FollowChat { chat: "t-1-uno".into(), stream: 1 }).await.unwrap();
    let told = || window.asks.lock().unwrap().iter().filter(|command| *command == "remote_notify").count();
    let finish = async |turns: usize| {
        window.send("t-1-uno", "Esto tarda 2 segundos").await;
        let ended = async { while person.call(GetLog { lines: 50 }).await.unwrap().iter().filter(|line| line.text.ends_with("terminó")).count() < turns { tokio::time::sleep(Duration::from_millis(50)).await; } };
        tokio::time::timeout(PATIENCE, ended).await.expect("el chat termina");
        // El aviso sale a la vez que esa línea; se le da tiempo a llegar.
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    looking.call(FaceDesk { front: true }).await.unwrap();
    finish(1).await;
    assert_eq!(told(), 0, "la persona lo está viendo");
    looking.call(FaceDesk { front: false }).await.unwrap();
    finish(2).await;
    assert_eq!(told(), 1, "está en otra cosa");
    looking.call(FaceDesk { front: true }).await.unwrap();
    drop(looking);
    finish(3).await;
    assert_eq!(told(), 2, "cerró la ventana");
    person.call(Stop { wait: false }).await.unwrap();
}

/// Un servidor suelto, el de otro equipo por ejemplo: sus chats se ven y se usan, pero sigue trabajando él solo.
#[tokio::test(flavor = "multi_thread")]
async fn the_chats_of_another_server_are_seen_without_taking_charge_of_it() {
    let desk = Desk::new();
    let config = { let mut config = desk.config(); config["ui"]["lastTabs"] = json!([desk.tab("t-uno", "Un chat")]); config };
    std::fs::write(desk.home.data().join("config.json"), config.to_string()).unwrap();
    let (_server, person) = desk.home.start().await;
    assert!(person.call(AttendDesk { config }).await.is_err() && person.call(ReviewDesk {}).await.is_err(), "solo la ventana de su equipo se pone a cargo");

    let mut pushes = person.pushes();
    person.call(FollowChat { chat: "t-uno".into(), stream: 7 }).await.unwrap();
    person.call(ActOnChat { chat: "t-uno".into(), member: None, action: json!({ "do": "send", "message": { "text": "¿Qué año es?" } }) }).await.unwrap();
    let mut chat = json!({ "state": { "items": [] } });
    let answered = async { loop {
        let push = pushes.recv().await.expect("el servidor sigue conectado");
        if push.push != CHAT { continue; }
        assert_eq!(push.data["stream"], 7);
        apply(&mut chat, &push.data);
        if chat["state"]["items"].as_array().is_some_and(|items| items.iter().any(|item| item["text"].as_str().is_some_and(|text| text.contains("Recibido: ¿Qué año es?")))) { return; }
    } };
    tokio::time::timeout(PATIENCE, answered).await.expect("el chat contesta");
    person.call(UnfollowChat { chat: "t-uno".into(), stream: 7 }).await.unwrap();
    person.call(Stop { wait: false }).await.unwrap();
}

/// Todo lo que necesita una ventana que no lleva motor dentro.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_with_nothing_inside_works_with_any_server() {
    let home = Home::new();
    let (_server, person) = home.start().await;
    let mut pushes = person.pushes();
    person.call(AddProject { path: home.folder.path().join("tienda").display().to_string(), name: None }).await.unwrap();
    let first = person.call(GetHome {}).await.unwrap();
    assert_eq!(first.projects.iter().map(|project| project["name"].as_str().unwrap()).collect::<Vec<_>>(), ["General", "tienda"]);
    assert!(first.chats.is_empty() && first.settings["profiles"].is_array() && first.ui["lastTabs"].as_array().is_none_or(Vec::is_empty));
    let (project, profile) = (first.projects[1]["id"].as_str().unwrap().to_string(), first.profiles[0]["id"].as_str().unwrap().to_string());

    let start = |mode: &str| StartChat { project: project.clone(), profile: profile.clone(), conversation: None, model: None, effort: None, fast: None, mode: Some(mode.into()) };
    let chat = person.call(start("acceptEdits")).await.unwrap();
    assert_eq!(person.call(ActOnChat { chat: chat.clone(), member: None, action: json!({ "do": "mode", "value": "plan" }) }).await.unwrap().result, Value::Null);
    let written = person.call(ActOnChat { chat: chat.clone(), member: None, action: json!({ "do": "write", "message": { "text": "¿Qué año es?" } }) }).await.unwrap();
    assert_eq!(written.result, "accepted");
    let open = person.call(GetHome {}).await.unwrap().chats;
    assert_eq!((open.len(), &open[0].tab["id"], &open[0].tab["subtitle"]), (1, &json!(chat), &json!("¿Qué año es?")));

    // Lo hablado se puede buscar en cuanto acaba la respuesta, sin que ninguna ventana lo apunte.
    let found = tokio::time::timeout(PATIENCE, async { loop {
        let found = person.call(FindText { query: "QUÉ AÑO".into() }).await.unwrap();
        if found.iter().any(|one| one.location.session_id == chat) { return found; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    } }).await.expect("el mensaje aparece en la búsqueda");
    // Está también en el historial de la cuenta, pero cada frase sale una vez.
    let mut said: Vec<_> = found.iter().map(|one| (one.role.as_str(), one.snippet.as_str(), one.location.project_name.as_str())).collect();
    said.sort_unstable();
    assert_eq!(said, [("text", "Recibido: ¿Qué año es?", "tienda"), ("user", "¿Qué año es?", "tienda")]);
    assert!(person.call(FindText { query: "a".into() }).await.unwrap().is_empty() && person.call(FindFiles { project: project.clone() }).await.unwrap().is_empty());

    person.call(ChangeSettings { changes: json!({ "accent": "#123456" }) }).await.unwrap();
    assert_eq!(person.call(GetHome {}).await.unwrap().settings["accent"], "#123456");

    // Lo que merece atención se le cuenta aunque no siga ese chat: aquí, que acabó una respuesta larga.
    let long = person.call(start("acceptEdits")).await.unwrap();
    person.call(ActOnChat { chat: long.clone(), member: None, action: json!({ "do": "send", "message": { "text": "Esto tarda 2 segundos" } }) }).await.unwrap();
    let told = tokio::time::timeout(PATIENCE, async { loop { let push = pushes.recv().await.unwrap(); if push.push == ALERT { return serde_json::from_value::<Alert>(push.data).unwrap(); } } }).await.unwrap();
    assert_eq!(told, Alert { chat: long.clone(), kind: AlertKind::Ready });
    person.call(CloseChat { chat: long }).await.unwrap();

    // Lo que se puede retomar sale de la carpeta que el propio perfil dice; sin ninguna guardada, la lista está vacía.
    let past = person.call(PastChats { project: project.clone(), profile: profile.clone() }).await;
    assert!(past.is_ok(), "{past:?}");
    assert!(person.call(PastChats { project: project.clone(), profile: "nadie".into() }).await.is_err());

    // Ordenar y nombrar también vale en un servidor que no es el de este equipo.
    person.call(ChangeProject { id: project.clone(), name: Some("Mi tienda".into()), favorite: Some(true) }).await.unwrap();
    let second = person.call(start("plan")).await.unwrap();
    person.call(MoveChat { chat: second.clone(), beside: chat.clone(), after: false }).await.unwrap();
    let sorted = person.call(GetHome {}).await.unwrap();
    assert_eq!((&sorted.projects[1]["name"], &sorted.projects[1]["favorite"]), (&json!("Mi tienda"), &json!(true)));
    assert_eq!(sorted.chats.iter().map(|chat| chat.tab["id"].clone()).collect::<Vec<_>>(), [json!(second), json!(chat)]);
    person.call(CloseChat { chat: second }).await.unwrap();

    let files = person.call(RunCommand { command: "list_project_files".into(), args: json!({ "cwd": home.folder.path().join("tienda") }) }).await;
    assert!(files.is_ok(), "{files:?}");
    for forbidden in ["save_config", "agent_spawn", "memory_call", "nada"] {
        assert!(person.call(RunCommand { command: forbidden.into(), args: json!({}) }).await.is_err(), "{forbidden}");
    }
    person.call(CloseChat { chat }).await.unwrap();
    person.call(Stop { wait: false }).await.unwrap();
}

#[test]
fn the_window_starts_it_in_the_background_and_a_second_start_changes_nothing() {
    let desk = Desk::new();
    for _ in 0..2 { let done = desk.command(&["start", "--for-window"]).output().unwrap(); assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr)); }
    let status = desk.command(&["status", "--json"]).output().unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["data_dir"].as_str().or(status["dataDir"].as_str()), Some(&*desk.data.display().to_string()), "{status}");
    assert!(desk.command(&["stop", "--now"]).output().unwrap().status.success());
}
