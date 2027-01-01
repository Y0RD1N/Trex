//! El servidor `trex_inbox` dentro del proceso de Claude, y el recibo con el que Codex confirma que leyó la cola.
//! De `src/inboxProtocol.ts`.
use serde_json::{json, Value};

use super::{inbox_content, inbox_receipt_header, inbox_tool, QueueReceipt, QueueSnapshot, INBOX_SERVER, INBOX_TOOL};
use crate::backend::{BoxFuture, Failure};
use crate::chat::references::FILE_SHARING_INSTRUCTIONS;
use crate::chat::tasks::{parse_task_plan, task_instructions, task_tool, TASK_TOOL};
use crate::coordination::{is_coordination_tool, PEER_INSTRUCTIONS};
use crate::json::{record, stringify, truthy, Fields, Json};
use crate::launch::integrations::{integration_instructions, IntegrationContext};
use crate::launch::memory::is_memory_tool;
use crate::requests::is_project_request_tool;
use crate::session::Provider;

/// Lo que se manda a Claude al arrancar: el servidor de Trex contesta por el mismo canal que los permisos.
pub fn claude_inbox_initialize() -> Value { json!({ "subtype": "initialize", "sdkMcpServers": [INBOX_SERVER] }) }
pub const CLAUDE_INBOX_TOOL: &str = "mcp__trex_inbox__trex_read_messages";

/// Cuando la guía ya va en `--append-system-prompt`, el servidor repite solo esta línea.
pub const CLAUDE_INBOX_BRIEF: &str = "Trex app tools: trex_read_messages reads queued user messages and trex_update_tasks publishes the visible task list; follow the trex guidance in the system prompt.";

/// El recibo que Codex acaba de dar al modelo. Viaja en `_meta` porque Codex enseña `structuredContent` en lugar de
/// `content`: si trajera algo, el modelo no habría visto los mensajes y no se puede confirmar.
pub fn codex_inbox_receipt_id(raw: &Value) -> Option<String> {
    let result = raw.field("result");
    let answered = raw.text("type") == "mcpToolCall" && raw.text("server") == INBOX_SERVER && raw.text("tool") == INBOX_TOOL && raw.text("status") == "completed";
    if !answered || truthy(raw.field("error")) || result.flag("isError") || !result.field("structuredContent").is_null() { return None; }
    let id = result.field("_meta").text("trex/receiptId");
    if !(1..=128).contains(&id.len()) || !id.bytes().all(|byte| byte == b'-' || byte.is_ascii_alphanumeric()) { return None; }
    let content = result.list("content");
    let header = content.first().filter(|header| content.len() >= 2 && header.text("type") == "text")?;
    (header.text("text") == inbox_receipt_header(id)).then(|| id.to_string())
}

type Tools = Box<dyn Fn() -> BoxFuture<Result<Vec<Json>, Failure>> + Send + Sync>;
type Call = Box<dyn Fn(&str, Value) -> BoxFuture<Result<Json, Failure>> + Send + Sync>;

/// Las herramientas de Trex que no son la cola ni las tareas: coordinación, memoria y encargos a otros proyectos.
pub struct ClaudeCoordination { pub tools: Tools, pub call: Call }

/// La línea que se escribe a Claude y, si leyó la cola, el recibo que hay que confirmar después.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeInboxReply { pub line: String, pub receipt: Option<QueueReceipt> }

const VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

fn failed(text: String) -> Value { json!({ "content": [{ "type": "text", "text": text }], "isError": true }) }

/// Contesta a una petición del servidor `trex_inbox`; nada si es de otro. `appended` dice que el lanzamiento ya lleva la
/// guía de Trex; si no (un perfil con su propio prompt de sistema), la da este servidor.
pub async fn claude_inbox_reply(request_id: &str, request: &Json, read: impl FnOnce() -> BoxFuture<Result<QueueSnapshot, Failure>>, integrations: &IntegrationContext,
    appended: bool, coordination: Option<&ClaudeCoordination>) -> Option<ClaudeInboxReply> {
    if request.text("subtype") != "mcp_message" || request.text("server_name") != INBOX_SERVER { return None; }
    let message = request.field("message");
    let (method, params) = (message.text("method"), message.field("params"));
    let mut receipt = None;
    let outcome = match method {
        "initialize" => {
            let version = VERSIONS.into_iter().find(|known| *known == params.text("protocolVersion")).unwrap_or(VERSIONS[3]);
            let peers = if coordination.is_some() { PEER_INSTRUCTIONS } else { "" };
            let guide = if appended { CLAUDE_INBOX_BRIEF.to_string() } else {
                let parts = [&*integration_instructions(Provider::Claude, integrations), FILE_SHARING_INSTRUCTIONS, &*task_instructions(Provider::Claude), peers];
                parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
            };
            Ok(json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": INBOX_SERVER, "version": "1.0.0" }, "instructions": guide }))
        }
        "tools/list" => {
            // Sin el registro de coordinación la cola sigue funcionando: solo faltan esas herramientas.
            let peers = match coordination { Some(coordination) => (coordination.tools)().await.unwrap_or_default(), None => Vec::new() };
            let tools: Vec<Value> = [inbox_tool(), task_tool()].into_iter().chain(peers.into_iter().map(Value::Object)).collect();
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => call_tool(params, read, coordination, &mut receipt).await,
        _ if method == "ping" || method.starts_with("notifications/") => Ok(json!({})),
        _ => Err((-32601, "Unsupported trex inbox method.")),
    };
    let id = match message.field("id") { id @ (Value::String(_) | Value::Number(_)) => id.clone(), _ => json!(0) };
    let answer = match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    };
    let line = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": { "mcp_response": answer } } });
    Some(ClaudeInboxReply { line: stringify(&line), receipt })
}

async fn call_tool(params: &Value, read: impl FnOnce() -> BoxFuture<Result<QueueSnapshot, Failure>>, coordination: Option<&ClaudeCoordination>,
    receipt: &mut Option<QueueReceipt>) -> Result<Value, (i32, &'static str)> {
    let (name, args) = (params.text("name"), params.field("arguments"));
    if let Some(coordination) = coordination.filter(|_| is_coordination_tool(name) || is_memory_tool(name) || is_project_request_tool(name)) {
        let args = if args.is_null() { json!({}) } else { args.clone() };
        let what = if is_memory_tool(name) { "No se pudo usar la memoria de Trex" } else if is_project_request_tool(name) { "No se pudo preguntar a otro proyecto" }
            else { "No se pudo usar la coordinación entre sesiones" };
        return Ok((coordination.call)(name, args).await.map_or_else(|error| failed(format!("{what}: {error}")), Value::Object));
    }
    if name == TASK_TOOL {
        let plan = parse_task_plan(args).ok_or((-32602, "Expected plan with up to 64 valid steps, at most one in_progress, and at most 32 KiB of JSON."))?;
        return Ok(json!({ "content": [{ "type": "text", "text": stringify(plan) }], "structuredContent": plan, "isError": false }));
    }
    if name != INBOX_TOOL { return Err((-32602, "Unknown trex inbox tool.")); }
    if record(args).is_none_or(|args| !args.is_empty()) { return Err((-32602, "This tool accepts an empty arguments object.")); }
    match read().await {
        Ok(snapshot) => {
            *receipt = snapshot.receipt;
            Ok(json!({ "content": inbox_content(receipt.as_ref()), "isError": false }))
        }
        Err(error) => Ok(failed(format!("No se pudo leer la cola: {error}"))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::super::tests::{message, Store};
    use super::super::{InboxRequests, QueuedMessage};
    use super::*;
    use crate::chat::OutgoingImage;
    use crate::launch::lock;
    use crate::session::ApplicationIntegrations;

    fn mcp_request(method: &str, params: Value, id: Value) -> Json {
        let request = json!({ "subtype": "mcp_message", "server_name": INBOX_SERVER, "message": { "jsonrpc": "2.0", "id": id, "method": method, "params": params } });
        request.as_object().unwrap().clone()
    }
    fn unread() -> BoxFuture<Result<QueueSnapshot, Failure>> { panic!("esta petición no debe leer la cola") }
    /// La respuesta entera y la parte de MCP, comprobando el sobre.
    fn wire(reply: &ClaudeInboxReply) -> (Value, Value) {
        assert!(!reply.line.contains('\n'), "cada respuesta es una sola línea");
        let outer: Value = serde_json::from_str(&reply.line).unwrap();
        assert_eq!((outer.text("type"), outer.field("response").text("subtype")), ("control_response", "success"));
        let mcp = outer["response"]["response"]["mcp_response"].clone();
        (outer, mcp)
    }
    async fn ask(method: &str, params: Value, coordination: Option<&ClaudeCoordination>) -> Value {
        let reply = claude_inbox_reply("control", &mcp_request(method, params, json!(7)), unread, &IntegrationContext::default(), false, coordination).await.unwrap();
        assert_eq!(reply.receipt, None);
        wire(&reply).1
    }
    async fn read_inbox(snapshot: Result<QueueSnapshot, Failure>, id: Value) -> ClaudeInboxReply {
        let request = mcp_request("tools/call", json!({ "name": INBOX_TOOL, "arguments": {} }), id);
        claude_inbox_reply("outer-control-id", &request, || Box::pin(async { snapshot }), &IntegrationContext::default(), false, None).await.unwrap()
    }
    fn image(data: &str) -> OutgoingImage { OutgoingImage { media_type: "image/png".into(), data: data.into() } }
    fn guide() -> String { format!("{} {FILE_SHARING_INSTRUCTIONS} {}", integration_instructions(Provider::Claude, &IntegrationContext::default()), task_instructions(Provider::Claude)) }

    #[test]
    fn codex_confirms_only_successful_receipts_from_its_own_inbox() {
        let content = json!(inbox_content(Some(&QueueReceipt { id: "r-1".into(), messages: vec![message("queued")] })));
        let item = json!({ "type": "mcpToolCall", "status": "completed", "server": INBOX_SERVER, "tool": INBOX_TOOL, "result": { "content": content, "_meta": { "trex/receiptId": "r-1" } } });
        assert_eq!(codex_inbox_receipt_id(&item).as_deref(), Some("r-1"));
        let mut nullish = item.clone();
        nullish["result"]["structuredContent"] = Value::Null;
        assert_eq!(codex_inbox_receipt_id(&nullish).as_deref(), Some("r-1"));
        for (path, value) in [
            ("/status", json!("inProgress")), ("/status", json!("failed")), ("/server", json!("another_server")), ("/tool", json!("another_tool")), ("/type", json!("other")),
            ("/result/_meta/trex~1receiptId", Value::Null), ("/result/_meta/trex~1receiptId", json!("../another-tab")), ("/result/_meta/trex~1receiptId", json!("another-receipt")),
            ("/result/content", json!([])), ("/result/content", json!([content[0]])), ("/result/content", json!([{ "type": "text", "text": "unrelated" }, content[1]])),
        ] {
            let mut altered = item.clone();
            *altered.pointer_mut(path).unwrap() = value.clone();
            assert_eq!(codex_inbox_receipt_id(&altered), None, "{path} = {value}");
        }
        for (key, value) in [("isError", json!(true)), ("structuredContent", json!({ "receiptId": "r-1" }))] {
            let mut altered = item.clone();
            altered["result"][key] = value;
            assert_eq!(codex_inbox_receipt_id(&altered), None, "{key}");
        }
        let mut broken = item.clone();
        broken["error"] = json!({ "message": "failed" });
        for other in [broken, Value::Null, json!({})] { assert_eq!(codex_inbox_receipt_id(&other), None); }
        let picture = QueueReceipt { id: "r-image".into(), messages: vec![QueuedMessage { text: String::new(), images: vec![image("AQID")], ..message("solo-imagen") }] };
        let item = json!({ "type": "mcpToolCall", "status": "completed", "server": INBOX_SERVER, "tool": INBOX_TOOL,
            "result": { "content": inbox_content(Some(&picture)), "structuredContent": null, "_meta": { "trex/receiptId": "r-image" } } });
        assert_eq!(codex_inbox_receipt_id(&item).as_deref(), Some("r-image"));
    }

    #[tokio::test]
    async fn initialize_negotiates_the_version_without_reading_the_queue() {
        assert_eq!(claude_inbox_initialize(), json!({ "subtype": "initialize", "sdkMcpServers": ["trex_inbox"] }));
        assert_eq!(CLAUDE_INBOX_TOOL, format!("mcp__{INBOX_SERVER}__{INBOX_TOOL}"));
        for version in VERSIONS {
            assert_eq!(ask("initialize", json!({ "protocolVersion": version }), None).await, json!({ "jsonrpc": "2.0", "id": 7, "result": {
                "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": "trex_inbox", "version": "1.0.0" }, "instructions": guide() } }));
        }
        for unknown in [json!({ "protocolVersion": "unknown" }), json!({}), Value::Null] {
            assert_eq!(ask("initialize", unknown, None).await["result"]["protocolVersion"], "2025-11-25");
        }
    }

    #[tokio::test]
    async fn the_server_repeats_only_a_line_when_the_launch_already_carries_the_guide() {
        let request = mcp_request("initialize", json!({ "protocolVersion": "2025-06-18" }), json!(1));
        let context = IntegrationContext { applications: ApplicationIntegrations { github: false, blender: false, hyperframes: false }, ..IntegrationContext::default() };
        let brief = claude_inbox_reply("brief", &request, unread, &context, true, None).await.unwrap();
        assert_eq!(wire(&brief).1["result"]["instructions"], CLAUDE_INBOX_BRIEF);
        assert!(CLAUDE_INBOX_BRIEF.len() < 200);
        // Con su propio prompt de sistema, la guía llega por aquí y respeta lo que está apagado.
        let own = wire(&claude_inbox_reply("own", &request, unread, &context, false, None).await.unwrap()).1["result"]["instructions"].to_string();
        assert!(own.contains("task") && !["GitHub", "Blender", "HyperFrames"].iter().any(|app| own.contains(app)));
    }

    #[tokio::test]
    async fn listing_and_control_traffic_do_not_read_the_queue() {
        let tools = &ask("tools/list", json!({}), None).await["result"]["tools"];
        assert_eq!(tools, &json!([inbox_tool(), task_tool()]));
        assert_eq!(tools[0]["inputSchema"], json!({ "type": "object", "properties": {}, "additionalProperties": false }));
        for method in ["notifications/initialized", "notifications/cancelled", "ping"] {
            let mut request = mcp_request(method, json!({}), json!(3));
            if method != "ping" { request["message"].as_object_mut().unwrap().shift_remove("id"); }
            let reply = claude_inbox_reply("outer", &request, unread, &IntegrationContext::default(), false, None).await.unwrap();
            let id = if method == "ping" { 3 } else { 0 };
            assert_eq!(reply, ClaudeInboxReply { receipt: None, line: format!(
                r#"{{"type":"control_response","response":{{"subtype":"success","request_id":"outer","response":{{"mcp_response":{{"jsonrpc":"2.0","id":{id},"result":{{}}}}}}}}}}"#) });
        }
        for (key, other) in [("server_name", "other-server"), ("subtype", "can_use_tool")] {
            let mut request = mcp_request("tools/call", json!({}), json!(1));
            request.insert(key.into(), json!(other));
            assert_eq!(claude_inbox_reply("x", &request, unread, &IntegrationContext::default(), false, None).await, None, "{key}");
        }
    }

    #[tokio::test]
    async fn reading_the_queue_keeps_the_id_the_text_and_the_images() {
        let queued = QueuedMessage { text: "Conserva \"comillas\"\ny emojis 🦖".into(), images: vec![image("cG5n")], previews: vec!["private-preview".into()], ..message("q") };
        let receipt = QueueReceipt { id: "receipt-with-images".into(), messages: vec![queued.clone()] };
        for id in [json!(0), json!(42), json!("inner-call-id")] {
            let reply = read_inbox(Ok(QueueSnapshot { receipt: Some(receipt.clone()), ..QueueSnapshot::default() }), id.clone()).await;
            let (outer, mcp) = wire(&reply);
            assert_eq!((&outer["response"]["request_id"], &mcp["id"], &mcp["result"]["isError"]), (&json!("outer-control-id"), &id, &json!(false)));
            assert_eq!(mcp["result"]["content"], json!(inbox_content(Some(&receipt))));
            assert_eq!(mcp["result"].list("content").last().unwrap(), &json!({ "type": "image", "data": "cG5n", "mimeType": "image/png" }));
            assert!(mcp["result"]["content"][1].text("text").contains(&queued.text) && !reply.line.contains("private-preview"));
            assert_eq!(reply.receipt.as_ref(), Some(&receipt));
        }
        let empty = read_inbox(Ok(QueueSnapshot::default()), json!(1)).await;
        assert_eq!((wire(&empty).1["result"].clone(), empty.receipt), (json!({ "content": inbox_content(None), "isError": false }), None));
    }

    #[tokio::test]
    async fn what_is_not_understood_is_an_error_and_claims_nothing() {
        for (method, params, code) in [("tools/call", json!({ "name": "unknown_tool", "arguments": {} }), -32602), ("resources/list", json!({}), -32601), ("", Value::Null, -32601)] {
            let answer = ask(method, params, None).await;
            assert_eq!(answer["error"]["code"], code);
            assert!(answer.get("result").is_none());
        }
        let odd = [Value::Null, json!([]), json!("{}"), json!(0), json!(false), json!({ "unexpected": true })];
        for args in odd { assert_eq!(ask("tools/call", json!({ "name": INBOX_TOOL, "arguments": args }), None).await["error"]["code"], -32602, "{args}"); }
        assert_eq!(ask("tools/call", json!({ "name": INBOX_TOOL }), None).await["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn a_failed_read_is_a_tool_error_that_can_be_retried() {
        let requests = InboxRequests::default();
        let request = mcp_request("tools/call", json!({ "name": INBOX_TOOL, "arguments": {} }), json!("inner-failure"));
        let context = IntegrationContext::default();
        let failed = claude_inbox_reply("outer", &request, || requests.read("p:failed", || async { Err("disk unavailable".into()) }), &context, false, None).await.unwrap();
        let mcp = wire(&failed).1;
        assert_eq!((&mcp["id"], &mcp["result"]), (&json!("inner-failure"), &json!({ "content": [{ "type": "text", "text": "No se pudo leer la cola: disk unavailable" }], "isError": true })));
        let snapshot = QueueSnapshot { receipt: Some(QueueReceipt { id: "recovered".into(), messages: vec![message("kept")] }), ..QueueSnapshot::default() };
        let kept = snapshot.clone();
        let recovered = claude_inbox_reply("outer", &request, || requests.read("p:failed", || async { Ok(kept) }), &context, false, None).await.unwrap();
        assert_eq!((&wire(&recovered).1["result"]["isError"], recovered.receipt), (&json!(false), snapshot.receipt));
    }

    #[tokio::test]
    async fn a_repeated_call_receives_its_original_batch() {
        let (store, requests) = (Store::new(&[]), InboxRequests::default());
        let queue = store.queue();
        let request = mcp_request("tools/call", json!({ "name": INBOX_TOOL, "arguments": {} }), json!("mcp-1"));
        let context = IntegrationContext::default();
        let call = || claude_inbox_reply("control-1", &request, || requests.read("proc:control-1", || queue.read(None)), &context, false, None);
        queue.enqueue(message("first")).await.unwrap();
        let first = call().await.unwrap();
        queue.ack(&first.receipt.as_ref().unwrap().id, || true).await.unwrap();
        queue.enqueue(message("later")).await.unwrap();
        assert_eq!(call().await.unwrap(), first);
        assert_eq!(queue.snapshot().messages.iter().map(|message| message.id.as_str()).collect::<Vec<_>>(), ["later"]);
    }

    #[tokio::test]
    async fn the_task_list_is_accepted_whole_or_rejected() {
        let plan = json!({ "plan": [{ "step": "Revisar los archivos", "status": "in_progress" }, { "step": "Probar los cambios", "status": "pending" }] });
        let accepted = ask("tools/call", json!({ "name": TASK_TOOL, "arguments": plan }), None).await;
        assert_eq!(accepted["result"], json!({ "content": [{ "type": "text", "text": plan.to_string() }], "structuredContent": plan, "isError": false }));
        for wrong in [Value::Null, json!([]), json!({}), json!({ "plan": [], "cwd": "elsewhere" }), json!({ "plan": [null] }), json!({ "plan": [{ "step": " ", "status": "pending" }] })] {
            assert_eq!(ask("tools/call", json!({ "name": TASK_TOOL, "arguments": wrong }), None).await["error"]["code"], -32602, "{wrong}");
        }
    }

    type Called = Arc<Mutex<Vec<(String, Value)>>>;
    /// Un registro que apunta lo que le piden y contesta `answer`.
    fn coordination(tools: Result<Value, Failure>, answer: Result<Value, Failure>) -> (ClaudeCoordination, Called) {
        let called = Called::default();
        let noted = called.clone();
        let object = |value: Value| value.as_object().unwrap().clone();
        (ClaudeCoordination {
            tools: Box::new(move || { let tools = tools.clone(); Box::pin(async move { Ok(tools?.as_array().unwrap().iter().map(|tool| object(tool.clone())).collect()) }) }),
            call: Box::new(move |name, args| { lock(&noted).push((name.into(), args)); let answer = answer.clone(); Box::pin(async move { answer.map(object) }) }),
        }, called)
    }

    #[tokio::test]
    async fn coordination_memory_and_project_tools_are_answered_by_the_registry() {
        let answer = json!({ "content": [{ "type": "text", "text": "Tus reservas: src/a.ts" }], "isError": false });
        let (registry, called) = coordination(Ok(json!([{ "name": "trex_peers", "description": "peers", "inputSchema": { "type": "object" } }])), Ok(answer.clone()));
        let tools = ask("tools/list", json!({}), Some(&registry)).await;
        assert_eq!(tools["result"].list("tools").iter().map(|tool| tool.text("name")).collect::<Vec<_>>(), [INBOX_TOOL, TASK_TOOL, "trex_peers"]);
        let names = ["trex_claim", "trex_memory_search", "trex_skill_read", "trex_ask_project"];
        for name in names { assert_eq!(ask("tools/call", json!({ "name": name, "arguments": { "a": 1 } }), Some(&registry)).await["result"], answer); }
        ask("tools/call", json!({ "name": "trex_peers" }), Some(&registry)).await;
        let expected: Vec<(String, Value)> = names.iter().map(|name| (name.to_string(), json!({ "a": 1 }))).chain([("trex_peers".into(), json!({}))]).collect();
        assert_eq!(*lock(&called), expected);
        assert_eq!(ask("initialize", json!({}), Some(&registry)).await["result"]["instructions"], format!("{} {PEER_INSTRUCTIONS}", guide()));
    }

    #[tokio::test]
    async fn a_broken_registry_only_hides_its_tools() {
        let (broken, _) = coordination(Err("sin registro".into()), Err("disco lleno".into()));
        assert_eq!(ask("tools/list", json!({}), Some(&broken)).await["result"]["tools"], json!([inbox_tool(), task_tool()]));
        for (name, text) in [("trex_peers", "No se pudo usar la coordinación entre sesiones: disco lleno"), ("trex_memory_save", "No se pudo usar la memoria de Trex: disco lleno"),
            ("trex_ask_project", "No se pudo preguntar a otro proyecto: disco lleno")] {
            let result = &ask("tools/call", json!({ "name": name, "arguments": {} }), Some(&broken)).await["result"];
            assert_eq!(result, &json!({ "content": [{ "type": "text", "text": text }], "isError": true }));
            assert_eq!(ask("tools/call", json!({ "name": name, "arguments": {} }), None).await["error"]["code"], -32602, "sin registro no existe");
        }
    }
}
