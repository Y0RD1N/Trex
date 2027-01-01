//! Lo que comparten las pruebas del servidor entero: una casa de prueba, el servidor en marcha y un móvil. Los
//! asistentes son el simulado de `examples/asistente.rs`: no hay cuenta ni conexión.
#![allow(dead_code)] // Cada prueba usa una parte.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use trex_protocol::client::Client;
use trex_protocol::{ConfigureRemote, GetRemote, RemoteSettings, StartPairing};

/// Más de lo que tarda cualquier paso en un equipo cargado.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// Una casa de prueba: los datos del servidor, un proyecto y las cuentas simuladas.
pub struct Home { pub folder: tempfile::TempDir, pub port: u16 }

pub struct Server { pub process: Child }

impl Drop for Server { fn drop(&mut self) { let _ = self.process.kill(); let _ = self.process.wait(); } }

pub fn assistant() -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_trex-server")).with_file_name("examples").join(format!("asistente{}", std::env::consts::EXE_SUFFIX));
    assert!(path.is_file(), "falta el asistente simulado: cargo build -p trex-server --example asistente");
    path
}

/// Pone en marcha `program` y espera a que conteste el servidor de esa carpeta.
pub async fn launch(mut program: Command, home: &Path) -> (Server, Client) {
    let process = program.stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
    let mut server = Server { process };
    let (started, log) = (Instant::now(), || std::fs::read_to_string(home.join("server.log")).unwrap_or_default());
    loop {
        if let Ok(client) = Client::connect(home).await { return (server, client); }
        assert!(server.process.try_wait().unwrap().is_none(), "el servidor se cerró al arrancar: {}", log());
        assert!(started.elapsed() < PATIENCE, "el servidor no contesta: {}", log());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

impl Home {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["datos", "tienda", "claude", "codex"] { std::fs::create_dir(folder.path().join(name)).unwrap(); }
        let profile = |provider: &str, name: &str| json!({ "id": format!("{provider}-default"), "name": name, "provider": provider, "command": assistant(),
            "args": "", "shell": "", "launchMode": "arg", "configDir": folder.path().join(provider) });
        let config = json!({ "version": 1, "projects": [], "settings": { "profiles": [profile("claude", "Claude Code"), profile("codex", "Codex")],
            "defaultProfileId": "claude-default", "integrations": { "github": false, "blender": false, "hyperframes": false } }, "ui": { "lastTabs": [] } });
        std::fs::write(folder.path().join("datos/config.json"), config.to_string()).unwrap();
        // Un puerto que estaba libre hace un momento.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        Self { folder, port }
    }

    pub fn data(&self) -> PathBuf { self.folder.path().join("datos") }

    pub async fn start(&self) -> (Server, Client) { self.start_with(Command::new(env!("CARGO_BIN_EXE_trex-server"))).await }

    pub async fn start_with(&self, mut program: Command) -> (Server, Client) {
        program.args(["run", "--data-dir"]).arg(self.data());
        launch(program, &self.data()).await
    }

    pub fn log(&self) -> String { std::fs::read_to_string(self.data().join("server.log")).unwrap_or_default() }

    /// Activa las conexiones y vincula un móvil. Devuelve su clave.
    pub async fn pair(&self, client: &Client) -> String {
        let settings = RemoteSettings { enabled: true, address: "127.0.0.1".into(), port: self.port, tailscale_serve: false };
        client.call(ConfigureRemote { settings }).await.unwrap();
        self.listening(client).await;
        let pairing = client.call(StartPairing {}).await.unwrap();
        assert!(pairing.url.ends_with(&format!(":{}/#pair={}", self.port, pairing.code)), "{}", pairing.url);
        let body = json!({ "code": pairing.code, "name": "iPhone de prueba" }).to_string();
        let answer = self.http(&format!("POST /api/pair HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.port, body.len())).await;
        let answer: Value = serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap();
        answer["token"].as_str().unwrap_or_else(|| panic!("no se vinculó: {answer}")).into()
    }

    pub async fn listening(&self, client: &Client) {
        let started = Instant::now();
        loop {
            let remote = client.call(GetRemote {}).await.unwrap();
            if remote.running { return; }
            assert!(started.elapsed() < PATIENCE, "las conexiones no se abren: {remote:?}. {}", self.log());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub async fn http(&self, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    }
}

/// Lo que hace la app del móvil: guarda lo último que le mandaron y pide cosas.
pub struct Phone { pub socket: WebSocketStream<TcpStream>, requests: u64, pub ready: Value, pub sessions: Value, pub catalog: Value, pub detail: Value }

impl Phone {
    pub async fn connect(port: u16, token: &str) -> Self {
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (socket, _) = tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}/api/ws"), stream).await.unwrap();
        let mut phone = Self { socket, requests: 0, ready: Value::Null, sessions: Value::Null, catalog: Value::Null, detail: Value::Null };
        phone.send(json!({ "type": "hello", "token": token })).await;
        phone
    }

    pub async fn send(&mut self, message: Value) { self.socket.send(Message::text(message.to_string())).await.unwrap(); }

    pub async fn read(&mut self, waiting_for: &str) -> Value {
        // Para todo el bucle: el servidor también manda señales de vida, y no cuentan como respuesta.
        let limit = tokio::time::Instant::now() + PATIENCE;
        loop {
            let message = tokio::time::timeout_at(limit, self.socket.next()).await
                .unwrap_or_else(|_| panic!("no llega: {waiting_for}. Lista: {}. Detalle: {}", self.sessions, self.detail))
                .unwrap_or_else(|| panic!("se cortó la conexión esperando: {waiting_for}")).unwrap();
            let Message::Text(text) = message else { continue };
            let message: Value = serde_json::from_str(&text).unwrap();
            match message["type"].as_str().unwrap_or_default() {
                "ready" => self.ready = message.clone(),
                "sessions" => self.sessions = message["sessions"].clone(),
                "catalog" => self.catalog = message["catalog"].clone(),
                "detail" => self.detail = message["detail"].clone(),
                "denied" => panic!("el servidor no reconoce el móvil: {message}"),
                _ => {}
            }
            return message;
        }
    }

    pub async fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let started = Instant::now();
        while !ready(self) {
            assert!(started.elapsed() < PATIENCE, "no pasó: {what}. Lista: {}. Detalle: {}", self.sessions, self.detail);
            self.read(what).await;
        }
    }

    pub async fn ask(&mut self, mut message: Value) -> Result<Value, String> {
        self.requests += 1;
        message["req"] = json!(self.requests);
        self.send(message.clone()).await;
        loop {
            let answer = self.read(&format!("respuesta a {message}")).await;
            if answer["type"] != "result" || answer["req"] != self.requests { continue; }
            return if answer["ok"] == true { Ok(answer["data"].clone()) } else { Err(answer["error"].as_str().unwrap_or_default().into()) };
        }
    }

    pub async fn request(&mut self, action: Value) -> Result<Value, String> { self.ask(json!({ "type": "request", "action": action })).await }

    pub async fn command(&mut self, session: &str, action: Value) -> Result<Value, String> {
        self.ask(json!({ "type": "command", "session": session, "action": action })).await
    }

    pub async fn watch(&mut self, session: &str) {
        self.detail = Value::Null;
        self.send(json!({ "type": "watch", "session": session })).await;
        let id = session.to_string();
        self.until("el detalle del chat", |phone| phone.detail["id"] == *id).await;
    }

    pub fn session(&self, id: &str) -> Option<&Value> { self.sessions.as_array()?.iter().find(|session| session["id"] == *id) }

    pub fn texts(&self, kind: &str) -> Vec<String> {
        self.detail["items"].as_array().into_iter().flatten().filter(|item| item["kind"] == *kind).filter_map(|item| item["text"].as_str().map(Into::into)).collect()
    }

    pub async fn open(&mut self, project: &str, profile: &str, text: &str) -> String {
        let answer = self.request(json!({ "kind": "open", "project": project, "profile": profile, "text": text })).await.unwrap();
        assert_eq!(answer["warning"], Value::Null, "{answer}");
        answer["session"].as_str().unwrap().into()
    }
}

pub async fn ended(mut server: Server) -> ExitStatus {
    let started = Instant::now();
    loop {
        if let Some(status) = server.process.try_wait().unwrap() { return status; }
        assert!(started.elapsed() < PATIENCE, "el servidor no termina");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
