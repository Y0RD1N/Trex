//! Lo que se escribe detrás de `trex-server`. Aquí solo se entiende; hacerlo es cosa de `cli`.
use std::ffi::OsString;
use std::path::PathBuf;

pub const HELP: &str = "\
Trex en segundo plano, sin ventana.

  trex-server                       Abre la interfaz: conexiones, móviles, proyectos y chats

  trex-server status                Qué hay en marcha
  trex-server pair                  Código y QR para vincular un móvil
  trex-server devices               Móviles vinculados
  trex-server revoke <id>           Desvincula uno
  trex-server projects              Proyectos
  trex-server projects add <carpeta> [--name <nombre>]
  trex-server projects remove <id>  Lo quita de la lista, sin borrar su carpeta
  trex-server sessions              Chats abiertos
  trex-server logs [-n <líneas>]    Lo último que apuntó el servidor

  trex-server run                   El servidor, en esta misma terminal
  trex-server stop [--now]          Lo para. Sin --now espera a que terminen los chats
  trex-server service install       Lo arranca ahora y, desde entonces, arranca solo
  trex-server service uninstall     Que deje de hacerlo. Tus datos se quedan
  trex-server service status

Con cualquiera:
  --data-dir <carpeta>              Otra carpeta de datos, también con TREX_DATA_DIR
  --json                            La respuesta en JSON, para programas

Termina con 0 si va bien, 1 si falla, 2 si la orden está mal escrita y 3 si no hay servidor en marcha.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub data: Option<PathBuf>,
    /// Las carpetas del Trex de escritorio con este identificador. La usa él; no sale en la ayuda.
    pub desktop: Option<String>,
    /// Lo arranca la ventana de Trex: le espera a ella y termina solo cuando ya no hace falta. No sale en la ayuda.
    pub for_window: bool,
    /// Los datos del escritorio son suyos: la ventana solo es una cara.
    pub own: bool,
    pub json: bool,
    pub order: Order,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    Screen,
    Run,
    /// Lo deja en marcha y vuelve. La da la ventana de Trex; no sale en la ayuda.
    Start,
    /// Une lo que llega por esta conexión con el servidor, que arranca si falta. La da por SSH la ventana de otro equipo; no sale en la ayuda.
    Bridge,
    /// Un servidor inventado, para ver la interfaz sin el motor. No sale en la ayuda.
    Demo,
    Status,
    Pair,
    Devices,
    Revoke(String),
    Projects,
    AddProject { path: String, name: Option<String> },
    RemoveProject(String),
    Sessions,
    Logs(usize),
    Stop { now: bool },
    Install,
    Uninstall,
    /// La da el desinstalador del escritorio antes de borrar este programa. No sale en la ayuda.
    Retire,
    ServiceStatus,
    Version,
    Help,
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut args = args.into_iter().map(|arg| arg.into_string().map_err(|arg| format!("«{}» no se puede leer como texto.", arg.to_string_lossy())));
    let (mut words, mut data, mut json, mut now, mut name, mut lines) = (Vec::new(), None, false, false, None, None);
    let (mut desktop, mut for_window, mut own) = (None, false, false);
    let mut only_words = false;
    while let Some(arg) = args.next().transpose()? {
        if only_words || !arg.starts_with('-') || arg == "-" { words.push(arg); continue; }
        // `--opción=valor` y `-n20` valen igual que con espacio.
        let (option, joined) = match arg.split_once('=') {
            Some((option, value)) => (option, Some(value.to_string())),
            None if arg.starts_with("-n") && arg.len() > 2 => ("-n", Some(arg[2..].to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || match joined.clone() {
            Some(value) => Ok(value),
            None => args.next().transpose()?.ok_or_else(|| format!("Falta el valor de {option}.")),
        };
        match option {
            "--" => only_words = true,
            "--data-dir" => data = Some(PathBuf::from(value()?)),
            "--desktop" => desktop = Some(value()?),
            "--for-window" => for_window = true,
            "--own" => own = true,
            "--name" => name = Some(value()?),
            "-n" | "--lines" => lines = Some(value()?.parse().map_err(|_| "Detrás de -n va un número de líneas.".to_string())?),
            "--json" => json = true,
            "--now" => now = true,
            "-h" | "--help" => return Ok(Args { data, desktop, for_window, own, json, order: Order::Help }),
            "-V" | "--version" => return Ok(Args { data, desktop, for_window, own, json, order: Order::Version }),
            _ => return Err(format!("No existe la opción {option}.")),
        }
    }

    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let order = match words[..] {
        [] => Order::Screen,
        ["run"] => Order::Run,
        ["start"] => Order::Start,
        ["bridge"] => Order::Bridge,
        ["demo"] => Order::Demo,
        ["status"] => Order::Status,
        ["pair"] => Order::Pair,
        ["devices"] => Order::Devices,
        ["revoke", id] => Order::Revoke(id.into()),
        ["revoke"] => return Err("Di cuál: trex-server revoke <id>. Los ves con «trex-server devices».".into()),
        ["projects"] => Order::Projects,
        ["projects", "add", path] => Order::AddProject { path: path.into(), name: name.take() },
        ["projects", "add"] => return Err("Di qué carpeta: trex-server projects add <carpeta>".into()),
        ["projects", "remove", id] => Order::RemoveProject(id.into()),
        ["projects", "remove"] => return Err("Di cuál: trex-server projects remove <id>. Los ves con «trex-server projects».".into()),
        ["sessions"] => Order::Sessions,
        ["logs"] => Order::Logs(lines.take().unwrap_or(50)),
        ["stop"] => Order::Stop { now: std::mem::take(&mut now) },
        ["service", "install"] => Order::Install,
        ["service", "uninstall"] => Order::Uninstall,
        ["service", "retire"] => Order::Retire,
        ["service", "status"] => Order::ServiceStatus,
        ["service", ..] => return Err("Con service va install, uninstall o status.".into()),
        ["help"] => Order::Help,
        _ => return Err(format!("No existe la orden «{}».", words.join(" "))),
    };
    // Una opción que no hace nada en esa orden suele ser un error de quien escribe.
    for (given, option) in [(name.is_some(), "--name"), (lines.is_some(), "-n"), (now, "--now"), (for_window && !matches!(order, Order::Run | Order::Start), "--for-window"), (own && desktop.is_none(), "--own"),
        (desktop.is_some() && (data.is_some() || matches!(order, Order::Install | Order::Uninstall | Order::Demo)), "--desktop"), (json && matches!(order, Order::Screen | Order::Run | Order::Bridge | Order::Demo), "--json")] {
        if given { return Err(format!("{option} no vale con esta orden.")); }
    }
    Ok(Args { data, desktop, for_window, own, json, order })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Args, String> { parse(line.split_whitespace().map(OsString::from)) }

    fn order(line: &str) -> Order { read(line).unwrap_or_else(|error| panic!("{line}: {error}")).order }

    #[test]
    fn every_order_is_understood() {
        let add = |path: &str, name: Option<&str>| Order::AddProject { path: path.into(), name: name.map(Into::into) };
        for (line, expected) in [
            ("", Order::Screen), ("run", Order::Run), ("run --desktop com.trex.app --for-window", Order::Run), ("start --desktop com.trex.app --own", Order::Start), ("start", Order::Start), ("bridge", Order::Bridge), ("demo", Order::Demo), ("status", Order::Status), ("pair", Order::Pair), ("devices", Order::Devices),
            ("revoke d-1", Order::Revoke("d-1".into())), ("projects", Order::Projects), ("projects add .", add(".", None)),
            ("projects add --name Web /srv/web", add("/srv/web", Some("Web"))), ("projects add -- --rara", add("--rara", None)),
            ("projects remove p-1", Order::RemoveProject("p-1".into())), ("sessions", Order::Sessions), ("logs", Order::Logs(50)), ("logs -n 5", Order::Logs(5)),
            ("logs -n5", Order::Logs(5)), ("logs --lines=5", Order::Logs(5)), ("stop", Order::Stop { now: false }), ("stop --now", Order::Stop { now: true }),
            ("service install", Order::Install), ("service uninstall", Order::Uninstall), ("service status", Order::ServiceStatus), ("service retire", Order::Retire),
            ("--version", Order::Version), ("status --help", Order::Help), ("help", Order::Help), ("-h", Order::Help),
        ] { assert_eq!(order(line), expected, "{line}"); }
    }

    #[test]
    fn general_options_go_anywhere() {
        let expected = Args { data: Some("/tmp/x".into()), desktop: None, for_window: false, own: false, json: true, order: Order::Status };
        for line in ["--data-dir /tmp/x --json status", "status --json --data-dir=/tmp/x"] { assert_eq!(read(line).unwrap(), expected); }
    }

    #[test]
    fn mistakes_are_explained() {
        for (line, about) in [
            ("estado", "«estado»"), ("status --nada", "--nada"), ("revoke", "devices"), ("projects add", "carpeta"), ("service", "install"), ("logs -n muchas", "número"),
            ("--data-dir", "--data-dir"), ("status --now", "--now"), ("status -n 3", "-n"), ("projects --name x", "--name"), ("--json", "--json"), ("run --json", "--json"),
            ("status --for-window", "--for-window"), ("run --own", "--own"), ("run --desktop x --data-dir y", "--desktop"), ("service install --desktop x", "--desktop"),
        ] { let error = read(line).unwrap_err(); assert!(error.contains(about), "{line}: {error}"); }
    }

    #[test]
    fn the_help_fits_and_does_not_mention_the_demo() {
        assert!(HELP.lines().all(|line| line.chars().count() <= 104) && !HELP.contains("demo") && !HELP.contains("retire") && !HELP.contains("bridge") && !HELP.contains("window") && !HELP.contains("desktop"));
    }
}
