import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import ts from "typescript";

test("project icons wait for idle time, share a lookup per path and release slots on failure", async () => {
  const source = await readFile(new URL("../src/projectIcons.ts", import.meta.url), "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
  });
  const idle = [], requests = [], exports = {};
  const core = { isTauri: () => true, invoke: (name, { path }) => new Promise((resolve, reject) => {
    requests.push({ name, path, resolve, reject });
  }) };
  new Function("require", "exports", "window", outputText)(
    name => name === "react" ? {} : core, exports, { requestIdleCallback: fn => idle.push(fn) });
  const [a, b, c] = ["a", "b", "c"].map(exports.projectIcon);
  assert.equal(exports.projectIcon("a"), a);
  assert.equal(requests.length, 0);
  assert.equal(idle.length, 2);
  const first = idle.shift()(), second = idle.shift()();
  assert.deepEqual(requests.map(r => r.path), ["a", "b"]);
  assert.equal(requests[0].name, "project_icon");
  requests[1].reject(new Error("missing folder"));
  await second;
  const third = idle.shift()();
  assert.equal(requests[2].path, "c");
  requests[2].resolve("logo-c");
  requests[0].resolve("logo-a");
  await Promise.all([first, third]);
  assert.deepEqual(await Promise.all([a, b, c]), ["logo-a", null, "logo-c"]);
  assert.equal(idle.length, 0);
});
