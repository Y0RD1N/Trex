import test from "node:test";
import assert from "node:assert/strict";
import { load } from "./ts-loader.mjs";

const { noticeLayout, peerSections, fileGroups, reservationGroups } = await load("noticeGroups");
const { groupNotifications } = await load("agentNotices");
const { notesBlock, peerTurnNotes } = await load("coordination");
const conflict = (path, peer = "Codex · Imágenes") => `Hace un momento · «${peer}» editó ${path}, que tú también cambiaste hace poco. Vuelve a leerlo antes de seguir editándolo.`;
const message = "Hace 2 min · mensaje de «Claude Code · Ayuda»: He terminado.\n- Guía\n- Pruebas";
const notice = (id, text, tone = "warn") => ({ kind: "notice", id, tone, text });
const wake = (...notes) => ({ kind: "user", id: "w", at: 123, text: notesBlock(notes.map(text => ({ text }))) });

test("one peer row for fifteen overlapping files, even between tool updates", () => {
  const items = Array.from({ length: 15 }, (_, n) => notice(String(n), conflict("src/" + n + ".ts")));
  items.splice(7, 0, { kind: "tool", id: "git", status: "done" });
  const before = structuredClone(items);
  const rows = noticeLayout(items);
  assert.equal(rows.size, 15);
  assert.equal([...rows.values()].filter(Boolean).length, 1);
  assert.equal(rows.has(7), false);
  const { peers } = peerSections(rows.get(0).notes);
  assert.equal(peers[0].files.size, 15);
  assert.equal(fileGroups(peers[0])[0].files.length, 15);
  assert.deepEqual(items, before);
});

test("one file keeps every distinct notice, reservations and people remain identifiable", () => {
  const reserved = "Hace 1 min · Editaste src/a.ts, que «Codex · Imágenes» tiene reservado (Cola). Comprueba su versión.";
  const notes = [conflict("src/a.ts"), reserved, reserved, conflict("lib/a.ts"), conflict("src/a.ts", "Claude"), message, "desconocido"];
  const { messages, peers, other } = peerSections(notes);
  assert.equal(peers.length, 2);
  assert.equal(peers[0].reserved, 1);
  assert.equal(peers[0].files.size, 2);
  assert.deepEqual(peers[0].files.get("src/a.ts").notes.map(n => n.raw), notes.slice(0, 3));
  assert.equal(messages[0].text, "He terminado.\n- Guía\n- Pruebas");
  assert.deepEqual(other, ["desconocido"]);
  const windows = fileGroups(peerSections([conflict("C:\\app\\a.ts"), conflict("C:\\app\\b.ts")]).peers[0]);
  assert.equal(windows[0].directory, "C:\\app\\");
});

test("an automatic turn retains its bulleted message but does not repeat the live warning", () => {
  const first = conflict("lib/a.ts"), same = first.replace("Hace un momento", "Hace 2 min");
  const turn = wake(same, message, conflict("lib/b.ts"));
  assert.deepEqual(peerTurnNotes(turn.text), [same, message, conflict("lib/b.ts")]);
  const rows = noticeLayout([notice("a", first), { id: "done", kind: "turn" }, turn]);
  assert.deepEqual(rows.get(2), { kind: "peer", at: 123, notes: [message, conflict("lib/b.ts")] });
  assert.deepEqual(noticeLayout([turn]).get(0).notes, [same, message, conflict("lib/b.ts")]);
  assert.equal(noticeLayout([notice("a", first), { kind: "user", id: "u", text: "Hola" }, turn]).get(2).notes.length, 3);
});

test("keep focus targets and separate agents, warnings and real failures", () => {
  const items = [notice("a", conflict("one")), notice("b", conflict("two")), notice("c", conflict("three"))];
  assert.equal([...noticeLayout(items, undefined, "b").values()].filter(Boolean).length, 3);
  assert.equal([...noticeLayout(items, { b: { memberId: "other" } }).values()].filter(Boolean).length, 3);
  const error = notice("x", conflict("one"), "error");
  assert.equal(noticeLayout([error, error]).get(0).count, 2);
  assert.equal(noticeLayout([error]).get(0).item.tone, "error");
});

test("live batches stop at a request for permission or a failed tool", () => {
  for (const divider of [{ kind: "permission", state: "pending" }, { kind: "tool", status: "error" }]) {
    const rows = noticeLayout([notice("a", conflict("src/a.ts")), { ...divider, id: "pause" }, notice("b", conflict("src/b.ts"))]);
    assert.equal(rows.get(0).notes.length, 1);
    assert.equal(rows.has(1), false);
    assert.equal(rows.get(2).notes.length, 1);
  }
});

test("MCP statuses share one summary without discarding diagnostic details", () => {
  const first = notice("a", "No se pudieron conectar algunos servidores MCP: trex_apps, trex_images.");
  const second = notice("b", "El control por accesibilidad (experimental) no se activó en este chat: no disponible");
  const rows = noticeLayout([first, second, notice("c", first.text, "error")]);
  assert.deepEqual([...rows.get(0).names], ["Aplicaciones", "Imágenes con Codex", "Accesibilidad"]);
  assert.deepEqual(rows.get(0).originals, [first.text, second.text]);
  assert.equal(rows.get(1), null);
  assert.equal(rows.get(2).kind, "standard");
});

test("reservation groups preserve separate expiration, reason, resource and release IDs", () => {
  const claim = { kind: "path", reason: "Entrega", expires: 300 };
  const claims = [claim, claim, { ...claim, expires: 600 }, { ...claim, reason: "Otra tarea" }, { ...claim, kind: "resource" }].map((c, id) => ({ ...c, id }));
  const groups = reservationGroups(claims);
  assert.deepEqual(groups.map(g => g.claims.map(c => c.id)), [[0, 1], [2], [3], [4]]);
});

const event = (id, extra = {}) => ({
  id, kind: "ready", createdAt: new Date(2026, 11, 21, 12, id).getTime(), provider: "codex",
  tabId: "a", projectId: "trex", projectName: "Trex", sessionName: "Pruebas", read: false, ...extra,
});

test("review items are independent and the unread filter applies before grouping completions", () => {
  const all = [event(6), event(5, { kind: "attention" }), event(4, { read: true }),
    event(3, { kind: "answer" }), event(2, { kind: "error", read: true }), event(1)];
  const before = structuredClone(all);
  const { review, activity } = groupNotifications(all, false);
  assert.deepEqual(review.map(n => n.id), [5, 3, 2]);
  assert.deepEqual([...activity.values()].map(group => group.map(n => n.id)), [[6, 4, 1]]);
  const filtered = groupNotifications(all, true);
  assert.deepEqual(filtered.review.map(n => n.id), [5, 3]);
  const entries = [...filtered.activity.values()][0];
  assert.equal(entries.length, 2);
  assert.equal(entries[0], all[0]);
  assert.equal(entries[1], all[5]);
  assert.deepEqual(all, before);
});

test("same session names never merge different projects, tabs, providers or local days", () => {
  const all = [event(5), event(4, { tabId: "b" }), event(3, { provider: "claude" }),
    event(2, { projectId: "b" }), event(1, { createdAt: new Date(2026, 11, 20, 23, 59).getTime() })];
  assert.equal(groupNotifications(all, false).activity.size, 5);
  assert.equal(groupNotifications([event(1, { read: true })], true).activity.size, 0);
});
