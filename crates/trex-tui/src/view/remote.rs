//! Conexiones: por qué red y con qué puerto entran los móviles, y si pueden entrar.
use ratatui::style::Style;
use trex_protocol::RemoteStatus;

use super::{field, waiting, Pen, Sheet, LEFT, VALUES, WIDEST};
use crate::app::{remote_rows, App, RemoteRow};
use crate::look::Look;
use crate::text::clean;

/// En una frase, si se puede entrar y por dónde.
pub fn state(remote: &RemoteStatus, look: Look) -> (String, Style) {
    if remote.running { return (format!("Activadas en {}", clean(&remote.urls.join(" y "))), look.good()); }
    match (&remote.error, remote.settings.enabled) {
        (Some(error), _) => (clean(error), look.bad()),
        (None, true) => ("Activadas, esperando a que la red esté lista.".into(), look.warn()),
        (None, false) => ("Apagadas. Ahora no puede entrar ningún móvil.".into(), Style::new()),
    }
}

pub fn draw(app: &App, pen: &mut Pen) -> Sheet {
    let Some(remote) = &app.data.remote else { return waiting(pen) };
    let (look, room) = (pen.look, pen.width().min(WIDEST).saturating_sub(LEFT * 2));
    let (text, style) = state(remote, look);
    let mut y = pen.paragraph(LEFT, 0, room, &text, style) + 1;
    if remote.networks.is_empty() { y = field(pen, y, "Red", "Este equipo no está en ninguna red ahora mismo.", look.warn()) + 1; }

    let (mut focus, mut help, mut group) = (0, "", "");
    for (index, row) in remote_rows(remote).into_iter().enumerate() {
        let on = index == app.cursor();
        let label = match row { RemoteRow::Network(_) | RemoteRow::Missing(_) => "Red", RemoteRow::Port => "Puerto", RemoteRow::Https => "HTTPS", RemoteRow::Switch => " " };
        if label != group {
            y += u16::from(!group.is_empty());
            pen.put(LEFT, y, label, look.faint());
            group = label;
        }
        if on {
            pen.put(VALUES - 2, y, "›", look.accent());
            (focus, help) = (y, explain(row, remote));
        }
        let main = if on { look.strong() } else { Style::new() };
        match row {
            RemoteRow::Network(network) => {
                put_network(pen, y, network.address == remote.settings.address, kind(&network.kind), &network.address, main);
                pen.put(VALUES + 32, y, &clean(&network.name), look.faint());
            }
            RemoteRow::Missing(address) => {
                put_network(pen, y, true, "No conectada", address, main);
            }
            RemoteRow::Port => { pen.put(VALUES, y, &remote.settings.port.to_string(), main); }
            RemoteRow::Https => { pen.put(VALUES, y, if remote.settings.tailscale_serve { "Publicado con Tailscale" } else { "Sin publicar" }, main); }
            RemoteRow::Switch => { pen.put(VALUES, y, if remote.settings.enabled { "Apagar las conexiones" } else { "Activar las conexiones" }, main); }
        }
        y += 1;
    }
    Sheet { rows: pen.paragraph(LEFT, y + 1, room, help, look.faint()), focus, caret: None }
}

fn put_network(pen: &mut Pen, y: u16, chosen: bool, name: &str, address: &str, style: Style) {
    let mark = if chosen { pen.look.accent() } else { pen.look.faint() };
    pen.put(VALUES, y, if chosen { "●" } else { "○" }, mark);
    pen.put(VALUES + 2, y, name, style);
    pen.put(VALUES + 16, y, &clean(address), Style::new());
}

fn kind(kind: &str) -> &'static str {
    match kind { "wireguard" => "WireGuard", "tailscale" => "Tailscale", "lan" => "Red local", _ => "Otra red" }
}

/// Qué pasa con la fila en la que está el cursor.
fn explain(row: RemoteRow, remote: &RemoteStatus) -> &'static str {
    match row {
        RemoteRow::Network(network) => match network.kind.as_str() {
            "wireguard" => "Va cifrada. El móvil entra con su WireGuard activado, desde cualquier sitio.",
            "tailscale" => "Va cifrada. El móvil entra con su Tailscale activado, desde cualquier sitio.",
            "lan" => "Sin cifrar: úsala solo en casa. Desde fuera, WireGuard o Tailscale.",
            _ => "Podría ser accesible desde internet. Mejor WireGuard o Tailscale.",
        },
        RemoteRow::Missing(_) => "Es la que elegiste. En cuanto vuelva a estar conectada, se entra por ella.",
        RemoteRow::Port => "Va al final de la dirección. Si lo cambias, cambia también en los móviles ya vinculados.",
        RemoteRow::Https => "Tailscale publica una dirección https, la que necesitan los avisos y la app web del móvil.",
        RemoteRow::Switch if remote.settings.enabled => "Los móviles vinculados lo siguen estando: al activarlas otra vez, entran sin código.",
        RemoteRow::Switch => "Solo se escucha en la red elegida, nunca en todas.",
    }
}
