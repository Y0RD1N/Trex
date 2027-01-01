//! El icono junto al reloj, para cuando trex sigue con la ventana cerrada. De `src-tauri/src/tray.rs`. Solo en Windows: en Linux GNOME no lo
//! enseña sin una extensión y la ventana se iría sin dejar forma de volver; en macOS no se ha podido probar.
use trex_protocol::RemoteStatus;

fn agents(count: usize) -> String { if count == 1 { "1 agente".into() } else { format!("{count} agentes") } }

/// Cuántos trabajan y cuántos esperan a la persona.
fn activity_line(working: usize, waiting: usize) -> String {
    let waits = if waiting == 1 { "espera tu respuesta" } else { "esperan tu respuesta" };
    match (working, waiting) {
        (0, 0) => "Ningún agente trabajando".into(),
        (working, 0) => format!("{} trabajando", agents(working)),
        (0, waiting) => format!("{} {waits}", agents(waiting)),
        (working, waiting) => format!("{} trabajando · {waiting} {waits}", agents(working)),
    }
}

fn remote_line(remote: &RemoteStatus) -> String {
    match remote.devices.iter().filter(|device| device.connected).count() {
        _ if !remote.settings.enabled => "Control remoto apagado".into(),
        _ if !remote.running => "Control remoto sin red todavía".into(),
        0 => "Control remoto activo".into(),
        1 => "Control remoto · 1 móvil conectado".into(),
        connected => format!("Control remoto · {connected} móviles conectados"),
    }
}

/// Lo que sale al pasar el ratón por encima.
fn tooltip(working: usize, waiting: usize) -> String { if (working, waiting) == (0, 0) { "trex".into() } else { format!("trex · {}", activity_line(working, waiting)) } }

#[cfg(windows)]
mod shown {
    use std::sync::atomic::{AtomicBool, Ordering};

    use gpui_kit::App;
    use serde_json::json;
    use tokio::sync::mpsc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    use super::*;
    use crate::{host, link::ask};

    const OPEN: &str = "abrir";
    const QUIT: &str = "salir";

    enum Said { Open, Quit, Near }

    pub struct Tray { icon: TrayIcon, activity: MenuItem, remote: MenuItem, said: (usize, usize) }

    /// Los avisos de la biblioteca solo se pueden pedir una vez, así que se escuchan mientras dure trex aunque el icono se quite y se ponga.
    fn listen(cx: &mut App) {
        static HEARD: AtomicBool = AtomicBool::new(false);
        if HEARD.swap(true, Ordering::Relaxed) { return; }
        let (tell, mut told) = mpsc::unbounded_channel();
        let near = tell.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| { let _ = match event.id.0.as_str() { OPEN => tell.send(Said::Open), QUIT => tell.send(Said::Quit), _ => Ok(()) }; }));
        TrayIconEvent::set_event_handler(Some(move |event| {
            let _ = match event {
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => near.send(Said::Open),
                TrayIconEvent::Enter { .. } => near.send(Said::Near),
                _ => Ok(()),
            };
        }));
        cx.spawn(async move |cx| while let Some(said) = told.recv().await {
            match said {
                Said::Open => cx.update(host::show),
                Said::Quit => cx.update(host::leave),
                // Al acercar el ratón, lo del control remoto se pone al día antes de que se abra el menú.
                Said::Near => {
                    let answer = cx.update(|cx| ask("remote", json!({}), cx)).await;
                    let Some(status) = answer.ok().and_then(Result::ok).and_then(|status| serde_json::from_value::<RemoteStatus>(status).ok()) else { continue };
                    cx.update(|cx| host::tray(cx, |tray| tray.remote.set_text(remote_line(&status))));
                }
            }
        }).detach();
    }

    impl Tray {
        /// Sin icono no se esconde nada: no habría forma de volver.
        pub fn new(cx: &mut App) -> Option<Self> {
            let (open, quit) = (MenuItem::with_id(OPEN, "Abrir trex", true, None), MenuItem::with_id(QUIT, "Salir", true, None));
            let (activity, remote) = (MenuItem::new(activity_line(0, 0), false, None), MenuItem::new("Control remoto", false, None));
            let menu = Menu::with_items(&[&open, &PredefinedMenuItem::separator(), &activity, &remote, &PredefinedMenuItem::separator(), &quit]).ok()?;
            let picture = image::load_from_memory(include_bytes!("../assets/tray.png")).ok()?.into_rgba8();
            let (wide, tall) = picture.dimensions();
            let icon = TrayIconBuilder::new().with_icon(Icon::from_rgba(picture.into_raw(), wide, tall).ok()?).with_tooltip(tooltip(0, 0)).with_menu(Box::new(menu)).with_menu_on_left_click(false).build()
                .inspect_err(|error| eprintln!("No se pudo poner el icono de la bandeja: {error}")).ok()?;
            listen(cx);
            Some(Self { icon, activity, remote, said: (0, 0) })
        }

        pub fn activity(&mut self, working: usize, waiting: usize) {
            if std::mem::replace(&mut self.said, (working, waiting)) == (working, waiting) { return; }
            self.activity.set_text(activity_line(working, waiting));
            let _ = self.icon.set_tooltip(Some(tooltip(working, waiting)));
        }
    }
}

#[cfg(windows)]
pub use shown::Tray;

#[cfg(not(windows))]
pub struct Tray;

#[cfg(not(windows))]
impl Tray {
    pub fn new(_: &mut gpui_kit::App) -> Option<Self> { None }
    pub fn activity(&mut self, _: usize, _: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use trex_protocol::{Device, RemoteSettings};

    #[test]
    fn it_counts_who_works_and_who_waits() {
        let said = [(0, 0), (1, 0), (3, 0), (0, 1), (0, 2), (2, 1)].map(|(working, waiting)| activity_line(working, waiting));
        assert_eq!(said, ["Ningún agente trabajando", "1 agente trabajando", "3 agentes trabajando", "1 agente espera tu respuesta", "2 agentes esperan tu respuesta", "2 agentes trabajando · 1 espera tu respuesta"]);
        assert_eq!((tooltip(0, 0), tooltip(1, 0)), ("trex".into(), "trex · 1 agente trabajando".into()));
    }

    #[test]
    fn it_says_whether_phones_can_get_in_and_who_is_there() {
        let status = |enabled, running, connected| RemoteStatus { settings: RemoteSettings { enabled, ..Default::default() }, running, error: None, urls: Vec::new(), networks: Vec::new(), tailscale: Default::default(),
            devices: (0..3).map(|at| Device { id: at.to_string(), name: "móvil".into(), created_at: 0, last_seen: 0, connected: at < connected }).collect() };
        let said = [status(false, false, 0), status(true, false, 0), status(true, true, 0), status(true, true, 1), status(true, true, 2)].map(|status| remote_line(&status));
        assert_eq!(said, ["Control remoto apagado", "Control remoto sin red todavía", "Control remoto activo", "Control remoto · 1 móvil conectado", "Control remoto · 2 móviles conectados"]);
    }
}
