//! Un servidor inventado: lo que enseña `trex-server demo` y lo que pintan las pruebas. Nada de aquí es
//! de nadie.
use trex_protocol::{
    Assistant, Device, LogLevel, LogLine, Memory, Network, PairingCode, ProjectSummary, RemoteSettings, RemoteStatus, ServerStatus, SessionCounts,
    SessionStatus, SessionSummary,
};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub fn status(now: u64) -> ServerStatus {
    let mega = |megas: u64| megas << 20;
    ServerStatus {
        version: env!("CARGO_PKG_VERSION").into(),
        host: "frambuesa".into(),
        platform: "linux".into(),
        arch: "aarch64".into(),
        pid: 812,
        program: "/home/pi/.local/bin/trex-server".into(),
        started_at: now - 3 * DAY - 2 * HOUR,
        data_dir: "/home/pi/.local/share/trex-server".into(),
        sessions: counts(&sessions(now)),
        memory: Memory { server: mega(46), agents: mega(918), free: mega(5_340), total: mega(8_060) },
        installed: true,
    }
}

pub fn counts(chats: &[SessionSummary]) -> SessionCounts {
    let of = |status| chats.iter().filter(|chat| chat.status == status).count() as u32;
    SessionCounts { working: of(SessionStatus::Working), needs: of(SessionStatus::Needs), idle: of(SessionStatus::Idle), exited: of(SessionStatus::Exited) }
}

pub fn remote(now: u64) -> RemoteStatus {
    let network = |name: &str, address: &str, kind: &str| Network { name: name.into(), address: address.into(), kind: kind.into() };
    let device = |id: &str, name: &str, linked, seen, connected| {
        Device { id: id.into(), name: name.into(), created_at: now - linked, last_seen: now - seen, connected }
    };
    RemoteStatus {
        settings: RemoteSettings { enabled: true, address: "10.8.0.1".into(), port: 7340, tailscale_serve: false },
        running: true,
        error: None,
        urls: vec!["http://10.8.0.1:7340/".into()],
        networks: vec![network("wg0", "10.8.0.1", "wireguard"), network("tailscale0", "100.92.14.7", "tailscale"), network("eth0", "192.168.1.40", "lan")],
        devices: vec![device("d-7f3a", "iPhone de Ana", 41 * DAY, 0, true), device("d-91c2", "Tableta del salón", 12 * DAY, 3 * DAY, false)],
        tailscale: trex_protocol::Tailscale { installed: true, running: true, dns_name: Some("frambuesa.cola-ejemplo.ts.net".into()) },
    }
}

/// Lo que cambia al apagar o encender, o al elegir otra red.
pub fn configured(mut remote: RemoteStatus, settings: RemoteSettings) -> RemoteStatus {
    remote.running = settings.enabled;
    remote.urls = if settings.enabled { vec![format!("http://{}:{}/", settings.address, settings.port)] } else { Vec::new() };
    if settings.enabled && settings.tailscale_serve { remote.urls.insert(0, "https://frambuesa.cola-ejemplo.ts.net/".into()); }
    for device in &mut remote.devices { device.connected &= settings.enabled; }
    remote.settings = settings;
    remote
}

pub fn pairing(now: u64, address: &str) -> PairingCode {
    PairingCode { code: "K7Q4MX".into(), expires_at: now + 5 * MINUTE, url: format!("{address}#pair=K7Q4MX") }
}

pub fn projects() -> Vec<ProjectSummary> {
    let project = |id: &str, name: &str, path: &str, favorite, sessions| {
        ProjectSummary { id: id.into(), name: name.into(), path: path.into(), favorite, sessions }
    };
    vec![
        project("p-1", "mangi", "/home/pi/proyectos/mangi", true, 2),
        project("p-2", "trex", "/home/pi/proyectos/trex", false, 2),
        project("p-3", "Domótica", "/home/pi/casa/domotica/configuracion/automatizaciones", false, 1),
        project("p-4", "apuntes", "/mnt/disco/apuntes", false, 0),
    ]
}

pub fn sessions(now: u64) -> Vec<SessionSummary> {
    use SessionStatus::{Exited, Idle, Needs, Working};
    let chat = |id: &str, title: &str, project: &str, (provider, model): (&str, Option<&str>), status, activity: Option<&str>, past| SessionSummary {
        id: id.into(),
        title: title.into(),
        project: project.into(),
        provider: provider.into(),
        model: model.map(Into::into),
        status,
        activity: activity.map(Into::into),
        updated_at: now - past,
    };
    let (claude, codex) = (("claude", Some("claude-opus-5-6")), ("codex", Some("gpt-6-codex")));
    vec![
        chat("s-1", "Arregla el visor cuando el móvil está en horizontal", "mangi", claude, Needs, Some("Quiere ejecutar «npm run build»"), 2 * MINUTE),
        chat("s-2", "Pasa la cola de mensajes a Rust", "trex", codex, Working, Some("Edita src/cola.rs"), 0),
        chat("s-3", "Las persianas no bajan al anochecer", "Domótica", claude, Working, Some("Lee automatizaciones.yaml"), 0),
        chat("s-4", "Portadas borrosas en la biblioteca", "mangi", claude, Idle, None, 47 * MINUTE),
        chat("s-5", "Repaso de la documentación", "trex", ("claude", None), Exited, None, 2 * DAY),
    ]
}

pub fn assistants() -> Vec<Assistant> {
    let problem = "No se encuentra «codex» en este equipo. Se instala con: npm install -g @openai/codex";
    vec![
        Assistant { provider: "claude".into(), name: "Claude Code".into(), installed: true, version: Some("2.4.18".into()), problem: None },
        Assistant { provider: "codex".into(), name: "Codex".into(), installed: false, version: None, problem: Some(problem.into()) },
    ]
}

pub fn log(now: u64) -> Vec<LogLine> {
    let line = |past, level, text: &str| LogLine { at: now - past, level, text: text.into() };
    let version = env!("CARGO_PKG_VERSION");
    vec![
        line(3 * DAY + 2 * HOUR, LogLevel::Info, &format!("Trex {version} en marcha")),
        line(3 * DAY + 2 * HOUR - 4_000, LogLevel::Warn, "La red 10.8.0.1 no está conectada. Se vuelve a intentar sola."),
        line(3 * DAY + 2 * HOUR - 19_000, LogLevel::Info, "Conexiones abiertas en http://10.8.0.1:7340/"),
        line(DAY + 5 * HOUR, LogLevel::Info, "«Portadas borrosas en la biblioteca» (mangi) terminó"),
        line(DAY + 4 * HOUR, LogLevel::Error, "No se pudo guardar la conversación de «Repaso de la documentación»: no queda espacio en /home/pi/.local/share/trex-server"),
        line(47 * MINUTE, LogLevel::Info, "Proyecto añadido: apuntes"),
        line(2 * MINUTE, LogLevel::Info, "«Arregla el visor cuando el móvil está en horizontal» (mangi) espera tu respuesta"),
    ]
}
