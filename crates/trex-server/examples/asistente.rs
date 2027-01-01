//! Un asistente simulado: habla como Claude Code, o como Codex si se lanza con `app-server`, sin cuenta
//! ni conexión. Sirve para probar el servidor entero y para enseñarlo.
//!
//! Lo que hace depende del mensaje: con «permiso» pide permiso para ejecutar un comando, con «tarda 20»
//! escribe durante 20 segundos y con lo demás contesta al momento. Como Claude Code, además, «edítalo» pide permiso
//! para cambiar un archivo, «pregúntame» hace tres preguntas «planifícalo» entrega un plan y «con ayudantes» lanza
//! tres subagentes. En una sala entrega
//! un plan cuando se lo piden, y el principal de un equipo le encarga una tarea a su primer subagente con «repártelo».
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const COMMAND: &str = "npm test";
const OUTPUT: &str = "112 pruebas correctas";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version") { println!("9.9.9 (simulado)"); return; }
    let (lines, received) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(message) = serde_json::from_str(&line) { if lines.send(message).is_err() { return; } }
        }
    });
    if args.iter().any(|arg| arg == "app-server") { Codex::new(received).run() } else { Claude::new(received, &args).run() }
}

fn say(message: Value) {
    let mut out = std::io::stdout().lock();
    // Si nadie escucha, el proceso termina.
    if writeln!(out, "{message}").and_then(|()| out.flush()).is_err() { std::process::exit(0); }
}

fn now() -> u128 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_nanos()) }

/// Un identificador con forma de UUID, distinto en cada llamada.
fn id() -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let digits = format!("{:032x}", now() ^ (u128::from(std::process::id()) << 96) ^ (u128::from(count) << 80));
    format!("{}-{}-4{}-8{}-{}", &digits[..8], &digits[8..12], &digits[13..16], &digits[17..20], &digits[20..])
}

/// Lo que pide un mensaje.
enum Task { Plan, Share, Help, Permission, Edit, Ask, Propose, Slow(u64), Quick }

/// Lo que entrega el planificador de una sala (`crates/trex-engine/src/room/workflow.rs`).
const PLAN: &str = "<trex_plan>\n1. Añade los precios.\n2. Pasa las pruebas.\n</trex_plan>";

/// El plan que propone con «planifícalo».
const PROPOSAL: &str = "## Precios con descuento\n\n1. Añadir `descuento` a `Linea`.\n2. Aplicarlo en `total()` antes del envío.\n3. Probar el redondeo.\n\n> [!NOTE]\n> No cambia lo que ya está guardado.";

fn edit() -> Value {
    json!({ "file_path": std::env::current_dir().unwrap_or_default().join("src").join("precios.rs"), "old_string": "    lineas.iter().map(|linea| linea.precio).sum()", "new_string": "    // El descuento se aplica antes del envío.\n    lineas.iter().map(|linea| linea.precio - linea.descuento).sum()" })
}

fn questions() -> Value {
    let option = |label: &str, description: &str| json!({ "label": label, "description": description });
    json!({ "questions": [
        { "header": "Moneda", "question": "¿En qué moneda se guardan los precios?", "multiSelect": false, "options": [option("Euros", "Lo que ya usa el catálogo"), option("Dólares", "Obliga a convertir lo que hay")] },
        { "header": "Pruebas", "question": "¿Qué pruebas añado?", "multiSelect": true, "options": [option("Unitarias", "Rápidas, junto al código"), option("De la API", "Con una base de datos de prueba"), option("Del navegador", "Las más lentas")] },
        { "header": "Aviso", "question": "¿Cómo se avisa del descuento?", "multiSelect": false, "options": [option("En la cesta", "Una línea debajo del total"), option("Por correo", "Con la confirmación del pedido")] },
    ] })
}

fn task(text: &str) -> Task {
    if ["Tu única etapa es planificar", "Tu etapa es preparar el plan", "Sigues en la etapa de planificación"].iter().any(|stage| text.contains(stage)) { return Task::Plan; }
    if text.contains("repártelo") { return Task::Share; }
    if let Some(rest) = text.split("tarda ").nth(1) {
        if let Ok(seconds) = rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse() { return Task::Slow(seconds); }
    }
    match text {
        _ if text.contains("permiso") => Task::Permission,
        _ if text.contains("edítalo") => Task::Edit,
        _ if text.contains("pregúntame") => Task::Ask,
        _ if text.contains("planifícalo") => Task::Propose,
        _ if text.contains("con ayudantes") => Task::Help,
        _ => Task::Quick,
    }
}

/// Escribe por partes durante `seconds`. Devuelve `false` si lo interrumpieron; lo demás que llegue se le pasa a `other`.
fn write_slowly(received: &Receiver<Value>, seconds: u64, mut part: impl FnMut(&str), mut other: impl FnMut(&Value) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut count = 0;
    while Instant::now() < end {
        count += 1;
        part(&format!("Paso {count}. "));
        match received.recv_timeout(Duration::from_millis(500)) {
            Ok(message) => if other(&message) { return false; },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::process::exit(0),
        }
    }
    true
}

// --- Claude Code ---------------------------------------------------------------------------------

/// `team`: con qué se abren las herramientas del equipo, si es su principal.
struct Claude { received: Receiver<Value>, session: String, transcript: Option<File>, messages: Vec<Value>, team: Value }

/// El modo de permisos en que está Claude Code: el de su arranque, hasta que le piden otro.
static MODE: Mutex<String> = Mutex::new(String::new());

fn mode() -> String { MODE.lock().unwrap().clone() }

impl Claude {
    fn new(received: Receiver<Value>, args: &[String]) -> Self {
        let after = |flag: &str| args.iter().position(|arg| arg == flag).and_then(|index| args.get(index + 1)).cloned();
        let session = after("--resume").or_else(|| after("--session-id")).unwrap_or_else(id);
        *MODE.lock().unwrap() = after("--permission-mode").unwrap_or_else(|| "default".into());
        let servers: Value = after("--mcp-config").and_then(|config| serde_json::from_str(&config).ok()).unwrap_or_default();
        Self { received, transcript: transcript(&session), session, messages: Vec::new(), team: servers["mcpServers"]["trex_team"].clone() }
    }

    fn run(mut self) {
        while let Ok(message) = self.received.recv() {
            match message["type"].as_str() {
                Some("control_request") => { control(&message); }
                Some("user") => self.turn(message),
                _ => {}
            }
        }
    }

    fn remember(&mut self, kind: &str, message: &Value, id: &str) {
        let cwd = std::env::current_dir().unwrap_or_default();
        let line = json!({ "type": kind, "message": message, "uuid": id, "sessionId": self.session, "cwd": cwd, "timestamp": "2026-12-30T12:00:00.000Z" });
        if let Some(file) = &mut self.transcript { let _ = writeln!(file, "{line}"); }
    }

    fn assistant(&mut self, content: Value) { self.message(format!("msg_{:x}", now()), content); }

    fn message(&mut self, message_id: String, content: Value) {
        let id = id();
        let message = json!({ "id": message_id, "type": "message", "role": "assistant", "model": "simulado", "content": [content], "stop_reason": null,
            "usage": { "input_tokens": 4, "output_tokens": 20 } });
        self.remember("assistant", &message, &id);
        say(json!({ "type": "assistant", "session_id": self.session, "parent_tool_use_id": null, "message": message, "uuid": id }));
    }

    fn turn(&mut self, message: Value) {
        let started = Instant::now();
        self.messages.push(message["uuid"].clone());
        self.remember("user", &message["message"], message["uuid"].as_str().unwrap_or_default());
        say(json!({ "type": "system", "subtype": "init", "session_id": self.session, "model": "simulado", "permissionMode": mode(),
            "cwd": std::env::current_dir().unwrap_or_default(), "tools": ["Bash"], "apiKeySource": "none", "uuid": id() }));
        let text = text_of(&message["message"]["content"]);
        let finished = match task(&text) {
            Task::Plan => { self.assistant(json!({ "type": "text", "text": PLAN })); true }
            Task::Share if self.team.is_object() => { self.share(); true }
            Task::Quick | Task::Share => { self.assistant(json!({ "type": "text", "text": format!("Recibido: {text}") })); true }
            Task::Permission => self.with_permission("Bash", json!({ "command": COMMAND, "description": "Ejecuta las pruebas" }), OUTPUT, "Las 112 pruebas pasan."),
            Task::Edit => self.with_permission("Edit", edit(), "Hecho.", "He cambiado el precio."),
            Task::Ask => self.with_permission("AskUserQuestion", questions(), "Respuestas recibidas.", "Gracias, sigo con eso."),
            Task::Propose => self.with_permission("ExitPlanMode", json!({ "plan": PROPOSAL }), "El plan se aprobó.", "Empiezo con el plan."),
            Task::Help => { self.with_helpers(); true }
            Task::Slow(seconds) => self.slowly(seconds),
        };
        let subtype = if finished { "success" } else { "error_during_execution" };
        say(json!({ "type": "result", "subtype": subtype, "session_id": self.session, "is_error": false, "duration_ms": started.elapsed().as_millis() as u64,
            "num_turns": 1, "result": "", "total_cost_usd": 0, "usage": { "input_tokens": 4, "output_tokens": 42 }, "permission_denials": [],
            "user_message_uuids": std::mem::take(&mut self.messages), "uuid": id() }));
    }

    /// Pide permiso para usar una herramienta y cuenta cómo fue.
    fn with_permission(&mut self, name: &str, mut input: Value, output: &str, done: &str) -> bool {
        let (tool, request) = (format!("toolu_{:x}", now()), id());
        self.assistant(json!({ "type": "tool_use", "id": tool, "name": name, "input": input }));
        say(json!({ "type": "control_request", "request_id": request, "request": { "subtype": "can_use_tool", "tool_name": name, "tool_use_id": tool,
            "input": input, "description": input["description"] } }));
        let allowed = loop {
            let Ok(message) = self.received.recv() else { std::process::exit(0) };
            if message["type"] == "control_response" && message["response"]["request_id"] == *request {
                let answer = &message["response"]["response"];
                if answer["updatedInput"].is_object() { input = answer["updatedInput"].clone(); }
                break answer["behavior"] == "allow";
            }
            if message["type"] == "control_request" && control(&message) { return false; }
            if message["type"] == "user" { self.messages.push(message["uuid"].clone()); }
        };
        thread::sleep(Duration::from_millis(300));
        let result = json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": tool, "content": if allowed { output } else { "Sin permiso" }, "is_error": !allowed }] });
        let uuid = id();
        self.remember("user", &result, &uuid);
        say(json!({ "type": "user", "session_id": self.session, "parent_tool_use_id": null, "message": result, "tool_use_result": if name == "AskUserQuestion" { input } else { Value::Null }, "uuid": uuid }));
        self.assistant(json!({ "type": "text", "text": if allowed { done } else { "De acuerdo, no ejecuto nada." } }));
        true
    }

    /// Una herramienta que no necesita permiso.
    fn used(&mut self, name: &str, input: &Value, output: &Value) {
        let (tool, uuid) = (format!("toolu_{:x}", now()), id());
        self.assistant(json!({ "type": "tool_use", "id": tool, "name": name, "input": input }));
        let result = json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": tool, "content": output["content"], "is_error": output["isError"] }] });
        self.remember("user", &result, &uuid);
        say(json!({ "type": "user", "session_id": self.session, "parent_tool_use_id": null, "message": result, "uuid": uuid }));
    }

    /// Le encarga una tarea a su primer subagente, con las herramientas de verdad, y espera su informe.
    fn share(&mut self) {
        let mut team = Team::open(&self.team);
        let members = team.call("trex_team_members", json!({}));
        let member = Team::text(&members)["members"][0]["id"].clone();
        let task = json!({ "memberId": member, "taskKey": format!("precios-{:x}", now()), "task": "Añade los precios de la tienda.", "wait": true });
        let report = team.call("trex_delegate_task", task.clone());
        self.used("mcp__trex_team__trex_delegate_task", &task, &report);
        let status = Team::text(&report)["status"].as_str().unwrap_or("sin estado").to_string();
        self.assistant(json!({ "type": "text", "text": format!("Informe del subagente: {status}.") }));
    }

    /// Lanza dos subagentes suyos, y el segundo a otro. El primero dice su nombre de verdad después de pedirlo, como en Claude Code.
    fn with_helpers(&mut self) {
        let session = self.session.clone();
        let wait = |ms: u64| thread::sleep(Duration::from_millis(ms));
        let says = |call: &str, kind: &str, content: Value| say(json!({ "type": kind, "session_id": session, "parent_tool_use_id": call, "message": { "id": format!("msg_{:x}", now()), "role": kind, "content": [content] }, "uuid": id() }));
        let text = |text: &str| json!({ "type": "text", "text": text });
        let tool = |name: &str| json!({ "type": "tool_use", "id": format!("toolu_{:x}", now()), "name": name, "input": {} });
        let asks = |description: &str, prompt: &str| (format!("toolu_{:x}", now()), json!({ "description": description, "prompt": prompt, "subagent_type": "general-purpose" }));
        let call = |id: &str, input: &Value| json!({ "type": "tool_use", "id": id, "name": "Task", "input": input });

        let (first, input) = asks("Revisar los precios del catálogo", "Abre el catálogo y mira que cada producto tenga un precio.\n\nFíjate en:\n- los que están a cero\n- los que no tienen moneda\n- los repetidos\n\nAl acabar, di cuáles hay que corregir y por qué. No cambies nada: solo lee.");
        self.assistant(call(&first, &input));
        wait(600);
        let task = format!("a{:x}", now());
        say(json!({ "type": "system", "subtype": "task_started", "session_id": session, "task_id": task, "tool_use_id": first, "task_type": "local_agent", "description": input["description"], "uuid": id() }));
        for name in ["Read", "Bash", "Bash", "Bash", "Grep"] { says(&first, "assistant", tool(name)); wait(150); }
        says(&first, "assistant", text("Hay **tres** productos sin precio:\n\n1. Taza azul\n2. Camiseta\n3. Libreta"));

        let (second, input) = asks("Probar el carrito", "Pasa las pruebas del carrito.");
        self.assistant(call(&second, &input));
        wait(400);
        says(&second, "assistant", tool("Bash"));
        let (third, input) = asks("Buscar por qué falla el total", "Una prueba del total falla. Encuentra la causa.");
        says(&second, "assistant", call(&third, &input));
        wait(300);
        says(&third, "assistant", tool("Read"));
        wait(3000);
        says(&third, "assistant", text("El total suma dos veces el envío."));
        say(json!({ "type": "user", "session_id": session, "parent_tool_use_id": second, "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": third, "content": "El total suma dos veces el envío." }] }, "toolUseResult": { "status": "completed" }, "uuid": id() }));
        wait(300);
        for (call, text) in [(&first, "Faltan tres precios."), (&second, "El carrito falla en una prueba.")] {
            let (result, uuid) = (json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": call, "content": text }] }), id());
            self.remember("user", &result, &uuid);
            say(json!({ "type": "user", "session_id": session, "parent_tool_use_id": null, "message": result, "toolUseResult": { "status": "completed" }, "uuid": uuid }));
            wait(200);
        }
        self.assistant(text("Mis ayudantes terminaron: faltan tres precios y el total suma dos veces el envío."));
    }

    fn slowly(&mut self, seconds: u64) -> bool {
        let event = |session: &str, event: Value| say(json!({ "type": "stream_event", "session_id": session, "parent_tool_use_id": null, "event": event, "uuid": id() }));
        let (session, message) = (self.session.clone(), format!("msg_{:x}", now()));
        event(&session, json!({ "type": "message_start", "message": { "id": message, "type": "message", "role": "assistant", "model": "simulado", "content": [], "usage": { "input_tokens": 4, "output_tokens": 1 } } }));
        event(&session, json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }));
        let (mut whole, mut more) = (String::new(), Vec::new());
        let finished = write_slowly(&self.received, seconds, |part| {
            whole.push_str(part);
            event(&session, json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": part } }));
        }, |message| match message["type"].as_str() {
            Some("control_request") => control(message),
            Some("user") => { more.push(message.clone()); false }
            _ => false,
        });
        if finished { self.message(message, json!({ "type": "text", "text": format!("{whole}Terminado.") })); }
        // Lo que llegó durante la respuesta se atiende dentro del mismo turno.
        for message in more {
            self.messages.push(message["uuid"].clone());
            self.remember("user", &message["message"], message["uuid"].as_str().unwrap_or_default());
            if finished { self.assistant(json!({ "type": "text", "text": format!("Recibido: {}", text_of(&message["message"]["content"])) })); }
        }
        finished
    }
}

/// Las herramientas del equipo, por MCP.
struct Team { process: std::process::Child, answers: std::io::Lines<BufReader<std::process::ChildStdout>>, asked: u64 }

impl Team {
    fn open(server: &Value) -> Self {
        let args = server["args"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let mut process = Command::new(server["command"].as_str().unwrap_or_default()).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("las herramientas del equipo no se abren");
        let answers = BufReader::new(process.stdout.take().unwrap()).lines();
        let mut team = Self { process, answers, asked: 0 };
        team.ask("initialize", json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "simulado", "version": "1" } }));
        team
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.asked += 1;
        writeln!(self.process.stdin.as_mut().unwrap(), "{}", json!({ "jsonrpc": "2.0", "id": self.asked, "method": method, "params": params })).expect("las herramientas del equipo se cerraron");
        let answer = self.answers.next().and_then(Result::ok).unwrap_or_default();
        serde_json::from_str::<Value>(&answer).unwrap_or_default()["result"].clone()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value { self.ask("tools/call", json!({ "name": name, "arguments": arguments })) }

    fn text(result: &Value) -> Value { serde_json::from_str(result["content"][0]["text"].as_str().unwrap_or_default()).unwrap_or_default() }
}

impl Drop for Team { fn drop(&mut self) { drop(self.process.stdin.take()); let _ = self.process.wait(); } }

fn models() -> Value {
    let model = |value: &str, resolved: &str, name: &str, description: &str| json!({ "value": value, "resolvedModel": resolved, "displayName": name, "description": description,
        "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "max"], "supportsFastMode": value == "rapido" });
    json!([{ "value": "default", "resolvedModel": "simulado", "displayName": "Default", "description": "Simulado" },
        model("rapido", "simulado-rapido-2", "Rápido 2", "El más ágil para tareas cortas"), model("profundo", "simulado-profundo-3", "Profundo 3", "Para problemas largos y difíciles")])
}

fn commands() -> Value {
    json!([{ "name": "compact", "description": "Resume la conversación para liberar contexto", "argumentHint": "[instrucciones]" }, { "name": "review", "description": "Revisa los cambios de la rama", "argumentHint": "" }])
}

/// Contesta a lo que pregunta quien lo dirige. `true` si pide parar.
fn control(message: &Value) -> bool {
    let kind = message["request"]["subtype"].as_str().unwrap_or_default();
    let answer = match kind {
        "initialize" => json!({ "commands": commands(), "agents": [{ "name": "revisor", "description": "Revisa los cambios antes de guardarlos" }], "models": models(),
            "current_permission_mode": mode() }),
        "set_permission_mode" => {
            if let Some(asked) = message["request"]["mode"].as_str() { *MODE.lock().unwrap() = asked.into(); }
            json!({ "mode": mode() })
        }
        "interrupt" => json!({ "still_queued": [] }),
        _ => json!({}),
    };
    say(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": message["request_id"], "response": answer } }));
    kind == "interrupt"
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// Donde Claude Code guarda sus conversaciones, para poder retomarlas. Solo en una cuenta de prueba.
fn transcript(session: &str) -> Option<File> {
    let account = PathBuf::from(std::env::var_os("CLAUDE_CONFIG_DIR")?);
    let folder: String = std::env::current_dir().ok()?.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let folder = account.join("projects").join(folder);
    fs::create_dir_all(&folder).ok()?;
    OpenOptions::new().create(true).append(true).open(folder.join(format!("{session}.jsonl"))).ok()
}

// --- Codex -----------------------------------------------------------------------------------------

struct Codex { received: Receiver<Value>, thread: String, turns: u64, items: Vec<Value> }

impl Codex {
    fn new(received: Receiver<Value>) -> Self { Self { received, thread: id(), turns: 0, items: Vec::new() } }

    fn run(mut self) {
        while let Ok(message) = self.received.recv() {
            if let Some(text) = self.answer(&message) { self.turn(&text); }
        }
    }

    /// Contesta a una petición. Si abre un turno, devuelve lo que escribió la persona.
    fn answer(&mut self, message: &Value) -> Option<String> {
        let method = message["method"].as_str()?;
        if message["id"].is_null() { return None; }
        let mut text = None;
        let result = match method {
            "initialize" => json!({ "userAgent": "codex/9.9.9", "codexHome": "", "platformFamily": "unix", "platformOs": "linux" }),
            "model/list" => json!({ "data": [{ "id": "simulado", "model": "simulado", "displayName": "Simulado", "description": "", "hidden": false, "isDefault": true,
                "defaultReasoningEffort": "medium", "supportedReasoningEfforts": [{ "reasoningEffort": "medium", "description": "" }], "inputModalities": ["text"], "serviceTiers": [] }], "nextCursor": null }),
            "skills/list" | "thread/backgroundTerminals/list" => json!({ "data": [] }),
            "thread/turns/list" => {
                let mut turns = saved_turns(message["params"]["threadId"].as_str().unwrap_or_default());
                turns.reverse();
                json!({ "data": turns, "nextCursor": null })
            }
            "account/rateLimits/read" => json!({ "rateLimits": null }),
            "thread/start" | "thread/resume" => {
                if let Some(id) = message["params"]["threadId"].as_str() { self.thread = id.into(); }
                json!({ "thread": { "id": self.thread, "preview": "", "turns": [] }, "model": "simulado", "modelProvider": "openai", "cwd": std::env::current_dir().unwrap_or_default(),
                    "approvalPolicy": "on-request", "sandbox": { "type": "workspaceWrite" }, "reasoningEffort": "medium", "serviceTier": null })
            }
            "turn/start" => {
                self.turns = saved_turns(&self.thread).len() as u64 + 1;
                text = Some(text_of(&message["params"]["input"]));
                json!({ "turn": { "id": self.turn_id(), "items": [], "status": "inProgress", "error": null } })
            }
            _ => json!({}),
        };
        say(json!({ "id": message["id"], "result": result }));
        text
    }

    fn turn_id(&self) -> String { format!("turno-{}", self.turns) }

    fn notify(&self, method: &str, mut params: Value) {
        params["threadId"] = json!(self.thread);
        if params["turn"].is_null() { params["turnId"] = json!(self.turn_id()); }
        say(json!({ "method": method, "params": params }));
    }

    fn turn(&mut self, text: &str) {
        let started = Instant::now();
        self.items = vec![json!({ "type": "userMessage", "id": id(), "content": [{ "type": "text", "text": text }] })];
        self.notify("turn/started", json!({ "turn": { "id": self.turn_id(), "items": [], "status": "inProgress", "error": null } }));
        let finished = match task(text) {
            Task::Plan => { self.write(PLAN); true }
            Task::Quick | Task::Share | Task::Help | Task::Edit | Task::Ask | Task::Propose => { self.write(&format!("Recibido: {text}")); true }
            Task::Permission => self.with_permission(),
            Task::Slow(seconds) => self.slowly(seconds),
        };
        let status = if finished { "completed" } else { "interrupted" };
        self.notify("turn/completed", json!({ "turn": { "id": self.turn_id(), "items": [], "status": status, "error": null, "durationMs": started.elapsed().as_millis() as u64 } }));
        save_turn(&self.thread, json!({ "id": self.turn_id(), "items": std::mem::take(&mut self.items), "status": status, "error": null }));
    }

    /// Un elemento terminado: se cuenta y queda en la conversación guardada.
    fn completed(&mut self, item: Value) {
        self.notify("item/completed", json!({ "item": item }));
        self.items.push(item);
    }

    fn write(&mut self, text: &str) {
        let item = format!("msg-{:x}", now());
        self.notify("item/started", json!({ "item": { "type": "agentMessage", "id": item, "text": "" } }));
        self.completed(json!({ "type": "agentMessage", "id": item, "text": text }));
    }

    fn with_permission(&mut self) -> bool {
        let item = format!("cmd-{:x}", now());
        let cwd = std::env::current_dir().unwrap_or_default();
        let command = |status: &str, output: Value, code: Value| json!({ "type": "commandExecution", "id": item, "command": COMMAND, "cwd": cwd, "status": status,
            "commandActions": [{ "type": "unknown", "command": COMMAND }], "aggregatedOutput": output, "exitCode": code, "durationMs": null });
        self.notify("item/started", json!({ "item": command("inProgress", Value::Null, Value::Null) }));
        let request = 1000 + self.turns;
        say(json!({ "id": request, "method": "item/commandExecution/requestApproval", "params": { "threadId": self.thread, "turnId": self.turn_id(), "itemId": item,
            "reason": "Necesita ejecutar las pruebas", "command": COMMAND, "cwd": cwd, "availableDecisions": ["accept", "acceptForSession", "cancel"] } }));
        let allowed = loop {
            let Ok(message) = self.received.recv() else { std::process::exit(0) };
            if message["id"] == request && message["method"].is_null() {
                break message["result"]["decision"].as_str().is_some_and(|decision| decision.starts_with("accept"));
            }
            if message["method"] == "turn/interrupt" { self.answer(&message); return false; }
            self.answer(&message);
        };
        self.notify("serverRequest/resolved", json!({ "requestId": request }));
        thread::sleep(Duration::from_millis(300));
        self.completed(if allowed { command("completed", json!(OUTPUT), json!(0)) } else { command("declined", Value::Null, Value::Null) });
        self.write(if allowed { "Las 112 pruebas pasan." } else { "De acuerdo, no ejecuto nada." });
        true
    }

    fn slowly(&mut self, seconds: u64) -> bool {
        let item = format!("msg-{:x}", now());
        self.notify("item/started", json!({ "item": { "type": "agentMessage", "id": item, "text": "" } }));
        let (mut whole, mut more) = (String::new(), Vec::new());
        let this = &*self;
        let finished = write_slowly(&this.received, seconds, |part| {
            whole.push_str(part);
            this.notify("item/agentMessage/delta", json!({ "itemId": item, "delta": part }));
        }, |message| {
            if message["id"].is_null() || message["method"].is_null() { return false; }
            let steer = message["method"] == "turn/steer";
            if steer { more.push(text_of(&message["params"]["input"])); }
            say(json!({ "id": message["id"], "result": if steer { json!({ "turnId": this.turn_id() }) } else { json!({ "data": [] }) } }));
            message["method"] == "turn/interrupt"
        });
        if finished { self.completed(json!({ "type": "agentMessage", "id": item, "text": format!("{whole}Terminado.") })); }
        // Lo que llegó durante la respuesta se atiende dentro del mismo turno.
        for text in more {
            self.items.push(json!({ "type": "userMessage", "id": id(), "content": [{ "type": "text", "text": text }] }));
            if finished { self.write(&format!("Recibido: {text}")); }
        }
        finished
    }
}

/// Los turnos de una conversación simulada, del más antiguo al más nuevo.
fn turns_file(thread: &str) -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("CODEX_HOME")?).join(format!("simulado-{thread}.jsonl"))) }

fn saved_turns(thread: &str) -> Vec<Value> {
    let saved = turns_file(thread).and_then(|path| fs::read_to_string(path).ok()).unwrap_or_default();
    saved.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

fn save_turn(thread: &str, turn: Value) {
    let file = turns_file(thread).and_then(|path| OpenOptions::new().create(true).append(true).open(path).ok());
    if let Some(mut file) = file { let _ = writeln!(file, "{turn}"); }
}
