/** La oficina: reparto de plantas y despachos, sitio de cada dinosaurio, recorridos, tamaño y textos. */
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { bonesShown, buildOffice, denOf, feetOf, HQ, INSIDE, lavaLevel, PARTITION, partnerId, placeAll, summarize, WIDTH } = await load("office/building");
const rooms = await load("office/rooms");
const { ADULT_CENTER, capsuleAt, pacing, route, Traffic } = await load("office/motion");
const { areaBox, fitStage, SKY_ROOM, zoomOn } = await load("office/stage");
const { DISC, hourOf, lightAt, skyAt, skyHour } = await load("office/daylight");
const { fitText, textWidth, writable } = await load("office/lettering");
const { chatOfSession, needOf, partnerIn, toOfficeChat } = await load("office/snapshot");
const { CoordinationHub } = await load("coordination");
const { normalizeShortcuts, SHORTCUT_ACTIONS, bindingError, DEFAULT_SHORTCUTS } = await load("shortcuts");
const atlas = JSON.parse(await readFile(new URL("../src/office/art/atlas.json", import.meta.url), "utf8"));

const general = { id: "g", name: "General", general: true };
const projects = [general, { id: "a", name: "trex" }, { id: "b", name: "nóminas" }, { id: "c", name: "mangi" }];
const only = (...ids) => projects.filter(project => ids.includes(project.id));
const chat = (id, extra = {}) => ({ id, project: "a", agent: "claude", title: id, profile: "Claude Code", mood: "idle", activity: null, need: null,
  tasks: { done: 0, total: 0 }, updatedAt: 1000, babies: [], partner: null, ...extra });
const room = (building, key) => building.rooms.find(item => item.key === key);

const spotsOf = (building, chats, before) => placeAll(building, chats, before).spots;
const signs = building => building.floors.map(floor => floor.sign);

test("una planta por proyecto a la vista, un despacho por chat y General en la planta baja", () => {
  const building = buildOffice(projects, [chat("1"), chat("2", { agent: "codex" }), chat("3", { project: "c" }), chat("4", { project: "g" })]);
  assert.deepEqual(signs(building), ["mangi", "nóminas", "trex", "General"], "el primer proyecto, junto al puente");
  assert.deepEqual(building.floors.map(floor => floor.level), [3, 2, 1, 0]);
  assert.deepEqual([room(building, "2").kind, room(building, "2").agent, room(building, "4").level], ["office", "codex", 0]);
  assert.equal(new Set([...building.rooms, ...building.floors].map(item => item.key)).size, building.rooms.length + building.floors.length, "las claves no se repiten");
});

test("las plantas son los proyectos de la barra lateral: los mismos, en su orden y con chats o sin ellos", () => {
  const chats = [chat("1"), chat("2", { project: "b" }), chat("3", { project: "c", mood: "work" })];
  assert.deepEqual(signs(buildOffice(only("a", "c"), chats)), ["mangi", "trex"].concat(null), "sin General, la planta baja no lleva su nombre");
  assert.deepEqual(signs(buildOffice([general, projects[3], projects[1]], chats)), ["trex", "mangi", "General"]);
  assert.deepEqual(signs(buildOffice(only("g", "b"), [])), ["nóminas", "General"], "un proyecto sin chats también tiene planta");
  assert.ok(!buildOffice(only("g", "a"), chats).rooms.some(item => item.chat === "2" || item.chat === "3" || ["b", "c"].includes(item.project)), "de los que no se ven no queda nada");
  assert.deepEqual(signs(buildOffice([general], [])), [null, "General"], "Trex nunca se queda sin plantas");
  assert.deepEqual(signs(buildOffice([], [])), [null, null]);
  const free = buildOffice(only("g", "b"), []).rooms.filter(item => item.kind === "free").map(item => item.project);
  assert.deepEqual(free.sort(), ["b", "g"], "y un despacho libre para abrir el primer chat");
});

test("con General oculto, su despacho es una sala de espera", () => {
  const ground = building => building.rooms.filter(item => item.level === 0 && item.x >= INSIDE.x + 200).map(item => [item.kind, item.project]);
  assert.deepEqual(ground(buildOffice(only("a"), [chat("1", { project: "g", mood: "work" })])), [["lounge", null], ["mail", null]]);
  assert.deepEqual(ground(buildOffice(only("g", "a"), [])), [["free", "g"], ["mail", "g"]]);
});

test("enseñar u ocultar un proyecto no toca las plantas de los demás", () => {
  const names = ["trex", "nóminas", "mangi", "skydive", "tienda-web", "api", "blog"], all = names.map(name => ({ id: name, name }));
  const chats = [chat("1", { project: "trex", mood: "work" }), chat("2", { project: "mangi" })];
  const natural = all.filter((project, index) => all.findIndex(other => rooms.styleOf(other.name) === rooms.styleOf(project.name)) === index);
  assert.ok(natural.length >= 4);
  const looks = list => new Map(buildOffice([general, ...list], chats).floors.map(floor => [floor.key, floor.style]));
  const whole = looks(natural);
  for (const hidden of natural) for (const [key, style] of looks(natural.filter(project => project !== hidden))) assert.equal(whole.get(key), style, `${key} sin ${hidden.name}`);
  // Las claves salen del proyecto: la ficha y la cámara siguen en su planta aunque se añada otra debajo.
  const low = buildOffice(only("g", "c"), chats).floors[0], high = buildOffice(projects, chats).floors[0];
  assert.deepEqual([low.key, low.level, high.key, high.level], ["floor-c", 1, "floor-c", 3]);
});

test("un chat más añade un cuartito, no una planta; solo si no caben los despiertos se levanta otra", () => {
  const many = (count, extra) => buildOffice(only("g", "a"), Array.from({ length: count }, (_, index) => chat(`c${index}`, { updatedAt: index, ...extra })));
  const offices = building => building.rooms.filter(item => item.kind === "office").map(item => item.key).sort();
  assert.deepEqual([1, 3, 12].map(count => many(count).floors.length), [2, 2, 2]);
  assert.deepEqual(offices(many(12)), ["c10", "c11", "c9"], "los que descansan dejan sitio a los cuartitos: despacho, los tres últimos");
  assert.deepEqual([5, 6, 11].map(count => many(count, { mood: "work" }).floors.length), [2, 3, 4]);
  assert.deepEqual(signs(many(6, { mood: "work" })), [null, "trex", "General"], "solo la primera lleva el nombre");
  for (const count of [5, 6, 11]) assert.equal(offices(many(count, { mood: "work" })).length, count);
});

test("General guarda dos despachos en la planta baja y sube a otra si trabajan más", () => {
  const working = count => Array.from({ length: count }, (_, index) => chat(`g${index}`, { project: "g", mood: "work" }));
  const kinds = building => building.rooms.filter(item => item.level === 0 && item.x >= INSIDE.x + 200).map(item => item.kind);
  assert.deepEqual(kinds(buildOffice(only("g", "a"), [])), ["free", "mail"]);
  assert.deepEqual(kinds(buildOffice(only("g", "a"), working(1))), ["office", "mail"]);
  assert.deepEqual(kinds(buildOffice(only("g", "a"), working(2))), ["office", "office"]);
  assert.deepEqual(kinds(buildOffice(only("g", "a"), [chat("p", { project: "g", mood: "work", partner: "codex" })])), ["meeting", "free"]);
  assert.deepEqual(signs(buildOffice(only("g", "a"), working(4))), ["General", "trex", "General"]);
});

/** Oficinas de todo tipo, siempre las mismas: la suerte sale de una semilla. */
function* offices(times) {
  let seed = 7;
  const next = top => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) % top;
  const names = ["trex", "nóminas", "mangi", "skydive", "tienda-web", "api", "blog", "docs", "facturas"];
  for (let time = 0; time < times; time++) {
    const users = names.slice(0, next(names.length + 1)).map(name => ({ id: name, name })), all = users.length && !next(5) ? users : [general, ...users];
    const chats = Array.from({ length: next(26) }, (_, index) => chat(`c${index}`, { project: all[next(all.length)].id, agent: ["claude", "codex", "trex", "agy"][next(4)], mood: ["work", "ask", "done", "idle", "idle", "idle", "off"][next(7)],
      partner: next(6) ? null : "codex", updatedAt: next(1000) }));
    yield { all, chats, building: buildOffice(all, chats) };
  }
}

test("con cualquier reparto, las plantas quedan llenas, nada se pisa y cada dibujo existe y alcanza", () => {
  for (const { all, chats, building } of offices(400)) {
    const what = JSON.stringify(chats.map(item => [item.project, item.agent, item.mood, item.partner]));
    for (const floor of building.floors) {
      const row = building.rooms.filter(item => item.level === floor.level && item.x >= floor.x && item.x < floor.x + floor.w).sort((a, b) => a.x - b.x);
      let x = floor.x;
      for (const item of row) { assert.equal(item.x, x, `${item.key} deja un hueco: ${what}`); x += item.w + PARTITION; }
      assert.equal(x - PARTITION, floor.x + floor.w, `la planta ${floor.level} no se llena: ${what}`);
      assert.ok(floor.w === (building.attic && floor === building.floors[0] ? INSIDE.attic : floor.level ? INSIDE.w : 182));
      assert.ok(atlas.pieces[`wall-${floor.style}`]);
    }
    for (const item of building.rooms) {
      assert.ok(item.x >= 0 && item.x + item.w <= WIDTH && item.y >= 0, item.key);
      if (!item.art) continue;
      for (const name of [item.art, ...["office", "meeting", "free", "nook", "servers"].includes(item.kind) ? [`${item.art}-dark`] : []]) assert.ok(atlas.pieces[name]?.[2] >= item.w && atlas.pieces[name][3] === item.h, `${name} a ${item.w}`);
    }
    const awake = chats.filter(item => ["work", "ask", "done"].includes(item.mood));
    for (const item of awake) assert.equal(room(building, item.id)?.chat, item.id, "quien está despierto tiene despacho");
    if (!chats.some(item => item.partner)) {
      const art = building.rooms.filter(item => item.kind === "office" || item.kind === "nook").map(item => item.art);
      for (const floor of building.floors) {
        const here = building.rooms.filter(item => item.level === floor.level && item.art).map(item => item.art);
        assert.equal(new Set(here).size, here.length, `cuartos repetidos en una planta: ${here}`);
      }
      assert.ok(new Set(art).size === art.length || chats.length > 12, `cuartos repetidos: ${art}`);
    }
  }
});

test("cada proyecto tiene su estilo y lo conserva", () => {
  const styles = building => Object.fromEntries(building.floors.filter(floor => floor.sign).map(floor => [floor.sign, floor.style]));
  const chats = ["a", "b", "c"].map(project => chat(project, { project }));
  assert.deepEqual(styles(buildOffice(projects, chats)), { trex: "ladrillo", "nóminas": "madera", mangi: "vineta", General: "general" });
  assert.equal(styles(buildOffice(only("c"), [chats[2]])).mangi, "vineta");
  const count = rooms.STYLES.length, many = Array.from({ length: count * 2 + 2 }, (_, index) => ({ id: `p${index}`, name: "mismo nombre" }));
  const seen = buildOffice(many, []).floors.slice(0, -1).map(floor => floor.style).reverse();
  assert.equal(new Set(seen.slice(0, count)).size, count, "mientras hay estilos, no se repite ninguno");
  assert.equal(new Set(seen.slice(count, count * 2)).size, count);
  for (let index = 1; index < seen.length; index++) assert.notEqual(seen[index], seen[index - 1], "dos plantas seguidas nunca se parecen");
});

test("cada planta sin chats enseña sus propios cuartos y su sala de recreo", () => {
  const all = rooms.STYLES.map((style, index) => { let n = 0; while (rooms.STYLES[rooms.styleOf(`p${n}`)] !== style) n++; return { id: `p${index}`, name: `p${n}` }; });
  const building = buildOffice([general, ...all, { id: "z", name: "remate" }], []);
  for (const [index, style] of rooms.STYLES.entries()) {
    const floor = building.floors.find(item => item.key === `floor-p${index}`), here = building.rooms.filter(item => item.level === floor.level && item.kind === "nook").map(item => item.art);
    assert.equal(floor.style, style);
    assert.ok(here.includes(rooms.LEISURE[style]), `${style}: ${here}`);
    assert.ok(here.every(art => art === rooms.LEISURE[style] || art === `meeting-${style}` || art in rooms.NOOKS[style]), `${style}: ${here}`);
  }
});

test("la última planta deja terraza si le sobra sitio", () => {
  const top = (count, extra) => buildOffice(only("g", "a", "c"), [chat("base"), ...Array.from({ length: count }, (_, index) => chat(`c${index}`, { project: "c", ...extra }))]);
  assert.deepEqual([1, 2, 5].map(count => top(count).attic), [true, true, true]);
  assert.equal(top(3, { mood: "work" }).attic, false);
  assert.equal(buildOffice(only("g", "a"), [chat("sola")]).attic, false, "con una sola planta, la azotea entera");
});

test("las medidas de las salas son las de los dibujos", async () => {
  const source = (await Promise.all(["offices", "nooks", "leisure"].map(name => readFile(new URL(`./office-art/${name}.py`, import.meta.url), "utf8")))).join("\n");
  assert.match(source, new RegExp(`^OFFICE, OFFICE_EXTRA, EXTRA = ${rooms.OFFICE.w}, ${rooms.OFFICE.grow}, ${rooms.NOOK_GROW}`, "m"));
  assert.match(source, new RegExp(`^FREE, FREE_EXTRA, MEETING, MAIL = ${rooms.FREE.w}, ${rooms.FREE.grow}, ${rooms.MEETING.w}, ${rooms.MAIL.w + rooms.MAIL.grow}`, "m"));
  for (const [style, nooks] of Object.entries(rooms.NOOKS)) for (const [name, width] of Object.entries(nooks)) {
    assert.match(source, new RegExp(`"${name}": \\(${name}, ${width}\\)`), `${name}, de ${style}`);
    assert.equal(atlas.pieces[name][2], width + rooms.NOOK_GROW);
  }
  assert.match(source, new RegExp(`^WIDTH = ${rooms.LEISURE_W}`, "m"));
  assert.equal(new Set(Object.values(rooms.LEISURE)).size, rooms.STYLES.length, "una sala de recreo por estilo");
  for (const name of Object.values(rooms.LEISURE)) assert.deepEqual([atlas.pieces[name]?.[2], atlas.pieces[`${name}-dark`]?.[2]], [rooms.LEISURE_W, rooms.LEISURE_W], name);
  for (const name of rooms.RACKS) assert.ok(atlas.pieces[name], name);
  for (const style of [...rooms.STYLES, "general"]) {
    assert.deepEqual([atlas.pieces[`free-${style}`][2], atlas.pieces[`meeting-${style}`][2]], [rooms.FREE.w + rooms.FREE.grow, rooms.MEETING.w]);
    for (const [who, looks] of Object.entries(rooms.LOOKS)) for (let look = 0; look < looks; look++) assert.equal(atlas.pieces[`${who}${look}-${style}`][2], rooms.OFFICE.w + rooms.OFFICE.grow);
    assert.ok(rooms.SIGNS[style]);
  }
  assert.equal(atlas.pieces.mail[2], rooms.MAIL.w + rooms.MAIL.grow);
  assert.equal(atlas.pieces.lounge[2], rooms.LOUNGE.w + rooms.LOUNGE.grow);
});

test("quien trabaja está en su despacho y quien espera, en su planta de la casa", () => {
  const chats = [chat("trabaja", { mood: "work" }), chat("pide", { mood: "ask", agent: "trex" }), chat("acaba", { mood: "done", agent: "agy" }),
    chat("reciente", { updatedAt: 9, agent: "codex" }), chat("lee", { updatedAt: 8 }), chat("corre", { updatedAt: 7, agent: "codex" }), chat("cerrado", { mood: "off", agent: "trex", updatedAt: 99 })];
  const spots = spotsOf(buildOffice(projects, chats), chats);
  assert.deepEqual(["trabaja", "pide", "acaba"].map(id => [spots.get(id).room, spots.get(id).pose]), [["trabaja", "work"], ["pide", "ask"], ["acaba", "done"]]);
  assert.deepEqual(["reciente", "lee", "corre", "cerrado"].map(id => spots.get(id).room), ["canteen", "den-claude", "den-codex", "den-trex"], "al comedor va el último en responder");
  assert.equal(spots.size, chats.length);
  const pair = [chat("uno"), chat("dos", { agent: "trex" })];
  assert.deepEqual([...spotsOf(buildOffice(projects, pair), pair).values()].map(spot => spot.room).sort(), ["den-claude", "den-trex"], "con poca gente, cada uno en su planta");
});

test("los que no caben a la vista se cuentan y nadie comparte asiento", () => {
  for (const { chats, building } of offices(200)) {
    const { spots, hidden } = placeAll(building, chats), taken = [...spots.values()].map(spot => `${spot.room} ${spot.seat} ${spot.flip}`);
    assert.equal(new Set(taken).size, taken.length);
    const shown = chats.filter(item => spots.has(item.id)).length;
    assert.equal(shown + [...hidden.values()].reduce((sum, count) => sum + count, 0), chats.length);
    for (const spot of spots.values()) assert.ok(atlas.sprites[`${spot.agent}-${spot.pose}`], `${spot.agent}-${spot.pose}`);
    // Volver a repartir sin que haya cambiado nada no mueve a nadie.
    assert.deepEqual(placeAll(building, chats, spots).spots, spots);
  }
});

test("quien sigue en la misma sala conserva su asiento", () => {
  const first = [chat("a1", { updatedAt: 5 })], building = buildOffice(projects, first), before = spotsOf(building, first);
  const chats = [chat("a2", { updatedAt: 9 }), ...first], after = spotsOf(buildOffice(projects, chats), chats, before);
  assert.deepEqual([after.get("a1").seat, after.get("a2").seat], [0, 1]);
  assert.deepEqual([...spotsOf(building, chats).entries()].map(([id, spot]) => [id, spot.seat]).sort(), [["a1", 1], ["a2", 0]], "sin memoria, el más reciente elige primero");
});

test("un chat de dos asistentes tiene sala de reuniones y el segundo solo está mientras hay trabajo", () => {
  const working = [chat("pareja", { mood: "work", partner: "codex" })], resting = [chat("pareja", { partner: "codex" })];
  const building = buildOffice(projects, working), spots = spotsOf(building, working);
  assert.equal(room(building, "pareja").kind, "meeting");
  assert.deepEqual([spots.get("pareja").room, spots.get(partnerId("pareja")).room, spots.get(partnerId("pareja")).agent], ["pareja", "pareja", "codex"]);
  assert.deepEqual([...spotsOf(buildOffice(projects, resting), resting).keys()], ["pareja"]);
});

test("cada dibujo que pide la vista existe", () => {
  for (const who of ["claude", "codex", "trex", "agy"]) {
    for (const pose of ["work", "ask", "done", "coffee", "sleep", "talk", "walk"]) assert.ok(atlas.sprites[`${who}-${pose}`], `${who}-${pose}`);
    assert.ok(atlas.sprites[`baby-${who}`] && atlas.sprites[`baby-${who}-back`], who);
    if (who !== "agy") assert.ok(atlas.sprites[`screen-${who}`]);
  }
  for (const name of ["screen-ask", "screen-done", "screen-term", "desk-on", "desk-off", "fire", "embers", "leds", "steam", "beacon", "plan", "talk-left", "talk-right", "capsule", "cabin"]) assert.ok(atlas.sprites[name], name);
  for (const name of ["house", "cave", "bridge", "basement", "roof", "garden", "terrace", "shaft", "shaft-low", "slab", "facade", "exit", "porch", "tunnel", "lobby", "mail", "van", "volcano", "hills", "city", "ground", "disc", "halo", "lamp", "bench"]) assert.ok(atlas.pieces[name], name);
  for (let bone = 1; bone <= 8; bone++) assert.ok(atlas.pieces[`bone${bone}`]);
  for (let level = 1; level <= 4; level++) assert.ok(atlas.pieces[`lava${level}`]);
});

test("la luz sigue la hora local del equipo", () => {
  assert.equal(hourOf(new Date(2026, 11, 26, 18, 30)), 18.5);
  const lights = Array.from({ length: 24 }, (_, hour) => lightAt(hour));
  assert.deepEqual(lights, [...Array(6).fill("night"), ...Array(4).fill("morning"), ...Array(7).fill("day"), ...Array(3).fill("evening"), ...Array(4).fill("night")]);
  assert.deepEqual([5.99, 9.99, 16.99, 19.99].map(lightAt), ["night", "morning", "day", "evening"]);
});

test("una luz elegida a mano enseña su propio cielo, y el del reloj si coincide", () => {
  for (const light of ["morning", "day", "evening", "night"]) {
    assert.equal(lightAt(skyHour(light, 3)), light);
    assert.equal(lightAt(skyHour(light, 13)), light);
  }
  assert.equal(skyHour("night", 3), 3);
  assert.equal(skyHour("day", 16.5), 16.5);
});

test("el sol y la luna cruzan el cielo sin salirse ni esconderse tras el edificio", () => {
  for (const view of [{ w: 1440, h: 816 }, { w: 1920, h: 1040 }, { w: 900, h: 700 }, { w: 560, h: 760 }, { w: 380, h: 700 }]) for (const street of [288, 320, 690]) {
    const { world } = fitStage(view, street, 1), place = hour => skyAt(hour, world, street).disc;
    for (let hour = 0; hour < 24; hour += .25) {
      const { x, y } = place(hour), where = `${view.w}x${view.h}, calle ${street}, ${hour} h`;
      assert.ok(x >= 0 && x + DISC <= world.w && y >= 0 && y < world.y + street, where);
      if (x + DISC > world.x + 1 && x < world.x + WIDTH - 1) assert.ok(y + DISC / 2 < world.y, `tapado: ${where}`);
    }
    for (const [from, to] of [[6, 19.75], [20, 29.75]]) for (let hour = from; hour < to; hour += .25) assert.ok(place((hour + .25) % 24).x >= place(hour % 24).x, "siempre hacia la derecha");
  }
  const { world } = fitStage({ w: 1900, h: 816 }, 318, 1), sun = hour => skyAt(hour, world, 318).disc;
  assert.ok(sun(6).x < world.x && sun(6).y > sun(9).y && sun(12).y < sun(9).y && sun(19.5).x > world.x + WIDTH && sun(19.5).y > sun(17).y);
});

test("las estrellas salen al anochecer y la ciudad se apaga de madrugada", () => {
  const { world } = fitStage({ w: 1440, h: 816 }, 318, 1), sky = hour => skyAt(hour, world, 318);
  assert.deepEqual([6, 8, 12, 18.5].map(hour => [sky(hour).stars, sky(hour).asleep]), Array(4).fill([0, 0]));
  assert.ok(sky(19.5).stars > 0 && sky(19.5).stars < sky(20.5).stars);
  assert.deepEqual([23, 0, 3].map(hour => sky(hour).stars), [1, 1, 1]);
  assert.equal(sky(21).asleep, 0);
  assert.equal(sky(3).asleep, 1);
  assert.ok(sky(0).asleep > 0 && sky(0).asleep < 1 && sky(5.5).asleep < 1);
});

test("los dibujos traen las cuatro luces, con el sol del tamaño que espera el cielo", async () => {
  const lights = ["morning", "day", "evening", "night"];
  assert.deepEqual(Object.keys(atlas.skies), lights);
  assert.deepEqual(Object.keys(atlas.deep), lights);
  for (const light of lights) assert.equal((await readFile(new URL(`../src/office/art/${light}.webp`, import.meta.url))).toString("latin1", 8, 12), "WEBP");
  assert.deepEqual(atlas.pieces.disc.slice(2, 4), [DISC, DISC]);
  const [, , w, h] = atlas.pieces.city;
  assert.ok(atlas.sleepy.length > 300 && atlas.sleepy.every(([x, y]) => x >= 0 && x + 2 <= w && y >= 0 && y + 2 <= h));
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

/** Lleva a todos a su sitio y devuelve por dónde ha pasado uno. */
const follow = (traffic, id, limit = 90) => {
  const path = [];
  for (let time = 0; time < limit && traffic.walkers.some(walker => walker.id === id); time += .07) {
    const { x, level, feet } = traffic.walkers.find(walker => walker.id === id);
    path.push({ x, level, feet });
    traffic.step(.07);
  }
  return path;
};

test("de casa al despacho se cruza el puente, y desde la cueva, la galería", () => {
  const kinds = legs => legs.map(leg => leg.to === "x" ? Math.round(leg.x) : `${leg.to} ${leg.level}`);
  assert.deepEqual(kinds(route({ x: 60, level: 2 }, { x: 400, level: 3 })), [179, "climb 1", 254, "lift 3", 400], "baja por la barra");
  assert.deepEqual(kinds(route({ x: 60, level: 0 }, { x: 400, level: 1 })), [171, "climb 1", 400], "sube por la escalera");
  assert.deepEqual(kinds(route({ x: 60, level: -1 }, { x: 400, level: 0 })), [254, "lift 0", 400]);
  assert.deepEqual(kinds(route({ x: 400, level: 2 }, { x: 60, level: -1 })), [254, "lift -1", 60]);
  assert.deepEqual(kinds(route({ x: 400, level: 2 }, { x: 600, level: 2 })), [600]);
});

test("quien recibe trabajo llega andando a su despacho y puede cambiar de idea", () => {
  const working = [chat("1", { mood: "work", project: "b" }), chat("2")], resting = [chat("1", { project: "b" }), chat("2")];
  const building = buildOffice(projects, working), traffic = new Traffic(building);
  const desk = spotsOf(building, working).get("1"), den = spotsOf(building, resting).get("1");
  assert.equal(traffic.travel("1", den, desk), true);
  const path = follow(traffic, "1");
  assert.ok(path.some(({ x, level }) => x > 190 && x < 234 && level === 1), "pasa por el puente");
  assert.ok(Math.abs(path.at(-1).x - desk.x - ADULT_CENTER) < 4 && path.at(-1).level === 2, "llega a su mesa");
  assert.equal(traffic.lift.passenger, null);
  traffic.travel("1", desk, den);
  run(traffic, 3);
  traffic.travel("1", den, desk);
  assert.equal(follow(traffic, "1").at(-1).level, 2, "a mitad de camino da la vuelta");
  assert.equal(traffic.walkers.length, 0);
});

test("se anda por el suelo: los pies siempre están en una planta, la escalera o el ascensor", () => {
  const chats = [chat("1", { mood: "work", project: "c" }), chat("2", { project: "b" })], building = buildOffice(projects, chats), traffic = new Traffic(building);
  const spots = spotsOf(building, chats);
  traffic.travel("1", { ...spots.get("2"), x: 60, level: 3, room: denOf("agy") }, spots.get("1"));
  for (const { x, level, feet } of follow(traffic, "1")) if (feet !== feetOf(level, building.street)) assert.ok(x > 165 && x < 185 || Math.abs(x - 254) < 1, `flota en x ${x}`);
});

test("el ascensor lleva a uno cada vez y nadie se queda atascado", () => {
  const chats = Array.from({ length: 9 }, (_, index) => chat(`c${index}`, { mood: "work", project: "b" })), building = buildOffice(projects, chats), traffic = new Traffic(building);
  const desks = spotsOf(building, chats), target = { ...desks.get("c0"), agent: "codex", room: denOf("codex"), level: 2, x: 20 };
  for (const item of chats.slice(0, 8)) assert.equal(traffic.travel(item.id, desks.get(item.id), target), true);
  assert.equal(traffic.travel("c8", desks.get("c8"), target), false, "con demasiada gente, aparece ya allí");
  for (let time = 0; time < 150; time += .07) {
    traffic.step(.07);
    assert.ok(traffic.walkers.filter(walker => walker.riding === "inside").length <= 1);
  }
  assert.equal(traffic.walkers.length, 0);
});

test("levantar una planta no borra a quien va de camino, salvo que su planta sea ya otra", () => {
  const before = [chat("1", { mood: "work" })], after = [chat("1", { mood: "work" }), ...["b", "c"].flatMap(project => [chat(project, { project })])];
  const small = buildOffice(only("g", "a"), before), tall = buildOffice(projects, after), traffic = new Traffic(small);
  const den = { ...spotsOf(small, [chat("1")]).get("1") }, desk = spotsOf(small, before).get("1");
  traffic.travel("1", den, desk);
  run(traffic, 1);
  traffic.rebuild(tall);
  assert.equal(traffic.walkers.length, 1);
  assert.equal(traffic.walkers[0].feet, feetOf(traffic.walkers[0].level, tall.street));
  const other = new Traffic(tall), spots = spotsOf(tall, after);
  other.travel("x", { ...desk, level: 2, x: 500 }, { ...desk, level: 2, x: 300 });
  other.rebuild(buildOffice(only("g", "a", "c"), after));
  assert.equal(other.walkers.length, 0);
  assert.ok(spots.has("1"));
  other.travel("ido", desk, den);
  other.keep(new Map());
  assert.equal(other.walkers.length, 0, "si su chat se cierra, desaparece");
});

test("las crías van y vienen, y se van cuando acaba su encargo", () => {
  const chats = [chat("1", { mood: "work" })], building = buildOffice(projects, chats), traffic = new Traffic(building);
  traffic.setBabies([{ id: "k", agent: "claude", room: "1" }]);
  const loads = new Set(), levels = new Set();
  for (let time = 0; time < 200; time += .07) { traffic.step(.07); loads.add(traffic.walkers[0].loaded); levels.add(traffic.walkers[0].level); }
  assert.deepEqual(loads, new Set([true, false]));
  assert.deepEqual([...levels].sort(), [-1, 0, 1], "pasan por el sótano y el vestíbulo");
  traffic.setBabies([]);
  run(traffic, 60);
  assert.equal(traffic.walkers.length, 0);
});

test("la furgoneta espera junto a la puerta y se va por el túnel al subir los cambios", () => {
  const building = buildOffice(projects, [chat("1")]), traffic = new Traffic(building), garage = room(building, "garage"), [, , w, h, dx, dy] = atlas.pieces.van;
  assert.equal(garage.x + garage.w, INSIDE.x + INSIDE.w, "el garaje llega al muro de la calle");
  assert.ok(dx > 0 && dx + w <= garage.w && dy + h <= garage.h, "cabe aparcada");
  assert.equal(atlas.pieces.basement[2] + atlas.pieces.basement[4], WIDTH, "el sótano no asoma por fuera del edificio");
  assert.equal(atlas.pieces.tunnel[2] % 10, 0, "las franjas cuadran al repetirse");
  traffic.park(null, false);
  assert.equal(traffic.van.away, null, "todavía no se sabe");
  traffic.park(true, false);
  assert.equal(traffic.van.away, 0, "al abrir la vista ya está aparcada");
  traffic.park(false, false);
  let last = 0;
  for (let time = 0; time < 15 && traffic.van.away !== null; time += .07) { assert.ok(traffic.van.away >= last); last = traffic.van.away; traffic.step(.07); }
  assert.ok(last > WIDTH - garage.x && traffic.van.away === null, "sale del dibujo");
  traffic.park(true, false);
  assert.ok(traffic.van.away > WIDTH - garage.x, "vuelve por donde se fue");
  run(traffic, 12);
  assert.equal(traffic.van.away, 0);
});

test("una cápsula va de un despacho a otro, y al correo si el chat no tiene", () => {
  const chats = [chat("1"), chat("2", { project: "b" })], building = buildOffice(projects, chats), traffic = new Traffic(building);
  assert.equal(traffic.send("m", "1", "2"), true);
  assert.equal(traffic.send("m", "1", "2"), false, "el mismo mensaje no sale dos veces");
  const [capsule] = traffic.capsules, last = capsule.points.at(-1), target = room(building, "2");
  for (let index = 1; index < capsule.points.length; index++) assert.ok(capsule.points[index].some((value, axis) => value === capsule.points[index - 1][axis]), "solo tramos rectos");
  assert.ok(last[0] > target.x && last[0] < target.x + target.w && last[1] > target.y);
  assert.deepEqual([capsuleAt(capsule).x, capsuleAt(capsule).y], capsule.points[0]);
  assert.equal(traffic.send("n", "1", "en casa"), true);
  assert.ok(traffic.capsules[1].points.at(-1)[1] > building.street - 64, "acaba en el correo de la planta baja");
  assert.equal(traffic.send("o", "nadie", "tampoco"), false);
  run(traffic, 30);
  assert.equal(traffic.capsules.length, 0);
});

test("quien corre en el gimnasio va y vuelve sin dar saltos", () => {
  const spot = { agent: "codex", x: 0, y: 0, flip: false, pose: "walk", room: "den-codex", level: 2, seat: 0, lap: 42 };
  const center = time => { const at = pacing(spot, time); return at.x + (at.flip ? 60 - ADULT_CENTER : ADULT_CENTER); };
  for (let time = 0; time < 12; time += .07) assert.ok(Math.abs(center(time + .07) - center(time)) < 3);
  assert.equal(pacing(spot, null), spot, "con movimiento reducido, quieto");
});

test("el dibujo se amplía a pasos nítidos y se desplaza antes de hacerse diminuto", () => {
  for (const ratio of [1, 1.25, 1.5, 2]) for (const w of [420, 700, 1100, 1800, 3000]) for (const street of [288, 900]) for (const area of ["all", "home", "hq"]) {
    const { px, world, scrollX, scrollY } = fitStage({ w, h: 800 }, street, ratio, area), steps = px * ratio * (px * ratio < 2 ? 4 : 2);
    assert.ok(Math.abs(steps - Math.round(steps)) < 1e-6, `${px} a ${ratio}`);
    assert.ok(px >= 1.4 && px <= 4);
    assert.ok(world.x >= 0 && world.y >= SKY_ROOM && world.w * px >= w - 1e-6 && world.h * px >= 800 - 1e-6, `${w} a ${ratio}, calle ${street}, ${area}`);
    assert.equal(scrollX, world.w * px - w >= px);
    assert.equal(scrollY, world.h * px - 800 >= px);
  }
  assert.deepEqual([1520, 1180].map(w => fitStage({ w, h: 850 }, 288, 1)).map(({ scrollX, scrollY }) => [scrollX, scrollY]), [[false, false], [false, false]]);
  assert.equal(fitStage({ w: 1100, h: 800 }, 900, 1).scrollY, true);
});

test("la vista de un edificio lo acerca y lo enseña a lo ancho", () => {
  for (const w of [420, 1180, 1520, 1900]) for (const area of ["home", "hq"]) {
    const view = { w, h: 800 }, whole = fitStage(view, 288, 1), near = fitStage(view, 288, 1, area), box = areaBox(area, 288, 100);
    assert.ok(near.px >= whole.px, `${area} a ${w}`);
    if (w >= 1180) assert.ok(near.px > whole.px && box.w * near.px <= w, `${area} a ${w}`);
  }
  const home = areaBox("home", 288, 100), hq = areaBox("hq", 288, 100);
  assert.ok(home.x + home.w <= HQ.x && hq.x + hq.w >= WIDTH && hq.y < 100);
});

test("la cámara centra la sala o la planta sin enseñar lo que hay fuera del dibujo", () => {
  const view = { w: 1200, h: 800 }, building = buildOffice(projects, [chat("1")]), fit = fitStage(view, building.street, 1);
  for (const item of [...building.rooms, ...building.floors]) {
    const camera = zoomOn(item, fit, view, { left: 0, top: 0 }, { top: 56, right: 340, bottom: 0 });
    assert.ok(camera.scale >= 1 && camera.scale <= 3);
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
