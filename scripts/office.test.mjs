/** La oficina: reparto de despachos, sitio de cada dinosaurio, recorridos, tamaño y textos. */
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { bonesShown, buildOffice, lavaLevel, partnerOf, PARTNER, placeAll, ROOM_W, summarize, WIDTH } = await load("office/building");
const { capsuleAt, Traffic } = await load("office/motion");
const { fitStage, zoomOn } = await load("office/stage");
const { fitText, textWidth, writable } = await load("office/lettering");
const { chatOfSession, needOf, partnerIn, toOfficeChat } = await load("office/snapshot");
const { CoordinationHub } = await load("coordination");
const { normalizeShortcuts, SHORTCUT_ACTIONS, bindingError, DEFAULT_SHORTCUTS } = await load("shortcuts");
const atlas = JSON.parse(await readFile(new URL("../src/office/art/atlas.json", import.meta.url), "utf8"));

const projects = [{ id: "a", name: "trex" }, { id: "b", name: "nóminas" }, { id: "c", name: "mangi" }];
const chat = (id, extra = {}) => ({ id, project: "a", agent: "claude", title: id, profile: "Claude Code", mood: "idle", activity: null, need: null,
  tasks: { done: 0, total: 0 }, updatedAt: 1000, babies: [], partner: null, ...extra });
const room = (building, key) => building.rooms.find(item => item.key === key);

test("una planta por proyecto con chats y un despacho por chat", () => {
  const building = buildOffice(projects, [chat("1"), chat("2", { agent: "codex" }), chat("3", { project: "c" })], "a");
  assert.deepEqual(building.floors.map(floor => floor.sign), ["trex", "mangi", null, null]);
  assert.deepEqual(building.floors.map(floor => floor.level), [3, 2, 1, 0]);
  assert.equal(room(building, "2").kind, "codex");
  assert.equal(building.rooms.filter(item => item.kind === "free").length, 2, "cada planta con sitio ofrece un despacho libre");
  assert.equal(new Set(building.rooms.map(item => item.key)).size, building.rooms.length, "las claves no se repiten");
});

test("un proyecto con muchos chats ocupa varias plantas y solo la primera lleva su nombre", () => {
  const building = buildOffice(projects, Array.from({ length: 7 }, (_, index) => chat(`c${index}`)), "a");
  assert.deepEqual(building.floors.map(floor => floor.sign), ["trex", null, null, null, null]);
  assert.equal(building.rooms.filter(item => item.kind === "claude").length, 7);
  assert.deepEqual(new Set(building.rooms.filter(item => item.kind === "claude").map(item => item.look)), new Set([0, 1, 2]));
});

test("el proyecto activo tiene planta aunque no haya chats; los demás vacíos no", () => {
  assert.deepEqual(buildOffice(projects, [], "b").floors.map(floor => floor.sign), ["nóminas", null, null]);
  assert.equal(buildOffice(projects, [], null).floors.length, 2);
});

test("las salas no se pisan y caben en el edificio", () => {
  const building = buildOffice(projects, Array.from({ length: 5 }, (_, index) => chat(`c${index}`)), "a");
  for (const one of building.rooms) {
    assert.ok(one.x >= 0 && one.x + one.w <= WIDTH && one.y + one.h <= building.street, one.key);
    for (const other of building.rooms) if (one !== other) {
      assert.ok(one.x + one.w <= other.x || other.x + other.w <= one.x || one.y + one.h <= other.y || other.y + other.h <= one.y, `${one.key} y ${other.key}`);
    }
  }
});

test("quien trabaja está en su mesa y los últimos en hablar bajan a la cafetería", () => {
  const chats = [chat("trabaja", { mood: "work" }), chat("pide", { mood: "ask", agent: "trex" }), chat("reciente", { updatedAt: 9 }), chat("antes", { updatedAt: 8, agent: "codex" }),
    chat("viejo", { updatedAt: 1 }), chat("cerrado", { mood: "off", updatedAt: 99 }), chat("cuelga", { agent: "agy", updatedAt: 2 })];
  const building = buildOffice(projects, chats, "a"), spots = placeAll(building, chats);
  assert.equal(spots.get("trabaja").room, "trabaja");
  assert.equal(spots.get("pide").pose, "ask");
  assert.deepEqual(["reciente", "antes", "cuelga"].map(id => spots.get(id).room), ["cafe", "cafe", "cafe"]);
  assert.deepEqual([spots.get("viejo").room, spots.get("viejo").pose], ["viejo", "nap"]);
  assert.deepEqual([spots.get("cerrado").room, spots.get("cerrado").pose], ["cerrado", "nap"]);
  assert.equal(spots.size, chats.length);
});

test("un chat de dos asistentes se reúne solo mientras trabaja", () => {
  const working = [chat("pareja", { mood: "work", partner: "codex" })], resting = [chat("pareja", { partner: "codex" })];
  const building = buildOffice(projects, working, "a");
  assert.equal(placeAll(building, working).get("pareja").room, "meeting");
  assert.equal(placeAll(building, working).get(PARTNER).room, "meeting");
  assert.equal(partnerOf(working), "codex");
  assert.equal(placeAll(building, resting).has(PARTNER), false);
  assert.equal(partnerOf(resting), null);
});

test("cada dibujo que pide la vista existe en las tres luces", () => {
  for (const who of ["claude", "codex", "trex", "agy"]) {
    for (const pose of ["work", "ask", "done", "coffee", "sleep", "nap", "talk", "walk"]) assert.ok(atlas.sprites[`${who}-${pose}`], `${who}-${pose}`);
    assert.ok(atlas.sprites[`baby-${who}`] && atlas.sprites[`baby-${who}-back`], who);
  }
  const chats = Array.from({ length: 24 }, (_, index) => chat(`c${index}`, { project: ["a", "b", "c"][index % 3], agent: ["claude", "codex", "trex", "agy"][index % 4] }));
  for (const item of buildOffice(projects, chats, "a").rooms) {
    if (item.kind === "lobby" || item.kind === "garage") { assert.ok(atlas.pieces[item.kind]); continue; }
    for (const suffix of ["", "-dark"]) assert.ok(atlas.pieces[`${item.kind}${item.look || ""}${suffix}`], item.kind + item.look + suffix);
  }
  for (let bone = 1; bone <= 8; bone++) assert.ok(atlas.pieces[`bone${bone}`]);
  for (let level = 1; level <= 4; level++) assert.ok(atlas.pieces[`lava${level}`]);
});

test("el resumen pone primero lo que espera por ti", () => {
  const need = { kind: "permission", item: "p", label: "Ejecutar npm test", full: "npm test", command: true, note: null };
  assert.deepEqual(summarize([chat("Uno", { mood: "ask", need }), chat("Dos", { mood: "work" })]), { chat: "Uno", action: "ask", text: "«Uno» te necesita: Ejecutar npm test" });
  assert.equal(summarize([chat("1", { mood: "ask" }), chat("2", { mood: "ask" })]).text, "2 chats esperan tu respuesta.");
  assert.equal(summarize([chat("Uno", { mood: "work", babies: ["x"] })]).text, "«Uno» está trabajando con un subagente.");
  assert.equal(summarize([chat("Uno", { mood: "done" }), chat("Dos", { mood: "work" }), chat("Tres", { mood: "work" })]).text, "«Uno» ha terminado y 2 chats están trabajando.");
  assert.equal(summarize([chat("Uno")]).action, null);
  assert.match(summarize([]).text, /vacía/);
});

test("el esqueleto solo está entero cuando no queda nada", () => {
  assert.deepEqual(bonesShown([]), { done: 0, total: 0, bones: 8 });
  assert.equal(bonesShown([chat("1", { mood: "work", tasks: { done: 9, total: 10 } })]).bones, 7);
  assert.equal(bonesShown([chat("1", { mood: "work", tasks: { done: 4, total: 4 } })]).bones, 8);
  assert.equal(bonesShown([chat("1", { tasks: { done: 4, total: 4 } }), chat("2", { mood: "work", tasks: { done: 0, total: 4 } })]).bones, 0, "lo ya terminado en un chat en reposo no cuenta");
  assert.deepEqual([null, 0, 20, 50, 80, 95].map(lavaLevel), [0, 0, 1, 2, 3, 4]);
});

const run = (traffic, seconds) => { for (let time = 0; time < seconds; time += .07) traffic.step(.07); };

test("quien cambia de sala coge el ascensor y llega a su sitio", () => {
  const chats = [chat("1", { mood: "work" })], building = buildOffice(projects, chats, "a"), traffic = new Traffic(building);
  const desk = placeAll(building, chats).get("1"), cafe = placeAll(building, [chat("1")]).get("1");
  assert.equal(traffic.travel("1", "claude", desk, cafe), true);
  run(traffic, 3);
  assert.equal(traffic.walkers.length, 1);
  // A mitad de camino cambia de idea.
  traffic.travel("1", "claude", cafe, desk);
  let levels = new Set();
  for (let time = 0; time < 60 && traffic.walkers.length; time += .07) { traffic.step(.07); levels.add(traffic.walkers[0]?.level); }
  assert.equal(traffic.walkers.length, 0, "termina el paseo");
  assert.equal(traffic.lift.passenger, null);
});

test("el ascensor lleva a uno cada vez y nadie se queda atascado", () => {
  const chats = Array.from({ length: 5 }, (_, index) => chat(`c${index}`, { mood: "work" })), building = buildOffice(projects, chats, "a"), traffic = new Traffic(building);
  const desks = placeAll(building, chats), target = { ...desks.get("c0"), room: "cafe", level: 1, x: 278, y: 0 };
  for (const item of chats) assert.equal(traffic.travel(item.id, "codex", desks.get(item.id), target), true);
  assert.equal(traffic.travel("otro", "codex", desks.get("c0"), target), false, "con demasiada gente, aparece ya allí");
  for (let time = 0; time < 120; time += .07) {
    traffic.step(.07);
    assert.ok(traffic.walkers.filter(walker => walker.riding === "inside").length <= 1);
  }
  assert.equal(traffic.walkers.length, 0);
});

test("las crías van y vienen, y se van cuando acaba su encargo", () => {
  const chats = [chat("1", { mood: "work" })], building = buildOffice(projects, chats, "a"), traffic = new Traffic(building);
  traffic.setBabies([{ id: "k", agent: "claude", room: "1" }]);
  let loads = new Set();
  for (let time = 0; time < 90; time += .07) { traffic.step(.07); loads.add(traffic.walkers[0].loaded); }
  assert.deepEqual(loads, new Set([true, false]));
  traffic.setBabies([]);
  run(traffic, 60);
  assert.equal(traffic.walkers.length, 0);
});

test("una cápsula recorre los tubos de un despacho a otro", () => {
  const chats = [chat("1"), chat("2", { project: "b" })], building = buildOffice(projects, chats, "a"), traffic = new Traffic(building);
  assert.equal(traffic.send("m", "1", "2"), true);
  assert.equal(traffic.send("m", "1", "2"), false, "el mismo mensaje no sale dos veces");
  assert.equal(traffic.send("n", "1", "nadie"), false);
  const [capsule] = traffic.capsules, last = capsule.points.at(-1);
  for (let index = 1; index < capsule.points.length; index++) assert.ok(capsule.points[index].some((value, axis) => value === capsule.points[index - 1][axis]), "solo tramos rectos");
  assert.ok(last[0] > room(building, "2").x && last[0] < room(building, "2").x + ROOM_W && last[1] > room(building, "2").y);
  assert.deepEqual([capsuleAt(capsule).x, capsuleAt(capsule).y], capsule.points[0]);
  run(traffic, 30);
  assert.equal(traffic.capsules.length, 0);
});

test("el dibujo se amplía a medios píxeles físicos y se desplaza antes de hacerse diminuto", () => {
  for (const ratio of [1, 1.25, 1.5, 2]) for (const w of [420, 700, 1100, 1800, 3000]) for (const street of [260, 900]) {
    const { px, world, scrollX, scrollY } = fitStage({ w, h: 800 }, street, ratio);
    assert.ok(Math.abs(px * ratio * 2 - Math.round(px * ratio * 2)) < 1e-6, `${px} a ${ratio}`);
    assert.ok(px >= 1.4 && px <= 4);
    assert.ok(world.x >= 0 && world.y >= 56 && world.w * px >= w && world.h * px >= 800);
    assert.equal(scrollX, world.w * px - w >= px);
    assert.equal(scrollY, world.h * px - 800 >= px);
  }
  assert.equal(fitStage({ w: 1100, h: 800 }, 260, 1).scrollY, false);
  assert.equal(fitStage({ w: 1100, h: 800 }, 900, 1).scrollY, true);
});

test("la cámara centra la sala sin enseñar lo que hay fuera del dibujo", () => {
  const view = { w: 1200, h: 800 }, fit = fitStage(view, 260, 1);
  for (const item of buildOffice(projects, [chat("1")], "a").rooms) {
    const camera = zoomOn(item, fit, view, { left: 0, top: 0 }, { right: 340, bottom: 0 });
    assert.ok(camera.scale > 1 && camera.scale <= 2.5);
    assert.ok(camera.x <= 0 && camera.y <= 0);
    const left = (fit.world.x + item.x) * fit.px * camera.scale + camera.x, right = left + item.w * fit.px * camera.scale;
    assert.ok(left >= -1 && right <= view.w - 340 + 1, `${item.key} queda a la vista: ${left}–${right}`);
  }
});

test("los rótulos usan solo letras que existen y caben", () => {
  const { glyphs } = atlas.font;
  assert.equal(writable("  Gestión   de nóminas ", glyphs), "Gestión de nóminas");
  for (const text of ["Ünïcödé", "日本語", "a_b/c.d", "🦖 trex", "ÑANDÚ"]) for (const char of writable(text, glyphs)) assert.ok(glyphs[char], char);
  assert.equal(writable("🦖 trex", glyphs), "trex");
  const long = fitText("un-proyecto-con-un-nombre-larguísimo", glyphs, 78);
  assert.ok(long.endsWith("…") && textWidth(long, glyphs) <= 78);
  assert.equal(fitText("trex", glyphs, 78), "trex");
});

const tab = (extra = {}) => ({ id: "t", projectId: "a", kind: "claude", subtitle: "Chat", profileName: "Claude Code", exited: false, activity: "idle", createdAt: 5, oscTitle: null, ...extra });
const session = (extra = {}) => ({ id: "t", status: "idle", need: null, activity: null, updatedAt: 9, ...extra });
const from = extra => toOfficeChat({ tab: tab(), session: session(), detail: null, children: [], unseen: false, ...extra });

test("el estado sale del chat, y en modo terminal, de su pestaña", () => {
  assert.equal(from({}).mood, "idle");
  assert.equal(from({ unseen: true }).mood, "done");
  assert.equal(from({ unseen: true, session: session({ status: "working" }) }).mood, "work", "si vuelve a trabajar ya no está terminado");
  assert.equal(from({ session: session({ status: "exited" }) }).mood, "off");
  assert.equal(from({ session: null, tab: tab({ activity: "waiting" }) }).mood, "ask");
  assert.equal(from({ session: null, tab: tab({ activity: "waiting" }) }).need, null, "desde una terminal no se puede responder aquí");
  assert.deepEqual(from({ session: session({ status: "working" }), children: ["x"] }).babies, ["t:x"]);
  assert.deepEqual(from({ children: ["x"] }).babies, [], "sin trabajo no hay crías");
  assert.equal(from({ tab: tab({ kind: "antigravity" }) }).agent, "agy");
});

const pending = extra => ({ pending: { kind: "permission", item: "p", tool: "Bash", verb: "Ejecutar", target: "npm test", command: null, detail: null, description: "", added: 0, removed: 0, ...extra } });
const asks = session({ status: "needs", need: { kind: "permission", item: "p", label: "Ejecutar npm test" } });

test("solo se responde aquí a una petición que se ve entera", () => {
  assert.deepEqual(needOf(asks, pending({ command: "npm test", description: " Pasa las pruebas " })),
    { kind: "permission", item: "p", label: "Ejecutar npm test", full: "npm test", command: true, note: "Pasa las pruebas" });
  assert.equal(needOf(asks, pending({ command: `${"x".repeat(3999)}…` })).full, null, "un comando recortado");
  assert.equal(needOf(asks, pending({ detail: `${"x".repeat(1499)}…` })).full, null, "un detalle recortado");
  assert.equal(needOf(asks, pending({ verb: "Editar", target: "App.tsx", added: 3, removed: 1 })).full, "Editar App.tsx (+3 −1)");
  assert.equal(needOf(asks, null).item, null, "sin detalle");
  assert.equal(needOf(asks, pending({ item: "otra", command: "rm -rf /" })).item, null, "el detalle es de otra petición");
  assert.equal(needOf({ ...asks, need: { kind: "question", item: "q", label: "¿Cuál?" } }, null).item, null, "las preguntas se responden en el chat");
});

test("los mensajes encuentran el chat por su sesión, su cola o su equipo", () => {
  const tabs = [tab({ id: "uno" }), tab({ id: "dos", agentRoom: { id: "sala" } })];
  assert.equal(chatOfSession(tabs, "uno"), "uno");
  assert.equal(chatOfSession(tabs, "t-uno"), "uno");
  assert.equal(chatOfSession(tabs, "t-sala-planner"), "dos");
  assert.equal(chatOfSession(tabs, "otro"), null);
  const agent = provider => ({ agent: { provider } });
  assert.equal(partnerIn({ kind: "claude", agentRoom: { active: "planner", planner: agent("claude"), executor: agent("antigravity") } }), "agy");
  assert.equal(partnerIn({ kind: "claude" }), null);
});

test("la oficina ve pasar el registro sin ser una sesión", async () => {
  const board = { sessions: [], claims: [], notes: [{ id: "n", kind: "message" }] };
  const hub = new CoordinationHub(async () => board, async () => undefined, () => 0, () => undefined);
  const seen = [];
  const stop = hub.observe(value => seen.push(value));
  const leave = hub.join("p", "s", { presence: () => ({ session: "s" }), listener: () => undefined });
  await hub.refresh("p");
  await new Promise(resolve => setTimeout(resolve, 5));
  assert.ok(seen.length > 0 && seen.every(item => item === board));
  const before = seen.length;
  stop();
  await hub.refresh("p");
  assert.equal(seen.length, before, "al cerrarla deja de mirar");
  leave();
});

test("el atajo de la oficina no choca con ninguno ni quita el de nadie", () => {
  assert.equal(bindingError(DEFAULT_SHORTCUTS, "Ctrl+V"), null);
  const taken = normalizeShortcuts({ ...DEFAULT_SHORTCUTS, toggleOffice: undefined, toggleSplit: "Ctrl+Shift+O" }, "Ctrl+V");
  assert.equal(taken.toggleSplit, "Ctrl+Shift+O");
  assert.notEqual(taken.toggleOffice, "Ctrl+Shift+O");
  assert.equal(bindingError(taken, "Ctrl+V"), null);
  assert.ok(SHORTCUT_ACTIONS.some(action => action.id === "toggleOffice"));
});

test("todos los atajos se pueden cambiar en Ajustes", async () => {
  const source = await readFile(new URL("../src/components/ShortcutSettings.tsx", import.meta.url), "utf8");
  for (const { id } of SHORTCUT_ACTIONS) assert.ok(source.includes(`"${id}"`), id);
});
