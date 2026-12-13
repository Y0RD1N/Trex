import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const shim = fileURLToPath(new URL("./macos/codesign", import.meta.url));

test("the macOS build goes through the signing step that keeps trex's identity", async () => {
  const { scripts } = JSON.parse(await readFile(new URL("../package.json", import.meta.url), "utf8"));
  assert.equal(scripts.tauri, "node scripts/tauri.mjs");
  const config = JSON.parse(await readFile(new URL("../src-tauri/tauri.macos.conf.json", import.meta.url), "utf8"));
  assert.equal(config.bundle.macOS.signingIdentity, "-", "ad hoc: the step does nothing with a certificate");
  const workflow = await readFile(new URL("../.github/workflows/installers.yml", import.meta.url), "utf8");
  assert.match(workflow, /codesign -d -r- "\$app".*identifier "com\.trex\.app"/s, "the released app is checked");
});

test("two versions of the app share one identity, so macOS keeps its permissions", { skip: process.platform !== "darwin" && "codesign is only on macOS" }, async context => {
  const folder = await mkdtemp(path.join(tmpdir(), "trex-signing-"));
  context.after(() => rm(folder, { recursive: true, force: true }));
  const requirement = target => execFileSync("/usr/bin/codesign", ["-d", "-r-", target], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  const bundle = async (name, binary) => {
    const app = path.join(folder, `${name}.app`);
    await mkdir(path.join(app, "Contents/MacOS"), { recursive: true });
    await copyFile(binary, path.join(app, "Contents/MacOS/trex"));
    await writeFile(path.join(app, "Contents/Info.plist"), `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.trex.signing-test</string><key>CFBundleExecutable</key><string>trex</string></dict></plist>`);
    return app;
  };
  const first = await bundle("uno", "/usr/bin/true");
  const second = await bundle("dos", "/usr/bin/false");
  // Las mismas opciones que usa Tauri al firmar.
  for (const app of [first, second]) {
    const signed = spawnSync(shim, ["--force", "-s", "-", app], { encoding: "utf8" });
    assert.equal(signed.status, 0, signed.stderr);
    execFileSync("/usr/bin/codesign", ["--verify", "--deep", "--strict", app], { stdio: "ignore" });
  }
  assert.equal(requirement(first), 'designated => identifier "com.trex.signing-test"');
  assert.equal(requirement(second), requirement(first));
  // Lo que va dentro de la app se firma como siempre.
  const inner = path.join(first, "Contents/MacOS/trex");
  execFileSync(shim, ["--force", "-s", "-", inner], { stdio: "ignore" });
  assert.match(requirement(inner), /cdhash/);
});
