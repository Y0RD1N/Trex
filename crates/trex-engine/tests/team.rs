//! Los casos grabados de los equipos, repetidos con el de Rust y sesiones simuladas. Cómo se leen los fallos: `support/group.rs`.
mod support;

use serde_json::{json, Value};
use support::assistant::settle;
use support::group::{case, open, run_all};
use trex_engine::group::{BeforeSend, GroupSession};
use trex_engine::session::Outgoing;
use trex_engine::team::{restore_agent_team, TeamSession};
use trex_engine::{ChatSession, Provider};

#[test]
fn matches_the_reference() { run_all("team", TeamSession::new); }

fn task(key: &str, member: &str) -> Value { json!({ "key": key, "memberId": member, "instruction": "Haz que el buscador ignore las tildes." }) }
fn reply(member: &str, id: &str, text: &str) -> Value {
    json!({ "member": member, "items": [{ "kind": "text", "id": id, "messageId": id, "text": text, "final": true }], "end": "completed" })
}

/// Lo que ven de un equipo los demás: el registro del proyecto, el móvil y la lista de chats.
#[tokio::test(start_paused = true)]
async fn a_team_looks_like_a_chat_from_outside() {
    let (team, _events) = open(&case("team", "delegacion-completa"), TeamSession::new);
    let session = team.session.clone();
    assert_eq!(session.locked().as_deref(), Some("Un flujo de trabajo controla esta sesión ahora mismo."), "todavía se abre");
    settle(50).await;
    let members = session.members();
    let known: Vec<_> = members.iter().map(|member| (member.id.as_str(), member.label.as_str(), member.peer.as_str())).collect();
    assert_eq!(known, [("principal", "Ana · Principal", "t-team-1-principal"), ("codigo", "Bruno · Implementación", "t-team-1-codigo"), ("revision", "Carla · Revisión de código", "t-team-1-revision")]);
    assert_eq!((session.agent(), session.provider(), session.locked()), ("Claude 1".into(), Provider::Claude, None));
    assert_eq!(session.clone().before_send(Outgoing::default()).await, BeforeSend::Continue);

    let todos = json!({ "todos": [{ "content": "Repartir", "status": "pending" }] });
    team.step(json!({ "member": "principal", "items": [{ "kind": "tool", "id": "t1", "name": "TodoWrite", "input": todos, "status": "done", "output": "ok", "patch": null }] })).await;
    let titles = || session.tasks().expect("lleva sus tareas").iter().map(|task| (task.title.clone(), task.owner.clone())).collect::<Vec<_>>();
    assert_eq!(titles(), [("Repartir".to_string(), "Ana".to_string())], "mientras no reparte nada, las del principal");
    team.step(json!({ "journal": { "tasks": [task("tildes", "codigo")] } })).await;
    team.step(json!({ "advance": 750 })).await;
    assert_eq!(titles(), [("Haz que el buscador ignore las tildes.".to_string(), "Bruno".to_string())]);
    assert!(session.clone().group().is_some());
}

/// El equipo no necesita una ventana: reparte y entrega los informes aunque nadie haya abierto el chat.
#[tokio::test(start_paused = true)]
async fn nobody_has_to_look_for_the_team_to_work() {
    let (team, _events) = open(&case("team", "delegacion-completa"), TeamSession::new);
    settle(50).await;
    team.step(json!({ "do": "send", "text": "Haz que el buscador ignore las tildes." })).await;
    team.step(json!({ "journal": { "tasks": [task("tildes", "codigo")] } })).await;
    for step in [reply("principal", "p-1", "Repartido."), json!({ "advance": 1500 }), reply("codigo", "c-1", "Hecho."), json!({ "advance": 750 }), reply("principal", "p-2", "Comprobado."), json!({ "advance": 750 })] { team.step(step).await; }
    let (saved, view) = (team.session.saved().value, team.session.view());
    assert_eq!((&saved["phase"], &view["snapshot"]["tasks"][0]["report"]), (&json!("completed"), &json!("Hecho.")));
}

/// Un equipo quieto se consulta cada poco y no molesta a nadie.
#[tokio::test(start_paused = true)]
async fn a_quiet_team_does_not_change() {
    let (team, _events) = open(&case("team", "delegacion-completa"), TeamSession::new);
    settle(50).await;
    team.step(json!({ "show": true })).await;
    let changes = team.session.changes();
    let before = *changes.borrow();
    team.step(json!({ "advance": 10_000 })).await;
    assert_eq!(*changes.borrow(), before);
}

/// Un informe enorme conserva su resultado: se entrega recortado y se dice.
#[tokio::test(start_paused = true)]
async fn an_oversized_report_keeps_its_status() {
    let (team, _events) = open(&case("team", "delegacion-completa"), TeamSession::new);
    settle(50).await;
    team.step(json!({ "journal": { "tasks": [task("tildes", "codigo")] } })).await;
    team.step(json!({ "advance": 1500 })).await;
    team.step(reply("codigo", "c-1", &"ñ".repeat(900_010))).await;
    team.step(json!({ "advance": 750 })).await;
    let task = &team.session.view()["snapshot"]["tasks"][0];
    let report = task["report"].as_str().expect("informe");
    let (kept, note) = report.split_at(report.find("\n\n").expect("aviso"));
    assert_eq!((task["status"].as_str(), kept.chars().count()), (Some("completed"), 900_000));
    assert_eq!(note, "\n\n[Informe recortado por tamaño; el texto completo sigue en el historial del subagente.]");
}

/// Al volver a abrir Trex: lo que estaba en marcha queda en pausa, y lo que guardó otra versión no se pierde.
#[tokio::test(start_paused = true)]
async fn a_recovered_team_waits_for_the_person_and_keeps_what_it_does_not_know() {
    let mut saved = case("team", "delegacion-completa");
    saved["saved"]["novedad"] = json!({ "de": "otra versión" });
    saved["saved"] = restore_agent_team(&saved["saved"]).expect("un equipo entero");
    assert_eq!(saved["saved"]["phase"], "paused");
    let (team, _events) = open(&saved, TeamSession::new);
    team.step(json!({ "show": true })).await;
    assert!(matches!(team.session.clone().before_send(Outgoing::default()).await, BeforeSend::Blocked(_)));
    team.step(json!({ "do": "request", "action": { "do": "resume" } })).await;
    let now = team.session.saved();
    assert_eq!((now.field, &now.value["phase"], &now.value["novedad"]), ("agentTeam", &json!("running"), &saved["saved"]["novedad"]));

    let refused = team.session.clone().request(json!({ "do": "volar" })).await;
    assert!(refused.expect_err("no existe").starts_with("No se entiende lo que se pide al equipo"));
}

/// La cuota de las cuentas se lee sin gastar nada: si a una no le queda margen, sus tareas no empiezan.
#[cfg(feature = "claude")]
#[tokio::test(start_paused = true)]
async fn the_quota_of_an_account_is_read_before_anybody_uses_it() {
    let mut quota = case("team", "cuota-alta");
    quota["members"]["revision"] = json!({});
    let limits = json!({ "five_hour": { "utilization": 99, "resets_at": "2027-01-15T10:00:00Z" } });
    quota["backend"] = json!({ "agent_spawn": [{ "type": "control_response", "response": { "request_id": "trex-usage", "subtype": "success", "response": { "rate_limits": limits } } }] });
    let (team, _events) = open(&quota, TeamSession::new);
    settle(50).await;
    let members = &team.session.view()["usage"]["members"];
    assert_eq!((&members["fuentes"]["quota"]["blocked"], &members["fuentes"]["quota"]["fiveHour"]["percent"], &members["revision"]["quota"]), (&json!(true), &json!(99), &json!(null)));
    team.step(json!({ "journal": { "tasks": [task("buscar", "fuentes")] } })).await;
    team.step(json!({ "advance": 1500 })).await;
    assert_eq!(team.session.view()["snapshot"]["tasks"][0]["report"], "La cuenta Claude 2 de Dora está al 99 % de su cuota. La delegación no se inició: asígnala a otro colaborador con margen.");
}

/// Cerrar el equipo suelta todo: ni las sesiones ni el reparto lo mantienen vivo.
#[tokio::test(start_paused = true)]
async fn a_closed_team_goes_away() {
    let (team, _events) = open(&case("team", "delegacion-completa"), TeamSession::new);
    team.step(json!({ "show": true })).await;
    let session = std::sync::Arc::downgrade(&team.session);
    team.step(json!({ "do": "close" })).await;
    team.step(json!({ "member": "principal", "state": { "pendingTurns": 1 } })).await;
    team.step(json!({ "advance": 4000 })).await;
    drop(team);
    settle(50).await;
    assert!(session.upgrade().is_none());
}
