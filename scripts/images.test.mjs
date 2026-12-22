import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const images = await load("imageGeneration");
const codex = await load("codexChat");
const { initialChatState } = await load("chatState");

test("image generation is opt-in, account-specific and closed to planners", () => {
  const prefs = images.imagePreferences({ profileId: "p", limit: 500 });
  const settings = { imageGeneration: prefs, profiles: [{id:"p", provider:"codex"}] };
  assert.equal(prefs.limit, 1);
  assert.equal(images.imagesAllowed(settings, "claude"), false);
  prefs.enabled = true;
  for (const agent of ["codex", "trex", "antigravity", "claude"]) {
    assert.equal(images.imagesAllowed(settings, agent), true);
    for (const mode of ["plan", "read-only", "observe"]) assert.equal(images.imagesAllowed(settings, agent, mode), false);
  }
  prefs.agents = ["trex"];
  assert.equal(images.imagesAllowed(settings, "claude"), false);
  settings.profiles[0].provider = "claude";
  assert.equal(images.imagesAllowed(settings, "trex"), false);
  assert.equal(images.imagePreferences({enabled:"true"}).enabled, false);
});

test("only full chat access bypasses image confirmation, never the integration or plan restrictions", () => {
  for (const confirm of ["always", "session"]) {
    const prefs = images.imagePreferences({ enabled: true, profileId: "p", confirm });
    const settings = { imageGeneration: prefs, profiles: [{ id: "p", provider: "codex" }] };
    for (const agent of images.IMAGE_PROVIDERS) {
      const full = agent === "claude" ? "bypassPermissions" : "full";
      assert.equal(images.imageAccess(settings, agent, full, false), "full");
      assert.equal(images.imageAccess(settings, agent, full, true), "disabled");
      for (const mode of ["ask", "default", "auto", "acceptEdits", "unknown"])
        assert.equal(images.imageAccess(settings, agent, mode, false), "confirm");
      for (const mode of ["plan", "read-only", "readOnly", "observe"])
        assert.equal(images.imageAccess(settings, agent, mode, false), "disabled");
      assert.equal(prefs.confirm, confirm);
    }
    prefs.agents = [];
    assert.equal(images.imageAccess(settings, "claude", "bypassPermissions", false), "disabled");
  }
  assert.equal(images.imagePreferences({ confirm: "full" }).confirm, "session");
});

const rpc = (method, item) => ({type:"rpc", message:{method,params:{item,threadId:"t",turnId:"u"}},scope:"c",now:1});
const done = { type:"imageGeneration", id:"i", status:"completed", revisedPrompt:"flower", result:"INLINE_BYTES" };
test("native generation is restored in chat without serializing image data", () => {
  const pending = codex.codexReducer(initialChatState(), rpc("item/started", {...done, status:"in_progress"}));
  assert.equal(pending.items[0].status, "running");
  const completed = codex.codexReducer(pending, rpc("item/completed", done));
  const saved = codex.codexReducer(initialChatState(), {type:"history",turns:[{id:"u",status:"completed",items:[done]}]});
  for (const state of [completed,saved]){
    assert.equal(state.items.filter(i=>i.kind==="tool").length, 1);
    assert.equal(state.items[0].name, "GenerateImage");
    assert.equal(state.items[0].status, "done");
    assert.equal(codex.nativePicture(state.items[0].input).result, done.result);
    assert.doesNotMatch(JSON.stringify(state),/INLINE_BYTES/);
  }
});
test("Codex reports a generation limit separately from a completed turn", () => {
  const result = codex.codexReducer(initialChatState(),rpc("item/completed",{...done,status:"failed",failure:{type:"usageLimitExceeded"}}));
  assert.equal(result.items[0].status,"error");
  assert.match(result.items[0].output,/límite/);
});
