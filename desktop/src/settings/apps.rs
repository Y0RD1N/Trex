//! Aplicaciones: las imágenes con Codex, a qué programas pueden acceder los asistentes y lo que hay instalado. De `ImageSettings.tsx` y de
//! `ApplicationSettings` en `IntegrationSettings.tsx`.
use std::collections::HashSet;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};
use trex_engine::config::LauncherProfile;
use trex_engine::launch::images::{image_account, image_preferences, ImageConfirm, ImagePreferences, IMAGE_PROVIDERS};
use trex_engine::launch::profiles::provider_label;
use trex_engine::launch::programs::{describe_bridge, describe_hyperframes, BlenderBridge, Hyperframes, Tone};
use trex_engine::Provider;

use super::asked::Asked;
use super::draft::Draft;
use super::parts::{self, action, spot};
use crate::home::emblem;
use crate::look::{icon, Look};
use crate::ui::{chevron, off, press, select, u, Choice, Kind};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Installed { blender: bool, hyperframes: bool, hyperframes_local: bool, github_cli: bool, node: bool, ffmpeg: bool }

/// Lo que Codex dice de la cuenta con la que se crean las imágenes.
#[derive(Deserialize)]
struct Account { #[serde(default)] plan: Option<String>, primary: Option<Used>, secondary: Option<Used> }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Used { used_percent: Option<f64> }

impl Account {
    fn say(&self) -> String {
        let used: Vec<String> = [&self.primary, &self.secondary].into_iter().filter_map(|window| Some(format!("{} %", window.as_ref()?.used_percent?))).collect();
        let used = (!used.is_empty()).then(|| format!("Uso {}", used.join(" / ")));
        [Some("Conectado".to_string()), self.plan.clone().filter(|plan| !plan.is_empty()), used].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

struct Program { id: &'static str, name: &'static str, mark: &'static str, guide: &'static str }

const APPS: [Program; 3] = [
    Program { id: "github", name: "GitHub CLI", mark: "branch", guide: "https://cli.github.com/manual/" },
    Program { id: "blender", name: "Blender", mark: "grid", guide: "https://www.blender.org/download/" },
    Program { id: "hyperframes", name: "HyperFrames", mark: "image", guide: "https://hyperframes.app/docs/5-packages/cli" },
];

pub struct Apps {
    draft: Entity<Draft>,
    cwd: String,
    installed: Asked<Installed>,
    github: Asked<String>,
    bridge: Asked<BlenderBridge>,
    frames: Asked<Hyperframes>,
    account: Asked<Account>,
    /// Qué se le pidió al puente de Blender y a HyperFrames.
    doing: [&'static str; 2],
    open: HashSet<&'static str>,
}

impl Apps {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self {
        let mut page = Self { cwd: draft.read(cx).folder(cx), draft, installed: Asked::default(), github: Asked::default(), bridge: Asked::default(), frames: Asked::default(), account: Asked::default(), doing: ["status"; 2], open: HashSet::new() };
        page.look_again(cx);
        page
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        self.installed.forget();
        self.github.forget();
        self.bridge.forget();
        self.frames.forget();
        let args = if self.cwd.is_empty() { json!({}) } else { json!({ "cwd": self.cwd }) };
        Asked::run(self, |page| &mut page.installed, "integration_dependencies", args, cx);
        self.blender("status", cx);
        self.hyperframes("status", cx);
    }

    fn blender(&mut self, what: &'static str, cx: &mut Context<Self>) { self.doing[0] = what; Asked::run(self, |page| &mut page.bridge, "blender_bridge", json!({ "action": what }), cx); }

    fn hyperframes(&mut self, what: &'static str, cx: &mut Context<Self>) {
        if self.cwd.is_empty() { return; }
        self.doing[1] = what;
        Asked::run(self, |page| &mut page.frames, "hyperframes_admin", json!({ "action": what, "cwd": self.cwd.clone() }), cx);
    }

    // --- Imágenes --------------------------------------------------------------------------------

    fn codex(&self, cx: &App) -> Vec<LauncherProfile> { serde_json::from_value::<Vec<LauncherProfile>>(self.draft.read(cx).get("profiles").clone()).unwrap_or_default().into_iter().filter(|profile| profile.provider == Provider::Codex).collect() }
    fn prefs(&self, cx: &App) -> ImagePreferences { image_preferences(Some(self.draft.read(cx).get("imageGeneration"))) }

    fn prefer(&mut self, change: impl FnOnce(&mut ImagePreferences), cx: &mut Context<Self>) {
        let mut prefs = self.prefs(cx);
        change(&mut prefs);
        self.draft.update(cx, |draft, cx| draft.set("imageGeneration", json!(prefs), cx));
        cx.notify();
    }

    fn images(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (prefs, profiles) = (self.prefs(cx), self.codex(cx));
        let chosen = profiles.iter().find(|profile| profile.id == prefs.profile_id).cloned();
        let (mark, more) = parts::explain(&"Imágenes con Codex".into(), Some("Abre un chat nuevo para generar y editar imágenes con el perfil elegido. Trex guarda los originales y las instrucciones en la biblioteca del proyecto. La generación nativa de Codex mantiene la cuenta y los permisos de su chat."), look, window, cx);
        let first = chosen.as_ref().or(profiles.first()).map(|profile| profile.id.clone()).unwrap_or_default();
        let head = press("imagenes-con-codex", "Imágenes con Codex", look).role(Role::Switch).aria_toggled(if prefs.enabled { accesskit::Toggled::True } else { accesskit::Toggled::False }).w_full().min_h(u(52.)).gap(u(9.)).rounded(u(8.))
            .child(icon("image", 18.).text_color(look.muted)).child(div().font_weight(FontWeight::SEMIBOLD).child("Imágenes con Codex")).children(mark).child(div().flex_1()).child(parts::switch(prefs.enabled, look))
            .on_click(cx.listener(move |page, _, _, cx| { let first = first.clone(); page.prefer(|prefs| { prefs.enabled = !prefs.enabled; prefs.profile_id = first; }, cx); }));
        parts::surface(look).text_size(u(13.)).child(head).children(more).when(prefs.enabled, |all| all.child(div().flex().flex_col().gap(u(14.)).pt(u(14.)).pb(u(12.)).border_t_1().border_color(look.edge).map(|body|
            if profiles.is_empty() { body.child(small("Añade un perfil de Codex en Asistentes.", look)) } else { body.children(self.controls(&prefs, profiles, chosen, look, window, cx)) })))
    }

    fn controls(&self, prefs: &ImagePreferences, profiles: Vec<LauncherProfile>, chosen: Option<LauncherProfile>, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let room = parts::room(840., window) - 42.;
        let page = cx.entity();
        let (mark, more) = parts::explain(&"Perfil de Codex".into(), Some("Trex usa el ejecutable y la cuenta del perfil, sin los argumentos de terminal. Comprobar consulta tu plan y uso sin generar imágenes."), look, window, cx);
        let caption = |text: &'static str| div().line_height(u(20.)).child(text);
        let (busy, idle) = (self.account.busy, self.account.busy || chosen.is_none());
        let account = chosen.as_ref().map(image_account);
        let said = match (&chosen, &self.account.trouble, &self.account.value) {
            (None, ..) => Some(div().id("imagenes-sin-perfil").role(Role::Alert).child(small("Elige un perfil disponible.", look))),
            (_, Some(why), _) if !busy => Some(self.said(false, why.clone(), look)),
            (_, None, Some(account)) if !busy => Some(self.said(true, account.say().into(), look)),
            _ => None,
        };
        let choices = profiles.iter().map(|profile| Choice::new(profile.id.clone(), profile.name.clone())).collect();
        let to = page.clone();
        let of = div().min_w_0().flex().flex_col().gap(u(6.)).child(div().flex().items_center().gap(u(4.)).child(caption("Perfil de Codex")).children(mark))
            .child(div().min_w_0().flex().items_center().gap(u(9.)).child(div().flex_1().min_w_0().child(select("perfil-imagenes", "Perfil de Codex para imágenes", choices, &prefs.profile_id, 0., look, move |id, _, cx| to.update(cx, |page, cx| if !page.account.busy { page.account.forget(); page.prefer(|prefs| prefs.profile_id = id.to_string(), cx); }))))
                .child(off(action("comprobar-imagenes", None, if busy { "Comprobando…" } else { "Comprobar" }, Kind::Plain, look).flex_none().h(u(38.)), idle).when(!idle, |button| button.on_click(cx.listener(move |page, _, _, cx| { page.account.forget(); Asked::run(page, |page| &mut page.account, "images_check", json!({ "profile": account }), cx); })))))
            .children(said).children(more);
        let to = page.clone();
        let confirm = div().min_w_0().flex().flex_col().gap(u(6.)).child(caption("Confirmar solicitudes")).child(select("confirmar-imagenes", "Confirmar solicitudes sin acceso total", vec![Choice::new("session", "Una vez por chat"), Choice::new("always", "Siempre")], if prefs.confirm == ImageConfirm::Always { "always" } else { "session" }, 0., look,
            move |value, _, cx| to.update(cx, |page, cx| page.prefer(|prefs| prefs.confirm = if value == "always" { ImageConfirm::Always } else { ImageConfirm::Session }, cx))));
        let limit = div().min_w_0().flex().flex_col().gap(u(6.)).child(caption("Máximo por solicitud")).child(select("maximo-imagenes", "Máximo de imágenes por solicitud", (1..=4).map(|count| Choice::new(count.to_string(), if count == 1 { "1 imagen".into() } else { format!("{count} imágenes") })).collect(), &prefs.limit.to_string(), 0., look,
            move |value, _, cx| page.update(cx, |page, cx| page.prefer(|prefs| prefs.limit = value.parse().unwrap_or(1), cx))));
        let part = |share: f32, all: Div| all.flex_basis(relative(0.)).flex_grow(share).flex_shrink_1();
        let fields = if room > 580. { div().flex().items_start().gap(u(18.)).child(part(1.5, of)).child(part(1., confirm)).child(part(0.9, limit)) }
            else { div().flex().flex_col().gap(u(12.)).child(of).child(div().flex().gap(u(18.)).when(room <= 340., |row| row.flex_col().gap(u(12.))).child(part(1., confirm)).child(part(1., limit))) };
        let agents = div().id("agentes-imagenes").role(Role::Group).aria_label("Agentes permitidos").flex().flex_wrap().items_center().gap_x(u(20.)).gap_y(u(6.)).child(div().when(room <= 580., |name| name.w_full()).child("Agentes")).children(IMAGE_PROVIDERS.map(|agent| {
            let on = prefs.agents.contains(&agent);
            div().when(room <= 580., |cell| cell.w(u((room - 20.) / 2.))).flex().child(parts::check(SharedString::from(format!("imagenes-{}", agent.name())), provider_label(agent), on, Some(icon(emblem(agent), 14.)), look)
                .on_click(cx.listener(move |page, _, _, cx| page.prefer(|prefs| if on { prefs.agents.retain(|kept| *kept != agent) } else { prefs.agents.push(agent) }, cx))))
        }));
        vec![fields.into_any_element(), agents.into_any_element(), small("OpenAI recibe el texto y las referencias. Con acceso total se usa cuota o créditos de Codex sin preguntar.", look).into_any_element()]
    }

    fn said(&self, ok: bool, text: SharedString, look: Look) -> Stateful<Div> {
        div().id("imagenes-comprobado").role(Role::Status).min_w_0().flex().items_start().gap(u(5.)).child(icon(if ok { "check" } else { "alert" }, 14.).mt(px(2.)).text_color(if ok { look.accent_strong } else { look.warn })).child(small(text, look).flex_1().min_w_0())
    }

    // --- Programas -------------------------------------------------------------------------------

    fn allowed(&self, id: &str, cx: &App) -> bool { self.draft.read(cx).get("integrations")[id] == true }

    fn allow(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let on = self.allowed(id, cx);
        self.draft.update(cx, |draft, cx| { let mut all = draft.get("integrations").clone(); if !all.is_object() { all = json!({}); } all[id] = Value::Bool(!on); draft.set("integrations", all, cx); });
        cx.notify();
    }

    fn app(&mut self, app: &'static Program, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if parts::sought(app.id, &self.draft, cx) { self.open.insert(app.id); }
        let (id, open, on) = (app.id, self.open.contains(app.id), self.allowed(app.id, cx));
        let found = self.installed.value.as_ref().map(|all| match id { "github" => all.github_cli, "blender" => all.blender, _ => all.hyperframes });
        let tone = if open { look.accent_strong } else { look.muted };
        let state = match found { Some(true) => "Detectado", Some(false) => "No detectado", None if self.installed.trouble.is_some() => "Sin comprobar", None => "Comprobando…" };
        let row = div().flex().items_center().gap(u(14.))
            .child(press(SharedString::from(format!("programa-{id}")), format!("{}: {state}", app.name), look).aria_expanded(open).flex_1().min_w_0().min_h(u(72.)).py(u(13.)).gap(u(13.)).child(chevron(open, 14., tone)).child(icon(app.mark, 16.).text_color(tone))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(3.)).child(div().font_weight(FontWeight::SEMIBOLD).child(app.name)).child(div().text_size(u(11.)).text_color(look.muted).child(state)))
                .on_click(cx.listener(move |page, _, _, cx| { if !page.open.remove(id) { page.open.insert(id); } cx.notify(); })))
            .child(press(SharedString::from(format!("activar-{id}")), format!("Activar {} para los agentes", app.name), look).role(Role::Switch).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).flex_none().rounded_full().child(parts::switch(on, look)).on_click(cx.listener(move |page, _, _, cx| page.allow(id, cx))));
        let content = div().min_w_0().child(row).when(open, |all| {
            let about = match id { "github" => "Repositorios y pull requests", "blender" => "Diseño y renderizado 3D", _ if self.installed.value.as_ref().is_some_and(|all| all.hyperframes_local) => "Detectado en el proyecto actual", _ => "Creación y renderizado de vídeo" };
            let info = div().min_w_0().flex().flex_col().p(u(14.)).mb(u(12.)).ml(u(26.)).rounded(u(12.)).bg(look.app)
                .child(div().flex().flex_wrap().items_center().justify_between().gap(u(14.)).text_size(u(12.)).text_color(look.muted).child(about).child(action(SharedString::from(format!("guia-{id}")), None, "Guía", Kind::Plain, look).on_click(move |_, _, cx| cx.open_url(app.guide))));
            all.child(match id { "github" => info.when(on && found == Some(true), |info| info.child(self.session(look, cx))), "blender" => info.child(self.bridge_card(look, window, cx)), _ => info.child(self.frames_card(look, window, cx)) })
        });
        spot(app.id, &self.draft, look, content, cx)
    }

    fn session(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let said = match self.github.value.as_deref() { Some("connected") => "conectado", Some("timeout") => "sin respuesta", Some(_) => "sin sesión", None => "sin comprobar" };
        let busy = self.github.busy;
        div().flex().flex_col().gap(u(8.)).mt(u(12.)).pt(u(16.)).border_t_1().border_color(look.border).child(div().flex().flex_wrap().items_center().justify_between().gap(u(12.)).text_size(u(11.)).text_color(look.muted)
            .child(div().id("sesion-github").role(Role::Status).child(format!("GitHub: {said}")))
            .child(off(action("comprobar-github", None, if busy { "Comprobando…" } else { "Comprobar" }, Kind::Plain, look), busy).when(!busy, |button| button.on_click(cx.listener(|page, _, _, cx| Asked::run(page, |page| &mut page.github, "github_connection_status", json!({}), cx))))))
            .children(self.github.trouble.clone().map(|why| parts::trouble("github-fallo", why, look)))
    }

    fn bridge_card(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let status = self.bridge.value.as_ref();
        let told = describe_bridge(status);
        let doing = self.bridge.busy.then_some(self.doing[0]);
        // Sin respuesta y con un fallo no se está comprobando nada: lo dice el fallo.
        let label = if status.is_none() && self.bridge.trouble.is_some() { "Sin comprobar" } else { told.label };
        let act = |id: &'static str, what: &'static str, label: &'static str, still: bool, cx: &mut Context<Self>| off(action(id, None, label, Kind::Plain, look), still).when(!still, |button| button.on_click(cx.listener(move |page, _, _, cx| page.blender(what, cx))));
        let mut buttons = vec![act("abrir-blender", "open", if doing == Some("open") { "Abriendo Blender…" } else { "Abrir Blender con Trex" }, !told.open || doing.is_some(), cx)];
        if let Some(label) = told.install { buttons.push(act("instalar-puente", "install", if doing == Some("install") { "Instalando…" } else { label }, doing.is_some(), cx)); }
        if told.uninstall { buttons.push(act("quitar-puente", "uninstall", if doing == Some("uninstall") { "Quitando…" } else { "Quitar el puente" }, doing.is_some(), cx)); }
        program("Blender en vivo", "Tus agentes ven y manejan el Blender que tienes abierto, ejecutando Python según su modo de permisos. Instalar el puente lo activa en cada Blender que abras; se pausa desde el indicador «Trex» de su barra de estado. Las capturas de la escena llegan al proveedor del modelo.", label, told.tone, "Estado del puente con Blender", told.lines, look, window, cx)
            .child(div().flex().flex_wrap().gap(u(8.)).children(buttons)).children(self.bridge.trouble.clone().map(|why| parts::trouble("blender-fallo", why, look)))
    }

    fn frames_card(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let status = self.frames.value.as_ref();
        let told = describe_hyperframes(status, !self.cwd.is_empty());
        let doing = self.frames.busy.then_some(self.doing[1]);
        let label = if status.is_none() && self.frames.trouble.is_some() { "Sin comprobar" } else { told.label };
        program("HyperFrames", "Vídeo con HTML: tus agentes lo crean, lo ven y lo renderizan con la versión que tengas instalada. Las skills son sus instrucciones oficiales y solo se instalan al pulsar el botón. Los fotogramas llegan al proveedor del modelo.", label, told.tone, "Estado de HyperFrames", told.lines, look, window, cx)
            .children(told.skills.map(|label| div().flex().child(off(action("skills-hyperframes", None, if doing == Some("skillsUpdate") { "Instalando skills…" } else { label }, Kind::Plain, look), doing.is_some()).when(doing.is_none(), |button| button.on_click(cx.listener(|page, _, _, cx| page.hyperframes("skillsUpdate", cx)))))))
            .children(self.frames.trouble.clone().map(|why| parts::trouble("hyperframes-fallo", why, look)))
    }
}

fn small(text: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).child(text.into()) }

/// El estado de un programa y lo que se sabe de él.
#[allow(clippy::too_many_arguments)]
fn program(name: &'static str, info: &'static str, label: &'static str, tone: Tone, about: &'static str, lines: Vec<String>, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let (mark, more) = parts::explain(&name.into(), Some(info), look, window, cx);
    div().min_w_0().flex().flex_col().gap(u(12.)).pt(u(10.))
        .child(div().flex().flex_wrap().items_center().gap(u(12.)).child(div().flex_1().min_w_0().flex().items_center().gap(u(6.)).text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).text_color(look.accent_strong).child(name).children(mark)).child(parts::badge(SharedString::from(format!("{name}-estado")), label, tone == Tone::Ready, look)))
        .children(more)
        .when(!lines.is_empty(), |all| all.child(div().id(about).role(Role::List).aria_label(about).flex().flex_col().gap(u(4.)).children(lines.into_iter().map(|line| small(line, look)))))
}

impl Render for Apps {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let images = self.images(look, window, cx);
        let images = spot("images", &self.draft, look, images, cx);
        let rows: Vec<AnyElement> = APPS.iter().map(|app| self.app(app, look, window, cx).into_any_element()).collect();
        let head = parts::head("Acceso de los agentes", Some("Las que actives se anuncian a tus agentes al abrir o reiniciar un chat."), look, window, cx);
        let extra = self.installed.value.as_ref().map(|all| (all.node, all.ffmpeg)).map(|(node, ffmpeg)| {
            let mark = |name: &'static str, ok: bool| div().id(name).role(Role::Label).aria_label(format!("{name}: {}", if ok { "instalado" } else { "falta" })).flex().items_center().gap(u(4.)).child(name).child(icon(if ok { "check" } else { "close" }, 12.).text_color(if ok { look.ok } else { look.danger }));
            let fold = parts::folded("dependencias", "Dependencias locales", move |_, _| div().flex().gap(u(8.)).pb(u(14.)).text_size(u(13.)).text_color(look.muted).child(mark("Node", node)).child("·").child(mark("FFmpeg", ffmpeg)).into_any_element(), look, window, cx);
            spot("runtime", &self.draft, look, parts::surface(look).child(fold), cx)
        });
        div().min_w_0().flex().flex_col().gap(u(24.)).child(images).child(div().min_w_0().flex().flex_col().gap(u(14.))
            .child(div().flex().items_center().gap(u(12.)).child(div().flex_1().min_w_0().child(head)).child(action("comprobar-programas", None, "Comprobar", Kind::Plain, look).on_click(cx.listener(|page, _, _, cx| page.look_again(cx)))))
            .child(parts::rows(rows, look)).children(self.installed.trouble.clone().map(|why| parts::trouble("programas-fallo", why, look))).children(extra))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_account_says_its_plan_and_what_it_used() {
        let say = |value| serde_json::from_value::<Account>(value).unwrap().say();
        assert_eq!(say(json!({ "plan": "Pro", "primary": { "usedPercent": 12 }, "secondary": { "usedPercent": 3.5 } })), "Conectado · Pro · Uso 12 % / 3.5 %");
        assert_eq!((say(json!({ "plan": "", "primary": null })), say(json!({ "primary": { "usedPercent": null }, "secondary": { "usedPercent": 1 } }))), ("Conectado".into(), "Conectado · Uso 1 %".into()));
    }
}
