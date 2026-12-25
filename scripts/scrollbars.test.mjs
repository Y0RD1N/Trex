import test from "node:test";
import assert from "node:assert/strict";
import { load } from "./ts-loader.mjs";

const { installScrollbars, bindTerminalScrollbar } = await load("scrollbars");
const { applyDesign } = await load("visualDesign");

class Panel {
  dataset = {};
  style = { overflowY: "auto", overflowX: "auto", setProperty() {} };
  clientWidth = 200;
  clientHeight = 100;
  scrollWidth = 200;
  scrollHeight = 300;
  isConnected = true;
  attrs = new Set();
  hasAttribute(name) { return this.attrs.has(name); }
  toggleAttribute(name, on) { if (on) this.attrs.add(name); else this.attrs.delete(name); }
  removeAttribute(name) { this.attrs.delete(name); }
  get visible() { return this.hasAttribute("data-scroll-visible"); }
  getBoundingClientRect() { return { left: 0, right: 200, top: 0, bottom: 100 }; }
  dispatchEvent(event) {
    Object.defineProperty(event, "target", { value: this });
    document.dispatchEvent(event);
  }
  move(x, y, pointerType = "mouse") {
    this.dispatchEvent(Object.assign(new Event("pointermove"), { clientX: x, clientY: y, pointerType }));
  }
  scroll() { this.dispatchEvent(new Event("scroll")); }
}

function setup(t) {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const root = new Panel();
  const globals = {
    HTMLElement: Panel, Element: Panel, getComputedStyle: el => el.style,
    requestAnimationFrame: fn => setTimeout(fn, 1), cancelAnimationFrame: clearTimeout,
    document: Object.assign(new EventTarget(), { documentElement: root }),
    window: Object.assign(new EventTarget(), { setTimeout, clearTimeout, matchMedia: () => ({ matches: false }) }),
  };
  Object.assign(globalThis, globals);
  const dispose = installScrollbars();
  t.after(() => {
    dispose();
    for (const name of Object.keys(globals)) delete globalThis[name];
  });
  applyDesign({ motion: "reduced" });
  return ms => t.mock.timers.tick(ms);
}

test("each scroller waits 1.5 seconds from its own last movement, even with reduced motion", t => {
  const tick = setup(t);
  const chat = new Panel(), panel = new Panel();
  chat.scroll();
  assert.ok(chat.visible && !panel.visible);
  tick(1000);
  panel.scroll();
  tick(500);
  assert.ok(!chat.visible && panel.visible);
  panel.scroll();
  tick(1499);
  assert.ok(panel.visible);
  tick(1);
  assert.ok(!panel.visible);
});

test("nested horizontal code and vertical chat react only at usable edges and hold until leaving", t => {
  const tick = setup(t);
  const chat = new Panel();
  const code = Object.assign(new Panel(), { parentElement: chat, scrollWidth: 400, scrollHeight: 100 });
  code.move(100, 98, "touch");
  tick(1);
  assert.ok(!code.visible && !chat.visible);
  code.move(100, 98);
  tick(1);
  tick(2000);
  assert.ok(code.visible && !chat.visible);
  code.move(190, 40);
  tick(1);
  tick(1500);
  assert.ok(!code.visible && chat.visible);
  code.move(90, 40);
  tick(1);
  tick(1500);
  assert.ok(!code.visible && !chat.visible);
  chat.style.overflowY = "hidden";
  code.move(195, 40);
  tick(1);
  assert.ok(!code.visible && !chat.visible);
});

test("changing the live preference clears timers and pending pointer frames", t => {
  const tick = setup(t);
  const panel = new Panel();
  panel.scroll();
  panel.move(190, 50);
  applyDesign({ autoHideScrollbars: false, motion: "reduced" });
  assert.equal(document.documentElement.dataset.scrollbars, "always");
  panel.scroll();
  tick(100);
  assert.ok(!panel.visible);
  applyDesign({ motion: "reduced" });
  panel.scroll();
  tick(1400);
  assert.ok(panel.visible);
  tick(100);
  assert.ok(!panel.visible);
});

test("terminal tracks scrollback and removes both listeners on disposal", t => {
  const tick = setup(t);
  const el = new Panel();
  el.attrs.add("data-trex-scrollback");
  el.scrollHeight = el.clientHeight;
  const active = { baseY: 0 };
  const listeners = new Map();
  const on = name => fn => {
    listeners.set(name, fn);
    return { dispose: () => listeners.delete(name) };
  };
  const binding = bindTerminalScrollbar({
    element: { querySelector: () => el }, buffer: { active },
    onRender: on("render"), onScroll: on("scroll"),
  });
  listeners.get("scroll")();
  assert.equal(el.dataset.trexScrollback, "no");
  assert.ok(!el.visible);
  active.baseY = 55;
  listeners.get("scroll")();
  assert.equal(el.dataset.trexScrollback, "yes");
  assert.ok(el.visible);
  tick(1500);
  assert.ok(!el.visible);
  el.move(190, 50);
  tick(1);
  assert.ok(el.visible);
  active.baseY = 0;
  listeners.get("render")();
  assert.equal(el.dataset.trexScrollback, "no");
  binding.dispose();
  assert.equal(listeners.size, 0);
  assert.equal(el.dataset.trexScrollback, undefined);
});
