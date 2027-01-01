//! Lo que `ssh` pregunta. No tiene una consola donde hacerlo, así que llama a un programa con la pregunta (`SSH_ASKPASS`): es la propia
//! ventana, que se abre solo para eso ([`answering`]), le pasa la pregunta a la que está en marcha y escribe lo que la persona conteste.
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use trex_protocol::local::{self, Listener, Stream};

use crate::Host;

/// La carpeta por la que se pregunta, y de qué intento de conexión es la pregunta.
const PLACE: &str = "TREX_SSH_PREGUNTAS";
const ATTEMPT: &str = "TREX_SSH_INTENTO";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Un equipo nuevo: si se confía en él. Se contesta `yes` o `no`.
    Trust,
    /// Una contraseña, la frase de una clave o un código. No se enseña al escribir.
    Secret,
}

/// Algo que hay que preguntar a la persona. Soltarla es no contestar.
pub struct Question { pub host: Host, pub kind: Kind, pub prompt: String, answer: oneshot::Sender<String> }

impl Question { pub fn answer(self, text: String) { let _ = self.answer.send(text); } }

#[derive(Serialize, Deserialize)]
struct Asked { attempt: u64, prompt: String }

#[derive(Default)]
struct Known {
    /// Los intentos en marcha: a qué equipo, qué se contestó ya y si la persona no quiso.
    attempts: HashMap<u64, Attempt>,
    /// Lo que valió la última vez, por equipo y pregunta. Solo mientras Trex está abierto.
    secrets: HashMap<(Host, String), String>,
}

struct Attempt { host: Host, given: HashMap<String, String>, declined: bool }

#[derive(Clone)]
pub struct Questions(Arc<Inner>);

struct Inner { place: PathBuf, program: PathBuf, next: AtomicU64, known: Mutex<Known> }

impl Questions {
    /// Empieza a atender preguntas en `place`, una carpeta que es solo para esto. `program` es quien las hace: el que llama a [`answering`].
    pub async fn open(place: &Path, program: PathBuf) -> io::Result<(Self, mpsc::UnboundedReceiver<Question>)> {
        let mut listener = Listener::bind(place).await?;
        let (to, questions) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner { place: place.into(), program, next: AtomicU64::new(1), known: Mutex::default() });
        let me = Arc::downgrade(&inner);
        tokio::spawn(async move {
            while let Ok(stream) = listener.accept().await {
                let Some(inner) = me.upgrade() else { return };
                let to = to.clone();
                tokio::spawn(async move { let _ = inner.attend(stream, to).await; });
            }
        });
        Ok((Self(inner), questions))
    }

    pub(crate) fn attempt(&self) -> u64 { self.0.next.fetch_add(1, Ordering::Relaxed) }

    /// Deja `ssh` preparado para preguntar por aquí.
    pub(crate) fn lend(&self, ssh: &mut Command, host: &Host, attempt: u64) {
        self.0.known().attempts.insert(attempt, Attempt { host: host.clone(), given: HashMap::new(), declined: false });
        ssh.env("SSH_ASKPASS", &self.0.program).env("SSH_ASKPASS_REQUIRE", "force").env(PLACE, &self.0.place).env(ATTEMPT, attempt.to_string());
        // Los OpenSSH de antes de la 8.4 solo preguntan así si creen que hay pantalla.
        if std::env::var_os("DISPLAY").is_none() { ssh.env("DISPLAY", "trex"); }
    }

    pub(crate) fn declined(&self, attempt: u64) -> bool { self.0.known().attempts.remove(&attempt).is_some_and(|attempt| attempt.declined) }

    /// Cómo acabó un intento: lo que valió se recuerda y lo que no, se olvida.
    pub(crate) fn settle(&self, host: &Host, attempt: u64, entered: bool) {
        let mut known = self.0.known();
        let Some(tried) = known.attempts.get_mut(&attempt) else { return };
        let given = std::mem::take(&mut tried.given);
        if entered { known.attempts.remove(&attempt); }
        for (prompt, secret) in given { if entered { known.secrets.insert((host.clone(), prompt), secret); } else { known.secrets.remove(&(host.clone(), prompt)); } }
    }

    /// Olvida lo que se escribió para entrar en un equipo.
    pub fn forget(&self, host: &Host) { self.0.known().secrets.retain(|(known, _), _| known != host); }
}

impl Inner {
    fn known(&self) -> MutexGuard<'_, Known> { self.known.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    async fn attend(&self, stream: Stream, to: mpsc::UnboundedSender<Question>) -> io::Result<()> {
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).await?;
        let Ok(Asked { attempt, prompt }) = serde_json::from_str(&line) else { return Ok(()) };
        let answer = self.ask(attempt, prompt, to).await;
        stream.write_all(format!("{}\n", serde_json::to_string(&answer)?).as_bytes()).await?;
        stream.flush().await
    }

    async fn ask(&self, attempt: u64, prompt: String, to: mpsc::UnboundedSender<Question>) -> Option<String> {
        let kind = if prompt.contains("yes/no") { Kind::Trust } else { Kind::Secret };
        let host = {
            let mut known = self.known();
            let host = known.attempts.get(&attempt)?.host.clone();
            let secret = known.secrets.get(&(host.clone(), prompt.clone())).cloned();
            let tried = known.attempts.get_mut(&attempt)?;
            // Lo recordado se prueba una vez por intento: si lo vuelve a preguntar es que ya no vale.
            if let Some(secret) = secret.filter(|_| kind == Kind::Secret && !tried.given.contains_key(&prompt)) { tried.given.insert(prompt, secret.clone()); return Some(secret); }
            host
        };
        let (answer, answered) = oneshot::channel();
        to.send(Question { host, kind, prompt: prompt.clone(), answer }).ok()?;
        let answer = answered.await.ok();
        if let Some(tried) = self.known().attempts.get_mut(&attempt) {
            match &answer { Some(answer) if kind == Kind::Secret => { tried.given.insert(prompt, answer.clone()); } Some(answer) if answer == "yes" => {} _ => tried.declined = true }
        }
        answer
    }
}

/// Si a este programa lo ha llamado `ssh` para preguntar algo, lo pregunta y dice con qué código salir. Se mira antes que nada al arrancar.
pub fn answering() -> Option<ExitCode> {
    let place = PathBuf::from(std::env::var_os(PLACE)?);
    let attempt = std::env::var(ATTEMPT).ok()?.parse().ok()?;
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let answer = tokio::runtime::Builder::new_current_thread().enable_all().build().ok().and_then(|runtime| runtime.block_on(put(&place, &Asked { attempt, prompt })).ok().flatten());
    Some(match answer {
        Some(answer) => { use std::io::Write; if writeln!(io::stdout(), "{answer}").is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE } }
        // Salir mal es no contestar: `ssh` no insiste.
        None => ExitCode::FAILURE,
    })
}

async fn put(place: &Path, asked: &Asked) -> io::Result<Option<String>> {
    let mut stream = BufReader::new(local::connect(place).await?);
    stream.write_all(format!("{}\n", serde_json::to_string(asked)?).as_bytes()).await?;
    stream.flush().await?;
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    Ok(serde_json::from_str(&line).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "pi@casa's password: ";

    struct Scene { questions: Questions, asked: mpsc::UnboundedReceiver<Question>, place: tempfile::TempDir, host: Host }

    impl Scene {
        async fn new() -> Self {
            let place = tempfile::tempdir().unwrap();
            let (questions, asked) = Questions::open(place.path(), "trex".into()).await.unwrap();
            Self { questions, asked, place, host: Host::parse("pi@casa").unwrap() }
        }

        fn attempt(&self) -> u64 { let attempt = self.questions.attempt(); self.questions.lend(&mut Command::new("ssh"), &self.host, attempt); attempt }

        /// Pregunta como lo haría `ssh`. Si la pregunta llega a la persona, contesta `says`.
        async fn ask(&mut self, attempt: u64, prompt: &str, says: Option<&str>) -> (Option<String>, bool) {
            let asked = Asked { attempt, prompt: prompt.into() };
            let (answer, person) = tokio::join!(put(self.place.path(), &asked), async {
                let question = tokio::time::timeout(std::time::Duration::from_millis(400), self.asked.recv()).await.ok().flatten();
                question.map(|question| { assert_eq!((&question.host, question.prompt.as_str()), (&self.host, prompt)); if let Some(says) = says { question.answer(says.into()); } }).is_some()
            });
            (answer.unwrap(), person)
        }
    }

    #[tokio::test]
    async fn a_password_that_worked_is_not_asked_again_and_a_wrong_one_is() {
        let mut scene = Scene::new().await;
        let first = scene.attempt();
        assert_eq!(scene.ask(first, PASSWORD, Some("buena")).await, (Some("buena".into()), true));
        scene.questions.settle(&scene.host, first, true);
        let second = scene.attempt();
        assert_eq!(scene.ask(second, PASSWORD, None).await, (Some("buena".into()), false));
        // En el mismo intento vuelve a preguntar: la cambiaron.
        assert_eq!(scene.ask(second, PASSWORD, Some("otra")).await, (Some("otra".into()), true));
        scene.questions.settle(&scene.host, second, false);
        let third = scene.attempt();
        assert_eq!(scene.ask(third, PASSWORD, Some("nueva")).await, (Some("nueva".into()), true));
        scene.questions.settle(&scene.host, third, true);
        scene.questions.forget(&scene.host);
        let last = scene.attempt();
        assert_eq!(scene.ask(last, PASSWORD, None).await, (None, true));
        assert!(scene.questions.declined(last));
    }

    #[tokio::test]
    async fn a_new_computer_is_trusted_only_if_the_person_says_so() {
        let mut scene = Scene::new().await;
        const TRUST: &str = "ED25519 key fingerprint is SHA256:abc.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        let attempt = scene.attempt();
        assert_eq!(scene.ask(attempt, TRUST, Some("yes")).await.0.as_deref(), Some("yes"));
        assert!(!scene.questions.declined(attempt));
        let attempt = scene.attempt();
        assert_eq!(scene.ask(attempt, TRUST, Some("no")).await.0.as_deref(), Some("no"));
        assert!(scene.questions.declined(attempt));
    }

    #[tokio::test]
    async fn nobody_asks_without_a_connection_under_way() {
        let mut scene = Scene::new().await;
        assert_eq!(scene.ask(99, PASSWORD, Some("nunca")).await, (None, false));
    }
}
