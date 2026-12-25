import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { groupOf, GROUPS, SECTIONS, SECTION_NAMES, searchSettings } = await load("settingsNavigation");

test("each settings page belongs to one group and has a search result", () => {
  assert.deepEqual(SECTIONS.map(s => s.id).sort(), Object.keys(SECTION_NAMES).sort());
  for (const { id, label, group } of SECTIONS) {
    assert.equal(groupOf(id), group);
    assert.ok(searchSettings(label, true).some(item => item.page === id));
  }
  assert.deepEqual(GROUPS.filter(group => group.category === "Conexiones").map(group => group.pages),
    [["integrations"], ["browser"], ["apps"], ["remote"]]);
});

test("fast modes are distinct and search accepts accents, word order and context", () => {
  const results = searchSettings(" MODO   rapido ", true);
  assert.deepEqual(results.map(r => r.target), ["desktop-fast", "a11y-fast"]);
  assert.match(results[0].path, /Escritorio/);
  assert.match(results[1].path, /Accesibilidad/);
  assert.equal(searchSettings("rápido accesibilidad", true)[0].target, "a11y-fast");
  assert.equal(searchSettings("modo rápido", false).length, 0);
  assert.deepEqual(searchSettings("   ", true), []);
});

test("settings search covers former Integraciones, advanced fields and keyboard bindings", () => {
  for (const text of ["barras de desplazamiento", "scrollbar", "ocultar barras"]) {
    const [result] = searchSettings(text, true);
    assert.equal(result.page, "appearance");
    assert.equal(result.target, "scrollbars");
  }
  assert.equal(searchSettings("integraciones blender", true)[0].page, "apps");
  assert.equal(searchSettings("historial", true)[0].target, "history");
  assert.equal(searchSettings("terminal fuente", true)[0].target, "font");
  assert.equal(searchSettings("nueva terminal", true)[0].target, "newShellTab");
  assert.equal(searchSettings("voz dictado", true)[0].page, "audio");
  assert.equal(searchSettings("resumen", true)[0].page, "summary");
  assert.equal(searchSettings("mensajes en cola", true)[0].page, "messages");
  assert.equal(groupOf("messages"), groupOf("profiles"));
});
