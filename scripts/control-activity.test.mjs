import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { activeControl, controlStore, projectControls } = await load("controlActivity");
const tool = (name, status = "running", output = null) => ({ kind: "tool", id: name, name, input: { text: "private" }, status, output });

test("Anclajes distingue ambos modos sin reenviar el texto escrito ni las teclas", () => {
  for (const name of ["mcp__trex_desktop__desktop_type", "desktop_type", "trex_desktop/desktop_type", "mcp_trex_desktop_desktop_type_deaf1234"])
    assert.deepEqual(activeControl([tool(name)]), { mode: "desktop", action: "Escribe", waiting: false });
  for (const name of ["mcp__trex_a11y__a11y_set_value", "mcp_trex_a11y_a11y_set_value_12345678", "trex_a11y:a11y_set_value"])
    assert.deepEqual(activeControl([tool(name)]), { mode: "window", action: "Escribe", waiting: false });
  assert.equal(activeControl([tool("desktop_screenshot")]).action, "Lee la pantalla");
  assert.equal(activeControl([tool("desktop_actions")]).mode, "desktop");
  assert.equal(activeControl([tool("mcp__other__desktop_click")]), null);
  assert.equal(activeControl([tool("desktop_status")]), null);
  const launch = { ...tool("a11y_launch"), input: { app: "C:/private/path.exe" } };
  assert.equal(activeControl([launch]).action, "Abre una aplicación");
});

test("el turno, el permiso o la herramienta siguiente delimitan la actividad", () => {
  const read = { ...tool("a11y_snapshot", "done"), a11yEvents: [{ app: "notepad.exe" }] };
  assert.equal(activeControl([read,tool("a11y_click")]).action, "Clic · notepad");
  assert.equal(activeControl([read,tool("a11y_click","error","USER_ACTIVE")]).waiting, true);
  assert.equal(activeControl([read,tool("a11y_wait")]).waiting, true);
  assert.equal(activeControl([read,tool("a11y_wait","done")]), null);
  for (const next of [tool("Read"), tool("desktop_click","error"), {kind:"user"}, {kind:"text"}])
    assert.equal(activeControl([read,next]),null);
});

test("cada agente se detiene por separado y el registro aísla los proyectos y limpia las sesiones", () => {
  const store = controlStore();
  const stopped = [];
  const row = (sessionId, project) => ({ sessionId, project, name:"Codex", stop:()=>stopped.push(sessionId) });
  const unsubscribe = store.subscribe(()=>{});
  const old = store.register(row("a", "trex"));
  const second = store.register(row("b", "trex"));
  const other = store.register(row("c", "app"));
  const first = store.register(row("a", "trex"));
  old();
  const rows = () => projectControls(store.snapshot(), "trex", "a");
  assert.deepEqual(rows().map(r=>r.sessionId), ["a","b"]);
  rows()[1].stop();
  assert.deepEqual(stopped,["b"]);
  second();
  assert.equal(rows().length,1);
  first(); other(); unsubscribe();
  assert.deepEqual(store.snapshot(),[]);
});
