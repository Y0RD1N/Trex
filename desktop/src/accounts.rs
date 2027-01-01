//! El uso del plan de cada cuenta, compartido por toda la ventana. Leerlo arranca el asistente de esa cuenta un momento, así que lo
//! último que se supo se guarda y se ve al instante, y una lectura en curso nunca se repite. De `src/accountUsageStore.ts`.
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use trex_engine::chat::plan_usage::{current_percent, extra_label, PlanUsage, PlanWindow};
use trex_engine::config::LauncherProfile;
use trex_engine::Provider;

use crate::clock::now;
use crate::home::Home;
use crate::link;
use crate::look::Look;
use crate::memo::Memo;
use crate::nav;
use crate::theme::Rgb;

mod panel;
mod summary;
pub use summary::Summary;

const STORE: &str = "trex.account-usage";
/// Cuánto vale lo guardado de otro día.
const KEEP: u64 = 14 * 24 * 3_600_000;
/// Cuántos asistentes se arrancan a la vez: juntos se estorban.
const AT_ONCE: usize = 3;
/// Al abrir la vista, lo que tenga más de esto se vuelve a leer.
const FRESH: u64 = 2 * 60_000;
/// Lo que se ve como antiguo.
pub const STALE: u64 = 15 * 60_000;
/// Cada cuánto se pone al día sin que nadie lo pida, con la ventana a la vista.
const UPKEEP: Duration = Duration::from_secs(600);
const FIRST: Duration = Duration::from_secs(8);

/// Lo que se sabe de una cuenta.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    /// El último dato bueno, que puede ser de antes de abrir la ventana, y de cuándo es.
    pub usage: Option<PlanUsage>,
    pub at: Option<u64>,
    pub loading: bool,
    /// Por qué falló la última lectura. Lo anterior sigue valiendo.
    pub error: Option<SharedString>,
    /// Cuándo acabó el último intento, bien o mal.
    checked: u64,
}

impl Reading {
    pub fn stale(&self, now: u64) -> bool { self.loading || self.at.is_some_and(|at| now.saturating_sub(at) > STALE) }

    /// La ventana que antes se agota.
    pub fn peak(&self, now: u64) -> Option<&PlanWindow> {
        self.usage.as_ref()?.windows.iter().reduce(|top, window| if current_percent(window, now) > current_percent(top, now) { window } else { top })
    }

    fn limits(&self) -> bool { self.usage.as_ref().is_some_and(|usage| !usage.windows.is_empty() || extra_label(usage.extra.as_ref()).is_some() || usage.reset_credits > 0.) }
}

/// Lo que contesta el servidor a `account_usage`.
#[derive(Deserialize)]
struct Answer { usage: Option<PlanUsage>, at: Option<u64>, error: Option<String> }

/// Las cuentas con el mismo programa, argumentos y carpeta son la misma cuenta.
fn key(profile: &LauncherProfile) -> String {
    let all = [profile.provider.name(), &profile.command, &profile.args, &profile.config_dir, &profile.shell].join("\0");
    format!("{}:{:x}", profile.provider.name(), all.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)))
}

/// Lo nuevo manda; las ventanas que no trae, como un límite por modelo, se conservan.
fn merge(before: Option<PlanUsage>, live: PlanUsage) -> PlanUsage {
    let Some(before) = before else { return live };
    let kept: Vec<PlanWindow> = before.windows.into_iter().filter(|window| !live.windows.iter().any(|new| new.id == window.id)).collect();
    PlanUsage { plan: live.plan.or(before.plan), windows: live.windows.into_iter().chain(kept).collect(), extra: live.extra.or(before.extra), reset_credits: if live.reset_credits > 0. { live.reset_credits } else { before.reset_credits } }
}

fn remembered(saved: Option<Value>, now: u64) -> HashMap<String, Reading> {
    let Some(Value::Object(saved)) = saved else { return HashMap::new() };
    saved.into_iter().filter_map(|(key, value)| {
        let at = value["at"].as_u64().filter(|at| now.saturating_sub(*at) < KEEP)?;
        Some((key, Reading { usage: serde_json::from_value(value["usage"].clone()).ok()?, at: Some(at), ..Reading::default() }))
    }).collect()
}

pub struct Ledger { home: Entity<Home>, all: HashMap<String, Reading>, waiting: VecDeque<LauncherProfile>, running: usize, live: HashMap<String, PlanUsage> }

/// Las lecturas de esta ventana. Se crean la primera vez que alguien las mira.
struct Kept(Entity<Ledger>);
impl Global for Kept {}

pub fn ledger(home: &Entity<Home>, cx: &mut App) -> Entity<Ledger> {
    if let Some(kept) = cx.try_global::<Kept>() { return kept.0.clone(); }
    let all = remembered(Memo::get(STORE, cx), now());
    let ledger = cx.new(|cx: &mut Context<Ledger>| {
        // En las pruebas no: arrancaría los asistentes de verdad del equipo.
        if !cfg!(feature = "pruebas") {
            cx.spawn(async move |ledger, cx| {
                let mut wait = FIRST;
                loop {
                    cx.background_executor().timer(std::mem::replace(&mut wait, UPKEEP)).await;
                    if ledger.update(cx, |ledger: &mut Ledger, cx| if cx.active_window().is_some() { ledger.look(UPKEEP.as_millis() as u64, true, cx); }).is_err() { return; }
                }
            }).detach();
        }
        Ledger { home: home.clone(), all, waiting: VecDeque::new(), running: 0, live: HashMap::new() }
    });
    cx.set_global(Kept(ledger.clone()));
    ledger
}

impl Ledger {
    pub fn of(&self, profile: &LauncherProfile) -> Reading { self.all.get(&key(profile)).cloned().unwrap_or_default() }

    /// Lee todas las cuentas que tengan más de `age`. En segundo plano no se toca Antigravity: leerlo abre una sesión.
    pub fn look(&mut self, age: u64, quiet: bool, cx: &mut Context<Self>) {
        let profiles = self.home.read(cx).settings.profiles.clone();
        self.read(profiles.into_iter().filter(|profile| !quiet || profile.provider != Provider::Antigravity).collect(), age, cx);
    }

    /// Lee estas cuentas, salvo las que ya se están leyendo o se leyeron hace menos de `age`.
    pub fn read(&mut self, profiles: Vec<LauncherProfile>, age: u64, cx: &mut Context<Self>) {
        let now = now();
        for profile in profiles.into_iter().filter(|profile| profile.provider != Provider::Trex) {
            let reading = self.all.entry(key(&profile)).or_default();
            let checked = reading.checked.max(reading.at.unwrap_or_default());
            if reading.loading || age > 0 && checked > 0 && now.saturating_sub(checked) < age { continue; }
            reading.loading = true;
            self.waiting.push_back(profile);
        }
        self.next(cx);
        cx.notify();
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        while self.running < AT_ONCE {
            let Some(profile) = self.waiting.pop_front() else { return };
            self.running += 1;
            let answer = link::run("account_usage", json!({ "profile": profile.id }), cx);
            cx.spawn(async move |ledger, cx| {
                let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into())).and_then(|answer| serde_json::from_value(answer).map_err(|error| error.to_string()));
                let _ = ledger.update(cx, |ledger, cx| { ledger.running -= 1; ledger.take(&profile, answer, now(), cx); ledger.next(cx); });
            }).detach();
        }
    }

    fn take(&mut self, profile: &LauncherProfile, answer: Result<Answer, String>, now: u64, cx: &mut Context<Self>) {
        let reading = self.all.entry(key(profile)).or_default();
        (reading.loading, reading.checked) = (false, now);
        match answer {
            // El servidor puede acordarse de una lectura buena aunque esta haya fallado.
            Ok(Answer { usage, at, error }) => {
                if error.is_none() || usage.is_some() && at > reading.at { (reading.usage, reading.at) = (usage, at.or(Some(now))); }
                reading.error = error.map(Into::into);
            }
            Err(why) => reading.error = Some(why.into()),
        }
        self.save(cx);
        cx.notify();
    }

    /// El uso que acaba de contar un chat abierto vale como una lectura.
    pub fn hear(&mut self, profile: &LauncherProfile, usage: &PlanUsage, cx: &mut Context<Self>) {
        let key = key(profile);
        if self.live.get(&key) == Some(usage) { return; }
        self.live.insert(key.clone(), usage.clone());
        let (now, reading) = (now(), self.all.entry(key).or_default());
        reading.usage = Some(merge(reading.usage.take(), usage.clone()));
        (reading.at, reading.checked, reading.error) = (Some(now), now, None);
        self.save(cx);
        cx.notify();
    }

    fn save(&self, cx: &mut App) {
        let all: Map<String, Value> = self.all.iter().filter_map(|(key, reading)| Some((key.clone(), json!({ "usage": reading.usage, "at": reading.at? })))).collect();
        Memo::set(STORE, Value::Object(all), cx);
    }
}

/// La cuenta que antes se agota de todas, para decirlo sin abrir nada.
pub struct Peak { pub name: String, pub window: PlanWindow, pub percent: f64 }

pub fn peak(home: &Home, ledger: &Ledger, now: u64) -> Option<Peak> {
    home.settings.profiles.iter().filter_map(|profile| { let window = ledger.of(profile).peak(now)?.clone(); Some(Peak { name: profile.name.clone(), percent: current_percent(&window, now), window }) }).reduce(|best, peak| if peak.percent > best.percent { peak } else { best })
}

/// Enseña el uso de las cuentas: en la barra derecha del chat que se ve o, si no hay ninguno, en una ventana.
pub fn show(cx: &mut App) {
    let Some(home) = nav::whole(cx) else { return };
    match nav::current(cx).filter(|id| home.read(cx).chat(id).is_some_and(|chat| !chat.is_terminal())) { Some(chat) => cx.set_global(Wanted(chat)), None => panel::open(home, cx) }
}

/// En qué chat se quiere ver el uso de las cuentas: su barra derecha abre la pestaña.
pub struct Wanted(pub String);
impl Global for Wanted {}

// --- Lo que comparten la barra y la ventana --------------------------------------------------------

/// Una cuenta con lo que se sabe de ella y su color.
struct Account { profile: LauncherProfile, reading: Reading, hue: Hsla }

/// Las que tienen límites, o puede que los tengan, y las que no.
struct Accounts { limited: Vec<Account>, quiet: Vec<Account>, loading: bool, newest: u64 }

/// El tono de cada cuenta es el de su asistente; la segunda del mismo, un paso más allá.
fn hue(provider: Provider, at: usize, look: Look) -> Hsla {
    let pick = |usual: u32, night: u32, day: u32| rgb(match (at % 2, look.dark) { (0, _) => usual, (_, true) => night, _ => day }).into();
    match provider { Provider::Claude => pick(0xd06e4c, 0xe39878, 0xa9502f), Provider::Codex => pick(0x3987e5, 0x78aef0, 0x2563b8), Provider::Antigravity => pick(0x199e70, 0x4cc296, 0x10734f), Provider::Trex => look.accent }
}

/// `share` de un color sobre otro.
fn blend(with: Hsla, share: f64, base: Hsla) -> Hsla { Rgb::from(base).mix(Rgb::from(with), share).into() }

fn accounts(home: &Home, ledger: &Ledger, look: Look) -> Accounts {
    let mut seen: HashMap<Provider, usize> = HashMap::new();
    let all: Vec<Account> = home.settings.profiles.iter().map(|profile| { let at = seen.entry(profile.provider).or_default(); let hue = hue(profile.provider, *at, look); *at += 1; Account { profile: profile.clone(), reading: ledger.of(profile), hue } }).collect();
    let (loading, newest) = (all.iter().any(|account| account.reading.loading), all.iter().filter_map(|account| account.reading.at).max().unwrap_or_default());
    let (limited, quiet) = all.into_iter().partition(|Account { profile, reading, .. }| profile.provider != Provider::Trex && (reading.limits() || reading.at.is_none() || reading.error.is_some() && reading.usage.is_none()));
    Accounts { limited, quiet, loading, newest }
}

/// «hace 5 min».
pub fn ago(at: u64, now: u64) -> String {
    match now.saturating_sub(at) / 60_000 {
        0 => "ahora mismo".into(),
        minutes @ 1..=59 => format!("hace {minutes} min"),
        minutes @ 60..=1439 => format!("hace {} h", minutes / 60),
        minutes => match minutes / 1440 { 1 => "hace 1 día".into(), days => format!("hace {days} días") },
    }
}

/// Lo corto y lo largo de por qué una cuenta no enseña límites.
fn quiet_note(provider: Provider) -> (&'static str, &'static str) {
    match provider {
        Provider::Trex => ("uso en cada chat", "Los tokens y el coste se ven en «Uso y contexto» de cada chat; el saldo de la API se consulta en tu proveedor."),
        Provider::Antigravity => ("sin cuotas", "Antigravity no informó cuotas disponibles para esta cuenta."),
        _ => ("sin límites", "Esta cuenta no tiene límites de plan (por ejemplo, usa una clave de API)."),
    }
}

fn credits(count: f64) -> String { format!("{count} {}", if count == 1. { "reinicio gratis" } else { "reinicios gratis" }) }

/// Vuelve a pintar una vista cada medio minuto: los «hace 3 min» no se quedan quietos.
fn ticking<T: 'static>(cx: &mut Context<T>) -> Task<()> {
    cx.spawn(async move |view, cx| loop {
        cx.background_executor().timer(Duration::from_secs(30)).await;
        if view.update(cx, |_, cx| cx.notify()).is_err() { return; }
    })
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn profile(id: &str, provider: &str, folder: &str) -> LauncherProfile { serde_json::from_value(json!({ "id": id, "name": id, "provider": provider, "command": provider, "configDir": folder })).unwrap() }
    fn usage(windows: &[(&str, f64)]) -> PlanUsage { PlanUsage { plan: None, windows: windows.iter().map(|(id, percent)| serde_json::from_value(json!({ "id": id, "label": id, "percent": percent, "resetsAt": null, "severity": "normal", "headline": false })).unwrap()).collect(), extra: None, reset_credits: 0. } }

    #[test]
    fn two_profiles_of_one_account_share_their_reading() {
        let one = profile("a", "claude", "");
        assert_eq!(key(&one), key(&LauncherProfile { id: "b".into(), name: "Otro".into(), ..one.clone() }));
        assert_ne!(key(&one), key(&profile("a", "claude", "/otra")));
        assert_ne!(key(&one), key(&profile("a", "codex", "")));
    }

    #[test]
    fn what_a_chat_tells_keeps_the_limits_it_does_not_mention() {
        let before = PlanUsage { plan: Some("Max".into()), reset_credits: 2., ..usage(&[("semana", 10.), ("modelo", 80.)]) };
        let all = merge(Some(before), usage(&[("semana", 12.)]));
        assert_eq!((all.plan.as_deref(), all.reset_credits), (Some("Max"), 2.));
        assert_eq!(all.windows.iter().map(|window| (window.id.as_str(), window.percent)).collect::<Vec<_>>(), [("semana", 12.), ("modelo", 80.)]);
    }

    #[test]
    fn what_was_saved_is_forgotten_in_two_weeks() {
        let saved = json!({ "nuevo": { "usage": usage(&[("a", 3.)]), "at": KEEP }, "viejo": { "usage": null, "at": 1 }, "roto": { "usage": 7, "at": KEEP }, "sin fecha": {} });
        let all = remembered(Some(saved), KEEP + 5);
        assert_eq!(all.keys().collect::<Vec<_>>(), ["nuevo"]);
        assert!(remembered(Some(json!([1])), 1).is_empty() && remembered(None, 1).is_empty());
    }

    #[test]
    fn times_are_said_short() { assert_eq!([0, 59_999, 60_000, 3_600_000, 86_400_000, 3 * 86_400_000].map(|past| ago(10, 10 + past)), ["ahora mismo", "ahora mismo", "hace 1 min", "hace 1 h", "hace 1 día", "hace 3 días"]); }

    #[gpui_kit::test]
    fn a_failure_keeps_the_last_good_reading(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(link::Link::nowhere()));
        let home = cx.new(|_| { let mut home = Home::default(); home.settings.profiles = vec![profile("a", "claude", ""), profile("t", "trex", "")]; home });
        let ledger = cx.update(|cx| ledger(&home, cx));
        let one = profile("a", "claude", "");
        let good = usage(&[("semana", 40.), ("sesión", 70.)]);
        ledger.update(cx, |ledger, cx| {
            ledger.look(0, false, cx);
            assert!(ledger.of(&one).loading && !ledger.of(&profile("t", "trex", "")).loading);
            ledger.take(&one, Ok(Answer { usage: Some(good.clone()), at: Some(50), error: None }), 60, cx);
            ledger.take(&one, Ok(Answer { usage: Some(usage(&[])), at: Some(50), error: Some("no".into()) }), 70, cx);
            let reading = ledger.of(&one);
            assert_eq!((reading.usage.as_ref(), reading.at, reading.error.as_deref()), (Some(&good), Some(50), Some("no")));
            assert_eq!(reading.peak(0).map(|window| window.id.as_str()), Some("sesión"));
        });
        let top = home.read_with(cx, |home, cx| peak(home, ledger.read(cx), 0).map(|peak| (peak.name, peak.percent)));
        assert_eq!(top, Some(("a".into(), 70.)));
    }
}
