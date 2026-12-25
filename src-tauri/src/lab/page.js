// Se ejecuta en un mundo aislado de cada marco. `ops.rs` antepone extension/dom.js y
// extension/page.js, así que aquí ya existen roots, safeText, collect, focusRef, setValue…
// Los argumentos llegan serializados como JSON. Nunca se evalúa código del agente.

// El perfil es temporal y los datos son de prueba: aquí no hay campos que esconder al agente.
// Al ser la última declaración, sustituye a la de la extensión.
function sensitive() { return false; }

const tidy = (value, max = 160) => {
  const text = String(value ?? "").replace(/\s+/g, " ").trim();
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
};
const norm = value => String(value ?? "").replace(/\s+/g, " ").trim();
const fold = value => norm(value).normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const upper = node => node.parentNode || node.host || null;
/** `outer` contiene a `node`, también a través de componentes con DOM propio. */
const holds = (outer, node) => {
  for (let at = node; at; at = upper(at)) if (at === outer) return true;
  return false;
};
const byRef = ref => {
  const element = globalThis.__trexRefs?.get(ref);
  return element?.isConnected ? element : null;
};
const refOf = element => {
  const refs = globalThis.__trexRefs ??= new Map(), ids = globalThis.__trexIds ??= new WeakMap();
  let ref = ids.get(element);
  if (!ref) {
    globalThis.__trexSeq = (globalThis.__trexSeq || 0) + 1;
    ref = `ref_${globalThis.__trexSeq}`;
    ids.set(element, ref);
  }
  refs.set(ref, element);
  return ref;
};
const shown = element => {
  const rect = element.getBoundingClientRect();
  return rect.width >= 1 && rect.height >= 1 && element.checkVisibility({ opacityProperty: true, visibilityProperty: true });
};
/** Casillas, archivos o deslizadores nativos ocultos tras un dibujo propio que sí se ve. */
const veiled = element => element.matches("input[type=checkbox],input[type=radio],input[type=file],input[type=range],input[type=color]")
  && !shown(element) && ([...(element.labels ?? [])].some(shown) || !!element.parentElement && shown(element.parentElement));
/** Los candidatos de siempre y lo que la página pinta como pulsable sin decirlo en el HTML. */
const more = (scope, candidates) => {
  const all = scope.querySelectorAll("*");
  if (all.length > 6000) return scope.querySelectorAll(candidates);
  return Array.from(all).filter(element => element.matches(candidates) || !element.closest(candidates)
    && element.namespaceURI === "http://www.w3.org/1999/xhtml" && element.localName !== "label"
    && getComputedStyle(element).cursor === "pointer" && element.parentElement && getComputedStyle(element.parentElement).cursor !== "pointer"
    && !element.querySelector(candidates));
};
const roleOf = element => {
  const tag = element.localName;
  return element.getAttribute("role") || (tag === "a" ? "link" : tag === "input" ? element.type : tag);
};
const nameOf = element => tidy(element.getAttribute("aria-label")
  || element.getAttribute("aria-labelledby")?.split(/\s+/).map(id => safeText(element.getRootNode().getElementById(id))).filter(Boolean).join(" ")
  || safeText(element.labels?.[0]) || element.getAttribute("placeholder")
  || (element.matches("input,textarea,select") ? element.name : safeText(element)) || element.getAttribute("alt") || element.getAttribute("title"), 80);
const isField = element => element.matches("input,textarea,select");
const valueOf = element => {
  if (element.localName === "select") return tidy(element.selectedOptions?.[0]?.text, 400);
  if (element.type === "file") return [...(element.files ?? [])].map(file => file.name).join(", ");
  return isField(element) ? element.value : element.isContentEditable ? element.innerText.replace(/\n$/, "") : null;
};
const checkedOf = element => element.matches("input[type=checkbox],input[type=radio]") ? element.checked
  : element.hasAttribute("aria-checked") ? element.getAttribute("aria-checked") === "true" : null;
const textOf = element => element.nodeType === 1 && isField(element) ? valueOf(element) : roots(element).map(safeText).join("\n");

/** Un selector CSS que encuentra solo este elemento. Nunca se recorta: uno a medias señala a otro. */
function selectorOf(element) {
  const unique = css => roots(document).reduce((n, root) => n + root.querySelectorAll(css).length, 0) === 1;
  const parts = [];
  for (let at = element; at && at !== document.documentElement; at = at.parentElement) {
    const test = at.getAttribute("data-testid");
    if (test && unique([`[data-testid=${CSS.escape(test)}]`, ...parts].join(" > "))) return [`[data-testid=${CSS.escape(test)}]`, ...parts].join(" > ");
    if (at.id && unique(`#${CSS.escape(at.id)}`)) return [`#${CSS.escape(at.id)}`, ...parts].join(" > ");
    const twins = at.parentElement ? [...at.parentElement.children].filter(other => other.localName === at.localName) : [at];
    parts.unshift(CSS.escape(at.localName) + (twins.length > 1 ? `:nth-of-type(${twins.indexOf(at) + 1})` : ""));
    if (unique(parts.join(" > "))) return parts.join(" > ");
  }
  return parts.join(" > ") || "html";
}
const describe = element => ({ ref: refOf(element), role: roleOf(element), name: nameOf(element) });

const ROLES = { combobox: "select", password: "contraseña", texto: "textbox" };
/** Los elementos que indica el agente: por referencia, por selector CSS o por el nombre que se ve. */
function matching(arg) {
  if (arg.ref) return [byRef(arg.ref)].filter(Boolean);
  if (arg.selector) {
    try { return roots(document).flatMap(root => Array.from(root.querySelectorAll(arg.selector))); }
    catch { throw new Error("El selector CSS no es válido."); }
  }
  if (!arg.name) return [];
  const search = role => collect(0, 200, { mode: "find", query: arg.name, role, veiled, more }).elements;
  let found = search(arg.role);
  if (!found.length && ROLES[arg.role]) found = search(ROLES[arg.role]);
  const exact = found.filter(item => fold(item.name) === fold(arg.name));
  // «find» incluye títulos y secciones. Si hay un control con ese nombre, es el que se busca.
  const list = (exact.length ? exact : found).map(item => byRef(item.ref));
  const controls = arg.role ? list : list.filter(element => !element.matches("h1,h2,h3,h4,h5,h6,main,nav,article,section,dialog"));
  if (list.length) return controls.length ? controls : list;
  if (arg.role) return [];
  // Un texto que no es un control: el elemento más interior que lo contiene.
  const wanted = fold(arg.name);
  const texts = roots(document).flatMap(root => Array.from(root.querySelectorAll("*")))
    .filter(element => !element.matches("script,style,noscript,template") && fold(element.textContent) === wanted && shown(element));
  return texts.filter(element => !texts.some(other => other !== element && element.contains(other)));
}
/** El texto se compara sin saltos de línea y vale el del código aunque el CSS lo ponga en mayúsculas. */
function says(element, wanted) {
  const text = norm(textOf(element)), query = norm(wanted);
  return text.includes(query) || text.toLowerCase().includes(query.toLowerCase())
    && roots(element).some(root => norm((root.body ?? root).textContent).includes(query));
}
const deepest = (x, y) => {
  let hit = document.elementFromPoint(x, y);
  while (hit?.shadowRoot) {
    const inner = hit.shadowRoot.elementFromPoint(x, y);
    if (!inner || inner === hit) break;
    hit = inner;
  }
  return hit;
};
/** Pulsar la etiqueta de un control es pulsar el control. */
const reaches = (element, hit) => {
  if (!hit) return false;
  if (holds(element, hit)) return true;
  for (let at = hit; at; at = upper(at)) if (at.localName === "label") return at.control === element;
  return false;
};
const linesOf = () => roots(document).map(safeText).join("\n").split("\n").map(line => tidy(line)).filter(Boolean).slice(0, 4000);

const api = {
  read(arg) {
    const page = collect(arg.maxChars, arg.limit, { ...arg, veiled, more });
    return { ...page, length: page.noText ? 0 : page.length, status: performance.getEntriesByType("navigation")[0]?.responseStatus || null, ready: document.readyState, width: innerWidth, height: innerHeight, skip: innerWidth < 2 || innerHeight < 2 };
  },
  find(arg) {
    let list = matching(arg);
    const total = list.length, seen = list.filter(element => shown(element) || veiled(element));
    if (seen.length) list = seen;
    else if (total && !arg.any) return { total: 0, hidden: total, matches: [] };
    return { total: list.length, hidden: total - seen.length, matches: list.slice(0, 6).map(describe) };
  },
  place({ ref }) { return { selector: selectorOf(byRef(ref)) }; },
  /** Dónde está ahora, sin mover la página. */
  still({ ref }) {
    const box = byRef(ref)?.getBoundingClientRect();
    if (!box) throw new Error("El elemento ya no existe.");
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  },
  /** Un punto donde el elemento recibe de verdad el puntero. */
  point({ ref, arm }) {
    const element = byRef(ref);
    if (!element) throw new Error("Esa referencia ya no existe. Vuelve a leer la página.");
    if (arm && element.matches(":disabled,[aria-disabled=true]")) throw new Error("El control está desactivado.");
    element.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    let cover = null, spot = null;
    search: for (const node of [element, ...(element.labels ?? [])]) for (const rect of [...node.getClientRects()].slice(0, 6)) {
      if (rect.width < 1 || rect.height < 1) continue;
      for (const [fx, fy] of [[.5, .5], [.2, .5], [.8, .5], [.5, .2], [.5, .8]]) {
        const x = rect.left + rect.width * fx, y = rect.top + rect.height * fy;
        if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
        const hit = deepest(x, y);
        if (reaches(element, hit)) { spot = { x, y }; break search; }
        cover ??= hit;
      }
    }
    if (!spot) {
      if (!cover) throw new Error("El elemento queda fuera de la vista y no se puede llevar a ella.");
      if (holds(cover, element)) throw new Error("El elemento no recibe el puntero (pointer-events o recorte del CSS).");
      throw new Error(`El elemento está cubierto por ${roleOf(cover)} «${tidy(nameOf(cover) || cover.className, 50)}» (${refOf(cover)}).`);
    }
    if (arm) {
      globalThis.__trexArm?.stop();
      const state = { landed: false, stop: () => { for (const type of types) removeEventListener(type, listen, true); } };
      const types = ["pointerdown", "mousedown", "touchstart", "click"];
      const listen = event => { if (event.isTrusted && event.composedPath().some(node => node === element || node.localName === "label" && node.control === element)) state.landed = true; };
      for (const type of types) addEventListener(type, listen, true);
      globalThis.__trexArm = state;
    }
    const view = window === top && globalThis.visualViewport;
    return { ...spot, view: view ? { scale: view.scale, x: view.offsetLeft, y: view.offsetTop } : null };
  },
  /** ¿Llegó el puntero? `null` si la página ya es otra: entonces sí hizo algo. */
  landed() {
    const state = globalThis.__trexArm;
    globalThis.__trexArm = null;
    state?.stop();
    return { landed: state ? state.landed : null };
  },
  view() {
    const view = globalThis.visualViewport;
    return { scale: view?.scale ?? 1, x: view?.offsetLeft ?? 0, y: view?.offsetTop ?? 0, url: location.href, title: document.title, ready: document.readyState,
      status: performance.getEntriesByType("navigation")[0]?.responseStatus || null };
  },
  field({ ref }) {
    const element = byRef(ref), info = element && fieldInfo(ref);
    if (!info) throw new Error("Ese campo ya no existe. Vuelve a leer la página.");
    if (info.disabled) throw new Error("El campo está desactivado.");
    if (info.readOnly) throw new Error("El campo es de solo lectura.");
    return { kind: info.kind, type: info.type, value: valueOf(element), secret: info.type === "password" };
  },
  focus({ ref, append }) {
    const element = byRef(ref);
    if (!element) throw new Error("Ese campo ya no existe. Vuelve a leer la página.");
    if (!append) { if (!focusRef(ref)) throw new Error("El campo no recibió el foco."); return { focused: true }; }
    element.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    element.focus();
    if (element.getRootNode().activeElement !== element) throw new Error("El elemento no recibió el foco.");
    if (element.isContentEditable) { const selection = getSelection(); selection.selectAllChildren(element); selection.collapseToEnd(); }
    else try { element.setSelectionRange(element.value.length, element.value.length); } catch { /* campos sin cursor */ }
    return { focused: true };
  },
  assign({ ref, text }) {
    const done = setValue(ref, text), element = byRef(ref);
    return { done: !!done, value: element?.value ?? "" };
  },
  choose({ ref, text }) {
    const element = byRef(ref);
    if (element?.localName !== "select") throw new Error("No es un desplegable <select>. Ábrelo con click y pulsa su opción.");
    if (element.disabled) throw new Error("El campo está desactivado.");
    const options = [...element.options], pick = test => options.findIndex(option => !option.disabled && test(option));
    let index = pick(option => option.value === text);
    if (index < 0) index = pick(option => norm(option.text) === norm(text));
    if (index < 0) index = pick(option => fold(option.text) === fold(text));
    if (index < 0) throw new Error(`Esa opción no existe. Hay ${options.slice(0, 20).map(option => `«${tidy(option.text, 40)}»`).join(", ")}.`);
    return { value: chooseOption(ref, index) };
  },
  /** Cómo quedó el elemento tras actuar. */
  state({ ref }) {
    const element = byRef(ref);
    if (!element) return { gone: true };
    const value = valueOf(element), attr = name => element.getAttribute(name);
    return { value: element.type === "password" ? "•".repeat(value.length) : value, raw: value, checked: checkedOf(element),
      expanded: attr("aria-expanded"), selected: attr("aria-selected"), pressed: attr("aria-pressed"), invalid: attr("aria-invalid"),
      problem: isField(element) && element.willValidate && !element.validity.valid ? tidy(element.validationMessage) : null };
  },
  rect({ ref }) {
    const element = byRef(ref);
    if (!element) throw new Error("Esa referencia ya no existe. Vuelve a leer la página.");
    element.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    const box = element.getBoundingClientRect();
    if (box.width < 1 || box.height < 1) throw new Error("El elemento no se ve.");
    return { x: box.x, y: box.y, width: box.width, height: box.height };
  },
  check(arg) {
    const target = arg.ref || arg.selector || arg.name;
    const nodes = target ? matching(arg) : document.body ? [document.body] : [];
    const seen = target ? nodes.filter(node => shown(node) || veiled(node)) : nodes;
    const wants = node => (!arg.contains || (target ? says(node, arg.contains) : says(document, arg.contains)))
      && (arg.value == null || norm(valueOf(node)) === norm(arg.value) || node.localName === "select" && node.value === arg.value)
      && (arg.checked == null || checkedOf(node) === arg.checked)
      && (arg.enabled == null || node.matches(":disabled,[aria-disabled=true]") !== arg.enabled);
    const first = seen[0] ?? nodes[0];
    const facts = [];
    if (target && !nodes.length) facts.push("no existe");
    else if (!seen.length) facts.push("existe pero no se ve");
    else {
      if (seen.length > 1) facts.push(`${seen.length} visibles`);
      if (arg.value != null || isField(first)) facts.push(`valor «${tidy(first.type === "password" ? "•".repeat(first.value.length) : valueOf(first))}»`);
      if (arg.checked != null) facts.push(checkedOf(first) == null ? "no es una casilla" : checkedOf(first) ? "marcado" : "sin marcar");
      if (arg.enabled != null) facts.push(first.matches(":disabled,[aria-disabled=true]") ? "desactivado" : "activo");
      if (!isField(first)) facts.push(`texto «${tidy(textOf(target ? first : document))}»`);
    }
    return { total: nodes.length, seen: seen.length, pass: seen.filter(wants).length, actual: facts.join(" · "), url: location.href };
  },
  inspect({ x, y }) {
    const hit = deepest(x, y);
    if (!hit) throw new Error("Fuera de la página.");
    return { ...describe(hit), selector: selectorOf(hit) };
  },
  /** Antes de actuar: qué se lee y desde cuándo está quieta la página. */
  watch() {
    watchChanges();
    globalThis.__trexLines = linesOf();
    return {};
  },
  quiet() { return { quiet: changesQuiet(), ready: document.readyState }; },
  report() {
    const before = globalThis.__trexLines, change = changesReport([]);
    globalThis.__trexLines = null;
    if (!before || !change) return { fresh: true, url: location.href, title: document.title };
    const after = linesOf(), count = list => { const map = new Map(); for (const line of list) map.set(line, (map.get(line) ?? 0) + 1); return map; };
    const minus = (list, other) => { const left = count(other); return list.filter(line => { const n = left.get(line) ?? 0; left.set(line, n - 1); return n <= 0; }); };
    const added = minus(after, before), removed = minus(before, after);
    return { url: location.href, title: document.title, added: added.slice(0, 8), moreAdded: Math.max(0, added.length - 8),
      removed: removed.slice(0, 4), moreRemoved: Math.max(0, removed.length - 4), restyled: change.rects.length, scrolled: change.scrolled ? change.scrollY : null, focus: change.focus };
  },
  /** Fallos de calidad que se pueden medir. Lo que no se puede medir se cuenta aparte. */
  audit(arg) {
    const root = document.documentElement, everything = roots(document).flatMap(scope => Array.from(scope.querySelectorAll("*")));
    const over = root.scrollWidth - root.clientWidth;
    const clipped = element => { for (let at = element.parentElement; at && at !== document.body; at = at.parentElement) if (getComputedStyle(at).overflowX !== "visible") return true; return false; };
    const wide = over <= 1 ? [] : everything.filter(element => { const box = element.getBoundingClientRect(); return box.width > 0 && box.right + scrollX > root.clientWidth + 1 && !clipped(element); });
    const overflow = { by: Math.max(0, over > 1 ? over : 0), width: root.clientWidth,
      items: wide.filter(element => !wide.some(other => other !== element && element.contains(other))).slice(0, 5).map(element => ({ ...describe(element), selector: selectorOf(element), right: Math.round(element.getBoundingClientRect().right + scrollX) })) };
    if (arg.only === "overflow") return { overflow };
    const pixel = new OffscreenCanvas(1, 1).getContext("2d", { willReadFrequently: true }), colors = new Map();
    const rgba = css => {
      if (!colors.has(css)) { pixel.clearRect(0, 0, 1, 1); pixel.fillStyle = "#000"; pixel.fillStyle = css; pixel.fillRect(0, 0, 1, 1); const d = pixel.getImageData(0, 0, 1, 1).data; colors.set(css, [d[0], d[1], d[2], d[3] / 255]); }
      return colors.get(css);
    };
    const blend = (top, under) => top.slice(0, 3).map((c, i) => c * top[3] + under[i] * (1 - top[3]));
    const light = rgb => { const [r, g, b] = rgb.map(c => { c /= 255; return c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4; }); return .2126 * r + .7152 * g + .0722 * b; };
    const hex = rgb => `#${rgb.map(c => Math.round(c).toString(16).padStart(2, "0")).join("")}`;
    const dark = getComputedStyle(root).colorScheme.trim() === "dark" || matchMedia("(prefers-color-scheme: dark)").matches && /\bdark\b/.test(getComputedStyle(root).colorScheme);
    /** El color que queda detrás de un texto, o null si hay una imagen, un degradado o transparencia. */
    const behind = element => {
      const layers = [];
      for (let at = element; at; at = upper(at)) {
        if (at.nodeType !== 1) continue;
        const style = getComputedStyle(at);
        if (Number(style.opacity) < 1 || style.mixBlendMode !== "normal" || style.filter !== "none") return null;
        if (style.backgroundClip === "text") return null;
        const color = rgba(style.backgroundColor);
        if (style.backgroundImage !== "none" && color[3] < 1 || style.backgroundImage !== "none") return null;
        layers.push(color);
        if (color[3] === 1) break;
      }
      return layers.reverse().reduce((under, layer) => blend(layer, under), dark ? [18, 18, 18] : [255, 255, 255]);
    };
    const contrast = new Map(); let measured = 0, unmeasured = 0;
    for (const element of everything) {
      if (measured > 3000) break;
      if (element.matches("script,style,noscript,option,title") || ![...element.childNodes].some(node => node.nodeType === 3 && node.data.trim())) continue;
      if (!shown(element) || element.closest(":disabled,[aria-disabled=true],[aria-hidden=true],svg")) continue;
      const style = getComputedStyle(element), back = behind(element), ink = rgba(style.color);
      if (!back || !ink[3]) { unmeasured++; continue; }
      measured++;
      const front = blend(ink, back), a = light(front), b = light(back), ratio = (Math.max(a, b) + .05) / (Math.min(a, b) + .05);
      const size = parseFloat(style.fontSize), need = size >= 24 || size >= 18.66 && Number(style.fontWeight) >= 700 ? 3 : 4.5;
      if (ratio >= need - .005) continue;
      const key = `${hex(front)} ${hex(back)} ${need}`, seen = contrast.get(key);
      if (seen) seen.count++;
      else contrast.set(key, { ref: refOf(element), text: tidy(safeText(element), 50), ratio: Math.floor(ratio * 100) / 100, need, front: hex(front), back: hex(back), count: 1 });
    }
    // El nombre que oye quien usa un lector de pantalla. Un placeholder desaparece al escribir.
    const spoken = element => tidy(element.getAttribute("aria-label") || element.getAttribute("aria-labelledby")?.split(/\s+/).map(id => element.getRootNode().getElementById(id)?.textContent).join(" ")
      || [...(element.labels ?? [])].map(label => label.textContent).join(" ") || element.getAttribute("title"));
    const usable = element => (shown(element) || veiled(element)) && !element.closest("[aria-hidden=true],[inert]");
    const inner = element => tidy(element.textContent) || [...element.querySelectorAll("img[alt],[aria-label],svg title")].some(node => node.getAttribute("alt") || node.getAttribute("aria-label") || node.textContent);
    const take = list => ({ total: list.length, items: list.slice(0, 8).map(element => ({ ...describe(element), selector: selectorOf(element) })) });
    const fields = everything.filter(element => element.matches("input:not([type=hidden],[type=submit],[type=button],[type=reset],[type=image]),textarea,select,[role=textbox],[role=combobox]") && usable(element) && !spoken(element));
    const buttons = everything.filter(element => element.matches("button,a[href],[role=button],[role=link],input[type=image]") && usable(element) && !spoken(element) && !inner(element) && !element.getAttribute("alt"));
    const images = everything.filter(element => element.localName === "img" && !element.hasAttribute("alt") && !element.closest("[aria-hidden=true]") && element.getAttribute("role") !== "presentation");
    const broken = everything.filter(element => element.localName === "img" && element.complete && element.currentSrc && !element.naturalWidth);
    const small = !arg.touch ? [] : everything.filter(element => {
      if (!element.matches("button,a[href],input:not([type=hidden]),select,[role=button],[role=tab],[role=switch],[role=checkbox]") || !shown(element) || getComputedStyle(element).display === "inline") return false;
      const box = (element.labels?.[0] ?? element).getBoundingClientRect();
      return box.width < 24 || box.height < 24;
    });
    const ids = new Map();
    for (const element of document.querySelectorAll("[id]")) ids.set(element.id, (ids.get(element.id) ?? 0) + 1);
    const page = [];
    if (window === top) {
      if (!root.lang) page.push("Falta el idioma en <html lang>.");
      if (!document.title.trim()) page.push("La página no tiene título.");
      if (!document.querySelector("meta[name=viewport]")) page.push("Falta <meta name=viewport>: en un móvil se verá en miniatura.");
      if (!everything.some(element => element.matches("h1,[role=heading][aria-level='1']"))) page.push("No hay un título principal <h1>.");
    }
    for (const [id, count] of ids) if (count > 1 && page.length < 8) page.push(`El id «${tidy(id, 40)}» se repite ${count} veces.`);
    return { overflow, contrast: { total: [...contrast.values()].reduce((n, item) => n + item.count, 0), items: [...contrast.values()].sort((a, b) => a.ratio - b.ratio).slice(0, 10), measured, unmeasured },
      fields: take(fields), buttons: take(buttons), images: take(images), broken: take(broken), small: take(small), page, skip: innerWidth < 2 };
  },
};
/** Las referencias se numeran para toda la pestaña: `seed` es la última que conoce trex. */
globalThis.__trexLab = (kind, arg, seed) => {
  globalThis.__trexSeq = Math.max(globalThis.__trexSeq || 0, seed);
  let value = null, error = null;
  try { value = api[kind](arg); } catch (err) { error = String(err?.message ?? err); }
  return { value, error, sequence: globalThis.__trexSeq };
};
