//! Navegador: el de pruebas y el de la persona, con la extensión de Trex. Se aplica al momento, no con «Guardar cambios», y nace
//! apagado. De `ChromeBridgeSettings.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};

use super::pairing::{self, each_second, head, paired, remark, turn, Code, Live, Paired, Port};
use super::parts::{self, action, badge};
use crate::look::Look;
use crate::ui::{off, tip, u, Choice, Kind};
use crate::{clock, files, link};

/// El puerto que trae la extensión: con otro hay que escribirlo en ella.
const USUAL_PORT: u16 = 7341;
/// La primera extensión que sabe contar qué cambió tras cada acción.
const TELLS: [u32; 3] = [0, 3, 0];
/// Cada cuántos segundos se vuelve a mirar, y con un código a la vista.
const EVERY: u64 = 4;

#[derive(Deserialize)]
struct Browser { id: String, name: String, connected: bool, version: Option<String> }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bridge { enabled: bool, lab_enabled: bool, port: u16, running: bool, error: Option<String>, connected: bool, pairing: bool, extension_path: Option<String>, browsers: Vec<Browser>, after_action: String }

/// Si una extensión es anterior a la que cuenta qué cambió. Si no dice su versión no se sabe.
fn old(version: Option<&str>) -> bool {
    let Some(version) = version.filter(|version| !version.is_empty()) else { return false };
    let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
    [(); 3].map(|()| parts.next().unwrap_or(0)) < TELLS
}

/// El código y si el servidor ya confirmó que lo tiene abierto: hasta entonces, su «no hay ninguno» es de antes de pedirlo.
struct Open { code: Code, seen: bool }

pub struct Browsers { live: Live<Bridge>, port: Port, open: Option<Open>, watch: Option<Task<()>> }

impl Browsers {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = Port::new(window, cx, |page: &mut Self| &mut page.port, |page, port, cx| if page.live.value.as_ref().is_some_and(|bridge| bridge.port != port) { page.configure(json!({ "port": port }), cx); });
        Self { live: Live::default(), port, open: None, watch: None }
    }

    fn read(&mut self, cx: &mut Context<Self>) { let answer = link::run("browser_bridge_status", json!({}), cx); Live::read(self, |page| &mut page.live, answer, |page, _| page.check(), cx); }

    /// El código se quita cuando caduca, cuando se apaga y cuando ya se usó.
    fn check(&mut self) {
        let (Some(open), Some(bridge)) = (&mut self.open, &self.live.value) else { return };
        if !bridge.enabled || open.code.over(clock::now()) || !bridge.pairing && open.seen { self.open = None; } else if bridge.pairing { open.seen = true; }
    }

    fn configure(&mut self, change: Value, cx: &mut Context<Self>) {
        let Some(bridge) = self.live.value.as_ref().filter(|_| !self.live.busy) else { return };
        let mut settings = json!({ "enabled": bridge.enabled, "port": bridge.port });
        for (name, value) in change.as_object().into_iter().flatten() { settings[name] = value.clone(); }
        let answer = link::run("browser_bridge_configure", json!({ "settings": settings }), cx);
        Live::change(self, |page| &mut page.live, answer, |page, _| page.check(), cx);
    }

    fn pair(&mut self, cx: &mut Context<Self>) {
        let answer = link::run("browser_bridge_pairing_start", json!({}), cx);
        Live::act(self, |page| &mut page.live, answer, |page, told, cx| {
            page.open = told["code"].as_str().map(|code| Open { code: Code { code: code.into(), until: told["expiresAt"].as_f64().unwrap_or_default() as u64 }, seen: false });
            page.read(cx);
        }, cx);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) { if self.open.take().is_some() { drop(link::run("browser_bridge_pairing_cancel", json!({}), cx)); cx.notify(); } }

    fn lab(&self, bridge: &Bridge, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ready = bridge.lab_enabled && bridge.running;
        let state = badge("pruebas-estado", if !bridge.lab_enabled { "Apagado" } else if bridge.running { "Activo" } else { "Sin conexión" }, ready, look);
        let (on, still) = (bridge.lab_enabled, self.live.busy);
        const NAME: &str = "Permitir que los agentes prueben páginas con Chromium";
        parts::block(look).child(head(Some("globe"), "Navegador de pruebas", None, Some(state.into_any_element()), look, window, cx))
            .child(turn("navegador-de-pruebas", NAME, NAME, on, still, look).when(!still, |all| all.on_click(cx.listener(move |page, _, _, cx| page.configure(json!({ "labEnabled": !on }), cx)))))
            .child(remark("Cada chat abre un perfil temporal al iniciar la primera prueba. Usa Chrome, Chromium o Edge instalado. Los agentes pueden consultar páginas, registros y capturas. No comparte tus cuentas. Desactivar cierra los perfiles de prueba.", look))
            .child(remark("Abre un chat nuevo tras cambiar las conexiones para que el agente reciba las herramientas disponibles.", look))
            // Con el otro navegador apagado, su puerto no se ve en ningún otro sitio.
            .when(on && !bridge.enabled, |all| all.children(bridge.error.clone().map(|why| div().flex().flex_col().gap(u(8.)).child(parts::trouble("pruebas-fallo", why, look)).child(self.port.show(bridge.port, "Puerto del puente de pruebas", look, window, cx)))))
    }

    fn own(&self, bridge: &Bridge, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let state = if !bridge.enabled { "Apagado" } else if bridge.connected { "Conectado" } else if bridge.running { "Esperando a la extensión" } else if bridge.error.is_some() { "Sin conexión" } else { "Arrancando…" };
        let (on, still) = (bridge.enabled, self.live.busy);
        const NAME: &str = "Los agentes pueden usar tu navegador";
        const ABOUT: &str = "Con la extensión de trex, los agentes ven y manejan tu navegador (Chrome, Brave o Edge) con las sesiones iniciadas en el perfil donde la instales. Solo alcanzan sus propias pestañas, que cada chat agrupa con su nombre, y las que tú compartes desde el botón de la extensión.";
        parts::block(look).child(head(Some("globe"), "Tu navegador", Some(ABOUT), Some(badge("navegador-estado", state, bridge.connected, look).into_any_element()), look, window, cx))
            .child(turn("tu-navegador", NAME, NAME, on, still, look).when(!still, |all| all.on_click(cx.listener(move |page, _, _, cx| page.configure(json!({ "enabled": !on }), cx)))))
            .when(on, |all| all.children(bridge.error.clone().map(|why| parts::trouble("navegador-fallo", why, look))).children(self.used(bridge, look, window, cx)))
            .children(self.live.trouble.clone().map(|why| parts::trouble("navegador-orden-fallo", why, look)))
    }

    fn used(&self, bridge: &Bridge, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let still = self.live.busy;
        let page = cx.entity();
        let label = |text: &'static str, info: &'static str, window: &mut Window, cx: &mut App| { let (mark, more) = parts::explain(&text.into(), Some(info), look, window, cx); (div().flex().items_center().gap(u(6.)).child(text).children(mark), more) };
        let (port, port_more) = label("Puerto", "Solo en este equipo (127.0.0.1). Cámbialo si otro programa ya usa este. Los navegadores ya emparejados se quedan con el anterior: en la extensión, «Desvincular» y vuelve a emparejar con el puerto nuevo en «Avanzado».", window, cx);
        let (after, after_more) = label("Tras cada acción, el agente ve", "Después de hacer clic, escribir o navegar, la extensión le cuenta al agente qué cambió en la página: lo que apareció o desapareció, la dirección, el foco. «Con imagen» añade una captura de solo esa zona (unos cientos de tokens), con las contraseñas y los datos de pago tapados. Con «Nada» lo comprueba el agente cuando lo necesita.", window, cx);
        let late = bridge.after_action != "off" && bridge.browsers.iter().any(|browser| browser.connected && old(browser.version.as_deref()));
        let options = vec![Choice::new("off", "Nada"), Choice::new("text", "Qué cambió"), Choice::new("image", "Con imagen")];
        let small = || div().text_size(u(12.)).text_color(look.muted);
        let mut all = vec![
            remark("En una pestaña compartida el agente actúa con tu sesión de ese sitio, y lo que lee se envía al proveedor del modelo.", look).into_any_element(),
            small().child(div().flex().items_center().gap(u(12.)).child(port).child(self.port.show(bridge.port, "Puerto", look, window, cx))).children(port_more).into_any_element(),
            small().flex().flex_col().items_start().gap(u(8.)).child(after).children(after_more)
                .child(parts::segments("tras-cada-accion", "Tras cada acción, el agente ve", options, &bridge.after_action, look, move |value, _, cx| page.update(cx, |page, cx| page.configure(json!({ "afterAction": value.as_ref() }), cx))))
                .when(late, |all| all.child(div().text_size(u(11.)).line_height(relative(1.5)).child("La extensión de tu navegador es anterior a la 0.3.0: recárgala en chrome://extensions para que esto funcione."))).into_any_element(),
        ];
        all.push(match &self.open {
            Some(open) => {
                let mut steps = vec!["Pulsa el botón de trex en tu navegador.".into_any_element(), "Escribe este código.".into_any_element()];
                if bridge.port != USUAL_PORT { steps.push(format!("En «Avanzado», pon el puerto {}.", bridge.port).into_any_element()); }
                open.code.panel(steps, None, look, cx.listener(|page, _, _, cx| page.cancel(cx))).into_any_element()
            }
            None => {
                let (count, idle) = (bridge.browsers.len(), still || !bridge.running);
                let said = match count { 0 => "Sin navegadores emparejados".into(), 1 => "1 navegador emparejado".into(), _ => format!("{count} navegadores emparejados") };
                div().flex().flex_wrap().items_center().gap(u(12.)).pt(u(16.)).border_t_1().border_color(look.border).text_size(u(11.)).text_color(look.muted).child(div().flex_1().min_w(u(120.)).child(said))
                    .children(bridge.extension_path.clone().map(|path| tip(action("carpeta-extension", None, "Carpeta de la extensión", Kind::Ghost, look), "Cárgala en chrome://extensions con «Cargar descomprimida»").on_click(move |_, _, cx| files::open(&path, cx))))
                    .child(off(action("emparejar-navegador", None, "Emparejar", Kind::Primary, look), idle).when(!idle, |button| button.on_click(cx.listener(|page, _, _, cx| page.pair(cx))))).into_any_element()
            }
        });
        if !bridge.browsers.is_empty() {
            let list = bridge.browsers.iter().map(|browser| Paired { id: browser.id.clone(), name: browser.name.clone(), on: browser.connected, state: match (&browser.version, browser.connected) { (_, false) => "sin conexión".into(), (Some(version), _) => format!("conectado · v{version}"), _ => "conectado".into() } }).collect();
            let page = cx.entity();
            all.push(paired(list, still, look, move |id, _, cx| page.update(cx, |page, cx| { let answer = link::run("browser_bridge_revoke", json!({ "browser": id }), cx); Live::change(page, |page| &mut page.live, answer, |page, _| page.check(), cx); })).into_any_element());
        }
        all
    }

    /// Encendido y todavía sin escuchar: se mira más a menudo, para decirlo en cuanto esté.
    fn starting(&self) -> bool { self.live.value.as_ref().is_some_and(|bridge| bridge.enabled && !bridge.running && bridge.error.is_none()) }
}

impl Render for Browsers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        // Al salir de la página el código deja de valer.
        parts::left("navegador-a-la-vista", window, cx, |page, cx| { page.watch = None; page.cancel(cx); });
        if self.watch.is_none() {
            self.read(cx);
            self.watch = Some(each_second(cx, |page, turn, cx| {
                if page.open.is_some() { page.check(); cx.notify(); }
                if page.open.is_some() || page.starting() || turn.is_multiple_of(EVERY) { page.read(cx); }
            }));
        }
        let all = div().min_w_0().flex().flex_col().gap(u(16.));
        let Some(bridge) = self.live.value.take() else { return all.child(parts::block(look).child(match &self.live.trouble { Some(why) => parts::trouble("navegador-fallo", why.clone(), look).into_any_element(), None => parts::note("Comprobando…", look).into_any_element() })) };
        let shown = all.child(self.lab(&bridge, look, window, cx)).child(self.own(&bridge, look, window, cx)).when(bridge.enabled, |all| all.child(parts::block(look).child(head(None, "Un perfil solo para los agentes", None, None, look, window, cx))
            .child(parts::note("Recomendado: así no ven tus sesiones personales, solo las que inicies en ese perfil.", look))
            .child(pairing::steps(["En Chrome, Brave o Edge, crea un perfil nuevo desde el icono de tu perfil.", "En ese perfil, carga la extensión de trex (botón «Carpeta de la extensión»).", "Pulsa «Emparejar» y escribe el código en la extensión."].map(IntoElement::into_any_element).into(), look))));
        self.live.value = Some(bridge);
        shown
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn an_old_extension_is_known_by_its_version() { assert_eq!([Some("0.2.9"), Some("0.3.0"), Some("1"), Some("0.3"), Some(""), None].map(old), [true, false, false, false, false, false]); }
}
