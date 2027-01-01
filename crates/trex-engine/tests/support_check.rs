//! El arnés que compara los dos motores, probado con casos pequeños escritos a mano.
mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;
use trex_engine::backend::BoxFuture;
use trex_engine::chat::subagents::{NativeChild, NativeSubagents};
use trex_engine::chat::terminals::{AgentTerminals, TerminalSnapshot};
use trex_engine::chat::{BaseAction, ChatState, QuestionChoice, Tone};
use trex_engine::process::AgentProcess;
use trex_engine::queue::ChatQueue;
use trex_engine::session::{Delivery, Outgoing};
use trex_engine::{AgentEvent, Backend, ChatSession, Provider, SessionEvent, SessionOptions};

use support::compare::{Call, Comparison};
use support::{apply_changes, events, run_case, Case};

const FIRST: &str = "trex-mkf7y5ca-1";
const SECOND: &str = "trex-mkf7y5ca-2";
const UUID: &str = "00000000-0000-4000-8000-000000000001";
const OTHER: &str = "00000000-0000-4000-8000-000000000002";

fn differs(expected: Value, actual: Value) -> Option<String> {
    Comparison::default().values("estado", &expected, &actual, false).err().map(|difference| difference.path)
}
fn call(name: &str, args: Value) -> Call { (name.into(), args) }
fn calls_differ(expected: &[Call], actual: &[Call]) -> Option<String> {
    Comparison::default().calls(expected, actual).err().map(|difference| difference.to_string())
}

#[test]
fn a_missing_field_is_null_and_whole_numbers_match_with_decimals() {
    assert_eq!(differs(json!({ "a": null, "b": 3, "c": { "x": 1, "y": 2 } }), json!({ "c": { "y": 2, "x": 1 }, "b": 3.0 })), None);
    assert_eq!(differs(json!({ "b": 3 }), json!({ "b": 3, "nuevo": 1 })).as_deref(), Some("estado.nuevo"));
    assert_eq!(differs(json!({ "b": false }), json!({})).as_deref(), Some("estado.b"), "falso no es ausente");
    assert_eq!(differs(json!({ "l": [1, 2] }), json!({ "l": [1] })).as_deref(), Some("estado.l[1]"));
    assert_eq!(differs(json!({ "l": [{ "t": "a" }] }), json!({ "l": [{ "t": "b" }] })).as_deref(), Some("estado.l[0].t"));
}

#[test]
fn generated_ids_are_paired_and_the_rest_of_the_text_is_exact() {
    let ids = |first: &str, second: &str| json!({ "id": first, "ids": [first, second], "text": format!("cancel:{first}"), "json": format!("exit:[\"{second}\"]") });
    assert_eq!(differs(ids(UUID, FIRST), ids(FIRST, OTHER)), None);
    assert_eq!(differs(json!([UUID, UUID]), json!([UUID, OTHER])).as_deref(), Some("estado[1]"), "el mismo id tiene que seguir siendo el mismo");
    assert_eq!(differs(json!([UUID, OTHER]), json!([UUID, UUID])).as_deref(), Some("estado[1]"), "dos ids distintos no pueden juntarse");
    assert_eq!(differs(json!(format!("a {UUID}")), json!(format!("b {UUID}"))).as_deref(), Some("estado"));
    assert_eq!(differs(json!("5f2c7a10-3b7e-4c1d-9a55-0c8f6f2d1e01"), json!("5f2c7a10-3b7e-4c1d-9a55-0c8f6f2d1e02")).as_deref(), Some("estado"), "los del asistente no se tocan");
    assert_eq!(differs(json!("Se restablece a las 14:30."), json!("Se restablece a las 9:30.")), None, "la hora depende de la zona del equipo");
    let guide = |path: &str| json!(format!("Adjunta. Use [CV.pdf]({path}) Y más."));
    assert_eq!(differs(guide("</home/me/My Files/CV.pdf>)."), guide("<C:/My Files/CV.pdf>), never /C:/ or /c/.")), None, "el ejemplo cambia con el sistema");
    assert!(differs(guide("</home/me/My Files/CV.pdf>)."), guide("<C:/Otra/CV.pdf>).")).is_some());
}

#[test]
fn writes_keep_their_order_and_other_commands_do_not() {
    let write = |line: &str| call("agent_write", json!({ "id": "chat-1-c1", "line": line }));
    let (queue, memory) = (call("message_queue_list", json!({ "queueId": "chat-1" })), call("memory_session", json!({ "project": "/srv" })));
    assert_eq!(calls_differ(&[queue.clone(), write("a"), memory.clone(), write("b")], &[memory.clone(), write("a"), write("b"), queue.clone()]), None);
    let error = calls_differ(&[write("a"), write("b")], &[write("b"), write("a")]).unwrap();
    assert!(error.contains("llamada 1 al proceso: agent_write.line") && error.contains("esperado: \"a\""), "{error}");
    assert!(calls_differ(&[write("a")], &[write("a"), write("b")]).unwrap().contains("esperado: nada"));
    assert!(calls_differ(std::slice::from_ref(&queue), &[]).unwrap().contains("no se pidió"));
    assert!(calls_differ(&[], std::slice::from_ref(&memory)).unwrap().contains("memory_session"));
    let list = |queue: &str| call("message_queue_list", json!({ "queueId": queue }));
    assert_eq!(calls_differ(&[list("a"), list("b")], &[list("b"), list("a")]), None, "dos veces el mismo comando, en cualquier orden");
}

#[test]
fn only_a_process_already_closed_may_be_closed_again() {
    let (kill, write) = (|id: &str| call("agent_kill", json!({ "id": id })), call("agent_write", json!({ "id": "c2", "line": "a" })));
    assert_eq!(calls_differ(&[kill("c1"), write.clone()], &[kill("c1"), kill("c1"), write.clone()]), None);
    let mut comparison = Comparison::default();
    comparison.calls(&[kill("c1")], &[kill("c1")]).unwrap();
    comparison.calls(&[], &[kill("c1")]).expect("también en un paso posterior");
    comparison.calls(&[kill("c1")], &[kill("c1")]).expect("si la ventana también repite, cuenta como la suya");
    assert!(comparison.calls(&[kill("c1")], &[]).is_err(), "y si falta, se nota");
    assert!(comparison.calls(&[], &[kill("c2")]).is_err());
    assert!(calls_differ(&[write.clone()], &[kill("c1"), write.clone()]).is_some(), "el primer cierre nunca sobra");
    assert!(calls_differ(&[write.clone()], &[write.clone(), write]).is_some(), "ni se repite otra cosa");
}

#[test]
fn json_for_the_assistant_is_compared_as_json_with_its_keys_in_order() {
    let write = |line: String| [call("agent_write", json!({ "id": "p", "line": line }))];
    let line = |id: &str| format!(r#"{{"id":"{id}","n":3,"params":{{"a":1,"b":null}}}}"#);
    assert_eq!(calls_differ(&write(line(FIRST)), &write(format!(r#"{{ "id": "{UUID}", "n": 3.0, "params": {{ "a": 1 }} }}"#))), None);
    let error = calls_differ(&write(line(FIRST)), &write(format!(r#"{{"n":3,"id":"{UUID}","params":{{"a":1}}}}"#))).unwrap();
    assert!(error.contains("orden de las claves") && error.contains("esperado: id, n, params"), "{error}");
    let error = calls_differ(&write(line(FIRST)), &write(format!(r#"{{"id":"{UUID}","n":3,"params":{{"a":2}}}}"#))).unwrap();
    assert!(error.contains("agent_write.line.params.a"), "{error}");
    assert_eq!(differs(json!(r#"{"a":1}"#), json!(r#"{ "a": 1 }"#)).as_deref(), Some("estado"), "lo que lee la persona es exacto");
}

#[test]
fn long_texts_show_where_they_stop_matching() {
    let text = |end: &str| json!(format!("{}{end}", "a".repeat(3000)));
    let error = Comparison::default().values("texto", &text("uno"), &text("dos"), false).unwrap_err();
    assert!(error.expected.ends_with("uno\"") && error.actual.ends_with("dos\"") && error.expected.len() < 100, "{error}");
}

/// Sesión de juguete: saluda al arrancar, repite lo que lee y cambia de modo segundo y medio después de pedírselo.
struct Echo {
    backend: Arc<dyn Backend>,
    process: Arc<AgentProcess>,
    queue: Arc<ChatQueue>,
    options: Mutex<SessionOptions>,
    state: Mutex<ChatState>,
    changes: watch::Sender<u64>,
    events: UnboundedSender<SessionEvent>,
}

impl Echo {
    fn open(backend: Arc<dyn Backend>, options: SessionOptions) -> Arc<dyn ChatSession> {
        let (process, queue) = (AgentProcess::new(backend.clone(), &options.session_id), ChatQueue::new(backend.clone(), &options.session_id));
        let state = Mutex::new(ChatState::new(options.mode.as_deref(), None, None, None));
        Arc::new(Self { backend, process, queue, options: Mutex::new(options), state, changes: watch::channel(0).0, events: events() })
    }
    fn apply(&self, action: BaseAction) {
        self.state.lock().unwrap().apply(action);
        self.changes.send_modify(|version| *version += 1);
    }
    fn read(&self, event: AgentEvent) {
        let line: Value = match event {
            AgentEvent::Line(line) => serde_json::from_str(&line).unwrap_or_default(),
            AgentEvent::Stderr(line) => return self.apply(BaseAction::Stderr(line)),
            AgentEvent::Exit(code) => {
                let _ = self.events.send(SessionEvent::Exited(code));
                return self.apply(BaseAction::Exit(code));
            }
        };
        if let Some(model) = line["response"]["response"]["model"].as_str() { self.apply(BaseAction::Model(model.into())); }
        if let Some(text) = line["text"].as_str() { self.notice(Tone::Info, text); }
    }
    async fn write(&self, line: Value) { let _ = self.process.write("chat-1-c1", line.to_string()).await; }
}

impl ChatSession for Echo {
    fn provider(&self) -> Provider { Provider::Claude }
    fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(&self.state.lock().unwrap()); }
    fn changes(&self) -> watch::Receiver<u64> { self.changes.subscribe() }
    fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }
    fn terminals(&self) -> Option<Arc<AgentTerminals>> { Some(self.process.terminals().clone()) }
    fn subagents(&self) -> Option<Arc<NativeSubagents>> { Some(NativeSubagents::new(self.backend.clone())) }
    fn configure(&self, change: &mut dyn FnMut(&mut SessionOptions)) { change(&mut self.options.lock().unwrap()); }
    fn show(self: Arc<Self>) { tokio::spawn(self.start()); }
    fn start(self: Arc<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            let reader = Arc::downgrade(&self);
            let handler = Arc::new(move |event, _: &str| { if let Some(echo) = reader.upgrade() { echo.read(event); } });
            let cwd = self.options.lock().unwrap().cwd.clone();
            match self.process.spawn(json!({ "cwd": cwd, "flags": ["--session-id", self.backend.uuid()] }), handler).await {
                Ok(_) => { let _ = self.events.send(SessionEvent::Running); self.apply(BaseAction::Spawned) }
                Err(error) => return self.apply(BaseAction::SpawnFailed { message: error.to_string() }),
            }
            self.write(json!({ "type": "control_request", "request_id": self.backend.uuid(), "request": { "subtype": "initialize" } })).await;
        })
    }
    fn send(self: Arc<Self>, message: Outgoing) -> BoxFuture<bool> {
        Box::pin(async move {
            let id = self.backend.uuid();
            self.apply(BaseAction::Send { id: id.clone(), text: message.text.clone(), previews: message.previews, now: self.backend.now() });
            self.write(json!({ "type": "user", "text": message.text, "uuid": id })).await;
            true
        })
    }
    fn steer(self: Arc<Self>, _: Outgoing) -> BoxFuture<Delivery> { Box::pin(async { Delivery::Defer }) }
    fn edit(self: Arc<Self>, id: String, _: Outgoing) -> BoxFuture<Result<(), String>> { Box::pin(async move { Err(format!("No existe {id}.")) }) }
    fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { Box::pin(async { true }) }
    fn reset(self: Arc<Self>) { self.apply(BaseAction::Reset); }
    fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
    fn notice(&self, tone: Tone, text: &str) { self.apply(BaseAction::Notice { id: format!("trex-{}", self.backend.uuid()), tone, text: text.into() }); }
    fn interrupt(self: Arc<Self>) {}
    fn answer(self: Arc<Self>, _: &str, _: bool, _: bool, _: Option<Vec<QuestionChoice>>) {}
    fn set_mode(self: Arc<Self>, mode: &str) {
        let mode = mode.to_string();
        tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(1500)).await; self.apply(BaseAction::Mode(mode)); });
    }
    fn set_model(self: Arc<Self>, _: &str) {}
    fn set_effort(self: Arc<Self>, _: &str) {}
    fn set_fast(self: Arc<Self>, _: bool) {}
    fn close(self: Arc<Self>) { self.process.close(); }
}

/// Lo que haría la sesión de juguete, escrito a mano con los identificadores del motor de TypeScript.
fn echo_case() -> Case {
    let write = |line: Value| json!(["agent_write", { "id": "chat-1-c1", "line": line.to_string() }]);
    let notice = |id: &str, text: &str| json!({ "kind": "notice", "id": id, "tone": "info", "text": text });
    let terminals = |status: &str| json!({ "status": status, "entries": [], "error": null });
    let mut initial = serde_json::to_value(ChatState::new(None, None, None, None)).unwrap();
    apply_changes(&mut initial, &json!({ "process": "ready", "modelChoice": "de prueba" }));
    let user = json!({ "kind": "user", "id": OTHER, "text": "hola", "images": 0, "previews": [] });
    let spec = json!({
        "name": "eco", "options": { "sessionId": "chat-1", "cwd": "/srv" },
        "backend": { "agent_spawn": { "result": null, "delay": 200 }, "agent_write": [{ "result": null }], "agent_kill": [{ "result": null }] },
        "assistant": { "initialize": { "result": { "model": "de prueba" } } },
        "steps": [
            { "show": true }, { "advance": 300 }, { "do": "send", "text": "hola" }, { "line": { "text": "Leí ${message:last} en ${session}" } },
            { "do": "setMode", "mode": "plan" }, { "advance": 1480 }, { "advance": 10 }, { "do": "edit", "item": "x", "text": "" },
            { "reply": "initialize", "result": { "model": "otro" } }, { "stderr": "aviso" }, { "exit": 1 }, { "line": { "text": "tarde" } },
            { "do": "close" }, { "do": "notice", "tone": "info", "text": "Ya no se ve." }
        ],
        "expected": [
            { "calls": [["agent_spawn", { "id": "chat-1-c1", "cwd": "/srv", "flags": ["--session-id", UUID] }]], "state": ChatState::new(None, None, None, None), "terminals": terminals("loading") },
            { "calls": [write(json!({ "type": "control_request", "request_id": FIRST, "request": { "subtype": "initialize" } }))], "events": ["running"], "state": initial },
            { "calls": [write(json!({ "type": "user", "text": "hola", "uuid": OTHER }))], "results": [["send", { "ok": true }]],
              "state": { "items": [user], "pendingTurns": 1, "pendingMessageIds": [OTHER], "turnItemStart": 1, "turnStartedAt": 1000330 } },
            { "state": { "items": { "keep": 1, "then": [notice(SECOND, &format!("Leí {OTHER} en {UUID}"))] } } },
            {}, {}, { "state": { "permissionMode": "plan", "modeChoice": "plan" } },
            { "results": [["edit", { "error": "No existe x." }]] },
            { "state": { "modelChoice": "otro" } },
            { "state": { "stderr": ["aviso"] } },
            { "events": [{ "exited": 1 }], "terminals": terminals("disconnected"), "state": { "process": "exited", "exitCode": 1, "pendingTurns": 0, "pendingMessageIds": [], "turnItemStart": null, "turnStartedAt": null,
              "lastCompletion": { "id": format!("exit:[\"{OTHER}\"]"), "status": "failed", "messageIds": [OTHER], "itemIds": [] } } },
            {}, { "calls": [["agent_kill", { "id": "chat-1-c1" }]] }, {}
        ]
    });
    Case::new(Provider::Claude, spec, &json!({ "clock": { "start": 1000000, "step": 10 } }))
}

#[test]
fn a_script_plays_with_its_own_clock_and_assistant() {
    run_case(&echo_case(), &Echo::open).unwrap_or_else(|error| panic!("{error}"));
}

#[test]
fn a_difference_names_the_case_the_step_and_the_field() {
    let mut case = echo_case();
    case.spec["expected"][3]["state"]["items"]["then"][0]["tone"] = json!("warn");
    let error = run_case(&case, &Echo::open).unwrap_err();
    assert!(error.starts_with("claude/eco, paso 4 de 14: {\"line\""), "{error}");
    assert!(error.contains("estado.items[1].tone\n    esperado: \"warn\"\n    obtenido: \"info\""), "{error}");
    for (step, key, changed, path) in [(9, "events", json!(["running"]), "avisos[0]"), (3, "terminals", json!({ "status": "ready" }), "terminals.status"), (3, "subagents", json!([{ "id": "a" }]), "subagents[0]")] {
        let mut case = echo_case();
        case.spec["expected"][step][key] = changed;
        assert!(run_case(&case, &Echo::open).unwrap_err().contains(path), "{key}");
    }
    let mut case = echo_case();
    case.spec["steps"][8] = json!({ "do": "volar" });
    let error = run_case(&case, &Echo::open).unwrap_err();
    assert!(error.contains("paso 9 de 14") && error.contains("acción desconocida: volar"), "{error}");
}

/// Lo grabado en `key` se lee y se vuelve a escribir igual.
fn read_back<T: DeserializeOwned + Serialize>(key: &str, step: &Value) -> Result<(), String> {
    let Some(recorded) = step.get(key) else { return Ok(()) };
    let read = serde_json::from_value::<T>(recorded.clone()).map_err(|error| format!("{key}: {error}"))?;
    Comparison::default().values(key, recorded, &json!(read), false).map_err(|difference| difference.to_string())
}

/// Los estados grabados son los de la ventana: el modelo compartido tiene que leerlos y escribirlos enteros.
#[test]
fn recorded_states_survive_the_shared_model() {
    let mut failures = Vec::new();
    for case in [Provider::Claude, Provider::Codex].into_iter().flat_map(|provider| Case::all(provider, "")) {
        // Lo grabado omite los campos que nacen vacíos.
        let (mut state, expected) = (json!(ChatState::new(None, None, None, None)), case.spec["expected"].as_array().cloned().unwrap_or_default());
        if expected.len() != case.steps().len() { failures.push(format!("{}: sin grabar", case.name)); continue; }
        for (index, step) in expected.iter().enumerate() {
            apply_changes(&mut state, &step["state"]);
            let read = serde_json::from_value::<ChatState>(state.clone()).map_err(|error| error.to_string());
            let outcome = read.and_then(|read| Comparison::default().values("estado", &state, &json!(read), false).map_err(|difference| difference.to_string()));
            let outcome = outcome.and_then(|()| read_back::<TerminalSnapshot>("terminals", step)).and_then(|()| read_back::<Vec<NativeChild>>("subagents", step));
            if let Err(error) = outcome { failures.push(format!("{}, paso {}\n{error}", case.name, index + 1)); break; }
        }
    }
    assert!(failures.is_empty(), "\n{}\n", failures.join("\n\n"));
}
