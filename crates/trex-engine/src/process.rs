//! El proceso de un asistente. Cada arranque es una generación nueva: lo que llegue de un proceso
//! anterior se descarta, también lo que ya estaba en camino. De `useAgentProcess` (`src/hooks/chatSession.ts`).
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};

use crate::backend::{AgentEvent, Backend, BoxFuture, Failure};
use crate::chat::terminals::AgentTerminals;
use crate::json::Fields;
use crate::session::Provider;

/// Recibe cada suceso del proceso en marcha, en orden y con su id.
pub type EventHandler = Arc<dyn Fn(AgentEvent, &str) + Send + Sync>;

pub struct AgentProcess {
    backend: Arc<dyn Backend>,
    session_id: String,
    terminals: Arc<AgentTerminals>,
    slot: Mutex<Slot>,
}

#[derive(Default)]
struct Slot {
    generation: u64,
    current: Option<String>,
    closed: bool,
    /// El último lanzamiento: su id y cómo acabó, o `None` mientras arranca.
    launch: Option<(String, watch::Receiver<Option<Result<(), Failure>>>)>,
}

impl AgentProcess {
    /// Sin decir de qué asistente es, no se siguen sus terminales en segundo plano.
    pub fn new(backend: Arc<dyn Backend>, session_id: impl Into<String>) -> Arc<Self> { Self::create(backend, session_id.into(), None) }

    pub fn for_provider(backend: Arc<dyn Backend>, session_id: impl Into<String>, provider: Provider) -> Arc<Self> {
        Self::create(backend, session_id.into(), Some(provider))
    }

    fn create(backend: Arc<dyn Backend>, session_id: String, provider: Option<Provider>) -> Arc<Self> {
        Arc::new(Self { terminals: AgentTerminals::new(backend.clone(), provider), backend, session_id, slot: Mutex::default() })
    }

    /// Las terminales que el asistente deja en segundo plano. La sesión dice de qué conversación son con `bind`.
    pub fn terminals(&self) -> &Arc<AgentTerminals> { &self.terminals }

    fn slot(&self) -> MutexGuard<'_, Slot> { self.slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    /// Ese proceso es el que está en marcha y la sesión sigue abierta.
    pub fn is_current(&self, id: &str) -> bool {
        let slot = self.slot();
        !slot.closed && slot.current.as_deref() == Some(id)
    }

    /// Lanza el proceso y cierra el anterior. `request` son los datos de `agent_spawn` sin el `id`.
    /// Devuelve su id, o `None` si mientras arrancaba lo sustituyó otro o se cerró la sesión.
    pub async fn spawn(self: &Arc<Self>, mut request: Value, handler: EventHandler) -> Result<Option<String>, Failure> {
        let (launched, launch) = watch::channel(None);
        let (id, previous) = {
            let mut slot = self.slot();
            if slot.closed { return Ok(None); }
            slot.generation += 1;
            let id = format!("{}-c{}", self.session_id, slot.generation);
            slot.launch = Some((id.clone(), launch));
            self.terminals.attach(&id, request.text("cwd"));
            (id.clone(), slot.current.replace(id))
        };
        if let Some(previous) = previous { self.kill(previous); }
        request["id"] = json!(id);

        let (sender, mut events) = mpsc::unbounded_channel();
        let (process, name) = (self.clone(), id.clone());
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if !process.is_current(&name) { break; }
                match &event {
                    AgentEvent::Line(line) if process.terminals.observe(line, &name) => continue,
                    AgentEvent::Exit(_) => process.release(&name),
                    _ => {}
                }
                handler(event, &name);
            }
        });
        // Sigue aunque quien lo pidió deje de esperar: si no, un proceso a medio lanzar quedaría sin dueño.
        let process = self.clone();
        run_now(async move {
            let outcome = process.backend.spawn_agent(request, sender).await;
            launched.send_replace(Some(outcome.clone()));
            outcome?;
            if process.is_current(&id) { return Ok(Some(id)); }
            // Lo sustituyeron cuando aún no existía: el cierre anterior no lo encontró.
            process.kill(id);
            Ok(None)
        }).await
    }

    /// Suelta sus terminales, salvo que ya sean de otro proceso.
    fn release(&self, id: &str) {
        let slot = self.slot();
        if slot.current.as_deref() == Some(id) { self.terminals.detach(); }
    }

    pub async fn write(&self, id: &str, line: String) -> Result<(), Failure> {
        self.backend.call("agent_write", json!({ "id": id, "line": line })).await.map(|_| ())
    }

    /// Escribe al último proceso que se lanzó. Si todavía está arrancando, lo espera.
    pub async fn write_latest(&self, line: String) -> Result<(), Failure> {
        let inactive = || Failure::from("La sesión no está activa.");
        let (id, mut launch) = self.slot().launch.clone().ok_or_else(inactive)?;
        launch.wait_for(Option::is_some).await.map_err(|_| inactive())?.clone().unwrap_or(Ok(()))?;
        self.write(&id, line).await
    }

    pub fn kill(&self, id: String) {
        let task = self.backend.call("agent_kill", json!({ "id": id }));
        tokio::spawn(async move { let _ = task.await; });
    }

    /// Cierra el proceso y no admite más arranques.
    pub fn close(&self) {
        let current = {
            let mut slot = self.slot();
            slot.closed = true;
            self.terminals.detach();
            slot.current.take()
        };
        if let Some(id) = current { self.kill(id); }
    }
}

/// Empieza una tarea como una función `async` de JavaScript: hasta su primera espera corre aquí mismo, y el resto sigue
/// por su cuenta aunque nadie espere el resultado. Así lo que escribe al asistente sale en el orden en que se pidió.
pub fn run_now<T: Send + 'static>(task: impl Future<Output = T> + Send + 'static) -> BoxFuture<T> {
    let mut task: BoxFuture<T> = Box::pin(task);
    if let Poll::Ready(value) = task.as_mut().poll(&mut Context::from_waker(Waker::noop())) { return Box::pin(std::future::ready(value)); }
    let task = tokio::spawn(task);
    Box::pin(async move {
        match task.await {
            Ok(value) => value,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            // Solo ocurre al apagar Tokio: ya no hay a quien contestar.
            Err(_) => std::future::pending().await,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::terminals::{TerminalState, TerminalStatus};
    use crate::json::parse;
    use std::time::Duration;
    use tokio::sync::mpsc::UnboundedSender;

    /// Apunta lo que se le pide. Como Codex, contesta con una terminal abierta cuando se le pregunta por ellas.
    #[derive(Default)]
    struct Fake { calls: Mutex<Vec<(String, Value)>>, events: Mutex<Vec<UnboundedSender<AgentEvent>>>, slow: bool, broken: bool }

    impl Fake {
        fn say(&self, process: usize, event: AgentEvent) { let _ = self.events.lock().unwrap()[process].send(event); }

        /// A qué proceso se escribió cada línea, y la línea.
        fn writes(&self) -> Vec<(String, Value)> {
            self.calls.lock().unwrap().iter().filter(|(command, _)| command == "agent_write")
                .map(|(_, args)| (args.text("id").into(), parse(args.text("line")).unwrap_or_else(|| args["line"].clone()))).collect()
        }
    }

    impl Backend for Fake {
        fn call(&self, command: &str, args: Value) -> BoxFuture<Result<Value, Failure>> {
            if let Some(request) = parse(args.text("line")).filter(|request| request.text("method") == "thread/backgroundTerminals/list") {
                let process: usize = args.text("id").rsplit("-c").next().unwrap().parse().unwrap();
                let rows = json!([{ "processId": "42", "itemId": "a", "command": "dev server", "cwd": "D:/project" }]);
                self.say(process - 1, AgentEvent::Line(json!({ "id": request["id"], "result": { "data": rows } }).to_string()));
            }
            self.calls.lock().unwrap().push((command.into(), args));
            Box::pin(async { Ok(Value::Null) })
        }
        fn spawn_agent(&self, request: Value, events: UnboundedSender<AgentEvent>) -> BoxFuture<Result<(), Failure>> {
            self.calls.lock().unwrap().push(("agent_spawn".into(), request));
            self.events.lock().unwrap().push(events);
            let (slow, broken) = (self.slow, self.broken);
            Box::pin(async move {
                if slow { tokio::time::sleep(Duration::from_millis(50)).await; }
                if broken { Err("No se encontró el asistente.".into()) } else { Ok(()) }
            })
        }
        fn now(&self) -> u64 { 0 }
        fn uuid(&self) -> String { "u".into() }
    }

    async fn settle() { for _ in 0..8 { tokio::task::yield_now().await; } }

    #[tokio::test]
    async fn a_new_process_closes_the_previous_one_and_silences_it() {
        let fake = Arc::new(Fake::default());
        let process = AgentProcess::new(fake.clone(), "s");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let handler: EventHandler = { let seen = seen.clone(); Arc::new(move |event, id| seen.lock().unwrap().push((id.to_string(), event))) };
        assert_eq!(process.spawn(json!({ "cwd": "x" }), handler.clone()).await, Ok(Some("s-c1".into())));
        assert_eq!(process.spawn(json!({ "cwd": "x" }), handler).await, Ok(Some("s-c2".into())));
        let senders = fake.events.lock().unwrap().clone();
        let _ = senders[0].send(AgentEvent::Line("vieja".into()));
        let _ = senders[1].send(AgentEvent::Line("nueva".into()));
        settle().await;
        assert_eq!(*seen.lock().unwrap(), [("s-c2".to_string(), AgentEvent::Line("nueva".into()))]);
        assert!(fake.calls.lock().unwrap().contains(&("agent_kill".into(), json!({ "id": "s-c1" }))));
        assert!(!process.is_current("s-c1") && process.is_current("s-c2"));
    }

    #[tokio::test]
    async fn a_closed_session_kills_its_process_and_starts_no_more() {
        let fake = Arc::new(Fake::default());
        let process = AgentProcess::new(fake.clone(), "s");
        process.spawn(json!({}), Arc::new(|_, _| {})).await.unwrap();
        process.close();
        settle().await;
        assert!(fake.calls.lock().unwrap().contains(&("agent_kill".into(), json!({ "id": "s-c1" }))));
        assert_eq!(process.spawn(json!({}), Arc::new(|_, _| {})).await, Ok(None));
    }

    #[tokio::test]
    async fn the_session_does_not_see_the_answers_about_its_terminals() {
        let fake = Arc::new(Fake::default());
        let process = AgentProcess::for_provider(fake.clone(), "tab", Provider::Codex);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let handler: EventHandler = { let seen = seen.clone(); Arc::new(move |event, _| seen.lock().unwrap().push(event)) };
        process.spawn(json!({ "cwd": "D:/project", "command": "codex", "flags": ["app-server"] }), handler).await.unwrap();
        process.terminals().bind("thread");
        process.terminals().refresh().await;
        assert_eq!(process.terminals().snapshot().entries[0].command, "dev server");
        assert!(seen.lock().unwrap().is_empty());
        let line = json!({ "method": "turn/completed", "params": { "threadId": "thread" } }).to_string();
        fake.say(0, AgentEvent::Line(line.clone()));
        settle().await;
        assert_eq!(*seen.lock().unwrap(), [AgentEvent::Line(line)]);
        assert_eq!(process.terminals().snapshot().entries[0].state, TerminalState::Running);
        fake.say(0, AgentEvent::Exit(Some(0)));
        settle().await;
        assert_eq!(process.terminals().snapshot().status, TerminalStatus::Disconnected);
    }

    #[tokio::test]
    async fn a_replaced_process_does_not_touch_the_terminals_of_the_new_one() {
        let fake = Arc::new(Fake::default());
        let process = AgentProcess::for_provider(fake.clone(), "tab", Provider::Codex);
        for _ in 0..2 { process.spawn(json!({ "cwd": "D:/project" }), Arc::new(|_, _| {})).await.unwrap(); }
        process.terminals().bind("new-thread");
        process.terminals().refresh().await;
        fake.say(0, AgentEvent::Exit(Some(0)));
        fake.say(0, AgentEvent::Line(json!({ "method": "item/commandExecution/outputDelta", "params": { "threadId": "new-thread", "itemId": "a", "delta": "STALE" } }).to_string()));
        settle().await;
        let snapshot = process.terminals().snapshot();
        assert_eq!((snapshot.status, snapshot.entries[0].output.as_str()), (TerminalStatus::Ready, ""));
        assert!(fake.writes().iter().all(|(id, _)| id == "tab-c2"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_launch_nobody_waits_for_still_closes_if_it_was_replaced() {
        let fake = Arc::new(Fake { slow: true, ..Fake::default() });
        let process = AgentProcess::new(fake.clone(), "s");
        let abandoned = tokio::time::timeout(Duration::from_millis(10), process.spawn(json!({}), Arc::new(|_, _| {}))).await;
        assert!(abandoned.is_err());
        process.spawn(json!({}), Arc::new(|_, _| {})).await.unwrap();
        settle().await;
        let killed: Vec<Value> = fake.calls.lock().unwrap().iter().filter(|(command, _)| command == "agent_kill").map(|(_, args)| args["id"].clone()).collect();
        assert_eq!(killed, ["s-c1", "s-c1"], "una vez al sustituirlo y otra cuando ya existe");
    }

    #[tokio::test(start_paused = true)]
    async fn a_line_without_process_waits_for_the_last_launch() {
        let fake = Arc::new(Fake { slow: true, ..Fake::default() });
        let process = AgentProcess::new(fake.clone(), "s");
        assert_eq!(process.write_latest("temprano".into()).await, Err("La sesión no está activa.".into()));
        let launch = run_now({ let process = process.clone(); async move { process.spawn(json!({}), Arc::new(|_, _| {})).await } });
        let write = run_now({ let process = process.clone(); async move { process.write_latest("hola".into()).await } });
        settle().await;
        assert!(fake.writes().is_empty());
        assert_eq!((launch.await, write.await), (Ok(Some("s-c1".into())), Ok(())));
        assert_eq!(fake.writes(), [("s-c1".to_string(), json!("hola"))]);

        let broken = AgentProcess::new(Arc::new(Fake { broken: true, ..Fake::default() }), "s");
        assert!(broken.spawn(json!({}), Arc::new(|_, _| {})).await.is_err());
        assert_eq!(broken.write_latest("hola".into()).await, Err("No se encontró el asistente.".into()));
    }

    #[tokio::test]
    async fn a_task_runs_at_once_up_to_its_first_wait_and_goes_on_by_itself() {
        let steps = Arc::new(Mutex::new(Vec::new()));
        let task = { let steps = steps.clone(); async move { steps.lock().unwrap().push(1); tokio::task::yield_now().await; steps.lock().unwrap().push(3); } };
        drop(run_now(task));
        steps.lock().unwrap().push(2);
        settle().await;
        assert_eq!(*steps.lock().unwrap(), [1, 2, 3]);
        assert_eq!(run_now(async { 7 }).await, 7);
    }
}
