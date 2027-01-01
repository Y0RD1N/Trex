//! Estado y Asistentes: las dos fichas que solo se leen.
use ratatui::style::Style;
use trex_protocol::{Memory, ServerStatus};

use super::{field, put_claw, waiting, Pen, LEFT, VALUES, WIDEST};
use crate::app::App;
use crate::art::skull;
use crate::clock::lasting;
use crate::text::{bytes, clean, count, width};
use crate::view::remote::state;

/// Desde qué ancho cabe el cráneo al lado de la ficha.
const WITH_SKULL: u16 = 112;

pub fn draw(app: &App, pen: &mut Pen) {
    let Some(status) = &app.data.status else { waiting(pen); return };
    if pen.width() >= WITH_SKULL {
        let at = pen.width().min(WIDEST + 30) - 31;
        put_skull(&mut pen.part(at, 0, 29, 9));
        return facts(app, status, &mut pen.part(0, 0, at - 2, u16::MAX));
    }
    facts(app, status, pen);
}

fn facts(app: &App, status: &ServerStatus, pen: &mut Pen) {
    let plain = Style::new();
    let since = lasting(app.now.saturating_sub(status.started_at));
    let mut y = field(pen, 0, "Servidor", &format!("Trex {}, en marcha desde hace {since}", clean(&status.version)), plain);
    let system = match status.platform.as_str() { "linux" => "Linux", "macos" => "macOS", "windows" => "Windows", other => other };
    y = field(pen, y, "Equipo", &clean(&format!("{}, {system} {}", status.host, status.arch)), plain);
    let start = if status.installed { "Automático" } else { "A mano. Para que arranque solo: trex-server service install" };
    y = field(pen, y, "Arranque", start, plain) + 1;
    if let Some(remote) = &app.data.remote {
        let (text, style) = state(remote, pen.look);
        y = field(pen, y, "Conexiones", &text, style);
        let on = remote.devices.iter().filter(|device| device.connected).count();
        let linked = if remote.devices.is_empty() { "Ningún móvil vinculado".into() } else { count(remote.devices.len(), "móvil vinculado", "móviles vinculados") };
        y = field(pen, y, "", &if on > 0 { format!("{linked}, {} ahora", count(on, "conectado", "conectados")) } else { linked }, plain) + 1;
    }
    y = chats(app, status, pen, y) + 1;
    if status.memory.total > 0 { y = memory(status.memory, pen, y) + 1; }
    y = field(pen, y, "Carpeta", &clean(&status.data_dir), plain) + 1;
    // Es lo que más extraña a quien entra por SSH: esto es solo una ventana al servidor.
    pen.paragraph(LEFT, y, pen.width().saturating_sub(LEFT * 2), "Puedes cerrar esta pantalla y la sesión: el servidor sigue en marcha.", pen.look.faint());
}

fn chats(app: &App, status: &ServerStatus, pen: &mut Pen, y: u16) -> u16 {
    let (look, sessions) = (pen.look, status.sessions);
    let kinds = [
        (sessions.needs, if sessions.needs == 1 { "te espera" } else { "te esperan" }, look.accent()),
        (sessions.working, "trabajando", Style::new()),
        (sessions.idle, "en reposo", Style::new()),
        (sessions.exited, if sessions.exited == 1 { "cerrado" } else { "cerrados" }, look.faint()),
    ];
    if kinds.iter().all(|(total, ..)| *total == 0) { return field(pen, y, "Chats", "Ninguno abierto", Style::new()); }
    let next = field(pen, y, "Chats", "", Style::new());
    let mut x = VALUES;
    for (total, what, style) in kinds.into_iter().filter(|(total, ..)| *total > 0) {
        x = pen.put(x, y, &format!("{total} {what}"), style);
        if what == "trabajando" { put_claw(app, pen, x + 1, y); x += 4; }
        x += 3;
    }
    next
}

/// La memoria como un corte del terreno: abajo del todo lo de Trex y, encima, lo demás.
fn memory(memory: Memory, pen: &mut Pen, y: u16) -> u16 {
    let look = pen.look;
    let used = memory.server.saturating_add(memory.agents);
    let layers = [
        ("█", "servidor", memory.server, look.accent()),
        ("▓", "asistentes", memory.agents, Style::new()),
        ("▒", "lo demás", memory.total.saturating_sub(memory.free.saturating_add(used)), look.faint()),
        ("░", "libre", memory.free, look.faint()),
    ];
    let room = u64::from(pen.width().min(80).saturating_sub(VALUES + LEFT));
    field(pen, y, "Memoria", "", Style::new());
    let mut x = VALUES;
    for (index, (fill, _, size, style)) in layers.into_iter().enumerate() {
        // Lo que hay, por poco que sea, se ve; lo libre se queda con lo que falte.
        let cells = if index == 3 { room.saturating_sub(u64::from(x - VALUES)) } else { (size.saturating_mul(room) / memory.total).max(u64::from(size > 0)) };
        x = pen.put(x, y, &fill.repeat(cells as usize), style);
    }
    for (index, (fill, name, size, style)) in (0..).zip(layers) {
        let (x, y) = (VALUES + index % 2 * 22, y + 1 + index / 2);
        let end = pen.put(x, y, fill, style);
        pen.put(end + 1, y, &format!("{name} {}", bytes(size)), Style::new());
    }
    y + 3
}

pub fn put_skull(pen: &mut Pen) {
    use crate::art::Eye;
    let look = pen.look;
    for (row, cells) in skull().enumerate() {
        for (column, (letter, eye)) in cells.into_iter().enumerate() {
            let (letter, style) = match eye {
                Eye::No => (letter, Style::new()),
                // Sin color, la cuenca se queda vacía.
                Eye::Ink if !look.has_color() => (' ', Style::new()),
                Eye::Ink => (letter, look.accent()),
                Eye::Paper => (letter, look.accent().fg.map_or(Style::new(), |color| Style::new().bg(color))),
            };
            pen.put(column as u16, row as u16, letter.encode_utf8(&mut [0; 4]), style);
        }
    }
}

pub fn assistants(app: &App, pen: &mut Pen) {
    let Some(assistants) = &app.data.assistants else { waiting(pen); return };
    let look = pen.look;
    let mut y = 0;
    for assistant in assistants {
        let (state, style) = match (assistant.installed, &assistant.problem) {
            (false, _) => ("Sin instalar", look.faint()),
            (true, Some(_)) => ("Falta un paso", look.warn()),
            (true, None) => ("Listo", look.good()),
        };
        let next = field(pen, y, &clean(&assistant.name), state, style);
        if let Some(version) = &assistant.version { pen.put(VALUES + width(state) as u16 + 3, y, &format!("versión {}", clean(version)), look.faint()); }
        y = assistant.problem.as_ref().map_or(next, |problem| field(pen, next, "", &clean(problem), Style::new())) + 1;
    }
    pen.paragraph(LEFT, y, pen.width().min(WIDEST).saturating_sub(LEFT * 2), "Trabajan con la cuenta que tengan iniciada en este equipo.", look.faint());
}
