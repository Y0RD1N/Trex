/**
 * Ejecuta un guion con el motor de TypeScript y devuelve, para cada paso, qué comandos pidió, qué
 * contestaron las acciones, qué avisó y qué cambió en lo que se ve del chat. El formato está en
 * `README.md`; la versión de Rust, en `crates/trex-engine/tests/support/mod.rs`, hace lo mismo y en el
 * mismo orden.
 */
import { bundleEngine } from "./empaquetar.mjs";
import { createClock } from "./reloj.mjs";

/** Lo que el paquete toma del navegador: cada caso recibe los suyos y no queda nada de uno para otro. */
export const GLOBALS = ["globalThis", "window", "document", "navigator", "localStorage", "crypto", "performance", "Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval", "requestAnimationFrame"];

/** Peticiones y respuestas de JSON-RPC 2.0. `message` dice qué línea lleva un mensaje de la persona y con qué id. */
const jsonRpc = message => ({
  request: line => line.method && line.id !== undefined ? { kind: line.method, id: line.id } : null, message,
  reply: (id, { result, error }) => ({ jsonrpc: "2.0", id,
    ...(error === undefined ? { result: result ?? {} } : { error: typeof error === "string" ? { code: -32000, message: error } : error }) }),
});

/** Cómo pregunta y cómo se contesta en cada protocolo. */
const PROTOCOLS = {
  antigravity: jsonRpc(line => line.method === "session/prompt" ? line.id : null),
  trex: jsonRpc(line => line.method === "turn/start" ? line.params.messageId : null),
  claude: {
    request: line => line.type === "control_request" ? { kind: line.request?.subtype, id: line.request_id } : null,
    message: line => line.type === "user" ? line.uuid : null,
    reply: (id, { result, error }) => ({ type: "control_response", response: error === undefined
      ? { subtype: "success", request_id: id, response: result ?? {} } : { subtype: "error", request_id: id, error } }),
  },
  codex: {
    request: line => line.method && line.id !== undefined ? { kind: line.method, id: line.id } : null,
    message: line => line.params?.clientUserMessageId ?? null,
    reply: (id, { result, error }) => error === undefined ? { id, result: result ?? {} } : { id, error: typeof error === "string" ? { code: -32000, message: error } : error },
  },
};

export const plain = value => value === undefined ? null : JSON.parse(JSON.stringify(value));
/** Todo lo simulado contesta en microtareas: con vaciarlas unas cuantas veces el motor queda quieto. */
export const settle = async () => { for (let round = 0; round < 4; round++) await new Promise(resolve => setImmediate(resolve)); };
/** La respuesta que toca: van en orden y la última se repite. */
export const take = (answers, counts, key) => {
  const list = Array.isArray(answers?.[key]) ? answers[key] : answers?.[key] ? [answers[key]] : [];
  const index = counts.get(key) ?? 0;
  counts.set(key, index + 1);
  return list[Math.min(index, list.length - 1)];
};

/** Lo que cambió. De los mensajes solo se repite desde el primero que es distinto: `{ keep, then }`. */
export function changesOf(before, after) {
  const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
  const changes = {};
  for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) if (!same(before[key], after[key])) changes[key] = after[key] ?? null;
  if (changes.items && before.items) {
    const keep = before.items.findIndex((item, index) => !same(item, after.items[index]));
    const kept = keep < 0 ? before.items.length : keep;
    if (kept) changes.items = { keep: kept, then: after.items.slice(kept) };
  }
  return changes;
}

export function browserGlobals(clock, host) {
  let uuids = 0, frames = 0;
  const stored = new Map();
  const localStorage = { getItem: key => stored.get(key) ?? null, setItem: (key, value) => { stored.set(key, String(value)); }, removeItem: key => { stored.delete(key); } };
  const { setTimeout, clearTimeout, setInterval } = clock;
  const events = { addEventListener() {}, removeEventListener() {}, dispatchEvent: () => true };
  return {
    globalThis: { host }, document: undefined, navigator: { platform: "Linux", userAgent: "" }, localStorage,
    window: { setTimeout, clearTimeout, setInterval, clearInterval: clearTimeout, localStorage, ...events },
    crypto: { randomUUID: () => `00000000-0000-4000-8000-${String(++uuids).padStart(12, "0")}` },
    // Con esta hora, `lineBatch` siempre cree que pasó más de una tanda y entrega cada línea al llegar.
    performance: { now: () => frames += 1000 },
    Date: clock.Date, setTimeout, clearTimeout, setInterval, clearInterval: clearTimeout, requestAnimationFrame: () => 0,
  };
}

/** Los comandos de Trex y el asistente simulado, según el guion. */
function createHost(protocol, spec, clock) {
  const listeners = new Map(), answered = new Map(), replied = new Map(), requests = new Map();
  const processes = [], dead = new Set(), messages = [], pending = [], missing = new Set();
  const calls = [];
  let session = null;

  const emit = (event, id, payload) => { if (!dead.has(id)) listeners.get(`agent-${event}-${id}`)?.({ payload }); };
  const exit = (id, code) => { emit("exit", id, { code }); dead.add(id); };
  /** `${request:initialize}`, `${message:2}`, `${message:last}` y `${session}`: datos que solo se conocen en marcha. */
  const lookup = (name, key) => name === "session" ? session : name === "request" ? requests.get(key) : key === "last" ? messages.at(-1) : messages[Number(key) - 1];
  const fill = value => {
    if (Array.isArray(value)) return value.map(fill);
    if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, fill(item)]));
    if (typeof value !== "string") return value;
    const get = (whole, name, key) => { const found = lookup(name, key); if (found === undefined || found === null) throw new Error(`Aún no existe ${whole}.`); return found; };
    const whole = /^\$\{(request|message|session)(?::([^}]+))?\}$/.exec(value);
    return whole ? get(...whole) : value.replace(/\$\{(request|message|session)(?::([^}]+))?\}/g, get);
  };

  const written = ({ id, line }) => {
    let message;
    try { message = JSON.parse(line); } catch { return; }
    const sent = protocol.message(message), request = protocol.request(message);
    if (sent) messages.push(sent);
    if (!request) return;
    requests.set(request.kind, request.id);
    pending.push(() => {
      const answer = take(spec.assistant, replied, request.kind);
      if (answer) emit("line", id, { lines: [JSON.stringify(protocol.reply(request.id, fill(answer)))] });
    });
  };
  const observe = (command, args) => {
    if (command === "agent_spawn") {
      processes.push(args.id);
      const at = args.flags.indexOf("--session-id");
      if (at >= 0) session = args.flags[at + 1];
    } else if (command === "agent_write") written(args);
    else if (command === "agent_kill") pending.push(() => exit(args.id, null));
  };

  return {
    fill, exit, emit, missing,
    /** El proceso número `index` (el primero es el 1); sin número, el último. */
    process: index => processes.at(index ? index - 1 : -1),
    takeCalls: () => calls.splice(0),
    /** Cuando el motor no tiene más que hacer, el asistente contesta a lo que le preguntaron, de una en una. */
    async quiet() {
      await settle();
      while (pending.length) { pending.shift()(); await settle(); }
    },
    api: {
      listen(name, callback) { listeners.set(name, callback); return Promise.resolve(() => { if (listeners.get(name) === callback) listeners.delete(name); }); },
      invoke(command, input) {
        // El puente con el móvil es de la ventana, no del motor.
        if (command.startsWith("remote_")) return Promise.resolve(null);
        const args = plain(command === "agent_spawn" ? input.request : input ?? {});
        calls.push([command, args]);
        const answer = take(spec.backend, answered, command);
        if (!answer) { missing.add(command); return Promise.reject(`Sin simular: ${command}`); }
        const finish = () => {
          if (answer.error !== undefined) return Promise.reject(plain(answer.error));
          observe(command, args);
          return Promise.resolve(plain(answer.result));
        };
        return answer.delay ? new Promise(resolve => clock.setTimeout(resolve, answer.delay)).then(finish) : finish();
      },
    },
  };
}

/** Las acciones de la persona. Las que acaban en algo lo apuntan en `results`. */
function createActions(engine, session, host, { uuid, now, configure }) {
  const queued = step => ({ id: uuid(), text: step.text, images: step.images ?? [], previews: step.previews ?? [], createdAt: now(), ...(step.delivery ? { delivery: step.delivery } : {}) });
  const permission = id => {
    const item = session().state.items.find(entry => entry.kind === "permission" && entry.id === id);
    if (!item) throw new Error(`No hay ninguna petición «${id}».`);
    return item;
  };
  return {
    start: () => session().start(),
    send: step => session().send(step.text, step.images ?? [], step.previews ?? [], step.display ?? undefined),
    sendNow: step => session().sendNow(step.text, step.images ?? [], step.previews ?? [], step.display ?? undefined),
    steer: step => session().steer(queued(step)),
    edit: step => session().edit(host.fill(step.item), step.text, step.images ?? [], step.previews ?? []),
    deliverQueued: () => session().send(engine.INBOX_WAKE, [], []),
    refreshSkills: () => session().refreshSkills(),
    recover: () => session().recover?.(),
    refreshUsage: () => session().usageControls?.refresh(),
    setup: step => session().setup?.actions.find(action => action.label === step.action).run(),
    runCommand: step => session().runCommand(step.name, step.args ?? ""),
    enqueue: step => { void session().queue.client.enqueue(queued(step)).catch(() => undefined); },
    configure: step => configure(step.options),
    reset: () => { session().reset(); },
    interrupt: () => { session().interrupt(); },
    notice: step => { session().notice(step.tone, step.text); },
    answer: step => { session().answer(permission(host.fill(step.item)), step.allowed, step.remember ?? false, step.choices ?? undefined); },
    setMode: step => { session().setMode(step.mode); },
    setModel: step => { session().setModel(step.model); },
    setEffort: step => { session().setEffort(step.effort); },
    setFast: step => { session().setFast(step.fast); },
  };
}
const REPORTED = new Set(["start", "send", "sendNow", "steer", "edit", "deliverQueued", "refreshSkills", "recover", "refreshUsage", "setup", "runCommand"]);

async function runCase(evaluate, provider, spec) {
  const clock = createClock(spec.clock.start), protocol = PROTOCOLS[provider];
  const host = createHost(protocol, spec, clock);
  const globals = browserGlobals(clock, host.api);
  evaluate(...GLOBALS.map(name => globals[name]));
  const { engine } = globals.globalThis;

  const events = [];
  const options = { visible: false, onRunning() { events.push("running"); }, onExit(_id, code) { events.push({ exited: code }); } };
  const chat = engine.open(provider, options);
  const configure = ({ images, ...changes }) => {
    Object.assign(options, changes);
    if (images !== undefined) options.imageServer = images ? () => host.api.invoke("images_mcp", { session: options.sessionId }) : undefined;
    chat.render();
  };
  const actions = createActions(engine, () => chat.value, host, { uuid: globals.crypto.randomUUID, now: clock.now, configure });
  const results = [];
  // `canWrite` es opcional: si falta, no se puede escribir en ella.
  const terminals = ({ entries, ...snapshot }) => ({ ...snapshot, entries: entries.map(entry => ({ ...entry, canWrite: entry.canWrite ?? false })) });
  // Las terminales, los subagentes y lo que solo tienen algunos asistentes no están en el estado: la ventana los mira aparte.
  const shown = () => {
    const { modes, setup, usageControls: usage, supportsCompact } = chat.value;
    return plain({
      terminals: chat.value.terminals ? terminals(chat.value.terminals.snapshot) : null, subagents: engine.subagents(options.sessionId),
      extras: { modes, setup: setup && { ...setup, actions: setup.actions.map(action => action.label) }, usage: usage && { loading: usage.loading, error: usage.error }, supportsCompact },
    });
  };
  let state = {}, beside = { terminals: { status: "disconnected", error: null, entries: [] }, subagents: [], extras: {} };
  configure(spec.options);

  const act = name => step => {
    const settled = outcome => { if (REPORTED.has(name)) results.push([name, outcome]); };
    const fail = error => settled({ error: error instanceof Error ? error.message : plain(error) });
    try {
      const outcome = actions[name](step);
      if (outcome instanceof Promise) outcome.then(value => settled({ ok: plain(value) }), fail); else settled({ ok: plain(outcome) });
    } catch (error) { if (!REPORTED.has(name)) throw error; fail(error); }
  };
  const line = async (value, id) => { host.emit("line", id, { lines: [value] }); await host.quiet(); };
  const perform = async step => {
    const id = host.process(step.process);
    if (step.show) { options.visible = true; chat.render(); }
    else if (step.line) await line(JSON.stringify(host.fill(step.line)), id);
    else if (step.lines) for (const each of step.lines) await line(JSON.stringify(host.fill(each)), id);
    else if (step.raw !== undefined) await line(step.raw, id);
    else if (step.stderr !== undefined) host.emit("stderr", id, { line: step.stderr });
    else if (step.exit !== undefined) host.exit(id, step.exit);
    else if (step.reply) await line(JSON.stringify(protocol.reply(host.fill(`\${request:${step.reply}}`), host.fill({ result: step.result, error: step.error }))), id);
    else if (step.do === "close") chat.dispose();
    else if (actions[step.do]) act(step.do)(step);
    else if (step.advance !== undefined) await clock.advance(step.advance, host.quiet);
    else throw new Error(`Paso desconocido: ${JSON.stringify(step)}`);
  };

  const expected = [];
  for (const [index, step] of spec.steps.entries()) {
    try {
      await clock.advance(spec.clock.step, host.quiet);
      await perform(step);
      await host.quiet();
    } catch (error) { throw new Error(`Paso ${index + 1}: ${error.message}`, { cause: error }); }
    const next = plain(chat.value.state), nextBeside = shown(), calls = host.takeCalls(), changed = changesOf(state, next);
    expected.push({
      ...(calls.length ? { calls } : {}), ...(results.length ? { results: results.splice(0) } : {}), ...(events.length ? { events: events.splice(0) } : {}),
      ...(Object.keys(changed).length ? { state: changed } : {}), ...changesOf(beside, nextBeside),
    });
    [state, beside] = [next, nextBeside];
  }
  if (host.missing.size) throw new Error(`El guion no dice qué contestan estos comandos: ${[...host.missing].join(", ")}`);
  return expected;
}

/** Empaqueta el motor una vez; cada caso lo evalúa de nuevo, con sus propias variables globales. */
export async function createRunner() {
  // Las horas que salen en los avisos («se restablece a las 14:30») dependen de la zona.
  process.env.TZ = "UTC";
  const evaluate = new Function(...GLOBALS, await bundleEngine());
  return (provider, defaults, spec) => runCase(evaluate, provider, {
    clock: defaults.clock, steps: spec.steps,
    options: { ...defaults.options, ...spec.options },
    backend: { ...defaults.backend, ...spec.backend },
    assistant: spec.assistant === false ? {} : { ...defaults.assistant, ...spec.assistant },
  });
}
