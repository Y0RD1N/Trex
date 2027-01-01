/**
 * Lo grabado en `crates/trex-engine/tests/reference` sigue siendo lo que hace el motor de TypeScript.
 * Si un cambio en `src` es intencionado: `node scripts/motor/grabar.mjs` y revisa la diferencia.
 */
import assert from "node:assert/strict";
import test from "node:test";
import { format, listCases, readCase, readDefaults } from "./motor/casos.mjs";
import { createRunner } from "./motor/guion.mjs";
import { createClock } from "./motor/reloj.mjs";

const cases = await listCases(), defaults = await readDefaults(), run = await createRunner();
/** Lo que solo pide el motor de Rust: aquí lo pedía la ventana. */
const withoutRust = ({ rust: _rust, ...step }) => step;

test("there is a reference for each assistant", () => {
  const recorded = new Set(cases.map(entry => entry.provider));
  for (const provider of ["claude", "codex", "antigravity", "trex"]) assert.ok(recorded.has(provider), `faltan los casos de ${provider}`);
});

for (const entry of cases) test(`${entry.id} matches the recorded reference`, async () => {
  const { expected, ...spec } = await readCase(entry);
  assert.equal(`${entry.provider}/${spec.name}`, entry.id, "el nombre del caso es el de su archivo");
  assert.ok(expected, "sin grabar: node scripts/motor/grabar.mjs");
  const actual = JSON.parse(JSON.stringify(await run(entry.provider, defaults[entry.provider], spec)));
  for (const [index, step] of spec.steps.entries())
    assert.deepEqual(actual[index], withoutRust(expected[index]), `paso ${index + 1}: ${JSON.stringify(step).slice(0, 160)}`);
  assert.equal(actual.length, expected.length);
});

test("each run starts from scratch", async () => {
  const entry = cases[0], { expected: _expected, ...spec } = await readCase(entry);
  assert.deepEqual(await run(entry.provider, defaults[entry.provider], spec), await run(entry.provider, defaults[entry.provider], spec));
});

test("a script that asks for something unprepared fails with its step or its command", async () => {
  const play = spec => run("claude", { ...defaults.claude, backend: {} }, { options: {}, ...spec });
  await assert.rejects(play({ steps: [{ show: true }] }), /no dice qué contestan estos comandos: message_queue_list/);
  await assert.rejects(play({ steps: [{ show: true }, { do: "volar" }] }), /Paso 2: Paso desconocido/);
  await assert.rejects(play({ steps: [{ line: { id: "${message:1}" } }] }), /Paso 1: Aún no existe \$\{message:1\}/);
});

test("timers fire at their own time and in order", async () => {
  const clock = createClock(1000), seen = [];
  const mark = name => () => { seen.push([name, clock.now()]); if (name === "b") clock.setTimeout(mark("d"), 5); };
  clock.setTimeout(mark("c"), 30);
  clock.setTimeout(mark("a"), 10);
  clock.setTimeout(mark("b"), 10);
  clock.clearTimeout(clock.setTimeout(mark("nunca"), 1));
  await clock.advance(20, async () => {});
  assert.deepEqual(seen, [["a", 1010], ["b", 1010], ["d", 1015]]);
  assert.equal(new clock.Date().getTime(), 1020);
  await clock.advance(10, async () => {});
  assert.deepEqual(seen.at(-1), ["c", 1030]);
});

test("the files are written so that a change shows line by line", () => {
  const value = { name: "x", list: [1, "dos", null], nested: { text: "a".repeat(160), empty: [], none: {} } };
  const text = format(value);
  assert.deepEqual(JSON.parse(text), value);
  assert.match(text, /\n {2}"list": \[1, "dos", null\],\n {2}"nested": \{\n {4}"text"/);
});
