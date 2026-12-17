import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const accessibility = await load("accessibility");
const integrations = await load("integrations");
const { normalizeConfig } = await load("api");

/** Una constante `[&str; N]` de la pasarela (o del motor propio) en Rust. */
async function rustList(name, file = "a11y_mcp.rs") {
  const source = await readFile(new URL(`../trex-cli/src/${file}`, import.meta.url), "utf8");
  const match = new RegExp(`pub const ${name}: \\[&str; (\\d+)\\] = \\[([^\\]]*)\\]`).exec(source);
  assert.ok(match, `${name} not found`);
  const items = [...match[2].matchAll(/"([a-z_]+)"/g)].map(item => item[1]);
  assert.equal(items.length, Number(match[1]));
  return items;
}

test("the app expects exactly the tools the engine publishes", async () => {
  const prefix = /pub const PREFIX: &str = "([a-z0-9_]+)"/.exec(await readFile(new URL("../trex-cli/src/a11y_mcp.rs", import.meta.url), "utf8"))[1];
  assert.deepEqual([...accessibility.A11Y_READ_TOOLS], (await rustList("READ_TOOLS", "a11y/mod.rs")).map(name => prefix + name));
  assert.deepEqual([...accessibility.A11Y_ACTION_TOOLS], (await rustList("ACTION_TOOLS", "a11y/mod.rs")).map(name => prefix + name));
  assert.deepEqual([...accessibility.A11Y_KEYBOARD_TOOLS], (await rustList("KEYBOARD_TOOLS", "a11y/mod.rs")).map(name => prefix + name));
  // Nunca entrada física del ratón: eso es el control de computadora, otra integración.
  for (const hidden of ["a11y_mouse_click", "a11y_hover", "a11y_drag", "a11y_clipboard_get"]) {
    assert.ok(![...accessibility.A11Y_READ_TOOLS, ...accessibility.A11Y_ACTION_TOOLS].includes(hidden), hidden);
  }
  const engine = await readFile(new URL("../trex-cli/src/a11y/mod.rs", import.meta.url), "utf8");
  assert.equal(accessibility.A11Y_SCREENSHOT_TOOL, prefix + /pub const SCREENSHOT_TOOL: &str = "([a-z_]+)"/.exec(engine)[1]);
  assert.ok(!accessibility.A11Y_READ_TOOLS.includes(accessibility.A11Y_SCREENSHOT_TOOL), "window capture is an optional read");
});

test("accessibility control is opt-in and announced only when the gateway is attached", () => {
  assert.equal(normalizeConfig({}).settings.a11yEnabled, false);
  assert.equal(normalizeConfig({}).settings.a11yFast, false);
  assert.equal(normalizeConfig({ settings: { a11yFast: "true" } }).settings.a11yFast, false);
  assert.equal(normalizeConfig({ settings: { a11yFast: true } }).settings.a11yFast, true);
  for (const provider of ["codex", "antigravity"]) {
    assert.doesNotMatch(integrations.integrationInstructions(provider, integrations.integrationContext({}, { a11y: true })), /targets resolve live/);
    assert.match(integrations.integrationInstructions(provider, integrations.integrationContext({}, { a11y: true, a11yFast: true })), /targets resolve live/);
  }
  assert.equal(normalizeConfig({ settings: { a11yEnabled: true } }).settings.a11yEnabled, true);
  assert.equal(normalizeConfig({ settings: { a11yEnabled: "yes" } }).settings.a11yEnabled, false);
  assert.equal(normalizeConfig({}).settings.a11yWindowCapture, false);
  assert.equal(normalizeConfig({ settings: { a11yWindowCapture: true } }).settings.a11yWindowCapture, true);
  assert.equal(accessibility.accessibilityWindowCapture(["--window-capture"]), true);
  assert.equal(accessibility.accessibilityWindowCapture(["--keyboard"]), false);
  // Solo hay el motor propio: un motor guardado de versiones anteriores se ignora.
  assert.equal("a11yEngine" in normalizeConfig({ settings: { a11yEngine: "agent-desktop", a11yEnabled: true } }).settings, false);
  assert.equal(normalizeConfig({ settings: { a11yEngine: "agent-desktop", a11yEnabled: true } }).settings.a11yEnabled, true);
  const gateway = keyboard => ({ command: "trex-agent", args: ["a11y-mcp", "--mode", "full", ...(keyboard ? ["--keyboard"] : [])] });
  assert.equal(accessibility.accessibilityKeyboard(gateway(true)), true);
  assert.equal(accessibility.accessibilityKeyboard(gateway(false)), false);
  const preference = { a11yEnabled: true, desktopEnabled: false };
  assert.doesNotMatch(integrations.integrationInstructions("claude", integrations.integrationContext(preference)), /Accessibility control/);
  const claude = integrations.integrationInstructions("claude", integrations.integrationContext(preference, { a11y: true }));
  assert.match(claude, /trex_a11y MCP tools \(a11y_\*\)/);
  assert.doesNotMatch(claude, /Computer control/, "it does not enable computer control");
  assert.match(claude, /single ToolSearch call \(select:mcp__trex_a11y__a11y_list_windows,[\w,]*mcp__trex_a11y__a11y_scroll,/, "deferred tools load together");
  assert.doesNotMatch(integrations.integrationInstructions("codex", integrations.integrationContext(preference, { a11y: true })), /ToolSearch/);
  // Computer use y accesibilidad son independientes: ninguno se presenta como preferido.
  for (const provider of ["claude", "codex", "antigravity", "trex"]) {
    const both = integrations.integrationInstructions(provider, integrations.integrationContext({ a11yEnabled: true, desktopEnabled: true }, { a11y: true }));
    assert.match(both, /separate integrations: use the one the user asks for/, provider);
    assert.doesNotMatch(both, /prefer (advertised|connected|the advertised|the connected) (desktop|trex_desktop|trex_a11y|mcp_trex_a11y)/, provider);
    assert.doesNotMatch(both, /desktop_status/, `${provider}: no startup round trips`);
  }
  // Claude y Trex CLI ya reciben la guía del servidor: el texto de la app es corto.
  const short = integrations.integrationInstructions("claude", integrations.integrationContext({ a11yEnabled: true, desktopEnabled: true, integrations: { github: false, blender: false, hyperframes: false } }, { a11y: true }));
  const long = integrations.integrationInstructions("codex", integrations.integrationContext({ a11yEnabled: true, desktopEnabled: true, integrations: { github: false, blender: false, hyperframes: false } }, { a11y: true }));
  assert.ok(short.replace(/ If these tools are deferred[^.]*\./, "").length < long.length * 0.6, `${short.length} vs ${long.length}`);
  assert.match(integrations.integrationInstructions("trex", integrations.integrationContext(preference, { a11y: true })), /mcp_trex_a11y_\* tools/);
});

test("an unavailable accessibility engine becomes a chat notice instead of a failed start", async () => {
  const warnings = [];
  // Sin Tauri, la consulta falla como fallaría fuera de Windows: el chat recibe un aviso y sigue.
  assert.equal(await accessibility.accessibilityServer("full", message => warnings.push(message)), null);
  assert.equal(warnings.length, 1);
  assert.match(warnings[0], /^El control por accesibilidad \(experimental\) no se activó en este chat: /);
});

test("on macOS the missing permission is explained and can be granted from Settings", async () => {
  const read = path => readFile(new URL(`../${path}`, import.meta.url), "utf8");
  const reason = "a11yPermissionMissing";
  // El motor lo detecta, el aviso del chat dice dónde se arregla y Ajustes ofrece el botón.
  assert.ok((await read("trex-cli/src/a11y/ax.rs")).includes(`"${reason}"`));
  const notice = new RegExp(`Some\\("${reason}"\\) => \\{\\s*"([^"]+)"`).exec(await read("src-tauri/src/trex_cli.rs"));
  assert.match(notice[1], /Ajustes → Integraciones → Control por accesibilidad/);
  const settings = await read("src/components/IntegrationSettings.tsx");
  assert.ok(settings.includes(`reason === "${reason}"`) && settings.includes("Conceder permiso"));
  assert.match(settings, /addEventListener\("focus"/, "it is checked again when the person comes back");
  const command = /a11yRequestPermission = \(\): Promise<void> => invoke\("(\w+)"\)/.exec(await read("src/api.ts"))[1];
  assert.ok((await read("src-tauri/src/lib.rs")).includes(`a11y_permission::${command},`));
});

test("accessibility tools read as plain Spanish in the chat, with the verified mark", async () => {
  const chat = await load("chatState");
  for (const name of ["mcp__trex_a11y__a11y_list_windows", "mcp_trex_a11y_a11y_list_windows_1a2b3c4d"]) assert.equal(chat.a11yToolName(name), "list_windows");
  assert.equal(chat.a11yToolName("mcp__trex_desktop__desktop_click"), null);
  const row = (tool, input, running = false) => chat.describeTool(`mcp__trex_a11y__a11y_${tool}`, input, "C:/", running);
  assert.deepEqual(row("launch", { app: "notepad" }), { icon: "run", verb: "Abrió", target: "notepad" });
  assert.deepEqual(row("type", { ref_id: "@s1:e1", text: "x".repeat(1043) }, true), { icon: "edit", verb: "Escribiendo", target: "1043 caracteres" });
  assert.equal(row("select", { value: "Verde" }).target, "«Verde»");
  assert.equal(row("press", { keys: "ctrl+s" }).target, "ctrl+s");
  // Las variantes llegan como argumento: cada una con su verbo.
  assert.deepEqual(row("set_value", { ref_id: "@s1:e1", value: "x".repeat(5), append: true }), { icon: "edit", verb: "Escribió", target: "5 caracteres" });
  assert.deepEqual(row("set_value", { ref_id: "@s1:e1", value: "" }), { icon: "edit", verb: "Vació", target: "un campo" });
  assert.equal(row("toggle", { state: "on" }).verb, "Marcó");
  assert.equal(row("toggle", { state: "off" }).verb, "Desmarcó");
  assert.equal(row("toggle", {}).verb, "Cambió");
  assert.deepEqual(row("click", { button: "right" }), { icon: "tool", verb: "Abrió", target: "un menú contextual" });
  assert.equal(row("expand", { collapse: true }).verb, "Plegó");
  assert.deepEqual(row("window", { app: "notepad", action: "close" }), { icon: "tool", verb: "Cerró", target: "notepad" });
  assert.deepEqual(row("batch", { steps: [{}, {}, {}] }, true), { icon: "tool", verb: "Haciendo", target: "3 pasos" });
  assert.equal(chat.a11yVerified("mcp__trex_a11y__a11y_type", "Value verified: \"hola\"."), true);
  assert.equal(chat.a11yVerified("mcp__trex_a11y__a11y_check", "Now checked (verified)."), true);
  assert.equal(chat.a11yVerified("mcp__trex_a11y__a11y_click", "Clicked (invoked)."), false, "a click has no state to verify");
  assert.equal(chat.a11yVerified("Bash", "Value verified"), false);
});

test("the working row names the app the agent is driving, only while it is", async () => {
  const chat = await load("chatState");
  const tool = (tool, input, output = "") => ({ kind: "tool", id: tool, name: `mcp__trex_a11y__a11y_${tool}`, input, status: "done", output, patch: null });
  const user = { kind: "user", id: "u", text: "abre el bloc de notas", images: 0, previews: [] };
  assert.equal(chat.a11yActivity([user]), null);
  assert.deepEqual(chat.a11yActivity([user, tool("launch", { app: "notepad" })]), { app: "notepad" });
  const read = tool("snapshot", { window_id: "w44" }, "window w44 \"Sin título: Bloc de notas\" (notepad.exe) · snapshot s1 · 26 elements · 61 ms");
  assert.deepEqual(chat.a11yActivity([user, read, tool("type", { ref_id: "@s1:e1", text: "hola" })]), { app: "notepad" });
  // En macOS las apps se llaman como en el Dock, con espacios.
  const chrome = tool("snapshot", { window_id: "w2A" }, "window w2A \"Correo\" (Google Chrome) · snapshot s2 · 40 elements · 90 ms");
  assert.deepEqual(chat.a11yActivity([user, chrome]), { app: "Google Chrome" });
  const opened = tool("launch", {}, "Opened Visual Studio Code.\nNew window w2B Visual Studio Code \"trex\" (snapshot s3):");
  assert.deepEqual(chat.a11yActivity([user, opened]), { app: "Visual Studio Code" });
  // Después de otra herramienta (por ejemplo, leer un archivo), ya no está manejando apps.
  assert.equal(chat.a11yActivity([user, read, { kind: "tool", id: "r", name: "Read", input: {}, status: "done", output: "", patch: null }]), null);
});

test("keyboard shortcuts travel with the gateway only when allowed", async () => {
  assert.equal(normalizeConfig({}).settings.a11yKeyboard, false);
  assert.equal(normalizeConfig({ settings: { a11yKeyboard: true } }).settings.a11yKeyboard, true);
  assert.equal(accessibility.accessibilityKeyboard({ command: "trex-agent", args: ["a11y-mcp", "--mode", "full", "--keyboard"] }), true);
  assert.equal(accessibility.accessibilityKeyboard({ command: "trex-agent", args: ["a11y-mcp", "--mode", "full"] }), false);
});

test("fast accessibility displays numeric timings once per batch without retaining arbitrary fields", async () => {
  const chat = await load("chatState");
  const metadata = { trexA11yTiming: { engineMs: 42, roundTripMs: 48, providerMs: 230, readMs: 10, actionMs: "private", reuse: 1 },
    trexA11yActivity: ["toggle", "click"].map(tool => ({ tool, window_id: "w20", outcome: "done" })) };
  for (const input of [{ structuredContent: metadata }, [{ type: "text", text: JSON.stringify(metadata) }]]) {
    const { events } = chat.a11yResult("mcp__trex_a11y__a11y_batch", input);
    assert.match(events[0].timing, /Motor 42 ms.*lectura 10 ms.*≈6 ms.*230 ms.*reutilizaciones: 1/);
    assert.doesNotMatch(events[0].timing, /private/);
    assert.equal(events[1].timing, undefined);
  }
});

test("window activity keeps the actual capture region and groups actions without input values", async () => {
  const chat = await load("chatState");
  const make = (tool, input, event) => {
    const name = `mcp__trex_a11y__a11y_${tool}`;
    const data = { trexA11yActivity: [{ ...event, tool }] };
    const activity = chat.a11yResult(name, [{ type: "text", text: "Done" }, { type: "text", text: JSON.stringify(data) }]);
    assert.equal(activity.content.length, 1);
    return { kind: "tool", name, input, a11yEvents: activity.events };
  };
  const items = [
    make("set_value", { value: "private-field-value" }, { window_id: "w10", title: "Formulario", outcome: "verified", reference: "@s1:e1" }),
    make("wait", {}, { window_id: "w20", title: "Agenda", outcome: "done" }),
    make("screenshot", {}, { window_id: "w10", title: "Formulario", outcome: "done", area: "element x=10 y=2 width=80 height=30" }),
  ];
  const windows = chat.a11yWindowHistory(items);
  assert.deepEqual(windows.map(window => window.windowId), ["w10", "w20"]);
  assert.equal(windows[0].events[0].area, "element x=10 y=2 width=80 height=30");
  assert.equal(windows[0].events[1].outcome, "verified");
  assert.doesNotMatch(JSON.stringify(windows), /private-field-value/);
});
