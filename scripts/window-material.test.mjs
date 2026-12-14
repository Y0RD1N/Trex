import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import ts from "typescript";

const compile = async file => {
  const source = await readFile(new URL(`../src/${file}.ts`, import.meta.url), "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
  });
  return new Function("require", "exports", "document", "window", outputText);
};
const design = await compile("visualDesign");
const material = await compile("windowMaterial");

function harness(platform) {
  const calls = [];
  const dataset = { theme: "dark", appearance: "dark" };
  const document = { documentElement: { dataset } };
  let onTheme, onTransparency;
  const media = { matches: false, addEventListener: (_, listener) => { onTransparency = listener; } };
  const window = { matchMedia: () => media };
  const modules = {
    "./visualDesign": {},
    "./platform": { IS_MAC: platform === "mac", IS_WINDOWS: platform === "windows" },
    "./theme": { getThemeMode: () => dataset.theme, onThemeChange: listener => { onTheme = listener; } },
    "@tauri-apps/api/core": {
      isTauri: () => true,
      invoke: (command, args) => new Promise((resolve, reject) => {
        assert.equal(command, "set_window_material");
        calls.push({ ...args, resolve, reject, before: dataset.material });
      }),
    },
  };
  const api = {};
  design(null, modules["./visualDesign"], document, window);
  material(name => modules[name], api, document, window);
  return {
    names: api.windowMaterials.map(item => item.id), sync: api.syncWindowMaterial, calls, dataset,
    light() { dataset.theme = "light"; onTheme(); },
    system() { dataset.appearance = "system"; onTheme(); },
    reduce(value) { media.matches = value; onTransparency(); },
  };
}

test("macOS exposes only its own materials and honors the actual native fallback", async () => {
  const h = harness("mac");
  assert.deepEqual(h.names, ["solid", "vibrancy", "vibrancy-strong", "liquid-glass"]);
  h.sync(true, "mica");
  assert.equal(h.calls[0].material, "none");
  h.sync(true, "liquid-glass");
  assert.equal(h.dataset.material, "none");
  assert.equal(h.calls[1].material, "liquid-glass");
  h.calls[1].resolve("vibrancy");
  await Promise.resolve();
  assert.equal(h.dataset.material, "vibrancy");
  h.light();
  assert.equal(h.calls[2].dark, false);
  h.reduce(true);
  assert.equal(h.dataset.glass, "off");
  assert.equal(h.calls[3].before, "none");
  assert.equal(h.calls[3].material, "none");
  h.reduce(false);
  assert.equal(h.dataset.glass, "on");
  assert.equal(h.calls[4].material, "liquid-glass");
});

test("returning to the system theme releases the macOS override even if both themes are dark", async () => {
  const h = harness("mac");
  h.sync(true, "vibrancy-strong");
  assert.equal(h.calls[0].followSystem, false);
  h.calls[0].resolve("vibrancy-strong");
  await Promise.resolve();
  h.system();
  assert.equal(h.calls[1].followSystem, true);
  assert.equal(h.calls[1].dark, true);
  h.light();
  assert.equal(h.calls[2].followSystem, true);
  assert.equal(h.calls[2].dark, false);
});

test("canceling a pending preview wins, including late replies and errors", async () => {
  const h = harness("mac");
  h.sync(true, "solid");
  h.calls[0].resolve("none");
  await Promise.resolve();
  h.sync(true, "vibrancy");
  h.sync(true, "solid");
  assert.equal(h.calls[2].material, "none");
  h.calls[2].resolve("none");
  h.calls[1].resolve("vibrancy");
  await Promise.resolve();
  assert.equal(h.dataset.material, "none");
  h.sync(true, "vibrancy-strong");
  h.calls[3].resolve("mica");
  await Promise.resolve();
  assert.equal(h.dataset.material, "none");
  h.sync(true, "vibrancy");
  h.calls[4].reject(new Error("unavailable"));
  await Promise.resolve();
  assert.equal(h.dataset.material, "none");
});

test("Windows retains its effects and Linux needs no native calls", async () => {
  const h = harness("windows");
  assert.deepEqual(h.names, ["solid", "mica", "mica-alt", "acrylic"]);
  for (const name of h.names.slice(1)) {
    h.sync(true, name);
    assert.equal(h.calls.at(-1).material, name);
    h.calls.at(-1).resolve(name);
    await Promise.resolve();
    assert.equal(h.dataset.material, name);
  }
  h.sync(false, "acrylic");
  assert.equal(h.calls.at(-1).before, "none");
  h.sync(true, "liquid-glass");
  assert.equal(h.calls.at(-1).material, "none");
  const linux = harness("linux");
  linux.sync(true, "vibrancy");
  assert.equal(linux.calls.length, 0);
  assert.equal(linux.dataset.glass, "on");
});
