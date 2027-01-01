//! Cómo se ve. Aquí solo se pinta: lo que hay sale de [`App`] y nada lo cambia.
//!
//! Sin recuadros. Arriba, de qué equipo es esto y las pestañas; en medio, una sola cosa; abajo, lo que
//! acaba de pasar y las teclas que valen ahí.
mod lists;
mod page;
mod pair;
mod pen;
mod remote;
mod status;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::Frame;

use crate::app::{App, Link, Page, Tab, Tone};
use crate::art::claw;
use crate::look::Look;
use crate::text::{clean, width, wrap};
use pen::Pen;

/// Donde empieza todo: una columna de margen.
const LEFT: u16 = 1;
/// Donde empiezan los valores de una ficha, a la derecha de sus etiquetas.
const VALUES: u16 = 15;
/// Lo más ancho que se escribe: más allá, una línea cuesta de seguir.
const WIDEST: u16 = 112;

pub fn draw(app: &App, frame: &mut Frame) {
    let area = frame.area();
    let mut pen = Pen::new(frame.buffer_mut(), area, app.look);
    let (width, height) = (pen.width(), pen.height());
    let absent = matches!(app.link, Link::Absent { .. });
    let message = message(app).map(|message| (wrap(&message.text, usize::from(width.saturating_sub(LEFT * 2 + 4))), message));
    let lines = message.as_ref().map_or(0, |(lines, _)| lines.len().min(3)) as u16;

    // Con poca altura manda lo de en medio: se van quitando la cabecera, la raya y el hueco del aviso.
    let (top, foot) = match height {
        0..4 => (0, 0),
        4..12 => (u16::from(!absent), 1 + lines),
        _ => (if absent { 2 } else { 3 }, 1 + lines.max(1)),
    };
    if top > 1 { header(app, &mut pen); }
    if top > 0 && !absent { tabs(app, &mut pen, if top > 1 { 1 } else { 0 }, top > 1); }

    let room = height.saturating_sub(top + foot);
    let caret = body(app, &mut pen.part(0, top, width, room));
    if let Some((lines, message)) = message.filter(|_| foot > 0) {
        for (row, line) in lines.iter().take(3).enumerate() {
            let end = pen.put(LEFT, height - 1 - lines.len().min(3) as u16 + row as u16, line, message.style);
            if message.moving && row + 1 == lines.len() { put_claw(app, &mut pen, end + 1, height - 2); }
        }
    }
    if foot > 0 { keys(app, &mut pen, height - 1); }
    if let Some(caret) = caret { frame.set_cursor_position(caret); }
}

/// La pantalla elegida, o la pregunta que haya que contestar antes. Devuelve dónde se escribe, si se escribe.
fn body(app: &App, pen: &mut Pen) -> Option<(u16, u16)> {
    match (&app.page, &app.link, app.tab) {
        (Some(Page::Choice(choice)), ..) => scrolled(pen, |pen| page::choice(choice, pen)),
        (Some(Page::Ask(ask)), ..) => scrolled(pen, |pen| page::ask(ask, pen)),
        (None, Link::Absent { .. }, _) => {
            let skull = pen.height() >= 18;
            scrolled(pen, |pen| page::absent(app, skull, pen))
        }
        (None, _, Tab::Remote) => scrolled(pen, |pen| remote::draw(app, pen)),
        (None, _, Tab::Pair) => {
            let height = pen.height();
            scrolled(pen, |pen| pair::draw(app, height, pen))
        }
        (None, _, tab) => {
            match tab {
                Tab::Devices => lists::devices(app, pen),
                Tab::Projects => lists::projects(app, pen),
                Tab::Chats => lists::chats(app, pen),
                Tab::Assistants => status::assistants(app, pen),
                Tab::Log => lists::log(app, pen),
                _ => status::draw(app, pen),
            }
            None
        }
    }
}

/// Lo que ocupa algo ya pintado y qué parte importa más.
#[derive(Default)]
struct Sheet {
    rows: u16,
    /// La fila del cursor.
    focus: u16,
    /// En esa fila, la columna en la que se escribe.
    caret: Option<u16>,
}

/// Pinta en una hoja más alta que el hueco y enseña el trozo en el que está el cursor: en la terminal de
/// un móvil no cabe ni la mitad de una pantalla.
fn scrolled(pen: &mut Pen, paint: impl FnOnce(&mut Pen) -> Sheet) -> Option<(u16, u16)> {
    let area = Rect::new(0, 0, pen.width(), pen.height().max(80));
    let mut whole = Buffer::empty(area);
    let sheet = paint(&mut Pen::new(&mut whole, area, pen.look));
    let from = sheet.focus.saturating_sub(pen.height() / 2).min(sheet.rows.saturating_sub(pen.height()));
    pen.copy(&whole, from);
    pen.position(sheet.caret?, sheet.focus - from)
}

fn header(app: &App, pen: &mut Pen) {
    let look = pen.look;
    let (summary, style, moving) = summary(app);
    let claws = if moving { 4 } else { 0 };
    let at = pen.width().saturating_sub(width(&summary) as u16 + claws + LEFT);
    let end = pen.put(LEFT, 0, "trex", look.accent().add_modifier(Modifier::BOLD)) + 2;
    let host = app.data.status.as_ref().map(|status| clean(&status.host)).unwrap_or_default();
    pen.put_within(end, 0, at.saturating_sub(end + 2), &host, Style::new());
    if at > end {
        let end = pen.put(at, 0, &summary, style);
        if moving { put_claw(app, pen, end + 1, 0); }
    }
}

/// Lo primero que se quiere saber: si alguien te espera, si hay trabajo en marcha o si pasa algo.
fn summary(app: &App) -> (String, Style, bool) {
    let look = app.look;
    let sessions = app.data.status.as_ref().map(|status| status.sessions).unwrap_or_default();
    match app.link {
        Link::Connecting => ("conectando".into(), look.faint(), true),
        Link::Lost { .. } => ("sin conexión".into(), look.warn(), true),
        Link::Absent { .. } => ("sin servidor".into(), look.faint(), false),
        Link::Online if sessions.needs == 1 => ("1 chat te espera".into(), look.accent(), false),
        Link::Online if sessions.needs > 1 => (format!("{} chats te esperan", sessions.needs), look.accent(), false),
        Link::Online if sessions.working > 0 => (format!("{} trabajando", sessions.working), Style::new(), true),
        Link::Online => ("en marcha".into(), look.faint(), false),
    }
}

fn tabs(app: &App, pen: &mut Pen, y: u16, rule: bool) {
    let look = pen.look;
    // Los números solo se enseñan si sobra sitio, pero valen siempre.
    let numbered = pen.width() >= 100;
    let gap = if numbered { 2 } else { 1 };
    let number = |tab: Tab| if numbered { format!("{} ", tab as usize + 1) } else { String::new() };
    let total: usize = Tab::ALL.iter().map(|tab| number(*tab).len() + width(tab.title()) + gap).sum();
    let mut x = LEFT;
    let mut active = (0, 0);
    if total > usize::from(pen.width()) {
        let start = pen.put(x, y, &format!("{}/{} ", app.tab as usize + 1, Tab::ALL.len()), look.faint());
        active = (start, pen.put(start, y, app.tab.title(), look.strong()));
    } else {
        for tab in Tab::ALL {
            let start = pen.put(x, y, &number(tab), look.faint());
            let on = tab == app.tab;
            let end = pen.put(start, y, tab.title(), if on { look.strong() } else { look.faint() });
            if on { active = (x, end); }
            x = end + gap as u16;
        }
    }
    if rule {
        pen.put(0, y + 1, &"─".repeat(pen.width().into()), look.faint());
        pen.put(active.0, y + 1, &"▀".repeat((active.1 - active.0).into()), look.accent());
    }
}

struct Message { text: String, style: Style, moving: bool }

/// Lo que se cuenta encima de las teclas.
fn message(app: &App) -> Option<Message> {
    if let Some(busy) = app.busy { return Some(Message { text: busy.into(), style: Style::new(), moving: true }); }
    if let Some(note) = &app.note { return Some(Message { text: clean(&note.text), style: tone(app.look, note.tone), moving: false }); }
    if let Link::Lost { .. } = app.link {
        let text = "Se ha cortado la conexión con el servidor. Volviendo a conectar".into();
        return Some(Message { text, style: app.look.warn(), moving: true });
    }
    None
}

fn tone(look: Look, tone: Tone) -> Style {
    match tone { Tone::Good => look.good(), Tone::Warn => look.warn(), Tone::Bad => look.bad() }
}

/// Las teclas que valen ahora, de la más útil a la menos: si no caben todas, se pierden las últimas.
fn keys(app: &App, pen: &mut Pen, y: u16) {
    const LEAVE: (&str, &str) = ("Esc", "salir");
    const TABS: (&str, &str) = ("←→ 1-8", "cambiar de pestaña");
    let keys = match (&app.page, &app.link) {
        (Some(Page::Choice(_)), _) => vec![("Intro", "aceptar"), ("↑↓", "elegir"), ("Esc", "volver")],
        (Some(Page::Ask(_)), _) => vec![("Intro", "aceptar"), ("Esc", "volver")],
        (None, Link::Absent { .. }) => vec![("Intro", "aceptar"), ("↑↓", "elegir"), LEAVE],
        (None, _) => {
            let enter = app.on_enter().map(|does| ("Intro", does));
            let more = match app.tab { Tab::Log => Some(("Fin", "ir a lo último")), Tab::Pair if app.code.is_some() => Some(("Esc", "anularlo")), _ => None };
            let leave = (app.tab != Tab::Pair || app.code.is_none()).then_some(LEAVE);
            [enter, app.can_move().then_some(("↑↓", "mover")), more, leave, Some(TABS)].into_iter().flatten().collect()
        }
    };
    let mut x = LEFT;
    for (key, does) in keys {
        if usize::from(x) + width(key) + 1 + width(does) > usize::from(pen.width()) { break; }
        let end = pen.put(x, y, key, Style::new());
        x = pen.put(end + 1, y, does, pen.look.faint()) + 3;
    }
}

fn put_claw(app: &App, pen: &mut Pen, x: u16, y: u16) {
    let (claw, fading) = claw(app.now);
    let style = if fading { pen.look.faint() } else { pen.look.accent() };
    pen.put(x, y, claw, style);
}

/// Aún no ha contestado. Casi nunca da tiempo a leerlo.
fn waiting(pen: &mut Pen) -> Sheet {
    pen.put(LEFT, 0, "Preguntando al servidor…", pen.look.faint());
    Sheet { rows: 1, ..Sheet::default() }
}

/// Una etiqueta y su valor, que puede ocupar varias líneas. Devuelve la fila siguiente.
fn field(pen: &mut Pen, y: u16, label: &str, value: &str, style: Style) -> u16 {
    let room = pen.width().min(WIDEST).saturating_sub(VALUES + LEFT);
    pen.put_within(LEFT, y, VALUES - LEFT - 1, label, pen.look.faint());
    pen.paragraph(VALUES, y, room, value, style).max(y + 1)
}
