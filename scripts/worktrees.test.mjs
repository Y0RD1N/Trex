import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { normalizeConfig } = await load("api");
const { conflictPreview, parseEditConflict } = await load("editConflict");
const { worktreeLabel } = await load("worktrees");
const { integrationContext, integrationInstructions } = await load("integrations");

test("worktree directory selection persists and defaults for old configs", () => {
  assert.equal(normalizeConfig({}).settings.worktreeRoot, "");
  assert.equal(normalizeConfig({ settings: { worktreeRoot: "X:/Git/Worktrees" } }).settings.worktreeRoot, "X:/Git/Worktrees");
  assert.equal(normalizeConfig({ settings: { worktreeRoot: ["wrong"] } }).settings.worktreeRoot, "");
});

test("all desktop agents receive the configured worktree policy even with app integrations disabled", () => {
  const integrations = { github: false, blender: false, hyperframes: false };
  const context = integrationContext({ integrations, worktreeRoot: " X:\\Git Worktrees " });
  for (const provider of ["codex", "claude", "antigravity", "trex"]) {
    const instructions = integrationInstructions(provider, context);
    assert.match(instructions, /Trex-configured root "X:\/Git Worktrees"/);
    assert.match(instructions, /trex_open_chat with isolated: true/);
    assert.match(instructions, /Apply this rule to delegated agents/);
  }
  assert.doesNotMatch(integrationInstructions("claude", integrationContext({ integrations })), /Trex-configured root/);
});

test("a blocked patch shows the base, current file and proposal as separate sections", () => {
  const preview = "<<<<<<<<<<< ours\nactual\n||||||||||| original\nbase\n===========\npropuesta\n>>>>>>>>>>> theirs\n";
  const result = parseEditConflict(JSON.stringify({ error: "conflict", editConflict: [{ path: "src/app.ts", preview, truncated: true }, { path: 42 }] }));
  assert.deepEqual(result, [{ path: "src/app.ts", preview, truncated: true }]);
  assert.match(conflictPreview(result[0].preview), /Versión en disco.*\nactual\n.*Versión base.*\nbase\n.*Parche propuesto.*\npropuesta/);
  assert.deepEqual(parseEditConflict("invalid JSON"), []);
  assert.deepEqual(parseEditConflict('{"error":"normal error"}'), []);
});

test("the project panel exposes why a worktree is protected and when it is ready", () => {
  assert.equal(worktreeLabel("active"), "En uso");
  assert.equal(worktreeLabel("pending"), "Pendiente de integrar");
  assert.equal(worktreeLabel("ignored"), "Archivos ignorados en disco");
  assert.equal(worktreeLabel("integrated"), "Listo para limpiar");
});
