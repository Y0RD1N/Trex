//! Lo que cuenta Codex, aplicado al estado, con la forma real de sus mensajes (`codex app-server` 0.162).
use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::{json, to_value, Value};

use crate::chat::describe::{chat_activity, AgentActivity};
use crate::chat::models::shown_usage;
use crate::chat::tasks::chat_tasks;
use crate::chat::{diff_stats, questions_of, todo_items, BaseAction, ChatItem, ChatState, CompletionStatus, DiffKind, PermissionItem, QuestionChoice, QueuedRead, ToolItem};
use crate::codex::protocol::{turn_overrides, user_input, Choices, Current};
use crate::codex::reducer::CodexAction;
use crate::json::Fields;
use crate::queue::INBOX_TOOL;
use crate::session::Provider;

fn new() -> ChatState { ChatState::new(None, None, None, None) }

/// Lo mismo que hacen las pruebas originales con una lista de acciones, encadenado.
impl ChatState {
    fn with(mut self, action: impl for<'a> FnOnce(&'a mut Self)) -> Self { action(&mut self); self }
    fn base(self, action: BaseAction) -> Self { self.with(|state| state.apply_codex(action.into())) }
    fn sent(self, id: &str) -> Self {
        self.with(|state| state.apply_codex(CodexAction::Send { id: id.into(), text: id.into(), previews: vec![], now: 1, deferred: false }))
    }
    fn rpc(self, message: Value) -> Self { self.with(|state| state.apply_codex(CodexAction::Rpc { message: &message, scope: "p1", now: 5000 })) }
    fn says(self, method: &str, params: Value) -> Self { self.rpc(json!({ "method": method, "params": params })) }
    fn asks(self, id: u64, method: &str, params: Value) -> Self { self.rpc(json!({ "id": id, "method": method, "params": params })) }
    fn started(self, item: Value) -> Self { self.says("item/started", json!({ "item": item, "threadId": "th", "turnId": "tu" })) }
    fn completed(self, item: Value) -> Self { self.says("item/completed", json!({ "item": item, "threadId": "th", "turnId": "tu" })) }
    fn answers(self, id: &str, text: &str) -> Self { self.completed(json!({ "type": "agentMessage", "id": id, "text": text })) }
    fn turn(self, id: &str) -> Self { self.says("turn/started", json!({ "turn": { "id": id } })) }
    fn done(self, id: &str, status: &str) -> Self { self.says("turn/completed", json!({ "turn": { "id": id, "status": status, "error": null } })) }
    fn thread(self, response: Value) -> Self { self.with(|state| state.apply_codex(CodexAction::Thread(&response))) }
    fn history(self, turns: Value) -> Self { self.with(|state| state.apply_codex(CodexAction::History(turns.as_array().unwrap()))) }
    fn known(self, turn: &str) -> Self { self.with(|state| state.apply_codex(CodexAction::TurnStarted(turn))) }
    fn catalog(self, data: Value, windows: &[(&str, u64)]) -> Self {
        let windows: BTreeMap<String, u64> = windows.iter().map(|(model, window)| (model.to_string(), *window)).collect();
        self.with(|state| state.apply_codex(CodexAction::Models { data: &data, windows: &windows }))
    }
    fn json(&self) -> Vec<Value> { self.items.iter().map(|item| to_value(item).unwrap()).collect() }
    fn kinds(&self) -> Vec<String> { self.json().iter().map(|item| item.text("kind").to_string()).collect() }
    fn ids(&self) -> Vec<&str> { self.items.iter().map(ChatItem::id).collect() }
    fn tools(&self) -> Vec<&ToolItem> { self.items.iter().filter_map(ChatItem::as_tool).collect() }
    fn card(&self) -> &PermissionItem { self.items.iter().rev().find_map(ChatItem::as_permission).expect("una tarjeta") }
    /// Cómo acabó la última respuesta y de qué mensajes era.
    fn outcome(&self) -> Option<(CompletionStatus, Vec<&str>)> {
        self.last_completion.as_ref().map(|last| (last.status, last.message_ids.iter().map(String::as_str).collect()))
    }
    fn response(&self) -> Vec<&str> {
        let ids = &self.last_completion.as_ref().expect("una respuesta terminada").item_ids;
        self.items.iter().filter_map(|item| match item { ChatItem::Text(text) if ids.contains(&text.id) => Some(text.text.as_str()), _ => None }).collect()
    }
}

fn old_turns() -> Value {
    json!([{ "id": "old-turn", "status": "completed", "items": [
        { "type": "userMessage", "id": "old-user", "content": [{ "type": "text", "text": "old request" }] }, { "type": "agentMessage", "id": "old-response", "text": "old plan" },
    ] }])
}

// --- Turnos ----------------------------------------------------------------------

#[test]
fn a_late_start_cannot_restart_a_completed_turn() {
    let state = new().sent("u1").turn("tu").done("tu", "completed").turn("tu");
    assert_eq!((state.pending_turns, state.turn_started_at, chat_activity(&state)), (0, None, AgentActivity::Idle));
}

#[test]
fn a_duplicate_end_or_an_old_answer_cannot_touch_the_next_turn() {
    let next = new().sent("u1").done("tu", "completed").sent("u2").turn("next").done("tu", "completed").known("tu");
    assert_eq!((next.pending_turns, next.turn_id.as_deref()), (1, Some("next")));
    assert_eq!(next.kinds().iter().filter(|kind| *kind == "turn").count(), 1);
    assert_eq!(next.done("next", "completed").pending_turns, 0);
}

#[test]
fn streamed_messages_grow_in_place_and_the_turn_closes_with_its_duration() {
    let message = |text: &str| json!({ "type": "agentMessage", "id": "msg_1", "text": text, "phase": "final_answer" });
    let delta = |text: &str| json!({ "itemId": "msg_1", "delta": text });
    let state = new().sent("u1").turn("tu").started(json!({ "type": "userMessage", "id": "um", "content": [{ "type": "text", "text": "hola" }] })).started(message(""))
        .says("item/agentMessage/delta", delta("Ho")).says("item/agentMessage/delta", delta("la"));
    assert_eq!(state.kinds(), ["user", "text"], "el mensaje de la persona no se repite");
    assert_eq!((&state.json()[1]["text"], &state.json()[1]["final"], state.turn_id.as_deref()), (&json!("Hola"), &json!(false), Some("tu")));
    assert_eq!(chat_activity(&state), AgentActivity::Working);
    let state = state.completed(message("Hola.")).says("turn/completed", json!({ "threadId": "th", "turn": { "id": "tu", "status": "completed", "durationMs": 5316 } }));
    assert_eq!(state.kinds(), ["user", "text", "turn"]);
    let items = state.json();
    assert_eq!([&items[1]["text"], &items[1]["final"], &items[2]["durationMs"]], [&json!("Hola."), &json!(true), &json!(5316)]);
    assert_eq!((state.turn_id.as_deref(), chat_activity(&state)), (None, AgentActivity::Idle));
}

#[test]
fn an_interruption_closes_running_tools_and_failures_are_told_once() {
    let state = new().sent("u1").started(json!({ "type": "commandExecution", "id": "c1", "command": "sleep 20", "status": "inProgress", "commandActions": [] })).done("tu", "interrupted");
    let items = state.json();
    assert_eq!([&items[1]["status"], &items[2]["kind"], &items[2]["tone"]], ["error", "notice", "info"]);
    assert_eq!(state.pending_turns, 0);
    let error = |message: &str, retry: bool| json!({ "error": { "message": message }, "willRetry": retry, "threadId": "th", "turnId": "t2" });
    let state = state.sent("u2").says("error", error("Reconectando", true)).says("error", error("Límite de contexto", false))
        .says("turn/completed", json!({ "turn": { "id": "t2", "status": "failed", "error": { "message": "Límite de contexto" } } }));
    let errors: Vec<_> = state.json().into_iter().filter(|item| item["tone"] == "error").map(|item| item["text"].clone()).collect();
    assert_eq!(errors, ["Límite de contexto"]);
}

#[test]
fn a_finished_turn_names_its_messages_and_only_its_own_response() {
    let state = new().history(old_turns()).sent("plan").answers("plan-response", "current plan");
    assert_eq!(state.outcome(), None, "ni el texto ni el historial cierran un turno");
    let state = state.done("plan-turn", "completed");
    assert_eq!((state.outcome(), state.response()), (Some((CompletionStatus::Completed, vec!["plan"])), vec!["current plan"]));
    let completion = state.last_completion.clone();
    let state = state.done("plan-turn", "completed").history(old_turns());
    assert_eq!(state.last_completion, completion, "ni una repetición ni el historial la publican otra vez");
    let state = state.sent("execute").answers("execute-response", "implementation").done("execute-turn", "completed");
    assert_ne!(state.last_completion.as_ref().map(|last| &last.id), completion.as_ref().map(|last| &last.id));
    assert_eq!((state.outcome(), state.response()), (Some((CompletionStatus::Completed, vec!["execute"])), vec!["implementation"]));
}

#[test]
fn a_history_that_arrives_late_does_not_move_the_response() {
    let state = new().sent("live").answers("live-response", "live plan").history(old_turns()).history(old_turns());
    assert_eq!(state.outcome(), None);
    let state = state.done("live-turn", "completed");
    assert_eq!((state.outcome(), state.response()), (Some((CompletionStatus::Completed, vec!["live"])), vec!["live plan"]));
}

#[test]
fn anything_but_a_clear_success_is_not_one() {
    for status in ["interrupted", "failed", "cancelled", "canceled", "unknown", ""] {
        let state = new().sent("plan").answers("partial", "partial plan").done("terminal", status);
        let (outcome, messages) = state.outcome().unwrap();
        assert!(outcome != CompletionStatus::Completed && messages == ["plan"] && state.pending_turns == 0, "{status}");
        let last = state.last_completion.clone();
        assert_eq!(state.done("terminal", "completed").last_completion, last, "{status}: un éxito repetido no la corrige");
    }
    let failed = new().sent("plan").says("turn/completed", json!({ "turn": { "id": "turn", "status": "completed", "error": { "message": "provider error" } } }));
    assert_eq!(failed.outcome(), Some((CompletionStatus::Failed, vec!["plan"])));
    let error = |retry: bool| json!({ "turnId": "turn", "willRetry": retry, "error": { "message": "failure" } });
    let retrying = new().sent("plan").turn("turn").says("error", error(true));
    assert_eq!(retrying.outcome(), None);
    assert_eq!(retrying.says("error", error(false)).done("turn", "completed").outcome(), Some((CompletionStatus::Failed, vec!["plan"])));
    let rejected = new().sent("plan").turn("turn").with(|state| state.apply_codex(CodexAction::SendFailed { id: "plan", message: "start failed" })).done("turn", "completed");
    assert_eq!(rejected.outcome(), Some((CompletionStatus::Failed, vec!["plan"])));
}

#[test]
fn a_new_process_or_conversation_clears_the_last_outcome() {
    let done = || new().sent("plan").answers("response", "plan").done("done", "completed");
    for action in [BaseAction::Reset, BaseAction::Rewind { id: "plan".into(), session_id: "rewound".into() }, BaseAction::Spawned] {
        let cleared = done().base(action);
        assert_eq!((cleared.outcome(), cleared.turn_item_start), (None, None));
    }
    assert_eq!(done().base(BaseAction::Spawned).done("done", "completed").outcome(), None);
    let state = done().sent("next").base(BaseAction::Spawned).answers("next-response", "next plan").done("next-turn", "completed");
    assert_eq!(state.response(), ["next plan"]);
}

#[test]
fn a_process_that_ends_never_completes_what_was_pending() {
    for (action, expected) in [(BaseAction::SpawnFailed { message: "missing executable".into() }, CompletionStatus::Failed), (BaseAction::Exit(Some(1)), CompletionStatus::Failed),
        (BaseAction::Exit(Some(0)), CompletionStatus::Interrupted), (BaseAction::Exit(None), CompletionStatus::Interrupted)] {
        let state = new().sent("plan").base(action.clone());
        assert_eq!((state.outcome(), state.pending_turns), (Some((expected, vec!["plan"])), 0), "{action:?}");
        let last = state.last_completion.clone();
        assert_eq!(state.base(action).last_completion, last);
    }
}

#[test]
fn old_ends_are_recognized_after_many_turns() {
    let state = (0..70).fold(new(), |state, index| state.sent(&format!("u{index}")).done(&format!("t{index}"), "completed")).sent("next");
    let last = state.last_completion.clone();
    let state = state.done("t0", "completed");
    assert_eq!((state.last_completion, state.pending_message_ids), (last, vec!["next".to_string()]));
}

#[test]
fn an_unknown_or_foreign_end_cannot_close_a_turn_with_identity() {
    let state = || new().history(old_turns()).sent("plan").base(BaseAction::BindTurn { id: "plan".into(), turn_id: "current".into() });
    let strange = [state().done("old-turn", "completed"), state().done("different-turn", "completed"), state().says("turn/completed", json!({ "turn": { "status": "completed" } }))];
    for state in strange { assert_eq!((state.outcome(), &state.pending_message_ids), (None, &vec!["plan".to_string()])); }
    assert_eq!(state().done("current", "completed").outcome(), Some((CompletionStatus::Completed, vec!["plan"])));

    let state = new().thread(json!({ "thread": { "id": "current" } })).sent("plan").turn("live").turn("stale").known("stale")
        .says("turn/completed", json!({ "threadId": "other", "turn": { "id": "live", "status": "completed" } }));
    assert_eq!((state.turn_id.as_deref(), state.outcome(), state.pending_turns), (Some("live"), None, 1));
}

#[test]
fn queued_messages_read_during_a_turn_do_not_count_as_sent() {
    let read = |id: &str| BaseAction::QueuedRead { messages: vec![QueuedRead { id: id.into(), text: "context".into(), previews: vec![] }] };
    let state = new().sent("plan").turn("turn-1").base(read("inbox")).base(read("inbox")).answers("response", "plan").done("turn-1", "completed");
    assert_eq!((state.outcome(), state.response(), state.pending_turns), (Some((CompletionStatus::Completed, vec!["plan"])), vec!["plan"], 0));
    assert!(!state.last_completion.as_ref().unwrap().item_ids.iter().any(|id| id == "inbox"));
    assert_eq!(state.kinds(), ["user", "user", "text", "turn"]);
}

// --- Elementos ---------------------------------------------------------------------

#[test]
fn commands_read_as_reads_searches_and_plain_commands() {
    let command = |id: &str, action: Value, extra: Value| {
        let mut item = json!({ "type": "commandExecution", "id": id, "command": "/bin/zsh -lc 'x'", "cwd": "/w", "status": "inProgress", "commandActions": [action], "aggregatedOutput": null, "exitCode": null });
        for (key, value) in extra.as_object().unwrap() { item[key] = value.clone(); }
        item
    };
    let read = json!({ "type": "read", "command": "cat notas.txt", "name": "notas.txt", "path": "/w/notas.txt" });
    let search = json!({ "type": "search", "command": "rg foo src", "query": "foo", "path": "src" });
    let output = |text: &str| json!({ "itemId": "c2", "delta": text });
    let state = new().sent("u1").started(command("c1", read.clone(), json!({})))
        .completed(command("c1", read, json!({ "status": "completed", "aggregatedOutput": "uno\n", "exitCode": 0 })))
        .started(command("c2", json!({ "type": "unknown", "command": "npm test" }), json!({})))
        .says("item/commandExecution/outputDelta", output("ok 1\n")).says("item/commandExecution/outputDelta", output("ok 2\n"))
        .started(command("c3", search.clone(), json!({}))).completed(command("c3", search, json!({ "status": "completed", "aggregatedOutput": "", "exitCode": 1 })));
    let items = state.json();
    let shown = |index: usize, input: &str| json!([items[index]["name"], items[index]["input"][input], items[index]["status"], items[index]["output"]]);
    assert_eq!(shown(1, "file_path"), json!(["Read", "/w/notas.txt", "done", "uno\n"]));
    assert_eq!(shown(2, "command"), json!(["Bash", "npm test", "running", "ok 1\nok 2\n"]));
    assert_eq!((&items[3]["name"], &items[3]["input"]["pattern"], &items[3]["status"]), (&json!("Grep"), &json!("foo"), &json!("error")), "un código distinto de 0 es un error");
}

#[test]
fn file_changes_show_one_row_per_file_with_its_diff() {
    let state = new()
        .completed(json!({ "type": "fileChange", "id": "f1", "status": "completed", "changes": [
            { "path": "/w/notas.txt", "kind": { "type": "update", "move_path": null }, "diff": "@@ -1,3 +1,3 @@\n linea uno\n-linea dos\n+línea dos editada\n linea tres\n" }] }))
        .completed(json!({ "type": "fileChange", "id": "f2", "status": "completed", "changes": [
            { "path": "/w/nuevo.txt", "kind": { "type": "add" }, "diff": "hola\nadiós\n" }, { "path": "/w/viejo.txt", "kind": { "type": "delete" }, "diff": "adiós\n" }] }));
    let tools = state.tools();
    let lines: Vec<_> = tools[0].patch.iter().flatten().map(|line| (line.kind, line.text.as_str())).collect();
    assert_eq!(lines, [(DiffKind::Ctx, "linea uno"), (DiffKind::Del, "linea dos"), (DiffKind::Add, "línea dos editada"), (DiffKind::Ctx, "linea tres")]);
    let rows: Vec<_> = tools.iter().map(|tool| (tool.id.as_str(), tool.name.as_str(), diff_stats(tool.patch.as_deref()))).map(|(id, name, stats)| (id, name, stats.added, stats.removed)).collect();
    assert_eq!(rows, [("f1", "Edit", 1, 1), ("f2#0", "Write", 2, 0), ("f2#1", "Delete", 0, 1)]);
}

#[test]
fn approvals_become_cards_that_codex_can_withdraw() {
    let actions = json!([{ "type": "unknown", "command": "rm -rf build" }]);
    let amendment = json!({ "acceptWithExecpolicyAmendment": { "execpolicy_amendment": ["rm", "-rf", "build"] } });
    let params = json!({ "kind": "command", "threadId": "th", "turnId": "tu", "itemId": "c1", "command": "/bin/zsh -lc 'rm -rf build'", "commandActions": actions,
        "availableDecisions": ["accept", amendment, "cancel"] });
    let state = new().sent("u1").started(json!({ "type": "commandExecution", "id": "c1", "command": "/bin/zsh -lc 'rm -rf build'", "status": "inProgress", "commandActions": actions }))
        .asks(0, "item/commandExecution/requestApproval", params.clone()).asks(0, "item/commandExecution/requestApproval", params);
    assert_eq!(state.kinds(), ["user", "tool", "permission"], "la misma petición no se repite");
    let card = state.card();
    assert_eq!((card.id.as_str(), card.tool_name.as_str(), card.input.text("command"), card.tool_use_id.as_deref()), ("p1:0", "Bash", "rm -rf build", Some("c1")));
    assert_eq!(card.suggestions, [json!({ "type": "rule", "label": "Permitir siempre este comando" })]);
    assert_eq!(chat_activity(&state), AgentActivity::Waiting);

    let state = state.completed(json!({ "type": "fileChange", "id": "f1", "status": "inProgress", "changes": [{ "path": "/w/a.txt", "kind": { "type": "add" }, "diff": "hola\n" }] }))
        .asks(1, "item/fileChange/requestApproval", json!({ "threadId": "th", "turnId": "tu", "itemId": "f1", "reason": "Fuera del proyecto" }));
    let card = to_value(state.card()).unwrap();
    assert_eq!(json!([card["toolName"], card["input"]["file_path"], card["description"], card["patch"]]), json!(["Write", "/w/a.txt", "Fuera del proyecto", [{ "kind": "add", "text": "hola" }]]));
    let state = state.says("serverRequest/resolved", json!({ "threadId": "th", "requestId": 1 }));
    assert_eq!(to_value(state.card()).unwrap()["state"], "denied");
}

fn answered(state: ChatState, choices: &[(&str, &[&str], &str)]) -> ChatState {
    let id = state.card().id.clone();
    let choices: Vec<_> = choices.iter().map(|(question, selected, other)| QuestionChoice { question: question.to_string(), selected: selected.iter().map(|text| text.to_string()).collect(), other: other.to_string() }).collect();
    state.with(|state| state.apply_codex(CodexAction::Answered { id: &id, choices: &choices }))
}

#[test]
fn an_answered_question_stays_in_the_thread() {
    let state = new().asks(4, "item/tool/requestUserInput", json!({ "threadId": "th", "turnId": "tu", "itemId": "call_1", "questions": [
        { "id": "readme_language", "header": "Idioma", "question": "¿En qué idioma?", "isOther": true, "isSecret": false,
            "options": [{ "label": "Español (Recommended)", "description": "En español." }, { "label": "Inglés", "description": "En inglés." }] }] }));
    let questions = questions_of(&state.card().input);
    assert_eq!((state.card().tool_name.as_str(), questions[0].options.len(), questions[0].other), ("AskUserQuestion", 2, true));
    assert_eq!((questions[0].options[0].title.as_str(), questions[0].options[0].recommended), ("Español", true));
    let state = answered(state, &[("¿En qué idioma?", &["Inglés"], "")]);
    let items = state.json();
    assert_eq!(json!([items[0]["state"], items[1]["name"], items[1]["output"], items[1]["input"]["answers"]]),
        json!(["allowed", "AskUserQuestion", "¿En qué idioma?\n→ Inglés", { "¿En qué idioma?": "Inglés" }]));
    assert_eq!(chat_activity(&state), AgentActivity::Idle);
}

#[test]
fn a_secret_answer_does_not_stay_in_the_thread() {
    let state = || new().asks(9, "item/tool/requestUserInput", json!({ "threadId": "th", "turnId": "tu", "itemId": "call_2", "questions": [
        { "id": "token", "header": "Token", "question": "¿Cuál es tu token?", "isOther": false, "isSecret": true, "options": null },
        { "id": "env", "header": "Entorno", "question": "¿Dónde despliego?", "isOther": false, "isSecret": false, "options": [{ "label": "Staging", "description": "" }] }] }));
    let shown = to_value(questions_of(&state().card().input)).unwrap();
    assert_eq!(json!([shown[0]["kind"], shown[0]["secret"], shown[0]["other"], shown[0]["options"]]), json!(["text", true, true, []]), "sin opciones se responde escribiendo");
    assert_eq!(json!([shown[1]["kind"], shown[1]["other"], shown[1]["secret"]]), json!(["choice", false, false]), "sin isOther solo valen las opciones");
    let items = answered(state(), &[("¿Cuál es tu token?", &[], "s3cr3t"), ("¿Dónde despliego?", &[], "")]).json();
    assert_eq!(items[1]["input"]["answers"], json!({ "¿Cuál es tu token?": "••••••" }));
    assert!(!items[1].text("output").contains("s3cr3t"));
    assert_eq!(answered(state(), &[]).json()[1]["input"]["answers"], json!({}), "omitida: queda sin respuestas");
}

#[test]
fn plans_and_task_lists_grow_in_a_single_row() {
    let plan = |status: &str| json!({ "threadId": "th", "turnId": "tu", "plan": [{ "step": "Leer", "status": "completed" }, { "step": "Editar", "status": status }] });
    let state = new().sent("u1").says("turn/plan/updated", plan("inProgress")).says("turn/plan/updated", plan("completed")).started(json!({ "type": "plan", "id": "tu-plan", "text": "" }))
        .says("item/plan/delta", json!({ "itemId": "tu-plan", "delta": "# Plan\n" })).says("item/plan/delta", json!({ "itemId": "tu-plan", "delta": "- Paso" }));
    let tools = state.tools();
    assert_eq!(tools.len(), 2);
    assert_eq!(to_value(todo_items(&tools[0].input).iter().map(|todo| todo.status).collect::<Vec<_>>()).unwrap(), json!(["completed", "completed"]));
    assert_eq!((tools[1].name.as_str(), tools[1].input.text("plan")), ("ExitPlanMode", "# Plan\n- Paso"));
    let state = state.completed(json!({ "type": "plan", "id": "tu-plan", "text": "# Plan\n- Paso\n" }));
    assert_eq!((state.tools()[1].input.text("plan"), state.outcome()), ("# Plan\n- Paso\n", None), "un plan no cierra el turno");
    assert!(state.done("tu", "completed").last_completion.unwrap().item_ids.iter().any(|id| id == "tu-plan"));
}

#[test]
fn only_an_accepted_task_list_replaces_the_previous_one() {
    let plan = json!({ "plan": [{ "step": "Revisar", "status": "in_progress" }, { "step": "Validar", "status": "pending" }] });
    let call = |id: &str, server: &str, arguments: &Value, status: &str, result: Value| {
        json!({ "type": "mcpToolCall", "id": id, "server": server, "tool": "trex_update_tasks", "arguments": arguments, "status": status, "result": result })
    };
    let ok = json!({ "isError": false, "content": [] });
    let accepted = || new().completed(call("previous", "trex_inbox", &json!({ "plan": [{ "step": "Keep", "status": "pending" }] }), "completed", ok.clone()));
    let titles = |state: &ChatState| chat_tasks(&state.items, Provider::Codex.name()).into_iter().map(|task| task.title).collect::<Vec<_>>();
    assert_eq!(titles(&accepted().completed(call("new", "trex_inbox", &plan, "completed", ok.clone()))), ["Revisar", "Validar"]);
    let failures = [call("new", "trex_inbox", &plan, "completed", json!({ "isError": true, "content": [] })), call("new", "trex_inbox", &plan, "completed", Value::Null),
        call("new", "trex_inbox", &json!({ "plan": [null] }), "completed", ok.clone()), call("new", "foreign", &plan, "completed", ok.clone()), call("new", "trex_inbox", &plan, "inProgress", ok.clone())];
    for item in failures { assert_eq!(titles(&accepted().completed(item.clone())), ["Keep"], "{item}"); }
}

#[test]
fn the_inbox_tool_is_one_row_and_its_request_changes_nothing() {
    let item = |status: &str, success: Value, text: &str| json!({ "type": "dynamicToolCall", "id": "tool-1", "tool": INBOX_TOOL, "arguments": {}, "status": status, "success": success,
        "contentItems": [{ "type": "inputText", "text": text }, { "type": "inputImage", "imageUrl": "data:image/png;base64,AAAA" }] });
    let running = || new().started(item("inProgress", Value::Null, ""));
    assert_eq!(running().json()[0]["status"], "running");
    let done = running().completed(item("completed", json!(true), "Recibo: image-receipt"));
    assert_eq!((done.items.len(), done.tools()[0].name.as_str(), &done.json()[0]["status"]), (1, INBOX_TOOL, &json!("done")));
    let output = done.tools()[0].output.clone().unwrap();
    assert!(output.contains("image-receipt") && !output.contains("base64"), "{output}");
    assert_eq!(running().completed(item("completed", json!(false), "cannot read storage")).json()[0]["status"], "error");
    let asked = new().rpc(json!({ "id": "request-1", "method": "item/tool/call", "params": { "tool": INBOX_TOOL, "arguments": {}, "callId": "call-1" } }));
    assert_eq!(asked, new());
}

#[test]
fn a_generated_image_is_a_tool_without_its_bytes() {
    let picture = |status: &str| json!({ "type": "imageGeneration", "id": "i", "status": status, "revisedPrompt": "flower", "result": "INLINE_BYTES" });
    let running = new().started(picture("in_progress"));
    assert_eq!(running.json()[0]["status"], "running");
    for state in [running.completed(picture("completed")), new().history(json!([{ "id": "u", "status": "completed", "items": [picture("completed")] }]))] {
        assert_eq!((state.tools().len(), state.tools()[0].name.as_str(), &state.json()[0]["status"]), (1, "GenerateImage", &json!("done")));
        assert!(!to_value(&state).unwrap().to_string().contains("INLINE_BYTES"));
    }
    let mut limited = picture("failed");
    limited["failure"] = json!({ "type": "usageLimitExceeded" });
    let limited = new().completed(limited).json();
    assert!(limited[0]["status"] == "error" && limited[0].text("output").contains("límite"), "{limited:?}");
}

#[test]
fn a_review_result_is_shown_once_even_if_codex_sends_it_twice() {
    let review = "[P2] Quita la resta de más en average.";
    let (exited, message) = (json!({ "type": "exitedReviewMode", "id": "r1", "review": review }), |text: &str| json!({ "type": "agentMessage", "id": "m1", "text": text, "phase": "final_answer" }));
    let state = new().completed(json!({ "type": "enteredReviewMode", "id": "r0", "review": "cambios sin confirmar" })).completed(exited.clone()).started(message("")).completed(message(review));
    assert_eq!(state.kinds(), ["notice", "text"]);
    assert_eq!(new().completed(message(review)).completed(exited.clone()).ids(), ["m1"]);
    assert_eq!(new().completed(exited).json()[0]["text"], review);
}

// --- Avisos, uso y ajustes ------------------------------------------------------------

#[test]
fn the_warning_about_the_questions_feature_is_hidden() {
    let warned = |message: &str| new().says("warning", json!({ "threadId": "th", "message": message })).json().iter().map(|item| item.text("text").to_string()).collect::<Vec<_>>();
    assert!(warned("Under-development features enabled: default_mode_request_user_input. Under-development features are incomplete and may behave unpredictably.").is_empty());
    assert_eq!(warned("Under-development features enabled: default_mode_request_user_input, code_mode. They may break."), ["Under-development features enabled: code_mode. They may break."]);
    assert_eq!(warned("Otra advertencia."), ["Otra advertencia."]);
}

#[test]
fn notices_are_shown_once_and_the_exit_denies_what_was_pending() {
    let old = json!({ "threadId": null, "message": "Config antigua" });
    let state = new().base(BaseAction::Spawned).says("warning", old.clone()).says("warning", old)
        .says("model/rerouted", json!({ "threadId": "th", "turnId": "tu", "fromModel": "gpt-6.1-sol", "toModel": "gpt-6-sol", "reason": "x" }))
        .says("account/rateLimits/updated", json!({ "rateLimits": { "primary": { "usedPercent": 7 }, "rateLimitReachedType": null } }))
        .says("account/rateLimits/updated", json!({ "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 1792295892 }, "rateLimitReachedType": "primary" } }))
        .sent("u1").asks(2, "item/commandExecution/requestApproval", json!({ "itemId": "c1", "command": "ls", "availableDecisions": ["accept", "decline"] })).base(BaseAction::Exit(Some(1)));
    let items = state.json();
    let tones: Vec<_> = items.iter().filter(|item| item["kind"] == "notice").map(|item| item.text("tone")).collect();
    assert_eq!(tones, ["warn", "info", "warn"]);
    assert_eq!((state.model.as_deref(), &to_value(state.process).unwrap(), &items.last().unwrap()["state"]), (Some("gpt-6-sol"), &json!("exited"), &json!("denied")));
    assert_eq!(chat_activity(&state), AgentActivity::Idle);
}

#[test]
fn plan_usage_updates_only_bring_what_changed() {
    let week = |percent: u64| json!({ "usedPercent": percent, "windowDurationMins": 10080, "resetsAt": 1792472308 });
    let read = json!({ "rateLimits": { "limitId": "codex", "primary": week(21), "secondary": null, "credits": { "hasCredits": false, "unlimited": false, "balance": "0" }, "planType": "prolite" },
        "rateLimitsByLimitId": { "codex": { "limitId": "codex", "primary": week(21), "secondary": null, "planType": "prolite" } }, "rateLimitResetCredits": { "availableCount": 2, "credits": [] } });
    let state = new().with(|state| state.apply_codex(CodexAction::Plan(&read)));
    let plan = to_value(&state.plan).unwrap();
    assert_eq!(json!([plan["plan"], plan["resetCredits"]]), json!(["Pro Lite", 2]));
    let window = &plan["windows"][0];
    assert_eq!(json!([window["label"], window["percent"], window["resetsAt"], window["headline"]]), json!(["Semana", 21, 1792472308000u64, true]));
    let state = state.says("account/rateLimits/updated", json!({ "rateLimits": { "limitId": "codex", "primary": week(24), "planType": null,
        "secondary": { "usedPercent": 80, "windowDurationMins": 300, "resetsAt": 1792000000 } } }));
    let plan = to_value(&state.plan).unwrap();
    let windows: Vec<_> = plan.list("windows").iter().map(|window| json!([window["label"], window["percent"], window["severity"], window["headline"] == true])).collect();
    assert_eq!(windows, [json!(["Semana", 24, "normal", false]), json!(["Sesión (5 h)", 80, "warning", true])]);
    assert_eq!((json!([plan["plan"], plan["resetCredits"]]), state.items.len()), (json!(["Pro Lite", 2]), 0), "sin llegar al límite no hay aviso");
}

#[test]
fn context_counts_the_last_request_and_keeps_the_total_of_the_conversation() {
    let usage = |last: Value, total: Value, window: Value| json!({ "threadId": "th", "tokenUsage": { "last": last, "total": total, "modelContextWindow": window } });
    let state = new().says("thread/tokenUsage/updated", usage(json!({ "totalTokens": 20876, "inputTokens": 20871, "outputTokens": 5 }), json!({ "totalTokens": 64000 }), json!(475000)));
    assert_eq!(to_value(&state.usage).unwrap(), json!({ "used": 20876, "window": 475000, "parts": [], "reserve": null, "total": 64000 }));
    let usage = state.says("thread/tokenUsage/updated", usage(json!({ "inputTokens": 30000, "outputTokens": 200 }), Value::Null, Value::Null)).usage.unwrap();
    assert_eq!((usage.used, usage.window, usage.total), (30200, Some(475000), None), "sin ventana nueva se conserva la anterior");
}

#[test]
fn the_window_of_the_chosen_model_shows_from_the_start() {
    let catalog = json!([{ "id": "a", "model": "gpt-6.1-sol", "displayName": "Sol" }, { "id": "b", "model": "gpt-6-luna", "displayName": "Luna" }]);
    let shown = |state: &ChatState| shown_usage(state).map(|usage| (usage.used, usage.window));
    let state = new().catalog(catalog.clone(), &[("gpt-6.1-sol", 475000), ("gpt-6-luna", 258400)]).thread(json!({ "thread": { "id": "th" }, "model": "gpt-6.1-sol" }));
    assert_eq!(shown(&state), Some((0, Some(475000))));
    let state = state.base(BaseAction::Model("gpt-6-luna".into()));
    assert_eq!(shown(&state), Some((0, Some(258400))));
    let measured = state.says("thread/tokenUsage/updated", json!({ "tokenUsage": { "last": { "totalTokens": 9000 }, "total": { "totalTokens": 9000 }, "modelContextWindow": 475000 } }));
    assert_eq!(shown(&measured), Some((9000, Some(475000))), "lo medido manda");
    assert_eq!(shown(&new().catalog(catalog, &[])), None, "sin ventana conocida no se inventa nada");
}

#[test]
fn models_effort_and_mode_come_from_codex() {
    let state = new().catalog(json!([
        { "id": "gpt-6.1-sol", "displayName": "GPT-6.1-Sol", "hidden": false, "supportedReasoningEfforts": [{ "reasoningEffort": "low" }, { "reasoningEffort": "ultra" }], "defaultReasoningEffort": "low" },
        { "id": "gpt-reserve", "displayName": "GPT-Reserve", "hidden": true, "supportedReasoningEfforts": [] },
    ]), &[]).thread(json!({ "thread": { "id": "th-1" }, "model": "gpt-6.1-sol", "reasoningEffort": "xhigh", "approvalPolicy": "on-request", "sandbox": { "type": "workspaceWrite" } }));
    let models: Vec<_> = state.models.iter().map(|model| (model.value.as_str(), model.featured, model.efforts.join(","), model.default_effort.as_deref())).collect();
    assert_eq!(models, [("gpt-6.1-sol", true, "low,ultra".to_string(), Some("low"))]);
    let shown = |state: &ChatState| json!([state.session_id, state.model, state.effort, state.permission_mode]);
    assert_eq!(shown(&state), json!(["th-1", "gpt-6.1-sol", "xhigh", "auto"]));
    let state = state.says("thread/settings/updated", json!({ "threadSettings": { "model": "gpt-6-luna", "effort": "low", "sandboxPolicy": { "type": "readOnly" }, "collaborationMode": { "mode": "plan" } } }));
    assert_eq!(shown(&state), json!(["th-1", "gpt-6-luna", "low", "plan"]));
    let state = new().base(BaseAction::Effort("low".into())).thread(json!({ "thread": { "id": "th-2" }, "model": "gpt-6.1-sol", "reasoningEffort": "xhigh", "sandbox": { "type": "readOnly" } }));
    assert_eq!(shown(&state), json!(["th-2", "gpt-6.1-sol", "low", "read-only"]), "lo elegido en el chat manda");
}

#[test]
fn a_planner_effort_survives_the_thread_and_reaches_the_turn() {
    let state = ChatState::new(Some("plan"), Some("planner-model"), Some("ultra"), None).thread(json!({ "thread": { "id": "thread" }, "model": "profile-model", "reasoningEffort": "low" }))
        .history(json!([])).base(BaseAction::Spawned).base(BaseAction::Reset);
    assert_eq!((state.effort.as_deref(), state.effort_choice.as_deref()), (Some("ultra"), Some("ultra")));
    let chosen = Choices { mode: state.mode_choice, model: state.model_choice, effort: state.effort_choice, fast: None };
    let turn = turn_overrides(&chosen, Current { model: Some("profile-model"), effort: Some("low"), fast_tier: None });
    assert_eq!(json!([turn["effort"], turn["model"]]), json!(["ultra", "planner-model"]));
    assert_eq!(turn["collaborationMode"], json!({ "mode": "plan", "settings": { "model": "planner-model", "reasoning_effort": "ultra", "developer_instructions": null } }));
    let inherited = ChatState::new(Some("plan"), Some("planner-model"), None, None).thread(json!({ "thread": { "id": "thread" }, "reasoningEffort": "low" }));
    assert_eq!((inherited.effort.as_deref(), inherited.effort_choice), (Some("low"), None));
}

#[test]
fn the_mode_shown_is_the_one_that_will_apply() {
    let mode = |settings: Value| {
        let mut response = json!({ "thread": { "id": "th" }, "model": "m" });
        for (key, value) in settings.as_object().unwrap() { response[key] = value.clone(); }
        new().thread(response).permission_mode
    };
    assert_eq!(mode(json!({ "sandbox": { "type": "dangerFullAccess" }, "approvalPolicy": "never" })).as_deref(), Some("full"));
    assert_eq!(mode(json!({ "sandbox": { "type": "dangerFullAccess" }, "approvalPolicy": "on-request" })).as_deref(), Some("auto"), "preguntando no es «Permitir todo»");
    assert_eq!(mode(json!({ "sandbox": { "type": "workspaceWrite" }, "approvalPolicy": "on-request" })).as_deref(), Some("auto"));
    let settings = json!({ "threadSettings": { "model": "m", "approvalPolicy": "on-request", "sandboxPolicy": { "type": "workspaceWrite" }, "collaborationMode": { "mode": "default" } } });
    let chosen = new().base(BaseAction::Mode("full".into())).says("thread/settings/updated", settings.clone());
    assert_eq!(chosen.permission_mode.as_deref(), Some("full"), "hasta el siguiente turno, el hilo conserva el anterior");
    assert_eq!(new().says("thread/settings/updated", settings).permission_mode.as_deref(), Some("auto"));
}

#[test]
fn the_speed_of_the_thread_is_its_service_tier_until_one_is_chosen() {
    let tier = |tier: Value| json!({ "threadSettings": { "model": "gpt-6.1-sol", "serviceTier": tier } });
    let state = new().thread(json!({ "thread": { "id": "th" }, "model": "gpt-6.1-sol", "serviceTier": "priority" }));
    assert!(state.fast);
    let state = state.says("thread/settings/updated", tier(json!("default")));
    assert!(!state.fast);
    assert!(state.base(BaseAction::Fast(true)).says("thread/settings/updated", tier(Value::Null)).fast);
}

// --- Historial -------------------------------------------------------------------------

#[test]
fn history_shows_saved_turns_and_replaces_itself() {
    let turns = json!([{ "id": "t1", "status": "completed", "durationMs": 7720, "items": [
        { "type": "userMessage", "id": "u1", "content": [{ "type": "image", "url": "data:image/png;base64,AAAA" }, { "type": "text", "text": "¿De qué color es?" }] },
        { "type": "reasoning", "id": "r1", "summary": ["Miro la imagen"], "content": [] }, { "type": "agentMessage", "id": "m1", "text": "Es roja.", "phase": "final_answer" },
        { "type": "commandExecution", "id": "c1", "command": "ls", "status": "inProgress", "commandActions": [] }] },
        { "id": "t2", "status": "interrupted", "items": [{ "type": "userMessage", "id": "u2", "content": [{ "type": "text", "text": "sigue" }] }] }]);
    let state = new().sent("new").history(turns.clone());
    assert_eq!(state.kinds(), ["user", "thinking", "text", "tool", "turn", "user", "notice", "user"]);
    let items = state.json();
    assert_eq!(items[0], json!({ "kind": "user", "id": "u1", "text": "¿De qué color es?", "images": 1, "previews": ["data:image/png;base64,AAAA"], "providerTurnId": "t1" }));
    assert_eq!((&items[1]["text"], &items[3]["status"], state.ids().last()), (&json!("Miro la imagen"), &json!("done"), Some(&"new")), "una herramienta cortada no queda girando");
    assert_eq!(state.history(json!([turns[0]])).ids(), ["u1", "r1", "m1", "c1", "t-t1", "new"]);
}

#[test]
fn a_recovered_message_hides_the_labels_of_its_images() {
    let text = "[Imagen 2] compárala con [Imagen 1].";
    let images: Vec<_> = [("image/png", "AAAA"), ("image/jpeg", "BBBB")].map(|(media, data)| crate::chat::OutgoingImage { media_type: media.into(), data: data.into() }).to_vec();
    let state = new().history(json!([{ "id": "t", "status": "completed", "items": [{ "type": "userMessage", "id": "u", "content": user_input(text, &images, &[]) }] }]));
    let user = state.items[0].as_user().unwrap();
    assert_eq!((user.text.as_str(), user.previews.join(" ")), (text, "data:image/png;base64,AAAA data:image/jpeg;base64,BBBB".to_string()));
}

#[test]
fn a_very_long_history_stays_linear() {
    let turns: Vec<Value> = (0..600u64).map(|turn| {
        let mut items = vec![json!({ "type": "userMessage", "id": format!("u{turn}"), "content": [{ "type": "text", "text": format!("mensaje {turn}") }] })];
        items.extend((0..58).map(|n| json!({ "type": "commandExecution", "id": format!("c{turn}-{n}"), "command": format!("echo {n}"), "status": "completed", "aggregatedOutput": "ok", "exitCode": 0 })));
        items.push(json!({ "type": "agentMessage", "id": format!("a{turn}"), "text": format!("respuesta {turn}") }));
        json!({ "id": format!("tu{turn}"), "status": "completed", "startedAt": 1_700_000_000 + turn, "completedAt": 1_700_000_001 + turn, "durationMs": 1000, "items": items })
    }).collect();
    let started = Instant::now();
    let state = new().history(json!(turns));
    let elapsed = started.elapsed();
    let count = |kind: fn(&ChatItem) -> bool| state.items.iter().filter(|item| kind(item)).count();
    assert_eq!([count(|item| matches!(item, ChatItem::User(_))), count(|item| matches!(item, ChatItem::Tool(_))), count(|item| matches!(item, ChatItem::Turn(_)))], [600, 600 * 58, 600]);
    assert_eq!(state.history_count, state.items.len());
    let first = state.ids().iter().position(|id| *id == "c1-0").unwrap();
    assert!(state.items[first - 1].as_user().is_some() && state.items[first].as_tool().unwrap().at == Some(1_700_000_001_000));
    assert!(elapsed.as_secs() < 4, "36.000 elementos tardaron {elapsed:?}");
    let repeated = new().history(json!([{ "id": "t1", "status": "completed", "items": [
        { "type": "agentMessage", "id": "m", "text": "uno" }, { "type": "agentMessage", "id": "n", "text": "dos" }, { "type": "agentMessage", "id": "m", "text": "tres" }] }]));
    assert_eq!(repeated.json()[..2].iter().map(|item| item.text("text")).collect::<Vec<_>>(), ["tres", "dos"], "uno repetido sustituye al anterior en su sitio");
}
