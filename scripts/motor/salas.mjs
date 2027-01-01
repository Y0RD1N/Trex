/**
 * Graba las reglas de una sala (`src/agentRoom.ts` y `src/agentWorkflow.ts`) con datos inventados, para que
 * `crates/trex-engine/src/room` demuestre que hace lo mismo: `node scripts/motor/salas.mjs`. Lo comprueba
 * `scripts/motor-grupos.test.mjs`. La sala en marcha está en `tests/reference/room`.
 */
import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { load } from "../ts-loader.mjs";

export const RULES = new URL("../../crates/trex-engine/tests/reference/room.json", import.meta.url);
const { mergeRoomItems, normalizeAgentRoom, restoreAgentRoom, roomDelivery, roomRequestText, routeRoomMessage } = await load("agentRoom");
const { completedWorkflowPlan, extractWorkflowPlan, workflowClarifications, workflowPlanContext } = await load("agentWorkflow");
const { initialChatState } = await load("chatState");

const conversationId = "550e8400-e29b-41d4-a716-446655440000";
const source = { sessionId: "room-1-planner", provider: "claude", profileId: "claude-1", profileName: "Claude 1", title: "Mejorar el buscador", projectId: "p-1", projectName: "Tienda", cwd: "/srv/tienda" };
const user = (id, text = "Mejora la búsqueda.") => ({ kind: "user", id, text, images: 0, previews: [] });
const text = (id, value = "Respuesta", messageId = id, final = true) => ({ kind: "text", id, messageId, text: value, final });
const thinking = (id, value, messageId = id) => ({ kind: "thinking", id, messageId, text: value, final: true });
const tool = (id, name = "Bash", input = { command: "npm test" }, status = "done") => ({ kind: "tool", id, name, input, output: "ok", status, patch: null });
const permission = (id, toolUseId = null, state = "pending") => ({ kind: "permission", id, toolUseId, toolName: "Bash", input: { command: "npm test" }, description: "Confirmar", suggestions: [], state, request: { id: 7, method: "permission" } });
const notice = id => ({ kind: "notice", id, tone: "info", text: "Historial recuperado" });
const turn = (id, diff) => ({ kind: "turn", id, durationMs: 100, ...(diff ? { diff } : {}) });

// --- Lo guardado ---------------------------------------------------------------------------------------

const agent = (provider, profileId, more = {}) => ({ profileId, profileName: `Cuenta ${profileId}`, provider, model: provider === "claude" ? "opus" : "gpt-5", effort: "high", ...more,
  launch: { profileId, profileName: `Perfil ${profileId}`, command: `${provider}-personal`, args: "", shell: "pwsh", launchMode: "arg", env: { [provider === "claude" ? "CLAUDE_CONFIG_DIR" : "CODEX_HOME"]: `D:\\cuentas\\${profileId}` } } });
const reference = (more = {}) => ({ id: "plan_01", sourceLabel: "Claude 1", pending: false, ...more });
const room = (more = {}) => ({ id: "room_01", planner: { agent: agent("claude", "uno"), conversationId, mode: "plan" }, executor: { agent: agent("codex", "dos"), conversationId: null, mode: "auto" },
  active: "executor", phase: "idle", cycle: 0, pending: null, order: [], plan: null, error: null, ...more });
/** Una sala con un campo cambiado, por su camino: `with("planner.agent.model", "")`. Sin valor, sin el campo. */
function changed(path, value, base = room()) {
  const next = structuredClone(base), keys = path.split("."), last = keys.pop(), target = keys.reduce((object, key) => object[key], next);
  if (value === undefined) delete target[last]; else target[last] = value;
  return next;
}
const each = (path, values, base) => values.map(value => changed(path, value, base));

function rooms() {
  const both = suffix => [`planner.${suffix}`, `executor.${suffix}`], pending = more => ({ id: "delivery_01", role: "executor", reference: reference({ pending: true }), ...more });
  const google = { agent: { ...agent("antigravity", "google", { model: "account-model" }) }, conversationId: "opaco/sesion-acp", mode: "request-review" };
  return [
    null, [], "room", 12, {}, room(), room({ cycle: 4, order: ["executor::first", "planner::last"] }), room({ cycle: Number.MAX_SAFE_INTEGER }),
    ...each("id", [undefined, null, "", " ", "../room", "room\n", "room\0", "ñ", "x".repeat(100), "x".repeat(101), 3]), ...each("active", [undefined, null, "Planner", "other", [], 1]),
    ...each("phase", [undefined, null, "running", "Planning", {}, 1, "idle", "planning", "waiting", "transferring", "executing", "completed", "paused", "failed"]),
    ...each("cycle", [undefined, null, -1, .5, Number.MAX_SAFE_INTEGER + 1, "1"]), ...each("order", [undefined, null, {}, "planner::item"]),
    ...["planner", "executor"].flatMap(role => each(role, [undefined, null, [], {}])),
    ...both("conversationId").flatMap(path => each(path, [undefined, "", "../otra", "session-id", `${conversationId}\n`, 1, conversationId.toUpperCase()])),
    ...both("agent").flatMap(path => [["profileId", ""], ["profileId", 4], ["profileName", " \t "], ["profileName", "x".repeat(200)], ["profileName", "🦖".repeat(101)], ["provider", "shell"], ["provider", ["claude"]], ["model", "--model x"], ["model", ""],
      ["model", "dos modelos"], ["model", "m\n"], ["model", " proveedor/modelo:1 "], ["model", "m".repeat(256)], ["model", "m".repeat(257)], ["model", null], ["model", undefined], ["effort", "unknown"], ["effort", "max"], ["effort", null], ["effort", undefined],
      ["fast", true], ["fast", false], ["fast", null], ["fast", "sí"], ["launch", null], ["launch", undefined], ["launch", { shell: "pwsh" }], ["launch.profileId", "otra"], ["launch.profileId", undefined], ["launch.command", " "], ["launch.shell", 1],
      ["launch.env", null], ["launch.env", { "BAD KEY": "x", BUENA: "1" }], ["launch.launchMode", "inject"], ["launch.launchMode", "otro"]].map(([key, value]) => changed(`${path}.${key}`, value))),
    ...["default", "acceptEdits", "plan", "bypassPermissions", "auto", "dontAsk", "manual", "read-only", "ask", "full", "unknown", "AUTO", "", 1, [], null, undefined].flatMap(mode => both("mode").map(path => changed(path, mode))),
    ...["plan", "ask", "auto", "full", "read-only", null].map(mode => room({ executor: { agent: agent("trex", "tres"), conversationId: null, mode } })),
    room({ executor: google }), room({ executor: { ...google, conversationId: "a\nb" } }), room({ executor: { ...google, mode: "inventado" } }), room({ planner: { ...google, mode: null } }),
    room({ order: ["planner::safe:id", "executor::safe", "planner::safe:id", "unowned", "planner::", "planner::has space", "planner::bad\n", `executor::${"x".repeat(513)}`, `executor::${"🦖".repeat(256)}`, "__proto__", null, {}] }),
    room({ order: ["planner::m1:text:3", "planner::m1:text:1:2", "planner::m1:text:0", "planner::m1:thinking:4", "executor::m1:text:7", "planner::m1:text:1:2:3", "planner::m1:text:x", "planner:::text:1", "planner::m1:text:01"] }),
    room({ error: "Fallo útil\nAPI_KEY=SECRETO\n<environment_context>ENTORNO</environment_context>\n" + "🦖 ".repeat(1_000) }), room({ error: { message: "no es texto" } }),
    ...[[], {}, "pending", pending({ id: "bad\n" }), pending({ role: "other" }), pending({ reference: { id: "../bad", sourceLabel: "Claude" } }), pending({ reference: null }), pending(), pending({ cursor: null }), pending({ cursor: "executor::e1" }), pending({ cursor: "suelto" }), pending({ cursor: 4 })]
      .map(value => room({ pending: value })),
    ...["idle", "completed", "failed", "paused", "executing"].map(phase => room({ phase, pending: pending() })),
    ...[[], {}, "body", { id: "../plan", sourceLabel: "Claude" }, { id: "plan\n", sourceLabel: "Claude" }, { id: "plan", sourceLabel: "Claude", pending: "true" }, reference({ pending: true }), reference({ instruction: "Hazlo.\ntoken=x" })].map(plan => room({ plan })),
    ...[null, "x", {}, reference({ id: "chat_01" }), reference({ id: "a b" })].map(setupContext => room({ setupContext })), ...["planner", "executor", "nobody", null, 1].map(setupRole => room({ setupContext: reference(), setupRole })),
    ...[null, [], "x", {}, { planner: "planner::p1", executor: null }, { planner: "sin-papel", executor: 7 }, { planner: "executor::a b" }].map(delivered => room({ delivered })),
  ];
}

// --- El hilo -------------------------------------------------------------------------------------------

/** Lo mismo que hace la sala: el orden que sale vuelve a entrar hasta que no cambia. Con ids absurdos no acaba nunca: `null`. */
function settle(states, order) {
  for (let times = 0; times < 4; times++) {
    const merged = mergeRoomItems(states, order);
    if (JSON.stringify(order) === JSON.stringify(merged.order)) return merged;
    order = merged.order;
  }
  return null;
}
/** `steps`: cómo están los dos agentes cada vez. De cada uno, `[elementos, cuántos son del historial]`. */
function thread(name, seed, steps, whole = true) {
  let order = seed;
  const done = steps.map(({ planner, executor }) => {
    const states = Object.fromEntries(Object.entries({ planner, executor }).filter(([, own]) => own).map(([role, [items, historyCount = 0]]) => [role, { ...initialChatState(), items, historyCount }]));
    const merged = settle(states, order ?? []);
    if (!order || !merged) { order = null; return null; }
    order = merged.order;
    return { planner, executor, order, owners: merged.items.map(({ id }) => [id, merged.owners[id].originalId]), ...(whole ? { items: merged.items } : {}) };
  });
  return { name, order: seed, steps: done.filter(Boolean) };
}

const PIECES = ["a", "b", "c:1", "m1:text:0", "m1:text:1", "m1:text:3", "m1:text:0:2", "m1:text:0:3", "m1:thinking:0", "m1:thinking:0:1", "m2:text:0", "m2:text:01", "m2", "history-t-9", "con espacio", "", "m3:text:text:0"];
/** Hilos que cambian de cualquier manera, siempre los mismos: textos que llegan, historiales que se recargan, ids que se repiten. */
function* mixtures(count) {
  let seed = 20261231;
  const next = limit => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % limit; };
  const item = () => {
    const id = PIECES[next(PIECES.length)], messageId = next(id.includes("m") ? 12 : 3) ? id.split(":")[0] : id;
    return [() => user(id), () => text(id, "Hola", messageId, !next(2)), () => text(id, "Hola", messageId), () => thinking(id, "Mmm", messageId), () => tool(id), () => permission(id, next(2) ? "a" : null), () => notice(id), () => turn(id)][next(8)]();
  };
  const change = ([items, historyCount]) => {
    items = structuredClone(items);
    const at = next(items.length + 1);
    switch (next(8)) {
      case 0: items.splice(at, 0, item()); break;
      case 1: items.splice(at, 1); break;
      case 2: items = items.map((old, index) => index % 2 && old.kind === "user" ? { ...old, id: `n${old.id}` } : old); historyCount = items.length; break;
      case 3: for (const old of items) if (old.kind === "text" || old.kind === "thinking") old.text += " y más"; break;
      case 4: for (const old of items) if (old.kind === "text") Object.assign(old, { text: "Otra cosa", final: true }); break;
      case 5: for (const old of items) if (old.kind === "permission") Object.assign(old, { state: "allowed", toolUseId: "b" }); break;
      default: items.push(item());
    }
    return [items, Math.min(historyCount, items.length)];
  };
  for (let index = 0; index < count; index++) {
    let planner = [[], 0], executor = [[], 0];
    const order = Array.from({ length: next(5) }, () => `${next(2) ? "planner" : "executor"}::${PIECES[next(PIECES.length)]}`), steps = [];
    for (let step = 0; step < 4; step++) {
      for (let times = next(4); times >= 0; times--) planner = change(planner);
      if (next(2)) for (let times = next(4); times >= 0; times--) executor = change(executor);
      steps.push({ planner, ...(index % 5 || step > 1 ? { executor } : {}) });
    }
    const made = thread(`mezcla ${index}`, order, steps, false);
    if (made.steps.length) yield made;
  }
}

function threads() {
  const every = [user("user"), text("text", "Hola", "m"), thinking("thinking", "Pienso", "m"), tool("shared-tool"), permission("permission", "shared-tool"), permission("unlinked"), notice("notice"), turn("turn")];
  const seed = ["planner::local-plan-1", "planner::plan-1", "planner::t-p1", "executor::local-exec-1", "executor::result-1", "executor::t-e1", "planner::local-plan-2", "planner::plan-2", "planner::t-p2",
    "executor::local-exec-2", "executor::result-2", "executor::t-e2", "planner::post-cycle-live"];
  const history = [1, 2].flatMap(cycle => [user(`native-${cycle}`), thinking(`msg-${cycle}:thinking:0`, "R", `msg-${cycle}`), text(`msg-${cycle}:text:0:2`, "A", `msg-${cycle}`), text(`msg-${cycle}:text:0:3`, "B", `msg-${cycle}`), turn(`history-t-${cycle}`)]);
  const live = cycle => [user(`local-${cycle}`), thinking(`msg-${cycle}:thinking:0`, "R", `msg-${cycle}`), text(`msg-${cycle}:text:1`, "A", `msg-${cycle}`), text(`msg-${cycle}:text:3`, "B", `msg-${cycle}`), turn(`t-${cycle}`)];
  const built = cycle => [user(`exec-${cycle}`), text(`item-${cycle}`, "Hecho")];
  const exec = [...built(1), ...built(2)];
  return [
    thread("cada tipo de elemento, con ids repetidos en los dos", [], [{ planner: [every], executor: [every] }]),
    thread("un texto que llega no mueve nada", [], [{ executor: [[user("request"), text("answer", "Primer", "answer", false)]] }, { planner: [[text("plan", "Plan")]], executor: [[user("request"), text("answer", "Primer trozo"), tool("test")]] },
      { planner: [[text("plan", "Otro plan")]], executor: [[text("answer", "Primer trozo y más"), user("request"), tool("test")]] }]),
    thread("lo que falta conserva su sitio", ["executor::old-user", "executor::old-answer", "planner::plan", "executor::new-answer"], [{}, { planner: [[text("plan")]] },
      { planner: [[text("plan")]], executor: [[user("old-user"), text("old-answer"), text("new-answer")]] }, { planner: [[]], executor: [[text("new-answer")]] }]),
    thread("un orden estropeado e ids que se repiten", ["executor::same", "executor::same", "unknown", "planner::", "planner::missing", "planner::bad\0"],
      [{ planner: [[text("same", "vieja"), text("same", "nueva"), user("__proto__"), user("constructor"), user("invalid id")]], executor: [[text("same", "la otra")]] }]),
    thread("un historial con otros ids se intercala donde estaba", seed, [{
      planner: [[user("native-plan-1"), text("plan-1"), notice("history-p1"), turn("t-p1"), user("native-plan-2"), text("plan-2"), turn("t-p2"), user("post-cycle-live")], 7],
      executor: [[user("native-exec-1"), text("result-1"), turn("t-e1"), user("native-exec-2"), text("result-2"), turn("t-e2"), notice("history-tail"), user("new-live-request")], 7] }]),
    thread("lo recuperado se apoya en lo que existe", ["executor::absent-old-user", "executor::answer", "planner::later-cycle"], [{
      executor: [[user("native-user"), text("answer"), turn("recovered-turn"), notice("history-note"), user("live")], 4], planner: [[text("later-cycle")]] }]),
    thread("lo recuperado sin nada en lo que apoyarse", ["planner::absent", "executor::also-absent"], [{ executor: [[user("first"), text("second")], 2] }]),
    thread("los bloques de Claude se cuentan igual en directo y al recuperarlos", [], [{ planner: [live(1)] }, { planner: [live(1)], executor: [built(1)] }, { planner: [[...live(1), ...live(2)]], executor: [built(1)] }, { planner: [[...live(1), ...live(2)]], executor: [exec] },
      { planner: [history, history.length], executor: [exec] }]),
    ...mixtures(80),
  ];
}

// --- Entregas, destinos y planes -----------------------------------------------------------------------

function deliveries() {
  const states = { planner: { ...initialChatState(), items: [user("p-user"), text("p-reply", "Plan listo")] }, executor: { ...initialChatState(), items: [user("e-user"), tool("e-tool"), text("e-reply", "Hecho"), turn("e-turn", "diff --git a/x b/x")] } };
  const merged = mergeRoomItems(states, []), delivered = [undefined, {}, { planner: null }, { planner: "executor::e-user" }, { planner: "executor::e-reply", executor: "planner::p-reply" }, { planner: merged.order.at(-1) }, { planner: "executor::vanished", executor: null }];
  return { order: merged.order, items: merged.items, cases: delivered.flatMap(delivered => ["planner", "executor"].flatMap(role => [true, false].map(own => {
    const { items, ...delivery } = roomDelivery(room({ delivered }), merged, role, own);
    return { delivered, role, own, ...delivery, items: items.map(item => item.id) };
  }))) };
}

function routes() {
  const google = agent("antigravity", "google"), swapped = room({ planner: { agent: agent("codex", "uno") }, executor: { agent: agent("claude", "dos") } });
  const all = [room(), room({ active: "planner", phase: "planning" }), room({ phase: "waiting" }), swapped, room({ active: "planner", executor: { agent: agent("claude", "dos") } }), room({ planner: { agent: agent("trex", "uno") }, executor: { agent: google } })];
  const prefixes = ["/plan", "/planificar", "@planificador", "@planner", "@ejecutor", "@executor", "@Claude", "@CODEX", "@trex", "@Antigravity", "/Plan"];
  const texts = [...prefixes.flatMap(prefix => [`  ${prefix} Añade un índice.  `, `${prefix}\nPrueba.\n\nY otra cosa.`, prefix, ` ${prefix}\n `]), "Implementa la idea del planner", "Pide a Claude un plan", "@plannerish Haz un plan", "/planning work", "@executor: Prueba", "hola @planner", "", "  ", "\u00a0@planner\u2003x\ufeff"];
  return all.flatMap(room => texts.map(text => ({ active: room.active, phase: room.phase, providers: [room.planner.agent.provider, room.executor.agent.provider], text, route: routeRoomMessage(text, room) })));
}

function plans() {
  const marked = plan => `<trex_plan>\n${plan}\n</trex_plan>`, exit = (id, plan, status = "done") => tool(id, "ExitPlanMode", { plan }, status);
  const answers = (id, input) => tool(id, "AskUserQuestion", input), region = { questions: [{ id: "region", question: "¿Qué región?", header: "Región", options: [] }], answers: { "¿Qué región?": "Lima" } };
  const secret = "Mantener la navegación.\napi_key: CLAVE\n<credentials>X</credentials>\nFin. 🦖";
  const lists = [
    [], [user("u"), text("a", ` \r\n${marked("# Objetivo 🦖\n\n1. Revisar.\n\n```sh\nnpm test\n```")}\r\n `)], [text("a", marked("Solo"))], [user("u"), exit("a", "  # Plan\n\nPrueba.  ")], [user("u"), exit("a", "VIEJO"), user("v", "Usa SQLite."), text("q", "¿Cuánto tiempo?")],
    [user("u"), exit("a", "VIEJO"), text("b", "Espera: ¿qué base de datos?")], [user("u"), text("a", marked("VIEJO")), text("b", " \n")], [user("u"), exit("a", "VIEJO"), answers("b", region)], [user("u"), exit("a", "VIEJO"), answers("b", region), text("c", marked("Usa Lima."))],
    [user("u"), text("a", marked("VIEJO")), user("v"), text("b", marked("NUEVO"))], [user("u", marked("EJEMPLO")), thinking("a", marked("PIENSO")), { ...notice("n"), text: marked("AVISO") }, { ...permission("p"), toolName: "ExitPlanMode", input: { plan: "PERMISO" } }, { ...tool("r", "Read"), output: marked("LEÍDO") }],
    [text("a", marked("A MEDIAS"), "a", false)], ...["running", "error"].map(status => [exit("a", "NO", status)]), ...[undefined, null, "", " \n\t ", 4, [], {}].map(plan => [exit("a", plan)]), [exit("a", "VIEJO"), text("b", marked("NUEVO"))], [text("a", marked("VIEJO")), exit("b", "NUEVO")],
    ...["<trex_plan>sin cerrar", "sin abrir</trex_plan>", "<trex_plan></trex_plan>", "<trex_plan> \n\t </trex_plan>", "<trex_plan>uno<trex_plan>dos</trex_plan>", `${marked("UNO")}\n${marked("DOS")}`, `Ejemplo:\n${marked("X")}`, "`<trex_plan>X</trex_plan>`", `${marked("X")}\nRetirado.`, marked(secret)].map(value => [text("a", value)]),
    [exit("a", secret)], [text("a", "<trex_plan>uno"), text("b", "dos</trex_plan>")],
    [user("u", "Primera"), user("h", "<!-- trex-handoff:abc -->\nUn relevo"), user("k", "token=abc"), answers("a", { questions: [{ id: "clave", question: "Contraseña", isSecret: true, options: [] }, { id: "region", question: "Región", options: [] }], answers: { Contraseña: "PRIVADO", region: "Lima", otra: ["Sí", "No"] }, response: "PRIVADO" }),
      answers("b", { answers: { Secreto: "••••••", Vacía: "" } }), answers("c", { questions: [{ id: "x", question: "¿Algo?", options: [] }], response: "Lo que digas" }), tool("d", "AskUserQuestion", region, "running")],
  ];
  return lists.map(items => {
    const ids = items.filter(item => item.kind !== "user").map(item => item.id), completion = (status, itemIds) => ({ id: "fin", status, messageIds: ["u"], itemIds });
    return { items, plan: extractWorkflowPlan(items), clarifications: workflowClarifications(items),
      completed: [completion("completed", ids), completion("completed", ids.slice(1)), completion("interrupted", ids)].map(completion => ({ completion, plan: completedWorkflowPlan(items, completion) })) };
  });
}

/** `[petición, plan, tareas]`. Un plan largo es `[trozo, veces, final]` y de lo suyo solo se guarda cuánto ocupa. */
function contexts() {
  const task = (title, status) => ({ id: title, title, status, owner: "Claude 1" }), all = ["pending", "in_progress", "completed", "failed", "cancelled", "uncertain"].map(status => task(`Paso ${status}`, status));
  const captured = "\n\n---\n## Estado del proyecto capturado por TREX\nVIEJO", request = "Petición 🦖.";
  const space = 64 * 1024 - Buffer.byteLength(workflowPlanContext("x", request, source).content) + 1, long = size => [". ", (size - size % 2) / 2 - 1, "...".slice(1 - size % 2)];
  return [["Revisar.", "1. Revisar.\n2. Probar.", []], [`Completa.${captured}`, "Plan", all], ["token=y\nSigue", "api_key: X\nPlan", [task("password=1", "pending")]], ["Algo", "", []], ["Algo", "\u001b[31m\0", []], [request, long(space), []], [request, long(space + 1), []]]
    .map(([original, plan, tasks]) => {
      const written = Array.isArray(plan) ? plan[0].repeat(plan[1]) + plan[2] : plan;
      try {
        const { content } = workflowPlanContext(written, original, source, tasks);
        return { original, plan, tasks, ...(written === plan ? { content } : { bytes: Buffer.byteLength(content) }) };
      } catch (error) { return { original, plan, tasks, error: error.message }; }
    });
}

const REQUESTS = ["# Solicitud actual del usuario\n\nArregla ## esto\n\n## Novedades de Ejecutor · Codex desde tu última entrega\n\nx", "# Solicitud actual del usuario\n\nSolo la tarea\n\n---\n## Estado del proyecto capturado por TREX\nmain",
  "# Solicitud del usuario\nVarias\n\nlíneas\n\n# Continuidad del proyecto\n\nx", "# Solicitud actual del usuario\n\nUna\n\n## Contexto anterior del chat\n\nx", "# Solicitud actual del usuario\n\nUna\n\n## Contexto de la entrega pendiente que se revisa\n\nx", "# Solicitud actual del usuario\n\n\n\n## Novedades de x",
  "# Solicitud actual del usuario", " # Solicitud actual del usuario\n\nx", "# Solicitud actual del usuario \t\n \n  x  ", "sin encabezado", ""];

export function recordRules() {
  return {
    rooms: rooms().map(raw => {
      const room = normalizeAgentRoom(raw), restored = restoreAgentRoom(room), same = (a, b) => JSON.stringify(a) === JSON.stringify(b) ? "igual" : a;
      return { raw, room: room && same(room, raw), restored: restored && same(restored, room) };
    }), threads: threads(), deliveries: deliveries(), routes: routes(), plans: plans(),
    contexts: contexts(), source, requests: REQUESTS.map(content => ({ content, request: roomRequestText(content) })),
  };
}
export const readRules = async () => JSON.parse(await readFile(RULES, "utf8"));

/** Un caso por línea: así se ve cuál cambia. */
const lines = rules => `{\n${Object.entries(rules).map(([name, value]) => `  "${name}": ${Array.isArray(value) ? `[\n${value.map(entry => `    ${JSON.stringify(entry)}`).join(",\n")}\n  ]` : JSON.stringify(value)}`).join(",\n")}\n}\n`;
if (process.argv[1] === fileURLToPath(import.meta.url)) await writeFile(RULES, lines(recordRules()));
