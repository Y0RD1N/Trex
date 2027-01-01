import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import ts from "typescript";
import { load } from "./ts-loader.mjs";

const { GENERAL_ID, GENERAL_HINT, isGeneral, landingProject, userProjects, withGeneral, withoutGeneral } = await load("general");
const { normalizeConfig } = await load("api");
const { DEFAULT_SHORTCUTS, bindingError, normalizeShortcuts } = await load("shortcuts");
const { GENERAL_GUIDE, integrationContext, integrationInstructions } = await load("integrations");
const projects = [{ id: "a", name: "Uno", path: "/a", createdAt: 1 }, { id: "b", name: "Dos", path: "/b", createdAt: 2 }];
const ids = list => list.map(project => project.id);

test("General lives in memory only: it is added on load and never written to disk", () => {
  const loaded = withGeneral(normalizeConfig({ projects, ui: { activeProjectId: GENERAL_ID } }), "/datos/general");
  assert.deepEqual(ids(loaded.projects), ["a", "b", GENERAL_ID]);
  assert.equal(loaded.ui.activeProjectId, GENERAL_ID);
  assert.deepEqual(ids(withGeneral(loaded, "/datos/general").projects), ["a", "b", GENERAL_ID], "loading twice does not duplicate it");
  const saved = withoutGeneral(loaded);
  assert.deepEqual(saved.projects, normalizeConfig({ projects }).projects);
  assert.ok(!JSON.stringify(saved.projects).includes("/datos/general"));
  assert.deepEqual(ids(loaded.projects), ["a", "b", GENERAL_ID], "saving does not change what is on screen");
});

test("the app works without General when its folder is not available", () => {
  const config = withGeneral(normalizeConfig({ projects }), null);
  assert.deepEqual(ids(config.projects), ["a", "b"]);
  assert.equal(landingProject(config.projects, [{ projectId: GENERAL_ID }]), "a");
});

test("chats left open in General survive a restart", () => {
  const { ui } = normalizeConfig({ projects, ui: { lastTabs: [{ projectId: GENERAL_ID, kind: "claude", subtitle: "Limpiar el disco" }] } });
  assert.equal(ui.lastTabs[0].projectId, GENERAL_ID);
});

test("General is only chosen on its own when it has chats and there are no projects", () => {
  const all = withGeneral(normalizeConfig({ projects }), "/g").projects, alone = withGeneral(normalizeConfig({}), "/g").projects;
  assert.equal(landingProject(all, [{ projectId: GENERAL_ID }]), "a");
  assert.equal(landingProject(alone), null, "a first run still shows the welcome screen");
  assert.equal(landingProject(alone, [{ projectId: GENERAL_ID }]), GENERAL_ID);
  // Un proyecto añadido después queda detrás de General en la lista, y aun así va primero.
  assert.equal(landingProject([...alone, projects[0]]), "a");
  assert.deepEqual(ids(userProjects([...alone, projects[0]])), ["a"]);
  assert.equal(isGeneral(null), false);
});

test("both sides of the app agree on the reserved id", async () => {
  const rust = await readFile(new URL("../crates/trex-core/src/general.rs", import.meta.url), "utf8");
  assert.equal(/pub const ID: &str = "([^"]+)"/.exec(rust)[1], GENERAL_ID);
});

test("General is shown unless the user hides it", () => {
  assert.equal(normalizeConfig({}).settings.showGeneral, true);
  assert.equal(normalizeConfig({ settings: { showGeneral: "no" } }).settings.showGeneral, true);
  assert.equal(normalizeConfig({ settings: { showGeneral: false } }).settings.showGeneral, false);
});

test("the shortcut for a General chat never displaces one the user chose", () => {
  assert.equal(DEFAULT_SHORTCUTS.newGeneralChat, "Ctrl+Shift+N");
  const saved = { ...DEFAULT_SHORTCUTS, openProject: "Ctrl+N", toggleTheme: "Ctrl+Shift+N" };
  delete saved.newGeneralChat;
  const next = normalizeShortcuts(saved, "Ctrl+V");
  assert.equal(next.toggleTheme, "Ctrl+Shift+N");
  assert.equal(next.openProject, "Ctrl+N");
  assert.equal(next.newGeneralChat, "Ctrl+Alt+N");
  assert.equal(bindingError(next, "Ctrl+V"), null);
});

test("every agent gets the General guide only in General, and it asks before deleting", () => {
  const off = { github: false, blender: false, hyperframes: false };
  for (const provider of ["claude", "codex", "antigravity", "trex"]) {
    assert.ok(integrationInstructions(provider, integrationContext({ integrations: off, general: true })).startsWith(GENERAL_GUIDE), provider);
    assert.ok(!integrationInstructions(provider, integrationContext({ general: false })).includes(GENERAL_GUIDE), provider);
  }
  assert.match(GENERAL_GUIDE, /Before deleting[^.]*list exactly what you would touch/);
  assert.match(GENERAL_GUIDE, /Recycle Bin or Trash over permanent deletion/);
  // La carpeta de worktrees que eligió la persona sigue valiendo si desde General se toca un repositorio.
  assert.match(integrationInstructions("codex", integrationContext({ general: true, worktreeRoot: "D:/wt" })), /D:\/wt/);
  assert.ok(!GENERAL_GUIDE.includes('"'), "it travels as a command-line argument on Windows");
});

test("the welcome of a General chat does not name a project or its internal folder", async () => {
  const source = await readFile(new URL("../src/components/chat/ChatGreeting.tsx", import.meta.url), "utf8");
  const compiled = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX } }).outputText;
  const jsx = (type, props) => ({ type, props: props ?? {} }), exports = {};
  const blank = new Proxy({ __esModule: true }, { get: (target, key) => key in target ? target[key] : String(key) });
  new Function("require", "exports", compiled)(name => name === "react/jsx-runtime" ? { jsx, jsxs: jsx, Fragment: "Fragment" }
    : name === "../../general" ? { GENERAL_HINT } : blank, exports);
  const text = node => Array.isArray(node) ? node.map(text).join("") : node && typeof node === "object" ? text(node.props.children) : typeof node === "string" ? node : "";
  const base = { variant: "horizon", projectName: "General", cwd: "/datos/general", provider: "claude", activity: "idle" };
  assert.equal(text(exports.ChatGreeting({ ...base, general: true })), `¿Qué resolvemos hoy?${GENERAL_HINT}`);
  assert.equal(text(exports.ChatGreeting({ ...base, projectName: "trex", cwd: "/trex" })), "¿Qué creamos en trex?/trex");
});
