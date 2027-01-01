// Avisos del móvil con la app cerrada: qué falta para poder tenerlos y con qué clave se piden.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import { load } from "./ts-loader.mjs";

const { whyNot, sameKey } = await load("remote/noticeRules");

test("la persona sabe qué le falta para recibir avisos", () => {
  const page = { secure: true, push: true, iphone: false, standalone: false };
  assert.equal(whyNot(page), "");
  assert.match(whyNot({ ...page, secure: false, push: false }), /HTTPS/);
  // Safari del iPhone solo los tiene en la app añadida a la pantalla de inicio.
  assert.match(whyNot({ ...page, push: false, iphone: true }), /pantalla de inicio/);
  assert.match(whyNot({ ...page, push: false, iphone: true, standalone: true }), /no admite/);
  assert.match(whyNot({ ...page, push: false }), /no admite/);
});

test("una dirección pedida con la clave de otro equipo no sirve", () => {
  const bytes = Uint8Array.from({ length: 65 }, (_, index) => 255 - index);
  const key = Buffer.from(bytes).toString("base64url");
  assert.equal(sameKey(bytes.buffer, key), true);
  assert.equal(sameKey(bytes.buffer, `${key.slice(0, -1)}A`), false);
  assert.equal(sameKey(null, key), false);
});

/** El trabajador del navegador, con lo justo para ver qué enseña y qué abre. */
function worker(pages) {
  const heard = {}, shown = [], opened = [];
  const self = {
    addEventListener: (name, listener) => { heard[name] = listener; }, skipWaiting() {},
    registration: { showNotification: async (title, options) => { shown.push({ title, ...options }); } },
    clients: { claim: async () => {}, matchAll: async () => pages, openWindow: async url => { opened.push(url); } },
  };
  vm.runInNewContext(readFileSync(new URL("../public/remote-sw.js", import.meta.url), "utf8"), { self, encodeURIComponent });
  const fire = async (name, event) => { let work; heard[name]({ ...event, waitUntil: promise => { work = promise; } }); await work; };
  return { fire, shown, opened };
}

test("cada aviso se ve, y uno nuevo del mismo chat sustituye al anterior", async () => {
  const { fire, shown } = worker([]);
  await fire("push", { data: { json: () => ({ title: "Menú · web", body: "Terminó", session: "t-1" }) } });
  await fire("push", { data: { json: () => { throw new Error("vacío"); } } });
  assert.deepEqual(shown.map(({ title, body, tag }) => [title, body, tag]), [["Menú · web", "Terminó", "t-1"], ["trex", "", "trex"]]);
});

test("al tocarlo se abre su chat, en la app que ya estaba abierta si la hay", async () => {
  const notification = { data: { session: "t-1 á" }, close() {} };
  const closed = worker([]);
  await closed.fire("notificationclick", { notification });
  assert.deepEqual(closed.opened, ["/#chat=t-1%20%C3%A1"]);
  const told = [];
  const open = worker([{ focus: async () => told.push("focus"), postMessage: message => told.push(message.open) }]);
  await open.fire("notificationclick", { notification });
  assert.deepEqual([open.opened, told], [[], ["focus", "t-1 á"]]);
});
