//! Las conexiones de Trex CLI con una API: elegir una guardada, crearla, cambiarla o borrarla. De `TrexCliProfiles.tsx`.
//!
//! La clave solo está en su campo y en la petición que la guarda o la usa: nunca en el borrador, en un aviso ni en un registro.
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};
use trex_engine::config::LauncherProfile;
use trex_engine::launch::connections::{catalog_error, endpoint, free_name, preset, same_name, uses, valid_endpoint, valid_key, valid_name, PRESETS};
use trex_engine::launch::profiles::trex_profile_name;

use super::parts::{self, action, input, labelled, notice};
use crate::link;
use crate::look::{icon, Look, MONO};
use crate::over::{self, Ask};
use crate::ui::{off, press, select, tip, u, Choice, Kind};

/// Una conexión, tal como la cuenta Trex CLI: sin su clave.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved { pub name: String, pub provider: String, pub base_url: String, pub model: String, #[serde(default)] pub effort: Option<String>, pub has_api_key: bool }

#[derive(Deserialize)]
struct Model { id: String, #[serde(default)] name: String }

enum Catalog { Idle, Loading, Ready(Vec<Model>), Failed(&'static str) }

#[derive(Clone, Copy, PartialEq)]
enum Spot { Name, Url, Key, Model, Save }

pub enum Did { Saved(Saved), Removed(String), Busy(bool), Cancelled }
impl EventEmitter<Did> for Connection {}

/// El formulario de una conexión. Con `profile` cambia la suya; sin él, añade una nueva o una de las guardadas.
pub struct Connection {
    profile: Option<LauncherProfile>,
    all: Vec<Saved>,
    profiles: Vec<LauncherProfile>,
    /// La que se está cambiando; `None` si es nueva.
    fixed: Option<String>,
    provider: &'static str,
    model: String,
    manual: bool,
    name: Entity<InputState>,
    url: Entity<InputState>,
    key: Entity<InputState>,
    typed_model: Entity<InputState>,
    pending: bool,
    wrong: Option<(Spot, SharedString)>,
    done: Option<&'static str>,
    catalog: Catalog,
    /// La consulta que vale: las anteriores se ignoran.
    asked: u64,
    shown: bool,
}

impl Connection {
    pub fn new(profile: Option<LauncherProfile>, all: Vec<Saved>, profiles: Vec<LauncherProfile>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let line = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let (name, url, typed_model) = (line("", window, cx), line("https://tu-proveedor.com/v1", window, cx), line("ID exacto del proveedor", window, cx));
        let key = Self::blank_key("", window, cx);
        for field in [&name, &typed_model] { cx.subscribe(field, |form, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { form.touched(cx); }).detach(); }
        cx.subscribe_in(&url, window, |form, url, event: &InputEvent, window, cx| if matches!(event, InputEvent::Change) && !form.is_written(url, cx) { form.clear_key(window, cx); form.touched(cx); }).detach();
        let mut form = Self { profile, all, profiles, fixed: None, provider: PRESETS[0].id, model: String::new(), manual: false, name, url, key, typed_model, pending: false, wrong: None, done: None, catalog: Catalog::Idle, asked: 0, shown: false };
        let own = form.profile.as_ref().map(trex_profile_name);
        form.choose(own, window, cx);
        form
    }

    /// La lista de conexiones o de perfiles cambió fuera de aquí.
    pub fn know(&mut self, all: Vec<Saved>, profiles: Vec<LauncherProfile>, cx: &mut Context<Self>) { if self.all != all || self.profiles != profiles { (self.all, self.profiles) = (all, profiles); cx.notify(); } }

    fn connection(&self) -> Option<&Saved> { let name = self.fixed.as_ref()?; self.all.iter().find(|saved| same_name(&saved.name, name)) }

    fn text(field: &Entity<InputState>, cx: &App) -> String { field.read(cx).value().trim().to_string() }

    /// Si lo que hay en la dirección es lo que se acaba de poner ahí, y no algo escrito.
    fn is_written(&self, url: &Entity<InputState>, cx: &App) -> bool { url.read(cx).value() == self.usual_url() }
    fn usual_url(&self) -> String { self.connection().filter(|saved| saved.provider == self.provider).map_or(preset(self.provider).url, |saved| &saved.base_url).to_string() }

    /// Un campo de clave recién hecho: el anterior se va con lo que tenía y con lo que se podía deshacer.
    fn blank_key(hint: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let key = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(hint));
        cx.subscribe(&key, |form, key, event: &InputEvent, cx| match event {
            InputEvent::Change => { form.forget_catalog(); form.touched(cx); }
            InputEvent::Blur if !Self::text(&key, cx).is_empty() => form.query(cx),
            _ => {}
        }).detach();
        key
    }

    fn clear_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key = Self::blank_key(if self.needs_key(cx) { "Introduce la clave de esta API" } else { "Deja vacío para conservar la clave" }, window, cx);
        self.forget_catalog();
    }

    fn forget_catalog(&mut self) { self.asked += 1; self.catalog = Catalog::Idle; }

    fn touched(&mut self, cx: &mut Context<Self>) { (self.wrong, self.done) = (None, None); cx.notify(); }

    fn taken(&self) -> impl Iterator<Item = &str> + Clone { self.all.iter().map(|saved| saved.name.as_str()).chain(self.profiles.iter().map(|profile| profile.name.as_str())) }

    /// Pone en el formulario una de las guardadas, o una nueva.
    fn choose(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.fixed = name;
        let saved = self.connection().cloned();
        self.provider = saved.as_ref().map_or(PRESETS[0].id, |saved| preset(&saved.provider).id);
        self.model = saved.as_ref().map(|saved| saved.model.clone()).unwrap_or_default();
        self.manual = false;
        let (name, url) = (self.fixed.clone().unwrap_or_else(|| free_name(PRESETS[0].name, self.taken())), self.usual_url());
        self.name.update(cx, |field, cx| field.set_value(name, window, cx));
        self.url.update(cx, |field, cx| field.set_value(url, window, cx));
        self.clear_key(window, cx);
        self.touched(cx);
        self.query_saved(cx);
    }

    fn choose_provider(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || id == self.provider { return; }
        // El nombre propuesto sigue al proveedor mientras nadie lo cambie.
        if self.fixed.is_none() && Self::text(&self.name, cx) == free_name(preset(self.provider).name, self.taken()) {
            let name = free_name(preset(id).name, self.taken());
            self.name.update(cx, |field, cx| field.set_value(name, window, cx));
        }
        (self.provider, self.model) = (id, String::new());
        self.url.update(cx, |field, cx| field.set_value(preset(id).url, window, cx));
        self.typed_model.update(cx, |field, cx| field.set_value("", window, cx));
        self.clear_key(window, cx);
        self.touched(cx);
    }

    /// La clave guardada solo vale para la misma API en la misma dirección.
    fn needs_key(&self, cx: &App) -> bool { self.connection().is_none_or(|saved| !saved.has_api_key || !self.same_place(saved, cx)) }
    fn same_place(&self, saved: &Saved, cx: &App) -> bool { saved.provider == self.provider && endpoint(&saved.base_url) == endpoint(&self.url.read(cx).value()) }

    fn chosen_model(&self, cx: &App) -> String { if self.manual { Self::text(&self.typed_model, cx) } else { self.model.trim().into() } }

    fn changed(&self, cx: &App) -> bool {
        self.connection().is_none_or(|saved| saved.provider != self.provider || saved.base_url != Self::text(&self.url, cx) || saved.model != self.chosen_model(cx))
    }

    fn query_saved(&mut self, cx: &mut Context<Self>) { if self.connection().is_some_and(|saved| saved.has_api_key) && !self.needs_key(cx) && Self::text(&self.key, cx).is_empty() { self.query(cx); } }

    /// Pregunta los modelos con la clave escrita o, si no hay, con la guardada.
    fn query(&mut self, cx: &mut Context<Self>) {
        if self.pending || matches!(self.catalog, Catalog::Loading) { return; }
        let (url, key) = (Self::text(&self.url, cx), Self::text(&self.key, cx));
        let stored = self.connection().filter(|saved| saved.has_api_key && self.same_place(saved, cx)).map(|saved| saved.name.clone());
        if !valid_endpoint(&url) || (key.is_empty() && stored.is_none()) { return; }
        self.asked += 1;
        let asked = self.asked;
        if !valid_key(&key) { self.catalog = Catalog::Failed("Pega una sola credencial, sin el prefijo Bearer ni saltos de línea."); cx.notify(); return; }
        self.catalog = Catalog::Loading;
        let mut request = json!({ "provider": self.provider, "baseUrl": url });
        if let Some(name) = stored { request["name"] = name.into(); }
        if !key.is_empty() { request["apiKey"] = key.into(); }
        if let Some(folder) = self.profile.as_ref().map(|profile| &profile.config_dir).filter(|folder| !folder.is_empty()) { request["configDir"] = folder.clone().into(); }
        let answer = link::run("trex_cli_models", json!({ "request": request }), cx);
        cx.spawn(async move |form, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err(String::new()));
            let _ = form.update(cx, |form, cx| {
                if form.asked != asked { return; }
                form.catalog = match answer {
                    Ok(mut answer) => {
                        let mut models: Vec<Model> = serde_json::from_value(answer["models"].take()).unwrap_or_default();
                        let mut seen = std::collections::HashSet::new();
                        models.retain(|model| !model.id.is_empty() && seen.insert(model.id.clone()));
                        Catalog::Ready(models)
                    }
                    Err(why) => Catalog::Failed(catalog_error(&why)),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn wrong(&mut self, spot: Spot, why: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        (self.wrong, self.done) = (Some((spot, why.into())), None);
        let field = match spot { Spot::Name => Some(&self.name), Spot::Url => Some(&self.url), Spot::Key => Some(&self.key), Spot::Model if self.manual => Some(&self.typed_model), _ => None };
        if let Some(field) = field { let focus = field.focus_handle(cx); window.focus(&focus, cx); }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending { return; }
        let (name, model, url, key) = (Self::text(&self.name, cx), self.chosen_model(cx), Self::text(&self.url, cx), Self::text(&self.key, cx));
        if let Some(saved) = self.connection().filter(|_| !self.changed(cx) && key.is_empty()).cloned() { cx.emit(Did::Saved(saved)); return; }
        // Lo que falta por corregir deja la clave y el catálogo como están.
        if self.fixed.is_none() {
            if !valid_name(&name) { return self.wrong(Spot::Name, "Usa entre 1 y 64 letras, números, guiones o guiones bajos; empieza por una letra o un número.", window, cx); }
            if self.all.iter().any(|saved| same_name(&saved.name, &name)) { return self.wrong(Spot::Name, "Ya existe una conexión con ese nombre. Selecciónala en las conexiones guardadas o elige otro nombre.", window, cx); }
        }
        if model.is_empty() || model.contains(['\r', '\n', '\0']) { let why = if self.manual { "Escribe el ID del modelo en una sola línea, tal como aparece en tu proveedor." } else { "Elige un modelo del catálogo o activa la opción de ID manual." }; return self.wrong(Spot::Model, why, window, cx); }
        if !valid_endpoint(&url) { return self.wrong(Spot::Url, "Usa una URL HTTPS sin claves, credenciales ni parámetros. HTTP solo está disponible para localhost.", window, cx); }
        if self.needs_key(cx) && key.is_empty() { let why = if self.connection().is_some_and(|saved| saved.has_api_key) { "Introduce la clave de la nueva API al cambiar el proveedor o su dirección." } else { "Introduce la clave API para guardar esta conexión." }; return self.wrong(Spot::Key, why, window, cx); }
        if !valid_key(&key) { self.clear_key(window, cx); return self.wrong(Spot::Key, "Pega una sola credencial, sin el prefijo Bearer ni saltos de línea.", window, cx); }
        // El esfuerzo que tuviera solo vale para el mismo modelo.
        let effort = self.connection().filter(|saved| saved.provider == self.provider && saved.model == model).and_then(|saved| saved.effort.clone());
        let mut request = json!({ "name": name, "provider": self.provider, "baseUrl": url, "model": model, "effort": effort });
        if !key.is_empty() { request["apiKey"] = key.into(); }
        self.clear_key(window, cx);
        self.wait(true, cx);
        let answer = link::run("trex_cli_save_profile", json!({ "request": request }), cx);
        cx.spawn_in(window, async move |form, cx| {
            let saved = answer.await.ok().and_then(Result::ok).and_then(|saved| serde_json::from_value::<Saved>(saved).ok());
            let _ = form.update_in(cx, |form, window, cx| {
                form.wait(false, cx);
                let Some(saved) = saved else { return form.wrong(Spot::Save, "No se pudo guardar la conexión. Comprueba Trex CLI y vuelve a intentarlo. Si escribiste una clave, introdúcela de nuevo.", window, cx) };
                form.all.retain(|other| !same_name(&other.name, &saved.name));
                form.all.push(saved.clone());
                form.done = Some("Conexión guardada en Trex CLI. Se aplicará a las sesiones nuevas.");
                form.query_saved(cx);
                cx.emit(Did::Saved(saved));
            });
        }).detach();
    }

    fn wait(&mut self, busy: bool, cx: &mut Context<Self>) { (self.pending, self.wrong, self.done) = (busy, None, None); cx.emit(Did::Busy(busy)); cx.notify(); }

    fn remove(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.connection().map(|saved| saved.name.clone()).filter(|_| !self.pending && self.removable()) else { return };
        self.clear_key(window, cx);
        self.wait(true, cx);
        let ask = Ask::new(format!("¿Eliminar «{name}»?")).message("Se eliminarán esta conexión y su clave de Trex CLI al confirmar. También se quitará de la lista de asistentes de estos ajustes. Las sesiones que la usen dejarán de poder reconectarse. Este cambio en el CLI es inmediato.").confirm("Eliminar conexión").cancel("Conservar").danger();
        let sure = over::confirm(ask, Some(at), cx);
        cx.spawn_in(window, async move |form, cx| {
            let answer = if sure.await.unwrap_or(false) { cx.update(|_, cx| link::run("trex_cli_remove_profile", json!({ "name": name }), cx)).ok() } else { None };
            let removed = match answer { Some(answer) => Some(matches!(answer.await, Ok(Ok(_)))), None => None };
            let _ = form.update_in(cx, |form, window, cx| {
                form.wait(false, cx);
                match removed {
                    Some(true) => { form.all.retain(|saved| saved.name != name); if form.profile.is_none() { form.choose(None, window, cx); } cx.emit(Did::Removed(name)); }
                    Some(false) => form.wrong(Spot::Save, "No se pudo eliminar la conexión. Se ha conservado en tus asistentes. Comprueba Trex CLI y vuelve a intentarlo.", window, cx),
                    None => form.query_saved(cx),
                }
            });
        }).detach();
    }

    /// Siempre tiene que quedar un asistente.
    fn removable(&self) -> bool { self.fixed.as_ref().is_none_or(|name| self.profiles.iter().any(|profile| !uses(profile, name))) }

    // --- Lo que se ve ----------------------------------------------------------------------------

    fn saved_list(&self, look: Look, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.profile.is_some() || self.all.is_empty() { return None; }
        let list = self.all.iter().enumerate().map(|(at, saved)| {
            let (chosen, name) = (self.fixed.as_ref() == Some(&saved.name), saved.name.clone());
            let row = press(("conexion", at), format!("{} · {} · {}", saved.name, preset(&saved.provider).label, saved.model), look).role(Role::ListItem).aria_selected(chosen).w_full().min_w_0().gap(u(8.)).px(u(12.)).py(u(10.)).rounded(u(12.)).border_color(if chosen { look.strong } else { look.border }).bg(if chosen { look.selected } else { look.elevated })
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).child(div().truncate().font_family(MONO).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.text).child(saved.name.clone())).child(div().truncate().text_size(u(11.)).text_color(look.muted).child(format!("{} · {}", preset(&saved.provider).label, saved.model))))
                .child(div().flex_none().text_size(u(11.)).text_color(look.muted).child(if saved.has_api_key { "Clave guardada" } else { "Sin clave" }));
            off(row, self.pending).when(!self.pending, |row| row.hover(move |row| row.border_color(look.strong)).on_click(cx.listener(move |form, _, window, cx| form.choose(Some(name.clone()), window, cx))))
        });
        let idle = self.pending || self.fixed.is_none();
        Some(div().flex().flex_col().gap(u(10.)).pb(u(16.)).border_b_1().border_color(look.border).child(label("Conexiones guardadas en Trex CLI", look))
            .child(div().id("conexiones-guardadas").role(Role::List).aria_label("Conexiones API guardadas").flex().flex_col().gap(u(4.)).p(u(4.)).max_h(u(185.)).overflow_y_scroll().children(list))
            .child(div().flex().child(off(action("otra-conexion", Some("plus"), "Crear otra conexión", Kind::Ghost, look), idle).when(!idle, |button| button.on_click(cx.listener(|form, _, window, cx| form.choose(None, window, cx)))))))
    }

    fn providers(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let card = |preset: &'static trex_engine::launch::connections::Preset, cx: &mut Context<Self>| {
            let chosen = preset.id == self.provider;
            let card = press(SharedString::from(format!("proveedor-{}", preset.id)), preset.label, look).role(Role::RadioButton).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False }).flex_1().min_w_0().flex_col().items_start().gap(u(6.)).p(u(12.)).rounded(u(12.)).border_color(if chosen { look.strong } else { look.border }).bg(if chosen { look.selected } else { look.elevated }).text_color(if chosen { look.text } else { look.muted })
                .child(div().w_full().flex().items_center().justify_between().text_size(u(11.)).font_weight(FontWeight::MEDIUM).child(preset.label).when(chosen, |name| name.child(icon("check", 12.).text_color(look.accent_strong))))
                .child(div().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(if preset.id == "custom" { "API compatible" } else { preset.name }));
            off(card, self.pending).when(!self.pending, |card| card.hover(move |card| card.border_color(look.strong)).on_click(cx.listener(move |form, _, window, cx| form.choose_provider(preset.id, window, cx))))
        };
        div().flex().flex_col().gap(u(10.)).child(div().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child("Proveedor API"))
            .child(div().id("proveedores-api").role(Role::RadioGroup).aria_label("Proveedor API").flex().flex_col().gap(u(6.)).children(PRESETS.chunks(2).map(|pair| div().flex().gap(u(6.)).children(pair.iter().map(|preset| div().flex_1().min_w_0().flex().child(card(preset, cx)))).when(pair.len() == 1, |row| row.child(div().flex_1())))))
    }

    fn key_hint(&self, look: Look, cx: &App) -> Div {
        let link = |label: &'static str, url: &'static str| press(SharedString::from(url), label, look).text_color(look.accent_strong).underline().child(label).on_click(move |_, _, cx| cx.open_url(url));
        let words = |text: &'static str| text.split_inclusive(' ').map(|word| div().child(word));
        div().flex().flex_wrap().text_size(u(11.)).line_height(relative(1.6)).text_color(look.dim)
            .when(!self.needs_key(cx), |hint| hint.children(words("solo si quieres reemplazarla. ")))
            .when(self.provider == "minimax", |hint| hint.children(words("API Key o Subscription Key, sin «Bearer». ")).child(link("Documentación de MiniMax", "https://platform.minimax.io/docs/m-plan/other-tools")))
            .when(self.provider == "anthropic", |hint| hint.children(words("Usa una clave de la API de Anthropic (empieza por sk-ant-), creada en la Consola de tu organización: es una clave distinta de la suscripción de Claude y consume el saldo y los créditos de esa organización. Pégala sin prefijos. ")).child(link("Claves API", "https://platform.claude.com/settings/keys")))
    }

    fn models(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bad = self.wrong.as_ref().is_some_and(|(spot, _)| *spot == Spot::Model);
        let models: &[Model] = if let Catalog::Ready(models) = &self.catalog { models } else { &[] };
        let missing = !self.model.is_empty() && models.iter().all(|model| model.id != self.model);
        let mut choices: Vec<Choice> = missing.then(|| Choice::new(self.model.clone(), format!("{} (selección conservada)", self.model)).detail("No aparece en el catálogo consultado. Solo se cambia si eliges otro modelo.")).into_iter().collect();
        choices.extend(models.iter().map(|model| Choice::new(model.id.clone(), if model.name.is_empty() || model.name == model.id { model.id.clone() } else { format!("{} · {}", model.name, model.id) })));
        let page = cx.entity().downgrade();
        let control = if self.manual { input(&self.typed_model, "ID del modelo (manual)", true, bad, look, window, cx).into_any_element() } else if choices.is_empty() {
            let text = if matches!(self.catalog, Catalog::Loading) { "Consultando modelos…" } else { "Elige un modelo del catálogo" };
            div().h(u(38.)).px(u(10.)).flex().items_center().rounded(u(12.)).border_1().border_color(if bad { look.danger } else { look.border }).bg(look.surface).opacity(0.6).text_size(u(13.)).text_color(look.dim).child(text).into_any_element()
        } else {
            select("modelo-conexion", "Modelo", choices, &self.model, 0., look, move |model, _, cx| { let _ = page.update(cx, |form, cx| { form.model = model.to_string(); form.touched(cx); }); }).into_any_element()
        };
        let (place, loading) = (valid_endpoint(&Self::text(&self.url, cx)), matches!(self.catalog, Catalog::Loading));
        let can = place && !loading && !self.pending && (!self.needs_key(cx) || !Self::text(&self.key, cx).is_empty());
        let (text, verb): (SharedString, _) = match &self.catalog {
            Catalog::Loading => ("Consultando modelos…".into(), "Consultando…"),
            Catalog::Ready(models) if models.is_empty() => ("El proveedor devolvió un catálogo vacío. Puedes reintentar o usar un ID manual.".into(), "Actualizar"),
            Catalog::Ready(models) => (format!("{} modelo{} en el catálogo del proveedor.", models.len(), if models.len() == 1 { "" } else { "s" }).into(), "Actualizar"),
            Catalog::Failed(why) => ((*why).into(), "Reintentar"),
            Catalog::Idle if !place => ("Introduce una dirección base válida para consultar los modelos.".into(), "Consultar modelos"),
            Catalog::Idle if self.needs_key(cx) => ("Introduce la credencial completa. Al salir del campo se consultarán los modelos.".into(), "Consultar modelos"),
            Catalog::Idle => ("Puedes consultar los modelos con la clave guardada.".into(), "Consultar modelos"),
        };
        let refresh = off(action("consultar-modelos", Some("rotate"), verb, Kind::Ghost, look).min_h(u(28.)).text_size(u(11.)), !can).when(can, |button| button.on_click(cx.listener(|form, _, _, cx| form.query(cx))));
        let fallback = if self.manual { "Volver al catálogo de modelos" } else { "Usar un ID manual si no hay catálogo" };
        let mut hint = String::new();
        if self.manual { hint.push_str(if self.provider == "openrouter" { "identificador exacto, con prefijo proveedor/modelo. " } else { "identificador exacto. " }); }
        if missing && matches!(self.catalog, Catalog::Ready(_)) { hint.push_str("No está en el catálogo; se conserva hasta que elijas otro. "); }
        hint.push_str("El catálogo no confirma saldo ni acceso a cada modelo. El esfuerzo se elige en el chat o en cada etapa.");
        labelled(if self.manual { "ID del modelo (manual)" } else { "Modelo" }, "", control, look)
            .child(div().flex().flex_wrap().items_start().gap_x(u(12.)).gap_y(u(8.)).child(div().id("estado-catalogo").role(Role::Status).flex_1().min_w(u(160.)).text_size(u(11.)).line_height(relative(1.6)).text_color(if matches!(self.catalog, Catalog::Failed(_)) { look.danger } else { look.muted }).child(text)).child(refresh))
            .child(div().flex().child(press("id-manual", fallback, look).text_size(u(11.)).text_color(look.muted).underline().hover(move |link| link.text_color(look.text)).child(fallback).on_click(cx.listener(|form, _, window, cx| {
                if form.pending { return; }
                form.manual = !form.manual;
                // El modelo elegido pasa de un sitio a otro.
                if form.manual { let model = form.model.clone(); form.typed_model.update(cx, |field, cx| field.set_value(model, window, cx)); } else { form.model = Self::text(&form.typed_model, cx); }
                form.touched(cx);
            }))))
            .child(div().text_size(u(11.)).line_height(relative(1.6)).text_color(look.dim).child(hint))
    }

    fn buttons(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let (saved, typed, changed) = (self.connection().is_some(), !Self::text(&self.key, cx).is_empty(), self.changed(cx));
        let ready = !self.pending && (self.profile.is_none() || changed || typed);
        let verb = if self.pending { "Procesando…" } else if self.profile.is_some() || !saved { "Guardar conexión" } else if changed || typed { "Guardar y añadir" } else { "Añadir a asistentes" };
        let can = !self.pending && self.removable();
        div().flex().flex_wrap().items_center().justify_between().gap(u(10.))
            .children(saved.then(|| tip(off(parts::bin("eliminar-conexion", "Eliminar conexión", true, look), !can), if self.removable() { "Eliminar conexión y clave del CLI" } else { "Añade otro asistente antes de eliminar esta conexión" })
                .when(can, |button| button.on_click(cx.listener(|form, event: &ClickEvent, window, cx| form.remove(event.position(), window, cx))))))
            .child(div().flex_1().flex().flex_wrap().justify_end().gap(u(6.))
                .children(self.profile.is_none().then(|| off(action("cancelar-conexion", None, "Cancelar", Kind::Ghost, look), self.pending).when(!self.pending, |button| button.on_click(cx.listener(|form, _, window, cx| { form.clear_key(window, cx); cx.emit(Did::Cancelled); })))))
                .child(off(action("guardar-conexion", None, verb, Kind::Primary, look), !ready).when(ready, |button| button.on_click(cx.listener(|form, _, window, cx| form.save(window, cx))))))
    }
}

fn label(text: &'static str, look: Look) -> Div { div().text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(text) }

impl Render for Connection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        // Al dejar de verse, la clave se borra; al volver, se consulta con la guardada.
        parts::left("conexion-a-la-vista", window, cx, |form, _| form.shown = false);
        if !self.shown {
            self.shown = true;
            let form = cx.entity();
            window.defer(cx, move |window, cx| form.update(cx, |form, cx| if !form.pending && matches!(form.catalog, Catalog::Idle) { form.clear_key(window, cx); form.query_saved(cx); cx.notify(); }));
        }
        let bad = |spot: Spot| self.wrong.as_ref().is_some_and(|(wrong, _)| *wrong == spot);
        let title = if self.profile.is_some() { "Configuración de la conexión" } else if self.connection().is_some() { "Usar una conexión guardada" } else { "Nueva conexión API" };
        let name = match &self.fixed {
            Some(name) => div().h(u(38.)).px(u(11.)).flex().items_center().rounded(u(12.)).border_1().border_color(look.border).bg(look.inset).font_family(MONO).text_size(u(13.)).text_color(look.muted).child(name.clone()),
            None => input(&self.name, "Nombre de conexión", true, bad(Spot::Name), look, window, cx),
        };
        let has = self.connection().is_some_and(|saved| saved.has_api_key) && !self.needs_key(cx);
        let key_name = if self.provider == "minimax" { "API Key o Subscription Key" } else { "Clave API" };
        let key = div().min_w_0().flex().flex_col().gap(u(8.))
            .child(div().flex().flex_wrap().items_center().justify_between().gap(u(6.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(key_name).when(has, |row| row.child(div().flex().items_center().gap(u(4.)).text_size(u(11.)).font_weight(FontWeight::NORMAL).text_color(look.ok).child(icon("check", 11.)).child("Clave guardada"))))
            .child(input(&self.key, key_name, true, bad(Spot::Key), look, window, cx)).child(self.key_hint(look, cx));
        let lost = self.profile.is_some() && self.connection().is_none();
        div().id("conexion-trex").role(Role::Form).aria_label(if self.profile.is_some() { "Editar conexión Trex API" } else { "Añadir conexión Trex API" }).min_w_0().flex().flex_col().gap(u(16.))
            .children(self.saved_list(look, cx)).child(label(title, look))
            .when(lost, |form| form.child(notice("conexion-perdida", "No aparece en Trex CLI. Recupérala con el mismo nombre y una clave nueva.", look.warn, look.warn_tint)))
            .child(self.providers(look, cx))
            .child(labelled("Nombre de conexión", if self.fixed.is_some() { "no se puede cambiar" } else { "uno por cuenta, p. ej. TREX_trabajo" }, name, look))
            .child(labelled("Dirección base de la API", if self.provider == "custom" { "dirección base, compatible con OpenAI" } else { "" }, input(&self.url, "Dirección base de la API", true, bad(Spot::Url), look, window, cx), look))
            .child(key).child(self.models(look, window, cx))
            .children(self.wrong.clone().map(|(_, why)| notice("conexion-fallo", why, look.danger, look.danger_tint).role(Role::Alert)))
            .children(self.done.map(|text| notice("conexion-hecho", text, look.ok, look.ok_tint)))
            .child(div().pt(u(14.)).border_t_1().border_color(look.border).text_size(u(11.)).line_height(relative(1.7)).text_color(look.dim).child(format!("Guardar o eliminar una conexión modifica Trex CLI al instante. {}", if self.profile.is_some() { "Cerrar estos ajustes no deshace ese cambio." } else { "Después, pulsa Guardar cambios para conservarla en tus asistentes." })))
            .child(self.buttons(look, cx))
            .when(self.connection().is_some() && !self.removable(), |form| form.child(parts::note("Añade otro asistente antes: siempre debe quedar un perfil.", look)))
    }
}

/// Lo que se sabe de Trex CLI: si está y qué conexiones tiene.
#[derive(Default)]
pub struct Cli { pub installed: bool, pub version: Option<String>, pub path: Option<String>, pub all: Vec<Saved>, pub loading: bool, pub trouble: Option<&'static str>, asked: u64 }

impl Cli {
    pub fn ready(&self) -> bool { self.installed && !self.loading && self.trouble.is_none() }

    pub fn remember(&mut self, saved: Saved) { match self.all.iter_mut().find(|other| same_name(&other.name, &saved.name)) { Some(other) => *other = saved, None => self.all.push(saved) } }

    /// Lo pregunta otra vez. `of` da el de la vista; las respuestas que llegan tarde no cuentan.
    pub fn check<T: 'static>(&mut self, of: fn(&mut T) -> &mut Cli, cx: &mut Context<T>) {
        self.asked += 1;
        (self.loading, self.trouble) = (true, None);
        let (asked, status) = (self.asked, link::run("trex_cli_status", json!({}), cx));
        cx.spawn(async move |page, cx| {
            let status = status.await.ok().and_then(Result::ok);
            let list = if status.as_ref().is_some_and(|status| status["installed"] == true) { let Ok(list) = page.update(cx, |_, cx| link::run("trex_cli_profiles", json!({}), cx)) else { return }; Some(list.await.ok().and_then(Result::ok)) } else { None };
            let _ = page.update(cx, |page, cx| { let cli = of(page); if cli.asked == asked { cli.learn(status, list); cx.notify(); } });
        }).detach();
        cx.notify();
    }

    fn learn(&mut self, status: Option<Value>, list: Option<Option<Value>>) {
        self.loading = false;
        let Some(status) = status else { *self = Self { asked: self.asked, trouble: Some("No se pudo comprobar Trex CLI. Vuelve a intentarlo desde la aplicación de escritorio."), ..Self::default() }; return };
        let text = |name: &str| status[name].as_str().map(String::from);
        (self.installed, self.version, self.path) = (status["installed"] == true, text("version"), text("path"));
        match list.map(|list| list.and_then(|list| serde_json::from_value(list).ok())) {
            None => self.all.clear(),
            Some(Some(all)) => self.all = all,
            Some(None) => self.trouble = Some("No se pudieron leer las conexiones. Vuelve a comprobar antes de editarlas."),
        }
    }
}
