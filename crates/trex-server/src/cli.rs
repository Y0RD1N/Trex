//! Las órdenes de `trex-server`: qué hace cada una y cómo lo cuenta, para una persona o en JSON.
use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use trex_protocol::client::{Client, Error};
use trex_protocol::{local, *};
use tokio::io::AsyncWriteExt;
use trex_tui::clock::{ago, day, lasting, now, offset, time};
use trex_tui::terminal::{self, absolute, asked_to_leave, Launcher};
use trex_tui::text::{bytes, clean, count, width};

use crate::args::{self, Args, Order};
use crate::paths::{self, Chosen, Paths};
use crate::{demo, service};

const ROOT: &str = "Trex no se usa como administrador (root): quien vincula un móvil puede dar órdenes con el usuario que arranca el servidor. \
Entra con tu usuario de siempre y repítelo sin sudo.";

/// Lo que contesta una orden.
struct Said { text: String, json: Value }

impl Said {
    fn new(text: impl Into<String>, json: Value) -> Self { Self { text: text.into(), json } }
    fn text(text: impl Into<String>) -> Self { Self::new(text, Value::Null) }
}

/// Por qué no se pudo, con el código de salida que le toca.
struct Failure { code: u8, text: String }

impl From<String> for Failure { fn from(text: String) -> Self { Self { code: 1, text } } }
impl From<&str> for Failure { fn from(text: &str) -> Self { text.to_string().into() } }

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::NotRunning => Self { code: 3, text: "No hay ningún servidor de Trex en marcha. Para arrancarlo, abre «trex-server».".into() },
            Error::Version(_) => format!("{error} Páralo con «trex-server stop» y vuelve a arrancarlo.").into(),
            _ => error.to_string().into(),
        }
    }
}

type Done = Result<Said, Failure>;

pub fn main() -> ExitCode {
    let args = match args::parse(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) => { eprintln!("{error} Las ves todas con «trex-server --help»."); return ExitCode::from(2); }
    };
    let json = args.json;
    let done = match args.order {
        Order::Help => Ok(Said::text(args::HELP)),
        Order::Version => Ok(Said::new(concat!("trex-server ", env!("CARGO_PKG_VERSION")), json!(env!("CARGO_PKG_VERSION")))),
        _ if service::uid() == 0 => Err(ROOT.into()),
        _ => match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
            Ok(runtime) => {
                let done = runtime.block_on(carry_out(args));
                // Lo que quede a medias en otro hilo no tiene por qué retrasar la salida.
                runtime.shutdown_background();
                done
            }
            Err(error) => Err(format!("No se pudo arrancar: {error}").into()),
        },
    };
    match done {
        Ok(said) => { print(&if json { said.json.to_string() } else { said.text }); ExitCode::SUCCESS }
        Err(failure) => {
            if json { print(&json!({ "error": failure.text }).to_string()); } else { eprintln!("{}", failure.text); }
            ExitCode::from(failure.code)
        }
    }
}

/// Que se cierre la salida a medias (`trex-server logs | head`) no es un error.
fn print(text: &str) { if !text.is_empty() { let _ = writeln!(std::io::stdout(), "{text}"); } }

async fn carry_out(args: Args) -> Done {
    let chosen = paths::chosen(args.data, args.desktop);
    let paths = Paths::resolve(chosen.clone())?;
    let paths = if args.own { paths.owned() } else { paths };
    let data = matches!(chosen, Some(Chosen::Folder(_))).then(|| paths.data.clone());
    // Lo que hay que repetirle a otro para que use estas mismas carpetas.
    let mut flags: Vec<OsString> = match &chosen {
        None => Vec::new(),
        Some(Chosen::Folder(_)) => vec!["--data-dir".into(), paths.data.clone().into()],
        Some(Chosen::Desktop(desktop)) => vec!["--desktop".into(), desktop.into()],
    };
    if args.own { flags.push("--own".into()); }
    if args.for_window { flags.push("--for-window".into()); }
    let connect = || Client::connect(&paths.home);
    match args.order {
        Order::Screen => screen(paths, data, flags).await,
        Order::Run => { paths.create()?; serve(paths, args.for_window).await?; Ok(Said::text("")) }
        Order::Start => { aside(move || service::start(&paths, &flags)).await?; Ok(Said::text("")) }
        Order::Bridge => bridge(paths, flags).await,
        Order::Demo => demonstrate(chosen.map(|_| paths)).await,
        Order::Status => status(&connect().await?).await,
        Order::Pair => pair(&connect().await?, args.json).await,
        Order::Devices => devices(&connect().await?).await,
        Order::Revoke(id) => revoke(&connect().await?, &id).await,
        Order::Projects => projects(&connect().await?).await,
        Order::AddProject { path, name } => {
            let project = connect().await?.call(AddProject { path: absolute(&path), name }).await?;
            Ok(Said::new(format!("Añadido: {}, en {}", clean(&project.name), clean(&project.path)), json!(project)))
        }
        Order::RemoveProject(id) => remove_project(&connect().await?, &id).await,
        Order::Sessions => sessions(&connect().await?).await,
        Order::Logs(lines) => logs(&paths, lines, args.json).await,
        Order::Stop { now } => stop(&paths.home, now, args.json).await,
        Order::Install => install(paths, data).await,
        Order::Uninstall => uninstall(&paths).await,
        Order::Retire => retire(Paths::homes(chosen)?).await,
        Order::ServiceStatus => service_status(&paths).await,
        Order::Help | Order::Version => Ok(Said::text("")),
    }
}

// --- El servidor ----------------------------------------------------------------------------------

#[cfg(feature = "motor")]
async fn serve(paths: Paths, for_window: bool) -> Result<(), String> { crate::daemon::run(paths, for_window).await }

#[cfg(not(feature = "motor"))]
async fn serve(_: Paths, _: bool) -> Result<(), String> {
    Err("Este programa se compiló sin el motor de los chats: solo puede enseñar datos inventados, con «trex-server demo».".into())
}

/// Sin elegir carpeta, el de mentira usa una suya para no estorbar al de verdad.
async fn demonstrate(chosen: Option<Paths>) -> Done {
    let folder = std::env::temp_dir().join(format!("trex-demo-{}", std::process::id()));
    let own = chosen.is_none();
    let paths = chosen.map_or_else(|| Paths::resolve(Some(Chosen::Folder(folder.clone()))), Ok)?;
    paths.create()?;
    demo::run(paths).await?;
    if own { let _ = std::fs::remove_dir_all(folder); }
    Ok(Said::text(""))
}

async fn stop(data: &Path, at_once: bool, json: bool) -> Done {
    // También uno de otra versión: es lo que hay que hacer después de actualizar.
    let client = Client::connect_any(data).await?;
    if !at_once && !json {
        let working = client.call(GetStatus {}).await.map_or(0, |status| status.sessions.working);
        if working > 0 {
            eprintln!("Esperando a que {}. Ctrl+C lo deja en marcha; con --now se para ya.", if working == 1 { "termine 1 chat".into() } else { format!("terminen {working} chats") });
        }
    }
    let limit = if at_once { Duration::from_secs(60) } else { Duration::MAX };
    match client.call_within(Stop { wait: !at_once }, limit).await { Ok(()) | Err(Error::Closed) => {} Err(error) => return Err(error.into()) }
    drop(client);
    // Contesta justo antes de irse: se comprueba que ya no está, para poder arrancar otro a continuación.
    for _ in 0..100 {
        if matches!(Client::connect_any(data).await, Err(Error::NotRunning)) { return Ok(Said::text("El servidor se ha parado.")); }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("El servidor dijo que se paraba, pero sigue contestando.".into())
}

// --- Para la ventana de otro equipo ------------------------------------------------------------------

/// Por la entrada y la salida de este programa, que son las de SSH, se habla con el servidor como si se estuviera aquí. Termina cuando
/// se va cualquiera de los dos.
async fn bridge(paths: Paths, flags: Vec<OsString>) -> Done {
    let home = paths.home.clone();
    let server = match local::connect(&home).await {
        Ok(server) => server,
        Err(_) => { aside(move || service::start(&paths, &flags)).await?; local::connect(&home).await.map_err(|error| Failure::from(Error::from(error)))? }
    };
    let (mut from, mut to) = tokio::io::split(server);
    let (mut asked, mut said) = (tokio::io::stdin(), tokio::io::stdout());
    // Lo que escriba antes el intérprete de la persona (un saludo, un aviso) no es para la ventana.
    said.write_all(format!("\n{BRIDGE}\n").as_bytes()).await.map_err(|error| error.to_string())?;
    said.flush().await.map_err(|error| error.to_string())?;
    tokio::select! { _ = tokio::io::copy(&mut asked, &mut to) => {} _ = tokio::io::copy(&mut from, &mut said) => {} }
    Ok(Said::text(""))
}

// --- La interfaz ----------------------------------------------------------------------------------

struct Here { paths: Paths, data: Option<PathBuf>, flags: Vec<OsString> }

impl Launcher for Here {
    fn installed(&self) -> bool { service::installed() }
    fn start(&self) -> Result<(), String> { service::start(&self.paths, &self.flags) }
    fn install(&self) -> Result<Vec<String>, String> { service::install(&self.paths, self.data.as_deref(), false) }
}

async fn screen(paths: Paths, data: Option<PathBuf>, flags: Vec<OsString>) -> Done {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("La interfaz necesita una terminal. Por SSH se abre con «ssh -t equipo trex-server». Para programas están las órdenes de «trex-server --help».".into());
    }
    let running = terminal::run(paths.home.clone(), Arc::new(Here { paths, data, flags })).await?;
    Ok(Said::text(if running { "El servidor sigue en marcha. Para pararlo: trex-server stop" } else { "" }))
}

// --- Lo que se consulta y se cambia ---------------------------------------------------------------

/// Columnas alineadas, sin recortar nada: es lo que se copia y se pega.
fn table(head: &[&str], rows: &[Vec<String>]) -> String {
    let head: Vec<String> = head.iter().map(|name| name.to_string()).collect();
    let widths: Vec<usize> = (0..head.len()).map(|column| rows.iter().chain([&head]).map(|row| width(&row[column])).max().unwrap_or(0)).collect();
    let line = |row: &Vec<String>| {
        let cells = row.iter().zip(&widths).map(|(cell, room)| format!("{cell}{}", " ".repeat(room - width(cell))));
        cells.collect::<Vec<_>>().join("  ").trim_end().to_string()
    };
    [&head].into_iter().chain(rows).map(line).collect::<Vec<_>>().join("\n")
}

async fn status(client: &Client) -> Done {
    let (status, remote) = (client.call(GetStatus {}).await?, client.call(GetRemote {}).await?);
    let sessions = status.sessions;
    let chats: Vec<String> = [(sessions.needs, "te esperan", "te espera"), (sessions.working, "trabajando", "trabajando"), (sessions.idle, "en reposo", "en reposo"), (sessions.exited, "cerrados", "cerrado")]
        .into_iter().filter(|(total, ..)| *total > 0).map(|(total, many, one)| count(total as usize, one, many)).collect();
    let on = remote.devices.iter().filter(|device| device.connected).count();
    let mut lines = vec![
        format!("Trex {} en marcha en {} desde hace {}", clean(&status.version), clean(&status.host), lasting(now().saturating_sub(status.started_at))),
        String::new(),
        format!("Conexiones  {}", connections(&remote)),
        format!("Móviles     {}", match (remote.devices.len(), on) {
            (0, _) => "ninguno vinculado".into(),
            (all, 0) => count(all, "vinculado", "vinculados"),
            (all, on) => format!("{}, {}", count(all, "vinculado", "vinculados"), count(on, "conectado ahora", "conectados ahora")),
        }),
        format!("Chats       {}", if chats.is_empty() { "ninguno abierto".into() } else { chats.join(", ") }),
    ];
    if status.memory.total > 0 {
        let memory = status.memory;
        lines.push(format!("Memoria     {} el servidor, {} los asistentes, {} libres de {}", bytes(memory.server), bytes(memory.agents), bytes(memory.free), bytes(memory.total)));
    }
    lines.push(format!("Arranque    {}", if status.installed { "automático" } else { "a mano; para que sea automático: trex-server service install" }));
    lines.push(format!("Carpeta     {}", clean(&status.data_dir)));
    let mut json = serde_json::to_value(&status).unwrap_or_default();
    json["remote"] = serde_json::to_value(&remote).unwrap_or_default();
    Ok(Said::new(lines.join("\n"), json))
}

fn connections(remote: &RemoteStatus) -> String {
    match (&remote.error, remote.running, remote.settings.enabled) {
        (_, true, _) => format!("activadas en {}", clean(&remote.urls.join(" y "))),
        (Some(error), ..) => clean(error),
        (None, _, true) => "activadas, esperando a que la red esté lista".into(),
        (None, _, false) => "apagadas; se activan en «trex-server», en Conexiones".into(),
    }
}

async fn devices(client: &Client) -> Done {
    let devices = client.call(GetRemote {}).await?.devices;
    if devices.is_empty() { return Ok(Said::new("Todavía no hay ningún móvil vinculado. Se vincula con «trex-server pair».", json!(devices))); }
    let rows: Vec<Vec<String>> = devices.iter().map(|device| {
        let seen = if device.connected { "conectado ahora".into() } else { ago(device.last_seen, now()) };
        vec![clean(&device.id), clean(&device.name), seen, day(device.created_at, offset())]
    }).collect();
    Ok(Said::new(table(&["Id", "Dispositivo", "Última vez", "Vinculado"], &rows), json!(devices)))
}

/// Lo que la persona quiso decir: el id entero, su principio o el nombre, mientras solo haya uno así.
fn find<'a, T>(list: &'a [T], asked: &str, id: impl Fn(&T) -> &str, name: impl Fn(&T) -> &str) -> Result<&'a T, String> {
    if let Some(exact) = list.iter().find(|item| id(item) == asked) { return Ok(exact); }
    let found: Vec<&T> = list.iter().filter(|item| id(item).starts_with(asked) || name(item) == asked).collect();
    match found[..] {
        [one] if !asked.is_empty() => Ok(one),
        [] => Err(format!("No hay ninguno con el id «{asked}».")),
        _ => Err(format!("«{asked}» vale para {}. Escribe el id entero.", found.len())),
    }
}

async fn revoke(client: &Client, id: &str) -> Done {
    let devices = client.call(GetRemote {}).await?.devices;
    let device = find(&devices, id, |device| &device.id, |device| &device.name).map_err(|error| format!("{error} Los ves con «trex-server devices»."))?;
    client.call(RevokeDevice { id: device.id.clone() }).await?;
    Ok(Said::text(format!("Desvinculado: {}. Para volver a entrar necesita un código nuevo.", clean(&device.name))))
}

async fn projects(client: &Client) -> Done {
    let projects = client.call(GetProjects {}).await?;
    if projects.is_empty() { return Ok(Said::new("No hay proyectos. Se añaden con «trex-server projects add <carpeta>».", json!(projects))); }
    let rows: Vec<Vec<String>> = projects.iter().map(|project| vec![clean(&project.id), clean(&project.name), project.sessions.to_string(), clean(&project.path)]).collect();
    Ok(Said::new(table(&["Id", "Proyecto", "Chats", "Carpeta"], &rows), json!(projects)))
}

async fn remove_project(client: &Client, id: &str) -> Done {
    let projects = client.call(GetProjects {}).await?;
    let project = find(&projects, id, |project| &project.id, |project| &project.name).map_err(|error| format!("{error} Los ves con «trex-server projects»."))?;
    client.call(RemoveProject { id: project.id.clone() }).await?;
    Ok(Said::text(format!("«{}» ya no está en la lista. Su carpeta y sus conversaciones siguen en {}", clean(&project.name), clean(&project.path))))
}

async fn sessions(client: &Client) -> Done {
    let sessions = client.call(GetSessions {}).await?;
    if sessions.is_empty() { return Ok(Said::new("No hay chats abiertos.", json!(sessions))); }
    let rows: Vec<Vec<String>> = sessions.iter().map(|chat| {
        let state = match chat.status { SessionStatus::Needs => "te espera", SessionStatus::Working => "trabajando", SessionStatus::Idle => "en reposo", SessionStatus::Exited => "cerrado" };
        vec![state.into(), clean(&chat.title), clean(&chat.project), clean(&chat.provider), ago(chat.updated_at, now())]
    }).collect();
    Ok(Said::new(table(&["Estado", "Chat", "Proyecto", "Asistente", "Cambió"], &rows), json!(sessions)))
}

async fn logs(paths: &Paths, lines: usize, json: bool) -> Done {
    let client = match Client::connect(&paths.home).await {
        // Parado es cuando más interesa saber qué pasó. Se enseña el archivo tal cual, con la hora en UTC.
        Err(Error::NotRunning) if !json => {
            let Ok(saved) = std::fs::read(paths.home.join("server.log")) else { return Err(Error::NotRunning.into()) };
            let saved = String::from_utf8_lossy(&saved);
            let all: Vec<String> = saved.lines().map(clean).collect();
            eprintln!("El servidor no está en marcha. Esto es lo último que apuntó:");
            return Ok(Said::text(all[all.len().saturating_sub(lines)..].join("\n")));
        }
        client => client?,
    };
    let log = client.call(GetLog { lines }).await?;
    let text: Vec<String> = log.iter().map(|line| {
        let level = match line.level { LogLevel::Info => "", LogLevel::Warn => "Aviso: ", LogLevel::Error => "Error: " };
        format!("{:>6} {}  {level}{}", day(line.at, offset()), time(line.at, offset()), clean(&line.text))
    }).collect();
    Ok(Said::new(text.join("\n"), json!(log)))
}

// --- Vincular -------------------------------------------------------------------------------------

async fn pair(client: &Client, json: bool) -> Done {
    let remote = client.call(GetRemote {}).await?;
    if !remote.running {
        return Err(match (&remote.error, remote.settings.enabled) {
            (Some(error), _) => format!("Las conexiones no funcionan: {}", clean(error)),
            (None, true) => "Las conexiones aún no están listas. Prueba en unos segundos.".into(),
            (None, false) => "Activa antes las conexiones: abre «trex-server» y entra en Conexiones.".into(),
        }.into());
    }
    let mut notices = client.watch(&[Topic::Remote]).await?;
    let code = client.call(StartPairing {}).await?;
    let address = clean(code.url.split('#').next().unwrap_or_default());
    let by_hand = format!("abre {address} y escribe el código {}", clean(&code.code));
    if json || !std::io::stdout().is_terminal() { return Ok(Said::new(format!("En el móvil, {by_hand}"), json!(code))); }

    let text = terminal::qr(&code.url).map_or_else(|| format!("En el móvil, {by_hand}"), |qr| format!("{qr}\nEscanea el QR con el móvil. Si no puedes,\n{by_hand}"));
    print(&format!("{text}\n\nCaduca en {} y sirve para un solo móvil.\nQuien se vincula puede dar órdenes con tu usuario en este equipo.\nEsperando… Ctrl+C lo anula.",
        lasting(code.expires_at.saturating_sub(now()) + 999)));
    let expires = tokio::time::sleep(Duration::from_millis(code.expires_at.saturating_sub(now())));
    tokio::pin!(expires);
    loop {
        tokio::select! {
            notice = notices.recv() => {
                if notice.is_none() { return Err(Error::Closed.into()); }
                let devices = client.call(GetRemote {}).await?.devices;
                if let Some(new) = devices.iter().find(|device| remote.devices.iter().all(|old| old.id != device.id)) {
                    return Ok(Said::text(format!("Vinculado: {}. Ya puede entrar.", clean(&new.name))));
                }
            }
            () = &mut expires => return Err("El código ha caducado. Pide otro con «trex-server pair».".into()),
            () = asked_to_leave() => {
                client.call(CancelPairing {}).await?;
                return Err("Código anulado.".into());
            }
        }
    }
}

// --- El servicio ----------------------------------------------------------------------------------

async fn aside<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())?
}

async fn install(paths: Paths, data: Option<PathBuf>) -> Done {
    let running = Client::connect_any(&paths.home).await.is_ok();
    let notes = aside(move || service::install(&paths, data.as_deref(), running)).await?;
    let file = service::file()?.display().to_string();
    let when = service::MOMENT;
    let mut text = vec![if running { format!("Instalado: arrancará {when}.") } else { format!("Instalado y en marcha. Arrancará también {when}.") }];
    text.extend(notes.iter().cloned());
    text.push("Para activar las conexiones y vincular tu móvil: trex-server".into());
    Ok(Said::new(text.join("\n"), json!({ "file": file, "notes": notes })))
}

async fn uninstall(paths: &Paths) -> Done {
    if !service::installed() { return Ok(Said::text("El servicio no estaba instalado.")); }
    if let Ok(client) = Client::connect(&paths.home).await {
        let working = client.call(GetStatus {}).await?.sessions.working;
        if working > 0 { return Err(format!("Hay {} y al quitar el servicio se cortaría. Espera, o páralo antes con «trex-server stop».", count(working as usize, "chat trabajando", "chats trabajando")).into()); }
        // En Windows la tarea no sabe pararlo bien; en los demás lo hace el propio sistema.
        if cfg!(windows) { stop(&paths.home, true, true).await?; }
    }
    aside(service::uninstall).await?;
    Ok(Said::text(format!("El servicio ya no está. Tus datos siguen en {}", paths.data.display())))
}

/// Para el servidor que salió de este programa y quita su servicio, aunque haya chats trabajando: el archivo va a
/// desaparecer. Si son de otra copia, instalada aparte, no se tocan.
async fn retire(homes: Vec<PathBuf>) -> Done {
    let program = service::program()?;
    for home in homes {
        let Ok(client) = Client::connect_any(&home).await else { continue };
        let running = client.call(GetStatus {}).await?.program;
        if service::same_file(&running, &program) { stop(&home, true, true).await?; }
    }
    if service::installed_from(&program) { aside(service::uninstall).await?; }
    Ok(Said::text(""))
}

async fn service_status(paths: &Paths) -> Done {
    let (installed, running, lingers) = (service::installed(), Client::connect_any(&paths.home).await.is_ok(), service::lingers());
    let file = service::file()?.display().to_string();
    let mut text = vec![
        if installed { format!("Instalado: arranca {} ({file}).", service::MOMENT) } else { "Sin instalar. Para que arranque solo: trex-server service install".into() },
        if running { "El servidor está en marcha.".into() } else { "El servidor está parado.".into() },
    ];
    if installed && lingers == Some(false) { text.push(format!("Se para al cerrar tu última sesión. Para que siga: {}", service::linger_order())); }
    Ok(Said::new(text.join("\n"), json!({ "installed": installed, "running": running, "lingers": lingers, "file": file })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thing_is_found_by_id_beginning_or_name() {
        let list = [("p-12a", "web"), ("p-12b", "notas"), ("p-1", "web")];
        let look = |asked| find(&list, asked, |item| item.0, |item| item.1).map(|item| item.0);
        assert_eq!((look("p-1"), look("p-12b"), look("notas")), (Ok("p-1"), Ok("p-12b"), Ok("p-12b")), "el id exacto manda");
        assert!(look("p-12").unwrap_err().contains('2') && look("web").is_err() && look("x").is_err());
        assert!(find(&list[..1], "", |item| item.0, |item| item.1).is_err(), "sin decir cuál no se quita nada");
    }

    #[test]
    fn columns_line_up_with_any_letters() {
        let rows = vec![vec!["日本".into(), "a".into()], vec!["ñ".into(), "b".into()]];
        assert_eq!(table(&["Id", "Chat"], &rows), "Id    Chat\n日本  a\nñ     b");
    }
}
