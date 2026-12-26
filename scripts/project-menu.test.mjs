import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import ts from "typescript";
import { load } from "./ts-loader.mjs";

const helpers = Object.fromEntries(await Promise.all(["api", "general", "shortcuts", "sidebarGroups", "sessionTitle", "agentActivity"].map(async name => [`../${name}`, await load(name)])));
const compiled = Object.fromEntries(await Promise.all(Object.entries({
  Sidebar: "components/Sidebar.tsx", ProjectItem: "components/ProjectItem.tsx", GeneralItem: "components/GeneralItem.tsx",
  useSidebarReorder: "hooks/useSidebarReorder.ts",
}).map(async ([name, path]) => {
  const source = await readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
  return [name, new Function("require", "exports", "window", "document", ts.transpileModule(source, { compilerOptions: {
    target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX,
  } }).outputText)];
})));
const noop = () => {}, jsx = (type, props) => ({ type, props: props ?? {} });
let active;
const react = Object.fromEntries(["useState", "useRef", "useEffect", "useId"].map(name => [name, (...args) => active[name](...args)]));
function host() {
  const slots = [], effects = []; let cursor = 0, dirty = false;
  const hooks = {
    useState(initial) { const slot = slots[cursor++] ??= { value: typeof initial === "function" ? initial() : initial };
      return [slot.value, next => { const value = typeof next === "function" ? next(slot.value) : next; if (!Object.is(value, slot.value)) { slot.value = value; dirty = true; } }]; },
    useRef(initial) { return slots[cursor++] ??= { current: initial }; },
    useEffect(effect, deps) { const i = cursor++; if (!slots[i] || !deps?.every((value, at) => Object.is(value, slots[i].deps?.[at]))) effects.push(() => { slots[i]?.cleanup?.(); slots[i] = { deps, cleanup: effect() }; }); },
    useId() { return hooks.useRef(`project-id-${cursor}`).current; },
    render(component, props) { let tree; for (let i = 0; i < 15; i++) { dirty = false; cursor = 0; active = hooks; tree = component(props); for (const effect of effects.splice(0)) effect(); if (!dirty) return tree; } throw Error("React fixture did not settle"); },
  };
  return hooks;
}
function* elements(node) {
  if (Array.isArray(node)) { for (const child of node) yield* elements(child); }
  else if (node && typeof node === "object" && node.props) { yield node; yield* elements(node.props.children); }
}
const find = (tree, predicate) => { const matches = [...elements(tree)].filter(predicate); assert.equal(matches.length, 1); return matches[0]; };
const label = node => Array.isArray(node.props.children) ? node.props.children.filter(child => typeof child === "string").join("") : node.props.children;

function harness({ peek = false, profiles = [], general = null, tabs = [], search = "" } = {}) {
  const actions = [], icons = new Proxy({}, { get: (_, key) => String(key) }); let hides = 0;
  const modules = { ...helpers, react, "react/jsx-runtime": { jsx, jsxs: jsx }, "./Icons": icons,
    "./NativeSubagents": { SubagentBranch: "SubagentBranch" },
    "./AgentIcon": { __esModule: true, default: "AgentIcon" }, "./SessionItem": { __esModule: true, default: "SessionItem" },
    "./BrandMark": { __esModule: true, default: "BrandMark" }, "./ProjectCore": { __esModule: true, default: "ProjectCore" },
    "./DropdownMenu": { __esModule: true, default: "DropdownMenu" }, "./ProfileMenuItems": { __esModule: true, default: "ProfileMenuItems" },
    "./ProjectFilter": { __esModule: true, default: "ProjectFilter" },
    "../projectIcons": { useProjectIcon: () => null },
    "../hooks/usePresence": { usePresence: value => ({ value, entering: false, leaving: value === null }) },
    "../hooks/useHoverReveal": { useHoverReveal: () => ({ ref: { current: null }, revealed: peek, handlers: {}, hide: () => hides++ }) } };
  const envWindow = { addEventListener: noop, removeEventListener: noop }, envDocument = { body: { classList: { add: noop, remove: noop } } };
  const loadModule = name => { const exports = {}; compiled[name](specifier => { assert.ok(modules[specifier], `Unexpected dependency ${specifier}`); return modules[specifier]; }, exports, envWindow, envDocument); return exports; };
  modules["../hooks/useSidebarReorder"] = loadModule("useSidebarReorder");
  const ProjectItem = loadModule("ProjectItem").default; modules["./ProjectItem"] = { __esModule: true, default: ProjectItem };
  const GeneralItem = loadModule("GeneralItem").default; modules["./GeneralItem"] = { __esModule: true, default: GeneralItem };
  const Sidebar = loadModule("Sidebar").default, parent = host(), child = host();
  const props = { projects: [{ id: "target", name: "Other project", path: "D:/other" }, { id: "active", name: "Current project", path: "D:/current" }],
    general, defaultProfileId: "claude", onHideGeneral: () => actions.push(["hide-general"]),
    allProjects: [], projectFilter: { mode: "all", projectIds: [] }, onProjectFilterChange: noop,
    profiles, activeProjectId: "active", activeTabId: null, tabs, sidebarWidth: 260, sidebarCollapsed: peek,
    claudeInfo: { found: true }, search, shortcuts: helpers["../shortcuts"].DEFAULT_SHORTCUTS, themeMode: "light", searchInputRef: { current: null }, updates: [],
    onNewShell: projectId => actions.push(["terminal", projectId]), onWorkflow: projectId => actions.push(["workflow", projectId]),
    onRecover: projectId => actions.push(["recover", projectId]),
    onQuickOpen: (projectId, profileId) => actions.push(["profile", projectId, profileId]), onSelect: projectId => actions.push(["select", projectId]),
    onSearchChange: noop, onAdd: noop, onSelectSession: noop, onCloseSession: noop, onRenameSession: noop, onRename: noop, onToggleFavorite: noop,
    onReorder: move => actions.push(["reorder", move]),
    onDelete: noop, onReveal: projectId => actions.push(["reveal", projectId]), onCopyPath: noop, onOpenSettings: noop, onOpenUsage: noop, onToggleTheme: noop, onToggleSidebar: noop, onResize: noop, onUpdateCli: noop, onDismissUpdate: noop };
  const target = () => find(parent.render(Sidebar, props), node => node.type === ProjectItem && node.props.project.id === "target");
  let tree;
  const render = () => tree = child.render(ProjectItem, target().props);
  render();
  const open = () => { find(tree, node => node.props["aria-label"] === "Opciones de Other project").props.onClick({ currentTarget: {}, stopPropagation: noop }); render(); };
  return { actions, props, target, GeneralItem, host, render, open, sidebar: () => parent.render(Sidebar, props), get tree() { return tree; }, get hides() { return hides; },
    choose(text) { find(tree, node => node.props.role === "menuitem" && label(node) === text).props.onClick(); render(); },
    get menu() { return find(tree, node => node.type === "DropdownMenu"); } };
}

test("the tree's plus button creates a session in its own project without project management actions", () => {
  const h = harness({ profiles: [{ id: "codex", name: "Codex", provider: "codex", command: "codex" }] });
  find(h.tree, node => node.props["aria-label"] === "Nueva sesión en Other project")
    .props.onClick({ currentTarget: {}, stopPropagation: noop });
  h.render();
  assert.ok(h.menu.props.anchor);
  assert.equal(h.menu.props.label, "Nueva sesión en Other project");
  const actions = [...elements(h.tree)].filter(node => node.props.role === "menuitem").map(label);
  assert.ok(actions.includes("Nueva terminal"));
  assert.ok(!actions.some(text => /Eliminar|Renombrar/.test(text)));
  find(h.tree, node => node.type === "ProfileMenuItems").props.onOpen("codex");
  h.render();
  assert.deepEqual(h.actions, [["profile", "target", "codex"]]);
  assert.equal(h.menu.props.anchor, null);
  assert.ok(h.target().props.expanded);
});

test("terminal from an inactive project's menu targets that project and expands its sessions", () => {
  const h = harness(); h.open(); h.choose("Nueva terminal");
  assert.deepEqual(h.actions, [["terminal", "target"]]);
  assert.equal(h.target().props.expanded, true); assert.equal(h.menu.props.anchor, null);
  assert.equal(h.props.activeProjectId, "active");
});

test("workflow from an inactive project's menu keeps its identity and closes the floating sidebar", () => {
  const h = harness({ peek: true }); h.open(); h.choose("Configurar flujo de agentes…");
  assert.deepEqual(h.actions, [["workflow", "target"]]); assert.equal(h.menu.props.anchor, null); assert.equal(h.hides, 1);
});

test("previous chats open for the project whose menu was used, even if it is not the active one", () => {
  const h = harness({ peek: true }); h.open(); h.choose("Recuperar chat anterior…");
  assert.deepEqual(h.actions, [["recover", "target"]]); assert.equal(h.menu.props.anchor, null); assert.equal(h.hides, 1);
  assert.equal(h.props.activeProjectId, "active");
});

test("new project actions coexist with profile shortcuts, including a project with no open tabs", () => {
  const h = harness({ profiles: [{ id: "claude", name: "Claude", provider: "claude", command: "claude" }] }); h.open();
  for (const text of ["Configurar flujo de agentes…", "Nueva terminal"]) assert.ok([...elements(h.tree)].some(node => node.props.role === "menuitem" && label(node) === text));
  find(h.tree, node => node.type === "ProfileMenuItems").props.onOpen("claude"); h.render();
  assert.deepEqual(h.actions, [["profile", "target", "claude"]]); assert.equal(h.menu.props.anchor, null);
});

test("dragging a project from its label marks the insertion and moves the entire group", () => {
  const h = harness();
  const source = find(h.tree, node => node.props["aria-label"] === "Other project");
  assert.equal(source.props.draggable, true);
  const data = new Map();
  const dataTransfer = {
    setData(type, text) { data.set(type, text); },
    getData: type => data.get(type),
    get types() { return [...data.keys()]; },
  };
  source.props.onDragStart({ dataTransfer });
  const groupOf = id => find(h.sidebar(), node => node.props.className === "project-group"
    && node.props.children[0]?.props.project.id === id);
  assert.equal(groupOf("target").props["data-reorder-source"], true);
  const event = { dataTransfer, clientY: 32, preventDefault: noop, stopPropagation: noop,
    currentTarget: { firstElementChild: { getBoundingClientRect: () => ({ top: 0, height: 40 }) } } };
  groupOf("active").props.onDragOver(event);
  assert.equal(groupOf("active").props["data-reorder-insert"], "after");
  groupOf("active").props.onDrop(event);
  assert.deepEqual(h.actions, [["reorder", { kind: "project", sourceId: "target", targetId: "active", placement: "after" }]]);
  assert.equal(groupOf("active").props["data-reorder-insert"], undefined);
});

const general = { id: "trex-general", name: "General", path: "D:/trex/general", createdAt: 0 };
const generalTab = { id: "t-1", projectId: "trex-general", kind: "claude", subtitle: "Limpiar el disco", activity: "idle" };
function generalRow(options) {
  const h = harness({ general, ...options }), row = h.host();
  const props = () => find(h.sidebar(), node => node.type === h.GeneralItem).props;
  let tree;
  const render = () => tree = row.render(h.GeneralItem, props());
  const press = name => { find(tree, node => node.props["aria-label"] === name).props.onClick({ currentTarget: {}, stopPropagation: noop }); render(); };
  const entries = () => [...elements(tree)].filter(node => node.props.role === "menuitem").map(label);
  const choose = text => { find(tree, node => node.props.role === "menuitem" && label(node) === text).props.onClick(); render(); };
  render();
  return { h, props, press, entries, choose, render, get tree() { return tree; } };
}

test("General offers its own chats and never the actions of a project", () => {
  const row = generalRow();
  row.press("Nuevo chat en General");
  assert.deepEqual(row.entries(), ["Nueva terminal", "Recuperar chat anterior…"]);
  const profiles = find(row.tree, node => node.type === "ProfileMenuItems").props;
  assert.equal(profiles.defaultProfileId, "claude");
  assert.equal(profiles.defaultShortcut, "Ctrl+Shift+N");
  profiles.onOpen("codex"); row.render();
  row.press("Opciones de General");
  assert.deepEqual(row.entries(), ["Nueva terminal", "Recuperar chat anterior…", "Abrir carpeta de General", "Ocultar de la barra lateral"]);
  row.choose("Abrir carpeta de General");
  row.press("Opciones de General"); row.choose("Ocultar de la barra lateral");
  row.press("Opciones de General"); row.choose("Nueva terminal");
  assert.deepEqual(row.h.actions, [["profile", "trex-general", "codex"], ["reveal", "trex-general"], ["hide-general"], ["terminal", "trex-general"]]);
  assert.equal(row.props().expanded, true, "a new chat shows its branch");
});

test("the project filter and the search leave General in its place", () => {
  const shown = options => [...elements(harness({ general, tabs: [generalTab], ...options }).sidebar())].some(node => node.props.className === "sidebar-general");
  assert.equal(shown({}), true);
  assert.equal(shown({ search: "disco" }), true, "one of its chats matches");
  assert.equal(shown({ search: "gene" }), true);
  assert.equal(shown({ search: "D:/trex" }), false, "its internal folder is not something people search for");
  assert.equal(shown({ general: null }), false, "hidden from Settings");
  const h = harness({ general, tabs: [generalTab] });
  assert.ok(![...elements(h.sidebar())].some(node => node.props.project?.id === "trex-general" && node.type !== h.GeneralItem), "never listed as a project");
});
