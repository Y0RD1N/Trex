//! Control del equipo: el escritorio y la accesibilidad, cada uno en su tarjeta. De `IntegrationSettings.tsx` y `ControlDrawing.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;

use super::asked::Asked;
use super::draft::Draft;
use super::parts::{self, action, spot};
use crate::art;
use crate::look::{icon, Look, MONO};
use crate::theme::Rgb;
use crate::ui::{chevron, press, u, Kind};

/// Dónde se concede el permiso en macOS.
const PERMISSION: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor { name: String, width: f64, height: f64, scale_factor: f64, primary: bool }

#[derive(Deserialize)]
struct Desktop { available: bool, backend: String, reason: Option<String>, #[serde(default)] monitors: Vec<Monitor> }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Access { available: bool, platform: Option<String>, fast: Option<bool>, window_capture: Option<bool>, reason: Option<String> }

/// Uno de los dos: su nombre, lo que hace y el color con el que se le reconoce en toda la aplicación.
#[derive(Clone, Copy)]
struct Side { target: &'static str, name: &'static str, about: &'static str, dark: u32, light: u32 }

const DESKTOP: Side = Side { target: "desktop", name: "Escritorio", about: "Usa el ratón y el teclado", dark: 0x6ad3be, light: 0x006e5e };
const ACCESS: Side = Side { target: "a11y", name: "Accesibilidad", about: "Actúa sin mover tu ratón", dark: 0xffba82, light: 0x995113 };

/// Una opción de una tarjeta. `needs` es si está puesto aquello sin lo que no sirve.
struct Setting { target: &'static str, setting: &'static str, label: &'static str, info: &'static str, needs: bool }

pub struct Integrations { draft: Entity<Draft>, desktop: Asked<Desktop>, access: Asked<Access>, privacy: bool }

impl Integrations {
    pub fn new(draft: Entity<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self { draft, desktop: Asked::default(), access: Asked::default(), privacy: false };
        Asked::run(&mut page, |page| &mut page.desktop, "trex_desktop_status", json!({}), cx);
        page.look_again(cx);
        // El permiso de macOS se concede en otra ventana: al volver se comprueba solo.
        cx.observe_window_activation(window, |page, window, cx| if window.is_window_active() && page.forbidden() { page.look_again(cx); }).detach();
        page
    }

    fn look_again(&mut self, cx: &mut Context<Self>) { Asked::run(self, |page| &mut page.access, "trex_a11y_status", json!({}), cx); }

    fn why(&self) -> &str { self.access.value.as_ref().and_then(|access| access.reason.as_deref()).unwrap_or_default() }
    fn forbidden(&self) -> bool { self.why() == "a11yPermissionMissing" }

    fn engine(&self) -> &'static str {
        match &self.access.value {
            Some(Access { available: true, .. }) => "Motor de Trex listo",
            _ if self.forbidden() => "Falta el permiso de macOS",
            _ if self.access.trouble.is_some() => "Revisar instalación",
            None => "Comprobando…",
            _ if matches!(self.why(), "a11yBusUnavailable" | "sessionBusUnavailable") => "Bus de accesibilidad no disponible",
            _ => "No disponible en este sistema",
        }
    }

    fn option(&self, side: Side, of: Setting, (small, first): (bool, bool), look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (on, draft) = (of.needs && self.draft.read(cx).flag(of.setting), self.draft.clone());
        let name = SharedString::from(format!("{} · {}", side.name, of.label));
        let (mark, more) = parts::explain(&name, Some(of.info), look, window, cx);
        let (setting, needs) = (of.setting, of.needs);
        let mut toned = look;
        toned.accent_strong = side.tone(look);
        let row = press(of.target, name, look).role(Role::Switch).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .when(!needs, |row| row.cursor_default().tab_stop(false).aria_description("No disponible").text_color(look.dim)).w_full().justify_between().gap(u(12.)).py(u(12.))
            .min_h(u(match (small, first) { (true, true) => 54., (true, false) => 49., (false, true) => 66., _ => 54. })).rounded(u(8.)).text_size(u(if small { 14. } else { 14.5 })).line_height(relative(1.45)).when(first, |row| row.font_weight(FontWeight::SEMIBOLD))
            .child(div().min_w_0().flex().items_center().gap(u(6.)).child(div().min_w_0().child(of.label)).children(mark)).child(parts::switch(on, toned).when(!needs, |rail| rail.opacity(0.6)))
            .when(needs, |row| row.on_click(move |_, _, cx| draft.update(cx, |draft, cx| draft.set(setting, !on, cx))));
        div().min_w_0().when(!first, |all| all.border_t_1().border_color(look.edge)).child(spot(of.target, &self.draft, look, div().flex().flex_col().child(row).children(more), cx))
    }

    fn desktop_options(&self, cx: &App) -> Vec<Setting> {
        let of = |setting: &str| self.draft.read(cx).flag(setting);
        let reads = of("desktopEnabled") && of("desktopFast");
        let mut all = vec![Setting { target: "desktop-enable", setting: "desktopEnabled", label: "Activar en chats nuevos", needs: true, info: "Los agentes capturan la pantalla y manejan el ratón y el teclado. En Windows es experimental. No pueden controlar ventanas elevadas ni pantallas de seguridad. Cierra los chats abiertos para retirarles el acceso." }];
        if self.desktop.value.as_ref().is_some_and(|desktop| desktop.backend == "windows") {
            all.push(Setting { target: "desktop-fast", setting: "desktopFast", label: "Modo rápido", needs: of("desktopEnabled"), info: "Observa los cambios mientras actúa. Las capturas intermedias se procesan en este equipo. Mantén Esc para detener la secuencia." });
            all.push(Setting { target: "desktop-local", setting: "desktopAssist", label: "Percepción local", needs: reads, info: "Requiere el modo rápido. Windows lee texto y controles visibles. Puede usar la GPU y consultar Qwen en Ollama durante la actividad." });
            all.push(Setting { target: "desktop-live", setting: "desktopLive", label: "Compartir en Gemini Live", needs: reads && of("desktopAssist"), info: "Requiere percepción local. Solo al confirmar en la llamada se envía la pantalla principal a Google, hasta una imagen por segundo. Puedes detener el envío o colgar." });
        }
        all
    }

    fn access_options(&self, cx: &App) -> Vec<Setting> {
        let on = self.draft.read(cx).flag("a11yEnabled");
        let access = self.access.value.as_ref();
        let (enable, keyboard) = match access.and_then(|access| access.platform.as_deref()) {
            Some("linux") => ("Los agentes usan los controles de cada ventana. En Linux usa AT-SPI. Esperan si usas esa ventana. Pulsa Esc para detenerlos. Cierra los chats abiertos para retirarles el acceso.",
                "Para lo que no tiene botón ni menú (Ctrl+S, F5…). Solo si no estás tecleando y solo en la ventana activa; la primera vez el escritorio te pide permiso."),
            Some("macos") => ("Los agentes usan los controles de cada ventana. No se ven ventanas a pantalla completa ni de otros escritorios. Esperan si usas esa ventana. Pulsa Esc para detenerlos. Cierra los chats abiertos para retirarles el acceso.",
                "Para lo que no tiene botón (⌘S, F5…). Si el atajo está en un menú de la app, usa el menú sin tocar el teclado. Si no, y solo si no estás tecleando, trae la ventana al frente un instante, pulsa y te devuelve el foco."),
            _ => ("Los agentes usan los controles de cada ventana. Un marco ámbar indica dónde actúan. Esperan si usas esa ventana. Pulsa Esc para detenerlos. Cierra los chats abiertos para retirarles el acceso.",
                "Para lo que no tiene botón ni menú (Ctrl+S, F5…). Solo si no estás tecleando: trae la ventana al frente un instante, pulsa y te devuelve el foco."),
        };
        let mut all = vec![Setting { target: "a11y-enable", setting: "a11yEnabled", label: "Activar en chats nuevos", needs: true, info: enable }];
        if access.is_some_and(|access| access.fast == Some(true)) { all.push(Setting { target: "a11y-fast", setting: "a11yFast", label: "Modo rápido", needs: on, info: "Agrupa acciones y aprovecha los eventos de Windows. La estructura de cada aplicación se recuerda solo durante la sesión." }); }
        all.push(Setting { target: "a11y-keyboard", setting: "a11yKeyboard", label: "Atajos de teclado", needs: on, info: keyboard });
        if access.is_some_and(|access| access.window_capture == Some(true)) { all.push(Setting { target: "a11y-capture", setting: "a11yWindowCapture", label: "Capturas de ventanas", needs: on, info: "Los agentes pueden pedir una imagen de una ventana concreta sin cambiar el foco. Se aplica al abrir o reiniciar un chat." }); }
        all
    }

    #[allow(clippy::too_many_arguments)]
    fn card(&self, side: Side, options: Vec<Setting>, more: Vec<AnyElement>, foot: Vec<AnyElement>, width: f32, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let room = parts::room(952., window);
        let (small, pad) = (room <= 770., (room * 0.025).clamp(17., 26.));
        let drawn = ((width - pad * 2.) * if small { 0.3 } else { 0.33 }).min(if small { 103. } else { 145. });
        let mix = |base: Hsla, with: Hsla, share: f64| Hsla::from(Rgb::from(base).mix(Rgb::from(with), share));
        let paints = [Rgb::from(side.tone(look)), Rgb::from(look.surface)];
        let drawing = art::painted(side.target, [paints[0].number(), paints[1].number(), 0, 0], [drawn, drawn * 106. / 152.], || side.drawing(paints), window, cx);
        let rows: Vec<Div> = options.into_iter().enumerate().map(|(at, of)| self.option(side, of, (small, at == 0), look, window, cx)).collect();
        let card = div().id(side.name).role(Role::Group).aria_label(side.name).size_full().min_w_0().flex().flex_col().rounded(u(21.)).border_1().border_color(look.edge).bg(look.surface)
            .child(div().flex().items_center().justify_between().gap(u(6.)).px(u(pad)).py(u(if small { 11. } else { 18. })).min_h(u(if small { 95. } else { 118. })).rounded_t(u(20.)).bg(mix(look.surface, side.tone(look), 0.03)).border_b_1().border_color(look.edge)
                .child(div().min_w_0().child(div().text_size(u(if small { 19. } else { 21. })).line_height(relative(1.25)).font_weight(FontWeight::SEMIBOLD).child(side.name)).child(div().mt(u(6.)).text_size(u(if room <= 380. { 12. } else { 13.5 })).text_color(look.muted).child(side.about)))
                .child(drawing))
            .child(div().flex_1().min_w_0().px(u(pad)).children(rows).children(more))
            .child(div().id(SharedString::from(format!("{}-estado", side.target))).role(Role::Status).flex().flex_col().justify_center().gap(u(10.)).px(u(pad)).py(u(12.)).min_h(u(if small { 48. } else { 55. })).rounded_b(u(20.)).bg(mix(look.app, look.surface, 0.6)).border_t_1().border_color(look.edge).text_size(u(12.5)).text_color(look.muted).children(foot));
        div().min_w_0().flex_1().flex().child(spot(side.target, &self.draft, look, card, cx).flex_1())
    }

    fn privacy(&mut self, look: Look, cx: &mut Context<Self>) -> Div {
        if parts::sought("privacy", &self.draft, cx) { self.privacy = true; }
        let of = |setting: &str| self.draft.read(cx).flag(setting);
        let (desktop, access) = (of("desktopEnabled"), of("a11yEnabled"));
        let shots = desktop || access && of("a11yWindowCapture") && self.access.value.as_ref().is_some_and(|access| access.window_capture == Some(true));
        let live = desktop && of("desktopFast") && of("desktopAssist") && of("desktopLive");
        let said = if !desktop && !access { "Los chats abiertos conservan sus permisos hasta que los cierres." } else if shots { "El proveedor recibe el texto y las capturas que pide el agente. Pueden incluir datos privados." } else { "El proveedor recibe el texto que lee el agente. Puede incluir datos privados." };
        let line = |text: &'static str| div().max_w(u(620.)).mt(u(8.)).mb(u(8.)).ml(u(40.)).mr(u(14.)).child(text);
        let all = div().text_size(u(13.5)).line_height(relative(1.55)).text_color(look.muted)
            .child(press("privacidad", "Privacidad", look).aria_expanded(self.privacy).w_full().gap(u(10.)).px(u(12.)).py(u(13.)).rounded(u(12.)).hover(move |head| head.bg(look.hover)).child(icon("shield", 17.).text_color(look.dim)).child(div().flex_1().min_w_0().child(said)).child(chevron(self.privacy, 14., look.dim)).on_click(cx.listener(|page, _, _, cx| { page.privacy = !page.privacy; cx.notify(); })))
            .when(self.privacy, |all| all.when(access, |all| all.child(line("Accesibilidad oculta los campos identificados como contraseña. Otros datos visibles pueden quedar expuestos.")))
                .when(live, |all| all.child(line("Gemini Live recibe la pantalla principal solo si confirmas que quieres compartirla durante la llamada."))).child(line("Los cambios se aplican a los chats nuevos. Cierra los anteriores para retirarles el acceso.")));
        spot("privacy", &self.draft, look, all, cx)
    }
}

/// Una nota con su raya a la izquierda.
fn remark(text: &'static str, look: Look) -> Div { div().my(u(8.)).py(u(4.)).pl(u(12.)).border_l_2().border_color(look.strong).text_size(u(13.)).line_height(relative(1.5)).text_color(look.muted).child(text) }

impl Side {
    fn tone(self, look: Look) -> Hsla { rgb(if look.dark { self.dark } else { self.light }).into() }

    /// Los anclajes del escritorio rodean la pantalla y los de accesibilidad siguen una ventana.
    fn drawing(self, [tone, raised]: [Rgb; 2]) -> String {
        let inside = if self.target == "a11y" { include_str!("../../assets/control/window.svg") } else { include_str!("../../assets/control/screen.svg") };
        inside.replace("currentColor", &tone.name()).replace("var(--settings-raised)", &raised.name())
    }
}

impl Render for Integrations {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let room = parts::room(952., window);
        let (small, gap) = (room <= 770., (room * 0.02).clamp(14., 20.));
        let width = if small { room } else { (room - gap) / 2. };
        let state = |mark: Option<&'static str>, tone: Hsla, text: SharedString| div().min_w_0().flex().items_center().gap(u(7.)).children(mark.map(|mark| icon(mark, 16.).text_color(tone))).child(div().min_w_0().child(text));
        let line = || div().flex().flex_wrap().items_center().justify_between().gap(u(7.));

        let mut more = Vec::new();
        if let Some(desktop) = self.desktop.value.as_ref().filter(|desktop| !desktop.available) { more.push(remark(if desktop.reason.as_deref() == Some("waylandUnsupported") { "Esta sesión usa Wayland; el control necesita X11." } else { "No hay un escritorio interactivo al que conectarse." }, look).into_any_element()); }
        more.extend(self.desktop.trouble.clone().map(|why| parts::trouble("escritorio-fallo", why, look).into_any_element()));
        let foot: Vec<AnyElement> = match &self.desktop.value {
            Some(desktop) if desktop.available && !desktop.monitors.is_empty() => desktop.monitors.iter().map(|monitor| line()
                .child(state(Some("system"), DESKTOP.tone(look), if monitor.primary { "Pantalla principal".into() } else { monitor.name.clone().into() }))
                .child(div().font_family(MONO).text_size(u(11.5)).child(format!("{} × {} · {} %", monitor.width, monitor.height, (monitor.scale_factor * 100.).round()))).into_any_element()).collect(),
            Some(desktop) if desktop.available => vec!["Escritorio disponible".into_any_element()],
            _ if self.desktop.trouble.is_some() => vec!["Revisar instalación".into_any_element()],
            Some(_) => vec!["No disponible".into_any_element()],
            None => vec!["Comprobando…".into_any_element()],
        };
        let desktop = self.card(DESKTOP, self.desktop_options(cx), more, foot, width, look, window, cx);

        let mut more = Vec::new();
        more.extend(self.access.trouble.clone().map(|why| parts::trouble("accesibilidad-fallo", why, look).into_any_element()));
        if self.forbidden() {
            more.push(div().flex().flex_wrap().items_center().gap(u(12.)).pt(u(16.)).pb(u(14.)).border_t_1().border_color(look.border).text_size(u(11.)).line_height(relative(1.5)).text_color(look.muted)
                .child(div().flex_1().min_w(u(180.)).child("macOS pide tu permiso para que trex lea y maneje otras apps. Activa trex en Privacidad y seguridad → Accesibilidad y vuelve aquí."))
                .child(action("conceder-permiso", None, "Conceder permiso", Kind::Plain, look).on_click(|_, _, cx| cx.open_url(PERMISSION))).into_any_element());
        }
        if self.access.value.as_ref().is_some_and(|access| !access.available && access.platform.as_deref() == Some("linux")) { more.push(remark("Falta el bus de accesibilidad: instala at-spi2-core.", look).into_any_element()); }
        let ready = self.access.value.as_ref().is_some_and(|access| access.available);
        let tone = ACCESS.tone(look);
        let foot = vec![line().child(state(ready.then_some("check"), tone, self.engine().into())).child(state(Some("beaker"), tone, "Experimental".into())).into_any_element()];
        let access = self.card(ACCESS, self.access_options(cx), more, foot, width, look, window, cx);

        div().min_w_0().flex().flex_col().gap(u(14.)).child(div().flex().gap(u(gap)).when(small, |all| all.flex_col()).child(desktop).child(access)).child(self.privacy(look, cx))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn both_drawings_can_be_painted() {
        let renderer = SvgRenderer::new(std::sync::Arc::new(()));
        for side in [DESKTOP, ACCESS] {
            let svg = side.drawing([Rgb::from(Hsla::from(rgb(side.dark))), Rgb::from(Hsla::from(rgb(0x1c1914)))]);
            assert!(!svg.contains("var(") && !svg.contains("currentColor"), "{}", side.name);
            assert!(renderer.parse_svg(svg.as_bytes()).is_ok(), "{}", side.name);
        }
    }
}
