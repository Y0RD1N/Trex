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

const tool = (id, name, input = {}) => ({ kind: "tool", id, name, input, status: "done", output: null, patch: null });
const say = id => ({ kind: "text", id, messageId: id, text: id, final: true });
const job = (id, requestId = id) => ({ id, requestId, status: "running", prompt: "", photos: [], error: null, count: 1, transparent: false });
test("an image asked by the agent stays under its own tool call", () => {
  // Claude, Antigravity and Trex CLI name the same tool in different ways.
  for (const name of ["mcp__trex_images__generate_image", "mcp_trex_images_generate_image", "trex_images/generate_image"]) {
    const spots = new Map(), items = [say("a"), tool("t1", name, { requestId: "one" }), tool("t2", name, { requestId: "two" })];
    assert.deepEqual([...images.placeImageJobs(items, [job("j1", "one"), job("j2", "two")], spots)], [["j1", 1], ["j2", 2]]);
    items.push(say("b"), tool("t3", "Bash"), say("c"));
    assert.deepEqual([...images.placeImageJobs(items, [job("j1", "one"), job("j2", "two")], spots)], [["j1", 1], ["j2", 2]]);
  }
  // The card can arrive before the call has its input: it moves to the call as soon as it is known.
  const spots = new Map();
  assert.equal(images.placeImageJobs([say("a"), tool("t", "generate_image"), say("b")], [job("j", "one")], spots).get("j"), 2);
  assert.equal(images.placeImageJobs([say("a"), tool("t", "generate_image", { requestId: "one" }), say("b")], [job("j", "one")], spots).get("j"), 1);
});
test("an image created from the composer keeps the place where it was requested", () => {
  const spots = new Map(), items = [say("a"), say("b")];
  assert.equal(images.placeImageJobs(items, [job("j")], spots).get("j"), 1);
  const later = [...items, say("c"), say("d")];
  assert.deepEqual([...images.placeImageJobs(later, [job("j"), job("k")], spots)], [["j", 1], ["k", 3]]);
  // Requested in an empty chat: every message goes below it.
  const first = new Map();
  assert.equal(images.placeImageJobs([], [job("j")], first).get("j"), -1);
  assert.equal(images.placeImageJobs(later, [job("j")], first).get("j"), -1);
  // The history was rebuilt with other ids: it settles once and does not follow the chat.
  assert.equal(images.placeImageJobs([say("x"), say("y")], [job("j")], spots).get("j"), 1);
  assert.equal(images.placeImageJobs([say("x"), say("y"), say("z")], [job("j")], spots).get("j"), 1);
});
test("only the original file of a library photo identifies it", () => {
  const id = "ab12".repeat(16);
  for (const path of [`C:\\Users\\Mi PC\\images\\library\\k\\${id}.png`, `/home/me/library/${id}.png`, `${id.toUpperCase()}.PNG`])
    assert.equal(images.libraryPhotoId(path), id);
  for (const path of [`/x/${id}.preview.png`, `/x/a${id}.png`, "/x/foto.png", `/x/${id}.json`, `/x/${id}/foto.png`])
    assert.equal(images.libraryPhotoId(path), null);
});
