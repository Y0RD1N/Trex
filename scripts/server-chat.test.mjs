import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { applyPatch, emptyView, memberItems, mergeAway, projectsAfterAway, ServerChats } = await load("serverChat");
const { ServerSessions } = await load("serverSession");
const { initialChatState } = await load("chatState");

const blank = () => initialChatState(null);
const empty = () => emptyView(blank());
const settle = () => new Promise(resolve => setImmediate(resolve));
const user = (id, text) => ({ kind: "user", id, text, images: 0, previews: [] });
const said = (id, text) => ({ kind: "text", id, messageId: "m", text, final: false });

/** Un servidor de mentira: apunta lo que se le pide y contesta lo que diga la prueba. */
function world(answers = {}) {
  const calls = [];
  const chats = new ServerChats({
    call: async (method, params) => {
      calls.push([method, params]);
      const answer = answers[method];
      return typeof answer === "function" ? answer(params) : answer ?? null;
    },
    schedule: job => setImmediate(job),
  });
  const chat = chats.get("t-1", blank, () => ({ tab: { id: "t-1", projectId: "p", kind: "claude", subtitle: "Claude Code" }, project: null, fast: null }));
  const stream = () => calls.findLast(([method]) => method === "chat.follow")[1].stream;
  const patch = (seen, more) => chats.receive({ chat: "t-1", stream: stream(), seen, ...more });
  return { calls, chats, chat, stream, patch, methods: () => calls.map(([method]) => method) };
}

// La escribe crates/trex-engine/src/chats/mirror.rs: los dos lados se prueban con los mismos envíos.
const read = async name => JSON.parse(await readFile(new URL(`../crates/trex-engine/tests/reference/${name}.json`, import.meta.url), "utf8"));
const reference = await read("mirror"), together = await read("mirror-group");

test("the window ends up with exactly the chat the server has", () => {
  const view = reference.patches.reduce(applyPatch, empty());
  assert.deepEqual(view.state, reference.state);
  assert.deepEqual(view.queue, reference.queue);
  assert.ok(!("turnUsageBase" in view.state), "un campo que se va no se queda en undefined");
});

test("a room arrives with its agents, and each one is told only what changed", () => {
  const views = together.patches.map((view => patch => (view = applyPatch(view, patch)))(empty()));
  const last = views.at(-1);
  assert.deepEqual(last.group.saved, together.saved);
  assert.equal(last.title, "Haz un menú");
  assert.deepEqual(last.members.map(member => [member.id, member.label]), together.members.map(member => [member.id, member.label]));
  for (const [at, member] of together.members.entries()) {
    const { items, ...state } = member.state;
    assert.deepEqual({ ...last.members[at].state, items: [] }, { ...state, items: [] });
    assert.deepEqual(memberItems(last.state.items, member.id), items, "su parte sale del hilo conjunto");
  }
});

test("each agent of a room answers for itself, without the room in the way", async () => {
  const w = world({ "chat.act": () => ({ result: null, seen: 1 }) });
  w.chats.hold(w.chat);
  await settle();
  w.patch(1, { ...together.patches[0], seen: 1 });
  await settle();
  const view = w.chat.getView(), sessions = new ServerSessions(w.chat, () => {});
  const [first] = view.members;
  const session = sessions.session(first, first.provider, first.id);
  assert.equal(sessions.session(first, first.provider, first.id), session, "si no cambió, es la misma");
  assert.notEqual(sessions.session(view, first.provider), session);
  await session.interrupt();
  const { member, action } = w.calls.at(-1)[1];
  assert.deepEqual([member, action.do], [first.id, "interrupt"]);
});

test("a tab that becomes a room is another chat there", async () => {
  const w = world();
  w.chats.hold(w.chat);
  const opening = () => ({ tab: { id: "t-1", projectId: "p", kind: "claude", subtitle: "Sala", agentRoom: { id: "r1" } }, project: null, fast: null });
  assert.equal(w.chats.get("t-1", blank, opening), w.chat);
  const room = w.chats.get("t-1", blank, opening, "agentRoom/r1");
  assert.notEqual(room, w.chat);
  assert.equal(w.chats.get("t-1", blank, opening, "agentRoom/r1"), room);
});

test("what did not change keeps its identity, so it is not painted again", () => {
  const before = applyPatch(empty(), { seen: 1, state: { process: "ready" }, items: { length: 2, set: [[0, user("u", "Hola")], [1, said("a", "Bue")]] },
    subagents: { order: ["x", "y"], set: [{ id: "x", title: "X" }, { id: "y", title: "Y" }] } });
  const after = applyPatch(before, { seen: 2, items: { length: 2, grow: [[1, "nas"]] }, subagents: { order: ["y"], set: [] } });
  assert.equal(after.state.items[0], before.state.items[0]);
  assert.equal(after.state.items[1].text, "Buenas");
  assert.equal(before.state.items[1].text, "Bue", "lo anterior no se toca");
  assert.equal(after.queue, before.queue);
  assert.deepEqual(after.subagents.map(child => child === before.subagents[1]), [true]);
  assert.equal(applyPatch(after, { seen: 3, queue: before.queue }).state, after.state);
});

test("an action resolves when its effect can already be seen", async () => {
  const w = world({ "chat.act": () => ({ result: true, seen: 2 }) });
  w.chats.hold(w.chat);
  await settle();
  w.patch(1, { state: { process: "ready" } });
  let done = false;
  const sending = w.chat.act({ do: "send", message: { text: "Hola" } }).then(result => { done = true; return result; });
  await settle(); await settle();
  assert.equal(done, false, "todavía no llegó");
  w.patch(2, { state: { pendingTurns: 1 }, items: { length: 1, set: [[0, user("u", "Hola")]] } });
  assert.equal(await sending, true);
  assert.equal(w.chat.getView().state.pendingTurns, 1);
  assert.deepEqual(w.methods(), ["chat.open", "chat.follow", "chat.act"]);
});

test("nothing is asked of a chat before it is open", async () => {
  let open;
  const w = world({ "chat.open": () => new Promise(resolve => { open = resolve; }), "chat.act": () => ({ result: null, seen: 1 }) });
  w.chats.hold(w.chat);
  const showing = w.chat.show(), mode = w.chat.act({ do: "mode", value: "plan" });
  await settle();
  assert.deepEqual(w.methods(), ["chat.open"]);
  open();
  await settle();
  w.patch(1, { state: { process: "starting" } });
  await Promise.all([showing, mode]);
  assert.deepEqual(w.calls.slice(2).map(([, params]) => params.action), [{ do: "show" }, { do: "mode", value: "plan" }], "y en el orden en que se pidió");
});

test("another connection starts over from an empty chat and loads what was being watched", async () => {
  const w = world({ "chat.act": () => ({ result: null, seen: 1 }) });
  w.chats.hold(w.chat);
  await settle();
  w.patch(1, { state: { process: "ready" }, items: { length: 2, set: [[0, user("u", "Hola")], [1, said("a", "Buenas")]] } });
  await w.chat.show();
  const old = w.stream();
  w.chats.reconnect();
  await settle();
  assert.notEqual(w.stream(), old);
  assert.equal(w.chat.getView().state.items.length, 2, "mientras tanto se sigue viendo");
  w.chats.receive({ chat: "t-1", stream: old, seen: 9, items: { length: 0 } });
  w.patch(1, { state: { process: "ready" }, items: { length: 1, set: [[0, user("u", "Hola")]] } });
  await settle(); await settle();
  assert.deepEqual(w.chat.getView().state.items.map(item => item.id), ["u"]);
  assert.deepEqual(w.calls.slice(-3).map(([method, params]) => params.action?.do ?? method), ["chat.open", "chat.follow", "show"]);
});

test("a server that is gone is told in the chat, and it can be tried again", async () => {
  let working = false;
  const w = world({ "chat.open": () => { if (!working) throw new Error("No hay ningún servidor de Trex en marcha."); } });
  w.chats.hold(w.chat);
  await settle();
  assert.deepEqual([w.chat.broken, w.chat.getView().state.process, w.chat.getView().state.stderr], [true, "failed", ["No hay ningún servidor de Trex en marcha."]]);
  await assert.rejects(w.chat.act({ do: "send" }), /ningún servidor/);
  working = true;
  const again = w.chat.connect();
  await settle();
  w.patch(1, { state: { process: "ready", stderr: [] } });
  await again;
  assert.deepEqual([w.chat.broken, w.chat.getView().state.process], [false, "ready"]);
  w.chats.lost("Se cortó.");
  assert.deepEqual([w.chat.getView().state.process, w.chat.getView().state.pendingTurns], ["failed", 0]);
});

test("moving a chat inside the window does not close it; closing its tab does", async () => {
  const w = world();
  const release = w.chats.hold(w.chat);
  await settle();
  release();
  const other = w.chats.hold(w.chat);
  await new Promise(resolve => setTimeout(resolve, 5));
  assert.ok(!w.methods().includes("chat.close"));
  other(); other();
  await new Promise(resolve => setTimeout(resolve, 5));
  assert.deepEqual(w.calls.at(-1), ["chat.close", { chat: "t-1" }]);
  assert.equal(w.methods().filter(method => method === "chat.close").length, 1);
});

test("coming back shows what the phone did meanwhile", () => {
  const tab = (id, more) => ({ id, projectId: "p", kind: "claude", subtitle: id, conversationId: null, ...more });
  const tabs = [tab("t-1", { agentTeam: { id: "team" } }), tab("t-2"), tab("t-3"), { ...tab("t-4"), kind: "shell" }];
  const away = { chats: [tab("t-1", { subtitle: "Arreglar el menú", conversationId: "c", chatMode: "plan", agentTeam: { id: "team", phase: "completed" } }), tab("t-9", { subtitle: "Desde el móvil" }), tab("t-3")],
    working: ["t-9"], closed: ["t-2"], favorites: {} };
  const back = mergeAway(tabs, away, true);
  assert.deepEqual(back.tabs.map(entry => [entry.id, entry.subtitle, entry.conversationId]), [["t-1", "Arreglar el menú", "c"], ["t-3", "t-3", null], ["t-4", "t-4", null], ["t-9", "Desde el móvil", null]]);
  assert.deepEqual([back.tabs[0].chatMode, back.tabs[0].agentTeam, back.close], ["plan", { id: "team", phase: "completed" }, []], "el equipo vuelve como quedó allí");
  // Quien empieza siempre en limpio solo encuentra lo que sigue trabajando.
  assert.deepEqual(mergeAway(tabs, away, false), { tabs: [away.chats[1]], close: ["t-1", "t-3"] });
  assert.deepEqual([mergeAway(tabs, null, true).tabs.length, mergeAway(tabs, null, false).tabs.length], [4, 0]);
});

test("coming back adds the projects a chat created and keeps the list as it was otherwise", () => {
  const projects = [{ id: "a", name: "a", path: "/a" }, { id: "b", name: "b", path: "/b", favorite: true }];
  const away = { chats: [], working: [], closed: [], favorites: {}, projects: [] };
  assert.equal(projectsAfterAway(projects, away), projects);
  assert.equal(projectsAfterAway(projects, { ...away, favorites: { b: true, z: true }, projects: [projects[0]] }), projects);
  const made = { id: "c", name: "c", path: "/c" };
  assert.deepEqual(projectsAfterAway(projects, { ...away, favorites: { a: true }, projects: [made] }), [{ ...projects[0], favorite: true }, projects[1], made]);
});
