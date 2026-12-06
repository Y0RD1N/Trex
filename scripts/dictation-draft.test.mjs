import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./ts-loader.mjs";

const { applyLiveDraft, editLiveDraft, startLiveDraft } = await load("dictationDraft");

const at = value => ({ start: value, end: value });
const update = (state, text, kind = "partial", segment = 0, point = state.selection) =>
  applyLiveDraft(state.text, state.live, point, { kind, segment, text });

test("replaces the hypothesis at the original selection, with stable spaces and caret", () => {
  const range = { start: 5, end: 9 };
  let draft = { text: "Pon [??] en la lista", selection: range, live: startLiveDraft(range) };
  draft = update(draft, "la");
  assert.equal(draft.text, "Pon [ la en la lista");
  draft = update(draft, "la versión.");
  assert.equal(draft.text, "Pon [ la versión. en la lista");
  draft = update(draft, "la versión.", "final");
  assert.equal(draft.text, "Pon [ la versión. en la lista");
  assert.equal(draft.live.preview, false);
  assert.equal(draft.live.segment, 1);
});

test("preserves an edited word and adds new speech when the recognizer revises its earlier words", () => {
  const initial = { text: "", selection: at(0), live: startLiveDraft(at(0)) };
  const first = update(initial, "abre kit hub");
  const corrected = "abre GitHub";
  const live = editLiveDraft(first.live, first.text, corrected);
  const next = update({text: corrected, live, selection: at(7)}, "abre GitHub y revisa");
  assert.equal(next.text, "abre GitHub y revisa");
  assert.deepEqual(next.selection, at(7));
  const final = update(next, "abre GitHub y revisa el error.", "final");
  assert.equal(final.text, "abre GitHub y revisa el error.");
  const more = update(final, "después corre las pruebas.", "final", 1, at(final.text.length));
  assert.equal(more.text, "abre GitHub y revisa el error. después corre las pruebas.");
});

test("manual deletion is not spoken again and corrections can be made repeatedly", () => {
  const start = { text: "", selection: at(0), live: startLiveDraft(at(0)) };
  const spoken = update(start, "Hola ruido");
  const edited = { text: "Hola", live: editLiveDraft(spoken.live, spoken.text, "Hola"), selection: at(4) };
  const more = update(edited, "Hola ruido abre el visor");
  assert.equal(more.text, "Hola abre el visor");
  const secondEdit = "Hola abre el panel";
  const final = update({text: secondEdit, live: editLiveDraft(more.live, more.text, secondEdit), selection: at(18)},
    "Hola ruido abre el visor y haz una prueba", "final");
  assert.equal(final.text, "Hola abre el panel y haz una prueba");
});

test("edits on both sides remain editable and a cursor away from the dictated range stays put", () => {
  const point = at(4);
  let result = update({text: "usa esto", live: startLiveDraft(point), selection: point}, "para");
  assert.equal(result.text, "usa para esto");
  const before = "primero usa para esto";
  result = update({text: before, live: editLiveDraft(result.live, result.text, before), selection: at(1)}, "para probar");
  assert.equal(result.text, "primero usa para probar esto");
  assert.deepEqual(result.selection, at(1));
  const after = result.text + " ahora";
  result = update({text: after, live: editLiveDraft(result.live, result.text, after), selection: at(after.length)}, "para verificar");
  assert.equal(result.text, "primero usa para verificar esto ahora");
  assert.deepEqual(result.selection, at(result.text.length));
});

test("an empty final restores the selected text beneath an unedited preview", () => {
  const point = { start: 0, end: 4 };
  const start = { text: "hola", selection: point, live: startLiveDraft(point) };
  assert.equal(update(start, "", "final").text, "hola");
  const preview = update(start, "quizá");
  assert.equal(update(preview, "", "final").text, "hola");
  const manual = { text: "sí", selection: at(2), live: editLiveDraft(preview.live, preview.text, "sí") };
  assert.equal(update(manual, "", "final").text, "sí");
});

test("a selection the person made inside a partial survives the next revision", () => {
  const start = { text: "", selection: at(0), live: startLiveDraft(at(0)) };
  const first = update(start, "Corrige esta");
  const selection = { start: 0, end: 7 };
  const next = update(first, "Corrige esta frase", "partial", 0, selection);
  assert.deepEqual(next.selection, selection);
  assert.equal(next.text.slice(next.selection.start, next.selection.end), "Corrige");
  const lastWord = { start: 8, end: 12 };
  const appended = update(first, "Corrige esta frase", "partial", 0, lastWord);
  assert.deepEqual(appended.selection, lastWord);
  assert.equal(appended.text.slice(lastWord.start, lastWord.end), "esta");
});

test("the next phrase continues from the dictation even if the cursor stays on a correction", () => {
  const start = { text: "", selection: at(0), live: startLiveDraft(at(0)) };
  const first = update(start, "Abre el visor");
  const corrected = "Abre el editor";
  const changed = { text: corrected, selection: at(8), live: editLiveDraft(first.live, first.text, corrected) };
  const final = update(changed, "Abre el visor de imágenes.", "final");
  assert.equal(final.text, "Abre el editor de imágenes.");
  assert.deepEqual(final.selection, at(8));
  const next = update(final, "Luego busca el informe", "partial", 1);
  assert.equal(next.text, "Abre el editor de imágenes. Luego busca el informe");
  assert.deepEqual(next.selection, at(8));
});
