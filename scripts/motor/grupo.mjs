/**
 * Ejecuta el guion de un grupo (una sala o un equipo) con su lógica de TypeScript y sesiones simuladas, y devuelve qué
 * pidió a Trex y a cada sesión, qué guardó y cómo quedó, paso a paso. El formato está en `README.md`; la versión de
 * Rust, en `crates/trex-engine/tests/support/group.rs`, hace lo mismo y en el mismo orden.
 */
import { bundleEngine } from "./empaquetar.mjs";
import { browserGlobals, changesOf, GLOBALS, plain, settle, take } from "./guion.mjs";
import { createClock } from "./reloj.mjs";
import { createJournal } from "./reparto.mjs";

const isObject = value => !!value && typeof value === "object" && !Array.isArray(value);
/** Un caso cambia solo lo que nombra; las listas, enteras. */
export const merge = (base, change) => isObject(base) && isObject(change)
  ? { ...base, ...Object.fromEntries(Object.entries(change).map(([key, value]) => [key, merge(base[key], value)])) } : change === undefined ? base : change;

/** Las colas que guarda Trex, con sus reglas. */
function createQueues(saved = {}) {
  const queues = new Map(Object.entries(plain(saved)));
  let receipts = 0, dispatches = 0;
  const queue = id => { if (!queues.get(id)?.outbox) queues.set(id, { messages: [], receipt: null, outbox: [], ...queues.get(id) }); return queues.get(id); };
  const commands = {
    list() {},
    enqueue(saved, { message }) { if (!saved.messages.some(old => old.id === message.id)) saved.messages.push(message); },
    remove(saved, { messageId }) { saved.messages = saved.messages.filter(message => message.id !== messageId); },
    read(saved) { if (!saved.receipt && saved.messages.length) Object.assign(saved, { receipt: { id: `receipt-${++receipts}`, messages: saved.messages }, messages: [] }); },
    ack(saved, { receiptId }) { if (saved.receipt?.id === receiptId) saved.receipt = null; },
    update(saved, { messageId, text, expectedText }) {
      const message = saved.messages.find(entry => entry.id === messageId);
      if (message?.text !== expectedText) throw "El mensaje ha cambiado.";
      message.text = text;
    },
    claim_direct(saved, { messageId }) {
      const index = saved.messages.findIndex(message => message.id === messageId);
      if (index < 0 || saved.outbox.length) throw "El mensaje ya no está disponible.";
      const [message] = saved.messages.splice(index, 1);
      saved.outbox.push({ id: `direct-${++dispatches}`, message, predecessors: saved.messages.slice(0, index).map(entry => entry.id) });
    },
    ack_direct(saved, { dispatchId }) { saved.outbox = saved.outbox.filter(entry => entry.id !== dispatchId); },
    restore_direct(saved, { dispatchId }) {
      const entry = saved.outbox.find(item => item.id === dispatchId);
      if (!entry) return;
      saved.outbox = saved.outbox.filter(item => item !== entry);
      saved.messages.splice(saved.messages.findLastIndex(message => entry.predecessors.includes(message.id)) + 1, 0, entry.message);
    },
  };
  return {
    replace: (id, value) => { queues.set(id, plain(value)); },
    run(command, args) { const saved = queue(args.queueId); commands[command](saved, args); return saved; },
  };
}

/** Los comandos de Trex. Las colas, las entregas y el reparto de un equipo funcionan solos; lo que diga `backend` tiene preferencia. */
function createTrex(spec, clock) {
  const queues = createQueues(spec.queues), journal = createJournal(spec.journal, clock), handoffs = new Map(Object.entries(spec.handoffs ?? {})), answered = new Map(), calls = [], missing = new Set();
  const handoff = (id, { content, git, ...source }) => ({ id, createdAt: clock.now(), sourceLabel: "Claude 1", sourceProvider: "claude", sourceSessionId: "t-0", cwd: "/srv/tienda", ...source, truncated: false,
    content: git && git !== "none" ? `${content}\n\n---\n## Estado del proyecto capturado por TREX\n\nEstado de Git (${git})` : content });
  let prepared = 0;
  const own = (command, args) => {
    if (command.startsWith("message_queue_")) return queues.run(command.slice(14), args);
    if (command.startsWith("agent_team_")) return journal.run(command.slice(11), args);
    if (command === "prepare_handoff") { const id = `handoff-${++prepared}`; handoffs.set(id, args); return handoff(id, args); }
    if (command === "load_handoff") { if (!handoffs.has(args.id)) throw "No se encontró la entrega."; return handoff(args.id, handoffs.get(args.id)); }
    missing.add(command);
    throw `Sin simular: ${command}`;
  };
  return {
    queues, journal, missing,
    takeCalls: () => calls.splice(0),
    api: {
      listen: () => Promise.resolve(() => undefined),
      invoke(command, input) {
        const args = plain(input ?? {});
        calls.push([command, args]);
        const answer = take(spec.backend, answered, command) ?? {};
        const finish = () => {
          if (answer.error !== undefined) return Promise.reject(plain(answer.error));
          try { return Promise.resolve(plain(answer.result === undefined ? own(command, args) : answer.result)); } catch (error) { return Promise.reject(error); }
        };
        return answer.delay ? new Promise(resolve => clock.setTimeout(resolve, answer.delay)).then(finish) : finish();
      },
    },
    /** Desde ahora, estos comandos contestan otra cosa. */
    answer: changes => { spec.backend = { ...spec.backend, ...changes }; for (const command of Object.keys(changes)) answered.delete(command); },
  };
}

/** Por qué no se puede ejecutar ahora un comando de los que cambian la conversación. Claude no tiene ninguno: se mira como si fuera Codex. */
function commandReason(room, saved) {
  const { agent } = saved[saved.active], { provider } = agent;
  agent.provider = "codex";
  try { return room.localCommandReason("compact"); } finally { agent.provider = provider; }
}

/** Lo propio de cada tipo de grupo: cómo se llama a su hook, qué se ve de él y qué se le puede pedir. */
export const KINDS = {
  room: {
    open: engine => ({ saved, onSaved, ...props }) => engine.useAgentRoom({ ...props, room: saved, onRoomChange: onSaved }),
    failure: saved => saved.error ?? "",
    view: (room, saved) => ({
      working: room.working, planIntent: room.planIntent, locked: room.lock, busy: room.busy, queued: room.hasQueue,
      sendReasons: Object.fromEntries(["planner", "executor"].map(role => [role, room.queuedSendReason({ id: `${role}::x` })])), commandReason: commandReason(room, saved),
    }),
    sendQueued: (room, message) => {
      const reason = room.queuedSendReason(message);
      return { reason, send: ({ id, text, images, previews }) => room.sendRoomMessage(id.split("::")[0], text, images, previews, undefined, true) };
    },
    request: {
      select: (room, { role }) => room.selectRole(role), newPlanning: room => room.newPlanning(), cancelPlanning: room => room.setPlanIntent(false),
      resume: room => room.resume(), continueQueue: (room, { role }) => { void room.continueQueue(role); }, cancelMessage: (room, { role, id }) => room.cancelMessage(role, id),
      setModel: (room, { role, model }) => room.setModel(role, model), setEffort: (room, { role, effort }) => room.setEffort(role, effort), retry: (room, { role }) => room.retry(role),
    },
  },
  team: {
    /** Un miembro publica con su id y su época: la de antes ya no cuenta. */
    open: engine => ({ saved, onSaved, ...props }) => {
      const { runtimes, publish, ...team } = engine.useAgentTeam({ ...props, team: saved, onTeamChange: onSaved });
      return {
        ...team, commands: engine.TEAM_COMMANDS, agents: Object.fromEntries(engine.teamMemberStatuses(team.snapshot)),
        members: runtimes.map(({ key, id, epoch, options }) => ({ key, role: { id, epoch }, options })), publish: ({ id, epoch }, session) => publish(id, epoch, session),
      };
    },
    failure: saved => saved.error ?? "",
    view: ({ snapshot, opened, starting, preparing, busy, locked, restored, usage, permissionsLocked, agents, queuedSendReason, commands, localCommandReason }) => ({
      snapshot: snapshot && { ...snapshot, heartbeat: 0 }, opened, starting, preparing, busy, locked, restored, usage, permissionsLocked, agents,
      sendReason: queuedSendReason(), commands: commands.filter(name => localCommandReason(name) === null), commandReason: localCommandReason("compact"),
    }),
    sendQueued: team => ({ reason: team.queuedSendReason() }),
    request: {
      stop: team => team.stop(), resume: team => team.resume(), budget: (team, { budget }) => team.setBudget(budget), permission: (team, { member, mode }) => team.setMemberMode(member, mode),
      load: (team, { member }) => team.loadMember(member), stopMember: ({ team, stopMember }, { member }) => stopMember(team.workers.find(({ id }) => id === member)),
      recover: ({ team, recoverMember }, { member }) => recoverMember([team.master, ...team.workers].find(({ id }) => id === member)),
      handoffConsumed: (team, { id }) => team.consumeHandoff(id),
    },
  },
};

/** `watch` recibe, tras cada paso, lo que devuelve el hook del grupo y lo que guardó. */
async function runCase(evaluate, kind, spec, watch) {
  const clock = createClock(spec.clock.start), trex = createTrex(spec, clock), globals = browserGlobals(clock, trex.api);
  evaluate(...GLOBALS.map(name => globals[name]));
  const { engine } = globals.globalThis;
  const { sessionId, cwd, projectId, projectName, title, settings } = spec.chat;
  const said = [], events = [], sent = [], results = [], opened = new Set(), counts = new Map();
  /** El miembro al que pertenece una sesión: su id es el del grupo y el suyo. */
  const nameOf = id => { const own = id.slice(spec.saved.id.length + 1); return Object.keys(spec.members).filter(name => own === name || own.startsWith(`${name}-`)).sort((a, b) => b.length - a.length)[0] ?? own; };
  const script = options => {
    const name = nameOf(options.sessionId), { provider = "claude", state, reopened, start, answers, extras } = spec.members[name] ?? {}, again = opened.has(name);
    opened.add(name);
    return {
      name, provider, start, extras, state: (again ? reopened : state) ?? {},
      log: (method, args) => { sent.push([name, method, ...(args === undefined ? [] : [plain(args)])]); },
      take: method => {
        const key = `${name}.${method}`, answer = take({ [key]: answers?.[method] === undefined ? [] : [answers[method]].flat() }, counts, key) ?? undefined;
        return answer === undefined || isObject(answer) ? answer : { ok: answer };
      },
      wait: ms => new Promise(resolve => clock.setTimeout(resolve, ms)),
    };
  };
  const props = {
    sessionId, cwd, projectId, projectName, sessionTitle: title, settings, visible: false,
    onMessage: message => { said.push(message); }, onTitle: (_id, value) => { events.push({ titled: value }); },
    onRunning: () => { events.push("running"); }, onExit: (_id, code) => { events.push({ exited: code }); },
  };
  const group = engine.openGroup(kind.open(engine), props, plain(spec.saved), script);
  const session = () => group.value.group.aggregate, item = id => session().state.items.find(entry => entry.id === id) ?? { id };
  const content = step => [step.text, step.images ?? [], step.previews ?? []];

  /** Las acciones que acaban en algo lo apuntan en `results`. */
  const reported = {
    beforeSend: step => {
      const from = said.length, outcome = group.value.group.beforeSend(...content(step));
      if (outcome === "blocked") return { blocked: said.splice(from).join("\n") };
      return outcome === false ? "continue" : outcome.then(value => value === true ? "accepted" : { blocked: kind.failure(group.value.saved) });
    },
    start: () => session().start(), recover: () => session().recover?.(), refreshSkills: () => session().refreshSkills(),
    send: step => session().send(...content(step), step.display), sendNow: step => session().sendNow(...content(step), step.display),
    steer: step => session().steer({ id: "steer", text: step.text, images: step.images ?? [], previews: step.previews ?? [], createdAt: clock.now() }),
    deliverQueued: () => session().send(engine.INBOX_WAKE, [], []),
    edit: step => session().edit(step.item, ...content(step)),
    runCommand: step => session().runCommand(step.name, step.args ?? ""),
    enqueue: step => session().queue.enqueue(...content(step)).then(() => null),
    remove: step => session().queue.client.remove(step.id).then(() => null),
    update: step => session().queue.client.update(step.id, step.text, step.expectedText).then(() => null),
    restoreDirect: step => session().queue.client.restoreDirect(step.id).then(() => null),
    ackDirect: step => session().queue.client.ackDirect(step.id).then(() => null),
    reload: () => session().queue.reload().then(() => null),
    /** «Enviar ahora» en un mensaje de la cola. */
    sendQueued: async step => {
      const message = session().queue.snapshot.messages.find(entry => entry.id === step.id), { reason, send } = kind.sendQueued(group.value.group, message);
      if (reason) throw new Error(reason);
      await engine.dispatchQueuedMessage(session().queue.client, message, send);
      return null;
    },
  };
  const silent = {
    request: ({ action: { do: name, ...args } }) => { kind.request[name](group.value.group, args); },
    reset: () => session().reset(), interrupt: () => session().interrupt(), notice: step => session().notice(step.tone, step.text),
    answer: step => session().answer(item(step.item), step.allowed, step.remember ?? false, step.choices),
    setMode: step => session().setMode(step.mode), setModel: step => session().setModel(step.model), setEffort: step => session().setEffort(step.effort), setFast: step => session().setFast(step.fast),
    close: () => group.dispose(),
  };
  const act = (name, step) => {
    const settled = outcome => { results.push([name, outcome]); };
    const fail = error => settled({ error: error instanceof Error ? error.message : plain(error) });
    try {
      const outcome = reported[name](step);
      if (outcome instanceof Promise) outcome.then(value => settled({ ok: plain(value) }), fail); else settled({ ok: plain(outcome) });
    } catch (error) { fail(error); }
  };
  const perform = async step => {
    if (step.show) { props.visible = true; group.render(); }
    else if (step.settings) { props.settings = { ...props.settings, ...step.settings }; group.render(); }
    else if (step.rename !== undefined) { props.sessionTitle = step.rename; group.render(); }
    else if (step.backend) trex.answer(step.backend);
    else if (step.journal) trex.journal.change(plain(step.journal));
    else if (step.member) {
      if (step.queue) trex.queues.replace(step.queueId ?? `t-${spec.saved.id}-${step.member}`, step.queue);
      group.member(step.member).perform(step);
    }
    else if (reported[step.do]) act(step.do, step);
    else if (silent[step.do]) silent[step.do](step);
    else if (step.advance !== undefined) await clock.advance(step.advance, settle);
    else throw new Error(`Paso desconocido: ${JSON.stringify(step)}`);
  };

  /** Lo que se ve del grupo, por partes. */
  const shown = () => {
    const { saved, group: hook } = group.value, { state, queue, modes, setup, usageControls: usage, supportsCompact } = session();
    return plain({
      saved, state, queue: { ...queue.snapshot, ready: queue.ready, error: queue.error }, view: kind.view(hook, saved),
      extras: { modes, setup: setup && { ...setup, actions: setup.actions.map(action => action.label) }, usage: usage && { loading: usage.loading, error: usage.error }, supportsCompact },
    });
  };
  const expected = [];
  let before = { saved: {}, state: {}, queue: {}, view: {}, extras: {} };
  group.render();
  await settle();
  for (const [index, step] of spec.steps.entries()) {
    try {
      await clock.advance(spec.clock.step, settle);
      await perform(step);
      await settle();
      await watch?.(step, group.value);
    } catch (error) { throw new Error(`Paso ${index + 1}: ${error.message}`, { cause: error }); }
    const now = shown(), lists = { calls: trex.takeCalls(), members: sent.splice(0), results: results.splice(0), said: said.splice(0), events: events.splice(0) };
    const changes = Object.entries(now).map(([part, value]) => [part, changesOf(before[part], value)]);
    expected.push(Object.fromEntries([...Object.entries(lists).filter(([, list]) => list.length), ...changes.filter(([, change]) => Object.keys(change).length)]));
    before = now;
  }
  if (trex.missing.size) throw new Error(`El guion no dice qué contestan estos comandos: ${[...trex.missing].join(", ")}`);
  return expected;
}

export async function createGroupRunner() {
  // Las horas que salen en los avisos dependen de la zona.
  process.env.TZ = "UTC";
  const evaluate = new Function(...GLOBALS, await bundleEngine());
  return (kind, defaults, spec, watch) => runCase(evaluate, KINDS[kind], merge(defaults, spec), watch);
}
