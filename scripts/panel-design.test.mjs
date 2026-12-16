import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { chatDisplayGroups } = await load("chatTasks");
const command = (id, change = {}) => ({ id, kind: "tool", name: "Bash", status: "done", ...change });
const ranges = (...args) => chatDisplayGroups(...args).map(({ start, end }) => [start, end]);

test("completed commands fold only across consecutive ordinary calls", () => {
  const items = ["a", "b", "c", "d", "e"].map(id => command(id));
  assert.deepEqual(ranges(items), [[0, 5]]);
  assert.deepEqual(ranges(items, undefined, "c"), [[0, 2], [2, 3], [3, 5]]);
  for (const change of [{ status: "running" }, { status: "error" }, { name: "Edit" },
    { kind: "permission", state: "pending" }, { patch: [{}] }, { changeStats: { added: 2 } },
    { artifacts: [{}] }, { a11yEvents: [{}] }]) {
    assert.deepEqual(ranges(items.with(2, command("c", change))), [[0, 2], [2, 3], [3, 5]]);
  }
  const worker = { memberId: "review", worker: true };
  const groups = chatDisplayGroups(items, { b: worker, c: worker });
  assert.deepEqual(groups.map(group => [group.start, group.end]), [[0, 1], [1, 3], [3, 5]]);
  assert.equal(groups[1].author, worker);
});

const css = await readFile(new URL("../src/tokens.css", import.meta.url), "utf8");
const rgb = hex => hex.match(/../g).map(part => parseInt(part, 16));
const luminance = channels => channels.map(c => c / 255)
  .map(c => c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4)
  .reduce((sum, c, index) => sum + c * [.2126, .7152, .0722][index], 0);

test("diff counters and changed lines retain contrast on the two neutral surfaces", () => {
  for (const kind of ["add", "del"]) {
    const colors = [...css.matchAll(new RegExp(`--diff-${kind}-text: #([0-9a-f]{6});\\s*--diff-${kind}-bg: color-mix\\(in srgb, var\\(--diff-${kind}-text\\) (\\d+)%`, "gi"))];
    assert.equal(colors.length, 2);
    for (const [index, [, hex, percent]] of colors.entries()) {
      const foreground = rgb(hex);
      const background = rgb(index === 0 ? "211f1f" : "ffffff");
      for (const alpha of [0, Number(percent) / 100]) {
        const blended = background.map((c, i) => c * (1 - alpha) + foreground[i] * alpha);
        const a = luminance(foreground), b = luminance(blended);
        assert.ok((Math.max(a, b) + .05) / (Math.min(a, b) + .05) >= 4.5, hex);
      }
    }
  }
});
