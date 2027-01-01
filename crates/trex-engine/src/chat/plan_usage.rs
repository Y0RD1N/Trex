//! Uso del plan de la cuenta: la sesión de 5 horas, la semana y el gasto extra. De `src/planUsage.ts`.
//!
//! Claude Code lo da con la petición `get_usage` y lo actualiza en cada respuesta con `rate_limit_event`;
//! Codex, con `account/rateLimits/read` y `account/rateLimits/updated`. Aquí solo se traducen a un modelo común.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::format::{format_clock_as, format_currency, format_day_month, format_number_up_to, format_weekday, js_round, to_fixed, TimeFormat};
use crate::json::{record, text, truthy, Fields, Json};
use crate::text::{parse_date, trim};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageSeverity { Normal, Warning, Critical }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanWindow {
    pub id: String,
    pub label: String,
    /// Parte usada, de 0 a 100.
    #[serde(with = "crate::json::number")]
    pub percent: f64,
    /// Cuándo vuelve a empezar (ms desde epoch).
    pub resets_at: Option<u64>,
    pub severity: UsageSeverity,
    /// La ventana que se muestra cuando solo cabe un número.
    pub headline: bool,
    /// Lo que dura la ventana, si se sabe: da el ritmo de uso.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// Uso extra de pago (Claude) o créditos (Codex).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraUsage {
    #[serde(with = "crate::json::number::option")]
    pub used: Option<f64>,
    #[serde(with = "crate::json::number::option")]
    pub limit: Option<f64>,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanUsage {
    /// Nombre del plan («Pro», «Max»…), si se conoce.
    pub plan: Option<String>,
    pub windows: Vec<PlanWindow>,
    pub extra: Option<ExtraUsage>,
    /// Reinicios gratuitos del límite que tiene la cuenta (Codex).
    #[serde(with = "crate::json::number")]
    pub reset_credits: f64,
}

fn plan_name(value: &Value) -> Option<String> {
    let name = trim(text(value));
    if name.is_empty() { return None; }
    let known = match name.to_lowercase().as_str() {
        "free" => "Free",
        "pro" => "Pro",
        "max" => "Max",
        "team" => "Team",
        "enterprise" => "Enterprise",
        "plus" => "Plus",
        "prolite" => "Pro Lite",
        "business" => "Business",
        "edu" | "education" => "Edu",
        "go" => "Go",
        _ => return Some(capitalize_words(name)),
    };
    Some(known.to_string())
}

/// Un plan que no se conoce: guiones como espacios y mayúscula al empezar cada palabra.
fn capitalize_words(name: &str) -> String {
    let (mut result, mut previous) = (String::new(), ' ');
    for letter in name.chars() {
        let separator = matches!(letter, '_' | '-');
        if !(separator && matches!(previous, '_' | '-')) {
            let starts = !previous.is_ascii_alphanumeric();
            result.push(if separator { ' ' } else if starts { letter.to_ascii_uppercase() } else { letter });
        }
        previous = letter;
    }
    result
}

fn clamp_percent(value: f64) -> f64 { js_round(value).clamp(0.0, 100.0) }

fn severity_of(percent: f64) -> UsageSeverity {
    if percent >= 90.0 { UsageSeverity::Critical } else if percent >= 75.0 { UsageSeverity::Warning } else { UsageSeverity::Normal }
}

/// Segundos desde epoch, como los dan los dos asistentes en sus avisos.
fn epoch_time(value: &Value) -> Option<u64> { value.as_f64().filter(|seconds| *seconds > 0.0).map(|seconds| (seconds * 1000.0) as u64) }

/// Si ninguna ventana es la principal, lo es la más usada.
fn with_headline(mut windows: Vec<PlanWindow>) -> Vec<PlanWindow> {
    if windows.iter().any(|window| window.headline) { return windows; }
    let top = windows.iter().enumerate().fold(None, |best: Option<(usize, f64)>, (index, window)| match best {
        Some((_, percent)) if window.percent <= percent => best,
        _ => Some((index, window.percent)),
    });
    if let Some((index, _)) = top { windows[index].headline = true; }
    windows
}

// --- Claude Code --------------------------------------------------------------

const FIVE_HOURS_MS: u64 = 5 * 3_600_000;
const WEEK_MS: u64 = 7 * 24 * 3_600_000;

fn claude_kind(kind: &str) -> Option<&'static str> {
    match kind { "session" | "five_hour" => Some("Sesión (5 h)"), "weekly_all" | "seven_day" => Some("Semana"), _ => None }
}

/// La fila de `get_usage` que corresponde a cada ventana de `rate_limit_event`.
fn claude_window_id(key: &str) -> &str { match key { "five_hour" => "session", "seven_day" => "weekly_all", _ => key } }

/// A qué se limita una fila: un nombre suelto o el modelo (`{ model: { display_name: "Fable" } }`).
fn claude_scope(row: &Json) -> &str {
    let scope = row.field("scope");
    let model = scope.field("model");
    let names = [scope.text("label"), scope.text("name"), model.text("display_name"), model.text("name"), model.text("id"), text(scope)];
    names.into_iter().find(|name| !name.is_empty()).unwrap_or("")
}

fn claude_duration(row: &Json) -> Option<u64> {
    let (kind, group) = (row.text("kind"), row.text("group"));
    if matches!(kind, "session" | "five_hour") || group == "session" { return Some(FIVE_HOURS_MS); }
    (group == "weekly" || kind.starts_with("weekly") || kind.starts_with("seven_day")).then_some(WEEK_MS)
}

fn claude_label(row: &Json) -> String {
    let (kind, group, scope) = (row.text("kind"), row.text("group"), claude_scope(row));
    if let Some(label) = claude_kind(kind) { return label.to_string(); }
    let base = if group == "weekly" || kind.starts_with("weekly") { "Semana".to_string() } else if group == "session" { "Sesión (5 h)".to_string() } else { kind.replace('_', " ") };
    if scope.is_empty() { base } else { format!("{base} · {scope}") }
}

fn claude_row(index: usize, row: &Json, percent: f64) -> PlanWindow {
    let (kind, scope, percent) = (row.text("kind"), claude_scope(row), clamp_percent(percent));
    let kind = if kind.is_empty() { format!("row{index}") } else { kind.to_string() };
    PlanWindow {
        id: if scope.is_empty() { kind } else { format!("{kind}:{scope}") },
        label: claude_label(row),
        percent,
        resets_at: parse_date(row.text("resets_at")),
        severity: match row.text("severity") {
            "warning" => UsageSeverity::Warning,
            "critical" => UsageSeverity::Critical,
            "normal" => UsageSeverity::Normal,
            _ => severity_of(percent),
        },
        headline: row.flag("is_active"),
        duration_ms: claude_duration(row),
    }
}

/// Un servidor anterior a las filas solo da las ventanas sueltas.
fn claude_loose_windows(limits: &Json) -> Vec<PlanWindow> {
    ["five_hour", "seven_day", "seven_day_opus", "seven_day_sonnet"].into_iter().filter_map(|key| {
        let window = limits.record(key)?;
        let percent = clamp_percent(window.number("utilization")?);
        let label = match key { "seven_day_opus" => "Semana · Opus", "seven_day_sonnet" => "Semana · Sonnet", _ => claude_kind(key)? };
        Some(PlanWindow { id: claude_window_id(key).to_string(), label: label.to_string(), percent, resets_at: parse_date(window.text("resets_at")),
            severity: severity_of(percent), headline: false, duration_ms: Some(if key == "five_hour" { FIVE_HOURS_MS } else { WEEK_MS }) })
    }).collect()
}

/// Respuesta de `get_usage`; nada si no trae nada que mostrar.
pub fn parse_claude_usage(raw: &Value) -> Option<PlanUsage> {
    let data = record(raw)?;
    let limits = data.field("rate_limits");
    let rows = limits.list("limits").iter().filter_map(record).filter_map(|row| Some((row, row.number("percent")?)));
    let mut windows: Vec<PlanWindow> = rows.enumerate().map(|(index, (row, percent))| claude_row(index, row, percent)).collect();
    if windows.is_empty() { windows = record(limits).map(claude_loose_windows).unwrap_or_default(); }
    let extra = limits.record("extra_usage").filter(|extra| extra.flag("is_enabled")).map(|extra| {
        let scale = 10f64.powf(extra.number("decimal_places").unwrap_or(2.0));
        let currency = extra.text("currency");
        ExtraUsage { used: extra.number("used_credits").map(|value| value / scale), limit: extra.number("monthly_limit").map(|value| value / scale),
            currency: if currency.is_empty() { "USD".to_string() } else { currency.to_string() } }
    });
    let plan = plan_name(data.field("subscription_type"));
    if windows.is_empty() && extra.is_none() && plan.is_none() { return None; }
    Some(PlanUsage { plan, windows: with_headline(windows), extra, reset_credits: 0.0 })
}

/// Ventanas que manda Claude Code al empezar cada petición (`rate_limit_event`), sobre lo que ya se sabía.
pub fn claude_rate_limit_usage(usage: Option<&PlanUsage>, info: &Json) -> Option<PlanUsage> {
    let Some(unified) = info.record("unifiedWindows") else { return usage.cloned() };
    let mut windows = usage.map(|usage| usage.windows.clone()).unwrap_or_default();
    for (key, window) in unified {
        let Some(utilization) = window.number("utilization") else { continue };
        let (id, percent, resets_at) = (claude_window_id(key), clamp_percent(utilization * 100.0), epoch_time(window.field("resetsAt")));
        if let Some(known) = windows.iter_mut().find(|window| window.id == id) {
            if percent != known.percent { known.severity = severity_of(percent); }
            known.percent = percent;
            known.resets_at = resets_at.or(known.resets_at);
        } else {
            let label = claude_kind(key).map_or_else(|| key.replace('_', " "), str::to_string);
            let duration_ms = if key == "five_hour" { Some(FIVE_HOURS_MS) } else { key.starts_with("seven_day").then_some(WEEK_MS) };
            windows.push(PlanWindow { id: id.to_string(), label, percent, resets_at, severity: severity_of(percent), headline: false, duration_ms });
        }
    }
    if windows.is_empty() { return usage.cloned(); }
    let usage = usage.cloned().unwrap_or(PlanUsage { plan: None, windows: Vec::new(), extra: None, reset_credits: 0.0 });
    Some(PlanUsage { windows: with_headline(windows), ..usage })
}

// --- Codex --------------------------------------------------------------------

/// Nombre de una ventana de Codex por su duración.
pub fn window_label(minutes: Option<f64>) -> String {
    let minutes = minutes.unwrap_or(0.0);
    if minutes == 0.0 { "Límite".into() }
    else if minutes == 300.0 { "Sesión (5 h)".into() }
    else if (10_000.0..=10_100.0).contains(&minutes) { "Semana".into() }
    else if (43_000.0..=44_700.0).contains(&minutes) { "Mes".into() }
    else if minutes == 1440.0 { "Día".into() }
    else if minutes < 1440.0 { format!("{} h", js_round(minutes / 60.0)) }
    else { format!("{} días", js_round(minutes / 1440.0)) }
}

fn codex_windows(snapshot: &Json, limit_id: &str, main: bool) -> Vec<PlanWindow> {
    let name = snapshot.text("limitName");
    let prefix = if main { "" } else if name.is_empty() { limit_id } else { name };
    ["primary", "secondary"].into_iter().filter_map(|slot| {
        let window = snapshot.record(slot)?;
        let percent = clamp_percent(window.number("usedPercent")?);
        let minutes = window.number("windowDurationMins");
        let label = window_label(minutes);
        Some(PlanWindow {
            id: format!("{limit_id}:{slot}"),
            label: if prefix.is_empty() { label } else { format!("{prefix} · {label}") },
            percent,
            resets_at: epoch_time(window.field("resetsAt")),
            severity: if truthy(snapshot.field("rateLimitReachedType")) { UsageSeverity::Critical } else { severity_of(percent) },
            headline: false,
            duration_ms: minutes.filter(|minutes| *minutes > 0.0).map(|minutes| (minutes * 60_000.0) as u64),
        })
    }).collect()
}

/// Respuesta de `account/rateLimits/read` o aviso `account/rateLimits/updated`, que solo trae lo que cambió:
/// se mezcla con lo anterior.
pub fn parse_codex_usage(raw: &Value, previous: Option<&PlanUsage>) -> Option<PlanUsage> {
    let Some(data) = record(raw) else { return previous.cloned() };
    let main = data.field("rateLimits");
    let main_id = match main.text("limitId") { "" => "codex", id => id };
    let mut buckets: Vec<(&str, &Json)> = data.record("rateLimitsByLimitId").into_iter().flatten().filter_map(|(id, value)| Some((id.as_str(), record(value)?))).collect();
    if buckets.is_empty() { buckets.extend(record(main).map(|main| (main_id, main))); }
    let mut windows = previous.map(|usage| usage.windows.clone()).unwrap_or_default();
    for (id, snapshot) in buckets {
        let fresh = codex_windows(snapshot, id, id == main_id);
        if fresh.is_empty() { continue; }
        // Las ventanas de este límite se sustituyen; las de otros se conservan.
        windows.retain(|window| !window.id.strip_prefix(id).is_some_and(|rest| rest.starts_with(':')));
        windows.extend(fresh);
    }
    for window in &mut windows { window.headline = false; }
    let credits = main.field("credits");
    // Sin saldo escrito cuenta como cero, igual que `Number("")`.
    let balance = match trim(credits.text("balance")) { "" => Some(0.0), balance => balance.parse::<f64>().ok().filter(|balance| balance.is_finite()) };
    let extra = balance.filter(|_| credits.flag("hasCredits")).map(|balance| ExtraUsage { used: None, limit: Some(balance), currency: CREDITS.to_string() });
    Some(PlanUsage {
        plan: plan_name(main.field("planType")).or_else(|| previous?.plan.clone()),
        windows: with_headline(windows),
        extra: extra.or_else(|| previous?.extra.clone()),
        reset_credits: data.field("rateLimitResetCredits").number("availableCount").or_else(|| Some(previous?.reset_credits)).unwrap_or(0.0),
    })
}

// --- Presentación -------------------------------------------------------------

pub fn headline_window(usage: Option<&PlanUsage>) -> Option<&PlanWindow> {
    let windows = &usage?.windows;
    windows.iter().find(|window| window.headline).or_else(|| windows.first())
}

/// Las ventanas generales de la cuenta.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AccountWindows<'a> { pub session: Option<&'a PlanWindow>, pub weekly: Option<&'a PlanWindow> }

/// Los límites propios de un modelo no sustituyen al de la cuenta.
pub fn account_usage_windows(usage: Option<&PlanUsage>) -> AccountWindows<'_> {
    let windows = usage.map_or(&[][..], |usage| &usage.windows);
    let find = |ids: [&str; 2], label: &str| ids.into_iter().find_map(|id| windows.iter().find(|window| window.id == id))
        .or_else(|| windows.iter().find(|window| matches!(window.id.as_str(), "codex:primary" | "codex:secondary") && window.label == label));
    AccountWindows { session: find(["session", "five_hour"], "Sesión (5 h)"), weekly: find(["weekly_all", "seven_day"], "Semana") }
}

fn expired(window: &PlanWindow, now: u64) -> bool { window.resets_at.is_some_and(|resets_at| resets_at <= now) }

/// Uso de una ventana ahora: si ya se reinició, lo guardado ya no cuenta.
pub fn current_percent(window: &PlanWindow, now: u64) -> f64 { if expired(window, now) { 0.0 } else { window.percent } }

/// Cómo va el gasto frente al reloj.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaceTone { Easy, Even, Fast }

impl PaceTone {
    pub fn label(self) -> &'static str { match self { Self::Easy => "Holgado", Self::Even => "Ritmo justo", Self::Fast => "Vas rápido" } }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UsagePace {
    /// Parte de la ventana que ya pasó, de 0 a 100.
    #[serde(with = "crate::json::number")]
    pub elapsed: f64,
    /// Nada si es pronto para saberlo.
    pub tone: Option<PaceTone>,
}

/// Ritmo de una ventana: cuánto tiempo ha pasado frente a cuánto se ha usado. Si al ritmo actual se llegaría al
/// 100 % antes del reinicio, va rápido.
pub fn window_pace(window: &PlanWindow, now: u64) -> Option<UsagePace> {
    let duration = window.duration_ms.filter(|duration| *duration > 0)?;
    let remaining = window.resets_at?.checked_sub(now).filter(|remaining| *remaining > 0 && *remaining <= duration)?;
    let elapsed = 1.0 - remaining as f64 / duration as f64;
    let projected = window.percent / elapsed;
    let tone = if elapsed < 0.1 { None } else if projected >= 100.0 { Some(PaceTone::Fast) } else if projected >= 75.0 { Some(PaceTone::Even) } else { Some(PaceTone::Easy) };
    Some(UsagePace { elapsed: js_round(elapsed * 100.0), tone })
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UsageWindowState {
    #[serde(with = "crate::json::number")]
    pub percent: f64,
    pub severity: UsageSeverity,
    pub pace: Option<UsagePace>,
}

/// Todas las vistas de una ventana muestran el mismo periodo. Al vencer desaparecen tanto el aviso del proveedor como
/// la marca de tiempo.
pub fn usage_window_state(window: &PlanWindow, now: u64) -> UsageWindowState {
    let (percent, expired) = (current_percent(window, now), expired(window, now));
    let severity = match window.severity {
        UsageSeverity::Critical if !expired => UsageSeverity::Critical,
        UsageSeverity::Warning if !expired && percent < 75.0 => UsageSeverity::Warning,
        _ => severity_of(percent),
    };
    UsageWindowState { percent, severity, pace: if expired { None } else { window_pace(window, now) } }
}

/// Cuándo se reinicia una ventana, en palabras: «se reinicia en 3 h 20 min», «se reinicia el jueves a las 18:59».
pub fn reset_label(resets_at: Option<u64>, now: u64, format: TimeFormat) -> Option<String> {
    let resets_at = resets_at?;
    let minutes = js_round((resets_at as f64 - now as f64) / 60_000.0) as i64;
    let time = || format_clock_as(resets_at, format, false);
    Some(match minutes {
        ..=0 => "se reinicia ahora".to_string(),
        1..=59 => format!("se reinicia en {minutes} min"),
        60..=1439 => match minutes % 60 {
            0 => format!("se reinicia en {} h", minutes / 60),
            rest => format!("se reinicia en {} h {rest} min", minutes / 60),
        },
        1440..=10_079 => format!("se reinicia el {} a las {}", format_weekday(resets_at), time()),
        _ => format!("se reinicia el {} a las {}", format_day_month(resets_at), time()),
    })
}

/// «Moneda» con la que Codex cuenta sus créditos.
const CREDITS: &str = "créditos";

pub fn money_label(value: f64, currency: &str) -> String {
    if currency == CREDITS { return format!("{} créditos", format_number_up_to(value, 2)); }
    format_currency(value, currency, None).unwrap_or_else(|| format!("{} {currency}", to_fixed(value, 2)))
}

/// Línea del uso extra: lo gastado y el tope del mes, o los créditos que quedan.
pub fn extra_label(extra: Option<&ExtraUsage>) -> Option<String> {
    let extra = extra?;
    let money = |value: f64| money_label(value, &extra.currency);
    if extra.currency == CREDITS { return extra.limit.map(|limit| format!("Créditos disponibles: {}", money(limit))); }
    Some(match (extra.used, extra.limit) {
        (Some(used), Some(limit)) => format!("Uso extra: {} de {}", money(used), money(limit)),
        (Some(used), None) => format!("Uso extra: {}", money(used)),
        (None, _) => "Uso extra activado".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HOUR: u64 = 3_600_000;

    fn claude(raw: Value) -> PlanUsage { parse_claude_usage(&raw).unwrap() }
    fn codex(raw: Value) -> PlanUsage { parse_codex_usage(&raw, None).unwrap() }
    fn labels(usage: &PlanUsage) -> Vec<&str> { usage.windows.iter().map(|window| window.label.as_str()).collect() }
    fn percents(usage: &PlanUsage) -> (Option<f64>, Option<f64>) {
        let windows = account_usage_windows(Some(usage));
        (windows.session.map(|window| window.percent), windows.weekly.map(|window| window.percent))
    }

    fn weekly() -> PlanWindow {
        PlanWindow { id: "weekly".into(), label: "Semana".into(), percent: 18.0, resets_at: Some(1000), severity: UsageSeverity::Normal, headline: false, duration_ms: Some(1000) }
    }

    #[test]
    fn the_plan_usage_comes_from_get_usage_and_each_rate_limit_event() {
        let usage = claude(json!({ "subscription_type": "pro", "rate_limits_available": true, "rate_limits": {
            "five_hour": { "utilization": 33, "resets_at": "2026-10-14T05:29:59.868379+00:00" },
            "limits": [
                { "kind": "session", "group": "session", "percent": 33, "resets_at": "2026-10-14T05:29:59.868379+00:00", "severity": "normal", "is_active": false, "scope": null },
                { "kind": "weekly_all", "group": "weekly", "percent": 71, "resets_at": "2026-10-16T22:59:59.868396+00:00", "severity": "normal", "is_active": true, "scope": null },
                { "kind": "weekly_scoped", "group": "weekly", "percent": 92, "resets_at": null, "severity": "critical", "is_active": false, "scope": { "label": "Opus" } },
            ],
            "extra_usage": { "is_enabled": true, "monthly_limit": 2000, "used_credits": 150, "currency": "USD", "decimal_places": 2 } } }));
        assert_eq!(usage.plan.as_deref(), Some("Pro"));
        let shown: Vec<_> = usage.windows.iter().map(|window| (window.label.as_str(), window.percent, window.severity, window.headline)).collect();
        assert_eq!(shown, [("Sesión (5 h)", 33.0, UsageSeverity::Normal, false), ("Semana", 71.0, UsageSeverity::Normal, true), ("Semana · Opus", 92.0, UsageSeverity::Critical, false)]);
        assert_eq!(usage.windows[0].resets_at, parse_date("2026-10-14T05:29:59.868Z"));
        assert_eq!(usage.extra, Some(ExtraUsage { used: Some(1.5), limit: Some(20.0), currency: "USD".into() }));
        // Cada petición al modelo trae las ventanas al día.
        let event = json!({ "status": "allowed", "unifiedWindows": { "five_hour": { "utilization": 0.38, "resetsAt": 1791955800 }, "seven_day": { "utilization": 0.715, "resetsAt": 1792191600 } } });
        let updated = claude_rate_limit_usage(Some(&usage), record(&event).unwrap()).unwrap();
        let shown: Vec<_> = updated.windows[..2].iter().map(|window| (window.percent, window.resets_at)).collect();
        assert_eq!(shown, [(38.0, Some(1791955800000)), (72.0, Some(1792191600000))]);
        assert_eq!((updated.windows.len(), updated.plan.as_deref(), updated.extra.is_some()), (3, Some("Pro"), true));
        // Sin datos antes, el evento basta para mostrar algo.
        let event = json!({ "unifiedWindows": { "five_hour": { "utilization": 0.1, "resetsAt": 1 } } });
        let fresh = claude_rate_limit_usage(None, record(&event).unwrap()).unwrap();
        assert_eq!((labels(&fresh), fresh.windows[0].percent, fresh.windows[0].headline), (vec!["Sesión (5 h)"], 10.0, true));
        assert_eq!(claude_rate_limit_usage(Some(&usage), record(&json!({})).unwrap()), Some(usage));
        // Una cuenta con clave de API no tiene límites de plan.
        assert_eq!(parse_claude_usage(&json!({ "subscription_type": null, "rate_limits_available": false, "rate_limits": null })), None);
        assert_eq!(parse_claude_usage(&json!("texto")), None);
    }

    #[test]
    fn a_model_weekly_limit_is_named_after_the_model() {
        let usage = claude(json!({ "rate_limits": { "limits": [
            { "kind": "weekly_all", "group": "weekly", "percent": 51, "is_active": true },
            { "kind": "weekly_scoped", "group": "weekly", "percent": 25, "scope": { "model": { "display_name": "Fable", "id": null }, "surface": null } },
        ] } }));
        assert_eq!(labels(&usage), ["Semana", "Semana · Fable"]);
        assert_eq!((usage.windows[0].id.as_str(), usage.windows[1].id.as_str()), ("weekly_all", "weekly_scoped:Fable"));
    }

    #[test]
    fn a_server_without_rows_only_has_the_loose_windows() {
        let usage = claude(json!({ "subscription_type": "claude_team-premium", "rate_limits": {
            "five_hour": { "utilization": 12.5, "resets_at": null }, "seven_day": { "utilization": 140 }, "seven_day_opus": { "utilization": 76 }, "seven_day_sonnet": null } }));
        assert_eq!(usage.plan.as_deref(), Some("Claude Team Premium"));
        let shown: Vec<_> = usage.windows.iter().map(|window| (window.id.as_str(), window.label.as_str(), window.percent, window.severity, window.headline)).collect();
        assert_eq!(shown, [("session", "Sesión (5 h)", 13.0, UsageSeverity::Normal, false), ("weekly_all", "Semana", 100.0, UsageSeverity::Critical, true),
            ("seven_day_opus", "Semana · Opus", 76.0, UsageSeverity::Warning, false)]);
        assert_eq!(usage.windows.iter().map(|window| window.duration_ms).collect::<Vec<_>>(), [Some(5 * HOUR), Some(168 * HOUR), Some(168 * HOUR)]);
    }

    #[test]
    fn each_window_knows_how_long_it_lasts_and_that_gives_the_pace() {
        let now = parse_date("2026-11-10T18:00:00Z").unwrap();
        let usage = claude(json!({ "rate_limits": { "limits": [
            { "kind": "session", "group": "session", "percent": 3, "resets_at": "2026-11-10T22:45:00.000Z" },
            { "kind": "weekly_all", "group": "weekly", "percent": 51, "resets_at": "2026-11-13T23:00:00.000Z" },
        ] } }));
        assert_eq!(usage.windows.iter().map(|window| window.duration_ms).collect::<Vec<_>>(), [Some(5 * HOUR), Some(168 * HOUR)]);
        // Pronto para juzgar: solo la marca de tiempo.
        assert_eq!(window_pace(&usage.windows[0], now), Some(UsagePace { elapsed: 5.0, tone: None }));
        // 51 % usado con el 54 % de la semana pasado: va justo.
        assert_eq!(window_pace(&usage.windows[1], now), Some(UsagePace { elapsed: 54.0, tone: Some(PaceTone::Even) }));
        let codex = codex(json!({ "rateLimits": { "limitId": "codex", "primary": { "usedPercent": 36, "windowDurationMins": 10080, "resetsAt": (now + 20 * HOUR) / 1000 } } }));
        assert_eq!(window_pace(&codex.windows[0], now).unwrap().tone, Some(PaceTone::Easy));
        let fast = PlanWindow { percent: 95.0, ..codex.windows[0].clone() };
        assert_eq!(window_pace(&fast, now).unwrap().tone, Some(PaceTone::Fast));
        assert_eq!([PaceTone::Easy, PaceTone::Even, PaceTone::Fast].map(PaceTone::label), ["Holgado", "Ritmo justo", "Vas rápido"]);
    }

    #[test]
    fn a_window_that_already_reset_stops_counting() {
        let window = PlanWindow { id: "session".into(), label: "Sesión (5 h)".into(), percent: 80.0, resets_at: Some(1_000), severity: UsageSeverity::Warning,
            headline: true, duration_ms: Some(5 * HOUR) };
        assert_eq!((current_percent(&window, 2_000), window_pace(&window, 2_000), current_percent(&window, 500)), (0.0, None, 80.0));
    }

    #[test]
    fn the_bar_summary_follows_the_pace_and_drops_warnings_when_the_quota_resets() {
        let state = |window: PlanWindow| usage_window_state(&window, 120);
        assert_eq!(state(weekly()), UsageWindowState { percent: 18.0, severity: UsageSeverity::Normal, pace: Some(UsagePace { elapsed: 12.0, tone: Some(PaceTone::Fast) }) });
        assert_eq!(state(PlanWindow { percent: 75.0, ..weekly() }).severity, UsageSeverity::Warning);
        assert_eq!(state(PlanWindow { percent: 94.0, severity: UsageSeverity::Warning, ..weekly() }).severity, UsageSeverity::Critical);
        let critical = PlanWindow { severity: UsageSeverity::Critical, ..weekly() };
        assert_eq!(state(critical.clone()).severity, UsageSeverity::Critical);
        assert_eq!(usage_window_state(&critical, 1000), UsageWindowState { percent: 0.0, severity: UsageSeverity::Normal, pace: None });
        assert_eq!(state(PlanWindow { resets_at: None, ..weekly() }).pace, None);
    }

    #[test]
    fn the_general_usage_stays_even_when_a_model_has_a_higher_limit() {
        let usage = claude(json!({ "rate_limits": { "limits": [
            { "kind": "session", "percent": 33 }, { "kind": "weekly_all", "percent": 71 },
            { "kind": "weekly_scoped", "group": "weekly", "scope": { "label": "Opus" }, "percent": 92, "severity": "critical" },
        ] } }));
        assert_eq!(percents(&usage), (Some(33.0), Some(71.0)));
        assert_eq!(usage.windows[2].severity, UsageSeverity::Critical);
        assert_eq!(headline_window(Some(&usage)).map(|window| window.percent), Some(92.0));
        assert_eq!(headline_window(None), None);
    }

    #[test]
    fn claude_events_update_the_visible_values_before_the_old_aliases() {
        let usage = claude(json!({ "rate_limits": { "limits": [{ "kind": "five_hour", "percent": 10 }, { "kind": "seven_day", "percent": 20 }] } }));
        let event = json!({ "unifiedWindows": { "five_hour": { "utilization": 0.35 }, "seven_day": { "utilization": 0.8 } } });
        assert_eq!(percents(&claude_rate_limit_usage(Some(&usage), record(&event).unwrap()).unwrap()), (Some(35.0), Some(80.0)));
    }

    #[test]
    fn codex_windows_are_recognized_by_duration_in_any_slot() {
        let usage = codex(json!({ "rateLimits": { "limitId": "codex", "primary": { "usedPercent": 24, "windowDurationMins": 10080 }, "secondary": { "usedPercent": 80, "windowDurationMins": 300 } } }));
        assert_eq!(percents(&usage), (Some(80.0), Some(24.0)));
        let names = [0.0, 45.0, 90.0, 300.0, 1440.0, 2880.0, 10_080.0, 43_200.0].map(|minutes| window_label(Some(minutes)));
        assert_eq!(names, ["Límite", "1 h", "2 h", "Sesión (5 h)", "Día", "2 días", "Semana", "Mes"]);
        assert_eq!(window_label(None), "Límite");
    }

    #[test]
    fn a_model_limit_or_an_unknown_duration_is_not_the_general_usage() {
        let unknown = codex(json!({ "rateLimits": { "limitId": "codex", "primary": { "usedPercent": 27 } } }));
        assert_eq!(percents(&unknown), (None, None));
        let model = codex(json!({ "rateLimits": { "limitId": "model-bucket", "primary": { "usedPercent": 92, "windowDurationMins": 300 },
            "secondary": { "usedPercent": 98, "windowDurationMins": 10080 } } }));
        assert_eq!(percents(&model), (None, None));
        assert_eq!(account_usage_windows(None), AccountWindows::default());
    }

    #[test]
    fn codex_updates_merge_with_what_was_known() {
        let first = codex(json!({ "rateLimits": { "limitId": "codex", "planType": "prolite", "credits": { "hasCredits": true, "balance": "12.5" } },
            "rateLimitsByLimitId": { "codex": { "primary": { "usedPercent": 40, "windowDurationMins": 300, "resetsAt": 100 } },
                "spark": { "limitName": "Spark", "primary": { "usedPercent": 60, "windowDurationMins": 10080 }, "rateLimitReachedType": "weekly" } },
            "rateLimitResetCredits": { "availableCount": 2 } }));
        assert_eq!((first.plan.as_deref(), first.reset_credits), (Some("Pro Lite"), 2.0));
        assert_eq!(labels(&first), ["Sesión (5 h)", "Spark · Semana"]);
        assert_eq!((first.windows[1].severity, first.windows[1].headline, first.windows[0].resets_at), (UsageSeverity::Critical, true, Some(100_000)));
        assert_eq!(extra_label(first.extra.as_ref()).as_deref(), Some("Créditos disponibles: 12,5 créditos"));
        // Un aviso solo trae lo que cambió: el plan, los créditos y las otras ventanas siguen.
        let second = parse_codex_usage(&json!({ "rateLimits": { "limitId": "codex", "primary": { "usedPercent": 75, "windowDurationMins": 300 } } }), Some(&first)).unwrap();
        assert_eq!(second.windows.iter().map(|window| (window.id.as_str(), window.percent, window.headline)).collect::<Vec<_>>(),
            [("spark:primary", 60.0, false), ("codex:primary", 75.0, true)]);
        assert_eq!((second.plan, second.extra, second.reset_credits), (first.plan.clone(), first.extra.clone(), 2.0));
        assert_eq!(parse_codex_usage(&Value::Null, Some(&first)), Some(first));
    }

    #[test]
    fn reset_times_and_amounts_are_said_in_words() {
        let now = parse_date("2026-11-10T18:00:00Z").unwrap();
        let label = |ms: u64| reset_label(Some(now + ms), now, TimeFormat::Hours24).unwrap();
        assert_eq!([0, 29_000, 60_000, 59 * 60_000, HOUR, 3 * HOUR + 20 * 60_000].map(label),
            ["se reinicia ahora", "se reinicia ahora", "se reinicia en 1 min", "se reinicia en 59 min", "se reinicia en 1 h", "se reinicia en 3 h 20 min"]);
        assert_eq!(reset_label(Some(0), now, TimeFormat::Hours24).as_deref(), Some("se reinicia ahora"));
        assert_eq!(reset_label(None, now, TimeFormat::Hours24), None);
        let (soon, later) = (now + 48 * HOUR, now + 200 * HOUR);
        assert_eq!(label(48 * HOUR), format!("se reinicia el {} a las {}", format_weekday(soon), format_clock_as(soon, TimeFormat::Hours24, false)));
        assert_eq!(label(200 * HOUR), format!("se reinicia el {} a las {}", format_day_month(later), format_clock_as(later, TimeFormat::Hours24, false)));
        assert_eq!([money_label(1234.5, "USD"), money_label(3.0, CREDITS), money_label(2.5, "coins")], ["1234,50\u{a0}US$", "3 créditos", "2.50 coins"]);
        let extra = |used, limit| extra_label(Some(&ExtraUsage { used, limit, currency: "EUR".into() })).unwrap();
        assert_eq!([extra(Some(1.5), Some(20.0)), extra(Some(1.5), None), extra(None, Some(20.0))],
            ["Uso extra: 1,50\u{a0}€ de 20,00\u{a0}€", "Uso extra: 1,50\u{a0}€", "Uso extra activado"]);
        assert_eq!((extra_label(None), extra_label(Some(&ExtraUsage { used: None, limit: None, currency: CREDITS.into() }))), (None, None));
    }
}
