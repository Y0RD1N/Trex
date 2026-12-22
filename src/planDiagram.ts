/** Datos de presentación. El agente nunca aporta marcado, selectores, rutas ni acciones. */
const icons = ["sources", "write", "review", "web", "mail", "code", "build", "test", "launch", "data", "idea", "decision"] as const;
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
export type PlanLink = { from: number; to: number; label: string };
export type VisualPlan = { title: string; headline: string; steps: PlanStep[]; links: PlanLink[]; focus: number };
const MAX_SOURCE = 20_000, MAX_STEPS = 16, MAX_LINKS = 32;

/** Ayuda de presentación común a los cuatro agentes. No cambia el modo de trabajo. */
export const PLAN_DIAGRAM_INSTRUCTIONS = [
  "Visual plans: trex-map fence, JSON {title,headline?,focus?,steps:[{label,detail,owner?,caption?,icon?,color?}],links?:[[from,to,label?]]}.",
  `2-${MAX_STEPS} steps, 1-based, default sequential.`,
].join(" ");

const record = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const text = (v: unknown) => typeof v === "string" ? v.trim() : "";
const stepNumber = (v: unknown, count: number): v is number =>
  typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= count;

const hints: [RegExp, PlanIcon][] = [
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
    : ["web", "mail", "launch"].includes(icon) || i === count - 1 ? "blue" : "mint");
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

/**
 * Compatibilidad con flujos lineales y bifurcaciones sencillas del historial.
 * Solo se convierte si se entiende el bloque entero. Mermaid sigue siendo
 * responsable de estilos, subgrafos, otras formas de flecha y otros diagramas.
 */
export function mermaidPlan(source: string): VisualPlan | null {
  if (source.length > MAX_SOURCE) return null;
  const lines = source.trim().split(/\r?\n/);
  const head = lines.shift()?.trim();
  if (!head || !/^(?:flowchart|graph)\s+(?:TD|TB|LR|RL|BT)\s*;?$/i.test(head)) return null;
  const nodes = new Map<string, { label: string; icon?: PlanIcon }>();
  const edges: [string, string, string][] = [];
  // No se descartan etiquetas ni se interpretan directivas HTML.
  for (const raw of lines) {
    let line = raw.trim().replace(/;$/, "").trim();
    if (!line || line.startsWith("%%") && !line.startsWith("%%{")) continue;
    let previous = "", label = "";
    for (;;) {
      const match = /^([a-zA-Z_]\w*(?:-\w+)*)\s*(?:\[([^\[\]]+)\]|\(([^()]+)\)|\{([^{}]+)\})?/.exec(line);
      if (!match) return null;
      const [, id, box, round, choice] = match;
      const rawLabel = box ?? round ?? choice;
      const value = rawLabel?.trim().replace(/^"([^"]*)"$/, "$1").replace(/<br\s*\/?>/gi, " ").trim();
      if (rawLabel && (!value || /[<>`]/.test(value))) return null;
      if (value || !nodes.has(id)) nodes.set(id, { label: value ?? id, icon: choice ? "decision" : undefined });
      if (previous) edges.push([previous, id, label]);
      if (nodes.size > MAX_STEPS || edges.length > MAX_LINKS) return null;
      line = line.slice(match[0].length).trim();
      if (!line) break;
      const arrow = /^(?:-->\s*(?:\|([^|]+)\|)?|--\s+(.+?)\s+-->)/.exec(line);
      if (!arrow) return null;
      label = (arrow[1] ?? arrow[2] ?? "").trim().replace(/^"([^"]*)"$/, "$1");
      previous = id;
      line = line.slice(arrow[0].length).trim();
    }
  }
  const ids = [...nodes.keys()];
  if (!edges.length || ids.some(id => !edges.some(([a, b]) => id === a || id === b))) return null;
  return parseVisualPlan(JSON.stringify({
    title: "Diagrama de flujo", steps: [...nodes.values()],
    links: edges.map(([a, b, label]) => [ids.indexOf(a) + 1, ids.indexOf(b) + 1, label]),
  }));
}

/** Un nivel por dependencia. Las vueltas no deben empujar el destino hacia delante. */
export function planLevels(plan: VisualPlan): number[][] {
  const depth = plan.steps.map(() => 0);
  for (let i = 0; i < depth.length; i++) {
    for (const { from, to } of plan.links) {
      if (from === i && to > i) depth[to] = Math.max(depth[to], depth[i] + 1);
    }
  }
  const levels: number[][] = [];
  depth.forEach((d, i) => (levels[d] ??= []).push(i));
  return levels;
}
