//! Lo que se elige para un agente antes de abrir su chat: la cuenta, el modelo, el esfuerzo, la velocidad y los permisos. Cada
//! cuenta recuerda lo suyo, aunque se cambie de una a otra. De `src/hooks/useWorkflowStage.ts` y `src/components/AgentSetup.tsx`.
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::models::{effort_label, effort_level, model_description, model_name};
use trex_engine::chat::permissions::{agent_permission_options, default_agent_permission, valid_agent_permission};
use trex_engine::chat::state::{normalize_effort_choice, normalize_model_choice, FastSpeed, ModelInfo};
use trex_engine::chats::Seat;
use trex_engine::config::LauncherProfile;
use trex_engine::team::model::TeamRole;
use trex_engine::Provider;

use super::tiers;
use crate::link;
use crate::look::{icon, Look};
use crate::ui::{low_shadow, off, picked, picker, press, tip, u, Choice};

// --- Los modelos de cada cuenta -----------------------------------------------------------------

pub enum Catalog { Loading, Ready(Rc<[ModelInfo]>), Failed(SharedString) }

/// Los catálogos que se han leído. Leer uno arranca el asistente de la cuenta un momento, así que se comparte entre los agentes.
pub struct Catalogs { project: String, all: HashMap<String, Catalog> }

impl Catalogs {
    pub fn new(project: &str) -> Self { Self { project: project.into(), all: HashMap::new() } }

    pub fn of(&self, profile: &str) -> &Catalog { self.all.get(profile).unwrap_or(&Catalog::Loading) }

    /// Los pide si aún no se tienen.
    pub fn want(&mut self, profile: &str, cx: &mut Context<Self>) { if !self.all.contains_key(profile) { self.read(profile, cx); } }

    pub fn read(&mut self, profile: &str, cx: &mut Context<Self>) {
        self.all.insert(profile.into(), Catalog::Loading);
        let (answer, profile) = (link::run("profile_models", json!({ "profile": profile, "project": self.project }), cx), profile.to_string());
        cx.spawn(async move |catalogs, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = catalogs.update(cx, |catalogs, cx| { catalogs.all.insert(profile, take(answer)); cx.notify(); });
        }).detach();
        cx.notify();
    }
}

fn take(answer: Result<Value, String>) -> Catalog {
    let models: Result<Vec<ModelInfo>, String> = answer.and_then(|models| serde_json::from_value(models).map_err(|error| error.to_string()));
    let mut seen = HashSet::new();
    match models {
        Ok(models) => Catalog::Ready(models.into_iter().filter_map(|model| { let value = normalize_model_choice(Some(&model.value))?; seen.insert(value.clone()).then_some(ModelInfo { value, ..model }) }).collect()),
        Err(why) => Catalog::Failed(why.into()),
    }
}

/// Los modelos como opciones, con la que deja elegir al perfil la primera.
pub fn model_choices(models: &[ModelInfo], usual: (&'static str, &'static str), recommended: &'static str) -> Vec<Choice> {
    let mut all = vec![Choice::new("", usual.0).detail(usual.1)];
    all.extend(models.iter().map(|model| Choice::new(model.value.clone(), if model.value == "default" { recommended.into() } else { model_name(model) })
        .detail(model_description(model, models)).group(if model.featured { "Modelos" } else { "Otras versiones" })));
    all
}

// --- Lo elegido -----------------------------------------------------------------------------------

/// Lo que la persona eligió en una cuenta. Sin elegir, vale lo que se sugiera o lo del perfil.
#[derive(Clone, Default)]
struct Picks { model: Option<String>, efforts: HashMap<String, String>, fast: Option<bool>, mode: Option<String> }

/// Un perfil y por qué no se puede usar.
#[derive(Clone)]
pub struct Target { pub profile: LauncherProfile, pub reason: Option<&'static str> }

pub struct Stage {
    /// El asistente que se propone mientras no se elija otro.
    wants: Provider,
    profile: Option<String>,
    picks: HashMap<String, Picks>,
    /// La cuenta del chat del que sale esto y el esfuerzo que llevaba.
    kept: Option<(String, Option<String>)>,
}

/// Lo que vale ahora mismo para un agente, con lo que se sabe de su cuenta.
pub struct Now {
    pub profile: LauncherProfile,
    pub models: Rc<[ModelInfo]>,
    pub loading: bool,
    pub failed: bool,
    pub model: String,
    pub known: bool,
    pub efforts: Vec<String>,
    pub effort: Option<String>,
    pub speed: Option<FastSpeed>,
    pub fast: Option<bool>,
    pub mode: Option<String>,
    /// Qué se sugirió, si algo de lo que hay lo puso la función y no la persona.
    pub suggested: Option<String>,
}

fn best<'a>(targets: &'a [Target], wants: Provider, usual: &str) -> Option<&'a Target> {
    let free = || targets.iter().filter(|target| target.reason.is_none());
    free().find(|target| target.profile.provider == wants && target.profile.id == usual).or_else(|| free().find(|target| target.profile.provider == wants))
        .or_else(|| free().find(|target| target.profile.id == usual)).or_else(|| free().next())
}

impl Stage {
    pub fn new(wants: Provider) -> Self { Self { wants, profile: None, picks: HashMap::new(), kept: None } }

    /// El agente que sigue un chat empieza como estaba el chat.
    pub fn keeping(wants: Provider, profile: &str, model: Option<&str>, effort: Option<&str>) -> Self {
        let effort = normalize_effort_choice(effort);
        let picks = Picks { model: model.map(Into::into), efforts: effort.iter().map(|effort| (model.unwrap_or_default().into(), effort.clone())).collect(), ..Picks::default() };
        Self { wants, profile: Some(profile.into()), picks: HashMap::from([(profile.into(), picks)]), kept: Some((profile.into(), effort)) }
    }

    pub fn target<'a>(&self, targets: &'a [Target], usual: &str) -> Option<&'a Target> {
        targets.iter().find(|target| target.reason.is_none() && Some(&target.profile.id) == self.profile.as_ref()).or_else(|| best(targets, self.wants, usual))
    }

    /// `role` es la función en un equipo: con ella se sugiere lo que falte por elegir. `writes`, si puede cambiar archivos.
    pub fn now(&self, targets: &[Target], usual: &str, catalogs: &Catalogs, role: Option<TeamRole>, writes: bool) -> Option<Now> {
        let profile = &self.target(targets, usual)?.profile;
        let (models, loading, failed): (Rc<[ModelInfo]>, _, _) = match catalogs.of(&profile.id) { Catalog::Loading => (Rc::new([]), true, false), Catalog::Failed(_) => (Rc::new([]), false, true), Catalog::Ready(models) => (models.clone(), false, false) };
        let none = Picks::default();
        let picks = self.picks.get(&profile.id).unwrap_or(&none);
        let role = role.filter(|_| !loading && !failed);
        let advised = role.filter(|_| picks.model.is_none()).map(|role| tiers::model(&models, role));
        let model = picks.model.as_deref().or(advised).unwrap_or_default();
        let known = model.is_empty() || models.iter().any(|one| one.value == model);
        let kept = self.kept.as_ref().filter(|(id, _)| *id == profile.id && model.is_empty()).and_then(|(_, effort)| effort.clone());
        let efforts: Vec<String> = match &kept { Some(effort) => vec![effort.clone()], None => tiers::efforts(&models, model).into_iter().map(Into::into).collect() };
        let pushed = role.filter(|_| picks.efforts.is_empty()).and_then(|role| tiers::effort(&models, model, role));
        let effort = picks.efforts.get(model).map(|effort| &**effort).or(pushed).filter(|effort| efforts.iter().any(|level| level == effort)).map(String::from);
        // La velocidad depende del modelo: sin uno que la admita no se elige nada.
        let speed = models.iter().find(|one| !model.is_empty() && one.value == model).and_then(|one| one.fast.clone());
        let suggested = (advised.is_some_and(|model| !model.is_empty()) || pushed.is_some()).then(|| {
            let name = if model.is_empty() { "modelo del perfil".into() } else { models.iter().find(|one| one.value == model).map_or_else(|| model.to_string(), model_name) };
            effort.iter().fold(name, |text, effort| format!("{text} · esfuerzo {}", effort_label(effort).to_lowercase()))
        });
        let mode = picks.mode.clone().filter(|mode| valid_agent_permission(profile.provider, mode)).or_else(|| if writes { default_agent_permission(profile.provider).map(Into::into) } else { Some("plan".into()) });
        Some(Now { profile: profile.clone(), loading, failed, known, effort, efforts, fast: speed.as_ref().and(picks.fast), speed, mode, suggested, model: model.to_string(), models })
    }

    fn picks(&mut self, profile: &str) -> &mut Picks { self.picks.entry(profile.into()).or_default() }

    /// `profile` es la cuenta que se ve: lo que se cambia es suyo.
    pub fn set(&mut self, profile: &str, model: &str, change: Change) {
        match change {
            Change::Profile(id) => self.profile = Some(id),
            Change::Model(model) => self.picks(profile).model = Some(model),
            // «Predeterminado» también es una elección: no se vuelve a sugerir otro.
            Change::Effort(effort) => { self.picks(profile).efforts.insert(model.into(), effort); }
            Change::Fast(fast) => self.picks(profile).fast = Some(fast),
            Change::Mode(mode) => self.picks(profile).mode = mode,
        }
    }
}

pub enum Change { Profile(String), Model(String), Effort(String), Fast(bool), Mode(Option<String>) }

impl Now {
    pub fn ready(&self) -> bool { !self.loading && self.known }

    pub fn seat(&self) -> Seat {
        Seat { profile: self.profile.id.clone(), model: Some(self.model.clone()).filter(|model| !model.is_empty()), effort: self.effort.clone(), fast: self.fast, mode: self.mode.clone() }
    }

    /// Por qué no se puede elegir el esfuerzo, o cuál se usará.
    fn effort_note(&self) -> &'static str {
        match () {
            _ if self.model.is_empty() => "Elige un modelo para ver sus niveles de esfuerzo.",
            _ if self.loading => "Disponible cuando termine de cargar el catálogo.",
            _ if self.failed => "No se pudieron verificar los niveles; se usará el predeterminado.",
            _ if !self.known => "Elige un modelo disponible.",
            _ => "Este modelo no ofrece niveles de esfuerzo configurables.",
        }
    }

    fn speed_note(&self) -> String {
        match &self.speed {
            _ if self.model.is_empty() => "Elige un modelo para ver si admite velocidad rápida.".into(),
            _ if self.loading => "Disponible cuando termine de cargar el catálogo.".into(),
            _ if !self.known || self.failed => "No se pudo comprobar la velocidad del modelo.".into(),
            Some(speed) => speed.hint.clone(),
            None => "Este modelo no tiene velocidad rápida.".into(),
        }
    }
}

// --- Cómo se ve ------------------------------------------------------------------------------------

pub type Choose = Rc<dyn Fn(Change, &mut Window, &mut App)>;

/// Un selector de estas tarjetas, a todo el ancho de su sitio.
#[allow(clippy::too_many_arguments)]
pub fn chooser(id: String, label: String, choices: Vec<Choice>, value: &str, idle: bool, first: Option<&FocusHandle>, look: Look, choose: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> AnyElement {
    let trigger = picked(id.clone().into(), &label, &choices, value, look).w_full().min_w_0().h(u(34.)).text_size(u(12.)).when_some(first, |field, first| field.track_focus(first));
    if idle { off(trigger, true).into_any_element() } else { picker(id, label, choices, value, 0., trigger, look, choose).into_any_element() }
}

/// Dos opciones a la vista de las que se elige una. Se entra con el tabulador en la elegida y se cambia con las flechas.
#[allow(clippy::too_many_arguments)]
pub fn either(id: String, label: String, options: [(&'static str, Option<&'static str>); 2], second: bool, idle: bool, width: f32, look: Look, window: &mut Window, cx: &mut App, choose: impl Fn(bool, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let id = SharedString::from(id);
    let stops = window.use_keyed_state(id.clone(), cx, |_, cx| [cx.focus_handle(), cx.focus_handle()]).read(cx).clone();
    let choose = Rc::new(choose);
    let (turn, other) = (choose.clone(), stops[usize::from(!second)].clone());
    div().id(id.clone()).role(Role::RadioGroup).aria_label(label).flex_none().flex().gap(u(2.)).p(u(3.)).rounded(u(12.)).bg(look.inset)
        .when(!idle, |group| group.on_key_down(move |event, window, cx| if matches!(&*event.keystroke.key, "left" | "right" | "up" | "down") { cx.stop_propagation(); window.focus(&other, cx); turn(!second, window, cx); }))
        .children(options.into_iter().enumerate().map(|(at, (name, mark))| {
            let (on, choose) = ((at == 1) == second, choose.clone());
            let part = press(SharedString::from(format!("{id}-{at}")), name, look).track_focus(&stops[at].clone().tab_stop(on && !idle)).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })
                .justify_center().gap(u(4.)).min_w(u(width)).h(u(28.)).px(u(10.)).rounded(u(8.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).children(mark.map(|mark| icon(mark, 12.))).child(name)
                .map(|part| if on { part.bg(look.surface).shadow(low_shadow(look)).text_color(look.text) } else { part.text_color(look.muted).hover(move |part| part.text_color(look.text)) });
            off(part, idle).when(!idle && !on, |part| part.on_click(move |_, window, cx| choose(at == 1, window, cx)))
        }))
}

/// El nombre de un campo y lo que va debajo.
pub fn labelled(label: &'static str, content: impl IntoElement, look: Look) -> Div {
    div().min_w_0().flex().flex_col().gap(u(6.)).child(div().text_size(u(11.)).line_height(relative(1.3)).text_color(look.dim).child(label)).child(content)
}

/// El modelo, el esfuerzo, la velocidad y los permisos de un agente. `whose` es su nombre para los lectores de pantalla.
#[allow(clippy::too_many_arguments)]
pub fn fields(key: &str, whose: &str, now: &Now, idle: bool, narrow: bool, choose: &Choose, retry: impl Fn(&mut Window, &mut App) + 'static, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let with = |change: fn(SharedString) -> Change| { let choose = choose.clone(); move |value: SharedString, window: &mut Window, cx: &mut App| choose(change(value), window, cx) };
    let mut models = model_choices(&now.models, ("Predeterminado", "El modelo configurado en el perfil."), "Recomendado");
    if !now.known { models.push(Choice::new(now.model.clone(), if now.loading { "Cargando…".into() } else { format!("No disponible · {}", now.model) }).off(true)); }
    let mut efforts = vec![Choice::new("", "Predeterminado").detail("El esfuerzo del perfil o del asistente.")];
    efforts.extend(now.efforts.iter().map(|level| Choice::new(level.clone(), effort_label(level).to_string()).detail(effort_level(level).map_or("", |level| level.hint))));
    let modes = agent_permission_options(now.profile.provider).iter().map(|mode| Choice::new(mode.value, mode.label).detail(mode.description)).collect();
    let help = |id: &str, text: String, content: AnyElement| div().id(SharedString::from(format!("{id}-{key}"))).tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)).child(content);
    let model = labelled("Modelo", chooser(format!("modelo-{key}"), format!("Modelo · {whose}"), models, &now.model, idle || now.loading, None, look, with(|value| Change::Model(value.into()))), look);
    let effort = chooser(format!("esfuerzo-{key}"), format!("Esfuerzo · {whose}"), efforts, now.effort.as_deref().unwrap_or_default(), idle || now.efforts.is_empty(), None, look, with(|value| Change::Effort(value.into())));
    let effort = labelled("Esfuerzo", if now.efforts.is_empty() { help("porque-esfuerzo", now.effort_note().into(), effort).into_any_element() } else { effort }, look);
    let speed = { let choose = choose.clone(); either(format!("velocidad-{key}"), format!("Velocidad · {whose}"), [("Estándar", None), ("Rápida", Some("bolt"))], now.fast == Some(true), idle || now.speed.is_none(), 0., look, window, cx, move |fast, window, cx| choose(Change::Fast(fast), window, cx)) };
    let speed = labelled("Velocidad", div().flex().child(help("porque-velocidad", now.speed_note(), speed.into_any_element())), look);
    let mode = labelled("Permisos", chooser(format!("permisos-{key}"), format!("Permisos · {whose}"), modes, now.mode.as_deref().unwrap_or_default(), idle, None, look, with(|value| Change::Mode(Some(value.to_string()).filter(|mode| !mode.is_empty())))), look);
    let share = |part: Div, by: f32| part.flex_grow(by).flex_basis(px(0.));
    let grid = if narrow {
        div().flex().flex_col().gap(u(12.)).child(div().flex().items_end().gap(u(12.)).child(share(model, 1.)).child(share(effort, 1.))).child(div().flex().items_end().gap(u(12.)).child(share(speed, 1.)).child(share(mode, 1.)))
    } else { div().flex().items_end().gap(u(12.)).child(share(model, 1.3)).child(share(effort, 1.1)).child(speed.flex_none()).child(share(mode, 1.3)) };
    let note = |text: &'static str, ink: Hsla| div().id(SharedString::from(format!("aviso-{key}"))).role(Role::Status).flex().flex_wrap().items_center().gap(u(6.)).text_size(u(11.)).line_height(relative(1.5)).text_color(ink).child(text);
    div().flex().flex_col().gap(u(12.)).child(grid)
        .when(now.failed, |all| all.child(note("No se pudo cargar el catálogo de modelos.", look.dim).child(off(tip(press(SharedString::from(format!("reintentar-{key}")), "Reintentar", look), "Vuelve a pedir los modelos de esta cuenta"), idle).text_color(look.muted).child("Reintentar").when(!idle, |button| button.on_click(move |_, window, cx| retry(window, cx))))))
        .when(!now.failed && !now.loading && !now.known, |all| all.child(note("El modelo elegido ya no está disponible.", look.danger)))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn target(id: &str, provider: &str, reason: Option<&'static str>) -> Target {
        Target { profile: serde_json::from_value(json!({ "id": id, "name": id, "provider": provider, "command": provider })).unwrap(), reason }
    }
    fn models() -> Value {
        let one = |value: &str, efforts: &[&str], fast: bool| json!({ "value": value, "resolvedModel": value, "displayName": value, "description": "", "efforts": efforts, "featured": true, "fast": fast.then(|| json!({ "tier": "fast", "hint": "Más rápido." })) });
        json!([one("opus", &["low", "high"], true), one("sonnet", &["low", "medium"], false), one(" sonnet ", &[], false), one("no vale", &[], false)])
    }
    fn catalogs(ready: &[&str]) -> Catalogs { Catalogs { project: String::new(), all: ready.iter().map(|id| (id.to_string(), take(Ok(models())))).collect() } }

    #[test]
    fn the_account_offered_is_the_usual_one_of_that_assistant() {
        let all = [target("uno", "claude", Some("roto")), target("dos", "claude", None), target("tres", "codex", None), target("cuatro", "claude", None)];
        let pick = |wants, usual| best(&all, wants, usual).map(|target| target.profile.id.clone());
        assert_eq!(pick(Provider::Claude, "cuatro").as_deref(), Some("cuatro"));
        assert_eq!(pick(Provider::Claude, "uno").as_deref(), Some("dos"));
        assert_eq!(pick(Provider::Trex, "tres").as_deref(), Some("tres"));
        assert!(best(&all[..1], Provider::Claude, "uno").is_none());
    }

    #[test]
    fn each_account_remembers_what_was_chosen_in_it() {
        let (all, catalogs) = ([target("a", "claude", None), target("b", "codex", None)], catalogs(&["a", "b"]));
        let mut stage = Stage::new(Provider::Claude);
        stage.set("a", "", Change::Model("opus".into()));
        stage.set("a", "opus", Change::Effort("high".into()));
        stage.set("a", "opus", Change::Fast(true));
        let now = |stage: &Stage| stage.now(&all, "", &catalogs, None, true).unwrap().seat();
        assert_eq!(now(&stage), Seat { profile: "a".into(), model: Some("opus".into()), effort: Some("high".into()), fast: Some(true), mode: Some("default".into()) });
        stage.set("a", "opus", Change::Model("sonnet".into()));
        assert_eq!((now(&stage).effort, now(&stage).fast), (None, None), "ese modelo no tiene ese nivel ni otra velocidad");
        stage.set("a", "sonnet", Change::Profile("b".into()));
        assert_eq!(now(&stage), Seat { profile: "b".into(), model: None, effort: None, fast: None, mode: Some("auto".into()) });
        stage.set("b", "", Change::Profile("a".into()));
        stage.set("a", "sonnet", Change::Model("opus".into()));
        assert_eq!(now(&stage).effort.as_deref(), Some("high"));
    }

    #[test]
    fn a_role_fills_only_what_was_not_chosen() {
        let (all, catalogs) = ([target("a", "claude", None)], catalogs(&["a"]));
        let mut stage = Stage::new(Provider::Claude);
        let role = |stage: &Stage, role, writes| { let now = stage.now(&all, "", &catalogs, Some(role), writes).unwrap(); (now.model.clone(), now.effort.clone(), now.mode.clone(), now.suggested) };
        assert_eq!(role(&stage, TeamRole::Coordinator, false), ("opus".into(), Some("high".into()), Some("plan".into()), Some("opus · esfuerzo alto".into())));
        assert_eq!(role(&stage, TeamRole::Implementation, true), (String::new(), None, Some("default".into()), None));
        stage.set("a", "opus", Change::Model("sonnet".into()));
        assert_eq!(role(&stage, TeamRole::Coordinator, false).1.as_deref(), Some("medium"), "el más cercano de ese modelo");
        stage.set("a", "sonnet", Change::Effort(String::new()));
        assert_eq!(role(&stage, TeamRole::Coordinator, false), ("sonnet".into(), None, Some("plan".into()), None), "«Predeterminado» también se elige");
    }

    #[test]
    fn the_chat_it_comes_from_keeps_its_effort() {
        let (all, catalogs) = ([target("a", "claude", None)], catalogs(&["a"]));
        let stage = Stage::keeping(Provider::Codex, "a", None, Some("max"));
        let now = stage.now(&all, "", &catalogs, None, true).unwrap();
        assert_eq!((now.efforts.clone(), now.effort.clone(), now.ready()), (vec!["max".to_string()], Some("max".into()), true));
        let gone = Stage::keeping(Provider::Codex, "a", Some("viejo"), None);
        assert!(!gone.now(&all, "", &catalogs, None, true).unwrap().ready(), "un modelo retirado no deja seguir");
        assert!(!stage.now(&all, "", &Catalogs::new(""), None, true).unwrap().ready(), "todavía no se sabe");
    }

    #[test]
    fn a_catalog_keeps_only_models_that_can_be_asked_for() {
        let Catalog::Ready(models) = take(Ok(models())) else { panic!() };
        assert_eq!(models.iter().map(|model| &*model.value).collect::<Vec<_>>(), ["opus", "sonnet"]);
        assert!(matches!(take(Err("no hay".into())), Catalog::Failed(_)));
    }
}
