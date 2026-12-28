import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { approachEnd, endGap, scrollFollow, settlesAtEnd } = await load("chatScroll");
const { chatDisplayGroups, threadWindowStart } = await load("chatTasks");

const at = (top, height = 3000, view = 800) => ({ top, height, view });
const away = { stick: false, towards: false }, following = { stick: true, towards: true };

test("coming down never grabs the thread before the gesture reaches the end", () => {
  let before = at(1800), follow = away;
  // 80 px or less from the end used to pull the rest of the way at once.
  for (const top of [2000, 2130, 2160, 2190]) {
    follow = scrollFollow(before, at(top), follow);
    assert.deepEqual(follow, { stick: false, towards: true }, `at ${top}`);
    before = at(top);
  }
  assert.deepEqual(scrollFollow(before, at(2200), follow), following);
  // Fractional pixels of a scaled display still count as the end.
  assert.equal(scrollFollow(before, at(2198.6), follow).stick, true);
});

test("stopping close to the end completes the way, but only when coming down", () => {
  const near = at(2150), down = scrollFollow(at(2000), near, away);
  assert.equal(settlesAtEnd(near, down), true);
  assert.equal(settlesAtEnd(at(2000), scrollFollow(at(1900), at(2000), away)), false, "far from the end it stays");
  const up = scrollFollow(at(2200), near, following);
  assert.deepEqual(up, away, "the smallest step up lets go of the end");
  assert.equal(settlesAtEnd(near, up), false, "reading just above the end is respected");
});

test("changes of the thread itself are not read as the person scrolling", () => {
  // Older rows are removed or a panel folds: the browser moves the view with them.
  assert.equal(scrollFollow(at(7905, 8705), at(2200, 3000), following).stick, true);
  assert.equal(scrollFollow(at(2200), at(2160, 2960), following).stick, true);
  assert.equal(scrollFollow(at(2200), at(2150, 2960), following).stick, false, "it shrank 40 and the person went up 10");
  // It grows while following: only a real step up lets go.
  assert.equal(scrollFollow(at(2200), at(2200, 3060), following).stick, true);
  assert.equal(scrollFollow(at(2200), at(2190, 3060), following).stick, false);
  assert.equal(scrollFollow(null, at(0), following).stick, true);
});

test("the last stretch is covered in decreasing steps and always arrives", () => {
  let point = at(2121), steps = 0, last = Infinity;
  while (endGap(point) > 0) {
    const next = at(Math.min(approachEnd(point), 2200)), step = next.top - point.top;
    assert.ok(step > 0 && step <= last && step <= 24, `step of ${step}`);
    // The final correction of up to 2 px may be larger than the previous step.
    last = Math.max(step, 2); point = next;
    assert.ok(++steps < 30);
  }
});

const say = id => ({ kind: "text", id, messageId: id, text: id, final: true });
const bash = id => ({ kind: "tool", id, name: "Bash", input: {}, status: "done", output: "ok", patch: null });
const list = (count, make) => Array.from({ length: count }, (_, index) => make(`i${index}`));
const size = { items: 60, rows: 40, max: 400 };

test("a chat full of commands still paints enough rows", () => {
  assert.equal(threadWindowStart(list(500, say), 500, size), 440);
  assert.equal(threadWindowStart(list(30, say), 30, size), 0);
  assert.equal(threadWindowStart([], 0, size), 0);
  // Ten commands and one text: 60 items were a dozen rows once folded.
  const mixed = Array.from({ length: 1100 }, (_, index) => index % 11 ? bash(`i${index}`) : say(`i${index}`));
  const start = threadWindowStart(mixed, mixed.length, size);
  assert.ok(chatDisplayGroups(mixed.slice(start)).length >= size.rows);
  assert.ok(chatDisplayGroups(mixed.slice(-60)).length < 15, "what the fixed window showed");
  // The window opens on a whole row, so «N comandos completados» keeps its count.
  assert.ok(start === 0 || mixed[start].kind !== "tool" || mixed[start - 1].kind !== "tool");
  // A single endless run is bounded.
  assert.equal(threadWindowStart(list(5000, bash), 5000, size), 4600);
});

test("a subagent card counts as one row and earlier messages load by the same rule", () => {
  const items = list(300, say), labels = Object.fromEntries(items.slice(100, 290).map(item => [item.id, { provider: "claude", label: "A", worker: true, memberId: "a" }]));
  const start = threadWindowStart(items, items.length, size, labels);
  assert.equal(chatDisplayGroups(items.slice(start), Object.fromEntries(Object.entries(labels))).length, 40);
  assert.equal(threadWindowStart(items, 90, { items: 80, rows: 40, max: 400 }), 10);
});
