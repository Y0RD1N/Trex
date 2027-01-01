//! Acceso remoto: ver y dirigir los chats desde el móvil. Se aplica al momento, no con «Guardar cambios», y nace apagado. De
//! `RemoteSettings.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qrcode::{Color, EcLevel, QrCode};
use serde_json::json;
use trex_engine::chat::remote::time_ago;
use trex_protocol::{Network, PairingCode, RemoteSettings, RemoteStatus};

use super::pairing::{each_second, head, paired, remark, turn, Code, Live, Paired, Port};
use super::parts::{self, action, badge};
use crate::look::{Look, MONO};
use crate::ui::{off, press, u, Kind};
use crate::{clock, link};

/// Cada cuántos segundos se vuelve a mirar.
const EVERY: u64 = 4;

/// Un código a la vista: lo que lleva el QR y los móviles que ya había al pedirlo.
struct Open { code: Code, squares: Option<(usize, Vec<bool>)>, known: Vec<String> }

pub struct Remote { live: Live<RemoteStatus>, port: Port, open: Option<Open>, watch: Option<Task<()>> }

/// La red que se propone: la de WireGuard y, si no hay, la de Tailscale. Otra, solo si se elige.
fn suggested(networks: &[Network]) -> Option<&Network> { ["wireguard", "tailscale"].into_iter().find_map(|kind| networks.iter().find(|network| network.kind == kind)) }

fn kind_of(kind: &str) -> &'static str { match kind { "wireguard" => "WireGuard", "tailscale" => "Tailscale", "lan" => "Red local", _ => "Otra red" } }

fn squares(text: &str) -> Option<(usize, Vec<bool>)> { let code = QrCode::with_error_correction_level(text, EcLevel::M).ok()?; Some((code.width(), code.to_colors().into_iter().map(|color| color == Color::Dark).collect())) }

/// El QR, siempre oscuro sobre claro: del revés muchos móviles no lo leen.
fn picture((wide, dark): (usize, Vec<bool>)) -> impl IntoElement {
    const MARGIN: usize = 2;
    div().id("qr-emparejar").role(Role::Image).aria_label("Código QR para emparejar el móvil").flex_none().size(u(184.)).rounded(u(12.)).bg(rgb(0xfbf8f0)).child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (scale, sides) = (window.scale_factor(), (wide + MARGIN * 2) as f32);
        // Cada cuadro acaba en un punto entero de la pantalla: así no quedan rayas entre ellos.
        let at = |from: Pixels, along: usize| px(((f32::from(from) + f32::from(bounds.size.width) * along as f32 / sides) * scale).round() / scale);
        for row in 0..wide {
            let line = &dark[row * wide..(row + 1) * wide];
            let mut from = 0;
            while from < wide {
                let long = line[from..].iter().take_while(|dark| **dark == line[from]).count();
                if line[from] { window.paint_quad(fill(Bounds::from_corners(point(at(bounds.left(), from + MARGIN), at(bounds.top(), row + MARGIN)), point(at(bounds.left(), from + long + MARGIN), at(bounds.top(), row + 1 + MARGIN))), rgb(0x16130e))); }
                from += long;
            }
        }
    }).size_full())
}

impl Remote {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = Port::new(window, cx, |page: &mut Self| &mut page.port, |page, port, cx| if page.live.value.as_ref().is_some_and(|status| status.settings.port != port) { page.apply(|settings| settings.port = port, cx); });
        Self { live: Live::default(), port, open: None, watch: None }
    }

    fn read(&mut self, cx: &mut Context<Self>) { let answer = link::ask("remote", json!({}), cx); Live::read(self, |page| &mut page.live, answer, |page, _| page.check(), cx); }

    /// El código se quita cuando caduca, cuando se apaga y cuando entró un móvil nuevo.
    fn check(&mut self) {
        let (Some(open), Some(status)) = (&self.open, &self.live.value) else { return };
        if !status.settings.enabled || open.code.over(clock::now()) || status.devices.iter().any(|device| !open.known.contains(&device.id)) { self.open = None; }
    }

    fn apply(&mut self, change: impl FnOnce(&mut RemoteSettings), cx: &mut Context<Self>) {
        let Some(status) = self.live.value.as_ref().filter(|_| !self.live.busy) else { return };
        let mut settings = status.settings.clone();
        change(&mut settings);
        if settings.enabled && settings.address.is_empty() {
            let Some(network) = suggested(&status.networks) else { self.live.trouble = Some("Elige primero en qué red escucha.".into()); cx.notify(); return };
            settings.address = network.address.clone();
        }
        let answer = link::ask("remote.configure", json!({ "settings": settings }), cx);
        Live::change(self, |page| &mut page.live, answer, |page, _| page.check(), cx);
    }

    fn pair(&mut self, cx: &mut Context<Self>) {
        let known = self.live.value.as_ref().map(|status| status.devices.iter().map(|device| device.id.clone()).collect()).unwrap_or_default();
        let answer = link::ask("pairing.start", json!({}), cx);
        Live::act(self, |page| &mut page.live, answer, |page, told, _| match serde_json::from_value::<PairingCode>(told) {
            Ok(told) => page.open = Some(Open { squares: Some(&told.url).filter(|url| !url.is_empty()).and_then(|url| squares(url)), code: Code { code: told.code, until: told.expires_at }, known }),
            Err(error) => page.live.trouble = Some(error.to_string().into()),
        }, cx);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) { if self.open.take().is_some() { drop(link::ask("pairing.cancel", json!({}), cx)); cx.notify(); } }

    fn switch(&self, status: &RemoteStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (on, still) = (status.settings.enabled, self.live.busy);
        let state = if !on { "Apagado" } else if status.running { "Escuchando" } else if status.error.is_some() { "Sin conexión" } else { "Arrancando…" };
        const ABOUT: &str = "Tus sesiones siguen en este PC; desde el móvil u otro equipo las ves y las diriges. Abre un servidor solo en la red que elijas y cada móvil se empareja una vez con un código.";
        parts::block(look).child(head(Some("phone"), "Control remoto", Some(ABOUT), Some(badge("remoto-estado", state, status.running, look).into_any_element()), look, window, cx))
            .child(turn("activar-remoto", "Activar el control remoto", "Activar", on, still, look).when(!still, |all| all.on_click(cx.listener(move |page, _, _, cx| page.apply(|settings| settings.enabled = !on, cx)))))
            .when(on, |all| all.children(status.error.clone().map(|why| parts::trouble("remoto-fallo", why, look))))
            .when(status.running && !status.urls.is_empty(), |all| all.child(div().id("direcciones-remoto").role(Role::List).aria_label("Direcciones del control remoto").flex().flex_wrap().gap(u(6.)).children(status.urls.iter().enumerate().map(|(at, url)| {
                // Se copian al pulsarlas: no se puede seleccionar una parte.
                let text = url.clone();
                press(("direccion", at), format!("Copiar {url}"), look).px(u(8.)).py(u(4.)).rounded(u(10.)).border_color(look.border).bg(look.app).font_family(MONO).text_size(u(12.)).hover(move |url| url.border_color(look.strong)).child(url.clone())
                    .on_click(move |_, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(text.clone())); crate::over::say("Dirección copiada.", cx); })
            }))))
    }

    fn networks(&self, status: &RemoteStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (at, still) = (&status.settings.address, self.live.busy);
        let selected = status.networks.iter().find(|network| network.address == *at);
        let missing = !at.is_empty() && selected.is_none();
        let row = |id: SharedString, name: &str, address: &str, kind: &'static str, color: (Hsla, Hsla), chosen: bool| {
            press(id, format!("{name}, {address}, {kind}"), look).role(Role::RadioButton).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False }).w_full().min_h(u(40.)).px(u(12.)).py(u(6.)).gap(u(10.)).rounded(u(12.))
                .border_color(if chosen { look.accent.opacity(0.55) } else { look.border }).when(chosen, |row| row.bg(look.accent.opacity(0.06))).when(!chosen, |row| row.hover(move |row| row.bg(look.hover)))
                .child(div().flex_none().size(u(14.)).rounded_full().border_1().border_color(if chosen { look.accent } else { look.dim }).flex().items_center().justify_center().when(chosen, |dot| dot.child(div().size(u(8.)).rounded_full().bg(look.accent))))
                .child(div().flex_1().min_w_0().truncate().text_size(u(13.)).child(name.to_string())).child(div().flex_none().font_family(MONO).text_size(u(12.)).child(address.to_string()))
                .child(div().flex_none().px(u(6.)).py(px(1.)).rounded(u(4.)).border_1().border_color(color.1).font_family(MONO).text_size(u(11.)).text_color(color.0).child(kind))
        };
        let search = action("buscar-redes", None, "Buscar", Kind::Plain, look).on_click(cx.listener(|page, _, _, cx| page.read(cx)));
        let list = div().id("redes-remoto").role(Role::RadioGroup).aria_label("Red del control remoto").flex().flex_col().gap(u(6.))
            .children(status.networks.iter().map(|network| {
                let color = match network.kind.as_str() { "wireguard" | "tailscale" => (look.ok, look.ok_tint.edge), "lan" => (look.muted, look.border), _ => (look.warn, look.warn_tint.edge) };
                let (chosen, to) = (network.address == *at, network.address.clone());
                off(row(SharedString::from(format!("red-{}-{}", network.name, network.address)), &network.name, &network.address, kind_of(&network.kind), color, chosen), still).when(!still && !chosen, |row| row.on_click(cx.listener(move |page, _, _, cx| { let to = to.clone(); page.apply(|settings| settings.address = to, cx); })))
            }))
            .when(missing, |all| all.child(row("red-ausente".into(), "No conectada ahora", at, "Se reintentará", (look.muted, look.border), true).border_dashed().cursor_default()))
            .when(status.networks.is_empty() && !missing, |all| all.child(parts::note("No hay ninguna red. Conecta tu VPN y pulsa «Buscar».", look)));
        parts::block(look).child(head(None, "Red", None, Some(search.into_any_element()), look, window, cx)).child(list)
            .children(selected.and_then(|network| match network.kind.as_str() { "lan" => Some(remark("Sin cifrar: úsala solo en casa. Desde fuera, WireGuard o Tailscale.", look)), "other" => Some(remark("Podría ser accesible desde internet. Mejor WireGuard o Tailscale.", look)), _ => None }))
            .child(div().flex().items_center().gap(u(12.)).text_size(u(12.)).text_color(look.muted).child("Puerto").child(self.port.show(status.settings.port, "Puerto", look, window, cx)))
    }

    fn tailscale(&self, status: &RemoteStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let tail = &status.tailscale;
        let name = tail.dns_name.clone().filter(|name| !name.is_empty());
        let ready = tail.installed && tail.running && name.is_some();
        let state = if !tail.installed { "No instalado".into() } else if !tail.running { "Sin conectar".into() } else { name.clone().unwrap_or_else(|| "Conectado".into()) };
        let on = status.settings.tailscale_serve;
        let still = self.live.busy || !ready && !on;
        let (mark, more) = parts::explain(&"Publicar con HTTPS".into(), Some("Tu móvil abre la dirección de este equipo en tu tailnet (como https://tu-pc.ts.net) con un certificado válido, y así la app se puede instalar en la pantalla de inicio. Requiere HTTPS activado en tu tailnet."), look, window, cx);
        parts::block(look).child(head(None, "Tailscale", None, Some(badge("tailscale-estado", state, ready, look).into_any_element()), look, window, cx))
            .child(div().child(turn("publicar-https", "Publicar con HTTPS mediante tailscale serve", div().flex().items_center().gap(u(6.)).child("Publicar con HTTPS").children(mark), on, still, look).when(!still, |all| all.on_click(cx.listener(move |page, _, _, cx| page.apply(|settings| settings.tailscale_serve = !on, cx))))).children(more))
    }

    fn devices(&self, status: &RemoteStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let idle = !status.running || self.live.busy;
        let pair = self.open.is_none().then(|| off(action("emparejar-movil", None, "Emparejar un móvil", Kind::Primary, look), idle).when(!idle, |button| button.on_click(cx.listener(|page, _, _, cx| page.pair(cx)))).into_any_element());
        let now = clock::now();
        let list: Vec<Paired> = status.devices.iter().map(|device| Paired { id: device.id.clone(), name: device.name.clone(), on: device.connected, state: if device.connected { "conectado ahora".into() } else { match time_ago(device.last_seen, now).as_str() { "" => "sin conexión".into(), "ahora" => "visto ahora".into(), "ayer" => "visto ayer".into(), ago => format!("visto hace {ago}") } } }).collect();
        let page = cx.entity();
        parts::block(look).child(head(None, "Dispositivos", None, pair, look, window, cx))
            .children(self.open.as_ref().map(|open| {
                let place = status.urls.first().cloned().unwrap_or_else(|| "la dirección de arriba".into());
                let steps = vec!["Escanea el código con el móvil.".into_any_element(), div().flex().flex_wrap().gap_x(u(4.)).child("O abre").child(div().min_w_0().font_family(MONO).text_color(look.text).child(place)).child("y escríbelo.").into_any_element()];
                open.code.panel(steps, open.squares.clone().map(|squares| picture(squares).into_any_element()), look, cx.listener(|page, _, _, cx| page.cancel(cx)))
            }))
            .when(list.is_empty() && self.open.is_none(), |all| all.child(parts::note(if status.running { "Ningún móvil emparejado." } else { "Activa el control remoto para emparejar un móvil." }, look)))
            .when(!list.is_empty(), |all| all.child(paired(list, self.live.busy, look, move |id, _, cx| page.update(cx, |page, cx| { let answer = link::ask("device.revoke", json!({ "id": id }), cx); Live::act(page, |page| &mut page.live, answer, |page, _, cx| page.read(cx), cx); }))))
    }

    /// Encendido y todavía sin escuchar: se mira más a menudo, para decirlo en cuanto esté.
    fn starting(&self) -> bool { self.live.value.as_ref().is_some_and(|status| status.settings.enabled && !status.running && status.error.is_none()) }
}

impl Render for Remote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        // Al salir de la página el código deja de valer.
        parts::left("remoto-a-la-vista", window, cx, |page, cx| { page.watch = None; page.cancel(cx); });
        if self.watch.is_none() {
            self.read(cx);
            self.watch = Some(each_second(cx, |page, turn, cx| {
                if page.open.is_some() { page.check(); cx.notify(); }
                if page.open.is_some() || page.starting() || turn.is_multiple_of(EVERY) { page.read(cx); }
            }));
        }
        let all = div().min_w_0().flex().flex_col().gap(u(16.));
        let Some(status) = self.live.value.take() else { return all.child(parts::block(look).child(match &self.live.trouble { Some(why) => parts::trouble("remoto-fallo", why.clone(), look).into_any_element(), None => parts::note("Comprobando el control remoto…", look).into_any_element() })) };
        let shown = all.child(self.switch(&status, look, window, cx)).child(self.networks(&status, look, window, cx)).child(self.tailscale(&status, look, window, cx)).child(self.devices(&status, look, window, cx)).children(self.live.trouble.clone().map(|why| parts::trouble("remoto-orden-fallo", why, look)));
        self.live.value = Some(status);
        shown
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn only_a_private_network_is_suggested() {
        let networks: Vec<Network> = [("Wi-Fi", "lan"), ("ts", "tailscale"), ("wg", "wireguard")].map(|(name, kind)| Network { name: name.into(), address: "10.0.0.1".into(), kind: kind.into() }).into();
        assert_eq!(suggested(&networks).map(|network| network.name.as_str()), Some("wg"));
        assert_eq!(suggested(&networks[..2]).map(|network| network.name.as_str()), Some("ts"));
        assert!(suggested(&networks[..1]).is_none());
    }

    #[test]
    fn the_code_is_square_and_starts_dark() {
        let (wide, dark) = squares("http://10.0.0.2:7999/#codigo=123456").unwrap();
        assert!(dark.len() == wide * wide && dark[..7].iter().all(|dark| *dark) && !dark[7]);
    }
}
