//! Perfiles: las cuentas y formas de lanzar cada asistente. De `LauncherProfiles.tsx` y `AntigravitySetup.tsx`.
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::config::{LaunchMode, LauncherProfile};
use trex_engine::launch::connections::{profile_args, uses};
use trex_engine::launch::profiles::{profiles_error, provider_label, trex_profile_name};
use trex_engine::Provider;

use super::draft::Draft;
use super::pages::Page;
use super::parts::{self, action, input, labelled, notice};
use super::trex_cli::{Cli, Connection, Did};
use crate::home::emblem;
use crate::look::{icon, Look, MONO};
use crate::over::{self, Ask};
use crate::ui::{chevron, icon_button, off, press, select, u, Choice, Kind, Pressable};
use crate::{clock, link};

/// Un asistente instalado en el equipo, como lo cuentan `detect_claude` y `detect_codex`.
#[derive(Clone)]
struct Found { found: bool, version: Option<String> }

/// El componente oficial de Antigravity para un comando y una carpeta.
#[derive(Default)]
struct Official { of: Option<(String, String)>, status: Option<Found>, trouble: Option<SharedString>, busy: bool, asked: u64 }

pub struct Profiles {
    draft: Entity<Draft>,
    profiles: Vec<LauncherProfile>,
    selected: String,
    advanced: bool,
    /// El perfil que escribe sus propios argumentos, aunque coincidan con una opción.
    custom: Option<String>,
    creating: bool,
    busy: bool,
    told: Option<&'static str>,
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<InputState>,
    folder: Entity<InputState>,
    shells: Vec<(String, String, bool)>,
    claude: Option<Found>,
    codex: Option<Found>,
    official: Official,
    cli: Cli,
    form: Option<(String, Entity<Connection>)>,
}

impl Profiles {
    pub fn new(draft: Entity<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |window: &mut Window, cx: &mut Context<Self>, set: fn(&mut LauncherProfile, String)| {
            let field = cx.new(|cx| InputState::new(window, cx));
            cx.subscribe(&field, move |page, field, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { let text = field.read(cx).value().to_string(); page.patch(|profile| set(profile, text), cx); }).detach();
            field
        };
        let name = field(window, cx, |profile, text| profile.name = text);
        let command = field(window, cx, |profile, text| profile.command = text);
        let args = field(window, cx, |profile, text| profile.args = text);
        let folder = field(window, cx, |profile, text| profile.config_dir = text);
        cx.observe_in(&draft, window, |page, _, window, cx| page.follow(window, cx)).detach();
        let selected = draft.read(cx).text("defaultProfileId").to_string();
        let mut page = Self { draft, profiles: Vec::new(), selected, advanced: false, custom: None, creating: false, busy: false, told: None, name, command, args, folder, shells: Vec::new(), claude: None, codex: None, official: Official::default(), cli: Cli::default(), form: None };
        page.cli.check(|page: &mut Self| &mut page.cli, cx);
        page.detect(cx);
        let info = link::run("app_info", json!({}), cx);
        cx.spawn(async move |page, cx| {
            let Ok(Ok(info)) = info.await else { return };
            let shells = info["shellOptions"].as_array().into_iter().flatten().filter_map(|shell| Some((shell["id"].as_str()?.into(), shell["label"].as_str()?.into(), shell["available"] == true))).collect();
            let _ = page.update(cx, |page: &mut Self, cx| { page.shells = shells; cx.notify(); });
        }).detach();
        page.follow(window, cx);
        page
    }

    fn usual(&self, cx: &App) -> String { self.draft.read(cx).text("defaultProfileId").to_string() }
    fn at(&self) -> usize { self.profiles.iter().position(|profile| profile.id == self.selected).unwrap_or(0) }
    fn current(&self) -> Option<&LauncherProfile> { self.profiles.get(self.at()) }

    /// Toma los perfiles del borrador: los pudo cambiar esta página, un descarte u otra ventana.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fresh: Vec<LauncherProfile> = serde_json::from_value(self.draft.read(cx).get("profiles").clone()).unwrap_or_default();
        if fresh != self.profiles { self.profiles = fresh; }
        let why = profiles_error(&self.profiles);
        self.draft.update(cx, |draft, cx| draft.fault(Page::Profiles, why, cx));
        self.fill(window, cx);
        self.arrange(window, cx);
        cx.notify();
    }

    /// Pone en los campos el perfil elegido. Lo que ya coincide no se toca: se está escribiendo.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(LauncherProfile { name, command, args, config_dir, provider, .. }) = self.current().cloned() else { return };
        let hints: [&'static str; 4] = match provider {
            Provider::Antigravity => ["Claude 1, Claude 2, Codex trabajo…", "antigravity-acp", "Sin argumentos adicionales", "~/.gemini-trex-trabajo"],
            Provider::Codex => ["Claude 1, Claude 2, Codex trabajo…", "codex", "Por ejemplo: --no-alt-screen", "~/.codex-trabajo"],
            _ => ["Claude 1, Claude 2, Codex trabajo…", "claude1", "Sin argumentos adicionales", "~/.claude-cuenta-2"],
        };
        for ((field, value), hint) in [(&self.name, name), (&self.command, command), (&self.args, args), (&self.folder, config_dir)].into_iter().zip(hints) {
            field.update(cx, |field, cx| { field.set_placeholder(hint, window, cx); if field.value() != value { field.set_value(value, window, cx); } });
        }
    }

    /// Prepara lo que necesita el perfil elegido: el formulario de su conexión o el componente de Antigravity.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.current().cloned();
        let of = if self.creating { Some("nueva".to_string()) } else { profile.as_ref().filter(|profile| profile.provider == Provider::Trex && profile.config_dir.trim().is_empty()).map(|profile| format!("{}·{}", profile.id, trex_profile_name(profile))) };
        match of.filter(|_| self.cli.ready()) {
            None => self.form = None,
            Some(of) if self.form.as_ref().is_some_and(|(known, _)| *known == of) => { let (all, profiles) = (self.cli.all.clone(), self.profiles.clone()); if let Some((_, form)) = &self.form { form.update(cx, |form, cx| form.know(all, profiles, cx)); } }
            Some(of) => {
                let (own, all, profiles) = (profile.clone().filter(|_| !self.creating), self.cli.all.clone(), self.profiles.clone());
                let form = cx.new(|cx| Connection::new(own, all, profiles, window, cx));
                cx.subscribe_in(&form, window, |page, _, did: &Did, window, cx| page.heard(did, window, cx)).detach();
                self.form = Some((of, form));
            }
        }
        if let Some(profile) = profile.filter(|profile| profile.provider == Provider::Antigravity && !self.creating) { let of = (profile.command, profile.config_dir); if self.official.of.as_ref() != Some(&of) { self.look_for_official(of, cx); } }
    }

    fn store(&mut self, usual: Option<String>, cx: &mut Context<Self>) {
        let profiles = json!(self.profiles);
        self.draft.update(cx, |draft, cx| { draft.set("profiles", profiles, cx); if let Some(usual) = usual { draft.set("defaultProfileId", usual, cx); } });
    }

    fn patch(&mut self, change: impl FnOnce(&mut LauncherProfile), cx: &mut Context<Self>) {
        let at = self.at();
        let Some(profile) = self.profiles.get_mut(at) else { return };
        let before = profile.clone();
        change(profile);
        if *profile != before { self.store(None, cx); }
    }

    fn choose(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        (self.selected, self.creating, self.advanced, self.told) = (id, false, false, None);
        self.follow(window, cx);
    }

    fn free_name(&self, base: &str) -> String {
        let free = |name: &str| self.profiles.iter().all(|profile| profile.name.trim().to_lowercase() != name.to_lowercase());
        if free(base) { return base.into(); }
        (2..).map(|at| format!("{base} {at}")).find(|name| free(name)).unwrap_or_default()
    }

    /// El identificador de un perfil nuevo: la hora basta para no repetirlo en un equipo.
    fn new_id(&self) -> String { (0..).map(|more| format!("perfil-{:x}", clock::now() + more)).find(|id| self.profiles.iter().all(|profile| profile.id != *id)).unwrap_or_default() }

    fn add(&mut self, provider: Provider, copy: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.new_id();
        let profile = match self.current().filter(|_| copy) {
            Some(from) => LauncherProfile { id: id.clone(), name: self.free_name(&format!("{} · copia", from.name)), ..from.clone() },
            None => LauncherProfile { id: id.clone(), name: self.free_name(provider_label(provider)), provider, command: if provider == Provider::Antigravity { "antigravity-acp" } else { provider.name() }.into(), args: String::new(), shell: String::new(), launch_mode: LaunchMode::Arg, config_dir: String::new() },
        };
        self.profiles.push(profile);
        self.store(None, cx);
        self.choose(id, window, cx);
        let name = self.name.focus_handle(cx);
        window.focus(&name, cx);
    }

    fn remove(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.len() < 2 { return; }
        self.profiles.retain(|profile| profile.id != id);
        let (first, usual) = (self.profiles[0].id.clone(), self.usual(cx));
        self.store((usual == id).then(|| first.clone()), cx);
        self.choose(first, window, cx);
    }

    /// Quita de la lista un perfil de Trex API. Su conexión sigue en Trex CLI, así que se explica antes.
    fn detach(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(LauncherProfile { id, name, .. }) = self.current().filter(|_| !self.busy && self.profiles.len() > 1).cloned() else { return };
        let ask = Ask::new(format!("¿Quitar «{name}» de los asistentes?")).message("La conexión y su clave se conservarán en Trex CLI. Puedes volver a añadirla después. Pulsa Guardar cambios para conservar este cambio en la lista de asistentes.").confirm("Quitar perfil").cancel("Conservar");
        let sure = over::confirm(ask, Some(at), cx);
        cx.spawn_in(window, async move |page, cx| if sure.await.unwrap_or(false) {
            let _ = page.update_in(cx, |page, window, cx| { page.remove(&id, window, cx); page.told = Some("Perfil quitado de la lista. La conexión se conserva en Trex CLI. Pulsa Guardar cambios para conservar la lista."); });
        }).detach();
    }

    fn heard(&mut self, did: &Did, window: &mut Window, cx: &mut Context<Self>) {
        match did {
            Did::Busy(busy) => { self.busy = *busy; self.draft.update(cx, |draft, cx| draft.busy(busy.then_some("Guardando la conexión…"), cx)); cx.notify(); }
            Did::Cancelled => { self.creating = false; self.arrange(window, cx); cx.notify(); }
            Did::Saved(saved) => {
                self.cli.remember(saved.clone());
                let (known, creating) = (self.profiles.iter().find(|profile| uses(profile, &saved.name)).map(|profile| profile.id.clone()), self.creating);
                let told = if known.is_none() { "Conexión guardada en Trex CLI. Pulsa Guardar cambios para conservarla en tus asistentes." } else if creating { "Conexión seleccionada en tus asistentes." } else { "Conexión guardada en Trex CLI. Se aplicará a las sesiones nuevas." };
                let id = known.unwrap_or_else(|| {
                    // El perfil solo nombra la conexión: la clave no sale de Trex CLI.
                    let profile = LauncherProfile { id: self.new_id(), name: self.free_name(&saved.name), provider: Provider::Trex, command: "trex-agent".into(), args: profile_args(&saved.name), shell: String::new(), launch_mode: LaunchMode::Arg, config_dir: String::new() };
                    let id = profile.id.clone();
                    self.profiles.push(profile);
                    self.store(None, cx);
                    id
                });
                self.choose(id, window, cx);
                self.told = Some(told);
            }
            Did::Removed(name) => {
                self.cli.all.retain(|saved| saved.name != *name);
                let left: Vec<LauncherProfile> = self.profiles.iter().filter(|profile| !uses(profile, name)).cloned().collect();
                if !left.is_empty() && left.len() < self.profiles.len() {
                    let (first, usual) = (left[0].id.clone(), self.usual(cx));
                    self.profiles = left;
                    let usual = if self.profiles.iter().any(|profile| profile.id == usual) { usual } else { first };
                    self.store(Some(usual.clone()), cx);
                    if self.profiles.iter().all(|profile| profile.id != self.selected) { self.choose(usual, window, cx); }
                }
                self.told = Some("Conexión eliminada de Trex CLI. Pulsa Guardar cambios si también se ha quitado de tus asistentes.");
                self.arrange(window, cx);
                cx.notify();
            }
        }
    }

    /// Busca Claude Code y Codex en el equipo.
    fn detect(&mut self, cx: &mut Context<Self>) {
        (self.claude, self.codex) = (None, None);
        for (order, of) in [("detect_claude", (|page| &mut page.claude) as fn(&mut Self) -> &mut Option<Found>), ("detect_codex", |page| &mut page.codex)] {
            let answer = link::run(order, json!({}), cx);
            cx.spawn(async move |page, cx| { let found = answer.await.ok().and_then(Result::ok); let _ = page.update(cx, |page, cx| { *of(page) = Some(found.as_ref().map_or(Found { found: false, version: None }, |found| read_found(found, "found"))); cx.notify(); }); }).detach();
        }
        cx.notify();
    }

    fn look_for_official(&mut self, of: (String, String), cx: &mut Context<Self>) {
        let asked = self.official.asked + 1;
        let answer = link::run("antigravity_runtime", json!({ "command": of.0, "configDir": of.1 }), cx);
        self.official = Official { of: Some(of), asked, busy: self.official.busy, ..Official::default() };
        cx.spawn(async move |page, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = page.update(cx, |page, cx| {
                if page.official.asked != asked { return; }
                match answer { Ok(status) => page.official.status = Some(read_found(&status, "installed")), Err(why) => page.official.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
    }

    fn install_official(&mut self, cx: &mut Context<Self>) {
        if self.official.busy { return; }
        (self.official.busy, self.official.trouble, self.busy) = (true, None, true);
        self.draft.update(cx, |draft, cx| draft.busy(Some("Instalando el componente oficial…"), cx));
        let answer = link::run("antigravity_install", json!({}), cx);
        cx.spawn(async move |page, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = page.update(cx, |page, cx| {
                (page.official.busy, page.busy) = (false, false);
                page.draft.update(cx, |draft, cx| draft.busy(None::<SharedString>, cx));
                match answer { Ok(_) => if let Some(of) = page.official.of.clone() { page.look_for_official(of, cx); }, Err(why) => page.official.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    // --- Lo que se ve ----------------------------------------------------------------------------

    fn card(&self, profile: &LauncherProfile, usual: &str, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let (chosen, id) = (!self.creating && self.current().is_some_and(|current| current.id == profile.id), profile.id.clone());
        let name = if profile.name.trim().is_empty() { "Sin nombre" } else { profile.name.trim() }.to_string();
        let what = if profile.provider == Provider::Trex { format!("{} · {}", trex_profile_name(profile), if self.cli.loading { "Comprobando…" } else if self.cli.ready() { "Trex API" } else { "No disponible" }) } else if profile.command.trim().is_empty() { "Sin comando".into() } else { profile.command.trim().into() };
        let card = press(SharedString::from(format!("perfil-{id}")), name.clone(), look).role(Role::ListItem).aria_selected(chosen).flex_1().min_w_0().gap(u(10.)).px(u(12.)).py(u(10.)).rounded(u(16.)).border_color(if chosen { look.accent_strong.opacity(0.42) } else { look.edge }).bg(if chosen { look.accent_strong.opacity(0.12) } else { look.inset }).text_color(if chosen { look.text } else { look.muted })
            .child(square(emblem(profile.provider), chosen, look))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).child(div().truncate().text_size(u(12.)).line_height(relative(1.4)).font_weight(FontWeight::MEDIUM).child(name)).child(div().truncate().font_family(MONO).text_size(u(11.)).line_height(relative(1.4)).text_color(look.dim).child(what)))
            .when(profile.id == usual, |card| card.child(div().flex_none().self_start().font_family(MONO).text_size(u(11.)).text_color(look.accent_strong).child("por defecto")));
        off(card, self.busy).when(!self.busy, |card| card.hover(move |card| card.border_color(look.strong)).on_click(cx.listener(move |page, _, window, cx| page.choose(id.clone(), window, cx)))).into_any_element()
    }

    fn adder(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let one = |label: &'static str, idle: bool| off(press(SharedString::from(format!("anadir-{label}")), format!("Añadir {label}"), look), idle).h(u(30.)).px(u(12.)).text_size(u(12.)).text_color(look.muted).when(!idle, |button| button.hover(move |button| button.bg(look.hover).text_color(look.text))).child(label);
        let line = || div().w(px(1.)).h(u(30.)).bg(look.border);
        let idle = self.busy || !self.cli.ready();
        let mut row = div().id("anadir-asistente").role(Role::Group).aria_label("Añadir un asistente").flex().items_center().rounded(u(10.)).border_1().border_color(look.border).bg(look.surface).child(div().px(u(12.)).flex().items_center().gap(u(6.)).text_size(u(11.)).text_color(look.dim).child(icon("plus", 16.)).child("Añadir"));
        for (label, provider) in [("Claude", Provider::Claude), ("Codex", Provider::Codex), ("Antigravity", Provider::Antigravity)] { row = row.child(line()).child(one(label, self.busy).when(!self.busy, |button| button.on_click(cx.listener(move |page, _, window, cx| page.add(provider, false, window, cx))))); }
        div().flex().child(row.child(line()).child(one("Trex API", idle).rounded_r(u(9.)).when(!idle, |button| button.on_click(cx.listener(|page, _, window, cx| { (page.creating, page.advanced, page.told) = (true, false, None); page.arrange(window, cx); cx.notify(); })))))
    }

    fn trex(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let cli = &self.cli;
        let state = if cli.loading { "Comprobando Trex CLI…".into() } else if cli.installed { cli.version.as_ref().map_or_else(|| "Trex CLI disponible".into(), |version| format!("Trex CLI disponible · {version}")) } else if cli.trouble.is_some() { "Trex CLI no disponible".into() } else { "Trex CLI no instalado".into() };
        let about = cli.trouble.unwrap_or(if cli.installed { "DeepSeek, MiniMax, OpenRouter, Anthropic o cualquier API compatible." } else { "Trex CLI no está instalado: actívalo en el instalador de trex." });
        let idle = cli.loading || self.busy;
        div().flex().flex_col().gap(u(10.)).p(u(14.)).rounded(u(20.)).border_1().border_color(look.border).bg(look.elevated.blend(look.inset.opacity(0.6)))
            .child(div().flex().items_center().gap(u(10.)).child(square("trex-bone", false, look))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).child(div().flex().flex_wrap().items_center().gap(u(6.)).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child("Trex API").child(div().px(u(6.)).py(px(1.)).rounded_full().border_1().border_color(look.border).text_size(u(11.)).font_weight(FontWeight::NORMAL).text_color(look.dim).child("Opcional")))
                    .child(div().id("estado-trex-cli").role(Role::Status).text_size(u(11.)).text_color(look.muted).child(state)))
                .child(off(action("comprobar-trex", None, "Comprobar", Kind::Ghost, look).text_size(u(11.)), idle).when(!idle, |button| button.on_click(cx.listener(|page, _, _, cx| page.cli.check(|page: &mut Self| &mut page.cli, cx))))))
            .child(div().text_size(u(11.)).line_height(relative(1.7)).text_color(look.dim).child(about)).children(cli.path.clone().map(|path| div().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(path)))
    }

    /// La opción de que sea el que se abre sin elegir.
    fn usual_choice(&self, id: &str, idle: bool, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let (on, id, text) = (self.usual(cx) == id, id.to_string(), "Usar este perfil con Ctrl+T y al iniciar trex");
        let ring = div().flex_none().size(u(15.)).rounded_full().border_1().border_color(if on { look.accent_strong } else { look.dim }).flex().items_center().justify_center().when(on, |ring| ring.child(div().size(u(9.)).rounded_full().bg(look.accent_strong)));
        let row = press("perfil-por-defecto", text, look).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).gap(u(10.)).p(u(12.)).rounded(u(12.)).border_color(look.border).bg(look.elevated).text_size(u(11.)).line_height(relative(1.6)).text_color(look.muted).child(ring).child(text);
        off(row, idle).when(!idle, |row| row.on_click(cx.listener(move |page, _, _, cx| page.draft.update(cx, |draft, cx| draft.set("defaultProfileId", id.clone(), cx)))))
    }

    fn head(&self, mark: &'static str, title: impl Into<SharedString>, tools: Vec<Pressable>, look: Look) -> impl IntoElement {
        div().flex().items_center().justify_between().gap(u(12.)).pb(u(14.)).border_b_1().border_color(look.border).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD)
            .child(div().min_w_0().flex().items_center().gap(u(6.)).child(icon(mark, 16.).text_color(look.accent_strong)).child(div().min_w_0().truncate().child(title.into())))
            .when(!tools.is_empty(), |head| head.child(div().flex_none().flex().gap(u(4.)).p(u(4.)).rounded(u(12.)).border_1().border_color(look.border).bg(look.elevated).children(tools)))
    }

    fn trex_editor(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let profile = self.current().filter(|_| !self.creating).cloned();
        let idle = self.busy || self.profiles.len() < 2;
        let tools = profile.as_ref().map(|_| off(icon_button("quitar-perfil", "trash", "Quitar perfil de los asistentes", 28., look), idle).when(!idle, |button| button.on_click(cx.listener(|page, event: &ClickEvent, window, cx| page.detach(event.position(), window, cx))))).into_iter().collect();
        let own = profile.as_ref().is_some_and(|profile| !profile.config_dir.trim().is_empty());
        let body = match self.form.as_ref() {
            Some((_, form)) => form.clone().into_any_element(),
            None => {
                let (badge, text) = if own { ("Carpeta personalizada", "Usa una carpeta TREX_HOME propia: su conexión se gestiona desde el CLI.") } else if self.cli.loading { ("Comprobando…", "Buscando Trex CLI…") } else { ("No disponible", "Para ver o editar la conexión hace falta Trex CLI.") };
                let facts = profile.as_ref().map(|profile| {
                    let fact = |name: &'static str, value: String| div().flex().gap(u(10.)).text_size(u(11.)).line_height(relative(1.6)).child(div().flex_none().w(u(80.)).text_color(look.dim).child(name)).child(div().flex_1().min_w_0().font_family(MONO).text_color(look.muted).child(value));
                    div().w_full().flex().flex_col().gap(u(10.)).p(u(12.)).rounded(u(12.)).border_1().border_color(look.border).bg(look.elevated).child(fact("Conexión", trex_profile_name(profile))).child(fact("Comando", profile.command.clone())).child(fact("Argumentos", if profile.args.is_empty() { "Sin argumentos".into() } else { profile.args.clone() }))
                });
                div().flex().flex_col().items_start().gap(u(12.)).child(badge_of(badge, look)).child(parts::note(text, look)).children(facts)
                    .when(self.creating, |body| body.child(action("volver-asistentes", None, "Volver a los asistentes", Kind::Ghost, look).on_click(cx.listener(|page, _, window, cx| { page.creating = false; page.arrange(window, cx); cx.notify(); })))).into_any_element()
            }
        };
        let title = profile.as_ref().map_or("Añadir Trex API".to_string(), |profile| profile.name.clone());
        editor(look).child(self.head("trex-bone", title, tools, look)).child(body).children(profile.map(|profile| self.usual_choice(&profile.id, self.busy || !self.cli.ready(), look, cx)))
    }

    fn official(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let Official { status, trouble, busy, .. } = &self.official;
        let there = status.as_ref().is_some_and(|status| status.found);
        let badge = match status { _ if *busy => "Descargando…".into(), Some(Found { found: true, version }) => version.as_ref().map_or_else(|| "Disponible".into(), |version| format!("Disponible · {version}")), Some(_) => "Componente pendiente".into(), None if trouble.is_some() => "No se pudo comprobar".into(), None => "Comprobando…".into() };
        let idle = *busy || status.is_none();
        div().flex().flex_col().items_start().gap(u(12.)).child(badge_of(badge, look))
            .child(parts::note("Antigravity usa el servidor oficial de Google para el chat. Conecta tu cuenta al abrir una conversación. Tu instalación de «agy» sigue disponible desde una terminal normal.", look))
            .when(!there, |all| all.child(off(action("instalar-antigravity", None, if *busy { "Descargando y verificando…" } else { "Instalar componente oficial" }, Kind::Plain, look), idle).when(!idle, |button| button.on_click(cx.listener(|page, _, _, cx| page.install_official(cx))))))
            .children(trouble.clone().map(|why| parts::trouble("antigravity-fallo", why, look)))
    }

    fn installed(&self, profile: &LauncherProfile, look: Look, cx: &mut Context<Self>) -> Div {
        let standard = profile.command.trim() == profile.provider.name();
        let info = if profile.provider == Provider::Codex { &self.codex } else { &self.claude };
        let missing = standard && info.as_ref().is_some_and(|info| !info.found);
        let text = match info { _ if !standard => "Comando personalizado".into(), None => "Comprobando instalación…".into(), Some(Found { found: true, version }) => version.as_ref().map_or_else(|| "Disponible".into(), |version| format!("Disponible · {version}")), Some(_) => "No detectado".to_string() };
        div().flex().flex_col().gap(u(8.)).child(div().flex().items_center().gap(u(8.)).text_size(u(11.)).text_color(look.muted)
            .child(div().flex_none().size(u(6.)).rounded_full().bg(if missing { look.warn_tint.solid } else { look.ok_tint.solid })).child(div().id("estado-instalacion").role(Role::Status).flex_1().min_w_0().child(text))
            .when(standard, |row| row.child(off(action("comprobar-instalacion", None, "Comprobar", Kind::Ghost, look).text_size(u(11.)), info.is_none()).when(info.is_some(), |button| button.on_click(cx.listener(|page, _, _, cx| page.detect(cx)))))))
            .when(missing, |all| all.child(parts::note("Instala el CLI o indica su ruta.", look)))
    }

    fn starts(&self, profile: &LauncherProfile, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let known: [(&str, &str); 3] = if profile.provider == Provider::Claude { [("", "Sesión nueva"), ("--continue", "Continuar la última conversación"), ("--resume", "Elegir una conversación anterior")] } else { [("", "Sesión nueva"), ("resume --last", "Continuar la última conversación"), ("resume", "Elegir una conversación anterior")] };
        let now = if self.custom.as_ref() != Some(&profile.id) && known.iter().any(|(args, _)| *args == profile.args) { profile.args.clone() } else { "custom".into() };
        let (page, id) = (cx.entity(), profile.id.clone());
        let choices = known.into_iter().chain([("custom", "Argumentos personalizados")]).map(|(value, label)| Choice::new(value, label)).collect();
        select("como-empezar", "Cómo empezar", choices, &now, 0., look, move |args, window, cx| page.update(cx, |page, cx| {
            if args == "custom" { (page.custom, page.advanced) = (Some(id.clone()), true); let field = page.args.focus_handle(cx); window.focus(&field, cx); } else { page.custom = None; page.patch(|profile| profile.args = args.to_string(), cx); }
            cx.notify();
        }))
    }

    fn details(&self, profile: &LauncherProfile, look: Look, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let google = profile.provider == Provider::Antigravity;
        let page = cx.entity();
        let mut shells = vec![Choice::new("", "Usar el shell de trex")];
        if !profile.shell.is_empty() && self.shells.iter().all(|(id, ..)| *id != profile.shell) { shells.push(Choice::new(profile.shell.clone(), format!("{} (actual)", profile.shell))); }
        shells.extend(self.shells.iter().map(|(id, label, there)| { let choice = Choice::new(id.clone(), label.clone()).off(!there); if *there { choice } else { choice.detail("No disponible") } }));
        let shell = { let page = page.clone(); select("shell-perfil", "Shell del perfil", shells, &profile.shell, 0., look, move |shell, _, cx| page.update(cx, |page, cx| page.patch(|profile| profile.shell = shell.to_string(), cx))) };
        let ways = vec![Choice::new("arg", "Directo"), Choice::new("inject", "Compatible").detail("Escribir el comando en la terminal")];
        let way = select("metodo-inicio", "Método de inicio", ways, if profile.launch_mode == LaunchMode::Inject { "inject" } else { "arg" }, 0., look, move |way, _, cx| page.update(cx, |page, cx| page.patch(|profile| profile.launch_mode = if way == "inject" { LaunchMode::Inject } else { LaunchMode::Arg }, cx)));
        let separate = match profile.provider { Provider::Antigravity => "GEMINI_HOME, para otra cuenta de Google", Provider::Codex => "CODEX_HOME, para separar cuentas", _ => "CLAUDE_CONFIG_DIR, para separar cuentas" };
        div().flex().flex_col().gap(u(20.)).pt(u(20.)).px(u(4.)).pb(u(4.))
            .child(labelled("Argumentos", "", input(&self.args, "Argumentos", true, google && !profile.args.trim().is_empty(), look, window, cx), look))
            .child(labelled("Carpeta de configuración (opcional)", separate, input(&self.folder, "Carpeta de configuración (opcional)", true, false, look, window, cx), look))
            // Antigravity no pasa por un shell ni por una terminal.
            .when(!google, |all| all.child(labelled("Shell del perfil", "", shell, look)).child(labelled("Método de inicio", "", way, look)))
    }

    fn editor(&self, profile: &LauncherProfile, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (google, only, id) = (profile.provider == Provider::Antigravity, self.profiles.len() < 2, profile.id.clone());
        let provider = profile.provider;
        let tools = vec![icon_button("duplicar-perfil", "copy", "Duplicar perfil", 28., look).on_click(cx.listener(move |page, _, window, cx| page.add(provider, true, window, cx))),
            off(icon_button("eliminar-perfil", "trash", "Eliminar perfil", 28., look), only).when(!only, |button| button.on_click(cx.listener(move |page, _, window, cx| page.remove(&id, window, cx))))];
        let shown = self.advanced;
        editor(look).child(self.head(emblem(provider), provider_label(provider), tools, look)).when(google, |all| all.child(self.official(look, cx)))
            .child(labelled("Nombre del perfil", "", input(&self.name, "Nombre del perfil", false, profile.name.trim().is_empty(), look, window, cx), look))
            .child(labelled("Comando", if google { "antigravity-acp, o la ruta del servidor oficial" } else { "nombre, ruta o alias de tu shell" }, input(&self.command, "Comando", true, profile.command.trim().is_empty(), look, window, cx), look))
            .when(!google, |all| all.child(self.installed(profile, look, cx)).child(labelled("Cómo empezar", "", self.starts(profile, look, cx), look)))
            .child(self.usual_choice(&profile.id, false, look, cx))
            .child(div().pt(u(12.)).border_t_1().border_color(look.edge).child(div().flex().child(press("opciones-avanzadas", "Opciones avanzadas del perfil", look).aria_expanded(shown).ml(u(-8.)).min_h(u(32.)).px(u(8.)).gap(u(6.)).rounded(u(12.)).text_size(u(11.)).text_color(look.muted).hover(move |head| head.text_color(look.text)).child(chevron(shown, 13., look.dim)).child("Opciones avanzadas del perfil").on_click(cx.listener(|page, _, _, cx| { page.advanced = !page.advanced; cx.notify(); }))))
                .when(shown, |all| all.child(self.details(profile, look, window, cx))))
    }
}

fn read_found(value: &Value, name: &str) -> Found { Found { found: value[name] == true, version: value["version"].as_str().map(String::from) } }

/// El icono de un asistente sobre su cuadrado.
fn square(mark: &'static str, chosen: bool, look: Look) -> Div { div().flex_none().size(u(32.)).flex().items_center().justify_center().rounded(u(10.)).bg(if chosen { look.surface } else { look.inset }).text_color(if chosen { look.text } else { look.muted }).child(icon(mark, 16.)) }

fn badge_of(text: impl Into<SharedString>, look: Look) -> Div { div().px(u(8.)).py(u(4.)).rounded_full().border_1().border_color(look.warn_tint.edge).bg(look.warn_tint.back).text_size(u(11.)).text_color(look.warn).child(text.into()) }

fn editor(look: Look) -> Div { div().min_w_0().flex().flex_col().gap(u(16.)).p(u(16.)).rounded(u(20.)).border_1().border_color(look.edge).bg(look.fill) }

impl Render for Profiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        // La respuesta de Trex CLI llega sin ventana: el formulario se monta al pintar lo que cambió.
        if self.form.is_none() && self.cli.ready() && (self.creating || self.current().is_some_and(|profile| profile.provider == Provider::Trex && profile.config_dir.trim().is_empty())) || self.form.is_some() && !self.cli.ready() { self.arrange(window, cx); }
        let usual = self.usual(cx);
        let cards = self.profiles.iter().map(|profile| self.card(profile, &usual, look, cx)).collect();
        let current = self.current().cloned();
        let editor = match &current {
            Some(profile) if !self.creating && profile.provider != Provider::Trex => Some(self.editor(profile, look, window, cx)),
            None if !self.creating => None,
            _ => Some(self.trex_editor(look, cx)),
        };
        div().min_w_0().flex().flex_col().gap(u(16.)).child(div().id("perfiles").role(Role::List).aria_label("Perfiles de asistentes").child(parts::cards(cards, 210., 8., parts::room(840., window)))).child(self.adder(look, cx)).child(self.trex(look, cx))
            .children(self.told.map(|text| notice("perfiles-aviso", text, look.ok, look.ok_tint))).children(editor)
    }
}
