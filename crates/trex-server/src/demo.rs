//! Un servidor inventado que se comporta como el de verdad: contesta a todo, cambia solo y se para. Sirve
//! para ver y probar la interfaz y las órdenes sin asistentes, sin red y sin tocar nada de nadie.
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::broadcast;
use trex_protocol::local::Listener;
use trex_protocol::*;
use trex_tui::clock::now;
use trex_tui::sample;

use crate::control::{self, Answer, Control};
use crate::paths::Paths;

/// Lo que tarda el móvil inventado en usar un código, y cada chat en terminar cuando se le espera.
const PHONE: Duration = Duration::from_secs(6);
const CHAT: Duration = Duration::from_millis(500);

pub async fn run(paths: Paths) -> Result<(), String> {
    let listener = Listener::bind(&paths.home).await.map_err(|error| error.to_string())?;
    let demo = Arc::new(Demo::new(&paths.data));
    println!("Un servidor inventado, en {0}\nPara verlo, en otra terminal: trex-server --data-dir \"{0}\"\nCtrl+C lo para.", paths.data.display());
    tokio::select! {
        () = control::serve(listener, demo) => {}
        () = trex_tui::terminal::asked_to_leave() => {}
    }
    Ok(())
}

struct Demo { state: Arc<Mutex<State>>, notices: broadcast::Sender<Topic>, data_dir: String }

struct State {
    started_at: u64,
    remote: RemoteStatus,
    projects: Vec<ProjectSummary>,
    chats: Vec<SessionSummary>,
    log: Vec<LogLine>,
    /// Los códigos pedidos hasta ahora: solo vale el último, y ninguno tras anularlo.
    codes: u64,
}

impl Demo {
    fn new(data_dir: &Path) -> Self {
        let now = now();
        let state = State { started_at: now, remote: sample::remote(now), projects: sample::projects(), chats: sample::sessions(now), log: sample::log(now), codes: 0 };
        Self { state: Arc::new(Mutex::new(state)), notices: broadcast::channel(64).0, data_dir: data_dir.display().to_string() }
    }

    fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    /// Cambia algo, lo apunta en el registro y avisa.
    fn change<T>(&self, topic: Topic, text: &str, change: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.lock();
        let result = change(&mut state);
        state.log.push(LogLine { at: now(), level: LogLevel::Info, text: text.into() });
        drop(state);
        for topic in [topic, Topic::Log] { let _ = self.notices.send(topic); }
        result
    }
}

impl Control for Demo {
    fn notices(&self) -> broadcast::Receiver<Topic> { self.notices.subscribe() }

    async fn status(&self) -> Answer<ServerStatus> {
        let state = self.lock();
        let mut status = ServerStatus { started_at: state.started_at, pid: std::process::id(), data_dir: self.data_dir.clone(), ..sample::status(now()) };
        status.sessions = sample::counts(&state.chats);
        // La memoria se mueve un poco, como en un equipo de verdad.
        let moved = now() / 5_000 % 7 * (24 << 20);
        (status.memory.agents, status.memory.free) = (status.memory.agents + moved, status.memory.free - moved);
        Ok(status)
    }

    async fn log(&self, lines: usize) -> Answer<Vec<LogLine>> {
        let state = self.lock();
        Ok(state.log[state.log.len().saturating_sub(lines)..].to_vec())
    }

    async fn stop(&self, wait: bool) -> Answer<()> {
        if !wait { return Ok(()); }
        loop {
            tokio::time::sleep(CHAT).await;
            let mut state = self.lock();
            let Some(chat) = state.chats.iter_mut().find(|chat| chat.status == SessionStatus::Working) else { return Ok(()) };
            (chat.status, chat.activity, chat.updated_at) = (SessionStatus::Idle, None, now());
            drop(state);
            let _ = self.notices.send(Topic::Sessions);
        }
    }

    async fn remote(&self) -> Answer<RemoteStatus> { Ok(self.lock().remote.clone()) }

    async fn configure_remote(&self, settings: RemoteSettings) -> Answer<RemoteStatus> {
        let text = if settings.enabled { format!("Conexiones activadas en {}:{}", settings.address, settings.port) } else { "Conexiones apagadas".into() };
        Ok(self.change(Topic::Remote, &text, |state| {
            state.remote = sample::configured(state.remote.clone(), settings);
            state.remote.clone()
        }))
    }

    async fn start_pairing(&self) -> Answer<PairingCode> {
        let (mine, address) = {
            let mut state = self.lock();
            let address = state.remote.urls.first().cloned().ok_or("Las conexiones están apagadas.")?;
            state.codes += 1;
            (state.codes, address)
        };
        let phone = Self { state: self.state.clone(), notices: self.notices.clone(), data_dir: String::new() };
        tokio::spawn(async move {
            tokio::time::sleep(PHONE).await;
            if phone.lock().codes != mine { return; }
            let device = Device { id: format!("d-{mine}"), name: format!("Móvil de prueba {mine}"), created_at: now(), last_seen: now(), connected: true };
            let text = format!("Dispositivo vinculado: {}", device.name);
            phone.change(Topic::Remote, &text, |state| state.remote.devices.push(device));
        });
        Ok(sample::pairing(now(), &address))
    }

    async fn cancel_pairing(&self) -> Answer<()> { self.lock().codes += 1; Ok(()) }

    async fn revoke_device(&self, id: String) -> Answer<()> {
        if self.lock().remote.devices.iter().all(|device| device.id != id) { return Err("Ese dispositivo ya no está vinculado.".into()); }
        self.change(Topic::Remote, "Dispositivo desvinculado", |state| state.remote.devices.retain(|device| device.id != id));
        Ok(())
    }

    async fn projects(&self) -> Answer<Vec<ProjectSummary>> { Ok(self.lock().projects.clone()) }

    async fn add_project(&self, path: String, name: Option<String>) -> Answer<ProjectSummary> {
        let folder = Path::new(&path);
        if !folder.is_dir() { return Err(format!("La carpeta «{path}» no existe.")); }
        let name = name.or_else(|| Some(folder.file_name()?.to_string_lossy().into_owned())).unwrap_or_else(|| path.clone());
        let project = ProjectSummary { id: format!("p-{}", now()), name, path, favorite: false, sessions: 0 };
        self.change(Topic::Projects, &format!("Proyecto añadido: {}", project.name), |state| state.projects.push(project.clone()));
        Ok(project)
    }

    async fn remove_project(&self, id: String) -> Answer<()> {
        if self.lock().projects.iter().all(|project| project.id != id) { return Err("Ese proyecto ya no existe.".into()); }
        self.change(Topic::Projects, "Proyecto quitado de la lista", |state| state.projects.retain(|project| project.id != id));
        Ok(())
    }

    async fn sessions(&self) -> Answer<Vec<SessionSummary>> { Ok(self.lock().chats.clone()) }

    async fn assistants(&self) -> Answer<Vec<Assistant>> { Ok(sample::assistants()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use trex_protocol::server::{Link, Service};

    /// Una petición nueva en el protocolo sin su método en [`Control`] se nota aquí.
    #[tokio::test]
    async fn every_request_of_the_protocol_is_attended() {
        let front = control::Front(Arc::new(Demo::new(Path::new("demo"))));
        // Lo que pide la ventana solo lo atiende el servidor de verdad.
        for method in METHODS.iter().filter(|method| !["hello", "watch"].contains(method) && !control::WINDOW.iter().any(|family| method.starts_with(family))) {
            // Sin argumentos algunas no valen, pero tiene que saber cuáles son.
            let answer = front.call(Link::nobody(), method, serde_json::json!({})).await;
            assert!(!answer.is_err_and(|error| error.contains("no conoce")), "{method}");
        }
    }

    #[tokio::test]
    async fn listening_everywhere_is_refused_before_it_reaches_the_server() {
        let front = control::Front(Arc::new(Demo::new(Path::new("demo"))));
        let everywhere = serde_json::json!({ "settings": { "enabled": true, "address": "0.0.0.0", "port": 7340 } });
        assert!(front.call(Link::nobody(), "remote.configure", everywhere).await.unwrap_err().contains("todas"));
        assert_eq!(front.call(Link::nobody(), "remote", serde_json::json!({})).await.unwrap()["address"], "10.8.0.1");
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_code_is_not_used() {
        let demo = Demo::new(Path::new("demo"));
        demo.start_pairing().await.unwrap();
        demo.cancel_pairing().await.unwrap();
        tokio::time::sleep(PHONE * 2).await;
        assert_eq!(demo.lock().remote.devices.len(), 2);
        demo.start_pairing().await.unwrap();
        tokio::time::sleep(PHONE * 2).await;
        assert_eq!(demo.lock().remote.devices.len(), 3);
    }
}
