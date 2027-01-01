//! La conexión: a quién pertenece cada línea, qué pasa cuando no se puede escribir y que nunca quede un proceso suelto. De
//! `scripts/antigravity-chat.test.mjs`, y de `antigravity-official.test.mjs` con un servidor simulado.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::antigravity::connection::{Connection, Handler, Incoming, Problem};
use crate::backend::AgentEvent;
use crate::json::{parse, Fields};
use crate::launch::fake::{ready, settle, FakeBackend};
use crate::launch::lock;

/// Lo que llegó sin que nadie lo preguntara.
type Heard = Arc<Mutex<Vec<String>>>;
type Opening = JoinHandle<Result<(), Problem>>;

fn backend() -> Arc<FakeBackend> { failing("") }

/// Un equipo en el que las líneas de ese método no se pueden escribir.
fn failing(method: &'static str) -> Arc<FakeBackend> {
    FakeBackend::new(move |command, args| match command {
        "antigravity_runtime" => Ok(runtime(args)),
        "agent_write" if !method.is_empty() && args.text("line").contains(method) => Err("pipe failed".into()),
        _ => Ok(Value::Null),
    })
}

fn runtime(args: &Value) -> Value { json!({ "installed": true, "command": "agy-acp", "flags": [], "env": { "GEMINI_HOME": args["configDir"] } }) }

fn open(backend: &Arc<FakeBackend>, account: &'static str) -> (Arc<Connection>, Heard, Opening) {
    let (connection, heard) = (Connection::new(backend.clone()), Heard::default());
    let (opening, hears) = (connection.clone(), heard.clone());
    let handler: Handler = Box::new(move |incoming| lock(&hears).push(match incoming {
        Incoming::Notification { method, .. } => format!("notice {method}"),
        Incoming::Request { id, method, .. } => format!("request {id} {method}"),
        Incoming::Stderr(line) => format!("stderr {line}"),
        Incoming::Exit(code) => format!("exit {code:?}"),
    }));
    let opened = tokio::spawn(async move { opening.open("antigravity-acp", account, "C:/project", true, handler).await });
    (connection, heard, opened)
}

fn say(backend: &FakeBackend, line: Value) { backend.emit(AgentEvent::Line(line.to_string())); }
fn introduction() -> Value { json!({ "protocolVersion": 1, "agentInfo": { "name": "antigravity-acp" }, "agentCapabilities": { "promptCapabilities": { "image": true } } }) }
fn writes(backend: &FakeBackend) -> Vec<Value> { backend.args("agent_write").iter().filter_map(|args| parse(args.text("line"))).collect() }

/// Una conexión ya presentada: la siguiente petición es la 2.
async fn connected(backend: &Arc<FakeBackend>, account: &'static str) -> (Arc<Connection>, Heard) {
    let (connection, heard, opened) = open(backend, account);
    settle().await;
    say(backend, json!({ "jsonrpc": "2.0", "id": 1, "result": introduction() }));
    opened.await.unwrap().unwrap();
    (connection, heard)
}

#[tokio::test]
async fn concurrent_requests_server_requests_and_notifications_are_told_apart() {
    let backend = backend();
    let (connection, heard) = connected(&backend, "").await;
    let server = async {
        settle().await;
        say(&backend, json!({ "jsonrpc": "2.0", "id": 3, "result": { "two": true } }));
        say(&backend, json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s" } }));
        say(&backend, json!({ "jsonrpc": "2.0", "id": "permission", "method": "session/request_permission", "params": {} }));
        say(&backend, json!({ "jsonrpc": "2.0", "id": 2, "result": { "one": true } }));
    };
    let (first, second, ()) = tokio::join!(connection.call("one", json!({})), connection.call("two", json!({})), server);
    assert!(first.unwrap().flag("one") && second.unwrap().flag("two"));
    assert_eq!(*lock(&heard), ["notice session/update", "request \"permission\" session/request_permission"]);
    assert_eq!(writes(&backend).iter().map(|line| line.text("method")).collect::<Vec<_>>(), ["initialize", "one", "two"]);
}

#[tokio::test]
async fn a_failed_write_and_a_closed_connection_leave_nothing_waiting() {
    let backend = failing("session/prompt");
    let (connection, _) = connected(&backend, "").await;
    let (reply, written) = connection.issue("session/prompt", json!({}), None);
    assert_eq!(written.await.unwrap_err(), Problem::Unwritten("pipe failed".into()));
    assert_eq!(reply.wait().await.result.unwrap_err().to_string(), "pipe failed");
    connection.close().await;
    let late = connection.call("after-close", json!({})).await.unwrap_err();
    assert_eq!(late.to_string(), "La conexión con Antigravity está cerrada.");
    assert!(connection.notify("session/cancel", json!({})).await.is_err() && connection.reply(&json!(1), json!({})).await.is_err());
    assert_eq!((writes(&backend).len(), backend.count("agent_kill")), (2, 1), "cerrada no se escribe ni se cierra otra vez");
}

#[tokio::test]
async fn server_errors_keep_their_code_and_closing_fails_what_was_waiting() {
    let backend = backend();
    let (connection, _) = connected(&backend, "").await;
    let refused = async {
        settle().await;
        say(&backend, json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32000, "message": "Authentication required", "data": { "setup": true } } }));
    };
    let (answer, ()) = tokio::join!(connection.call("session/new", json!({})), refused);
    let problem = answer.unwrap_err();
    assert!(problem.needs_login());
    assert_eq!(problem, Problem::Rejected { message: "Authentication required".into(), code: -32000 });
    let (reply, _) = connection.issue("session/prompt", json!({}), None);
    drop(connection.close());
    assert_eq!(reply.wait().await.result.unwrap_err().to_string(), "La sesión de Antigravity se cerró.");
}

#[tokio::test(start_paused = true)]
async fn a_request_without_an_answer_gives_up_and_its_late_answer_is_ignored() {
    let backend = backend();
    let (connection, heard) = connected(&backend, "").await;
    let asked = tokio::time::Instant::now();
    assert_eq!(connection.call("session/new", json!({})).await.unwrap_err().to_string(), "Antigravity no respondió a session/new.");
    assert_eq!(asked.elapsed(), Duration::from_secs(60));
    say(&backend, json!({ "jsonrpc": "2.0", "id": 2, "result": {} }));
    backend.emit(AgentEvent::Stderr("sigue vivo".into()));
    settle().await;
    assert_eq!(*lock(&heard), ["stderr sigue vivo"]);
}

#[tokio::test]
async fn two_accounts_negotiate_apart_without_signing_in_or_sending_messages() {
    let backend = backend();
    let mut connections = Vec::new();
    for account in ["C:/one", "C:/two"] {
        let (connection, _) = connected(&backend, account).await;
        assert!(connection.capabilities()["promptCapabilities"].flag("image"));
        let created = async {
            settle().await;
            say(&backend, json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": account } }));
        };
        let (created, ()) = tokio::join!(connection.call("session/new", json!({ "cwd": "C:/project", "mcpServers": [] })), created);
        assert_eq!(created.unwrap().text("sessionId"), account);
        connections.push(connection);
    }
    assert_eq!(writes(&backend).iter().map(|line| line.text("method")).collect::<Vec<_>>(), ["initialize", "session/new", "initialize", "session/new"]);
    let spawned = backend.args("agent_spawn");
    assert_eq!(spawned.iter().map(|request| request["env"].text("GEMINI_HOME")).collect::<Vec<_>>(), ["C:/one", "C:/two"]);
    let ids: Vec<&str> = spawned.iter().map(|request| request.text("id")).collect();
    assert!(ids[0] != ids[1] && ids.iter().all(|id| id.starts_with("trex-acp-")));
    connections[0].close().await;
    assert_eq!(backend.args("agent_kill"), [json!({ "id": ids[0] })], "cerrar una no toca la otra");
}

#[tokio::test]
async fn an_older_server_that_refuses_subagents_is_asked_again_without_them() {
    let backend = backend();
    let (_connection, _, opened) = open(&backend, "");
    settle().await;
    say(&backend, json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32602, "message": "Invalid params" } }));
    settle().await;
    say(&backend, json!({ "jsonrpc": "2.0", "id": 2, "result": introduction() }));
    opened.await.unwrap().unwrap();
    let offered: Vec<bool> = writes(&backend).iter().map(|line| line["params"]["clientCapabilities"].get("subagents").is_some()).collect();
    assert_eq!((offered, backend.count("agent_spawn")), (vec![true, false], 1));
}

#[tokio::test]
async fn a_start_that_fails_leaves_no_process_behind() {
    let backend = backend();
    let (_connection, _, opened) = open(&backend, "");
    settle().await;
    say(&backend, json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": 1, "agentInfo": { "name": "otro" } } }));
    assert!(opened.await.unwrap().unwrap_err().to_string().contains("servidor ACP oficial"));
    assert_eq!((backend.count("agent_spawn"), backend.count("agent_kill")), (1, 1));

    let missing = FakeBackend::new(|_, _| Ok(json!({ "installed": false, "command": "" })));
    assert!(open(&missing, "").2.await.unwrap().unwrap_err().to_string().contains("componente ACP oficial"));
    assert_eq!((missing.count("agent_spawn"), missing.count("agent_kill")), (0, 0));
}

#[tokio::test]
async fn closing_before_the_process_exists_kills_it_once_it_does() {
    let (exists, waits) = oneshot::channel::<()>();
    let waits = Mutex::new(Some(waits));
    let backend = FakeBackend::slow(move |command, args| match command {
        "antigravity_runtime" => ready(Ok(runtime(&args))),
        "agent_spawn" => {
            let waits = lock(&waits).take();
            Box::pin(async move {
                if let Some(waits) = waits { let _ = waits.await; }
                Ok(Value::Null)
            })
        }
        _ => ready(Ok(Value::Null)),
    });
    let (connection, _, opened) = open(&backend, "");
    settle().await;
    drop(connection.close());
    // Quien lo pidió deja de esperar, y aun así el proceso que nazca tarde se cierra.
    opened.abort();
    settle().await;
    exists.send(()).unwrap();
    settle().await;
    let calls: Vec<String> = backend.calls().into_iter().map(|(command, _)| command).collect();
    assert_eq!(calls, ["antigravity_runtime", "agent_spawn", "agent_kill", "agent_kill"]);
}

#[tokio::test]
async fn the_end_of_the_process_is_told_once_and_nothing_is_heard_after_it() {
    let backend = backend();
    let (connection, heard) = connected(&backend, "").await;
    let (reply, _) = connection.issue("session/prompt", json!({}), None);
    backend.emit(AgentEvent::Exit(Some(3)));
    say(&backend, json!({ "jsonrpc": "2.0", "method": "session/update", "params": {} }));
    assert_eq!(reply.wait().await.result.unwrap_err().to_string(), "La sesión de Antigravity se cerró.");
    settle().await;
    assert_eq!(*lock(&heard), ["exit Some(3)"]);
}
