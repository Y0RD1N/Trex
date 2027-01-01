import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import test from "node:test";
import { createGroupRunner, KINDS, merge } from "./motor/grupo.mjs";
import { plain, settle } from "./motor/guion.mjs";
import { createWindow } from "./motor/ventana.mjs";

const folder = new URL("../crates/trex-engine/tests/reference/team/", import.meta.url);
const read = async name => JSON.parse(await readFile(new URL(name, folder), "utf8"));
const defaults = await read("defaults.json");
const cases = (await readdir(folder)).filter(name => name !== "defaults.json");
const run = await createGroupRunner(), openWindow = await createWindow("useServerTeam");
const COMMANDS = ["compact", "review", "model", "status", "clear", "help", "inventado"];
const membersOf = team => [team.master, ...team.workers];

const spoken = [], titles = [], processes = [];
/** La pestaña: guarda el equipo que le dan, como hace la ventana. */
function open(saved, answers) {
  const props = {
    ...defaults.chat, sessionTitle: defaults.chat.title, visible: true, team: plain(saved), profileId: "claude-1", profileName: "Claude 1",
    command: "claude", args: "", shell: "bash", env: null, conversationId: null, mode: null,
    onTeamChange: team => { props.team = team; queueMicrotask(() => window.render()); }, onTitle: (_id, title) => { titles.push(title); }, onMessage: message => { spoken.push(message); },
    onRunning: () => { processes.push("running"); }, onExit: (_id, code) => { processes.push({ exited: code }); },
  };
  for (const list of [spoken, titles, processes]) list.length = 0;
  const window = openWindow(props, answers);
  return { props, window };
}

const queueOf = ({ queue: { snapshot, ready, error } }) => ({ snapshot, ready, error });
/** Lo que contaría el servidor de un equipo que va como `hook`, el de la ventana: los dos deciden lo mismo (`tests/team.rs`). */
const reported = ({ group: hook, saved }) => ({
  title: null, saved, view: { ...KINDS.team.view(hook, saved), said: null }, state: hook.aggregate.state, queue: queueOf(hook.aggregate),
  members: Object.fromEntries(membersOf(saved).filter(({ id }) => hook.sessions[id]).map(({ id, name, agent }) => [id, { label: name, provider: agent.provider, state: hook.sessions[id].state, queue: queueOf(hook.sessions[id]) }])),
});
/** Lo que mira el dibujo. */
const drawn = (team, saved) => plain({
  saved, ...Object.fromEntries(["opened", "starting", "preparing", "busy", "paused", "locked", "permissionsLocked", "restored", "usage", "owners"].map(name => [name, team[name]])),
  snapshot: team.snapshot && { ...team.snapshot, heartbeat: 0 }, items: team.aggregate.state.items, provider: team.aggregate.provider, queue: team.aggregate.queue.snapshot,
  states: Object.fromEntries(Object.entries(team.states).map(([id, { items, ...state }]) => [id, { ...state, items: items.length }])),
  queues: Object.fromEntries(Object.entries(team.sessions).map(([id, { queue }]) => [id, queue.snapshot])),
  // Las sesiones simuladas lo ofrecen todas; de verdad, solo Trex CLI.
  recoverable: membersOf(saved).filter(member => member.agent.provider === "trex" && team.canRecover(member)).map(({ id }) => id), sendReason: team.queuedSendReason(), commandReasons: COMMANDS.map(name => team.localCommandReason(name)),
});

for (const name of cases) {
  test(`a team on the server is drawn like one in the window: ${name.replace(".json", "")}`, async () => {
    const spec = await read(name);
    let there = null;
    await run("team", defaults, spec, async (step, value) => {
      const { group: hook, saved } = value;
      // La misma acción de la persona pide allí lo mismo que decide aquí.
      if (there && step.do === "request") {
        const { do: action, ...args } = step.action;
        there.window.orders();
        KINDS.team.request[action](there.window.value, args);
        await settle();
        assert.deepEqual(there.window.orders(), [{ do: "request", action: step.action }]);
      }
      if (step.do === "close") return;
      there ??= open(merge(defaults, spec).saved);
      await settle();
      await there.window.tell(reported(value), "agentTeam");
      assert.deepEqual(drawn(there.window.value, there.window.value.team), drawn(hook, saved));
      assert.deepEqual(plain(there.props.team), plain(saved), "la pestaña guarda el equipo como está allí");
    });
  });
}

/** Un equipo que ya llegó, como lo deja el primer paso de un caso. */
async function arrived(answers, spec = {}) {
  let first;
  await run("team", defaults, { ...spec, steps: [{ show: true }] }, (_step, value) => { first = reported(value); });
  const there = open(merge(defaults, spec).saved, answers);
  await settle();
  const before = there.window.value;
  await there.window.tell(first, "agentTeam");
  there.window.orders();
  return { ...there, first, before, tell: changes => there.window.tell(merge(first, changes), "agentTeam") };
}

test("until the server answers there is only what the tab knew, and nothing can be pressed", async () => {
  const { window, before } = await arrived();
  assert.equal(before.aggregate, null);
  assert.deepEqual([before.team.id, before.sessions, before.states, before.snapshot], ["team-1", {}, {}, null]);
  assert.ok(before.starting && before.locked && before.permissionsLocked && before.queuedSendReason() && before.localCommandReason("model"));
  assert.ok(!before.busy && !before.canRecover(before.team.master));
  assert.deepEqual(Object.keys(before.usage.members), membersOf(before.team).map(({ id }) => id));
  assert.ok(window.value.aggregate && !window.value.starting && !window.value.locked && !window.value.permissionsLocked);
  assert.deepEqual(spoken, []);
});

test("a team is opened there as it was saved", async () => {
  const { props, window } = open(defaults.saved);
  await settle();
  const [[method, { tab }], [follow]] = window.calls;
  assert.deepEqual([method, follow], ["chat.open", "chat.follow"]);
  assert.deepEqual(tab.agentTeam, plain(props.team));
  window.close();
});

test("a subagent chosen before the team arrives is loaded as soon as it does", async () => {
  const { window } = open(defaults.saved);
  window.value.loadMember("codigo");
  window.value.loadMember("codigo");
  await settle();
  assert.ok(!window.calls.some(([method, { action }]) => action?.do === "request"));
  assert.deepEqual(spoken, []);
  const loadMember = window.value.loadMember;
  let first;
  await run("team", defaults, { steps: [{ show: true }] }, (_step, value) => { first = reported(value); });
  await window.tell(first, "agentTeam");
  assert.deepEqual(window.orders(), [{ do: "request", action: { do: "load", member: "codigo" } }]);
  window.value.loadMember("revision");
  await settle();
  assert.deepEqual(window.orders(), [{ do: "request", action: { do: "load", member: "revision" } }]);
  assert.equal(window.value.loadMember, loadMember, "si cambiara, el subagente elegido se volvería a abrir");
});

test("a message goes to the team first, and it says what to do with it", async () => {
  let answer = "continue";
  const { window } = await arrived({ "chat.act": ({ action }) => action.do === "beforeSend" ? answer : null });
  const send = () => window.value.beforeSend("Haz un menú", [], []);
  assert.equal(await send(), false);
  assert.deepEqual(window.orders(), [{ do: "beforeSend", message: { text: "Haz un menú", images: [], previews: [] } }]);
  answer = { blocked: "Revisa y reanuda el equipo antes de enviar nuevas instrucciones." };
  assert.equal(await send(), "blocked");
  assert.deepEqual(spoken, ["Revisa y reanuda el equipo antes de enviar nuevas instrucciones."]);
});

test("what is asked to a member goes to it, with its own ids", async () => {
  const { window, tell } = await arrived();
  const permission = { id: "codigo::p-1", kind: "permission", state: "pending", title: "Editar", options: [] };
  await tell({ state: { items: [permission] } });
  const { codigo, revision } = window.value.sessions;
  assert.deepEqual([codigo.state.items, revision.state.items], [[permission], []]);
  codigo.answer(permission, true, false);
  window.value.aggregate.answer(permission, true, false);
  await settle();
  assert.deepEqual(window.orders(), [{ do: "answer", item: "p-1", allowed: true, remember: false, member: "codigo" }, { do: "answer", item: "codigo::p-1", allowed: true, remember: false }]);
});

test("the composer is ready to write when the team this window resumed is open again", async () => {
  const { window, tell } = await arrived(undefined, { saved: { phase: "paused", error: "Equipo detenido." } });
  let focused = 0;
  window.value.root.current = { querySelector: () => ({ focus: () => { focused++; } }) };
  await tell({ saved: { epoch: "epoch-otro", phase: "running", error: null } });
  assert.equal(focused, 0, "lo reanudó otro equipo: aquí no se mueve el foco");
  window.value.resume();
  await settle();
  assert.equal(focused, 0);
  await tell({ saved: { epoch: "epoch-2", phase: "running", error: null } });
  assert.equal(focused, 1);
  await tell({ saved: { epoch: "epoch-3", phase: "running", error: null } });
  assert.equal(focused, 1);
});

test("the tab runs while the team is there, even if one of its agents closes", async () => {
  const { tell } = await arrived();
  const process = (principal, codigo) => tell({ members: { principal: { state: { process: principal } }, codigo: { state: { process: codigo } } } });
  await process("starting", "starting");
  processes.length = 0;
  await process("ready", "starting");
  await process("ready", "exited");
  await process("exited", "exited");
  assert.deepEqual(processes, ["running"]);
});

test("the server names the tab and says things once", async () => {
  const { tell } = await arrived();
  await tell({ title: "Haz un menú", view: { said: { id: 4, text: "Operaciones revisadas para Carla" } } });
  await tell({ title: "Haz un menú", view: { said: { id: 4, text: "Operaciones revisadas para Carla" } } });
  assert.deepEqual([titles, spoken], [["Haz un menú"], ["Operaciones revisadas para Carla"]]);
});

test("a team that could not be opened says why instead of preparing forever", async () => {
  const { window } = open(defaults.saved, { "chat.open": () => { throw new Error("Lo guardado de este equipo no vale."); } });
  await settle();
  const { aggregate, locked, sessions } = window.value;
  assert.deepEqual([aggregate.state.process, aggregate.state.stderr, locked, sessions], ["failed", ["Lo guardado de este equipo no vale."], true, {}]);
});
