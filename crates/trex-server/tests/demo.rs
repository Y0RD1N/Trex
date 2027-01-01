//! Todas las órdenes contra el servidor inventado, con el programa de verdad y por el socket de verdad.
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::num::NonZero;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, PtySize};
use serde_json::Value;

const PATIENCE: Duration = Duration::from_secs(30);

struct Demo { folder: tempfile::TempDir, process: Child }

impl Drop for Demo { fn drop(&mut self) { let _ = self.process.kill(); let _ = self.process.wait(); } }

fn trex(folder: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_trex-server")).args(args).env("TREX_DATA_DIR", folder).stdin(Stdio::null()).output().unwrap()
}

fn text(bytes: &[u8]) -> String { String::from_utf8_lossy(bytes).trim_end().replace("\r\n", "\n") }

impl Demo {
    fn start() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let process = Command::new(env!("CARGO_BIN_EXE_trex-server")).arg("demo").arg("--data-dir").arg(folder.path())
            .stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
        let demo = Self { folder, process };
        let started = Instant::now();
        while !trex(demo.folder.path(), &["status"]).status.success() {
            assert!(started.elapsed() < PATIENCE, "el demo no contesta");
            std::thread::sleep(Duration::from_millis(50));
        }
        demo
    }

    fn says(&self, args: &[&str]) -> String {
        let output = trex(self.folder.path(), args);
        assert!(output.status.success(), "{args:?}: {}", text(&output.stderr));
        text(&output.stdout)
    }

    fn json(&self, args: &[&str]) -> Value { serde_json::from_str(&self.says(&[args, &["--json"]].concat())).unwrap() }

    fn fails(&self, args: &[&str], code: i32) -> String {
        let output = trex(self.folder.path(), args);
        assert_eq!(output.status.code(), Some(code), "{args:?}: {}", text(&output.stdout));
        text(&output.stderr)
    }

    fn ended(&mut self) -> bool {
        let started = Instant::now();
        while started.elapsed() < PATIENCE {
            if let Some(status) = self.process.try_wait().unwrap() { return status.success(); }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

#[test]
fn every_order_works_from_start_to_stop() {
    let mut demo = Demo::start();

    let status = demo.says(&["status"]);
    assert!(status.contains("en marcha en frambuesa") && status.contains("activadas en http://10.8.0.1:7340/") && status.contains("1 te espera, 2 trabajando"), "{status}");
    let status = demo.json(&["status"]);
    assert_eq!((&status["version"], &status["sessions"]["working"], &status["remote"]["running"]), (&env!("CARGO_PKG_VERSION").into(), &2.into(), &true.into()));

    let folder = demo.folder.path().join("mi proyecto");
    std::fs::create_dir(&folder).unwrap();
    assert!(demo.says(&["projects", "add", folder.to_str().unwrap(), "--name", "Prueba"]).starts_with("Añadido: Prueba"));
    assert!(demo.fails(&["projects", "add", "no-existe"], 1).contains("no existe"));
    assert_eq!(demo.json(&["projects"]).as_array().unwrap().len(), 5);
    let removed = demo.says(&["projects", "remove", "Prueba"]);
    assert!(removed.contains("ya no está en la lista") && removed.contains("mi proyecto"), "{removed}");
    assert!(folder.is_dir());
    assert!(demo.fails(&["projects", "remove", "Prueba"], 1).contains("trex-server projects"));
    let projects = demo.says(&["projects"]);
    assert!(projects.starts_with("Id   Proyecto  Chats  Carpeta\np-1  mangi     2      /home/pi/proyectos/mangi"), "{projects}");

    assert!(demo.says(&["devices"]).contains("d-7f3a  iPhone de Ana"));
    assert!(demo.says(&["revoke", "d-7"]).starts_with("Desvinculado: iPhone de Ana."));
    assert_eq!(demo.json(&["devices"]).as_array().unwrap().len(), 1);
    demo.fails(&["revoke", "d-7"], 1);

    let code = demo.json(&["pair"]);
    assert_eq!(code["url"], format!("http://10.8.0.1:7340/#pair={}", code["code"].as_str().unwrap()));
    assert!(demo.says(&["pair"]).contains("escribe el código K7Q4MX"), "sin terminal no se queda esperando");

    assert!(demo.says(&["sessions"]).contains("te espera   Arregla el visor"));
    assert_eq!(demo.says(&["logs", "-n", "2"]).lines().count(), 2);
    assert_eq!(demo.json(&["logs", "-n", "3"]).as_array().unwrap().len(), 3);
    assert!(demo.fails(&[], 1).contains("ssh -t"), "la interfaz sin terminal explica cómo abrirla");

    assert_eq!(demo.says(&["stop"]), "El servidor se ha parado.", "espera a los chats que trabajan");
    assert!(demo.ended());
    assert!(demo.fails(&["status"], 3).contains("No hay ningún servidor"));
    let error = trex(demo.folder.path(), &["status", "--json"]);
    assert!(serde_json::from_slice::<Value>(&error.stdout).unwrap()["error"].is_string());
}

#[test]
fn stopping_now_does_not_wait() {
    let mut demo = Demo::start();
    let started = Instant::now();
    demo.says(&["stop", "--now"]);
    assert!(demo.ended() && started.elapsed() < Duration::from_secs(10));
}

#[test]
fn two_servers_cannot_share_a_folder() {
    let demo = Demo::start();
    assert!(!demo.fails(&["demo"], 1).is_empty());
    demo.says(&["status"]);
}

#[test]
fn what_needs_no_server_works_without_one() {
    let folder = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| { let output = trex(folder.path(), args); (output.status.code(), text(&output.stdout), text(&output.stderr)) };
    assert_eq!(run(&["--version"]), (Some(0), concat!("trex-server ", env!("CARGO_PKG_VERSION")).into(), String::new()));
    assert!(run(&["--help"]).1.contains("trex-server pair"));
    let (code, _, error) = run(&["estado"]);
    assert_eq!((code, error.contains("«estado»")), (Some(2), true));
    assert_eq!(run(&["stop"]).0, Some(3));
    assert_eq!(run(&["logs"]).0, Some(3));
    // Parado, el registro se lee del archivo.
    std::fs::write(folder.path().join("server.log"), "una\ndos\ntres\n").unwrap();
    let (code, log, error) = run(&["logs", "-n", "2"]);
    assert_eq!((code, log.as_str(), error.contains("no está en marcha")), (Some(0), "dos\ntres", true));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1, "preguntar no crea nada");
}

fn cells(count: u16) -> NonZero<u16> { NonZero::new(count).unwrap() }

/// La interfaz en una terminal de verdad, con lo que se ve en ella.
struct Terminal {
    screen: Arc<Mutex<vt100::Parser>>,
    keyboard: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    master: Box<dyn portable_pty::MasterPty + Send>,
}

impl Drop for Terminal { fn drop(&mut self) { let _ = self.child.kill(); } }

impl Terminal {
    const SIZE: PtySize = PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 };

    fn open(folder: &Path) -> Self {
        let pair = portable_pty::native_pty_system().openpty(Self::SIZE).unwrap();
        let mut program = CommandBuilder::new(env!("CARGO_BIN_EXE_trex-server"));
        program.args([OsStr::new("--data-dir"), folder.as_os_str()]);
        program.env("TERM", "xterm-256color");
        let child = pair.slave.spawn_command(program).unwrap();
        drop(pair.slave);
        let screen = Arc::new(Mutex::new(vt100::Parser::new(cells(Self::SIZE.rows), cells(Self::SIZE.cols), 0)));
        let keyboard = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let mut output = pair.master.try_clone_reader().unwrap();
        std::thread::spawn({
            let (screen, keyboard) = (screen.clone(), keyboard.clone());
            move || {
                let mut bytes = [0; 4096];
                while let Ok(read @ 1..) = output.read(&mut bytes) {
                    // Windows no enseña nada hasta que la terminal le dice dónde está el cursor.
                    if bytes[..read].windows(4).any(|four| four == b"\x1b[6n") { let _ = keyboard.lock().unwrap().write_all(b"\x1b[1;1R"); }
                    screen.lock().unwrap().process(&bytes[..read]);
                }
            }
        });
        Self { screen, keyboard, child, master: pair.master }
    }

    fn press(&self, keys: &str) {
        let mut keyboard = self.keyboard.lock().unwrap();
        keyboard.write_all(keys.as_bytes()).unwrap();
        keyboard.flush().unwrap();
    }

    fn shows(&self, expected: &str) -> String {
        let started = Instant::now();
        loop {
            let seen = self.screen.lock().unwrap().screen().contents();
            if seen.contains(expected) { return seen; }
            assert!(started.elapsed() < PATIENCE, "no aparece «{expected}»:\n{seen}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn the_interface_works_in_a_real_terminal() {
    let demo = Demo::start();
    let mut terminal = Terminal::open(demo.folder.path());
    let state = terminal.shows("Puedes cerrar esta pantalla");
    assert!(state.contains("frambuesa") && state.contains("▀▀▀") && state.contains("servidor 46 MB") && state.contains("Automático"), "{state}");
    assert!(!state.contains('\u{fffd}'), "los acentos y los bloques llegan enteros:\n{state}");

    terminal.press("2");
    terminal.shows("10.8.0.1");
    terminal.press("3");
    terminal.press("\r");
    let code = terminal.shows("▄▄▄");
    assert!(code.contains('█'), "{code}");
    // Las flechas, que cada sistema manda a su manera.
    terminal.press("\x1b[C");
    terminal.shows("conectado ahora");

    // Al cambiar el tamaño se vuelve a dibujar entera.
    terminal.screen.lock().unwrap().screen_mut().set_size(cells(34), cells(110));
    terminal.master.resize(PtySize { rows: 34, cols: 110, ..Terminal::SIZE }).unwrap();
    // Se espera a verlo: en Unix, crossterm guarda para luego la tecla que llega a la vez que el cambio.
    terminal.shows("1 Estado  2 Conexiones");
    terminal.press("1");
    terminal.shows("Puedes cerrar esta pantalla");

    terminal.press("q");
    let started = Instant::now();
    while terminal.child.try_wait().unwrap().is_none() {
        assert!(started.elapsed() < PATIENCE, "la interfaz no se cierra");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(demo.json(&["status"])["host"], "frambuesa", "el servidor sigue");
}
