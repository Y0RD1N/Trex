import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./ts-loader.mjs";

const { createDictationController } = await load("dictationSession");
const tick = () => new Promise(resolve => setImmediate(resolve));

function harness() {
  const jobs = [];
  let receive;
  let next = 0;
  const notices = [];
  const notify = event => notices.push(event);
  const ctl = createDictationController({
    listen: async callback => { receive = callback; },
    start: async (target, id) => { jobs.push(["start", target, id]); },
    stop: async (id, flush) => { jobs.push(["stop", id, flush]); return true; },
    id: () => `run-${++next}`,
    formatError: error => String(error),
  });
  const traffic = (kind, detail = {}) => receive({ target: "chat-a", id: "run-1", kind, ...detail });
  return { jobs, ctl, notify, notices, traffic };
}

test("finish waits for the final and ignores duplicate or stale revisions", async () => {
  const { jobs, ctl, notify, notices, traffic } = harness();
  ctl.toggle("chat-a", notify);
  await tick();
  assert.equal(ctl.get().phase, "starting");
  traffic("started");
  traffic("partial", { segment: 0, text: "abre" });
  const result = ctl.stop("chat-a");
  assert.equal(ctl.stop("chat-a"), result);
  await tick();
  assert.deepEqual(jobs.at(-1), ["stop", "run-1", true]);
  assert.equal(ctl.get().phase, "finishing");
  traffic("partial", { segment: 0, text: "tarde" });
  traffic("final", { segment: 0, text: "abre el archivo" });
  traffic("final", { segment: 0, text: "duplicado" });
  traffic("ended");
  assert.equal(await result, true);
  assert.deepEqual(notices.map(value => value.text ?? value.kind), ["abre", "abre el archivo", "ended"]);
  assert.equal(ctl.get().target, null);
});

test("moving the microphone drains the old chat first and stale data cannot reach the new chat", async () => {
  const { jobs, ctl, notify, notices, traffic } = harness();
  ctl.toggle("chat-a", notify);
  await tick();
  traffic("started");
  ctl.toggle("chat-b", notify);
  await tick();
  assert.deepEqual(jobs, [["start", "chat-a", "run-1"], ["stop", "run-1", true]]);
  traffic("final", { segment: 0, text: "Solo chat A" });
  traffic("ended");
  await tick();
  traffic("final", { segment: 1, text: "Resultado viejo" });
  traffic("started", { id: "run-2", target: "chat-b" });
  traffic("partial", { id: "run-2", target: "chat-b", segment: 0, text: "Solo chat B" });
  assert.equal(ctl.get().target, "chat-b");
  assert.deepEqual(notices.filter(event => event.text).map(({target, text}) => [target, text]),
    [["chat-a", "Solo chat A"], ["chat-b", "Solo chat B"]]);
  ctl.cancel("chat-b");
  await tick();
  assert.deepEqual(jobs.at(-1), ["stop", "run-2", false]);
  assert.equal(ctl.get().target, null);
});

test("a microphone error ends the attempt and prevents automatic sending of incomplete audio", async () => {
  const { ctl, notify, notices, traffic } = harness();
  ctl.toggle("chat-a", notify);
  await tick();
  const result = ctl.stop("chat-a");
  traffic("ended", { error: "Micrófono desconectado" });
  assert.equal(await result, false);
  assert.equal(notices.at(-1).error, "Micrófono desconectado");
});
