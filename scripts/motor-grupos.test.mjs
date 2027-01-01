/**
 * Lo grabado de las salas y los equipos en `crates/trex-engine/tests/reference` sigue siendo lo que hace TypeScript.
 * Si un cambio en `src` es intencionado: `node scripts/motor/grabar.mjs room/` (o `team/`), y para las reglas de las
 * salas `node scripts/motor/salas.mjs`. Revisa la diferencia.
 */
import assert from "node:assert/strict";
import test from "node:test";
import { listGroupCases, readCase, readGroupDefaults } from "./motor/casos.mjs";
import { createGroupRunner } from "./motor/grupo.mjs";
import { readRules, recordRules } from "./motor/salas.mjs";

const cases = await listGroupCases(), run = await createGroupRunner();
const plain = value => JSON.parse(JSON.stringify(value));

test("there is a reference for the rooms", () => { assert.ok(cases.some(entry => entry.kind === "room")); });

for (const entry of cases) test(`${entry.id} matches the recorded reference`, async () => {
  const { expected, ...spec } = await readCase(entry);
  assert.equal(`${entry.kind}/${spec.name}`, entry.id, "el nombre del caso es el de su archivo");
  assert.ok(expected, "sin grabar: node scripts/motor/grabar.mjs");
  const actual = plain(await run(entry.kind, await readGroupDefaults(entry.kind), spec));
  for (const [index, step] of spec.steps.entries()) assert.deepEqual(actual[index], expected[index], `paso ${index + 1}: ${JSON.stringify(step).slice(0, 160)}`);
  assert.equal(actual.length, expected.length);
});

test("the recorded room rules are what src/agentRoom.ts and src/agentWorkflow.ts do", async () => {
  const actual = plain(recordRules()), expected = await readRules();
  assert.deepEqual(Object.keys(actual), Object.keys(expected));
  for (const [name, value] of Object.entries(actual)) assert.deepEqual(value, expected[name], name);
});

test("a script that asks for something unprepared fails with its step or its command", async () => {
  const defaults = await readGroupDefaults("room");
  await assert.rejects(run("room", defaults, { steps: [{ show: true }, { do: "volar" }] }), /Paso 2: Paso desconocido/);
  await assert.rejects(run("room", defaults, { steps: [{ member: "nadie", end: "completed" }] }), /Paso 1/);
});
