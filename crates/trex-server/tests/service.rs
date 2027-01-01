//! Instalar y quitar el servicio en Linux con un `systemctl` y un `loginctl` de mentira, que apuntan lo que se
//! les pide. La carpeta personal es una temporal: no se toca el inicio de sesión de nadie.
#![cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};

struct Home { folder: tempfile::TempDir, demo: Option<Child> }

impl Drop for Home { fn drop(&mut self) { if let Some(demo) = &mut self.demo { let _ = demo.kill(); let _ = demo.wait(); } } }

fn text(bytes: &[u8]) -> String { String::from_utf8_lossy(bytes).trim_end().into() }

impl Home {
    /// `systemctl` y `loginctl` son estos guiones. Lo que se les pide queda en `pedido.txt`.
    fn new(systemctl: &str, loginctl: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        for (name, body) in [("systemctl", systemctl), ("loginctl", loginctl)] {
            let path = folder.path().join("con 100% espacios").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("#!/bin/sh\necho \"{name} $*\" >> \"$HOME/pedido.txt\"\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self { folder, demo: None }
    }

    /// El servicio arranca de verdad el servidor; aquí ya hay uno contestando, como si lo hubiera hecho.
    fn with_a_server(mut self) -> Self {
        self.demo = Some(self.command(&["demo", "--data-dir"]).arg(self.data()).stdout(Stdio::null()).spawn().unwrap());
        while !self.run(&["status"]).status.success() { std::thread::sleep(std::time::Duration::from_millis(50)); }
        self
    }

    fn data(&self) -> PathBuf { self.folder.path().join(".local/share/trex-server") }
    fn unit(&self) -> PathBuf { self.folder.path().join(".config/systemd/user/trex-server.service") }
    fn path(&self) -> String { format!("{}/con 100% espacios:/usr/bin:/bin", self.folder.path().display()) }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trex-server"));
        command.args(args).env_clear().env("HOME", self.folder.path()).env("PATH", self.path()).env("USER", "pi").stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output { self.command(args).output().unwrap() }
    fn asked(&self) -> String { std::fs::read_to_string(self.folder.path().join("pedido.txt")).unwrap_or_default() }
}

#[test]
fn the_unit_is_written_enabled_and_removed() {
    let home = Home::new("", "").with_a_server();
    let output = home.run(&["service", "install"]);
    let said = text(&output.stdout);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(said.contains("Instalado") && said.contains("No se ven claude ni codex"), "{said}");
    let unit = std::fs::read_to_string(home.unit()).unwrap();
    assert!(unit.contains(&format!("\"PATH={}\"", home.path().replace('%', "%%"))), "{unit}");
    assert!(unit.contains(" run\n") && !unit.contains("TREX_DATA_DIR"), "{unit}");
    // Con uno ya en marcha no se arranca otro encima.
    assert_eq!(home.asked(), "systemctl --user daemon-reload\nsystemctl --user enable trex-server\nloginctl --no-ask-password enable-linger pi\n");
    let status: serde_json::Value = serde_json::from_slice(&home.run(&["service", "status", "--json"]).stdout).unwrap();
    assert_eq!((&status["installed"], &status["running"], &status["lingers"]), (&true.into(), &true.into(), &false.into()));

    let busy = home.run(&["service", "uninstall"]);
    assert!(!busy.status.success() && text(&busy.stderr).contains("2 chats trabajando"), "{}", text(&busy.stderr));
    assert!(home.unit().is_file());
    assert!(home.run(&["stop"]).status.success());
    assert!(home.run(&["service", "uninstall"]).status.success());
    assert!(!home.unit().exists() && home.data().is_dir(), "los datos se quedan");
    assert!(home.asked().ends_with("systemctl --user disable --now trex-server\nsystemctl --user daemon-reload\n"), "{}", home.asked());
    assert!(text(&home.run(&["service", "uninstall"]).stdout).contains("no estaba instalado"));
}

#[test]
fn a_denied_linger_is_explained_with_the_exact_order() {
    let home = Home::new("", "echo 'Could not enable linger: Access denied' >&2; exit 1").with_a_server();
    let output = home.run(&["service", "install"]);
    assert!(output.status.success(), "sin ese permiso el servicio también queda instalado");
    assert!(text(&output.stdout).contains("Ejecuta una vez: sudo loginctl enable-linger pi"), "{}", text(&output.stdout));
    assert!(text(&home.run(&["service", "status"]).stdout).contains("sudo loginctl enable-linger pi"));
}

#[test]
fn a_failed_installation_leaves_nothing() {
    for (systemctl, explained) in [
        ("echo 'Failed to connect to bus: No medium found' >&2; exit 1", "Entra directamente con tu usuario"),
        ("echo 'System has not been booted with systemd as init system (PID 1).' >&2; exit 1", "no arranca con systemd"),
        ("echo 'Unit is masked.' >&2; exit 1", "Unit is masked."),
    ] {
        let home = Home::new(systemctl, "");
        let output = home.run(&["service", "install"]);
        assert_eq!((output.status.code(), text(&output.stderr).contains(explained)), (Some(1), true), "{}", text(&output.stderr));
        assert!(!home.unit().exists());
    }
}
