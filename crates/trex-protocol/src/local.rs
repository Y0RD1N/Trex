//! Por dónde se habla con el servidor dentro del equipo: un socket Unix o, en Windows, una tubería
//! con nombre. En los dos casos se llega por `server.sock`, en la carpeta de datos.
//!
//! Solo entra la persona dueña del servidor. En Unix lo garantizan los permisos de la carpeta y del
//! socket; en Windows, los de la tubería, que además tiene un nombre imposible de adivinar para que
//! nadie pueda ocuparlo antes.
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncRead, AsyncWrite};

pub use system::private_dir;

const SOCKET: &str = "server.sock";
/// Lo tiene cogido el servidor en marcha. El sistema lo suelta aunque el proceso muera de golpe.
const LOCK: &str = "server.lock";

/// Por donde van los mensajes: el socket, la tubería o cualquier otra conexión (SSH, una prueba).
pub trait Wire: AsyncRead + AsyncWrite + Send + Unpin + 'static {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin + 'static> Wire for T {}

pub type Stream = Box<dyn Wire>;

/// Donde escucha un servidor. Mientras exista, nadie más puede escuchar en la misma carpeta.
pub struct Listener {
    system: system::Listener,
    path: PathBuf,
    _lock: File,
}

impl Listener {
    /// Falla con `AddrInUse` si ya hay un servidor en marcha. Lo que dejó uno que murió de golpe se
    /// sustituye.
    pub async fn bind(data_dir: &Path) -> io::Result<Self> {
        system::private_dir(data_dir)?;
        let lock = File::options().create(true).truncate(false).write(true).open(data_dir.join(LOCK))?;
        match lock.try_lock() {
            Err(TryLockError::WouldBlock) => return Err(busy()),
            // Hay sistemas de archivos sin candados: queda la pregunta de abajo.
            Ok(()) | Err(TryLockError::Error(_)) => {}
        }
        let path = data_dir.join(SOCKET);
        if path.symlink_metadata().is_ok() {
            if system::connect(&path).await.is_ok() { return Err(busy()); }
            std::fs::remove_file(&path)?;
        }
        Ok(Self { system: system::Listener::bind(&path)?, path, _lock: lock })
    }

    /// Se puede abandonar a medias sin perder a nadie.
    pub async fn accept(&mut self) -> io::Result<Stream> { Ok(Box::new(self.system.accept().await?)) }
}

impl Drop for Listener {
    fn drop(&mut self) { let _ = std::fs::remove_file(&self.path); }
}

/// La carpeta de datos de la app de escritorio con ese identificador. Su servidor tiene la suya dentro, en `server`.
pub fn desktop_data(id: &str) -> Option<PathBuf> {
    let folder = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let base = if cfg!(windows) { folder("APPDATA") } else if cfg!(target_os = "macos") { folder("HOME").map(|home| home.join("Library/Application Support")) }
        else { folder("XDG_DATA_HOME").or_else(|| folder("HOME").map(|home| home.join(".local/share"))) };
    base.map(|base| base.join(id))
}

/// Conecta con el servidor de esa carpeta. `NotFound` o `ConnectionRefused` significan que no lo hay.
pub async fn connect(data_dir: &Path) -> io::Result<Stream> { Ok(Box::new(system::connect(&data_dir.join(SOCKET)).await?)) }

fn busy() -> io::Error { io::Error::new(io::ErrorKind::AddrInUse, "Ya hay un servidor de Trex en marcha con esta carpeta de datos.") }

#[cfg(unix)]
mod system {
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::path::Path;

    use tokio::net::{UnixListener, UnixStream};

    pub struct Listener(UnixListener);

    impl Listener {
        pub fn bind(path: &Path) -> io::Result<Self> {
            let listener = UnixListener::bind(path).map_err(|error| match error.kind() {
                // Los sockets no admiten rutas de más de un centenar de letras.
                io::ErrorKind::InvalidInput => io::Error::new(error.kind(), format!("La ruta {} es demasiado larga para un socket.", path.display())),
                _ => error,
            })?;
            std::fs::set_permissions(path, PermissionsExt::from_mode(0o600))?;
            Ok(Self(listener))
        }

        pub async fn accept(&mut self) -> io::Result<UnixStream> { Ok(self.0.accept().await?.0) }
    }

    pub async fn connect(path: &Path) -> io::Result<UnixStream> { UnixStream::connect(path).await }

    /// Crea la carpeta si falta y la deja cerrada a los demás.
    pub fn private_dir(dir: &Path) -> io::Result<()> {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        if std::fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, PermissionsExt::from_mode(0o700))?;
        }
        Ok(())
    }
}

#[cfg(windows)]
mod system {
    use std::hash::{BuildHasher, RandomState};
    use std::io;
    use std::path::Path;
    use std::time::Duration;

    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{LocalFree, ERROR_PIPE_BUSY};
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    const PREFIX: &str = r"\\.\pipe\trex-server-";
    /// Control total para el dueño (`OW`) y para el sistema (`SY`); los demás no pueden ni leer, que
    /// es lo que Windows permite si no se dice nada.
    const OWNER_ONLY: &str = "D:P(A;;GA;;;OW)(A;;GA;;;SY)";

    pub struct Listener {
        name: String,
        /// La que espera al próximo cliente. Siempre hay una, así nadie encuentra la tubería cerrada.
        next: NamedPipeServer,
    }

    impl Listener {
        /// `server.sock` es aquí un archivo de texto con el nombre de la tubería. Las semillas de
        /// `RandomState` salen del generador del sistema.
        pub fn bind(path: &Path) -> io::Result<Self> {
            let name = format!("{PREFIX}{:016x}{:016x}", RandomState::new().hash_one(1), RandomState::new().hash_one(2));
            let next = create(&name, true)?;
            std::fs::write(path, &name)?;
            Ok(Self { name, next })
        }

        pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
            // Aunque el cliente se haya ido ya, esta tubería no sirve para el siguiente.
            let connected = self.next.connect().await;
            let next = create(&self.name, false)?;
            let pipe = std::mem::replace(&mut self.next, next);
            connected.map(|()| pipe)
        }
    }

    fn create(name: &str, first: bool) -> io::Result<NamedPipeServer> {
        let text: Vec<u16> = OWNER_ONLY.encode_utf16().chain([0]).collect();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: `text` termina en cero y `descriptor` recibe memoria que se libera más abajo.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut descriptor, std::ptr::null_mut())
        };
        if made == 0 { return Err(io::Error::last_os_error()); }
        let mut attributes =
            SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 };
        let mut options = ServerOptions::new();
        options.first_pipe_instance(first).reject_remote_clients(true);
        // SAFETY: `attributes` y su descriptor viven hasta después de la llamada, que los copia.
        let pipe = unsafe { options.create_with_security_attributes_raw(name, (&raw mut attributes).cast()) };
        // SAFETY: lo reservó la conversión de arriba y ya no se usa.
        unsafe { LocalFree(descriptor) };
        pipe
    }

    pub async fn connect(path: &Path) -> io::Result<NamedPipeClient> {
        let name = std::fs::read_to_string(path)?;
        // Un archivo manipulado podría mandarnos a la tubería de otro equipo.
        if !name.starts_with(PREFIX) || name[PREFIX.len()..].contains('\\') { return Err(io::ErrorKind::NotFound.into()); }
        loop {
            match ClientOptions::new().open(&name) {
                // Todas ocupadas: el servidor está abriendo otra. El límite de tiempo lo pone quien llama.
                Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => tokio::time::sleep(Duration::from_millis(20)).await,
                other => return other,
            }
        }
    }

    /// La carpeta de datos cuelga del perfil de la persona, que Windows ya cierra a los demás.
    pub fn private_dir(dir: &Path) -> io::Result<()> { std::fs::create_dir_all(dir) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn echo_once(listener: &mut Listener) {
        let mut stream = listener.accept().await.unwrap();
        let mut byte = [0];
        stream.read_exact(&mut byte).await.unwrap();
        stream.write_all(&byte).await.unwrap();
    }

    async fn ask(dir: &Path) -> u8 {
        let mut stream = connect(dir).await.unwrap();
        stream.write_all(&[7]).await.unwrap();
        let mut byte = [0];
        stream.read_exact(&mut byte).await.unwrap();
        byte[0]
    }

    #[tokio::test]
    async fn a_live_server_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Listener::bind(dir.path()).await.unwrap();
        assert_eq!(Listener::bind(dir.path()).await.err().unwrap().kind(), io::ErrorKind::AddrInUse);
        let ((), answer) = tokio::join!(echo_once(&mut first), ask(dir.path()));
        assert_eq!(answer, 7, "el primero sigue atendiendo");
        drop(first);
        assert!(!dir.path().join(SOCKET).exists());
        Listener::bind(dir.path()).await.unwrap();
    }

    #[tokio::test]
    async fn what_a_crash_left_behind_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let listener = Listener::bind(dir.path()).await.unwrap();
        // Un cierre brusco no borra el socket: se guarda y se vuelve a poner.
        let aside = dir.path().join("aparte");
        std::fs::rename(dir.path().join(SOCKET), &aside).unwrap();
        drop(listener);
        std::fs::rename(&aside, dir.path().join(SOCKET)).unwrap();
        let error = connect(dir.path()).await.err().unwrap();
        assert!(matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused), "{error:?}");
        let mut again = Listener::bind(dir.path()).await.unwrap();
        let ((), answer) = tokio::join!(echo_once(&mut again), ask(dir.path()));
        assert_eq!(answer, 7);
    }

    #[tokio::test]
    async fn without_a_server_there_is_nothing_to_connect_to() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(connect(dir.path()).await.err().unwrap().kind(), io::ErrorKind::NotFound);
        assert_eq!(connect(&dir.path().join("ni la carpeta")).await.err().unwrap().kind(), io::ErrorKind::NotFound);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_the_owner_can_reach_the_socket() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("datos");
        std::fs::create_dir(&data).unwrap();
        std::fs::set_permissions(&data, PermissionsExt::from_mode(0o755)).unwrap();
        let _listener = Listener::bind(&data).await.unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&data), mode(&data.join(SOCKET))), (0o700, 0o600));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_tampered_address_never_leaves_this_computer() {
        let dir = tempfile::tempdir().unwrap();
        for name in [r"\\otro\pipe\trex-server-1", r"\\.\pipe\trex-server-..\..\otro", ""] {
            std::fs::write(dir.path().join(SOCKET), name).unwrap();
            assert_eq!(connect(dir.path()).await.err().unwrap().kind(), io::ErrorKind::NotFound, "{name}");
        }
    }
}
