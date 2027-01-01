//! Repite con el motor de Rust los guiones de `tests/reference` y exige lo mismo que hizo el de TypeScript:
//! los comandos que pide, lo que contestan las acciones, lo que avisa y cómo queda el chat después de cada paso.
//!
//! Cómo son los guiones y cómo se graban: `scripts/motor/README.md`. Para usarlo basta con
//! `support::run_all(Provider::Claude, |backend, options| …)`, con `support::events()` como canal de avisos.
//! `CASO=permiso` limita los casos y `TRAZA=1` escribe lo que hizo el motor en cada paso.
#![allow(dead_code)]

pub mod assistant;
pub mod compare;
pub mod group;
pub mod team;

use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use trex_engine::backend::BoxFuture;
use trex_engine::chat::terminals::TerminalSnapshot;
use trex_engine::chat::{OutgoingImage, QuestionChoice, Tone};
use trex_engine::session::Outgoing;
use trex_engine::{AgentEvent, Backend, ChatSession, Provider, SessionEvent, SessionOptions};

use assistant::{settle, Assistant};
use compare::{Call, Comparison, Difference};

type Results = Arc<Mutex<Vec<Value>>>;

thread_local! {
    static EVENTS: RefCell<Option<UnboundedReceiver<SessionEvent>>> = const { RefCell::new(None) };
}

/// El canal de avisos de la sesión que se está abriendo. Si la prueba usa otro, los avisos no se comparan.
pub fn events() -> UnboundedSender<SessionEvent> {
    let (sender, receiver) = unbounded_channel();
    EVENTS.set(Some(receiver));
    sender
}

fn received(events: &mut UnboundedReceiver<SessionEvent>) -> Value {
    std::iter::from_fn(|| events.try_recv().ok()).map(|event| match event {
        SessionEvent::Running => json!("running"),
        SessionEvent::Exited(code) => json!({ "exited": code }),
        SessionEvent::Titled(title) => json!({ "titled": title }),
    }).collect()
}

/// Un guion con lo que hizo el motor de TypeScript en cada paso, y lo que no cambia de un caso a otro.
#[derive(Debug, Clone)]
pub struct Case { pub name: String, pub provider: Provider, pub start: u64, pub step: u64, pub spec: Value }

fn folder() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/reference") }

fn read(path: PathBuf) -> Value {
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn merged(layers: [&Value; 3]) -> Value {
    Value::Object(layers.into_iter().filter_map(Value::as_object).flatten().map(|(key, value)| (key.clone(), value.clone())).collect::<Map<_, _>>())
}

impl Case {
    /// Añade a un guion lo común a todos los de su asistente.
    pub fn new(provider: Provider, mut spec: Value, defaults: &Value) -> Self {
        let (own, clock) = (&defaults[provider.name()], &defaults["clock"]);
        for key in ["options", "backend"] { spec[key] = merged([&defaults[key], &own[key], &spec[key]]); }
        spec["assistant"] = if spec["assistant"] == false { json!({}) } else { merged([&Value::Null, &own["assistant"], &spec["assistant"]]) };
        Self {
            name: format!("{}/{}", provider.name(), spec["name"].as_str().unwrap_or("sin nombre")), provider,
            start: clock["start"].as_u64().unwrap_or_default(), step: clock["step"].as_u64().unwrap_or_default(), spec,
        }
    }

    /// Los casos guardados de un asistente cuyo nombre contiene `filter`.
    pub fn all(provider: Provider, filter: &str) -> Vec<Self> {
        let defaults = read(folder().join("defaults.json"));
        let files = std::fs::read_dir(folder().join(provider.name())).expect("faltan los casos de referencia");
        let mut paths: Vec<PathBuf> = files.map(|file| file.unwrap().path()).filter(|path| path.extension().is_some_and(|kind| kind == "json")).collect();
        paths.sort();
        paths.into_iter().map(|path| Self::new(provider, read(path), &defaults)).filter(|case| case.name.contains(filter)).collect()
    }

    pub fn steps(&self) -> &[Value] { self.spec["steps"].as_array().map(Vec::as_slice).unwrap_or(&[]) }
}

/// Aplica a `state` lo que cambió en un paso. De los mensajes solo viene desde el primero distinto.
pub fn apply_changes(state: &mut Value, changes: &Value) {
    for (key, value) in changes.as_object().into_iter().flatten() {
        let Some(keep) = value["keep"].as_u64().filter(|_| key == "items") else { state[key] = value.clone(); continue };
        if let Some(items) = state["items"].as_array_mut() {
            items.truncate(keep as usize);
            items.extend(value["then"].as_array().into_iter().flatten().cloned());
        }
    }
}

fn calls(value: &Value) -> Vec<Call> {
    value.as_array().into_iter().flatten().map(|call| (call[0].as_str().unwrap_or_default().to_string(), call[1].clone())).collect()
}

/// Ejecuta todos los casos de un asistente y falla con la primera diferencia de cada uno que no coincida.
pub fn run_all(provider: Provider, create: impl Fn(Arc<dyn Backend>, SessionOptions) -> Arc<dyn ChatSession>) {
    let filter = std::env::var("CASO").unwrap_or_default();
    let cases = Case::all(provider, &filter);
    assert!(!cases.is_empty(), "Ningún caso de {} contiene «{filter}».", provider.name());
    let failures: Vec<String> = cases.iter().filter_map(|case| run_case(case, &create).err()).collect();
    assert!(failures.is_empty(), "\n{} de {} casos no hacen lo mismo:\n\n{}\n", failures.len(), cases.len(), failures.join("\n\n"));
}

/// Un solo caso. El error dice el paso y la primera diferencia.
pub fn run_case(case: &Case, create: &dyn Fn(Arc<dyn Backend>, SessionOptions) -> Arc<dyn ChatSession>) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().expect("tokio");
    let step = std::cell::Cell::new(0);
    let outcome = catch_unwind(AssertUnwindSafe(|| runtime.block_on(play(case, create, &step))));
    let difference = match outcome {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(difference)) => difference.to_string(),
        Err(panic) => format!("  se interrumpió: {}", panic.downcast_ref::<String>().cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string())).unwrap_or_else(|| "sin mensaje".into())),
    };
    let action = case.steps().get(step.get()).map(|step| step.to_string().chars().take(160).collect::<String>()).unwrap_or_default();
    Err(format!("{}, paso {} de {}: {action}\n{difference}", case.name, step.get() + 1, case.steps().len()))
}

async fn play(case: &Case, create: &dyn Fn(Arc<dyn Backend>, SessionOptions) -> Arc<dyn ChatSession>, at: &std::cell::Cell<usize>) -> Result<(), Difference> {
    let assistant = Assistant::new(case.provider, case.spec["backend"].clone(), case.spec["assistant"].clone(), case.start);
    let options = serde_json::from_value(case.spec["options"].clone()).expect("opciones del guion");
    EVENTS.set(None);
    let player = Player { session: create(assistant.clone(), options), assistant, results: Results::default() };
    let mut events = EVENTS.take();
    let (mut comparison, mut state, trace) = (Comparison::default(), json!({}), std::env::var("TRAZA").is_ok());
    let mut beside = json!({ "terminals": TerminalSnapshot::default(), "subagents": [], "extras": {} });
    let expected = case.spec["expected"].as_array().filter(|list| list.len() == case.steps().len())
        .expect("el caso está sin grabar: node scripts/motor/grabar.mjs");
    for (index, (step, expected)) in case.steps().iter().zip(expected).enumerate() {
        at.set(index);
        player.advance(case.step).await;
        player.perform(step).await;
        player.assistant.quiet().await;
        let (made, results) = (player.assistant.take_calls(), Value::Array(std::mem::take(&mut *player.results.lock().unwrap())));
        let (now, now_beside) = (serde_json::to_value(player.session.state()).expect("estado"), player.beside());
        if trace {
            eprintln!("--- {} · paso {}: {step}\n  llamadas: {made:#?}\n  resultados: {results}\n  estado: {now:#}\n  aparte: {now_beside:#}", case.name, index + 1);
        }
        // En `rust` va lo que aquí pide el motor y en el de TypeScript pedía la ventana.
        comparison.calls(&[calls(&expected["calls"]), calls(&expected["rust"])].concat(), &made)?;
        comparison.values("resultado", expected.get("results").unwrap_or(&json!([])), &results, false)?;
        // Un chat cerrado ya no se ve: da igual cómo quede por dentro.
        if case.steps()[..=index].iter().any(|step| step["do"] == "close") { continue; }
        apply_changes(&mut state, &expected["state"]);
        comparison.values("estado", &state, &now, false)?;
        for key in ["terminals", "subagents", "extras"] {
            if let Some(changed) = expected.get(key) { beside[key] = changed.clone(); }
            comparison.values(key, &beside[key], &now_beside[key], false)?;
        }
        if let Some(events) = &mut events { comparison.values("avisos", expected.get("events").unwrap_or(&json!([])), &received(events), false)?; }
    }
    player.session.close();
    Ok(())
}

/// Una sesión en marcha y quien la maneja.
struct Player { session: Arc<dyn ChatSession>, assistant: Arc<Assistant>, results: Results }

impl Player {
    /// Lo que la sesión ofrece aparte de su estado.
    fn beside(&self) -> Value {
        json!({
            "terminals": self.session.terminals().map(|terminals| terminals.snapshot()),
            "subagents": self.session.subagents().map(|subagents| subagents.snapshot()).unwrap_or_default(),
            "extras": self.session.extras(),
        })
    }

    /// Avanza el reloj de milisegundo en milisegundo para que cada temporizador venza a su hora.
    async fn advance(&self, ms: u64) {
        let changes = self.session.changes();
        for _ in 0..ms {
            let before = (self.assistant.activity(), *changes.borrow());
            tokio::time::advance(Duration::from_millis(1)).await;
            settle(8).await;
            if before != (self.assistant.activity(), *changes.borrow()) { self.assistant.quiet().await; }
        }
    }

    async fn line(&self, process: &str, line: String) {
        self.assistant.emit(process, AgentEvent::Line(line));
        self.assistant.quiet().await;
    }

    async fn perform(&self, step: &Value) {
        let process = self.assistant.process(step["process"].as_u64());
        let has = |key: &str| step.get(key).is_some();
        if step["show"] == true { self.session.clone().show(); }
        else if has("line") { self.line(&process, self.assistant.fill(&step["line"]).to_string()).await; }
        else if has("lines") { for line in step["lines"].as_array().into_iter().flatten() { self.line(&process, self.assistant.fill(line).to_string()).await; } }
        else if let Some(raw) = step["raw"].as_str() { self.line(&process, raw.into()).await; }
        else if let Some(line) = step["stderr"].as_str() { self.assistant.emit(&process, AgentEvent::Stderr(line.into())); }
        else if has("exit") { self.assistant.emit(&process, AgentEvent::Exit(step["exit"].as_i64().map(|code| code as i32))); }
        else if let Some(kind) = step["reply"].as_str() {
            let id = self.assistant.fill(&json!(format!("${{request:{kind}}}")));
            self.line(&process, self.assistant.reply_line(id, &self.assistant.fill(step))).await;
        }
        else if let Some(ms) = step["advance"].as_u64() { self.advance(ms).await; }
        else { self.act(step["do"].as_str().unwrap_or_else(|| panic!("paso desconocido: {step}")), step); }
    }

    /// Las acciones de la persona. Las que acaban en algo lo apuntan al terminar.
    fn act(&self, action: &str, step: &Value) {
        let session = self.session.clone();
        let text = |key: &str| step[key].as_str().unwrap_or_default();
        let item = || self.assistant.fill(&step["item"]).as_str().unwrap_or_default().to_string();
        let flag = |key: &str| step[key] == true;
        let done = |value: Result<Value, String>| value.map_or_else(|error| json!({ "error": error }), |value| json!({ "ok": value }));
        match action {
            "send" => self.report(action, session.send(outgoing(step)), move |sent| done(Ok(json!(sent)))),
            "sendNow" => self.report(action, session.send_now(outgoing(step)), move |sent| done(Ok(json!(sent)))),
            "deliverQueued" => self.report(action, session.deliver_queued(), move |sent| done(Ok(json!(sent)))),
            "steer" => self.report(action, session.steer(outgoing(step)), move |delivery| done(Ok(json!(delivery)))),
            "start" => self.report(action, session.start(), move |()| done(Ok(Value::Null))),
            "edit" => self.report(action, session.edit(item(), outgoing(step)), move |result| done(result.map(|()| Value::Null))),
            "refreshSkills" => self.report(action, session.refresh_skills(), move |result| done(result.map(|()| Value::Null))),
            "recover" => self.report(action, session.recover(), move |result| done(result.map(|()| Value::Null))),
            "refreshUsage" => self.report(action, session.refresh_usage(), move |result| done(result.map(|()| Value::Null))),
            "setup" => self.report(action, session.run_setup(text("action")), move |()| done(Ok(Value::Null))),
            "runCommand" => {
                let known = session.run_command(text("name"), text("args"));
                self.results.lock().unwrap().push(json!([action, { "ok": known }]));
            }
            "answer" => {
                let choices = step["choices"].is_array().then(|| serde_json::from_value::<Vec<QuestionChoice>>(step["choices"].clone()).expect("opciones"));
                session.answer(&item(), flag("allowed"), flag("remember"), choices);
            }
            "enqueue" => {
                let (message, delivery) = (outgoing(step), serde_json::from_value(step["delivery"].clone()).expect("entrega"));
                let queue = session.queue();
                drop(queue.enqueue(queue.message(message.text, message.images, message.previews, delivery)));
            }
            "configure" => session.configure(&mut |options| {
                let changed = merged([&json!(options), &step["options"], &Value::Null]);
                *options = serde_json::from_value(changed).expect("opciones");
            }),
            "notice" => session.notice(serde_json::from_value::<Tone>(step["tone"].clone()).expect("tono"), text("text")),
            "reset" => session.reset(),
            "interrupt" => session.interrupt(),
            "close" => session.close(),
            "setMode" => session.set_mode(text("mode")),
            "setModel" => session.set_model(text("model")),
            "setEffort" => session.set_effort(text("effort")),
            "setFast" => session.set_fast(flag("fast")),
            other => panic!("acción desconocida: {other}"),
        }
    }

    fn report<T: Send + 'static>(&self, action: &str, work: BoxFuture<T>, outcome: impl FnOnce(T) -> Value + Send + 'static) {
        let (results, action) = (self.results.clone(), action.to_string());
        tokio::spawn(async move {
            let outcome = outcome(work.await);
            results.lock().unwrap().push(json!([action, outcome]));
        });
    }
}

fn outgoing(step: &Value) -> Outgoing {
    Outgoing {
        text: step["text"].as_str().unwrap_or_default().into(),
        images: serde_json::from_value::<Option<Vec<OutgoingImage>>>(step["images"].clone()).expect("imágenes").unwrap_or_default(),
        previews: serde_json::from_value::<Option<Vec<String>>>(step["previews"].clone()).expect("miniaturas").unwrap_or_default(),
        display: step["display"].as_str().map(str::to_string),
    }
}
