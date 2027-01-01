//! La app como programa: enciende su servidor, no deja abrir dos copias y decide qué pasa al cerrar la ventana.
//!
//! El servidor es el dueño de los datos y la ventana solo los enseña. Con «Los chats siguen al cerrar trex» se queda trabajando cuando ella
//! se va; sin él, se apaga con ella. De `src-tauri/src/engine.rs` y `tray.rs`.
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use gpui_kit::*;
use serde_json::json;
use trex_protocol::client::Error;
use trex_protocol::local::desktop_data;
use trex_protocol::{Client, GetStatus, ShowDesk, Stop, PROTOCOL};

use crate::home::Home;
use crate::link::{ask, Link};
use crate::memo::Memo;
use crate::tray::Tray;

/// Su identificador en el sistema: de él salen la carpeta de datos y los avisos. Las copias de desarrollo llevan otro para no tocar los
/// datos de la instalada, y a una copia para probar se le pone el suyo al compilarla con `TREX_APP_ID`.
const ID: &str = match option_env!("TREX_APP_ID") { Some(id) => id, None if cfg!(debug_assertions) => "com.trex.ventana", None => "com.trex.app" };
/// Lo que se espera a que arranque el servidor. Él se rinde antes y dice por qué.
const START: Duration = Duration::from_secs(45);
/// Al parar, cierra antes a sus asistentes.
const FAREWELL: Duration = Duration::from_secs(10);
/// Ya se contó que trex sigue en la bandeja.
const TOLD: &str = "bandeja";

/// De dónde sale el servidor de este equipo.
#[derive(Clone)]
pub enum Source {
    /// Uno que ya está en marcha con esa carpeta.
    Running(PathBuf),
    /// El de la app, con su carpeta de datos: se arranca si falta.
    Own(PathBuf),
}

impl Source {
    /// El de la app. La carpeta es la de siempre: al pasar a esta ventana todo sigue donde estaba.
    pub fn own() -> Result<Self, String> { desktop_data(&id()).map(Self::Own).ok_or_else(|| "No se sabe cuál es tu carpeta personal.".into()) }

    /// Donde la ventana guarda lo suyo.
    pub fn data(&self) -> &Path { match self { Self::Running(data) | Self::Own(data) => data } }

    fn server(&self) -> PathBuf { match self { Self::Running(home) => home.clone(), Self::Own(data) => data.join("server") } }

    /// Conecta con el que esté en marcha o, si es el de la app, lo enciende.
    pub async fn connect(&self) -> Result<Client, String> {
        let home = self.server();
        let Self::Own(_) = self else { return Client::connect(&home).await.map_err(|error| error.to_string()) };
        if older_is_open() { return Err("La versión anterior de Trex está abierta. Ciérrala y esta seguirá sola.".into()); }
        match Client::connect_any(&home).await {
            Ok(client) => {
                // Tras actualizar Trex se cambia por el nuevo, sin cortar a quien esté trabajando si aún se entienden.
                let welcome = client.server();
                if welcome.protocol == PROTOCOL && (welcome.version == env!("CARGO_PKG_VERSION") || works(&client).await) { return Ok(client); }
                let _ = client.call_within(Stop { wait: false }, FAREWELL).await;
                let _ = tokio::time::timeout(FAREWELL, client.closed()).await;
            }
            Err(Error::NotRunning) => {}
            Err(error) => return Err(error.to_string()),
        }
        launch().await?;
        Client::connect(&home).await.map_err(|error| error.to_string())
    }
}

pub fn id() -> String { if cfg!(feature = "pruebas") { std::env::var("TREX_APP").unwrap_or_else(|_| ID.into()) } else { ID.into() } }

async fn works(client: &Client) -> bool { client.call(GetStatus {}).await.is_ok_and(|status| status.sessions.working + status.sessions.needs > 0) }

/// El programa del servidor va junto al de la app.
fn program() -> Result<PathBuf, String> {
    let name = format!("trex-server{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().map_err(|error| error.to_string())?.with_file_name(&name);
    if beside.is_file() { return Ok(beside); }
    // En desarrollo, el que se compiló aparte.
    if cfg!(any(debug_assertions, feature = "pruebas")) { if let Some(built) = std::env::var_os("TREX_SERVER_PROGRAM").map(PathBuf::from).filter(|built| built.is_file()) { return Ok(built); } }
    Err("Falta el servidor de Trex junto a la app. Vuelve a instalar Trex.".into())
}

/// Lo arranca de fondo y espera a que conteste.
async fn launch() -> Result<(), String> {
    let mut command = tokio::process::Command::new(program()?);
    command.args(["start", "--own", "--for-window", "--desktop", &id()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let done = tokio::time::timeout(START, command.output()).await.map_err(|_| "El servidor de Trex no arrancó a tiempo.".to_string())?.map_err(|error| format!("No se pudo arrancar el servidor de Trex: {error}"))?;
    if done.status.success() { return Ok(()); }
    let said = String::from_utf8_lossy(&done.stderr).trim().to_string();
    Err(if said.is_empty() { "El servidor de Trex no arrancó.".into() } else { said })
}

// --- Una sola copia ----------------------------------------------------------------------------------

/// La de Tauri guarda la configuración por su cuenta: las dos a la vez se pisarían. Deja una marca mientras está abierta.
#[cfg(windows)]
fn older_is_open() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    // SAFETY: el nombre es un texto terminado en cero que vive durante la llamada, y lo que se abre se cierra.
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &windows::core::HSTRING::from(format!("{}-sim", id()))).is_ok_and(|mark| { let _ = CloseHandle(mark); true }) }
}

#[cfg(not(windows))]
fn older_is_open() -> bool { false }

/// Se queda con la marca de que hay una ventana abierta con estos datos. `None` si ya la tiene otra copia.
pub fn first(data: &Path) -> Option<File> {
    let _ = std::fs::create_dir_all(data);
    let mark = File::create(data.join("ventana.lock")).ok()?;
    mark.try_lock().is_ok().then_some(mark)
}

/// Pide a la copia que ya está abierta que se ponga delante. El servidor las conoce a las dos.
pub fn show_other(source: &Source) -> Result<(), String> {
    // La que tiene el foco es esta: hay que dejar que la otra lo tome.
    #[cfg(windows)]
    // SAFETY: no recibe punteros; si no se permite, la otra solo parpadea en la barra de tareas.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY) };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let client = Client::connect_any(&source.server()).await.map_err(|error| error.to_string())?;
        client.call(ShowDesk {}).await.map(|_| ()).map_err(|error| error.to_string())
    })
}

// --- Cerrar ------------------------------------------------------------------------------------------

struct Host { window: AnyWindowHandle, home: Entity<Home>, own: bool, tray: Option<Tray>, leaving: bool }
impl Global for Host {}

/// Se pone al abrir la ventana: desde aquí la ✕, Alt+F4 y la barra de tareas pasan por [`close`].
pub fn install(source: &Source, home: Entity<Home>, window: &mut Window, cx: &mut App) {
    cx.set_global(Host { window: window.window_handle(), home: home.clone(), own: matches!(source, Source::Own(_)), tray: None, leaving: false });
    window.on_window_should_close(cx, |window, cx| { close(window, cx); false });
    if !cx.global::<Host>().own { return; }
    cx.observe(&home, |home, cx| {
        let (working, waiting) = home.read(cx).busy();
        // El servidor manda los ajustes enteros: mientras no llegan, no se sabe y no se pone nada.
        let wanted = home.read(cx).on("closeToTray", false);
        cx.update_global::<Host, _>(|host, cx| {
            if !wanted || host.leaving { host.tray = None; return; }
            if host.tray.is_none() { host.tray = Tray::new(cx); }
            if let Some(tray) = &mut host.tray { tray.activity(working, waiting); }
        });
    }).detach();
}

/// Cambia algo del icono, si está puesto.
#[cfg(windows)]
pub fn tray(cx: &App, change: impl FnOnce(&Tray)) { if let Some(tray) = cx.try_global::<Host>().and_then(|host| host.tray.as_ref()) { change(tray); } }

/// Si al cerrar la ventana trex sigue en la bandeja.
pub fn stays(cx: &App) -> bool { cx.try_global::<Host>().is_some_and(|host| host.tray.is_some()) }

/// La ventana se cierra. Con la bandeja solo se esconde; si no, trex termina.
pub fn close(window: &mut Window, cx: &mut App) {
    if !cx.has_global::<Host>() { return window.remove_window(); }
    if !stays(cx) || !hide(window) { return leave(cx); }
    if Memo::get(TOLD, cx).is_some() { return; }
    Memo::set(TOLD, json!(true), cx);
    cx.show_system_notification(SystemNotification { tag: "trex-bandeja".into(), title: "TREX · Sigue en la bandeja".into(), actions: Vec::new(),
        body: "Los chats y agentes siguen trabajando. Ábrelo desde su icono junto al reloj; para cerrarlo del todo, elige «Salir» en ese menú.".into() });
}

/// Termina de verdad. Sin «Los chats siguen al cerrar trex», el servidor se va con la ventana.
pub fn leave(cx: &mut App) {
    if !cx.has_global::<Host>() { return cx.quit(); }
    // Casi siempre se pide desde la propia ventana, que mientras tanto no se puede tocar.
    cx.defer(farewell);
}

fn farewell(cx: &mut App) {
    let host = cx.global_mut::<Host>();
    if std::mem::replace(&mut host.leaving, true) { return; }
    let (window, home, own) = (host.window, host.home.clone(), host.own);
    host.tray = None;
    if !own || home.read(cx).on("localServer", false) || home.read(cx).trouble.is_some() { return cx.quit(); }
    // Recoger a los asistentes puede tardar un poco: se hace ya sin la ventana delante.
    let _ = window.update(cx, |_, window, _| { hide(window); });
    cx.global::<Link>().finish();
    let stopped = ask("stop", json!({ "wait": false }), cx);
    cx.spawn(async move |cx| {
        let limit = cx.background_executor().timer(FAREWELL);
        tokio::select! { _ = stopped => {} () = limit => {} }
        cx.update(|cx| cx.quit());
    }).detach();
}

/// Pone la ventana delante, esté escondida, minimizada o detrás de otra.
pub fn show(cx: &mut App) {
    let Some(window) = cx.try_global::<Host>().map(|host| host.window) else { return };
    let _ = window.update(cx, |_, window, _| {
        #[cfg(windows)]
        if let Some(handle) = handle(window) {
            use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_SHOW};
            // SAFETY: es la ventana de trex, que sigue viva mientras se usa aquí, en su propio hilo.
            unsafe { if !IsWindowVisible(handle).as_bool() { let _ = ShowWindow(handle, SW_SHOW); } }
        }
        window.activate_window();
    });
}

/// La esconde del todo. `false` si en este sistema no se puede: no habría forma de volver.
fn hide(_window: &Window) -> bool {
    #[cfg(windows)]
    if let Some(handle) = handle(_window) {
        // SAFETY: lo mismo que al enseñarla.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::ShowWindow(handle, windows::Win32::UI::WindowsAndMessaging::SW_HIDE) };
        return true;
    }
    false
}

#[cfg(windows)]
fn handle(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
    Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as _))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn only_one_window_keeps_the_mark() {
        let folder = std::env::temp_dir().join(format!("trex-marca-{}", std::process::id()));
        let mark = first(&folder);
        assert!(mark.is_some() && first(&folder).is_none());
        drop(mark);
        assert!(first(&folder).is_some(), "al cerrarse, otra puede abrir");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_running_server_lives_where_it_was_told_and_the_own_one_inside_the_data() {
        assert_eq!((Source::Running("a".into()).server(), Source::Own("a".into()).server()), (PathBuf::from("a"), PathBuf::from("a").join("server")));
    }
}
