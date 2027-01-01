//! El servidor entero, como lo usa la persona: se pone en marcha, se le vincula un móvil y desde el móvil
//! se dirige un chat. Los asistentes son el simulado de `examples/asistente.rs`: no hay cuenta ni conexión.
#![cfg(feature = "motor")]
mod comun;

use std::path::Path;
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{json, Value};
use trex_protocol::{AddProject, GetLog, GetProjects, GetRemote, GetSessions, GetStatus, RevokeDevice, SessionStatus, Stop};

use comun::{ended, Home, Phone, PATIENCE};
#[cfg(unix)]
use comun::Server;

/// Lo que se promete de la fase 2: abrir un chat, aprobar un permiso y ver cómo termina, todo desde el móvil.
async fn a_chat_from_the_phone(profile: &str) {
    let home = Home::new();
    let (server, client) = home.start().await;
    let project = client.call(AddProject { path: home.folder.path().join("tienda").display().to_string(), name: None }).await.unwrap();
    assert_eq!(project.name, "tienda");
    let token = home.pair(&client).await;

    let mut phone = Phone::connect(home.port, &token).await;
    phone.until("el catálogo", |phone| !phone.catalog.is_null()).await;
    let names: Vec<&str> = phone.catalog["projects"].as_array().unwrap().iter().filter_map(|project| project["name"].as_str()).collect();
    assert_eq!(names, ["General", "tienda"]);
    let profiles: Vec<&str> = phone.catalog["profiles"].as_array().unwrap().iter().filter_map(|profile| profile["id"].as_str()).collect();
    assert_eq!(profiles, ["claude-default", "codex-default"]);

    let chat = phone.open(&project.id, profile, "Pasa las pruebas, con permiso").await;
    phone.watch(&chat).await;
    phone.until("que pida permiso", |phone| phone.detail["pending"]["kind"] == "permission").await;
    assert_eq!(phone.detail["pending"]["command"], "npm test");
    assert_eq!(phone.detail["running"], true);
    let id = chat.clone();
    phone.until("que la lista diga que te necesita", move |phone| phone.session(&id).is_some_and(|session| session["status"] == "needs")).await;
    assert_eq!(client.call(GetStatus {}).await.unwrap().sessions.needs, 1);

    let item = phone.detail["pending"]["item"].clone();
    phone.command(&chat, json!({ "kind": "answer", "item": item, "allowed": true })).await.unwrap();
    phone.until("que termine", |phone| phone.detail["running"] == false && !phone.texts("text").is_empty()).await;
    assert_eq!(phone.texts("text"), ["Las 112 pruebas pasan."]);
    assert_eq!(phone.detail["pending"], Value::Null);
    let again = phone.command(&chat, json!({ "kind": "answer", "item": item, "allowed": true })).await;
    assert_eq!(again, Err("Esa petición ya se respondió.".into()));

    let sessions = client.call(GetSessions {}).await.unwrap();
    assert_eq!((sessions.len(), sessions[0].status, sessions[0].title.as_str(), sessions[0].project.as_str()),
        (1, SessionStatus::Idle, "Pasa las pruebas, con permiso", "tienda"));
    let log: Vec<String> = client.call(GetLog { lines: 50 }).await.unwrap().into_iter().map(|line| line.text).collect();
    assert!(log.iter().any(|line| line.contains("iPhone de prueba")), "{log:?}");

    client.call(Stop { wait: true }).await.unwrap();
    assert!(ended(server).await.success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_chat_is_driven_from_the_phone() { a_chat_from_the_phone("claude-default").await }

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_chat_is_driven_from_the_phone() { a_chat_from_the_phone("codex-default").await }

#[tokio::test(flavor = "multi_thread")]
async fn writing_while_it_works_queues_and_stopping_stops() {
    let home = Home::new();
    let (_server, client) = home.start().await;
    let project = client.call(AddProject { path: home.folder.path().join("tienda").display().to_string(), name: Some("La tienda".into()) }).await.unwrap();
    let token = home.pair(&client).await;
    let mut phone = Phone::connect(home.port, &token).await;

    let chat = phone.open(&project.id, "claude-default", "Esto tarda 2 segundos").await;
    phone.watch(&chat).await;
    phone.until("que esté trabajando", |phone| phone.detail["running"] == true && phone.detail["queues"] == true).await;
    phone.command(&chat, json!({ "kind": "send", "text": "Y luego esto", "attachments": [] })).await.unwrap();
    phone.until("que entregue lo que esperaba", |phone| phone.texts("text").iter().any(|text| text.contains("Recibido: Y luego esto"))).await;
    phone.until("que quede libre", |phone| phone.detail["running"] == false).await;

    phone.command(&chat, json!({ "kind": "send", "text": "Ahora tarda 60 segundos", "attachments": [] })).await.unwrap();
    phone.until("que vuelva a trabajar", |phone| phone.detail["running"] == true).await;
    phone.command(&chat, json!({ "kind": "interrupt" })).await.unwrap();
    phone.until("que se detenga", |phone| phone.detail["running"] == false).await;
    assert_eq!(phone.command(&chat, json!({ "kind": "interrupt" })).await, Err("La sesión ya no está trabajando.".into()));

    phone.request(json!({ "kind": "close", "session": chat })).await.unwrap();
    phone.until("que desaparezca de la lista", |phone| phone.sessions == json!([])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_is_still_there_after_a_power_cut() {
    let home = Home::new();
    let (mut server, client) = home.start().await;
    let project = client.call(AddProject { path: home.folder.path().join("tienda").display().to_string(), name: None }).await.unwrap();
    let token = home.pair(&client).await;
    let mut phone = Phone::connect(home.port, &token).await;
    let chat = phone.open(&project.id, "claude-default", "Hola").await;
    phone.watch(&chat).await;
    phone.until("la respuesta", |phone| phone.texts("text") == ["Recibido: Hola"] && phone.detail["running"] == false).await;
    phone.command(&chat, json!({ "kind": "send", "text": "Esto tarda 60 segundos", "attachments": [] })).await.unwrap();
    phone.until("que esté trabajando", |phone| phone.detail["running"] == true).await;
    // Se guarda enseguida, pero no en el acto.
    let started = Instant::now();
    let saved = || {
        let config: Value = serde_json::from_str(&std::fs::read_to_string(home.data().join("config.json")).unwrap()).unwrap_or_default();
        let tab = &config["ui"]["lastTabs"][0];
        tab["working"] == true && tab["conversationId"].is_string()
    };
    while !saved() {
        assert!(started.elapsed() < PATIENCE, "no se guarda");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Sin aviso ni cierre ordenado.
    server.process.kill().unwrap();
    server.process.wait().unwrap();

    let (_server, client) = home.start().await;
    assert_eq!(client.call(GetProjects {}).await.unwrap().len(), 1);
    let sessions = client.call(GetSessions {}).await.unwrap();
    assert_eq!((sessions[0].id.as_str(), sessions[0].title.as_str(), sessions[0].status), (chat.as_str(), "Hola", SessionStatus::Idle));
    // El móvil vuelve con la misma clave, sin vincularse otra vez, y encuentra la conversación.
    home.listening(&client).await;
    let mut phone = Phone::connect(home.port, &token).await;
    phone.watch(&chat).await;
    phone.until("la conversación guardada", |phone| phone.texts("text").contains(&"Recibido: Hola".to_string())).await;
    phone.until("el aviso de que se cortó", |phone| phone.texts("notice").iter().any(|text| text.contains("se cerró mientras este chat trabajaba"))).await;
    phone.command(&chat, json!({ "kind": "send", "text": "¿Sigues ahí?", "attachments": [] })).await.unwrap();
    phone.until("que conteste", |phone| phone.texts("text").contains(&"Recibido: ¿Sigues ahí?".to_string())).await;

    let device = client.call(GetRemote {}).await.unwrap().devices.remove(0);
    assert!(device.connected);
    client.call(RevokeDevice { id: device.id }).await.unwrap();
    let mut out = Phone::connect(home.port, &token).await;
    let refused = tokio::time::timeout(PATIENCE, out.socket.next()).await.unwrap().unwrap().unwrap();
    assert!(refused.to_string().contains("denied"), "un móvil desvinculado no vuelve a entrar: {refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_server_with_the_same_data_does_not_start() {
    let home = Home::new();
    let (_server, client) = home.start().await;
    let second = tokio::task::spawn_blocking({
        let data = home.data();
        move || Command::new(env!("CARGO_BIN_EXE_trex-server")).args(["run", "--data-dir"]).arg(data).output().unwrap()
    }).await.unwrap();
    assert!(!second.status.success());
    assert!(!String::from_utf8_lossy(&second.stderr).trim().is_empty());
    assert_eq!(client.call(GetStatus {}).await.unwrap().sessions.idle, 0, "el primero sigue atendiendo");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_terminal_stops_it_unless_it_was_started_with_nohup() {
    let hang_up = |server: &Server| assert!(Command::new("kill").args(["-HUP", &server.process.id().to_string()]).status().unwrap().success());
    let home = Home::new();
    let (server, client) = home.start().await;
    hang_up(&server);
    assert!(ended(server).await.success());
    drop(client);

    let mut program = Command::new("nohup");
    program.arg(env!("CARGO_BIN_EXE_trex-server")).stderr(Stdio::null());
    let (mut server, client) = home.start_with(program).await;
    hang_up(&server);
    tokio::time::sleep(Duration::from_millis(500)).await;
    client.call(GetStatus {}).await.unwrap();
    assert!(server.process.try_wait().unwrap().is_none(), "sigue en marcha");
}

/// Lo que hace el desinstalador del escritorio con el programa que está a punto de borrar.
#[tokio::test(flavor = "multi_thread")]
async fn the_uninstaller_stops_its_own_server_and_no_other() {
    let home = Home::new();
    let (server, client) = home.start().await;
    let ours = Path::new(env!("CARGO_BIN_EXE_trex-server"));
    assert_eq!(Path::new(&client.call(GetStatus {}).await.unwrap().program), ours);
    let retire = |program: &Path| Command::new(program).args(["service", "retire", "--data-dir"]).arg(home.data()).status().unwrap();

    let copy = ours.with_file_name(format!("trex-server-otra-copia{}", std::env::consts::EXE_SUFFIX));
    let _ = std::fs::remove_file(&copy);
    std::fs::hard_link(ours, &copy).unwrap();
    let left_alone = retire(&copy).success() && client.call(GetStatus {}).await.is_ok();
    std::fs::remove_file(&copy).unwrap();
    assert!(left_alone, "era de otra copia");

    assert!(retire(ours).success());
    assert!(ended(server).await.success());
    assert!(retire(ours).success(), "sin nada en marcha tampoco falla");
}
