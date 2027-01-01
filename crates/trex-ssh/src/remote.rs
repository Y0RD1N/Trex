//! Lo que se pide al otro equipo y cómo se entiende lo que contesta. Es `sh` de siempre: vale con cualquier intérprete de la persona.
use crate::Trouble;

/// Con esto dice el guion que no hay servidor. Detrás van el sistema y el procesador.
const MISSING: &str = "TREX-FALTA";
/// El código de salida que le acompaña.
const ABSENT: i32 = 44;
/// El de `trex-server` ante una orden que no conoce.
const UNKNOWN: i32 = 2;

/// El guion entre comillas simples: el intérprete de la persona no toca nada de lo que lleva dentro.
fn order(script: &str) -> String { debug_assert!(!script.contains('\'')); format!("exec sh -c '{}'", script.trim()) }

/// El servidor de la persona: donde lo deja la instalación o donde lo encuentre su PATH.
const FIND: &str = r#"T="$HOME/.local/bin/trex-server"; [ -x "$T" ] || T=$(command -v trex-server)"#;

/// Solo dice qué equipo es.
pub fn look() -> String { order(&format!(r#"echo "{MISSING} $(uname -s) $(uname -m)"; exit {ABSENT}"#)) }

pub fn bridge() -> String { order(&format!(r#"{FIND} || {{ echo "{MISSING} $(uname -s) $(uname -m)"; exit {ABSENT}; }}; exec "$T" bridge"#)) }

/// Deja el servidor en `~/.local/bin` y arrancando solo. El paquete llega por la entrada o, con `address`, lo baja el propio equipo. Antes
/// de cambiar nada se prueba que el programa nuevo funciona allí.
///
/// El servicio se queda con el PATH de quien lo instala, y por SSH es uno mínimo: se pregunta el de verdad al intérprete de la persona,
/// que es donde suelen estar `claude` y `codex`.
pub fn install(address: Option<&str>) -> String {
    let fetch = match address {
        Some(address) => { debug_assert!(!address.contains(['\'', '"', '$', '`', '\\'])); format!(r#"if command -v curl >/dev/null; then curl -fsSL "{address}"; else wget -qO- "{address}"; fi >"$N/p" || {{ echo "No se pudo descargar el servidor desde ese equipo." >&2; exit 1; }}"#) }
        None => r#"cat >"$N/p""#.into(),
    };
    order(&format!(r#"
set -e; umask 077; B="$HOME/.local/bin"; mkdir -p "$B"; N=$(mktemp -d "$B/.trex-XXXXXX"); trap "rm -rf \"$N\"" EXIT
{fetch}
tar -xzf "$N/p" -C "$N"; chmod 755 "$N/trex-server"
"$N/trex-server" --version >/dev/null || {{ echo "El servidor de Trex no funciona en ese equipo: $(uname -s) $(uname -m)." >&2; exit 1; }}
if [ -x "$B/trex-server" ]; then "$B/trex-server" stop --now >/dev/null 2>&1 || true; fi
mv -f "$N/trex-server" "$B/trex-server"
P=$("${{SHELL:-sh}}" -lic "printf \"\nTREX-PATH:%s\n\" \"\$PATH\"" 2>/dev/null </dev/null | sed -n "s/^TREX-PATH://p") || true
PATH="$B:${{P:-$PATH}}" "$B/trex-server" service install"#))
}

/// Apunta una clave pública, que llega por la entrada, entre las que pueden entrar. Si ya estaba no la repite.
pub fn admit() -> String { order(r#"set -e; umask 077; mkdir -p "$HOME/.ssh"; F="$HOME/.ssh/authorized_keys"; K=$(head -n 1); [ -n "$K" ]; touch "$F"; grep -qxF -e "$K" "$F" || { [ -z "$(tail -c 1 "$F")" ] || echo >> "$F"; printf "%s\n" "$K" >> "$F"; }"#) }

/// Por qué no se pudo, a partir del código de salida, de lo que dijo el guion y de lo que dijo `ssh`.
pub fn explain(code: Option<i32>, told: &str, said: &str) -> Trouble {
    if let Some(found) = told.lines().find_map(|line| line.trim().strip_prefix(MISSING)) {
        let mut words = found.split_whitespace().map(String::from);
        return Trouble::Missing { system: words.next().unwrap_or_default(), machine: words.next().unwrap_or_default() };
    }
    let has = |text: &str| said.contains(text);
    if has("REMOTE HOST IDENTIFICATION HAS CHANGED") { return Trouble::Changed; }
    if has("Host key verification failed") { return Trouble::Cancelled; }
    if has("Permission denied") || has("Too many authentication failures") || has("No more authentication methods") { return Trouble::Denied; }
    if code == Some(UNKNOWN) && has("«bridge»") { return Trouble::Old(String::new()); }
    for (known, why) in [
        ("Could not resolve hostname", "No se encuentra ese equipo. Mira que el nombre esté bien y que los dos estéis en la misma red."),
        ("Connection refused", "Ese equipo no acepta SSH. Actívalo en él y vuelve a intentarlo."),
        ("Connection timed out", "El equipo no contesta. Mira que esté encendido y en la misma red."),
        ("Operation timed out", "El equipo no contesta. Mira que esté encendido y en la misma red."),
        ("No route to host", "El equipo no contesta. Mira que esté encendido y en la misma red."),
        ("Network is unreachable", "No hay conexión con la red de ese equipo."),
    ] { if has(known) { return Trouble::Other(why.into()); } }
    // Lo último que se dijo es lo que mejor lo explica.
    let last = [said, told].into_iter().find_map(|text| text.lines().map(str::trim).rfind(|line| !line.is_empty()));
    Trouble::Other(last.map_or_else(|| "El equipo cerró la conexión sin decir por qué.".into(), String::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ssh_says_becomes_something_to_do() {
        let other = |said: &str| match explain(Some(255), "", said) { Trouble::Other(why) => why, trouble => format!("{trouble:?}") };
        assert_eq!(explain(Some(44), "Bienvenido\nTREX-FALTA Linux aarch64\n", ""), Trouble::Missing { system: "Linux".into(), machine: "aarch64".into() });
        assert_eq!(explain(Some(255), "", "pi@casa: Permission denied (publickey,password)."), Trouble::Denied);
        assert_eq!(explain(Some(255), "", "@@@\n@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\n@@@\nHost key verification failed."), Trouble::Changed);
        assert_eq!(explain(Some(2), "", "No existe la orden «bridge». Las ves todas con «trex-server --help»."), Trouble::Old(String::new()));
        assert!(other("ssh: Could not resolve hostname casa: Name or service not known").contains("No se encuentra"));
        assert!(other("ssh: connect to host casa port 22: Connection refused").contains("no acepta SSH"));
        assert_eq!(other("aviso\nTrex no se usa como administrador (root)\n"), "Trex no se usa como administrador (root)");
        assert!(other("").contains("sin decir por qué"));
    }

    /// Los guiones se prueban con un `sh` de verdad y una carpeta personal de mentira.
    #[cfg(unix)]
    mod with_sh {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::path::Path;
        use std::process::{Command, Output};

        fn run(home: &Path, order: &str, input: &[u8]) -> Output {
            use std::io::Write;
            let mut child = Command::new("sh").arg("-c").arg(order).env("HOME", home).env("SHELL", "sh").env("PATH", "/usr/bin:/bin").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(input).unwrap();
            child.wait_with_output().unwrap()
        }

        fn program(path: &Path, says: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("#!/bin/sh\n{says}\n")).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn package(folder: &Path, says: &str) -> Vec<u8> {
            program(&folder.join("trex-server"), says);
            let packed = Command::new("tar").args(["-czf", "-", "-C"]).arg(folder).arg("trex-server").output().unwrap();
            packed.stdout
        }

        #[test]
        fn without_a_server_it_says_which_computer_it_is() {
            let home = tempfile::tempdir().unwrap();
            let done = run(home.path(), &bridge(), b"");
            assert!(matches!(explain(done.status.code(), &String::from_utf8_lossy(&done.stdout), ""), Trouble::Missing { system, machine } if !system.is_empty() && !machine.is_empty()));
            program(&home.path().join(".local/bin/trex-server"), "echo soy $1");
            assert_eq!(run(home.path(), &bridge(), b"").stdout, b"soy bridge\n");
        }

        #[test]
        fn a_key_is_written_down_once_and_keeps_the_others() {
            let home = tempfile::tempdir().unwrap();
            let file = home.path().join(".ssh/authorized_keys");
            for _ in 0..2 { assert!(run(home.path(), &admit(), b"ssh-ed25519 AAAA yo@pc\n").status.success()); }
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "ssh-ed25519 AAAA yo@pc\n");
            // Un archivo escrito a mano puede acabar sin salto de línea.
            std::fs::write(&file, "ssh-rsa BBBB otra").unwrap();
            assert!(run(home.path(), &admit(), b"ssh-ed25519 AAAA yo@pc\n").status.success());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "ssh-rsa BBBB otra\nssh-ed25519 AAAA yo@pc\n");
            assert_eq!(std::fs::metadata(home.path().join(".ssh")).unwrap().permissions().mode() & 0o777, 0o700);
            assert!(!run(home.path(), &admit(), b"").status.success());
        }

        #[test]
        fn a_program_that_does_not_run_there_changes_nothing() {
            let (home, packed) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let place = home.path().join(".local/bin/trex-server");
            program(&place, "echo el de antes");
            let done = run(home.path(), &install(None), &package(packed.path(), "exit 3"));
            assert!(!done.status.success() && String::from_utf8_lossy(&done.stderr).contains("no funciona en ese equipo"));
            assert!(std::fs::read_to_string(&place).unwrap().contains("el de antes"));
            let done = run(home.path(), &install(None), &package(packed.path(), "echo \"$1 $2 $PATH\""));
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
            let said = String::from_utf8_lossy(&done.stdout).into_owned();
            assert!(said.starts_with(&format!("service install {}/.local/bin:", home.path().display())), "{said}");
            assert_eq!(std::fs::read_dir(home.path().join(".local/bin")).unwrap().count(), 1, "no deja nada a medias");
        }
    }
}
