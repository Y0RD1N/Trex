import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import test from "node:test";
import { createGroupRunner, KINDS, merge } from "./motor/grupo.mjs";
import { plain, settle } from "./motor/guion.mjs";
import { createWindow } from "./motor/ventana.mjs";

const folder = new URL("../crates/trex-engine/tests/reference/room/", import.meta.url);
const read = async name => JSON.parse(await readFile(new URL(name, folder), "utf8"));
const defaults = await read("defaults.json");
const cases = (await readdir(folder)).filter(name => name !== "defaults.json");
const run = await createGroupRunner(), openWindow = await createWindow("useServerRoom");
const ROLES = ["planner", "executor"], COMMANDS = ["compact", "review", "model", "status", "clear", "new", "inventado"];

const spoken = [], titles = [], processes = [];
/** La pestaña: guarda la sala que le dan, como hace la ventana. */
function open(saved, answers) {
  const props = {
    ...defaults.chat, sessionTitle: defaults.chat.title, visible: true, room: plain(saved), profileId: "claude-1", profileName: "Claude 1",
    command: "claude", args: "", shell: "bash", env: null, conversationId: null, mode: null,
    onRoomChange: room => { props.room = room; queueMicrotask(() => window.render()); }, onTitle: (_id, title) => { titles.push(title); }, onMessage: message => { spoken.push(message); },
    onRunning: () => { processes.push("running"); }, onExit: (_id, code) => { processes.push({ exited: code }); },
  };
  for (const list of [spoken, titles, processes]) list.length = 0;
  const window = openWindow(props, answers);
  return { props, window };
}

/** Lo que contaría el servidor de una sala que va como `hook`, el de la ventana: los dos deciden lo mismo (`tests/room.rs`). */
const reported = ({ group: hook, saved }) => ({
  title: null, saved, view: { ...KINDS.room.view(hook, saved), said: null }, state: hook.aggregate.state, queue: { snapshot: hook.aggregate.queue.snapshot, ready: hook.aggregate.queue.ready, error: hook.aggregate.queue.error },
  members: Object.fromEntries(ROLES.map(role => [role, { label: role, provider: saved[role].agent.provider, state: hook.sessions[role].state,
    queue: { snapshot: hook.sessions[role].queue.snapshot, ready: hook.sessions[role].queue.ready, error: hook.sessions[role].queue.error } }])),
});
/** Lo que mira el dibujo. */
const drawn = (room, saved) => plain({
  saved, ...Object.fromEntries(["lock", "busy", "working", "hasQueue", "disableSelection", "planIntent", "itemLabels", "roomTaskPlan"].map(name => [name, room[name]])),
  items: room.aggregate.state.items, provider: room.aggregate.provider, queue: room.aggregate.queue.snapshot,
  states: Object.fromEntries(ROLES.map(role => { const { items, ...state } = room.states[role]; return [role, { ...state, items: items.length }]; })),
  queues: ROLES.map(role => room.sessions[role].queue.snapshot),
  sendReasons: ROLES.map(role => room.queuedSendReason({ id: `${role}::x` })), commandReasons: COMMANDS.map(name => room.localCommandReason(name)),
});

for (const name of cases) {
  test(`a room on the server is drawn like one in the window: ${name.replace(".json", "")}`, async () => {
    const spec = await read(name);
    let there = null;
    await run("room", defaults, spec, async (step, value) => {
      const { group: hook, saved } = value;
      // La misma acción de la persona pide allí lo mismo que decide aquí.
      if (there && step.do === "request") {
        const { do: action, ...args } = step.action, { room } = there.window.value;
        there.window.orders();
        KINDS.room.request[action](there.window.value, args);
        await settle();
        assert.deepEqual(there.window.orders(), action === "select" && args.role === room.active ? [] : [{ do: "request", action: step.action }]);
      }
      if (step.do === "close") return;
      there ??= open(merge(defaults, spec).saved);
      await settle();
      await there.window.tell(reported(value), "agentRoom");
      assert.deepEqual(drawn(there.window.value, there.window.value.room), drawn(hook, saved));
      assert.deepEqual(plain(there.props.room), plain(saved), "la pestaña guarda la sala como está allí");
    });
  });
}

/** Una sala que ya llegó, como la deja el primer paso de un caso. */
async function arrived(answers) {
  let first;
  await run("room", defaults, { steps: [{ show: true }] }, (_step, value) => { first = reported(value); });
  const there = open(defaults.saved, answers);
  await settle();
  const before = there.window.value;
  await there.window.tell(first, "agentRoom");
  there.window.orders();
  return { ...there, first, before, tell: changes => there.window.tell(merge(first, changes), "agentRoom") };
}

test("until the server answers there is only what the tab knew, and nothing can be pressed", async () => {
  const { window, before } = await arrived();
  assert.equal(before.aggregate, null);
  assert.deepEqual([before.room.id, before.sessions, before.states], ["room-1", {}, {}]);
  assert.ok(before.disableSelection && before.working);
  assert.ok(!before.lock && !before.busy, "todavía no hay nada que detener");
  assert.ok(window.value.aggregate && !window.value.disableSelection && !window.value.working);
  assert.deepEqual(spoken, []);
});

test("a room is opened there as it was saved, and closed with its tab", async () => {
  const { props, window } = open(defaults.saved);
  await settle();
  const [[method, { tab }], [follow]] = window.calls;
  assert.deepEqual([method, follow], ["chat.open", "chat.follow"]);
  assert.deepEqual(tab.agentRoom, plain(props.room));
  window.close();
});

test("a message goes to the room first, and it says what to do with it", async () => {
  let answer = "accepted";
  const { window } = await arrived({ "chat.act": ({ action }) => action.do === "beforeSend" ? answer : null });
  const send = () => window.value.beforeSend("Haz un menú", [], []);
  assert.equal(await send(), true);
  assert.deepEqual(window.orders(), [{ do: "beforeSend", message: { text: "Haz un menú", images: [], previews: [] } }]);
  answer = "continue";
  assert.equal(await send(), false);
  answer = { blocked: "Espera a que ambas sesiones y sus colas estén disponibles." };
  assert.equal(await send(), "blocked");
  assert.deepEqual(spoken, ["Espera a que ambas sesiones y sus colas estén disponibles."]);
});

test("a queued message is only sent to the agent whose turn it is", async () => {
  const { window } = await arrived({ "chat.act": () => true });
  assert.equal(await window.value.sendRoomMessage("executor", "Sigue", [], [], undefined, true), false);
  assert.deepEqual(window.orders(), []);
  assert.equal(await window.value.sendRoomMessage("planner", "Sigue", [], [], undefined, true), true);
  assert.deepEqual(window.orders(), [{ do: "sendNow", message: { text: "Sigue", images: [], previews: [] } }]);
});

test("the review closes when the room stops being stopped", async () => {
  const { window, tell } = await arrived();
  await tell({ saved: { phase: "paused", error: "Sala detenida." } });
  window.value.setReviewing(true);
  await settle();
  await tell({ saved: { phase: "paused", error: "Otra cosa." } });
  assert.equal(window.value.reviewing, true);
  await tell({ saved: { phase: "transferring", error: null } });
  assert.equal(window.value.reviewing, false);
  window.value.setReviewing(true);
  await settle();
  window.value.stop();
  await settle();
  assert.deepEqual([window.value.reviewing, window.orders()], [false, [{ do: "interrupt" }]]);
});

test("the tab is over only when neither agent is left", async () => {
  const { tell } = await arrived();
  const process = (planner, executor, exitCode = null) => tell({ members: { planner: { state: { process: planner, exitCode } }, executor: { state: { process: executor } } } });
  await process("ready", "ready");
  processes.length = 0;
  await process("exited", "ready", 3);
  assert.deepEqual(processes, []);
  await process("exited", "failed", 3);
  assert.deepEqual(processes, [{ exited: 3 }]);
  await process("ready", "failed");
  assert.deepEqual(processes, [{ exited: 3 }, "running"]);
});

test("the server names the tab and says things once", async () => {
  const { tell } = await arrived();
  await tell({ title: "Haz un menú", view: { said: { id: 4, text: "El otro agente sigue trabajando." } } });
  await tell({ title: "Haz un menú", view: { said: { id: 4, text: "El otro agente sigue trabajando." } } });
  assert.deepEqual([titles, spoken], [["Haz un menú"], ["El otro agente sigue trabajando."]]);
});

test("a room that could not be opened says why instead of preparing forever", async () => {
  const { window } = open(defaults.saved, { "chat.open": () => { throw new Error("Lo guardado de esta sala no vale."); } });
  await settle();
  const { aggregate, disableSelection, sessions } = window.value;
  assert.deepEqual([aggregate.state.process, aggregate.state.stderr, disableSelection, sessions], ["failed", ["Lo guardado de esta sala no vale."], true, {}]);
});
