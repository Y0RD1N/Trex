//! Las consultas sin chat: las conversaciones de una carpeta y el uso de la cuenta. Cada una cierra siempre su proceso.
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::time::Instant;

use super::usage::REPORT;
use crate::antigravity::{list_conversations, read_account_usage};
use crate::backend::AgentEvent;
use crate::chat::plan_usage::PlanUsage;
use crate::config::Conversation;
use crate::json::{parse, Fields};
use crate::launch::fake::{settle, FakeBackend};
use crate::session::Provider;

const CWD: &str = "C:/project";
const COMMAND: &str = "antigravity-acp";

fn backend() -> Arc<FakeBackend> {
    FakeBackend::new(|command, _| Ok(if command == "antigravity_runtime" { json!({ "installed": true, "command": "agy-acp", "flags": [], "env": {} }) } else { Value::Null }))
}
fn writes(backend: &FakeBackend) -> Vec<Value> { backend.args("agent_write").iter().filter_map(|args| parse(args.text("line"))).collect() }
fn asked(backend: &FakeBackend, method: &str) -> Vec<Value> { writes(backend).into_iter().filter(|line| line.text("method") == method).map(|line| line["params"].clone()).collect() }
fn update(session: &str, update: Value) -> Value { json!({ "method": "session/update", "params": { "sessionId": session, "update": update } }) }
fn commands() -> Value { update("probe", json!({ "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "usage" }] })) }
fn says(text: &str) -> Value { update("probe", json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } })) }

/// Contesta a la consulta con lo que diga `answer` a cada línea: `result` y `error` responden a esa petición y el resto se dice
/// tal cual. El reloj solo avanza cuando nadie tiene nada que hacer.
async fn serve<T>(backend: &Arc<FakeBackend>, query: impl std::future::Future<Output = T>, answer: impl Fn(&Value) -> Vec<Value>) -> T {
    let server = async {
        let mut read = 0;
        loop {
            settle().await;
            let lines = writes(backend);
            if read == lines.len() { tokio::time::sleep(Duration::from_millis(100)).await; }
            for line in &lines[read..] {
                for mut said in answer(line) {
                    said["jsonrpc"] = json!("2.0");
                    if said.get("method").is_none() { said["id"] = line["id"].clone(); }
                    backend.emit(AgentEvent::Line(said.to_string()));
                }
            }
            read = lines.len();
        }
    };
    tokio::select! { done = query => done, () = server => unreachable!() }
}

fn introduction(lists: bool) -> Vec<Value> {
    let sessions = if lists { json!({ "list": {} }) } else { json!({}) };
    vec![json!({ "result": { "protocolVersion": 1, "agentInfo": { "name": "antigravity-acp" }, "agentCapabilities": { "sessionCapabilities": sessions } } })]
}

/// Pide las conversaciones a un servidor que da esas páginas, una detrás de otra y vuelta a la primera.
async fn list(backend: &Arc<FakeBackend>, lists: bool, pages: &[Value]) -> Result<Vec<Conversation>, String> {
    let listed = list_conversations(backend.clone(), COMMAND, "C:/account", CWD);
    let found = serve(backend, listed, |line| match line.text("method") {
        "initialize" => introduction(lists),
        "session/list" => vec![json!({ "result": pages[(asked(backend, "session/list").len() - 1) % pages.len()] })],
        other => panic!("No debía pedir {other}"),
    }).await;
    assert_eq!((backend.count("agent_spawn"), backend.count("agent_kill")), (1, 1));
    found
}

#[tokio::test(start_paused = true)]
async fn conversations_come_from_every_page_newest_first_and_only_from_that_folder() {
    let backend = backend();
    let found = list(&backend, true, &[
        json!({ "nextCursor": "page-2", "sessions": [
            { "sessionId": "old", "cwd": "c:\\project\\", "title": "Antigua", "updatedAt": "2026-10-01T10:00:00Z" },
            { "sessionId": "elsewhere", "cwd": "C:/project/other", "title": "Otra carpeta" },
            { "sessionId": "", "cwd": CWD }, { "sessionId": "without-folder" }, "nada",
        ] }),
        json!({ "sessions": [
            { "sessionId": "old", "cwd": CWD, "title": "Repetida" },
            { "sessionId": "new", "cwd": CWD, "updatedAt": "2026-10-02T10:00:00Z" },
            { "sessionId": "undated", "cwd": CWD, "title": "Sin fecha", "updatedAt": "ayer" },
        ] }),
    ]).await.unwrap();
    assert_eq!(found.iter().map(|one| (one.id.as_str(), one.title.as_str())).collect::<Vec<_>>(),
        [("new", "Conversación de Antigravity"), ("old", "Antigua"), ("undated", "Sin fecha")]);
    assert!(found.iter().all(|one| one.provider == Provider::Antigravity && one.cwd == CWD));
    assert_eq!(found.iter().map(|one| one.updated_at).collect::<Vec<_>>(), [1_790_935_200_000.0, 1_790_848_800_000.0, 0.0]);
    assert_eq!(asked(&backend, "session/list"), [json!({ "cwd": CWD }), json!({ "cwd": CWD, "cursor": "page-2" })]);
    assert_eq!(backend.args("antigravity_runtime"), [json!({ "command": COMMAND, "configDir": "C:/account" })]);
}

#[tokio::test(start_paused = true)]
async fn a_list_that_cannot_be_trusted_is_an_error_and_never_a_short_list() {
    assert_eq!(list(&backend(), false, &[]).await.unwrap_err(), "Este componente no permite consultar conversaciones.");
    assert_eq!(list(&backend(), true, &[json!({ "sessions": {} })]).await.unwrap_err(), "Antigravity devolvió una lista de conversaciones no válida.");
    let looping = backend();
    assert_eq!(list(&looping, true, &[json!({ "sessions": [], "nextCursor": "again" })]).await.unwrap_err(), "Antigravity devolvió una paginación no válida.");
    assert_eq!(asked(&looping, "session/list").len(), 2);
}

/// Pide el uso a un servidor que contesta así a la conversación nueva y al mensaje.
async fn usage(backend: &Arc<FakeBackend>, opening: &[Value], report: &[Value]) -> Result<Option<PlanUsage>, String> {
    let read = serve(backend, read_account_usage(backend.clone(), COMMAND, "", CWD), |line| match line.text("method") {
        "initialize" => introduction(false),
        "session/new" => opening.to_vec(),
        "session/prompt" => report.to_vec(),
        other => panic!("No debía pedir {other}"),
    }).await;
    assert_eq!((backend.count("agent_spawn"), backend.count("agent_kill")), (1, 1));
    read
}
fn created() -> Value { json!({ "result": { "sessionId": "probe" } }) }
fn done() -> Value { json!({ "result": { "stopReason": "end_turn" } }) }

#[tokio::test(start_paused = true)]
async fn account_usage_only_runs_the_usage_command_announced_before_or_after_opening() {
    for opening in [[commands(), created()], [created(), commands()]] {
        let backend = backend();
        let plan = usage(&backend, &opening, &[says(&REPORT[..80]), says(&REPORT[80..]), done()]).await.unwrap().unwrap();
        assert_eq!(plan.windows.iter().map(|window| window.percent).collect::<Vec<_>>(), [5.0, 0.0]);
        assert_eq!(asked(&backend, "session/new"), [json!({ "cwd": CWD, "mcpServers": [] })]);
        assert_eq!(asked(&backend, "session/prompt"), [json!({ "sessionId": "probe", "prompt": [{ "type": "text", "text": "/usage" }] })]);
    }
}

#[tokio::test(start_paused = true)]
async fn without_the_usage_command_nothing_is_sent_after_waiting_five_seconds() {
    let (backend, began) = (backend(), Instant::now());
    let other = update("other", commands()["params"]["update"].clone());
    assert_eq!(usage(&backend, &[created(), other], &[]).await, Ok(None));
    assert!((Duration::from_secs(5)..Duration::from_secs(6)).contains(&began.elapsed()));
    assert!(asked(&backend, "session/prompt").is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_usage_command_that_fails_or_never_answers_is_an_error() {
    let refused = json!({ "error": { "code": -32603, "message": "Quota service unavailable" } });
    assert_eq!(usage(&backend(), &[commands(), created()], &[refused]).await.unwrap_err(), "Quota service unavailable");
    assert!(usage(&backend(), &[commands(), created()], &[says("Hola"), done()]).await.unwrap_err().contains("formato"));
    assert_eq!(usage(&backend(), &[json!({ "result": {} })], &[]).await.unwrap_err(), "Antigravity no identificó la sesión de consulta.");
    let began = Instant::now();
    assert_eq!(usage(&backend(), &[commands(), created()], &[]).await.unwrap_err(), "Antigravity no respondió a session/prompt.");
    assert!((Duration::from_secs(30)..Duration::from_secs(31)).contains(&began.elapsed()));
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_query_closes_its_process() {
    let backend = backend();
    let query = serve(&backend, list_conversations(backend.clone(), COMMAND, "", CWD), |_| Vec::new());
    assert!(tokio::time::timeout(Duration::from_secs(1), query).await.is_err());
    settle().await;
    assert_eq!((backend.count("agent_spawn"), backend.count("agent_kill")), (1, 1));
}
