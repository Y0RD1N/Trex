import { planLevels, type VisualPlan } from "./planDiagram";

type Box = { x: number; y: number; width: number; height: number };
type Tag = { x: number; y: number; width: number; label: string };
type Route = { path: string; arrow: string; back: boolean; tag?: Tag };
export type PlanLayout = { boxes: Box[]; routes: Route[]; height: number; vertical: boolean };

/**
 * Primero distribuimos los niveles en el eje de avance. En una columna
 * estrecha se intercambian ambos ejes, sin encoger los textos ni las flechas.
 * Para grafos densos se muestran los destinos en cada ficha, sin cruces.
 */
export function planMap(plan: VisualPlan, width: number): PlanLayout | null {
  const levels = planLevels(plan);
  const count = levels.length;
  if (width < 240 || count < 2 || count > 6 || levels.some(group => group.length > 2)) return null;
  const rank = (i: number) => levels.findIndex(group => group.includes(i));
  const turns = plan.links.filter(edge => edge.to < edge.from);
  if (turns.length > 1 || turns.some(({ from, to }) => levels[rank(from)].length > 1 || levels[rank(to)].length > 1)) return null;
  const seen = new Set<string>();
  for (const { from, to } of plan.links) {
    if (to > from && rank(to) !== rank(from) + 1) return null;
    const key = from + ":" + to;
    if (seen.has(key)) return null;
    seen.add(key);
    // Evita superponer dos rutas diferentes en una misma bifurcación.
    if (levels[rank(from)].length > 1 && levels[rank(to)].length > 1
      && levels[rank(from)].indexOf(from) !== levels[rank(to)].indexOf(to)) return null;
  }

  const split = levels.some(group => group.length > 1);
  const vertical = width < Math.max(475, 158 * count);
  const turn = turns[0];
  const wrapsSplit = turn && levels.slice(rank(turn.to), rank(turn.from)).some(group => group.length > 1);
  // Una vuelta alrededor de dos ramas necesita un carril exterior.
  if (vertical && wrapsSplit) return null;
  const card = Math.min(184, Math.floor(width / count * .71));
  const breadth = vertical ? width : wrapsSplit ? 392 : split ? 312 : 222;
  const length = vertical ? 36 + count * 78 + (count - 1) * 48 : width;
  const spacing = vertical ? 126 : Math.min(280, (width - card - 42) / (count - 1));
  const middle = breadth / 2 - (turns.length ? (vertical ? 12 : 14) : 0);
  const nodes = plan.steps.map((_, i) => {
    const level = rank(i), group = levels[level];
    const along = (length + (2 * level - count + 1) * spacing) / 2;
    const offset = group.length === 1 ? 0 : group[0] === i ? -1 : 1;
    const across = offset ? (vertical ? width / 2 + offset * Math.min(width * .243, 155) : breadth / 2 + offset * 76) : middle;
    const span = vertical ? 78 : card;
    const size = vertical ? (offset ? Math.min(246, width * .43) : Math.min(300, width * .68)) : 116;
    return { along, across, span, size };
  });
  const point = (a: number, b: number) => vertical ? `${b} ${a}` : `${a} ${b}`;
  const tag = (a: number, b: number, space: number, label: string): Tag =>
    ({ x: vertical ? b : a, y: vertical ? a : b, width: space, label });
  const routes = plan.links.map(({ from, to, label, bidirectional }): Route => {
    const a = nodes[from], b = nodes[to];
    if (to < from) {
      const port = a.across + a.size / 2 + 6;
      const side = breadth - (vertical ? 15 : 28);
      const r = Math.min(14, (side - port) / 2);
      const path = `M${point(a.along, port)} L${point(a.along, side - r)} q${point(0, r)} ${point(-r, r)} `
        + `L${point(b.along + r, side)} q${point(-r, 0)} ${point(-r, -r)} L${point(b.along, port)}`;
      const head = (along: number) => `M${point(along - 4, port + 6)} l${point(4, -6)} ${point(4, 6)}`;
      const arrow = head(b.along) + (bidirectional ? " " + head(a.along) : "");
      const note = vertical ? tag(a.along - 63, side - 36, 88, label) : tag((a.along + b.along) / 2, side, spacing - 48, label);
      return { path, arrow, back: true, tag: label ? note : undefined };
    }

    const start = a.along + a.span / 2 + (bidirectional ? 7 : 4), end = b.along - b.span / 2 - 7, mid = (start + end) / 2;
    const delta = b.across - a.across, sign = Math.sign(delta);
    const r = Math.min(12, (end - start) / 2, Math.abs(delta) / 2);
    let path = `M${point(start, a.across)} `;
    if (delta) {
      path += `L${point(mid - r, a.across)} q${point(r, 0)} ${point(r, sign * r)} `
        + `L${point(mid, b.across - sign * r)} q${point(0, sign * r)} ${point(r, sign * r)} `;
    }
    path += `L${point(end, b.across)}`;
    const arrow = `M${point(end - 6, b.across - 4)} l${point(6, 4)} ${point(-6, 4)}`
      + (bidirectional ? ` M${point(start + 6, a.across - 4)} l${point(-6, 4)} ${point(6, 4)}` : "");
    const destinationSplit = levels[rank(to)].length === 2;
    const side = destinationSplit ? b.across : a.across;
    const siblings = plan.links.filter(edge => edge.from === from && edge.to > from);
    const shared = siblings.length === 2 && siblings.every(e => e.label === label);
    const opposite = vertical && turn?.label && from === turn.to && to === turn.from;
    // En una bifurcación el espacio libre sobre la ficha central también
    // admite texto. Así las etiquetas no se cortan al estrechar el chat.
    const shift = delta ? (destinationSplit ? -16 : 16) : 0;
    const note = opposite ? tag(mid, middle - 22, Math.min(width * .42, width - 132), label)
      : vertical ? tag(mid, shared ? middle : side, split ? width * .39 : width * .58, label)
      : tag(mid + shift, side + (side > breadth / 2 ? 19 : -19), spacing - card - 6 + 2 * Math.abs(shift), label);
    return { path, arrow, back: false, tag: label && (!shared || to === siblings[0].to) ? note : undefined };
  });
  const boxes = nodes.map(({ along, across, size, span }) => vertical
    ? { x: across, y: along, width: size, height: span }
    : { x: along, y: across, width: span, height: size });
  return { boxes, routes, vertical, height: vertical ? length : breadth };
}
