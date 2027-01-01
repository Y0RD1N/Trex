//! Lo que consume el equipo: tokens nuevos de cada miembro, lo llena que está su conversación y la cuota de su cuenta.
//! De `src/teamUsage.ts`.
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::Serialize;

use super::model::{AgentTeam, TaskUsage, TeamMember};
use crate::chat::format::js_round;
use crate::chat::models::context_percent;
use crate::chat::plan_usage::{account_usage_windows, PlanUsage, PlanWindow};
use crate::chat::token_usage::{add_usage_totals, subtract_api_usage, usage_totals, ApiUsage};
use crate::chat::{ChatItem, ChatState, ContextUsage};
use crate::session::{ChatSession, Outgoing, Provider};
use crate::text::head;

/// A partir de este uso, una cuenta no recibe más encargos.
const QUOTA_BLOCK: f64 = 98.0;

pub type Ledger = BTreeMap<String, TaskUsage>;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    #[serde(with = "crate::json::number")]
    pub percent: f64,
    pub resets_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountQuota {
    pub key: String,
    pub label: String,
    pub five_hour: Option<QuotaWindow>,
    pub week: Option<QuotaWindow>,
    #[serde(with = "crate::json::number")]
    pub peak: f64,
    pub blocked: bool,
}

/// Las ventanas generales de la cuenta: el límite de un modelo no impide usar los demás.
pub fn account_quota(key: &str, label: &str, plan: Option<&PlanUsage>) -> Option<AccountQuota> {
    let windows = account_usage_windows(plan);
    let view = |window: Option<&PlanWindow>| window.map(|window| QuotaWindow { percent: window.percent, resets_at: window.resets_at });
    let (five_hour, week) = (view(windows.session), view(windows.weekly));
    if five_hour.is_none() && week.is_none() { return None; }
    let peak = [five_hour, week].iter().flatten().fold(0.0, |peak: f64, window| peak.max(window.percent));
    Some(AccountQuota { key: key.into(), label: label.into(), five_hour, week, peak, blocked: peak >= QUOTA_BLOCK })
}

/// Lo que se ve de una sesión para saber qué consumió.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageObservation { usage: Option<ApiUsage>, active: bool }

/// Lo consumido desde la vez anterior, que queda apuntado en `previous`. Solo cuenta lo que se mide alrededor de un turno:
/// al cargar una conversación guardada llega su total de antes, que no es trabajo de este equipo.
pub fn observe_usage(previous: &mut Option<UsageObservation>, state: &ChatState) -> Option<TaskUsage> {
    let active = state.pending_turns > 0 || state.turn_started_at.is_some();
    let Some(before) = previous else {
        *previous = Some(UsageObservation { usage: state.api_usage.clone(), active });
        return None;
    };
    let was_active = std::mem::replace(&mut before.active, active);
    if before.usage == state.api_usage { return None; }
    let usage = std::mem::replace(&mut before.usage, state.api_usage.clone());
    if !was_active && !active || usage.is_none() && state.history_count > 0 { return None; }
    usage_totals(subtract_api_usage(state.api_usage.as_ref(), usage.as_ref()).as_ref())
}

/// Con el contexto así de lleno se resume la conversación antes de darle otra tarea.
const COMPACT_PERCENT: f64 = 50.0;
const COMPACT_TOKENS: u64 = 120_000;

/// Cuánto ocupa una conversación que conviene resumir (de 0 a 100, si se sabe).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Compaction { pub percent: Option<f64> }

pub fn compaction_needed(usage: Option<&ContextUsage>, history_count: usize, items: &[ChatItem]) -> Option<Compaction> {
    let usage = usage.filter(|usage| usage.measured != Some(false))?;
    if history_count == 0 && !items.iter().any(|item| item.as_user().is_some()) { return None; }
    let percent = context_percent(Some(usage));
    (percent.is_some_and(|percent| percent >= COMPACT_PERCENT) || usage.used >= COMPACT_TOKENS).then_some(Compaction { percent })
}

/// Le pide a la sesión que se resuma, como en el menú de contexto; `false` si no sabe.
pub fn request_compaction(session: &Arc<dyn ChatSession>) -> bool {
    match session.provider() {
        Provider::Trex => session.extras().supports_compact == Some(true) && session.clone().run_command("compact", ""),
        Provider::Codex => session.clone().run_command("compact", ""),
        Provider::Claude => {
            drop(crate::process::run_now(session.clone().send(Outgoing { text: "/compact".into(), ..Outgoing::default() })));
            true
        }
        Provider::Antigravity => false,
    }
}

pub fn add_to_ledger(ledger: &mut Ledger, member: &str, delta: TaskUsage) {
    let total = add_usage_totals(ledger.get(member), Some(&delta)).unwrap_or(delta);
    ledger.insert(member.into(), total);
}

fn team_usage_total(ledger: Option<&Ledger>) -> TaskUsage {
    ledger.into_iter().flat_map(Ledger::values).fold(TaskUsage::default(), |sum, usage| add_usage_totals(Some(&sum), Some(usage)).unwrap_or(sum))
}

/// Lo leído de cada cuenta al abrir el equipo, por perfil.
pub type AccountPlans = HashMap<String, Option<PlanUsage>>;

/// La cuota de la cuenta de un miembro: la que dice su sesión o, si aún no la dio, la que se leyó aparte.
pub fn member_quota(member: &TeamMember, live: Option<&PlanUsage>, plans: &AccountPlans) -> Option<AccountQuota> {
    let agent = &member.agent;
    account_quota(&agent.profile_id, &agent.profile_name, live.or_else(|| plans.get(&agent.profile_id)?.as_ref()))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberUsageView {
    pub usage: Option<TaskUsage>,
    #[serde(with = "crate::json::number::option")]
    pub context_percent: Option<f64>,
    pub quota: Option<AccountQuota>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TeamUsageView { pub total: TaskUsage, pub members: BTreeMap<String, MemberUsageView> }

/// Contexto y cuota que informa la sesión de cada miembro.
pub type Readings<'a> = HashMap<&'a str, (Option<&'a ContextUsage>, Option<&'a PlanUsage>)>;

pub fn team_usage_view(team: &AgentTeam, readings: &Readings, plans: &AccountPlans) -> TeamUsageView {
    let members = team.members().map(|member| {
        let (context, plan) = readings.get(member.id.as_str()).copied().unwrap_or_default();
        (member.id.clone(), MemberUsageView { usage: team.usage.as_ref().and_then(|usage| usage.get(&member.id)).cloned(),
            context_percent: context_percent(context), quota: member_quota(member, plan, plans) })
    }).collect();
    TeamUsageView { total: team_usage_total(team.usage.as_ref()), members }
}

/// Lo que leen las herramientas del principal: es orientativo y nunca da permisos.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TeamUsageReport { epoch: String, budget: ReportBudget, members: Vec<ReportMember> }

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportBudget {
    #[serde(skip_serializing_if = "Option::is_none")]
    team_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    member_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportMember {
    member_id: String,
    coordinator: bool,
    usage: TaskUsage,
    #[serde(with = "crate::json::number::option", skip_serializing_if = "Option::is_none")]
    context_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<ReportAccount>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportAccount {
    key: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    five_hour: Option<QuotaWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    week: Option<QuotaWindow>,
    blocked: bool,
}

pub fn team_usage_report(team: &AgentTeam, view: TeamUsageView) -> TeamUsageReport {
    let budget = team.budget.unwrap_or_default();
    let key = |key: String| Some(key).filter(|key| (1..=100).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')));
    let mut entries = view.members;
    let members = team.members().map(|member| {
        let entry = entries.remove(&member.id);
        let (usage, context, quota) = entry.map_or((None, None, None), |entry| (entry.usage, entry.context_percent, entry.quota));
        ReportMember { member_id: member.id.clone(), coordinator: member.id == team.master.id, usage: usage.unwrap_or_default(), context_percent: context.map(js_round),
            account: quota.map(|quota| ReportAccount { key: key(quota.key).unwrap_or_default(), label: head(&quota.label, 120).into(),
                five_hour: quota.five_hour, week: quota.week, blocked: quota.blocked }) }
    }).collect();
    TeamUsageReport { epoch: team.epoch.clone(), budget: ReportBudget { team_tokens: budget.team_tokens, member_tokens: budget.member_tokens }, members }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::model::tests::team;
    use super::super::model::TeamBudget;
    use super::*;
    use crate::chat::plan_usage::UsageSeverity;
    use crate::chat::token_usage::read_api_usage;

    fn window(id: &str, label: &str, percent: f64, resets_at: Option<u64>) -> PlanWindow {
        PlanWindow { id: id.into(), label: label.into(), percent, resets_at, severity: UsageSeverity::Normal, headline: false, duration_ms: None }
    }
    fn plan(windows: Vec<PlanWindow>) -> PlanUsage { PlanUsage { plan: None, windows, extra: None, reset_credits: 0.0 } }
    fn context(used: u64, window: u64) -> ContextUsage { ContextUsage { used, window: Some(window), ..ContextUsage::default() } }

    #[test]
    fn an_account_near_its_general_limit_is_blocked() {
        let usage = |percent| plan(vec![window("session", "Sesión (5 h)", percent, Some(1000)), window("weekly_all", "Semana", 40.0, None), window("weekly_opus", "Semana · Opus", 100.0, None)]);
        assert_eq!(json!(account_quota("k", "Cuenta", Some(&usage(80.0)))),
            json!({ "key": "k", "label": "Cuenta", "fiveHour": { "percent": 80, "resetsAt": 1000 }, "week": { "percent": 40, "resetsAt": null }, "peak": 80, "blocked": false }));
        assert!(account_quota("k", "Cuenta", Some(&usage(98.0))).unwrap().blocked);
        assert_eq!((account_quota("k", "Cuenta", None), account_quota("k", "Cuenta", Some(&plan(vec![])))), (None, None));
    }

    #[test]
    fn only_turns_are_charged_and_never_restored_history() {
        let spent = |input: u64, output: u64| read_api_usage(&json!({ "inputTokens": input, "outputTokens": output, "totalTokens": input + output }));
        let state = |history_count, pending_turns, api_usage| ChatState { history_count, pending_turns, api_usage, ..ChatState::new(None, None, None, None) };
        let mut seen = None;
        let steps = [(state(0, 0, None), None), (state(3, 0, spent(50_000, 1000)), None), (state(3, 1, spent(50_000, 1000)), None), (state(3, 0, spent(50_400, 1100)), Some(500))];
        for (at, (state, expected)) in steps.into_iter().enumerate() {
            assert_eq!(observe_usage(&mut seen, &state).map(|usage| usage.new_tokens), expected, "{at}");
        }
        // Una sesión nueva cuenta desde su primera medida; una recuperada, no: su primera cifra es de antes.
        for (history, expected) in [(0, Some(15)), (2, None)] {
            let mut seen = None;
            observe_usage(&mut seen, &state(history, 1, None));
            assert_eq!(observe_usage(&mut seen, &state(history, 1, spent(10, 5))).map(|usage| usage.new_tokens), expected);
        }
    }

    #[test]
    fn only_a_large_context_with_history_is_summarized() {
        let needed = |used, window, history| compaction_needed(Some(&context(used, window)), history, &[]);
        assert_eq!(needed(40_000, 100_000, 1), None);
        assert_eq!(needed(50_000, 100_000, 1), Some(Compaction { percent: Some(50.0) }));
        assert_eq!(needed(130_000, 1_000_000, 1), Some(Compaction { percent: Some(13.0) }));
        assert_eq!(needed(90_000, 100_000, 0), None);
        assert_eq!(compaction_needed(Some(&ContextUsage { measured: Some(false), ..context(90_000, 100_000) }), 1, &[]), None);
    }

    #[test]
    fn the_report_for_the_principal_has_budget_usage_context_and_quota() {
        let mut ledger = Ledger::new();
        for tokens in [1000, 200] { add_to_ledger(&mut ledger, "review", TaskUsage { new_tokens: tokens, ..TaskUsage::default() }); }
        let team = AgentTeam { budget: Some(TeamBudget { team_tokens: Some(250_000), member_tokens: None }), usage: Some(ledger), ..team() };
        let (used, quota) = (context(30_000, 100_000), plan(vec![window("codex:primary", "Sesión (5 h)", 76.0, Some(5))]));
        let readings = HashMap::from([("review", (Some(&used), Some(&quota)))]);
        let plans = AccountPlans::from([("claude".to_string(), Some(plan(vec![window("session", "Sesión (5 h)", 10.0, None)]))), ("trex".into(), None)]);
        let view = team_usage_view(&team, &readings, &plans);
        assert_eq!((view.total.new_tokens, view.members["principal"].quota.as_ref().unwrap().peak), (1200, 10.0));
        let report = json!(team_usage_report(&team, view));
        assert_eq!((&report["epoch"], &report["budget"]), (&json!("epoch-1"), &json!({ "teamTokens": 250000 })));
        assert_eq!(report["members"][2], json!({ "memberId": "review", "coordinator": false, "contextPercent": 30,
            "usage": { "newTokens": 1200, "cacheReadTokens": 0, "outputTokens": 0, "costUsd": null, "requests": null },
            "account": { "key": "codex", "label": "codex", "fiveHour": { "percent": 76, "resetsAt": 5 }, "blocked": false } }));
        assert!(report["members"][1].get("account").is_none() && report["members"][1].get("contextPercent").is_none());
        assert_eq!(report["members"][0]["coordinator"], true);
    }
}
