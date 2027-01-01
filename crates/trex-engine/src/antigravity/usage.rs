//! El uso de la cuenta y del contexto. De `src/antigravityUsage.ts`.
//!
//! El servidor no tiene una petición para las cuotas: hay que mandarle su comando `/usage`, que contesta con un informe en
//! inglés y en Markdown. Si el formato no es el conocido se conserva la última lectura; nunca se adivina un dato.
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;

use crate::chat::format::js_round;
use crate::chat::plan_usage::{PlanUsage, PlanWindow, UsageSeverity};
use crate::chat::token_usage::{read_api_usage, token_count, ApiUsage};
use crate::chat::ContextUsage;
use crate::json::{Fields, Json};
use crate::text::{len16, parse_date, script_regex, trim};

/// Lo más largo que puede ser un informe.
const REPORT_LIMIT: usize = 128_000;
const HOUR_MS: u64 = 3_600_000;

/// Lo que ocupa la conversación, si los datos son válidos.
pub fn acp_context(raw: &Json) -> Option<ContextUsage> {
    let (used, window) = (token_count(raw.field("used"))?, token_count(raw.field("size")).filter(|size| *size > 0)?);
    Some(ContextUsage { used, window: Some(window), ..ContextUsage::default() })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageReport { pub plan: Option<PlanUsage>, pub api_usage: Option<ApiUsage> }

/// Un número escrito con comas cada tres cifras, o sin ninguna.
fn count(value: &str) -> Option<u64> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let mut groups = value.split(',');
    let first = groups.next().filter(|group| digits(group))?;
    let grouped = first.len() <= 3 && groups.clone().all(|group| group.len() == 3 && digits(group));
    if !grouped && groups.next().is_some() { return None; }
    token_count(&json!(value.replace(',', "").parse::<u64>().ok()?))
}

/// «Nov 01, 2026, 16:02 UTC». El informe siempre dice la zona: una hora sin ella no se interpreta como la del equipo.
fn utc_reset(raw: &str) -> Option<u64> {
    static DATE: LazyLock<Regex> = LazyLock::new(|| script_regex("^([A-Z][a-z]{2}) ([0-9]{2}), ([0-9]{4}), ([0-9]{2}):([0-9]{2}) UTC$"));
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let parts = DATE.captures(raw)?;
    let month = MONTHS.iter().position(|name| *name == &parts[1])? + 1;
    let (day, year) = (parts[2].parse::<u32>().ok()?, parts[3].parse::<u32>().ok()?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month { 2 => if leap { 29 } else { 28 }, 4 | 6 | 9 | 11 => 30, _ => 31 };
    if year < 2000 || day > days { return None; }
    parse_date(&format!("{year}-{month:02}-{day:02}T{}:{}", &parts[4], &parts[5]))
}

fn quota_windows(quota: &str) -> Vec<PlanWindow> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^- \*\*([^*\r\n]{1,100})\*\*\s*$"));
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        script_regex(r"^\s+- \*\*([^*\r\n]{1,100}) Remaining:\*\* ([0-9]+(?:\.[0-9]+)?)% remaining(?: \(resets ([^)]+)\))?\s*$")
    });
    static FIVE_HOURS: LazyLock<Regex> = LazyLock::new(|| script_regex("(?i)(?:5[ -]?hour|five[ -]?hour)"));
    let (mut windows, mut seen, mut group) = (Vec::new(), HashSet::new(), "");
    for line in quota.split('\n') {
        if let Some(heading) = GROUP.captures(line) { group = trim(heading.get(1).map_or("", |name| name.as_str())); continue; }
        let Some(row) = LIMIT.captures(line).filter(|_| !group.is_empty()) else { continue };
        let Some(remaining) = row[2].parse::<f64>().ok().filter(|remaining| (0.0..=100.0).contains(remaining)) else { continue };
        let id = format!("antigravity:{group}:{}", &row[1]);
        if !seen.insert(id.clone()) { continue; }
        let (period, duration_ms) = if row[1].to_lowercase().contains("weekly") { ("Semana", Some(7 * 24 * HOUR_MS)) }
            else if FIVE_HOURS.is_match(&row[1]) { ("Sesión (5 h)", Some(5 * HOUR_MS)) } else { (&row[1], None) };
        let percent = js_round((100.0 - remaining) * 100.0) / 100.0;
        let severity = if percent >= 90.0 { UsageSeverity::Critical } else if percent >= 75.0 { UsageSeverity::Warning } else { UsageSeverity::Normal };
        windows.push(PlanWindow {
            id, label: format!("{period} · {group}"), percent, resets_at: row.get(3).and_then(|reset| utc_reset(reset.as_str())), severity, headline: false, duration_ms,
        });
    }
    windows
}

/// Lee el informe de `/usage` (ACP 1.4). `tier` es el nombre del plan, que no viene en él.
pub fn parse_antigravity_usage(report: &str, tier: Option<&str>) -> Result<UsageReport, String> {
    static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
        script_regex(r"(?m)^- \*\*Session total:\*\* ([0-9,]+) tokens \(prompt: ([0-9,]+), completion: ([0-9,]+), thinking: ([0-9,]+)\)")
    });
    static QUOTA: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?m)^### Quota Limits\s*$"));
    static NO_QUOTA: LazyLock<Regex> = LazyLock::new(|| script_regex("(?i)not available|no quota|unavailable|does not apply"));
    static NO_TOTAL: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?m)^- \*\*Session total:\*\* data not available yet\s*$"));
    if len16(report) > REPORT_LIMIT { return Err("Antigravity devolvió un informe de uso demasiado grande.".into()); }
    let api_usage = match TOTAL.captures(report) {
        Some(total) => {
            let counts = [1, 2, 3, 4].map(|index| count(&total[index]));
            if counts.contains(&None) { return Err("Antigravity informó contadores de uso inválidos.".into()); }
            read_api_usage(&json!({ "totalTokens": counts[0], "inputTokens": counts[1], "outputTokens": counts[2], "thoughtTokens": counts[3] }))
        }
        None => None,
    };
    let quota = QUOTA.splitn(report, 3).nth(1).unwrap_or("");
    let mut windows = quota_windows(quota);
    // La que más se ha gastado y, si empatan, la primera.
    let mut fullest = 0;
    for index in 1..windows.len() { if windows[index].percent > windows[fullest].percent { fullest = index; } }
    if let Some(window) = windows.get_mut(fullest) { window.headline = true; }
    if !trim(quota).is_empty() && windows.is_empty() && !NO_QUOTA.is_match(quota) {
        return Err("No se reconocieron las cuotas de Antigravity. Se conserva la última lectura.".into());
    }
    if api_usage.is_none() && windows.is_empty() && !NO_TOTAL.is_match(report) {
        return Err("El formato del informe de uso de Antigravity no es compatible. Se conserva la última lectura.".into());
    }
    let plan = (!windows.is_empty() || tier.is_some()).then(|| PlanUsage { plan: tier.map(str::to_string), windows, extra: None, reset_credits: 0.0 });
    Ok(UsageReport { plan, api_usage })
}

/// Lee el uso con el comando `/usage` de una sesión. Lo que contesta no llega nunca al chat ni al modelo.
#[derive(Debug, Default)]
pub struct UsageReader {
    /// El servidor anunció el comando.
    supported: bool,
    capture: Option<Capture>,
}

#[derive(Debug)]
struct Capture { session: String, text: String, invalid: bool }

impl UsageReader {
    pub fn supported(&self) -> bool { self.supported }

    /// El comando, para mandarlo como un mensaje. Desde aquí lo que diga la sesión es el informe, hasta `finish`.
    pub fn begin(&mut self, session: &str) -> serde_json::Value {
        self.capture = Some(Capture { session: session.into(), text: String::new(), invalid: false });
        json!({ "sessionId": session, "prompt": [{ "type": "text", "text": "/usage" }] })
    }

    /// Mira lo que cuenta una sesión. `true` si era parte del informe.
    pub fn observe(&mut self, session: &str, update: &Json) -> bool {
        let kind = update.text("sessionUpdate");
        if let (true, Some(commands)) = (kind == "available_commands_update", update.field("availableCommands").as_array()) {
            self.supported = commands.iter().any(|command| command.text("name") == "usage");
        }
        let Some(capture) = self.capture.as_mut().filter(|capture| capture.session == session) else { return false };
        if matches!(kind, "usage_update" | "available_commands_update" | "current_mode_update" | "config_option_update") { return false; }
        let content = update.field("content");
        let text = content.field("text").as_str().filter(|text| {
            kind == "agent_message_chunk" && content.text("type") == "text" && len16(&capture.text) + len16(text) <= REPORT_LIMIT
        });
        match text { Some(text) => capture.text.push_str(text), None => capture.invalid = true }
        true
    }

    /// El informe completo, cuando el servidor contesta al comando.
    pub fn finish(&mut self, answer: &Json, tier: Option<&str>) -> Result<UsageReport, String> {
        let capture = self.capture.take().filter(|capture| !capture.invalid && answer.text("stopReason") == "end_turn");
        parse_antigravity_usage(&capture.ok_or("Antigravity no confirmó una consulta de uso válida.")?.text, tier)
    }

    /// La consulta falló.
    pub fn cancel(&mut self) { self.capture = None; }
}
