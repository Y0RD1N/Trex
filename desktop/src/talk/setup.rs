//! «Planificar e implementar»: quién planea y quién hace, o un equipo con su principal y sus subagentes. Al guardar se abre su
//! chat, o el chat del que se partió pasa a ser suyo. De `src/components/AgentWorkflowDialog.tsx` y `AgentTeamDialog.tsx`.
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::format::format_tokens;
use trex_engine::chats::{Plan, TeamSeat};
use trex_engine::launch::profiles::target_reason;
use trex_engine::team::model::{TeamBudget, TeamRole, MAX_TEAM_WORKERS};
use trex_engine::team::usage::account_quota;
use trex_engine::text::head;
use trex_engine::Provider;

use super::stage::{chooser, either, fields, Catalogs, Change, Choose, Now, Stage, Target};
use super::team::{MEMBER_LIMITS, QUOTA_WARNING, TEAM_LIMITS};
use crate::accounts::{self, Ledger};
use crate::home::{agent_name, emblem, Home};
use crate::link::ask;
use crate::look::{icon, Look};
use crate::nav;
use crate::over::{self, Sheet};
use crate::shelf::is_general;
use crate::ui::{button, chevron, field, icon_button, off, press, scratch, tip, u, Choice, Kind, BASE};

const WIDTH: f32 = 760.;
/// Con menos ancho, los campos van de dos en dos.
const NARROW: f32 = 640.;
/// Una lectura de la cuota más reciente que esto no se repite.
const RECENT: u64 = 2 * 60_000;

const ROLES: [TeamRole; 6] = [TeamRole::Implementation, TeamRole::Review, TeamRole::Fix, TeamRole::Research, TeamRole::Validation, TeamRole::Custom];

/// Un miembro del equipo que se prepara.
struct Member { id: String, role: TeamRole, writes: bool, name: Entity<InputState>, words: Entity<TextareaState>, open: bool, stage: Stage, _typed: Subscription }

/// De quién es una tarjeta.
#[derive(Clone, PartialEq)]
enum Who { Planner, Executor, Member(String) }

impl Who {
    fn key(&self) -> &str { match self { Who::Planner => "planifica", Who::Executor => "implementa", Who::Member(id) => id } }
}

pub struct Setup {
    home: Entity<Home>,
    project: String,
    /// El chat que se convierte, si se parte de uno.
    chat: Option<String>,
    catalogs: Entity<Catalogs>,
    ledger: Entity<Ledger>,
    team: bool,
    planner: Stage,
    executor: Stage,
    master: Member,
    workers: Vec<Member>,
    next: usize,
    budget: TeamBudget,
    saving: Option<Task<()>>,
    error: Option<SharedString>,
    first: FocusHandle,
}

/// Prepara un chat de varios agentes en un proyecto.
pub fn open(project: &str, window: &mut Window, cx: &mut App) { show(project, None, window, cx); }

/// Convierte un chat en uno de varios agentes, que lo sigue donde estaba.
pub fn from_chat(chat: &str, window: &mut Window, cx: &mut App) {
    let Some(project) = nav::home(cx).and_then(|home| home.chat(chat)).map(|open| open.tab.project_id.clone()) else { return };
    show(&project, Some(chat), window, cx);
}

fn show(project: &str, chat: Option<&str>, window: &mut Window, cx: &mut App) {
    let Some(home) = nav::whole(cx) else { return };
    // General no tiene carpeta que repartir.
    if is_general(project) || !home.read(cx).projects.iter().any(|known| known.id == project) { return; }
    let view = cx.new(|cx| Setup::new(home, project, chat, window, cx));
    let first = view.read(cx).first.clone();
    over::open(Sheet::titled("Planificar e implementar", WIDTH), view, Some(first), cx);
}

impl Setup {
    fn new(home: Entity<Home>, project: &str, chat: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kept = home.read(cx).chat(chat.unwrap_or_default()).and_then(|open| Some((open.tab.launch.as_ref()?.profile_id.clone()?, open.tab.chat_model.clone(), open.tab.chat_effort.clone())));
        let stage = |wants| match &kept { Some((profile, model, effort)) => Stage::keeping(wants, profile, model.as_deref(), effort.as_deref()), None => Stage::new(wants) };
        let (catalogs, ledger) = (cx.new(|_| Catalogs::new(project)), accounts::ledger(&home, cx));
        cx.observe(&catalogs, |_, _, cx| cx.notify()).detach();
        cx.observe(&ledger, |_, _, cx| cx.notify()).detach();
        let mut setup = Self {
            project: project.into(), chat: chat.map(Into::into), catalogs, ledger, team: false, planner: Stage::new(Provider::Claude), executor: stage(Provider::Codex),
            master: Self::member("principal", TeamRole::Coordinator, stage(Provider::Claude), window, cx),
            workers: [("worker-1", TeamRole::Implementation, Provider::Trex), ("worker-2", TeamRole::Review, Provider::Claude), ("worker-3", TeamRole::Fix, Provider::Codex)].map(|(id, role, wants)| Self::member(id, role, Stage::new(wants), window, cx)).into(),
            next: 4, budget: TeamBudget::default(), saving: None, error: None, first: cx.focus_handle().tab_stop(true), home,
        };
        setup.load(cx);
        setup
    }

    fn member(id: &str, role: TeamRole, stage: Stage, window: &mut Window, cx: &mut Context<Self>) -> Member {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Nombre").default_value(role.name()).validate(|text, _| text.chars().count() <= 80));
        let words = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).default_value(role.description()));
        let typed = cx.subscribe(&name, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); });
        Member { id: id.into(), role, writes: role.writes(), name, words, open: false, stage, _typed: typed }
    }

    fn usual<'a>(&self, cx: &'a App) -> &'a str { &self.home.read(cx).settings_of(&self.project).default_profile_id }

    /// Las cuentas y por qué no valen. Antigravity aún no puede estar en un equipo ni planificar sin tocar nada.
    fn targets(&self, who: &Who, cx: &App) -> Vec<Target> {
        let home = self.home.read(cx);
        home.agents_of(&self.project).map(|profile| Target { reason: match (who, profile.provider) {
            (Who::Member(_), Provider::Antigravity) => Some("Antigravity aún no está habilitado para equipos con funciones de solo lectura."),
            (Who::Planner, Provider::Antigravity) => Some("Planificación de solo lectura pendiente de validación"),
            _ => target_reason(profile, None, home.settings_of(&self.project)),
        }, profile: profile.clone() }).collect()
    }

    fn members(&self) -> impl Iterator<Item = &Member> { std::iter::once(&self.master).chain(&self.workers) }

    fn of(&self, who: &Who) -> Option<&Member> { let Who::Member(id) = who else { return None }; self.members().find(|member| member.id == *id) }

    fn stage(&self, who: &Who) -> Option<&Stage> { match who { Who::Planner => Some(&self.planner), Who::Executor => Some(&self.executor), _ => self.of(who).map(|member| &member.stage) } }

    fn cast(&self) -> Vec<Who> { if self.team { self.members().map(|member| Who::Member(member.id.clone())).collect() } else { vec![Who::Planner, Who::Executor] } }

    fn edit(&mut self, who: &Who, change: impl FnOnce(&mut Member)) { let Who::Member(id) = who else { return }; if let Some(member) = std::iter::once(&mut self.master).chain(&mut self.workers).find(|member| member.id == *id) { change(member); } }

    fn now(&self, who: &Who, targets: &[Target], cx: &App) -> Option<Now> {
        let (role, writes) = match self.of(who) { Some(member) => (Some(member.role), member.writes), None => (None, *who == Who::Executor) };
        self.stage(who)?.now(targets, self.usual(cx), self.catalogs.read(cx), role, writes)
    }

    /// Los modelos y la cuota de las cuentas que hay a la vista.
    fn load(&mut self, cx: &mut Context<Self>) {
        let cast = self.cast();
        let mut profiles: Vec<_> = cast.iter().filter_map(|who| Some(self.stage(who)?.target(&self.targets(who, cx), self.usual(cx))?.profile.clone())).collect();
        profiles.sort_by(|a, b| a.id.cmp(&b.id));
        profiles.dedup_by(|a, b| a.id == b.id);
        self.catalogs.update(cx, |catalogs, cx| for profile in &profiles { catalogs.want(&profile.id, cx); });
        if self.team { self.ledger.update(cx, |ledger, cx| ledger.read(profiles, RECENT, cx)); }
        cx.notify();
    }

    fn set(&mut self, who: &Who, profile: &str, model: &str, change: Change, cx: &mut Context<Self>) {
        if let Change::Mode(mode) = &change { let writes = mode.as_deref() != Some("plan"); self.edit(who, |member| member.writes = writes); }
        match who { Who::Planner => self.planner.set(profile, model, change), Who::Executor => self.executor.set(profile, model, change), _ => self.edit(who, |member| member.stage.set(profile, model, change)) }
        self.load(cx);
    }

    /// Otra función trae sus permisos y sus instrucciones.
    fn role(&mut self, id: &str, profile: &str, role: TeamRole, window: &mut Window, cx: &mut Context<Self>) {
        let mut words = None;
        self.edit(&Who::Member(id.into()), |member| { member.stage.set(profile, "", Change::Mode(None)); (member.role, member.writes) = (role, role.writes()); words = Some(member.words.clone()); });
        if let Some(words) = words { words.update(cx, |words, cx| words.set_value(role.description(), window, cx)); }
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let member = Self::member(&format!("worker-{}", self.next), TeamRole::Research, Stage::new(Provider::Claude), window, cx);
        self.next += 1;
        self.workers.push(member);
        self.load(cx);
    }

    fn shift(&mut self, at: usize, to: usize, cx: &mut Context<Self>) { if at.max(to) < self.workers.len() { self.workers.swap(at, to); cx.notify(); } }

    /// Lo que se guardaría, si ya está todo elegido.
    fn plan(&self, cx: &App) -> Option<Plan> {
        let seat = |who: Who| { let targets = self.targets(&who, cx); self.now(&who, &targets, cx).filter(Now::ready).map(|now| now.seat()) };
        if !self.team { return Some(Plan::Room { planner: seat(Who::Planner)?, executor: seat(Who::Executor)? }); }
        let member = |member: &Member| {
            let name = member.name.read(cx).value().trim().to_string();
            Some(TeamSeat { id: member.id.clone(), role: member.role, instructions: head(member.words.read(cx).value().trim(), 2000).into(), seat: seat(Who::Member(member.id.clone()))?, name: Some(name).filter(|name| !name.is_empty())? })
        };
        let workers: Vec<TeamSeat> = self.workers.iter().map(member).collect::<Option<_>>()?;
        if workers.is_empty() { return None; }
        Some(Plan::Team { master: member(&self.master)?, workers, budget: if self.budget == TeamBudget::default() { Value::Null } else { json!(self.budget) } })
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.plan(cx).filter(|_| self.saving.is_none()) else { return };
        let answer = ask("chat.plan", json!({ "project": self.project, "chat": self.chat, "plan": plan }), cx);
        self.error = None;
        self.saving = Some(cx.spawn_in(window, async move |setup, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = setup.update_in(cx, |setup, window, cx| {
                setup.saving = None;
                match answer { Ok(id) => { let id = id.as_str().unwrap_or_default().to_string(); over::then(window, cx, move |_, cx| nav::expect(id, cx)); } Err(why) => setup.error = Some(why.into()) }
                cx.notify();
            });
        }));
        cx.notify();
    }

    // --- Cómo se ve ---------------------------------------------------------------------------------

    /// La cuenta de un agente. La primera de la ventana recibe el teclado al abrirla.
    fn account(&self, who: &Who, whose: &str, targets: &[Target], now: Option<&Now>, look: Look, choose: &Choose) -> AnyElement {
        let choices = if now.is_none() { vec![Choice::new("", "Sin perfiles compatibles")] } else {
            targets.iter().map(|Target { profile, reason }| Choice::new(profile.id.clone(), profile.name.clone()).detail(reason.unwrap_or(agent_name(profile.provider))).mark(emblem(profile.provider)).off(reason.is_some())).collect()
        };
        let choose = choose.clone();
        chooser(format!("cuenta-{}", who.key()), format!("Asistente · {whose}"), choices, now.map_or("", |now| &now.profile.id), now.is_none() || self.saving.is_some(), (*who == Who::Planner).then_some(&self.first), look,
            move |id, window, cx| choose(Change::Profile(id.into()), window, cx))
    }

    fn choose(&self, who: &Who, now: Option<&Now>, cx: &Context<Self>) -> Choose {
        let (me, who, seen) = (cx.entity(), who.clone(), now.map(|now| (now.profile.id.clone(), now.model.clone())).unwrap_or_default());
        Rc::new(move |change, _, cx| me.update(cx, |setup, cx| setup.set(&who, &seen.0, &seen.1, change, cx)))
    }

    #[allow(clippy::too_many_arguments)]
    fn fields(&self, who: &Who, whose: &str, now: Option<&Now>, narrow: bool, choose: &Choose, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let now = now?;
        let (catalogs, profile) = (self.catalogs.clone(), now.profile.id.clone());
        Some(fields(who.key(), whose, now, self.saving.is_some(), narrow, choose, move |_, cx| catalogs.update(cx, |catalogs, cx| catalogs.read(&profile, cx)), look, window, cx))
    }

    /// Una de las dos etapas.
    fn step(&self, who: Who, narrow: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (name, mark) = if who == Who::Planner { ("Planificación", "map") } else { ("Implementación", "wrench") };
        let targets = self.targets(&who, cx);
        let now = self.now(&who, &targets, cx);
        let choose = self.choose(&who, now.as_ref(), cx);
        let head = div().flex().flex_wrap().items_center().gap(u(8.))
            .child(div().flex_none().size(u(28.)).flex().items_center().justify_center().rounded(u(12.)).bg(look.inset).text_color(look.muted).child(icon(mark, 16.)))
            .child(div().flex_1().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(name))
            .child(div().map(|slot| if narrow { slot.w_full() } else { slot.w(u(230.)) }).child(self.account(&who, name, &targets, now.as_ref(), look, &choose)));
        card(name, look).child(head).children(self.fields(&who, name, now.as_ref(), narrow, &choose, look, window, cx))
    }

    fn participant(&self, at: Option<usize>, narrow: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let member = at.map_or(&self.master, |at| &self.workers[at]);
        let (who, busy) = (Who::Member(member.id.clone()), self.saving.is_some());
        let name = member.name.read(cx).value().to_string();
        let whose = if at.is_none() { "Principal".to_string() } else { name.clone() };
        let targets = self.targets(&who, cx);
        let now = self.now(&who, &targets, cx);
        let choose = self.choose(&who, now.as_ref(), cx);
        let id = member.id.clone();
        let named = field(&member.name, format!("Nombre · {}", at.map_or("principal".into(), |at| format!("subagente {}", at + 1))), look, window, cx).h(u(34.)).flex_1().min_w(u(120.)).font_weight(FontWeight::MEDIUM);
        let role = at.map(|_| {
            let (me, id, profile) = (cx.entity(), id.clone(), now.as_ref().map(|now| now.profile.id.clone()).unwrap_or_default());
            let choices = ROLES.iter().map(|role| Choice::new(json!(role).as_str().unwrap_or_default().to_string(), role.name()).detail(role.description())).collect();
            chooser(format!("funcion-{id}"), format!("Función · {whose}"), choices, json!(member.role).as_str().unwrap_or_default(), busy, None, look, move |role, window, cx| {
                if let Ok(role) = serde_json::from_value(json!(role.as_ref())) { me.update(cx, |setup, cx| setup.role(&id, &profile, role, window, cx)); }
            })
        });
        let account = self.account(&who, &whose, &targets, now.as_ref(), look, &choose);
        let controls = at.map(|at| {
            let act = |mark: &'static str, verb: &str, idle: bool, run: fn(&mut Self, usize, &mut Context<Self>), cx: &mut Context<Self>| off(icon_button(SharedString::from(format!("{mark}-{id}")), mark, format!("{verb} {name}"), 28., look), idle).when(!idle, |button| button.on_click(cx.listener(move |setup, _, _, cx| run(setup, at, cx))));
            div().flex_none().flex().items_center().gap(u(2.))
                .child(act("arrow-up", "Subir", busy || at == 0, |setup, at, cx| setup.shift(at, at - 1, cx), cx))
                .child(act("arrow-down", "Bajar", busy || at + 1 == self.workers.len(), |setup, at, cx| setup.shift(at, at + 1, cx), cx))
                .child(act("close", "Quitar", busy, |setup, at, cx| { setup.workers.remove(at); setup.load(cx); }, cx))
        });
        let tag = at.is_none().then(|| div().flex_none().px(u(8.)).py(u(2.)).rounded_full().bg(look.inset).text_size(u(11.)).text_color(look.muted).child("Principal"));
        // En estrecho, el nombre va con los controles y debajo la función con la cuenta.
        let head = if narrow {
            div().flex().flex_col().gap(u(8.)).child(div().flex().items_center().gap(u(8.)).child(named).children(tag).children(controls))
                .child(div().flex().gap(u(8.)).children(role.map(|role| div().flex_1().min_w_0().child(role))).child(div().flex_1().min_w_0().child(account)))
        } else { div().flex().items_center().gap(u(8.)).child(named).children(tag).children(role.map(|role| div().w(u(170.)).child(role))).child(div().w(u(230.)).child(account)).children(controls) };
        let label = if at.is_none() { "Responsabilidad" } else { "Instrucciones" };
        let foot = div().flex().items_center().gap(u(12.)).min_h(u(24.))
            .child(press(SharedString::from(format!("instrucciones-{id}")), format!("{label} · {whose}"), look).aria_expanded(member.open).gap(u(4.)).rounded(u(8.)).text_size(u(11.)).text_color(look.muted).hover(move |link| link.text_color(look.text)).child(label).child(chevron(member.open, 12., look.muted))
                .on_click({ let who = who.clone(); cx.listener(move |setup, _, _, cx| { setup.edit(&who, |member| member.open = !member.open); cx.notify(); }) }))
            .children(now.as_ref().and_then(|now| now.suggested.clone()).map(|text| { let text = format!("Sugerido para esta función: {text}"); tip(press(SharedString::from(format!("sugerido-{id}")), text.clone(), look), text).role(Role::Note).cursor_default().gap(u(4.)).text_size(u(11.)).text_color(look.ok).child(icon("spark", 12.)).child("Sugerido") }));
        let here = member.words.focus_handle(cx).contains_focused(window, cx);
        let words = member.open.then(|| div().px(u(10.)).py(u(7.)).rounded(u(12.)).border_1().border_color(if here { look.accent_strong } else { look.border }).bg(look.surface)
            .child(Textarea::new(&member.words).appearance(false).bordered(false).p_0().text_size(u(12.)).aria_label(if at.is_none() { "Responsabilidad del principal" } else { "Instrucciones de la función" })));
        card(SharedString::from(if at.is_none() { "Agente principal".to_string() } else { format!("Subagente · {name}") }), look).child(head).children(self.fields(&who, &whose, now.as_ref(), narrow, &choose, look, window, cx)).child(foot).children(words)
    }

    fn limits(&self, narrow: bool, look: Look, cx: &Context<Self>) -> Div {
        let label = |limit: Option<u64>, whose: &str, none: &str| limit.map_or_else(|| none.to_string(), |limit| format!("{} tokens {whose}", format_tokens(limit)));
        let one = |id: &str, name: &str, offered: &[Option<u64>], whose: &str, none: &str, value: Option<u64>, set: fn(&mut TeamBudget, Option<u64>)| {
            let (me, text) = (cx.entity(), |limit: Option<u64>| limit.map(|limit| limit.to_string()).unwrap_or_default());
            let choices = offered.iter().map(|limit| Choice::new(text(*limit), label(*limit, whose, none))).collect();
            div().map(|slot| if narrow { slot.flex_1().min_w(u(140.)) } else { slot.w(u(180.)) }).child(chooser(id.into(), name.into(), choices, &text(value), self.saving.is_some(), None, look, move |value, _, cx| me.update(cx, |setup, cx| { set(&mut setup.budget, value.parse().ok()); cx.notify(); })))
        };
        let why = "Cuenta los tokens nuevos (sin lecturas de caché). Al agotarse, la siguiente delegación no empieza y el equipo se pausa para que decidas si lo amplías.";
        div().flex().flex_wrap().items_center().gap(u(8.)).pt(u(4.))
            .child(tip(press("limite-de-tokens", format!("Límite de tokens. {why}"), look), why).role(Role::Note).cursor_default().map(|text| if narrow { text.w_full() } else { text.flex_1() }).gap(u(6.)).text_size(u(12.)).text_color(look.muted).child(icon("gauge", 14.).text_color(look.dim)).child("Límite de tokens"))
            .child(one("limite-equipo", "Presupuesto del equipo", &TEAM_LIMITS, "por equipo", "Sin límite", self.budget.team_tokens, |budget, value| budget.team_tokens = value))
            .child(one("limite-agente", "Presupuesto por agente", &MEMBER_LIMITS, "por agente", "Sin límite por agente", self.budget.member_tokens, |budget, value| budget.member_tokens = value))
    }

    /// Quién comparte cada cuenta y cuánto le queda.
    fn usage(&self, look: Look, cx: &App) -> Vec<AnyElement> {
        let mut shared: Vec<(trex_engine::config::LauncherProfile, usize)> = Vec::new();
        for member in self.members() {
            let targets = self.targets(&Who::Member(member.id.clone()), cx);
            let Some(target) = member.stage.target(&targets, self.usual(cx)) else { continue };
            match shared.iter_mut().find(|(profile, _)| profile.id == target.profile.id) { Some((_, count)) => *count += 1, None => shared.push((target.profile.clone(), 1)) }
        }
        let ledger = self.ledger.read(cx);
        let mut warnings = Vec::new();
        let rows: Vec<Div> = shared.iter().map(|(profile, count)| {
            let reading = ledger.of(profile);
            let quota = account_quota(&profile.id, &profile.name, reading.usage.as_ref());
            if let Some(quota) = quota.as_ref().filter(|quota| quota.peak >= QUOTA_WARNING) { warnings.push(format!("{} ya usó el {} % de su cuota; puede agotarse durante el trabajo.", profile.name, quota.peak.round())); }
            if *count >= 3 { warnings.push(format!("{count} agentes comparten {}: consumen la misma cuota.", profile.name)); }
            let part = |window: Option<f64>| window.map_or("—".to_string(), |percent| format!("{} %", percent.round()));
            let left = if reading.loading && quota.is_none() { "Leyendo uso…".into() } else { format!("5 h {} · Semana {}", part(quota.as_ref().and_then(|quota| Some(quota.five_hour?.percent))), part(quota.as_ref().and_then(|quota| Some(quota.week?.percent)))) };
            div().flex().flex_wrap().items_center().gap_x(u(8.)).gap_y(u(2.)).text_size(u(11.)).text_color(look.dim).child(icon(emblem(profile.provider), 14.).text_color(look.muted)).child(div().font_weight(FontWeight::MEDIUM).text_color(look.text).child(profile.name.clone()))
                .child(if *count == 1 { "1 agente".to_string() } else { format!("{count} agentes") }).child(left)
        }).collect();
        let mut all = Vec::new();
        if !rows.is_empty() { all.push(div().id("uso-de-las-cuentas-del-equipo").role(Role::Group).aria_label("Uso de las cuentas").flex().flex_col().gap(u(4.)).children(rows).into_any_element()); }
        if !warnings.is_empty() { all.push(div().id("avisos-del-equipo").role(Role::Status).flex().flex_col().gap(u(2.)).text_size(u(11.)).text_color(look.warn).children(warnings.into_iter().map(|text| div().flex().items_center().gap(u(5.)).child(icon("alert", 12.).flex_none()).child(div().min_w_0().child(text)))).into_any_element()); }
        all
    }
}

fn card(label: impl Into<SharedString>, look: Look) -> Stateful<Div> {
    let label = label.into();
    div().id(label.clone()).role(Role::Group).aria_label(label).flex_none().flex().flex_col().gap(u(12.)).p(u(14.)).rounded(u(18.)).border_1().border_color(look.edge).bg(look.fill)
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (busy, narrow) = (self.saving.is_some(), window.viewport_size().width / window.rem_size() * BASE < NARROW);
        let (name, path) = self.home.read(cx).projects.iter().find(|project| project.id == self.project).map(|project| (project.name.clone(), project.path.clone())).unwrap_or_default();
        let me = cx.entity();
        let kind = div().flex().child(either("tipo-de-flujo".into(), "Tipo de flujo".into(), [("Dos agentes", None), ("Equipo", None)], self.team, busy, 96., look, window, cx, move |team, _, cx| me.update(cx, |setup, cx| { (setup.team, setup.error) = (team, None); setup.load(cx); })));
        let note = |text: &'static str| div().text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child(text);
        let trouble = |id: &'static str, text: SharedString| div().id(id).role(Role::Alert).px(u(12.)).py(u(8.)).rounded(u(16.)).border_1().border_color(look.danger_tint.edge).bg(look.danger_tint.back).text_size(u(11.)).line_height(relative(1.5)).text_color(look.danger).child(text);
        let mut parts = vec![kind.into_any_element()];
        if self.chat.is_some() { parts.push(note(if self.team { "Para continuar el chat, conserva su cuenta en el equipo." } else { "Para continuar, uno de los agentes debe usar la cuenta del chat." }).into_any_element()); }
        if self.team {
            parts.push(self.participant(None, narrow, look, window, cx).into_any_element());
            let full = busy || self.workers.len() >= MAX_TEAM_WORKERS;
            parts.push(div().flex().items_center().justify_between().pt(u(4.)).child(div().text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).child("Subagentes"))
                .child(off(button("anadir-subagente", "Añadir", Kind::Ghost, look), full).h(u(30.)).when(!full, |button| button.on_click(cx.listener(|setup, _, window, cx| setup.add(window, cx)))).child(icon("plus", 14.)).flex_row_reverse()).into_any_element());
            parts.push(div().flex().flex_col().gap(u(10.)).children((0..self.workers.len()).map(|at| self.participant(Some(at), narrow, look, window, cx)).collect::<Vec<_>>()).into_any_element());
            parts.push(self.limits(narrow, look, cx).into_any_element());
            parts.extend(self.usage(look, cx));
        } else {
            parts.push(div().flex().flex_col().gap(u(4.)).child(self.step(Who::Planner, narrow, look, window, cx)).child(div().h(u(18.)).flex().items_center().justify_center().text_color(look.dim).child(icon("arrow-down", 14.)))
                .child(self.step(Who::Executor, narrow, look, window, cx)).into_any_element());
        }
        if !self.targets(&Who::Executor, cx).iter().any(|target| target.reason.is_none()) { parts.push(trouble("sin-perfiles", "Añade en Ajustes un perfil compatible con el chat, sin opciones de reanudación ni modos especiales.".into()).into_any_element()); }
        parts.extend(self.error.clone().map(|why| trouble("no-se-guardo", why).into_any_element()));
        let ready = !busy && self.plan(cx).is_some();
        let count = if self.team { format!(" · {} agentes", self.workers.len() + 1) } else { String::new() };
        let project = tip(press("proyecto-del-flujo", format!("Proyecto: {name}{count}. {path}"), look), path).role(Role::Note).tab_stop(false).cursor_default().flex_1().min_w_0().gap(u(6.)).text_size(u(11.)).text_color(look.dim).child(icon("folder", 14.)).child(div().min_w_0().truncate().child(format!("{name}{count}")));
        let act = |button: crate::ui::Pressable| button.h(u(34.)).px(u(14.)).text_size(u(13.));
        div().min_h_0().w_full().flex().flex_col()
            .child(div().id("contenido-del-flujo").min_h_0().overflow_y_scroll().flex().flex_col().gap(u(12.)).map(|page| if narrow { page.px(u(16.)).pt(u(12.)).pb(u(16.)) } else { page.px(u(20.)).pt(u(16.)).pb(u(20.)) }).children(parts))
            .child(div().flex_none().flex().items_center().gap(u(8.)).px(u(20.)).py(u(12.)).border_t_1().border_color(look.border).bg(look.surface).rounded_b(u(21.)).child(project)
                .child(off(act(button("cancelar-flujo", "Cancelar", Kind::Ghost, look)), busy).when(!busy, |button| button.on_click(|_, _, cx| over::close(cx))))
                .child(off(act(button("guardar-flujo", if busy { "Guardando…" } else { "Guardar y abrir chat" }, Kind::Primary, look)), !ready).flex_row_reverse().child(if busy { scratch("guardando-flujo", 14., look.app, window, cx).into_any_element() } else { icon("arrow-right", 15.).into_any_element() })
                    .when(ready, |button| button.on_click(cx.listener(|setup, _, window, cx| setup.save(window, cx))))))
    }
}
