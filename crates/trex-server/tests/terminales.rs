//! Las terminales de verdad: el servidor entero, un shell de este equipo y ventanas que lo ven por el protocolo.
#![cfg(feature = "motor")]
mod comun;

use std::num::NonZeroU16;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;
use trex_protocol::client::Client;
use trex_protocol::*;

use comun::{ended, Home, PATIENCE};

/// Lo que hace una ventana con una terminal: escribe en su pantalla lo que llega y lo confirma.
struct Screen { client: Client, pushes: UnboundedReceiver<Push>, terminal: String, stream: u64, view: vt100::Parser, size: (u16, u16), fresh: usize, state: TerminalState, answers: bool, acks: bool }

fn cells(cells: u16) -> NonZeroU16 { NonZeroU16::new(cells).unwrap() }

impl Screen {
    async fn open(home: &Home, terminal: &str, (cols, rows): (u16, u16)) -> Self {
        let client = Client::connect(&home.data()).await.unwrap();
        let pushes = client.pushes();
        client.call(FollowTerminal { terminal: terminal.into(), stream: 1, cols, rows }).await.unwrap();
        Self { client, pushes, terminal: terminal.into(), stream: 1, view: vt100::Parser::new(cells(rows), cells(cols), 5_000), size: (0, 0), fresh: 0, state: TerminalState::Starting, answers: false, acks: true }
    }

    async fn read(&mut self, waiting_for: &str) {
        let push = tokio::time::timeout(PATIENCE, self.pushes.recv()).await.unwrap_or_else(|_| panic!("no llega: {waiting_for}. {:?} {}", self.state, self.text())).unwrap();
        if push.push != TERMINAL { return; }
        let output: Output = serde_json::from_value(push.data).unwrap();
        assert_eq!((&output.terminal, output.stream), (&self.terminal, self.stream));
        if output.fresh { self.view = vt100::Parser::new(cells(output.rows), cells(output.cols), 5_000); self.fresh += 1; }
        if self.size != (output.cols, output.rows) { self.size = (output.cols, output.rows); self.view.set_size(cells(output.rows), cells(output.cols)); }
        self.view.process(&output.data);
        self.answers = output.answers;
        if let Some(state) = output.state { self.state = state; }
        if self.acks { self.client.call(SeenTerminal { terminal: output.terminal, stream: output.stream, seen: output.seen }).await.unwrap(); }
    }

    async fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let started = Instant::now();
        while !ready(self) { assert!(started.elapsed() < PATIENCE, "no pasó: {what}. {:?} {}", self.state, self.text()); self.read(what).await; }
    }

    async fn shows(&mut self, text: &str) { self.until(text, |screen| screen.text().contains(text)).await; }

    fn text(&self) -> String { self.view.screen().contents() }

    async fn write(&self, data: &str) { self.client.call(WriteTerminal { terminal: self.terminal.clone(), data: data.into() }).await.unwrap(); }
}

/// Un proyecto y el shell más rápido de cada sistema.
async fn prepare(home: &Home, client: &Client) -> String {
    client.call(ChangeSettings { changes: json!({ "shell": if cfg!(windows) { "cmd" } else { "sh" } }) }).await.unwrap();
    client.call(AddProject { path: home.folder.path().join("tienda").display().to_string(), name: None }).await.unwrap().id
}

async fn listed(client: &Client, id: &str) -> Option<HomeChat> { client.call(GetHome {}).await.unwrap().chats.into_iter().find(|chat| chat.tab["id"] == *id) }

async fn listed_until(client: &Client, id: &str, what: &str, ready: impl Fn(&HomeChat) -> bool) -> HomeChat {
    let started = Instant::now();
    loop {
        let found = listed(client, id).await.unwrap();
        if ready(&found) { return found; }
        assert!(started.elapsed() < PATIENCE, "no pasó: {what}. {found:?}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[tokio::test]
async fn a_terminal_stays_when_its_window_goes_and_tells_how_it_ended() {
    let home = Home::new();
    let (_server, client) = home.start().await;
    let project = prepare(&home, &client).await;
    assert!(client.call(NewTerminal { project: "otro".into() }).await.is_err());
    let id = client.call(NewTerminal { project: project.clone() }).await.unwrap();
    let new = listed(&client, &id).await.unwrap();
    assert_eq!((&*new.title, &*new.provider, new.status, &new.tab["kind"], &new.tab["projectId"]), ("shell", "shell", SessionStatus::Idle, &json!("shell"), &json!(project)));

    let mut screen = Screen::open(&home, &id, (90, 25)).await;
    screen.write("echo uno-%OS%-$HOME\r").await;
    screen.shows("uno-").await;
    screen.until("está en marcha", |screen| screen.state == TerminalState::Running && screen.answers).await;
    assert_eq!((screen.size, screen.fresh), ((90, 25), 1));
    assert!(screen.text().contains("tienda") || !cfg!(windows), "empieza en su carpeta: {}", screen.text());
    assert_eq!(client.call(GetSessions {}).await.unwrap().len(), 0, "ni el móvil ni la interfaz de terminal la cuentan como chat");

    // La ventana se cierra y el programa sigue; la siguiente ve lo que había y lo que pasó sin nadie delante.
    screen.write(if cfg!(windows) { "ping -n 2 127.0.0.1 >nul & echo dos-solo\r" } else { "sleep 1; echo dos-solo\r" }).await;
    screen.shows("dos-solo").await;
    drop(screen);
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    let mut screen = Screen::open(&home, &id, (70, 20)).await;
    screen.until("lo de antes y lo de sin ventana", |screen| screen.text().contains("uno-") && screen.text().matches("dos-solo").count() >= 2 && screen.size == (70, 20)).await;

    client.call(ActOnChat { chat: id.clone(), member: None, action: json!({ "do": "title", "value": "mi terminal" }) }).await.unwrap();
    assert!(client.call(ActOnChat { chat: id.clone(), member: None, action: json!({ "do": "interrupt" }) }).await.is_err());
    screen.write("exit 7\r").await;
    screen.until("terminó", |screen| screen.state == TerminalState::Exited { code: 7 }).await;
    let over = listed_until(&client, &id, "sale terminada", |chat| chat.status == SessionStatus::Exited).await;
    assert_eq!((&*over.title, over.activity.as_deref()), ("mi terminal", Some("Proceso finalizado · código 7")));
    assert!(client.call(WriteTerminal { terminal: id.clone(), data: "x".into() }).await.is_err());

    client.call(RestartTerminal { terminal: id.clone() }).await.unwrap();
    screen.until("vuelve a empezar", |screen| screen.fresh == 2 && screen.state == TerminalState::Running).await;
    screen.write("echo tres\r").await;
    screen.shows("tres").await;
    assert!(!screen.text().contains("dos-solo"), "con la pantalla vacía");
    assert_eq!(listed(&client, &id).await.unwrap().status, SessionStatus::Idle);
}

#[tokio::test]
async fn two_windows_share_a_terminal_and_a_slow_one_holds_nobody() {
    let home = Home::new();
    let (_server, client) = home.start().await;
    let project = prepare(&home, &client).await;
    let id = client.call(NewTerminal { project }).await.unwrap();
    let mut slow = Screen::open(&home, &id, (100, 30)).await;
    slow.until("empieza", |screen| screen.state == TerminalState::Running).await;
    slow.acks = false;
    let mut quick = Screen::open(&home, &id, (120, 28)).await;
    quick.until("tiene su tamaño", |screen| screen.size == (120, 28) && screen.state == TerminalState::Running && screen.answers).await;

    // Más de lo que se guarda, con la lenta sin confirmar nada.
    let lines = 60_000;
    std::fs::write(home.folder.path().join("tienda/filas.txt"), (1..=lines).map(|line| format!("fila numero {line} de muchas\r\n")).collect::<String>()).unwrap();
    quick.write(if cfg!(windows) { "type filas.txt\r" } else { "cat filas.txt\r" }).await;
    quick.shows(&format!("fila numero {lines} de muchas")).await;
    quick.write("echo fin\r").await;
    quick.until("se puede seguir usando", |screen| screen.text().lines().any(|line| line.trim() == "fin")).await;

    let mut waiting = 0;
    while let Ok(push) = slow.pushes.try_recv() { waiting += usize::from(push.push == TERMINAL); }
    assert!(waiting <= 5, "a la lenta solo le esperan unos pocos envíos: {waiting}");
    // Cuando despierta ve lo último, sin tener que dibujar todo lo que se perdió.
    slow.acks = true;
    let before = slow.fresh;
    slow.client.call(SeenTerminal { terminal: id.clone(), stream: 1, seen: u64::MAX }).await.unwrap();
    slow.until("se pone al día", |screen| screen.text().lines().any(|line| line.trim() == "fin")).await;
    assert!(slow.fresh > before && slow.size == (120, 28) && !slow.answers, "la usa la otra");

    // Escribir en una la pone a su tamaño; al irse, vuelve al de la que queda.
    slow.write("\r").await;
    slow.until("ahora la usa esta", |screen| screen.size == (100, 30)).await;
    quick.until("lo sabe la otra", |screen| screen.size == (100, 30) && !screen.answers).await;
    drop(slow);
    quick.until("vuelve a ser suya", |screen| screen.size == (120, 28)).await;
    quick.client.call(ResizeTerminal { terminal: id.clone(), cols: 64, rows: 1 }).await.unwrap();
    quick.until("lo que cabe", |screen| screen.size == (64, 2)).await;
    quick.client.call(UnfollowTerminal { terminal: id.clone(), stream: 1 }).await.unwrap();
}

fn size(file: &Path) -> u64 { std::fs::metadata(file).map_or(0, |found| found.len()) }

#[tokio::test]
async fn closing_it_ends_its_program_and_a_restart_brings_back_an_empty_one() {
    let home = Home::new();
    let (server, client) = home.start().await;
    let project = prepare(&home, &client).await;
    let [first, second] = [client.call(NewTerminal { project: project.clone() }).await.unwrap(), client.call(NewTerminal { project: project.clone() }).await.unwrap()];
    assert_eq!(listed(&client, &second).await.unwrap().title, "shell 2");
    client.call(MoveChat { chat: second.clone(), beside: first.clone(), after: false }).await.unwrap();
    client.call(ActOnChat { chat: second.clone(), member: None, action: json!({ "do": "title", "value": "pruebas" }) }).await.unwrap();

    let mut screen = Screen::open(&home, &first, (80, 24)).await;
    let file = home.folder.path().join("tienda").join("vivo.txt");
    screen.write(if cfg!(windows) { "for /L %i in (1,0,2) do @(echo vivo>>vivo.txt & ping -n 1 127.0.0.1 >nul)\r" } else { "while true; do echo vivo >> vivo.txt; sleep 0.05; done\r" }).await;
    let started = Instant::now();
    while size(&file) < 30 { assert!(started.elapsed() < PATIENCE, "{}", screen.text()); tokio::time::sleep(Duration::from_millis(50)).await; if let Ok(push) = screen.pushes.try_recv() { drop(push); } }
    client.call(CloseChat { chat: first.clone() }).await.unwrap();
    assert!(listed(&client, &first).await.is_none() && client.call(WriteTerminal { terminal: first.clone(), data: "x".into() }).await.is_err());
    tokio::time::sleep(Duration::from_secs(2)).await;
    let then = size(&file);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(size(&file), then, "nadie sigue escribiendo");

    let mut screen = Screen::open(&home, &second, (80, 24)).await;
    screen.write("echo antes-del-reinicio\r").await;
    screen.shows("antes-del-reinicio").await;
    client.call(Stop { wait: true }).await.unwrap();
    assert!(ended(server).await.success(), "una terminal abierta no retrasa el cierre");

    let (_server, client) = home.start().await;
    let back = listed(&client, &second).await.expect("vuelve en su sitio");
    assert_eq!((&*back.title, back.status), ("pruebas", SessionStatus::Idle));
    let mut screen = Screen::open(&home, &second, (80, 24)).await;
    screen.write("echo despues\r").await;
    screen.shows("despues").await;
    assert!(!screen.text().contains("antes-del-reinicio"), "es otro shell");

    client.call(RemoveProject { id: project }).await.unwrap();
    assert!(listed(&client, &second).await.is_none());
}

#[tokio::test]
async fn one_that_cannot_start_says_why_and_can_be_tried_again() {
    let home = Home::new();
    let (_server, client) = home.start().await;
    let project = prepare(&home, &client).await;
    let id = client.call(NewTerminal { project }).await.unwrap();
    let folder = home.folder.path().join("tienda");
    std::fs::remove_dir(&folder).unwrap();
    let mut screen = Screen::open(&home, &id, (80, 24)).await;
    screen.until("falla", |screen| matches!(&screen.state, TerminalState::Failed { error } if error.contains("no existe"))).await;
    let failed = listed_until(&client, &id, "sale con su motivo", |chat| chat.status == SessionStatus::Exited).await;
    assert!(failed.activity.unwrap().contains("no existe"));
    std::fs::create_dir(&folder).unwrap();
    client.call(RestartTerminal { terminal: id }).await.unwrap();
    screen.until("ya puede", |screen| screen.state == TerminalState::Running).await;
}
