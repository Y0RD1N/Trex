// Se ejecuta en un mundo aislado. Ambos argumentos vienen serializados como JSON.
(kind, arg) => {
  const clean = (s, limit = 160) => String(s ?? "").replace(/\s+/g, " ").trim().slice(0, limit);
  const visible = el => !!el?.getClientRects().length && getComputedStyle(el).visibility !== "hidden";
  function selector(el) {
    const parts = [];
    for (let e = el; e && e !== document.documentElement; e = e.parentElement) {
      if (e.id) { parts.unshift("#" + CSS.escape(e.id)); break; }
      const nth = e.parentElement ? Array.prototype.indexOf.call(e.parentElement.children, e) + 1 : 1;
      parts.unshift(e.localName + ":nth-child(" + nth + ")");
    }
    return parts.join(" > ").slice(0, 420) || "html";
  }
  const describe = el => ({
    tag: el.localName, selector: selector(el), role: el.getAttribute("role"), type: el.type,
    name: clean(el.getAttribute("aria-label") || el.labels?.[0]?.innerText || el.placeholder || el.innerText || el.alt || el.title),
    disabled: !!el.disabled, checked: el.checked,
    options: el.options ? Array.from(el.options).slice(0,30).map(o => [clean(o.value), clean(o.label)]) : undefined,
  });
  const list = arg.selector ? document.querySelectorAll(arg.selector) : [document.body];
  const el = list[0];
  if (kind === "check") {
    const view = Array.from(list).filter(visible);
    const found = view.some(node => !arg.contains || node.innerText?.includes(arg.contains));
    const pass = (arg.hidden ? !found : found) && (!arg.urlContains || location.href.includes(arg.urlContains));
    return { pass, actual: clean(view[0]?.innerText ?? "Sin coincidencias visibles") };
  }
  if (kind === "inspect") {
    const target = document.elementFromPoint(arg.x, arg.y);
    return target ? describe(target) : { error: "Fuera de la página." };
  }
  if (!el) return { error: "No se encontró el elemento." };
  if (kind === "read") {
    const nodes = arg.selector ? list : el.querySelectorAll('a[href],button,input,textarea,select,summary,[role],[contenteditable=true],[tabindex]');
    const items = Array.from(nodes).slice(0, 800).filter(visible).slice(0, 60);
    return { title: clean(document.title), path: clean(location.pathname), ready: document.readyState,
      text: clean(el.innerText, 5500), count: nodes.length, items: items.map(describe) };
  }
  if (list.length !== 1 || !arg.selector) return { error: "Indica un selector CSS único." };
  if (!visible(el) || el.disabled) return { error: "El elemento no está disponible." };
  el.scrollIntoView({block:"center", inline:"nearest", behavior:"instant"});
  if (kind === "locate") {
    const box = el.getBoundingClientRect(), x = box.left + box.width/2, y = box.top + box.height/2;
    if (!el.contains(document.elementFromPoint(x,y))) return {error:"El elemento está cubierto."};
    return {x,y};
  }
  if (kind === "select") {
    if (!el.options || !Array.from(el.options).some(o => o.value === arg.text && !o.disabled)) return {error:"Opción no disponible."};
    el.value = arg.text;
    for (const event of ["input","change"]) el.dispatchEvent(new Event(event,{bubbles:true}));
    return {selected:true};
  }
  if (el.readOnly || !(el.isContentEditable || el.matches("input:not([type=file]),textarea"))) return {error:"El campo no se puede editar."};
  el.focus();
  if (el !== document.activeElement) return {error:"El campo no recibió el foco."};
  if (kind === "fill") {
    if (el.isContentEditable) getSelection().selectAllChildren(el);
    else el.select();
  }
  return {focused:true};
}
