import assert from "node:assert/strict";
import test from "node:test";
import { readReference, record } from "./motor/relevos.mjs";

test("lo grabado para el motor de Rust sigue siendo lo que hace src/handoff.ts", async () => {
  assert.deepEqual(JSON.parse(JSON.stringify(record())), await readReference(), "node scripts/motor/relevos.mjs");
});
