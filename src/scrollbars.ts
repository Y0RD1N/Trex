import type { Terminal } from "@xterm/xterm";

const IDLE_MS = 1500;
const EDGE_PX = 18;
const terminalScroll = "trex:terminal-scroll";

// Incluye el canal de la barra, pero solo en el eje que se puede desplazar.
// Un bloque de código puede estar dentro del chat, a su vez dentro de un panel.
function nearEdge(target: EventTarget | null, x: number, y: number): HTMLElement | null {
  for (let el = target instanceof Element ? target : null; el; el = el.parentElement) {
    if (!(el instanceof HTMLElement)) continue;
    const terminal = el.hasAttribute("data-trex-scrollback");
    const vertical = terminal ? el.dataset.trexScrollback === "yes" : el.scrollHeight > el.clientHeight;
    const horizontal = !terminal && el.scrollWidth > el.clientWidth;
    if (!vertical && !horizontal) continue;
    const style = getComputedStyle(el);
    const canY = vertical && (terminal || style.overflowY === "auto" || style.overflowY === "scroll");
    const canX = horizontal && (style.overflowX === "auto" || style.overflowX === "scroll");
    if (!canY && !canX) continue;
    const { left, right, top, bottom } = el.getBoundingClientRect();
    if (x < left || x > right || y < top || y > bottom) continue;
    const side = style.direction === "rtl" ? x - left : right - x;
    if ((canY && side <= EDGE_PX) || (canX && bottom - y <= EDGE_PX)) return el;
  }
  return null;
}

// Una sola escucha en captura cubre también los paneles y menús que se monten
// después. No hay sondeos ni actualizaciones del árbol de React al desplazarse.
export function installScrollbars() {
  const root = document.documentElement;
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
  const visible = new Map<HTMLElement, number>();
  const fades = new Map<HTMLElement, Animation>();
  let edge: HTMLElement | null = null;
  let frame = 0;

  function paint(el: HTMLElement, show: boolean) {
    // Si vuelve a desplazarse durante el fundido, continuar desde el tono actual.
    const previous = fades.get(el);
    const start = previous
      ? Number(getComputedStyle(el).getPropertyValue("--trex-scroll-alpha"))
      : show ? 0 : 1;
    previous?.cancel();
    fades.delete(el);
    el.toggleAttribute("data-scroll-visible", show);
    // Los pseudoelementos de la barra nativa no admiten transiciones en WebView2.
    // Animamos solo su tinta, sin tocar la opacidad ni las animaciones del panel.
    if (!el.isConnected || el.hasAttribute("data-trex-scrollback") || reduced.matches || root.dataset.motion === "reduced") return;
    const fade = el.animate({ "--trex-scroll-alpha": [start, show ? 1 : 0] }, {
      duration: show ? 110 : 200, easing: "ease-out",
    });
    fades.set(el, fade);
    fade.onfinish = fade.oncancel = () => {
      if (fades.get(el) === fade) fades.delete(el);
    };
  }

  function reveal(el: HTMLElement) {
    if (!visible.has(el)) paint(el, true);
    window.clearTimeout(visible.get(el));
    visible.set(el, el === edge ? 0 : window.setTimeout(() => {
      visible.delete(el);
      paint(el, false);
    }, IDLE_MS));
  }

  function setEdge(next: HTMLElement | null) {
    if (edge === next) return;
    const previous = edge;
    edge = next;
    if (previous) reveal(previous);
    if (edge) reveal(edge);
  }

  function onScroll(event: Event) {
    if (root.dataset.scrollbars !== "auto") return;
    const el = event.target === document ? document.scrollingElement : event.target;
    if (el instanceof HTMLElement) reveal(el);
  }

  function onMove(event: PointerEvent) {
    if (root.dataset.scrollbars !== "auto" || event.pointerType === "touch" || event.buttons) return;
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      frame = 0;
      setEdge(nearEdge(event.target, event.clientX, event.clientY));
    });
  }

  function leave() {
    cancelAnimationFrame(frame);
    frame = 0;
    setEdge(null);
  }
  function onOut(event: PointerEvent) {
    if (!event.relatedTarget) leave();
    else if (edge && event.relatedTarget instanceof Node && !edge.contains(event.relatedTarget)) setEdge(null);
  }
  function reset() {
    cancelAnimationFrame(frame);
    frame = 0;
    edge = null;
    for (const fade of fades.values()) fade.cancel();
    fades.clear();
    for (const [el, timer] of visible) {
      window.clearTimeout(timer);
      el.removeAttribute("data-scroll-visible");
    }
    visible.clear();
  }

  const listeners = new AbortController();
  const options = { capture: true, passive: true, signal: listeners.signal };
  document.addEventListener("scroll", onScroll, options);
  document.addEventListener(terminalScroll, onScroll, options);
  document.addEventListener("pointermove", onMove, options);
  document.addEventListener("pointerup", onMove, options);
  document.addEventListener("pointerout", onOut, options);
  document.addEventListener("pointercancel", leave, options);
  window.addEventListener("blur", leave, { signal: listeners.signal });
  window.addEventListener("trex:scrollbars-change", reset, options);
  return () => {
    listeners.abort();
    reset();
  };
}

// xterm 6 desplaza su búfer y dibuja un deslizador propio sin scroll nativo.
export function bindTerminalScrollbar(term: Terminal) {
  const el = term.element?.querySelector<HTMLElement>(".xterm-scrollable-element");
  if (!el) return { dispose() {} };
  const sync = () => {
    const history = term.buffer.active.baseY > 0 ? "yes" : "no";
    if (el.dataset.trexScrollback !== history) el.dataset.trexScrollback = history;
    return history === "yes";
  };
  sync();
  const render = term.onRender(sync);
  const scroll = term.onScroll(() => {
    if (sync()) el.dispatchEvent(new Event(terminalScroll));
  });
  return { dispose() {
    render.dispose();
    scroll.dispose();
    delete el.dataset.trexScrollback;
  } };
}
