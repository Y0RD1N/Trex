// Funciones compartidas por las operaciones del mundo aislado.
export function sensitive(element) {
  const PAYMENT = [/card.?(num|no\b)/i, /cardnumber/i, /\b(cvc|cvv2?|csc)\b/i, /security.?code/i, /n[uú]mero de (la )?tarjeta/i,
    /c[oó]digo de seguridad/i, /\bcc.?(num|number|exp|csc|cvv|cvc)/i, /(card|tarjeta).?(exp|caducidad|vencimiento)/i, /\b(iban|otp)\b/i];
  const PAYMENT_HOSTS = /(^|\.)(stripe\.com|stripe\.network|paypal\.com|paypalobjects\.com|braintreegateway\.com|braintree-api\.com|adyen\.com|adyenpayments\.com|checkout\.com|squareup\.com|squarecdn\.com|klarna\.com|mercadopago\.com|redsys\.es|worldpay\.com|authorize\.net|recurly\.com|chargebee\.com)$/i;
  const tag = element.tagName;
  if (tag === "IFRAME" || tag === "FRAME" || tag === "EMBED" || tag === "OBJECT") {
    if (/\bpayment\b/i.test(element.getAttribute("allow") ?? "")) return true;
    try { return PAYMENT_HOSTS.test(new URL(element.getAttribute("src") || element.getAttribute("data") || "", location.href).hostname); } catch { return false; }
  }
  if (tag === "INPUT" && element.type === "password") return true;
  const autocomplete = String(element.getAttribute("autocomplete") ?? "").toLowerCase().split(/\s+/);
  if (autocomplete.some(token => token.startsWith("cc-")) || ["one-time-code", "current-password", "new-password"].some(token => autocomplete.includes(token))) return true;
  if (!element.matches("input,textarea,select,[contenteditable],[role=textbox]")) return false;
  const names = [element.getAttribute("name"), element.id, element.labels?.[0]?.innerText, element.getAttribute("aria-label"), element.getAttribute("placeholder")].filter(Boolean).join(" ");
  return /\b(password|passcode|contraseña|verification code|código de verificación)\b/i.test(names) || PAYMENT.some(pattern => pattern.test(names));
}

export function roots(root) {
  const list = [root];
  for (const scope of list) {
    if (scope.shadowRoot) list.push(scope.shadowRoot);
    for (const el of scope.querySelectorAll("*")) if (el.shadowRoot) list.push(el.shadowRoot);
  }
  return list;
}

// No copiar texto de editores sensibles ni las opciones de controles de pago.
export function safeText(scope) {
  const node = scope === document ? document.body : scope;
  if (!node) return "";
  const fields = "input,textarea,select,[contenteditable],[role=textbox],[autocomplete]";
  const owner = node.closest?.(fields);
  if (owner && sensitive(owner)) return "";
  if (node.innerText != null && !Array.from(node.querySelectorAll("textarea,select,[contenteditable],[role=textbox],[autocomplete]:not(input)")).some(sensitive)) return node.innerText;
  const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
  const lines = [];
  while (walker.nextNode()) {
    const parent = walker.currentNode.parentElement;
    if (!parent || parent.closest("script,style,noscript,textarea,select") || !parent.getClientRects().length) continue;
    const field = parent.closest(fields);
    if (field && sensitive(field) || getComputedStyle(parent).visibility === "hidden") continue;
    lines.push(walker.currentNode.data);
  }
  return lines.join("\n");
}

export function verified(ref, expected) {
  const element = globalThis.__trexRefs?.get(ref);
  if (!element?.isConnected || sensitive(element)) return false;
  if (typeof expected === "boolean") return element.checked === expected;
  if (element.tagName === "SELECT") return element.selectedIndex === expected;
  const actual = element.isContentEditable ? element.innerText : element.value;
  return typeof actual === "string" && actual.replace(/\r\n/g, "\n") === expected.replace(/\r\n/g, "\n");
}

// Devuelve datos con una estructura fija. No se aceptan expresiones ejecutables.
export function extractRows(kind, selector, offset, limit) {
  const defaults = { table: "table", links: "a[href]", list: "li,[role=listitem]", cards: "article,[role=listitem]", text: "main,article,p" };
  if (!Object.hasOwn(defaults, kind)) throw new Error("Formato de extracción desconocido.");
  const clean = el => el ? safeText(el).replace(/\s+/g," ").trim().slice(0, 500) : "";
  const url = el => {
    if (!el || !/^https?:$/.test(el.protocol)) return "";
    const link = new URL(el.href);
    link.username = link.password = "";
    return link.href.slice(0, 1000);
  };
  const scopes = roots(document);
  const nodes = scopes.flatMap(root => Array.from(root.querySelectorAll(selector || defaults[kind])));
  const tables = kind === "table" ? scopes.flatMap(root => Array.from(root.querySelectorAll("table"))) : [];
  const visible = el => el.getClientRects().length && getComputedStyle(el).visibility === "visible" && !el.closest("[aria-hidden=true]");
  const items = [];
  let count = 0, size = 0;
  const add = make => {
    if (count++ < offset || items.length >= limit || size >= 50000) return;
    const row = make();
    items.push(row);
    size += JSON.stringify(row).length;
  };
  for (const el of nodes) {
    if (!visible(el)) continue;
    if (kind === "table") {
      const table = el.closest("table");
      if (!table) continue;
      for (const row of el.rows || [el]) {
        if (row.cells && visible(row)) add(() => ({ table: tables.indexOf(table) + 1,
          header: !!row.querySelector("th"), cells: Array.from(row.cells).filter(visible).slice(0, 60).map(clean) }));
      }
    } else if (kind === "text") add(() => clean(el));
    else add(() => {
      const link = el.matches("a[href]") ? el : el.querySelector("a[href]");
      const item = { text: clean(el) };
      const href = url(link);
      if (href) item.url = href;
      if (kind === "cards") item.title = clean(el.querySelector("h1,h2,h3,h4,[role=heading]"));
      return item;
    });
  }
  return { kind, items, total: count, nextOffset: count > offset + items.length ? offset + items.length : null };
}

// Gesto para controles que escuchan eventos DOM, incluso en segundo plano.
export function gesture(action, ref, toRef, direction) {
  const resolve = id => {
    const el = globalThis.__trexRefs?.get(id);
    if (!el?.isConnected || el.matches(":disabled,[aria-disabled=true]") || sensitive(el)) throw new Error("Control no disponible. Actualiza la lectura.");
    return el;
  };
  const from = resolve(ref);
  from.scrollIntoView({ block: "center", behavior: "instant" });
  if (action === "scroll_container") {
    const horizontal = ["left","right"].includes(direction);
    const max = horizontal ? from.scrollWidth - from.clientWidth : from.scrollHeight - from.clientHeight;
    const before = horizontal ? from.scrollLeft : from.scrollTop;
    if (max <= 0) throw new Error("Este elemento no tiene desplazamiento en ese eje.");
    const step = Math.round((horizontal ? from.clientWidth : from.clientHeight) * 0.85);
    const goal = direction === "top" ? 0 : direction === "bottom" ? max : before + (["up","left"].includes(direction) ? -step : step);
    from.scrollTo({ [horizontal ? "left" : "top"]: goal, behavior: "instant" });
    return `Posición ${horizontal ? from.scrollLeft : from.scrollTop} de ${max}.`;
  }
  const options = el => {
    const box = el.getBoundingClientRect();
    if (!box.width || !box.height) throw new Error("El elemento ya no es visible.");
    return { bubbles:true, cancelable:true, composed:true, view:window, clientX:box.x+box.width/2, clientY:box.y+box.height/2 };
  };
  const mouse = (type, extra) => from.dispatchEvent(new MouseEvent(type, { ...options(from), ...extra }));
  if (action === "hover") {
    mouse("mouseover"); mouse("mouseenter", {bubbles:false}); mouse("mousemove");
    return "Eventos de puntero enviados en segundo plano.";
  }
  if (action === "double_click") {
    for (const detail of [1,2]) {
      mouse("mousedown",{detail}); mouse("mouseup",{detail}); mouse("click",{detail});
      if (!from.isConnected) return "El elemento desapareció durante el gesto. Comprueba el resultado.";
    }
    mouse("dblclick",{detail:2});
    return "Doble clic enviado.";
  }
  const to = resolve(toRef);
  const dataTransfer = new DataTransfer();
  const drag = (el, type) => el.dispatchEvent(new DragEvent(type, { ...options(el), dataTransfer }));
  if (!drag(from,"dragstart")) throw new Error("La página rechazó el inicio del arrastre.");
  try {
    drag(to,"dragenter");
    if (drag(to,"dragover")) throw new Error("El destino no admite soltar elementos HTML.");
    drag(to,"drop");
    return "Eventos de arrastre HTML enviados. Verifica el resultado.";
  } finally {
    if (from.isConnected) drag(from,"dragend");
  }
}

export function downloadLink(ref) {
  const link = globalThis.__trexRefs?.get(ref);
  if (!link?.isConnected || !link.matches("a[href]") || !/^https?:$/.test(link.protocol)) throw new Error("Usa la referencia de un enlace web.");
  return link.href;
}

export async function pdfBytes() {
  if (document.contentType !== "application/pdf" || !/^https?:$/.test(location.protocol)) throw new Error("Abre el PDF en su propia pestaña web.");
  const response = await fetch(location.href, { mode:"same-origin", redirect:"error", signal:AbortSignal.timeout(15000) });
  if (!response.ok || !response.body || !/^application\/pdf\b/i.test(response.headers.get("content-type"))) throw new Error("No se pudo leer este PDF.");
  const reader = response.body.getReader();
  const parts = [];
  let length = 0;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    length += value.length;
    if (length > 8 * 1024 * 1024) { await reader.cancel(); throw new Error("El PDF supera 8 MiB."); }
    for (let i=0; i<value.length; i+=0x4000) parts.push(String.fromCharCode(...value.subarray(i,i+0x4000)));
  }
  return btoa(parts.join(""));
}

export function batchTarget(ref) {
  const el = globalThis.__trexRefs?.get(ref);
  if (!el?.isConnected) return false;
  if (el.matches(":disabled,[aria-disabled=true],input[type=submit],input[type=file],button[type=submit],form button:not([type])")) return false;
  return !/\b(enviar|comprar|pagar|publicar|eliminar|borrar|confirmar|submit|send|purchase|pay|publish|delete|remove|confirm)\b/i.test([el.innerText, el.getAttribute("aria-label"), el.title].join(" "));
}

// Las entradas físicas entre órdenes ceden el control a la persona.
export function manualControl(command) {
  const state = globalThis.__trexManual ??= { installed:false, active:false, interrupted:false };
  if (!state.installed) {
    for (const event of ["pointerdown","keydown","wheel"]) {
      addEventListener(event, input => {
        if (input.isTrusted && !state.active) state.interrupted = true;
      }, true);
    }
    state.installed = true;
  }
  if (command === "resume") state.interrupted = false;
  state.active = command === "begin" && !state.interrupted;
  return state.interrupted;
}
