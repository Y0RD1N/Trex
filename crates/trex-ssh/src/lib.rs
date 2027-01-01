//! Entrar por SSH en el servidor de Trex de otro equipo, e instalarlo si falta.
//!
//! Se usa el `ssh` del sistema: así valen la configuración, las claves y los equipos conocidos que la persona ya tiene, y el otro equipo
//! no abre ningún puerto nuevo. Lo que `ssh` pregunta (la contraseña, si se confía en un equipo nuevo) llega a la ventana por
//! [`questions`]; una contraseña solo se recuerda mientras Trex está abierto.
pub mod host;
pub mod questions;
mod remote;

use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use trex_protocol::client::Error;
use trex_protocol::{Client, BRIDGE, PROTOCOL};

pub use host::Host;
pub use questions::{answering, Kind, Question, Questions};

/// Lo que se guarda de lo que `ssh` va contando, para explicar un fallo.
const SAID: usize = 8 * 1024;
/// Bajar el servidor en el otro equipo, con una red lenta.
const INSTALL: Duration = Duration::from_secs(10 * 60);

/// Por qué no se pudo entrar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// No tiene el servidor de Trex: su sistema y su procesador, como los dice `uname`.
    Missing { system: String, machine: String },
    /// Lo tiene, pero de una versión que no se entiende con esta.
    Old(String),
    /// La contraseña o la clave no valen, o no se dio ninguna.
    Denied,
    /// La persona dijo que no al equipo nuevo, o cerró la pregunta.
    Cancelled,
    /// La clave del equipo no es la de siempre: puede ser otro haciéndose pasar por él.
    Changed,
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing { .. } => f.write_str("Este equipo no tiene el servidor de Trex."),
            Self::Old(version) if version.is_empty() => f.write_str("El servidor de Trex de ese equipo es más antiguo que esta ventana. Actualízalo."),
            Self::Old(version) => write!(f, "El servidor de Trex de ese equipo es la versión {version} y no se entiende con esta, la {}. Actualiza el más antiguo.", env!("CARGO_PKG_VERSION")),
            Self::Denied => f.write_str("El equipo no aceptó la contraseña o la clave."),
            Self::Cancelled => f.write_str("No se entró en el equipo."),
            Self::Changed => f.write_str("La identidad de ese equipo no es la de la última vez. Si lo has reinstalado o cambiado, borra su línea de tu archivo «known_hosts» y vuelve a entrar. Si no, no te conectes: puede ser otro equipo."),
            Self::Other(why) => f.write_str(why),
        }
    }
}

/// Lo último que escribió `ssh` por su salida de errores.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<String>>);

impl Said {
    fn listen(&self, errors: ChildStderr) -> tokio::task::JoinHandle<()> {
        let said = self.0.clone();
        tokio::spawn(async move {
            let (mut errors, mut piece) = (errors, [0; 1024]);
            while let Ok(read @ 1..) = errors.read(&mut piece).await {
                let mut said = said.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                said.push_str(&String::from_utf8_lossy(&piece[..read]));
                if said.len() > SAID { let from = said.ceil_char_boundary(said.len() - SAID); said.drain(..from); }
            }
        })
    }

    fn text(&self) -> String { self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() }
}

/// Por dónde van los mensajes: la entrada y la salida de `ssh`. Al soltarlo, `ssh` termina.
struct Pipe { _ssh: Child, read: BufReader<ChildStdout>, write: ChildStdin }

impl AsyncRead for Pipe {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buffer: &mut ReadBuf<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.read).poll_read(cx, buffer) }
}

impl AsyncWrite for Pipe {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> { Pin::new(&mut self.write).poll_write(cx, bytes) }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.write).poll_flush(cx) }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.write).poll_shutdown(cx) }
}

/// `ssh` listo para dar una orden en el otro equipo. No usa ninguna consola: lo que pregunte va por `questions`, y sin ellas no pregunta.
fn ssh(host: &Host, order: &str, questions: Option<(&Questions, u64)>) -> Command {
    let mut ssh = Command::new("ssh");
    ssh.args(["-T", "-x", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-o", "StrictHostKeyChecking=ask", "-o", "ClearAllForwardings=yes", "-o", "LogLevel=ERROR"]);
    if questions.is_none() { ssh.args(["-o", "BatchMode=yes"]); }
    if let Some(port) = host.port { ssh.arg("-p").arg(port.to_string()); }
    // Detrás de `--` nada puede pasar por una opción.
    ssh.arg("--").arg(&host.target).arg(order).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    if let Some((questions, attempt)) = questions { questions.lend(&mut ssh, host, attempt); }
    #[cfg(windows)]
    ssh.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    ssh
}

fn started(result: io::Result<Child>) -> Result<Child, Trouble> {
    result.map_err(|error| Trouble::Other(match error.kind() {
        io::ErrorKind::NotFound => "Falta el programa «ssh» en este equipo. En Windows está en Configuración › Sistema › Características opcionales › Cliente de OpenSSH.".into(),
        _ => format!("No se pudo usar SSH: {error}"),
    }))
}

/// Entra en el servidor de otro equipo. Si está parado, lo arranca.
pub async fn connect(host: &Host, questions: &Questions) -> Result<Client, Trouble> {
    let client = Client::over(Box::new(enter(host, questions, &remote::bridge()).await?)).await.map_err(|error| Trouble::Other(error.to_string()))?;
    let server = client.server();
    if server.protocol != PROTOCOL { return Err(Trouble::Old(server.version.clone())); }
    Ok(client)
}

/// Qué equipo es: su sistema y su procesador, como los dice `uname`.
pub async fn look(host: &Host, questions: &Questions) -> Result<(String, String), Trouble> {
    match enter(host, questions, &remote::look()).await { Err(Trouble::Missing { system, machine }) => Ok((system, machine)), Err(trouble) => Err(trouble), Ok(_) => Err(Trouble::Other("El equipo contestó algo que no se entiende.".into())) }
}

/// Da una orden y espera a su señal: desde ahí, lo que va y viene es del servidor.
async fn enter(host: &Host, questions: &Questions, order: &str) -> Result<Pipe, Trouble> {
    let attempt = questions.attempt();
    let mut child = started(ssh(host, order, Some((questions, attempt))).spawn())?;
    let (said, mut read) = (Said::default(), BufReader::new(child.stdout.take().expect("se pidió")));
    let (errors, write) = (said.listen(child.stderr.take().expect("se pidió")), child.stdin.take().expect("se pidió"));
    let mut told = Vec::new();
    // Hasta la señal, lo que llegue es de quien saluda al entrar. Mientras se escribe la contraseña no hay prisa.
    let ready = loop {
        let mut line = Vec::new();
        match (&mut read).take(SAID as u64).read_until(b'\n', &mut line).await { Ok(1..) => {} _ => break false }
        let line = String::from_utf8_lossy(&line).trim().to_string();
        if line == BRIDGE { break true; }
        told.push(line);
    };
    if !ready {
        let code = child.wait().await.ok().and_then(|status| status.code());
        let _ = tokio::time::timeout(Duration::from_secs(2), errors).await;
        let trouble = remote::explain(code, &told.join("\n"), &said.text());
        // Si se llegó a dar la orden es que se pudo entrar.
        questions.settle(host, attempt, matches!(trouble, Trouble::Missing { .. } | Trouble::Old(_)));
        return Err(if questions.declined(attempt) { Trouble::Cancelled } else { trouble });
    }
    questions.settle(host, attempt, true);
    Ok(Pipe { _ssh: child, read, write })
}

/// De dónde sale el servidor que se instala.
pub enum Package {
    /// El paquete, que se manda por SSH.
    Bytes(Vec<u8>),
    /// Lo baja el otro equipo de ahí.
    From(String),
}

/// Instala el servidor en la carpeta de la persona, o lo actualiza, y lo deja en marcha y arrancando solo. Devuelve lo que convenga saber.
pub async fn install(host: &Host, questions: &Questions, package: Package) -> Result<String, Trouble> {
    let (order, bytes) = match &package { Package::Bytes(bytes) => (remote::install(None), bytes.as_slice()), Package::From(address) => (remote::install(Some(address)), &[][..]) };
    send(host, questions, &order, bytes, INSTALL).await
}

/// Da una orden, le manda `bytes` por la entrada y espera a que acabe.
async fn send(host: &Host, questions: &Questions, order: &str, bytes: &[u8], limit: Duration) -> Result<String, Trouble> {
    let attempt = questions.attempt();
    let mut child = started(ssh(host, order, Some((questions, attempt))).spawn())?;
    let said = Said::default();
    let errors = said.listen(child.stderr.take().expect("se pidió"));
    let (mut write, mut read) = (child.stdin.take().expect("se pidió"), child.stdout.take().expect("se pidió"));
    let mut told = String::new();
    let work = async {
        // Si el otro lado se va a medias, lo que explica por qué es lo que dijo, no que se cortara.
        let (_, _) = tokio::join!(async { let _ = write.write_all(bytes).await; drop(write) }, read.read_to_string(&mut told));
        child.wait().await.ok().and_then(|status| status.code())
    };
    let code = tokio::time::timeout(limit, work).await.map_err(|_| Trouble::Other("El equipo tardó demasiado y se dejó.".into()))?;
    let _ = tokio::time::timeout(Duration::from_secs(2), errors).await;
    questions.settle(host, attempt, code == Some(0));
    if code == Some(0) { return Ok(told.trim().into()); }
    Err(if questions.declined(attempt) { Trouble::Cancelled } else { remote::explain(code, &told, &said.text()) })
}

/// Las claves que `ssh` prueba sin que nadie se lo diga, por orden.
const KEYS: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// Para entrar sin contraseña: el otro equipo apunta la clave de este entre las que pueden pasar. Si la persona no tiene ninguna, se le
/// hace una. Nunca sale de aquí más que su parte pública.
pub async fn admit(host: &Host, questions: &Questions) -> Result<(), Trouble> {
    let folder = std::env::var_os("USERPROFILE").filter(|_| cfg!(windows)).or_else(|| std::env::var_os("HOME")).map(|home| PathBuf::from(home).join(".ssh")).ok_or_else(|| Trouble::Other("No se sabe cuál es tu carpeta personal.".into()))?;
    let key = public_key(&folder).await?;
    send(host, questions, &remote::admit(), key.as_bytes(), Duration::from_secs(120)).await?;
    // Se prueba de verdad: hay equipos que no dejan entrar con claves, y claves que piden su propia frase.
    let tried = tokio::time::timeout(Duration::from_secs(40), ssh(host, "true", None).output()).await;
    if matches!(tried, Ok(Ok(tried)) if tried.status.success()) { return Ok(()); }
    Err(Trouble::Other("El equipo apuntó tu clave, pero sigue pidiendo la contraseña. Puede que no deje entrar con claves o que la tuya tenga una frase.".into()))
}

/// Deja una clave privada solo para la persona: si la carpeta se la presta a alguien más, `ssh` se niega a usarla.
#[cfg(windows)]
async fn close(key: &Path) -> io::Result<()> {
    let name = |variable| std::env::var(variable).unwrap_or_default();
    let who = format!("{}\\{}:F", name("USERDOMAIN"), name("USERNAME"));
    let done = Command::new("icacls").arg(key).args(["/inheritance:r", "/grant:r", &who, "*S-1-5-18:F"]).stdin(Stdio::null()).creation_flags(0x0800_0000).kill_on_drop(true).output().await?;
    if done.status.success() { Ok(()) } else { Err(io::Error::other(String::from_utf8_lossy(&done.stdout).trim().to_string())) }
}

async fn public_key(folder: &Path) -> Result<String, Trouble> {
    let fail = |why: String| Trouble::Other(format!("No se pudo preparar tu clave: {why}"));
    let read = |name: &str| std::fs::read_to_string(folder.join(name).with_extension("pub")).ok().and_then(|text| text.lines().next().map(|line| format!("{}\n", line.trim()))).filter(|_| folder.join(name).is_file());
    if let Some(key) = KEYS.iter().find_map(|name| read(name)) { return Ok(key); }
    std::fs::create_dir_all(folder).map_err(|error| fail(error.to_string()))?;
    let mut make = Command::new("ssh-keygen");
    make.args(["-q", "-t", "ed25519", "-N", "", "-C", "trex", "-f"]).arg(folder.join(KEYS[0])).stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    make.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let made = make.output().await.map_err(|error| fail(error.to_string()))?;
    if !made.status.success() { return Err(fail(String::from_utf8_lossy(&made.stderr).trim().into())); }
    #[cfg(windows)]
    close(&folder.join(KEYS[0])).await.map_err(|error| fail(error.to_string()))?;
    read(KEYS[0]).ok_or_else(|| fail("no apareció la parte pública.".into()))
}

/// Lo que dice el cliente cuando la conexión se corta.
pub fn lost(error: &Error) -> String { match error { Error::Closed => "Se cortó la conexión con el equipo.".into(), error => error.to_string() } }

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_key_of_the_person_is_used_and_only_made_when_there_is_none() {
        let place = tempfile::tempdir().unwrap();
        let made = public_key(&place.path().join(".ssh")).await.unwrap();
        assert!(made.starts_with("ssh-ed25519 ") && made.ends_with(" trex\n"), "{made}");
        assert_eq!(public_key(&place.path().join(".ssh")).await.unwrap(), made, "no se rehace");
        // `ssh-keygen -y` mira los permisos como `ssh`: con una clave abierta a otros se niega.
        let read = Command::new("ssh-keygen").args(["-y", "-f"]).arg(place.path().join(".ssh").join(KEYS[0])).stdin(Stdio::null()).output().await.unwrap();
        assert!(read.status.success() && made.starts_with(String::from_utf8_lossy(&read.stdout).split(" trex").next().unwrap().trim()), "{}", String::from_utf8_lossy(&read.stderr));
        let old = place.path().join("otra");
        std::fs::create_dir(&old).unwrap();
        for (name, text) in [("id_rsa", "secreta"), ("id_rsa.pub", "ssh-rsa AAAA yo@pc\n"), ("id_ed25519.pub", "suelta, sin la suya")] { std::fs::write(old.join(name), text).unwrap(); }
        assert_eq!(public_key(&old).await.unwrap(), "ssh-rsa AAAA yo@pc\n");
    }
}
