//! Las listas: Dispositivos, Proyectos, Chats y Registro.
use std::ops::Range;

use ratatui::style::Style;
use trex_protocol::{LogLevel, LogLine, SessionStatus, SessionSummary};

use super::{put_claw, waiting, Pen, LEFT, WIDEST};
use crate::app::App;
use crate::clock::{ago, day, time};
use crate::text::{clean, fit_end, width};

/// Donde empieza la primera columna, a la derecha del cursor.
const FIRST: u16 = LEFT + 2;

/// Las filas que se ven, con el cursor en medio siempre que se pueda.
fn window(cursor: usize, total: usize, room: usize) -> Range<usize> {
    let from = cursor.saturating_sub(room / 2).min(total.saturating_sub(room));
    from..(from + room).min(total)
}

/// Los nombres de las columnas y, si no se ve todo, por dónde se va.
fn heading(pen: &mut Pen, columns: &[(u16, &str)], cursor: usize, total: usize, room: usize) {
    let look = pen.look;
    for (x, name) in columns { pen.put(*x, 0, name, look.faint()); }
    if total <= room { return; }
    let place = format!("{} de {total}", cursor + 1);
    let at = pen.width().saturating_sub(place.len() as u16 + LEFT);
    pen.put(at, 0, &place, look.faint());
}

fn mark(pen: &mut Pen, y: u16) { pen.put(LEFT, y, "›", pen.look.accent()); }

/// La fila del final, la que añade algo a la lista.
fn last_row(pen: &mut Pen, y: u16, on: bool, text: &str) {
    if on { mark(pen, y); }
    pen.put(FIRST, y, text, if on { pen.look.strong() } else { Style::new() });
}

/// Una lista con su fila de añadir separada por un hueco. `row` pinta un elemento en su línea.
fn with_last_row(pen: &mut Pen, cursor: usize, total: usize, (empty, last): (&str, &str), columns: &[(u16, &str)], mut row: impl FnMut(&mut Pen, u16, usize, Style)) {
    if total == 0 {
        let y = pen.paragraph(LEFT, 0, pen.width().min(WIDEST).saturating_sub(LEFT * 2), empty, Style::new());
        return last_row(pen, y + 1, true, last);
    }
    // La cabecera, el hueco y la fila de añadir.
    let room = usize::from(pen.height().saturating_sub(3)).max(1);
    heading(pen, columns, cursor.min(total - 1), total, room);
    let shown = window(cursor, total, room);
    let end = 1 + shown.len() as u16;
    for (index, y) in shown.zip(1..) {
        let on = index == cursor;
        if on { mark(pen, y); }
        let style = if on { pen.look.strong() } else { Style::new() };
        row(pen, y, index, style);
    }
    last_row(pen, end + 1, cursor == total, last);
}

pub fn devices(app: &App, pen: &mut Pen) {
    let Some(remote) = &app.data.remote else { waiting(pen); return };
    let (wide, look) = (pen.width().min(WIDEST), pen.look);
    let name = wide.saturating_sub(FIRST + 2 + 16 + 2 + 10 + LEFT).clamp(12, 40);
    let (seen, linked) = (FIRST + name + 2, FIRST + name + 2 + 16 + 2);
    let texts = ("Todavía no hay ningún móvil vinculado.", "Vincular un móvil");
    let columns = [(FIRST, "Dispositivo"), (seen, "Última vez"), (linked, "Vinculado")];
    with_last_row(pen, app.cursor(), remote.devices.len(), texts, &columns, |pen, y, index, style| {
        let device = &remote.devices[index];
        pen.put_within(FIRST, y, name, &clean(&device.name), style);
        if device.connected { pen.put(seen, y, "conectado ahora", look.good()); } else { pen.put(seen, y, &ago(device.last_seen, app.now), Style::new()); }
        pen.put(linked, y, &day(device.created_at, app.offset), look.faint());
    });
}

pub fn projects(app: &App, pen: &mut Pen) {
    let Some(projects) = &app.data.projects else { waiting(pen); return };
    let wide = pen.width().min(WIDEST);
    let name = (wide / 3).clamp(12, 32);
    let (chats, path) = (FIRST + name + 2, FIRST + name + 2 + 5 + 2);
    let texts = ("No hay proyectos. Añade la carpeta de uno para abrir chats en ella.", "Añadir un proyecto");
    with_last_row(pen, app.cursor(), projects.len(), texts, &[(FIRST, "Proyecto"), (chats, "Chats"), (path, "Carpeta")], |pen, y, index, style| {
        let project = &projects[index];
        pen.put_within(FIRST, y, name, &clean(&project.name), style);
        if project.sessions > 0 { pen.put(chats, y, &format!("{:>5}", project.sessions), Style::new()); }
        let room = wide.saturating_sub(path + LEFT);
        pen.put(path, y, &fit_end(&clean(&project.path), room.into()), pen.look.faint());
    });
}

pub fn chats(app: &App, pen: &mut Pen) {
    let Some(chats) = &app.data.chats else { waiting(pen); return };
    let look = pen.look;
    let Some(chosen) = chats.get(app.cursor()) else {
        let room = pen.width().min(WIDEST).saturating_sub(LEFT * 2);
        pen.paragraph(LEFT, 0, room, "No hay chats abiertos. Los que empieces desde el móvil salen aquí.", Style::new());
        return;
    };
    // Debajo se cuenta más del elegido, si la lista no se queda sin sitio.
    let detail = if pen.height() >= 12 { 4 } else { 0 };
    let room = usize::from(pen.height().saturating_sub(1 + detail)).max(1);
    let wide = pen.width().min(WIDEST);
    let (state, project, provider) = (14, if wide >= 60 { 16 } else { 0 }, if wide >= 100 { 13 } else { 0 });
    let title = FIRST + state + 2;
    let title_room = wide.saturating_sub(title + project + provider + LEFT);
    let (project_at, provider_at) = (title + title_room + 2, title + title_room + project + 2);
    let mut columns = vec![(FIRST, "Estado"), (title, "Chat")];
    if project > 0 { columns.push((project_at, "Proyecto")); }
    if provider > 0 { columns.push((provider_at, "Asistente")); }
    heading(pen, &columns, app.cursor(), chats.len(), room);
    let shown = window(app.cursor(), chats.len(), room);
    let below = 2 + shown.len() as u16;
    for (index, y) in shown.zip(1..) {
        let (chat, on) = (&chats[index], index == app.cursor());
        if on { mark(pen, y); }
        let (word, style) = match chat.status {
            SessionStatus::Needs => ("te espera", look.accent()),
            SessionStatus::Working => ("trabajando", Style::new()),
            SessionStatus::Idle => ("en reposo", Style::new()),
            SessionStatus::Exited => ("cerrado", look.faint()),
        };
        let end = pen.put(FIRST, y, word, style);
        if chat.status == SessionStatus::Working { put_claw(app, pen, end + 1, y); }
        pen.put_within(title, y, title_room, &clean(&chat.title), if on { look.strong() } else { Style::new() });
        if project > 0 { pen.put_within(project_at, y, project - 2, &clean(&chat.project), look.faint()); }
        if provider > 0 { pen.put_within(provider_at, y, provider - 2, provider_name(&chat.provider), look.faint()); }
    }
    if detail > 0 { more(app, chosen, &mut pen.part(LEFT, below, wide.saturating_sub(LEFT * 2), 3)); }
}

/// Lo que no cabe en la fila: el título entero, qué hace o qué espera, con quién y desde cuándo.
fn more(app: &App, chat: &SessionSummary, pen: &mut Pen) {
    let look = pen.look;
    pen.put(0, 0, &clean(&chat.title), look.strong());
    let mut y = 1;
    if let Some(activity) = &chat.activity {
        pen.put(0, y, &clean(activity), if chat.status == SessionStatus::Needs { look.accent() } else { Style::new() });
        y += 1;
    }
    let model = chat.model.as_ref().map(|model| format!(" con {}", clean(model))).unwrap_or_default();
    pen.put(0, y, &format!("{}{model} en {}, {}", provider_name(&chat.provider), clean(&chat.project), ago(chat.updated_at, app.now)), look.faint());
}

fn provider_name(provider: &str) -> &str {
    match provider { "claude" => "Claude", "codex" => "Codex", "antigravity" => "Antigravity", "trex" => "Trex", other => other }
}

enum Row<'a> { Day(String), Line(&'a LogLine) }

pub fn log(app: &App, pen: &mut Pen) {
    let Some(lines) = &app.data.log else { waiting(pen); return };
    let look = pen.look;
    let Some(chosen) = lines.get(app.cursor()) else { pen.put(LEFT, 0, "El registro está vacío.", Style::new()); return };
    let (mut rows, mut cursor, mut last) = (Vec::with_capacity(lines.len() + 8), 0, String::new());
    for (index, line) in lines.iter().enumerate() {
        let day = day(line.at, app.offset);
        if day != last { rows.push(Row::Day(day.clone())); last = day; }
        if index == app.cursor() { cursor = rows.len(); }
        rows.push(Row::Line(line));
    }
    let detail = if pen.height() >= 12 { 4 } else { 0 };
    let shown = window(cursor, rows.len(), usize::from(pen.height().saturating_sub(detail)).max(1));
    let below = 1 + shown.len() as u16;
    for (index, y) in shown.zip(0..) {
        match &rows[index] {
            Row::Day(day) => { pen.put(LEFT, y, day, look.faint()); }
            Row::Line(line) => {
                if index == cursor { mark(pen, y); }
                let end = pen.put(FIRST, y, &time(line.at, app.offset), look.faint());
                pen.put(end + 2, y, &said(line), severity(line, pen));
            }
        }
    }
    // El texto entero de la línea elegida, cuando no cabe en la suya.
    if detail == 0 || width(&said(chosen)) + usize::from(FIRST) + 10 <= usize::from(pen.width()) { return; }
    pen.paragraph(LEFT, below, pen.width().saturating_sub(LEFT * 2), &said(chosen), severity(chosen, pen));
}

/// Lo grave lleva su palabra delante: sin color también se distingue.
fn said(line: &LogLine) -> String {
    match line.level {
        LogLevel::Info => clean(&line.text),
        LogLevel::Warn => format!("Aviso: {}", clean(&line.text)),
        LogLevel::Error => format!("Error: {}", clean(&line.text)),
    }
}

fn severity(line: &LogLine, pen: &Pen) -> Style {
    match line.level { LogLevel::Info => Style::new(), LogLevel::Warn => pen.look.warn(), LogLevel::Error => pen.look.bad() }
}
