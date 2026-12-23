/** Datos de presentación. El agente nunca aporta marcado, selectores, rutas ni acciones. */
const icons = ["sources", "write", "review", "web", "mail", "code", "build", "test", "launch", "data", "idea", "decision",
  "claude", "antigravity", "terminal", "chip", "browser", "panel", "result"] as const;
const colors = ["mint", "gold", "blue", "rose", "violet"] as const;
export type PlanIcon = typeof icons[number];
export type PlanColor = typeof colors[number];
export type PlanStep = {
  label: string;
  detail: string;
  caption: string;
  owner: string;
  icon: PlanIcon;
  color: PlanColor;
};
export type PlanLink = { from: number; to: number; label: string; bidirectional?: boolean };
export type VisualPlan = { title: string; headline: string; steps: PlanStep[]; links: PlanLink[]; focus: number };
const MAX_SOURCE = 20_000, MAX_STEPS = 16, MAX_LINKS = 32;

/** Ayuda de presentación común a los cuatro agentes. No cambia el modo de trabajo. */
export const PLAN_DIAGRAM_INSTRUCTIONS = [
  "Plans/flows/architecture: trex-map JSON fence {title,headline?,focus?,steps:[{label,detail,owner?,caption?,icon?,color?}],links?:[[from,to,label?]]}.",
  `2-${MAX_STEPS} steps, 1-based, default sequential.`,
].join(" ");

const record = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const text = (v: unknown) => typeof v === "string" ? v.trim() : "";
const stepNumber = (v: unknown, count: number): v is number =>
  typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= count;

const hints: [RegExp, PlanIcon][] = [
  [/^claude( code)?$/, "claude"],
  [/^antigravity$/, "antigravity"],
  [/^(trex cli|terminal)$/, "terminal"],
  [/^(controlador|coordinador|controller|procesador|cpu|rust)\b/, "chip"],
  [/^(memoria|memory)\b/, "data"],
  [/^(proyectos|projects)\b/, "sources"],
  [/^(tareas|seguimiento de tareas)\b/, "test"],
  [/^(chromium|chrome|navegador)\b/, "browser"],
  [/^panel\b/, "panel"],
  [/^(resultados?|results?)\b/, "result"],
  [/^skills?$/, "launch"],
  [/revis|valida|approv|aproba|aprueba|review|verific/, "review"],
  [/correo|boletín|mail|newsletter/, "mail"],
  [/publica|web|sitio|browser/, "web"],
  [/redact|escrib|borrador|document|draft|writ/, "write"],
  [/fuente|investig|source|research|anali/, "sources"],
  [/prueb|test|ensay/, "test"],
  [/implement|código|code|program/, "code"],
  [/dato|data|almacen|migr/, "data"],
  [/deploy|despl|lanz|launch|entreg/, "launch"],
  [/diseñ|idea|plan|defin/, "idea"],
];

function makeStep(v: Record<string, unknown>, i: number, count: number): PlanStep | null {
  const label = text(v.label);
  if (!label || label.length > 160) return null;
  const icon = icons.find(k => k === v.icon) ?? hints.find(([re]) => re.test(label.toLowerCase()))?.[1]
    ?? (i === 0 ? "idea" : i === count - 1 ? "launch" : "build");
  const color = colors.find(k => k === v.color) ?? (["decision", "review", "test"].includes(icon) ? "gold"
    : /^skills?$/i.test(label) || icon === "terminal" ? "violet"
    : icon === "claude" ? "rose"
    : ["web", "browser", "panel", "antigravity", "mail", "launch"].includes(icon) || i === count - 1 ? "blue" : "mint");
  return { label, icon, color, detail: text(v.detail), caption: text(v.caption), owner: text(v.owner) };
}

/** El formato externo numera las etapas desde 1, igual que la interfaz. */
export function parseVisualPlan(source: string): VisualPlan | null {
  if (source.length > MAX_SOURCE) return null;
  let input: unknown;
  try { input = JSON.parse(source); } catch { return null; }
  if (!record(input) || !Array.isArray(input.steps)) return null;
  const count = input.steps.length;
  if (count < 2 || count > MAX_STEPS) return null;
  const steps: PlanStep[] = [];
  for (const item of input.steps) {
    const step = record(item) ? makeStep(item, steps.length, count) : null;
    if (!step) return null;
    steps.push(step);
  }
  const links: PlanLink[] = [];
  if (input.links === undefined) {
    for (let i = 1; i < count; i++) links.push({ from: i - 1, to: i, label: "" });
  } else {
    if (!Array.isArray(input.links) || !input.links.length || input.links.length > MAX_LINKS) return null;
    for (const link of input.links) {
      if (!Array.isArray(link) || link.length < 2 || link.length > 3) return null;
      const [from, to, label] = link;
      if (!stepNumber(from, count) || !stepNumber(to, count) || from === to || (label !== undefined && typeof label !== "string")) return null;
      links.push({ from: from - 1, to: to - 1, label: text(label) });
    }
  }
  const title = text(input.title) || "Plan de trabajo";
  return { title, headline: text(input.headline) || title, steps, links, focus: stepNumber(input.focus, count) ? input.focus - 1 : 0 };
}

export function planDestinations(plan: VisualPlan, index: number): PlanLink[] {
  return plan.links.flatMap(link => {
    if (link.from === index) return [link];
    if (link.bidirectional && link.to === index) return [{ ...link, from: index, to: link.from }];
    return [];
  });
}

/** Solo enlazar menciones inequívocas de vecinos del mapa. El texto del
 * agente sigue siendo texto plano, también cuando contiene signos o HTML. */
export function planMentions(plan: VisualPlan, active: number, text: string) {
  const names = new Map<string, number>();
  for (const { from, to } of plan.links) {
    if (from !== active && to !== active) continue;
    const i = from === active ? to : from;
    const name = plan.steps[i].label.toLowerCase();
    if (name.length > 1) names.set(name, names.has(name) && names.get(name) !== i ? -1 : i);
  }
  const parts: { text: string; stage?: number }[] = [];
  const keys = [...names.keys()].sort((a, b) => b.length - a.length);
  if (!keys.length || !text) return [{ text }];
  const pattern = keys.map(key => key.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
  const matches = new RegExp("(?<![\\p{L}\\p{N}_])(?:" + pattern + ")(?![\\p{L}\\p{N}_])", "giu");
  let pos = 0;
  for (const m of text.matchAll(matches)) {
    const stage = names.get(m[0].toLowerCase());
    if (stage === undefined || stage < 0) continue;
    names.delete(m[0].toLowerCase());
    if (pos < m.index) parts.push({ text: text.slice(pos, m.index) });
    parts.push({ text: m[0], stage });
    pos = m.index + m[0].length;
  }
  if (pos < text.length) parts.push({ text: text.slice(pos) });
  return parts;
}

/** Solo se convierte si se entiende el bloque entero. Los estilos, subgrafos
 * y diagramas especializados conservan su representación Mermaid. */
export function mermaidPlan(source: string): VisualPlan | null {
  if (source.length > MAX_SOURCE) return null;
  const lines = source.trim().split(/\r?\n/).map(line => line.trim()).filter(line => line && !/^%%(?!\{)/.test(line));
  const head = /^(?:flowchart|graph)\s+(?:TD|TB|LR|RL|BT)\s*(?:;|$)/i.exec(lines[0] ?? "");
  if (!head) return null;
  lines[0] = lines[0].slice(head[0].length).trim();
  const ids = new Map<string, number>();
  const nodes: { label: string; icon?: PlanIcon }[] = [];
  const links: PlanLink[] = [];
  // Leer los separadores solo fuera de las etiquetas. Una línea puede
  // contener varias sentencias y cada extremo puede agrupar nodos con &.
  for (const raw of lines) {
    let line = raw, label = "", bidirectional = false;
    let previous: number[] = [];
    while (line) {
      const group: number[] = [];
      for (;;) {
        const match = /^([\p{L}\p{N}_]+(?:-[\p{L}\p{N}_]+)*)\s*(?:\[("[^"]*"|[^\[\]]+)\]|\(("[^"]*"|[^()]+)\)|\{("[^"]*"|[^{}]+)\})?/u.exec(line);
        if (!match) return null;
        const [, id, box, round, choice] = match;
        const rawLabel = box ?? round ?? choice;
        const value = rawLabel?.trim().replace(/^"([^"]*)"$/, "$1").replace(/<br\s*\/?>/gi, " ").trim();
        if (rawLabel && (!value || /[<>`]/.test(value))) return null;
        const index = ids.get(id) ?? nodes.length;
        if (index >= MAX_STEPS || group.includes(index)) return null;
        if (value || !ids.has(id)) nodes[index] = { label: value ?? id, icon: choice ? "decision" : undefined };
        ids.set(id, index);
        group.push(index);
        line = line.slice(match[0].length).trim();
        if (!line.startsWith("&")) break;
        line = line.slice(1).trim();
      }
      for (const from of previous) for (const to of group) {
        if (from === to || links.length >= MAX_LINKS) return null;
        links.push(bidirectional ? { from, to, label, bidirectional } : { from, to, label });
      }
      if (!line || line.startsWith(";")) {
        previous = [];
        line = line.slice(1).trim();
        continue;
      }
      const arrow = /^<?(?:-->\s*(?:\|([^|]+)\|)?|--\s+(\S(?:.*?\S)?)\s+-->)/.exec(line);
      if (!arrow) return null;
      label = (arrow[1] ?? arrow[2] ?? "").trim().replace(/^"([^"]*)"$/, "$1");
      bidirectional = arrow[0].startsWith("<");
      previous = group;
      line = line.slice(arrow[0].length).trim();
      if (!line) return null;
    }
  }
  const steps: PlanStep[] = [];
  for (const [i, node] of nodes.entries()) {
    const step = makeStep(node, i, nodes.length);
    if (!step || !links.some(({ from, to }) => i === from || i === to)) return null;
    steps.push(step);
  }
  const title = "Diagrama de flujo";
  return links.length ? { title, headline: title, steps, links, focus: 0 } : null;
}

/** Se prioriza el orden del plan para abrir los ciclos. Un enlace a una etapa
 * anterior también puede ser una entrada (p. ej. A → B ← C en Mermaid). */
export function planLevels(plan: VisualPlan): number[][] {
  const parents = plan.steps.map(() => new Set<number>());
  for (const { from, to } of plan.links) if (from < to) parents[to].add(from);
  for (const { from, to } of plan.links) {
    if (from < to) continue;
    const ancestors = new Set(parents[from]);
    for (const node of ancestors) parents[node].forEach(p => ancestors.add(p));
    if (!ancestors.has(to)) parents[to].add(from);
  }
  const depth: number[] = [];
  const rank = (i: number): number => depth[i] ??= Math.max(0, ...Array.from(parents[i], p => rank(p) + 1));
  const levels: number[][] = [];
  plan.steps.forEach((_, i) => (levels[rank(i)] ??= []).push(i));
  return levels;
}
