//! Las versiones nuevas: de Claude Code y Codex, que se actualizan solos con su orden; de Antigravity, cuyo componente baja Trex; y del
//! propio Trex, que se descarga de su página. De `src/hooks/useCliUpdates.ts`, `useAgentUpdates.ts` y `src/cliUpdates.ts`. Se mira poco
//! después de abrir, cada pocas horas y al volver a la ventana tras un rato. Se enseñan en el pie de la barra lateral y en «Acerca de trex».
use std::cmp::Ordering;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::popover::Popover;
use gpui_kit::*;
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use trex_engine::Provider;

use crate::clock::now;
use crate::look::{icon, Look, MONO};
use crate::memo::Memo;
use crate::ui::{floating, press, scratch, tip, tip_closed, u, Opener};
use crate::{link, nav, over, shell};

const FIRST: Duration = Duration::from_secs(15);
/// El servidor aún no contestaba.
const AGAIN: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// Al volver a la ventana, si hace más que esto.
const STALE: u64 = 60 * 60 * 1000;
/// Las que la persona dejó para otro momento, en lo que recuerda la ventana.
const LATER: &str = "actualizaciones-no";

/// Un asistente que trae su propia orden para actualizarse.
pub struct Cli { pub kind: Kind, pub name: &'static str, pub mark: &'static str, detect: &'static str }

pub const CLIS: [Cli; 2] = [Cli { kind: Kind::Claude, name: "Claude Code", mark: "asterisk", detect: "detect_claude" }, Cli { kind: Kind::Codex, name: "Codex", mark: "code", detect: "detect_codex" }];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind { Claude, Codex, Antigravity, Trex }

impl Kind {
    /// Su nombre en las respuestas del servidor y en lo que se recuerda.
    pub fn id(self) -> &'static str { match self { Self::Claude => "claude", Self::Codex => "codex", Self::Antigravity => "antigravity", Self::Trex => "trex" } }
}

/// El componente de Antigravity: la versión que trae este Trex, si está puesta y cuál había antes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Antigravity { current: String, installed: bool, previous: Option<String> }

/// Algo que se puede actualizar.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice { pub kind: Kind, pub name: &'static str, mark: &'static str, pub installed: Option<String>, pub latest: String, pub updating: bool, pub error: Option<String> }

impl Notice {
    /// Trex no se sustituye a sí mismo: se abre su descarga.
    fn action(&self) -> &'static str { if self.kind == Kind::Trex { "Descargar" } else { "Actualizar" } }
}

#[derive(Default)]
pub struct Updates {
    /// Lo que dice el servidor de cada uno de [`CLIS`].
    infos: [Option<Value>; 2],
    /// Las últimas versiones publicadas, por [`Kind::id`].
    latest: Map<String, Value>,
    antigravity: Antigravity,
    updating: Vec<Kind>,
    errors: Vec<(Kind, String)>,
    pub checking: bool,
    /// Cuándo se miraron.
    pub at: Option<u64>,
}

struct Shared(Entity<Updates>);
impl Global for Shared {}

/// Empieza a mirar. Lo llama la ventana al abrirse.
pub fn install(window: &mut Window, cx: &mut App) -> Entity<Updates> {
    let updates = cx.new(|_| Updates::default());
    cx.set_global(Shared(updates.clone()));
    updates.update(cx, |_, cx| {
        cx.observe_window_activation(window, |updates: &mut Updates, window, cx| {
            if window.is_window_active() && updates.at.is_some_and(|at| now().saturating_sub(at) > STALE) { updates.check(cx); }
        }).detach();
        cx.spawn(async move |updates, cx| {
            let mut wait = FIRST;
            loop {
                cx.background_executor().timer(wait).await;
                let Ok(known) = updates.update(cx, |updates, cx| { updates.check(cx); updates.at.is_some() }) else { return };
                wait = if known { EVERY } else { AGAIN };
            }
        }).detach();
    });
    updates
}

pub fn of(cx: &App) -> Option<Entity<Updates>> { cx.try_global::<Shared>().map(|shared| shared.0.clone()) }

/// La primera versión `x.y.z` que hay en un texto como `codex-cli 0.163.0`.
pub fn version(text: &str) -> Option<String> { Regex::new(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?").ok()?.find(text).map(|found| found.as_str().into()) }

/// Si la publicada es posterior a la instalada. Una versión final es posterior a sus preliminares.
fn newer(latest: &str, installed: &str) -> bool {
    let split = |version: &str| {
        let (core, early) = version.split_once('-').unwrap_or((version, ""));
        (core.split('.').map(|part| part.parse().unwrap_or(0)).collect::<Vec<u64>>(), early.to_string())
    };
    let ((a, early), (b, before)) = (split(latest), split(installed));
    a.cmp(&b).then_with(|| match (early.is_empty(), before.is_empty()) { (true, false) => Ordering::Greater, (false, true) => Ordering::Less, _ => early.cmp(&before) }) == Ordering::Greater
}

/// Lo que se cuenta cuando no se pudo. Windows no deja cambiar un programa que está en uso.
fn failed(name: &str, why: &str) -> String {
    let busy = Regex::new(r"(?i)in use|being used|os error 32|EBUSY|EPERM|acceso denegado|access is denied").is_ok_and(|busy| busy.is_match(why));
    if busy { return format!("No se pudo actualizar {name} porque está en uso. Cierra sus sesiones y vuelve a intentarlo."); }
    let lines: Vec<&str> = why.lines().collect();
    format!("No se pudo actualizar {name}: {}", lines[lines.len().saturating_sub(3)..].join(" "))
}

/// La página de descarga. La dirección se arma aquí: nunca se abre una que venga de la red.
fn page(version: &str) -> String { format!("https://github.com/Y0RD1N/Trex/releases/tag/v{version}") }

impl Updates {
    pub fn info(&self, at: usize) -> Option<&Value> { self.infos[at].as_ref() }
    pub fn installed(&self, at: usize) -> Option<String> { version(self.infos[at].as_ref()?["version"].as_str()?) }
    /// La última publicada, si se pudo saber.
    pub fn published(&self, kind: Kind) -> Option<String> { version(self.latest.get(kind.id())?.as_str()?) }
    pub fn is_updating(&self, kind: Kind) -> bool { self.updating.contains(&kind) }
    /// La que se puede poner en lugar de la que hay.
    pub fn next(&self, at: usize) -> Option<String> { let installed = self.installed(at)?; self.published(CLIS[at].kind).filter(|latest| newer(latest, &installed)) }

    /// Lo que se ofrece, sin lo que se dejó para otro momento. `bundled` es que con Trex va también Trex CLI.
    fn notices(&self, later: &Value, bundled: bool) -> Vec<Notice> {
        let notice = |kind: Kind, name, mark, installed, latest: String| (self.is_updating(kind) || later[kind.id()] != latest.as_str())
            .then(|| Notice { kind, name, mark, installed, latest, updating: self.is_updating(kind), error: self.errors.iter().find(|(failed, _)| *failed == kind).map(|(_, why)| why.clone()) });
        let mut all: Vec<Notice> = CLIS.iter().enumerate().filter_map(|(at, cli)| notice(cli.kind, cli.name, cli.mark, self.installed(at), self.next(at)?)).collect();
        // Solo si ya se usaba Antigravity: a quien nunca lo instaló no se le avisa.
        let antigravity = &self.antigravity;
        if antigravity.previous.is_some() && (!antigravity.installed || self.is_updating(Kind::Antigravity)) { all.extend(notice(Kind::Antigravity, "Antigravity", "antigravity", antigravity.previous.clone(), antigravity.current.clone())); }
        let mine = env!("CARGO_PKG_VERSION");
        if let Some(latest) = self.published(Kind::Trex).filter(|latest| newer(latest, mine)) { all.extend(notice(Kind::Trex, if bundled { "trex y Trex CLI" } else { "trex" }, "starburst", Some(mine.into()), latest)); }
        all
    }

    /// Mira qué hay instalado de uno.
    fn detect(&self, at: usize, cx: &mut Context<Self>) -> Task<()> {
        let info = link::run(CLIS[at].detect, json!({}), cx);
        cx.spawn(async move |updates, cx| if let Ok(Ok(info)) = info.await { let _ = updates.update(cx, |updates, cx| { updates.infos[at] = Some(info); cx.notify(); }); })
    }

    fn detect_antigravity(&self, cx: &mut Context<Self>) -> Task<()> {
        let status = link::run("antigravity_update_status", json!({}), cx);
        cx.spawn(async move |updates, cx| if let Ok(Ok(status)) = status.await { let _ = updates.update(cx, |updates, cx| { updates.antigravity = serde_json::from_value(status).unwrap_or_default(); cx.notify(); }); })
    }

    /// Mira qué hay instalado, que también cambia fuera de Trex, y qué se ha publicado.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        if self.checking { return; }
        self.checking = true;
        let latest = link::run("cli_latest", json!({}), cx);
        let installed = [self.detect(0, cx), self.detect(1, cx), self.detect_antigravity(cx)];
        cx.spawn(async move |updates, cx| {
            let latest = latest.await;
            for detected in installed { detected.await; }
            let _ = updates.update(cx, |updates, cx| {
                updates.checking = false;
                // Sin red, o con un servidor que no sabe mirarlo, se queda lo que ya se sabía.
                if let Ok(Ok(Value::Object(latest))) = latest { updates.at = Some(now()); updates.latest.extend(latest.into_iter().filter(|(_, version)| version.is_string())); }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Lo actualiza, o abre su descarga.
    pub fn run(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.is_updating(kind) { return; }
        let (name, order, done) = match kind {
            Kind::Trex => {
                let Some(latest) = self.published(kind) else { return };
                cx.open_url(&page(&latest));
                return over::say(format!("Se abrió la página de trex {latest}. Descarga el instalador y ejecútalo con trex cerrado."), cx);
            }
            Kind::Antigravity => ("Antigravity", link::run("antigravity_install", json!({}), cx), format!("Antigravity se actualizó a la {}. Las sesiones nuevas ya la usan.", self.antigravity.current)),
            Kind::Claude | Kind::Codex => {
                let at = usize::from(kind == Kind::Codex);
                let name = CLIS[at].name;
                let Some(path) = self.infos[at].as_ref().and_then(|info| info["path"].as_str()) else { return over::say(format!("No se encontró {name} en este equipo."), cx) };
                let target = self.published(kind).map(|latest| format!(" a la {latest}")).unwrap_or_default();
                (name, link::run("update_cli", json!({ "path": path }), cx), format!("{name} se actualizó{target}. Las sesiones nuevas ya la usan; las abiertas siguen con la anterior hasta reiniciarlas."))
            }
        };
        self.updating.push(kind);
        self.errors.retain(|(failed, _)| *failed != kind);
        cx.spawn(async move |updates, cx| {
            let answer = order.await.unwrap_or_else(|_| Err("se perdió la conexión.".into()));
            let Ok(detected) = updates.update(cx, |updates, cx| match kind { Kind::Claude => updates.detect(0, cx), Kind::Codex => updates.detect(1, cx), _ => updates.detect_antigravity(cx) }) else { return };
            detected.await;
            let _ = updates.update(cx, |updates, cx| {
                updates.updating.retain(|one| *one != kind);
                let said = match answer { Ok(_) => { shell::detect(cx); done } Err(why) => { updates.errors.push((kind, why.clone())); failed(name, &why) } };
                over::say(said, cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// «Ahora no»: de esa versión no se vuelve a avisar.
    fn later(&mut self, notice: &Notice, cx: &mut Context<Self>) {
        let mut later = Memo::get(LATER, cx).filter(Value::is_object).unwrap_or_else(|| json!({}));
        later[notice.kind.id()] = notice.latest.clone().into();
        Memo::set(LATER, later, cx);
        cx.notify();
    }
}

/// Lo que hay que ofrecer ahora mismo.
pub fn pending(cx: &App) -> Vec<Notice> {
    let Some(updates) = of(cx) else { return Vec::new() };
    let bundled = nav::home(cx).is_some_and(|home| home.assistants.is_some() && home.has(Provider::Trex));
    updates.read(cx).notices(&Memo::get(LATER, cx).unwrap_or_default(), bundled)
}

/// El botón del pie de la barra lateral con cuántas hay, y su lista. Sin ninguna no se ve.
pub fn button(look: Look, cx: &App) -> Option<impl IntoElement> {
    let all = pending(cx);
    let first = all.first()?;
    let (help, label) = if all.len() == 1 { (format!("Actualización: {}", first.name), format!("Hay una actualización: {}", first.name)) } else { (format!("{} actualizaciones", all.len()), format!("Hay {} actualizaciones", all.len())) };
    let trigger = tip_closed(press("actualizaciones", label, look), help, false).h(u(32.)).px(u(8.)).gap(u(4.)).rounded(u(12.)).text_color(look.accent_strong).hover(move |button| button.bg(look.hover))
        .child(icon("download", 18.)).child(div().font_family(MONO).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(all.len().to_string()));
    Some(Popover::new("lista-actualizaciones").anchor(Anchor::BottomLeft).appearance(false).trigger(Opener::new(trigger, look)).content(move |_, window, cx| {
        let cards: Vec<_> = pending(cx).into_iter().map(|notice| card(notice, look, window, cx)).collect();
        floating(look).id("actualizaciones-abiertas").role(Role::Dialog).aria_label("Actualizaciones").w(u(280.)).gap(u(8.)).p(u(10.))
            .child(div().px(u(4.)).font_family(MONO).text_size(u(11.)).text_color(look.dim).child(if cards.is_empty() { "Todo al día" } else { "Actualizaciones" })).children(cards)
    }))
}

fn card(notice: Notice, look: Look, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let (id, wrong) = (notice.kind.id(), notice.error.is_some());
    let state = if notice.updating { "Actualizando…".into() } else if wrong { "No se pudo actualizar".into() } else { format!("{} → {}", notice.installed.as_deref().unwrap_or("?"), notice.latest) };
    let (kind, updating, action) = (notice.kind, notice.updating, if wrong { "Reintentar" } else { notice.action() });
    let run = press(SharedString::from(format!("actualizar-{id}")), format!("{action} {} a la {}", notice.name, notice.latest), look).justify_center().min_w(u(64.)).h(u(24.)).px(u(8.)).rounded(u(8.)).bg(look.text).text_color(look.app).text_size(u(11.)).font_weight(FontWeight::MEDIUM)
        .map(|button| if updating { button.opacity(0.85).cursor_default().child(scratch("actualizando", 12., look.app, window, cx)) } else {
            button.hover(|button| button.opacity(0.88)).child(action).on_click(move |_, _, cx| if let Some(updates) = of(cx) { updates.update(cx, |updates, cx| updates.run(kind, cx)); })
        });
    let card = div().id(SharedString::from(format!("actualizacion-{id}"))).role(Role::Group).aria_label(notice.name).flex().items_start().gap(u(8.)).py(u(8.)).pl(u(10.)).pr(u(8.)).rounded(u(12.)).border_1()
        .map(|card| if wrong { card.border_color(look.warn_tint.edge).bg(look.warn_tint.back) } else { card.border_color(look.border).bg(look.surface) })
        .child(div().flex_none().pt(u(2.)).text_color(look.muted).child(icon(notice.mark, 14.)))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(u(6.))
            .child(div().flex().items_center().justify_between().gap(u(8.)).min_h(u(18.)).child(div().min_w_0().truncate().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(notice.name))
                .when(!updating, |head| head.child(tip(press(SharedString::from(format!("ahora-no-{id}")), format!("No actualizar {} ahora", notice.name), look), "Ahora no").justify_center().size(u(24.)).mt(u(-3.)).mr(u(-4.)).rounded(u(8.)).text_color(look.dim)
                    .hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("close", 12.)).on_click({ let notice = notice.clone(); move |_, _, cx| if let Some(updates) = of(cx) { updates.update(cx, |updates, cx| updates.later(&notice, cx)); } }))))
            .child(div().flex().items_center().justify_between().gap(u(8.)).child(div().min_w_0().truncate().text_size(u(11.)).text_color(if wrong { look.warn } else { look.muted }).child(state)).child(run)));
    match notice.error { Some(why) => card.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(why.clone()).build(window, cx)), None => card }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn only_a_later_version_is_offered() {
        assert_eq!(["codex-cli 0.163.0", "2.1.358 (Claude Code)", "v1.0.0-beta.2", "nada"].map(version), [Some("0.163.0".into()), Some("2.1.358".into()), Some("1.0.0-beta.2".into()), None]);
        for (latest, installed, is) in [("2.1.10", "2.1.9", true), ("2.1.9", "2.1.10", false), ("1.0.0", "1.0.0", false), ("1.0.0", "1.0.0-beta", true), ("1.0.0-beta", "1.0.0", false), ("1.10.0", "1.9.9", true)] { assert_eq!(newer(latest, installed), is, "{latest} y {installed}"); }
    }

    #[test]
    fn a_program_in_use_is_explained() {
        assert!(failed("Codex", "EBUSY: resource busy").contains("está en uso"));
        assert_eq!(failed("Codex", "uno\ndos\ntres\ncuatro"), "No se pudo actualizar Codex: dos tres cuatro");
    }

    #[test]
    fn what_was_left_for_later_comes_back_with_the_next_version() {
        let latest = |codex: &str, trex: &str| json!({ "codex": codex, "trex": trex }).as_object().unwrap().clone();
        let mut updates = Updates { infos: [None, Some(json!({ "version": "codex-cli 0.170.0" }))], latest: latest("0.171.0", "v999.0.0"), ..Default::default() };
        let offered = |updates: &Updates, later: Value| updates.notices(&later, true).iter().map(|notice| (notice.kind, notice.name, notice.action(), notice.latest.clone())).collect::<Vec<_>>();
        let (codex, trex) = ((Kind::Codex, "Codex", "Actualizar", "0.171.0".to_string()), (Kind::Trex, "trex y Trex CLI", "Descargar", "999.0.0".to_string()));
        assert_eq!(offered(&updates, Value::Null), [codex.clone(), trex.clone()]);
        assert_eq!(offered(&updates, json!({ "codex": "0.171.0" })), [trex]);
        updates.latest = latest("0.172.0", "v0.0.1");
        assert_eq!(offered(&updates, json!({ "codex": "0.171.0" })), [(Kind::Codex, "Codex", "Actualizar", "0.172.0".into())]);
    }

    #[test]
    fn antigravity_is_offered_only_to_who_had_it() {
        let with = |previous: Option<&str>, installed| Updates { antigravity: Antigravity { current: "2.1.0".into(), installed, previous: previous.map(String::from) }, ..Default::default() }.notices(&Value::Null, false).len();
        assert_eq!((with(None, false), with(Some("2.0.0"), false), with(Some("2.0.0"), true)), (0, 1, 0));
    }
}
