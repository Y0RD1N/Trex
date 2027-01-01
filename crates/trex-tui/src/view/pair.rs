//! Vincular: el código en grande para escribirlo y el QR para no tener que hacerlo.
use ratatui::style::Style;
use trex_protocol::{PairingCode, RemoteStatus};

use super::{waiting, Pen, Sheet, LEFT, WIDEST};
use crate::app::App;
use crate::art::{big, Qr};
use crate::clock::countdown;
use crate::text::{clean, width};

const TRUST: &str = "Quien se vincula puede dar órdenes con tu usuario en este equipo.";
/// Lo que ocupa el código en grande, y con él la columna de la izquierda.
const COLUMN: u16 = 38;

/// `height` es lo que se ve: la hoja en la que se pinta puede ser más alta.
pub fn draw(app: &App, height: u16, pen: &mut Pen) -> Sheet {
    let Some(remote) = &app.data.remote else { return waiting(pen) };
    if let Some(code) = &app.code { return with_code(app, remote, code, height, pen); }
    let room = pen.width().min(WIDEST).saturating_sub(LEFT * 2);
    let (text, option, more) = match (remote.running, remote.settings.enabled) {
        (true, _) => ("Con tu móvil vinculado sigues los chats y contestas desde donde estés.", "Crear un código", "Sirve para un solo móvil y caduca a los cinco minutos."),
        (false, true) => ("Las conexiones están activadas, pero todavía no funcionan. Hasta entonces no se puede vincular nada.", "Ver qué pasa en Conexiones", ""),
        (false, false) => ("Para vincular un móvil, activa antes las conexiones.", "Ir a Conexiones", ""),
    };
    let look = pen.look;
    let focus = pen.paragraph(LEFT, 0, room, text, Style::new()) + 1;
    pen.put(LEFT, focus, "›", look.accent());
    pen.put(LEFT + 2, focus, option, look.strong());
    if more.is_empty() { return Sheet { rows: focus + 1, focus, caret: None }; }
    let y = pen.paragraph(LEFT, focus + 2, room, more, look.faint());
    Sheet { rows: pen.paragraph(LEFT, y, room, TRUST, look.faint()), focus, caret: None }
}

fn with_code(app: &App, remote: &RemoteStatus, code: &PairingCode, height: u16, pen: &mut Pen) -> Sheet {
    let look = pen.look;
    // Con el margen que pide la norma o, si no cabe, con la mitad, que los móviles también leen.
    let qr = Qr::new(&code.url).and_then(|qr| {
        let margin = [4, 2].into_iter().find(|margin| {
            let (columns, rows) = qr.size(*margin);
            columns + usize::from(LEFT + COLUMN + 2) < usize::from(pen.width()) && rows <= usize::from(height)
        })?;
        Some((qr.lines(margin), qr.size(margin).0 as u16))
    });
    let room = if qr.is_some() { COLUMN } else { pen.width().min(WIDEST).saturating_sub(LEFT * 2) };
    if let Some((lines, columns)) = &qr {
        let x = (pen.width() - columns - 1).min(LEFT + COLUMN + 8);
        for (line, y) in lines.iter().zip(0..) { pen.put(x, y, line, look.code()); }
    }

    let address = clean(code.url.split('#').next().unwrap_or_default());
    let intro = if qr.is_some() { "Escanea el QR con el móvil, o abre en él esta dirección:" } else { "Abre en el móvil esta dirección:" };
    let mut y = pen.paragraph(LEFT, 0, room, intro, Style::new());
    y = pen.paragraph(LEFT, y, room, &address, look.accent());
    if let Some(need) = need(remote) { y = pen.paragraph(LEFT, y, room, need, look.faint()); }
    y = pen.paragraph(LEFT, y + 1, room, "Y escribe este código:", Style::new());
    let focus = y;
    match big(&code.code).filter(|lines| width(&lines[0]) <= usize::from(room)) {
        Some(lines) => { for (line, row) in lines.iter().zip(y + 1..) { pen.put(LEFT, row, line, look.strong()); } y += 6; }
        None => { pen.put(LEFT, y + 1, &clean(&code.code), look.strong()); y += 3; }
    }
    let end = pen.put(LEFT, y, "Caduca en ", Style::new());
    pen.put(end, y, &countdown(code.expires_at, app.now), look.strong());
    y = pen.paragraph(LEFT, y + 1, room, "Sirve para un solo móvil.", Style::new()) + 1;
    Sheet { rows: pen.paragraph(LEFT, y, room, TRUST, look.faint()), focus, caret: None }
}

/// Lo que hace falta en el móvil para que la dirección se abra.
fn need(remote: &RemoteStatus) -> Option<&'static str> {
    let network = remote.networks.iter().find(|network| network.address == remote.settings.address)?;
    match network.kind.as_str() {
        "wireguard" => Some("Con WireGuard activado en el móvil."),
        "tailscale" => Some("Con Tailscale activado en el móvil."),
        "lan" => Some("Con el móvil en la misma wifi."),
        _ => None,
    }
}
