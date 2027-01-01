//! El presupuesto de tokens nuevos del equipo; las lecturas de caché no cuentan. De `src/teamBudget.ts`.
//!
//! Se comprueba antes de cada encargo: si está agotado, el encargo no empieza y el equipo se pausa para que la persona
//! decida si lo amplía.
use std::collections::BTreeMap;

use serde::Serialize;

use super::model::AgentTeam;
use crate::chat::format::{format_number, format_tokens};

pub const BUDGET_EXHAUSTED: &str = "Presupuesto agotado";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BudgetUse { pub used: u64, pub limit: Option<u64>, pub remaining: Option<u64> }

impl BudgetUse {
    fn new(used: u64, limit: Option<u64>) -> Self { Self { used, limit, remaining: limit.map(|limit| limit.saturating_sub(used)) } }
    fn exhausted(&self) -> Option<u64> { self.limit.filter(|limit| self.used >= *limit) }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamBudgetUse { pub team: BudgetUse, pub members: BTreeMap<String, BudgetUse> }

fn team_use(team: &AgentTeam) -> BudgetUse {
    let used = team.usage.iter().flat_map(BTreeMap::values).map(|usage| usage.new_tokens).sum();
    BudgetUse::new(used, team.budget.and_then(|budget| budget.team_tokens))
}

/// El límite por agente solo vale para los subagentes.
fn member_use(team: &AgentTeam, member: &str) -> BudgetUse {
    let used = team.usage.as_ref().and_then(|usage| usage.get(member)).map_or(0, |usage| usage.new_tokens);
    BudgetUse::new(used, team.budget.and_then(|budget| budget.member_tokens).filter(|_| member != team.master.id))
}

/// Lo que ha usado el equipo y cada miembro.
pub fn team_budget_use(team: &AgentTeam) -> TeamBudgetUse {
    TeamBudgetUse { team: team_use(team), members: team.members().map(|member| (member.id.clone(), member_use(team, &member.id))).collect() }
}

/// Por qué no se puede empezar un encargo; nada mientras quede presupuesto.
pub fn budget_refusal(team: &AgentTeam, member: &str) -> Option<String> {
    let total = team_use(team);
    if let Some(limit) = total.exhausted() {
        return Some(format!("{BUDGET_EXHAUSTED}: el equipo ha usado {} de {} tokens nuevos.", format_tokens(total.used), format_tokens(limit)));
    }
    let own = member_use(team, member);
    let limit = own.exhausted()?;
    let name = team.worker(member).map_or(member, |member| &member.name);
    Some(format!("{BUDGET_EXHAUSTED}: {name} ha usado {} de {} tokens nuevos por agente.", format_tokens(own.used), format_tokens(limit)))
}

/// Lo que queda para un encargo: lo menor entre el equipo y el agente.
pub fn budget_remaining(team: &AgentTeam, member: &str) -> Option<u64> {
    [team_use(team).remaining, member_use(team, member).remaining].into_iter().flatten().min()
}

/// Una orientación para el subagente: el límite de verdad se aplica antes de empezar.
pub fn budget_note(remaining: Option<u64>) -> String {
    let Some(remaining) = remaining else { return String::new() };
    format!(" Presupuesto orientativo restante: {} tokens; trabaja de forma económica (lee solo lo necesario, informes breves).", format_number(remaining as f64))
}

#[cfg(test)]
mod tests {
    use super::super::model::tests::team;
    use super::super::model::{TaskUsage, TeamBudget};
    use super::*;

    fn spent(team_tokens: Option<u64>, member_tokens: Option<u64>, usage: &[(&str, u64)]) -> AgentTeam {
        let usage = usage.iter().map(|(id, new_tokens)| (id.to_string(), TaskUsage { new_tokens: *new_tokens, ..TaskUsage::default() })).collect();
        AgentTeam { budget: Some(TeamBudget { team_tokens, member_tokens }), usage: Some(usage), ..team() }
    }

    #[test]
    fn only_an_exhausted_budget_stops_a_task() {
        let team = spent(Some(1000), Some(300), &[("principal", 400), ("implement", 300)]);
        let used = team_budget_use(&team);
        assert_eq!(used.team, BudgetUse { used: 700, limit: Some(1000), remaining: Some(300) });
        assert_eq!(used.members["principal"], BudgetUse { used: 400, limit: None, remaining: None });
        assert_eq!(budget_refusal(&team, "implement").as_deref(), Some("Presupuesto agotado: implement ha usado 300 de 300 tokens nuevos por agente."));
        assert_eq!((budget_refusal(&team, "review"), budget_remaining(&team, "review")), (None, Some(300)));
        let over = spent(Some(1000), Some(300), &[("principal", 1200)]);
        assert_eq!(budget_refusal(&over, "review").as_deref(), Some("Presupuesto agotado: el equipo ha usado 1,2 k de 1 k tokens nuevos."));
        assert_eq!((budget_refusal(&self::team(), "implement"), budget_remaining(&self::team(), "implement")), (None, None));
    }

    #[test]
    fn the_subagent_knows_how_much_is_left() {
        assert_eq!(budget_note(None), "");
        assert_eq!(budget_note(Some(12_345)), " Presupuesto orientativo restante: 12.345 tokens; trabaja de forma económica (lee solo lo necesario, informes breves).");
    }
}
