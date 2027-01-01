//! Que el servidor arranque con el equipo y siga sin nadie delante: systemd en Linux, un LaunchAgent en
//! macOS y una tarea programada en Windows. También lo arranca suelto, para quien no quiera instalarlo.
//!
//! Lo que se escribe para cada sistema son funciones puras ([`unit`], [`agent`] y [`task`]).
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use trex_protocol::client::Client;

use crate::paths::{Paths, System, VARIABLE};

const NAME: &str = "trex-server";
const LABEL: &str = "com.trex.server";
/// Lo que se le da para contestar tras arrancar. En una Raspberry Pi con la tarjeta ocupada, tarda.
const PATIENCE: Duration = Duration::from_secs(40);

/// Cuándo arranca solo. Fuera de Linux, un programa sin permisos de administrador tiene que esperar a la persona.
pub const MOMENT: &str = if cfg!(target_os = "linux") { "con el equipo" } else { "al iniciar sesión" };

/// Está puesto para que arranque solo.
pub fn installed() -> bool { file().is_ok_and(|path| path.is_file()) }

/// Lo que se instala, en su sitio. En Windows es una copia de la tarea: la de verdad la guarda el sistema.
pub fn file() -> Result<PathBuf, String> {
    let home = std::env::home_dir().ok_or("No se sabe cuál es tu carpeta personal.")?;
    Ok(match System::HERE {
        System::Linux => home.join(".config/systemd/user").join(format!("{NAME}.service")),
        System::MacOs => home.join("Library/LaunchAgents").join(format!("{LABEL}.plist")),
        System::Windows => Paths::standard()?.config.join(format!("{NAME}.xml")),
    })
}

/// Lo que se deja escrito en el servicio.
struct Setup {
    program: String,
    /// La carpeta de datos, si no es la de siempre.
    data: Option<String>,
    /// El PATH de la persona. El sistema arranca los servicios con uno mínimo, en el que no están ni
    /// `~/.local/bin` ni la carpeta de nvm, que es donde suelen estar `claude` y `codex`.
    path: String,
    user: String,
}

impl Setup {
    fn here(data: Option<&Path>) -> Result<Self, String> {
        Ok(Self { program: program()?, data: data.map(text).transpose()?, path: std::env::var("PATH").unwrap_or_default(), user: user() })
    }

    fn definition(&self) -> String {
        match System::HERE { System::Linux => unit(self), System::MacOs => agent(self), System::Windows => task(self) }
    }
}

/// Dónde está este programa.
pub fn program() -> Result<String, String> {
    text(&std::env::current_exe().map_err(|error| format!("No se sabe dónde está este programa: {error}"))?)
}

/// Windows no distingue mayúsculas en las rutas.
pub fn same_file(one: &str, other: &str) -> bool { if cfg!(windows) { one.to_lowercase() == other.to_lowercase() } else { one == other } }

/// El servicio arranca esa copia del programa, y no otra.
pub fn installed_from(program: &str) -> bool {
    let written = match System::HERE { System::Linux => in_unit(program), _ => xml(program) };
    definition().is_some_and(|definition| if cfg!(windows) { definition.to_lowercase().contains(&written.to_lowercase()) } else { definition.contains(&written) })
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str().map(Into::into).ok_or_else(|| format!("La ruta {} tiene letras que un servicio no admite.", path.display()))
}

fn user() -> String {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    match System::HERE {
        System::Windows => format!("{}\\{}", var("USERDOMAIN").unwrap_or_else(|| ".".into()), var("USERNAME").unwrap_or_default()),
        _ => var("USER").or_else(|| var("LOGNAME")).unwrap_or_else(|| uid().to_string()),
    }
}

#[cfg(unix)]
pub fn uid() -> u32 {
    // SAFETY: solo devuelve un número.
    unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
pub fn uid() -> u32 { u32::MAX }

// --- Lo que se escribe para cada sistema ----------------------------------------------------------

/// Entre comillas valen los espacios; «%» abre una abreviatura de systemd y hay que doblarlo.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('\n', "\\n"))
}

/// En la orden, además, «$» abre una variable.
fn in_unit(program: &str) -> String { quoted(program).replace('$', "$$") }

fn unit(setup: &Setup) -> String {
    let variable = |name: &str, value: &str| format!("Environment={}\n", quoted(&format!("{name}={value}")));
    let program = in_unit(&setup.program);
    let data = setup.data.as_ref().map(|data| variable(VARIABLE, data)).unwrap_or_default();
    format!(
        "# Lo escribió «trex-server service install» y lo borra «trex-server service uninstall».\n\
         [Unit]\nDescription=Trex, tus asistentes en segundo plano\n\n\
         [Service]\nExecStart={program} run\n{}{data}Restart=on-failure\nRestartSec=5\n\
         # Primero se le pide al servidor que cierre sus chats; lo que quede después se termina.\n\
         KillMode=mixed\nTimeoutStopSec=30\n\n\
         [Install]\nWantedBy=default.target\n",
        variable("PATH", &setup.path)
    )
}

fn xml(text: &str) -> String { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

fn agent(setup: &Setup) -> String {
    let variable = |name: &str, value: &str| format!("        <key>{name}</key>\n        <string>{}</string>\n", xml(value));
    let data = setup.data.as_ref().map(|data| variable(VARIABLE, data)).unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>run</string>
    </array>
    <key>EnvironmentVariables</key>
    <dict>
{}{data}    </dict>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <dict>
        <key>SuccessfulExit</key>
        <false/>
    </dict>
    <key>ExitTimeOut</key>
    <integer>30</integer>
</dict>
</plist>
"#,
        xml(&setup.program), variable("PATH", &setup.path)
    )
}

/// Las tareas de Windows ya arrancan con el PATH de la persona. `conhost --headless` le da una consola sin
/// ventana, que heredan los asistentes: ninguno abre la suya.
fn task(setup: &Setup) -> String {
    let data = setup.data.as_ref().map(|data| format!(" --data-dir \"{data}\"")).unwrap_or_default();
    let (user, arguments) = (xml(&setup.user), xml(&format!("--headless \"{}\" run{data}", setup.program)));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Trex, tus asistentes en segundo plano</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>5</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>%SystemRoot%\System32\conhost.exe</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

// --- Instalar y quitar ----------------------------------------------------------------------------

/// Lo instala y lo pone en marcha, si no lo está ya (`running`). Devuelve lo que la persona deba saber.
pub fn install(paths: &Paths, data: Option<&Path>, running: bool) -> Result<Vec<String>, String> {
    let setup = Setup::here(data)?;
    let file = file()?;
    let before = std::fs::read(&file).ok();
    write(&file, &setup.definition())?;
    if let Err(error) = register(&file, running) {
        // Sin registrar no arranca: que no parezca instalado.
        let _ = match before { Some(before) => std::fs::write(&file, before), None => std::fs::remove_file(&file) };
        return Err(error);
    }

    let mut notes = Vec::new();
    if running {
        notes.push("El servidor que ya estaba en marcha sigue como estaba: el servicio vale desde el próximo arranque.".into());
    } else {
        let why = if System::HERE == System::Linux { format!("journalctl --user -u {NAME} -n 30") } else { format!("{NAME} logs") };
        wait_for(paths, || None).map_err(|_| format!("El servicio está instalado, pero el servidor no contesta. Mira por qué con: {why}"))?;
    }
    if System::HERE == System::Linux { notes.extend(linger(&setup.user)); }
    if System::HERE != System::Windows { notes.extend(missing_assistants(&setup.path)); }
    Ok(notes)
}

fn write(file: &Path, definition: &str) -> Result<(), String> {
    // El programador de tareas de Windows solo lee bien los acentos en UTF-16.
    let bytes = match System::HERE {
        System::Windows => std::iter::once(0xfeff).chain(definition.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
        _ => definition.as_bytes().to_vec(),
    };
    let folder = file.parent().unwrap_or(file);
    std::fs::create_dir_all(folder).and_then(|()| std::fs::write(file, bytes)).map_err(|error| format!("No se pudo escribir {}: {error}", file.display()))
}

fn register(file: &Path, running: bool) -> Result<(), String> {
    let path = file.display().to_string();
    match System::HERE {
        System::Linux => {
            systemctl(&["daemon-reload"])?;
            systemctl(if running { &["enable", NAME] } else { &["enable", "--now", NAME] })
        }
        System::MacOs => {
            // Si ya estaba cargado, primero hay que soltar el anterior.
            let domain = format!("gui/{}", uid());
            if !running { let _ = call("launchctl", &["bootout", &format!("{domain}/{LABEL}")]); }
            if running { Ok(()) } else { call("launchctl", &["bootstrap", &domain, &path]) }
        }
        System::Windows => {
            call("schtasks", &["/create", "/tn", NAME, "/xml", &path, "/f"])?;
            if running { Ok(()) } else { call("schtasks", &["/run", "/tn", NAME]) }
        }
    }
}

/// Lo quita. En Linux y macOS también para el que arrancó él; en Windows hay que haberlo parado antes.
pub fn uninstall() -> Result<(), String> {
    match System::HERE {
        System::Linux => systemctl(&["disable", "--now", NAME])?,
        System::MacOs => { let _ = call("launchctl", &["bootout", &format!("gui/{}/{LABEL}", uid())]); }
        System::Windows => call("schtasks", &["/delete", "/tn", NAME, "/f"])?,
    }
    let file = file()?;
    std::fs::remove_file(&file).map_err(|error| format!("No se pudo borrar {}: {error}", file.display()))?;
    if System::HERE == System::Linux { systemctl(&["daemon-reload"])?; }
    Ok(())
}

/// En Linux, si sigue en marcha cuando la persona cierra su última sesión. En los demás no se puede elegir.
pub fn lingers() -> Option<bool> { (System::HERE == System::Linux).then(|| Path::new("/var/lib/systemd/linger").join(user()).exists()) }

/// La orden que falta cuando el sistema no deja cambiarlo sin permisos.
pub fn linger_order() -> String { format!("sudo loginctl enable-linger {}", user()) }

fn linger(user: &str) -> Option<String> {
    if lingers() == Some(true) { return None; }
    // Sin `--no-ask-password` podría quedarse esperando una contraseña que nadie ve.
    call("loginctl", &["--no-ask-password", "enable-linger", user]).err().map(|_| {
        format!("Falta un permiso para que siga en marcha sin ninguna sesión abierta. Ejecuta una vez: {}", linger_order())
    })
}

fn missing_assistants(path: &str) -> Option<String> {
    let there = |name: &str| std::env::split_paths(path).any(|folder| folder.join(name).is_file());
    (!there("claude") && !there("codex")).then(|| {
        "No se ven claude ni codex en tu PATH. Cuando los instales, repite «trex-server service install» para que el servicio los encuentre.".into()
    })
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    call("systemctl", &[&["--user"], args].concat()).map_err(|error| {
        if error.contains("connect to bus") || error.contains("XDG_RUNTIME_DIR") {
            return "systemd no encuentra tu sesión. Entra directamente con tu usuario, por SSH o en su escritorio, no con su ni sudo, y repite la orden.".into();
        }
        if error.contains("No se encuentra «systemctl»") || error.contains("not been booted with systemd") {
            return "Este Linux no arranca con systemd. Lanza «trex-server run» desde el sistema de arranque que uses.".into();
        }
        error
    })
}

/// Ejecuta una orden del sistema. Si falla, el error es lo que dijo.
fn call(program: &str, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    #[cfg(target_os = "linux")]
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        // Lo pone el inicio de sesión, pero algunas formas de entrar se lo saltan.
        let folder = format!("/run/user/{}", uid());
        if Path::new(&folder).is_dir() { command.env("XDG_RUNTIME_DIR", folder); }
    }
    let Output { status, stdout, stderr } = command.output().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => format!("No se encuentra «{program}»."),
        _ => format!("No se pudo ejecutar {program}: {error}"),
    })?;
    if status.success() { return Ok(()); }
    let said = String::from_utf8_lossy(if stderr.is_empty() { &stdout } else { &stderr }).trim().to_string();
    Err(format!("{program} {}: {}", args.join(" "), if said.is_empty() { status.to_string() } else { said }))
}

// --- Arrancarlo -----------------------------------------------------------------------------------

/// Lo pone en marcha y espera a que conteste: con el servicio, si está instalado para esta misma carpeta de
/// datos, o suelto. `flags` dice cuál es, si no es la de siempre.
pub fn start(paths: &Paths, flags: &[OsString]) -> Result<(), String> {
    if flags.is_empty() && installed_for_the_usual_folder() {
        match System::HERE {
            System::Linux => systemctl(&["start", NAME])?,
            System::MacOs => {
                let domain = format!("gui/{}", uid());
                let _ = call("launchctl", &["bootstrap", &domain, &file()?.display().to_string()]);
                call("launchctl", &["kickstart", &format!("{domain}/{LABEL}")])?;
            }
            System::Windows => call("schtasks", &["/run", "/tn", NAME])?,
        }
        return wait_for(paths, || None);
    }
    paths.create()?;
    let said = paths.home.join("arranque.log");
    let errors = std::fs::File::create(&said).map_err(|error| format!("No se pudo escribir {}: {error}", said.display()))?;
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = Command::new(program);
    command.arg("run").args(flags).stdin(Stdio::null()).stdout(Stdio::null()).stderr(errors);
    let mut child = spawn_apart(&mut command).map_err(|error| format!("No se pudo arrancar: {error}"))?;
    wait_for(paths, || {
        child.try_wait().ok().flatten()?;
        let said = std::fs::read_to_string(&said).unwrap_or_default();
        Some(if said.trim().is_empty() { "El servidor se cerró al arrancar. Mira por qué con: trex-server logs".into() } else { said.trim().into() })
    })
}

fn installed_for_the_usual_folder() -> bool {
    definition().is_some_and(|definition| !definition.contains(VARIABLE) && !definition.contains("--data-dir"))
}

/// Lo que se dejó escrito al instalarlo.
fn definition() -> Option<String> {
    let bytes = std::fs::read(file().ok()?).ok()?;
    if System::HERE != System::Windows { return String::from_utf8(bytes).ok(); }
    let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    String::from_utf16(&units).ok()
}

/// En su propia sesión: ni cerrar la terminal ni un Ctrl+C en ella le llegan.
#[cfg(unix)]
fn spawn_apart(command: &mut Command) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    // SAFETY: entre el `fork` y el `exec` solo se llama a `setsid`, que se permite ahí.
    unsafe { command.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
    command.spawn()
}

#[cfg(windows)]
fn spawn_apart(command: &mut Command) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const NEW_GROUP: u32 = 0x0000_0200;
    const OUT_OF_THE_JOB: u32 = 0x0100_0000;
    const NO_WINDOW: u32 = 0x0800_0000;
    keep_the_exits();
    // Por SSH, Windows termina al salir todo lo que se lanzó en la sesión, salvo lo que se saque de ella.
    // No siempre deja: entonces se arranca sin eso.
    command.creation_flags(NO_WINDOW | NEW_GROUP | OUT_OF_THE_JOB).spawn().or_else(|_| command.creation_flags(NO_WINDOW | NEW_GROUP).spawn())
}

/// En Windows, un proceso recibe también las salidas de quien lo lanza aunque se le den otras. Con ellas, quien
/// lee lo que dice `trex-server start` no vería el final mientras el servidor siguiera en marcha.
#[cfg(windows)]
fn keep_the_exits() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
    for exit in [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
        // SAFETY: son las de este proceso y siguen abiertas; si no hay ninguna, la llamada falla y no pasa nada.
        unsafe { SetHandleInformation(exit, HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Espera a que conteste. `failed` dice si ya se sabe que no lo hará, y por qué.
fn wait_for(paths: &Paths, mut failed: impl FnMut() -> Option<String>) -> Result<(), String> {
    let (runtime, started) = (tokio::runtime::Handle::current(), Instant::now());
    loop {
        if runtime.block_on(Client::connect_any(&paths.home)).is_ok() { return Ok(()); }
        if let Some(reason) = failed() { return Err(reason); }
        if started.elapsed() > PATIENCE { return Err("El servidor se ha arrancado, pero no contesta. Mira por qué con: trex-server logs".into()); }
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(data: Option<&str>) -> Setup {
        Setup {
            program: "/opt/mis cosas/100%/trex$x/trex-server".into(),
            data: data.map(Into::into),
            path: r#"/home/pi/.local/bin:/opt/con espacios:/raro/50%:/con"comilla\y barra"#.into(),
            user: r"PC\Ana & Luis".into(),
        }
    }

    #[test]
    fn the_unit_keeps_the_persons_path_and_survives_strange_folders() {
        let unit = unit(&setup(Some("/srv/datos de trex/100%")));
        let has = |line: &str| assert!(unit.lines().any(|known| known == line), "falta {line}\nen:\n{unit}");
        has(r#"ExecStart="/opt/mis cosas/100%%/trex$$x/trex-server" run"#);
        has(r#"Environment="PATH=/home/pi/.local/bin:/opt/con espacios:/raro/50%%:/con\"comilla\\y barra""#);
        has(r#"Environment="TREX_DATA_DIR=/srv/datos de trex/100%%""#);
        for line in ["Restart=on-failure", "KillMode=mixed", "TimeoutStopSec=30", "WantedBy=default.target"] { has(line); }
        assert!(!super::unit(&setup(None)).contains("TREX_DATA_DIR"), "la carpeta de siempre no hace falta decirla");
    }

    #[test]
    fn the_agent_is_valid_xml_with_the_same_things() {
        let agent = agent(&setup(Some("/datos/<a>&b")));
        assert!(agent.contains("<string>/opt/mis cosas/100%/trex$x/trex-server</string>\n        <string>run</string>"), "{agent}");
        assert!(agent.contains("<key>TREX_DATA_DIR</key>\n        <string>/datos/&lt;a&gt;&amp;b</string>"));
        assert!(agent.contains("/con&quot;comilla\\y barra</string>"));
    }

    #[test]
    fn the_task_runs_without_a_window_and_without_a_time_limit() {
        let task = task(&Setup { program: r"C:\Archivos & más\trex-server.exe".into(), ..setup(Some(r"D:\datos de trex")) });
        assert!(task.contains(r#"<Arguments>--headless &quot;C:\Archivos &amp; más\trex-server.exe&quot; run --data-dir &quot;D:\datos de trex&quot;</Arguments>"#), "{task}");
        assert_eq!(task.matches(r"<UserId>PC\Ana &amp; Luis</UserId>").count(), 2, "solo la sesión de esa persona");
        assert!(task.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>") && task.contains("<RunLevel>LeastPrivilege</RunLevel>"));
    }

    /// Windows lee la tarea, pero no se registra: solo se le pide que la entienda.
    #[cfg(windows)]
    #[test]
    fn windows_understands_the_task() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("tarea.xml");
        write(&file, &task(&Setup { program: r"C:\Más cosas & más\trex-server.exe".into(), ..setup(Some(r"D:\datos de trex")) })).unwrap();
        let script = "$s = New-Object -ComObject Schedule.Service; $s.Connect(); $t = $s.NewTask(0); $t.XmlText = [IO.File]::ReadAllText($env:TAREA); \
            $a = $t.Actions.Item(1); if ($a.Arguments -ne $env:ESPERADO -or $t.Triggers.Item(1).Type -ne 9 -or $t.Settings.ExecutionTimeLimit -ne 'PT0S') { $a.Arguments; exit 1 }";
        let output = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]).env("TAREA", &file)
            .env("ESPERADO", r#"--headless "C:\Más cosas & más\trex-server.exe" run --data-dir "D:\datos de trex""#).output().unwrap();
        assert!(output.status.success(), "{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    fn missing_assistants_are_told_but_one_is_enough() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();
        assert!(missing_assistants(path).unwrap().contains("service install"));
        std::fs::write(folder.path().join("codex"), "").unwrap();
        assert_eq!(missing_assistants(path), None);
    }
}
