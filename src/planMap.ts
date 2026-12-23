import { planLevels, type VisualPlan } from "./planDiagram";

type Box = { x: number; y: number; width: number; height: number; entry: boolean; compact: boolean };
type Tag = { x: number; y: number; width: number; label: string };
type Route = { path: string; arrow: string; back: boolean; tag?: Tag };
export type PlanLayout = { boxes: Box[]; routes: Route[]; width: number; height: number };

const clamp = (n: number, min: number, max: number) => Math.max(min, Math.min(n, max));
const spread = (i: number, count: number) => count < 2 ? 0 : i / (count - 1) - .5;

// Los tramos que no comparten columnas pueden reutilizar el mismo carril.
function lane(tracks: number[][], left: number, right: number) {
  let row = tracks.findIndex(used => used.every(x => x < left || x > right));
  if (row < 0) row = tracks.push([]) - 1;
  for (let x = left; x <= right; x++) tracks[row].push(x);
  return row;
}

/** Un lienzo horizontal para cualquier plan válido. Las flechas y las fichas se
 * calculan en las mismas coordenadas, también al ampliar o estrechar el chat. */
export function planMap(plan: VisualPlan, available: number): PlanLayout {
  const levels = planLevels(plan);
  const rank = plan.steps.map((_, i) => levels.findIndex(group => group.includes(i)));
  const { links } = plan;
  const count = levels.length;
  const entries = levels[0].length > 1;
  const above: number[][] = [], below: number[][] = [];
  const edges = links.map(({ from, to }, i) => {
    const left = rank[from] < rank[to] ? from : to;
    const right = left === from ? to : from;
    const back = left !== from;
    const adjacent = rank[right] === rank[left] + 1;
    const pair = links.some(link => link.from === to && link.to === from);
    // Dos curvas laterales para el intercambio con una rama. Entre dos
    // fichas centrales la vuelta va por debajo para distinguirla de la ida.
    const side = adjacent && (!back || (pair && levels[rank[right]].length > 1));
    const track = side ? -1 : lane(back ? below : above, rank[left], rank[right]);
    return { left, right, back, side, track, i };
  });

  // La primera columna de entradas se dibuja como ramas subrayadas.
  // En cadenas muy largas el lienzo conserva un ancho mínimo legible.
  const minSpan = count > 5 ? 116 : 62;
  const width = Math.max(available, count * minSpan);
  const weights = levels.map((group, col) => {
    const len = Math.max(...group.map(i => plan.steps[i].label.length));
    if (!col && entries) return clamp(76 + len * 8, 155, 194);
    if (group.length >= 4) return 222;
    // En paneles estrechos importa la palabra más larga, no el título entero.
    if (width < 440) {
      const longest = Math.max(...group.flatMap(i => plan.steps[i].label.split(/\s+/).map(word => word.length)));
      return longest <= 6 ? 105 : Math.min(196, 100 + 8.5 * longest);
    }
    return clamp(75 + len * 6.4, col === count - 1 ? 115 : 148, 184);
  });
  const spaces = levels.slice(1).map((_, col) => {
    const labeled = edges.some(e => e.side && rank[e.left] === col && links[e.i].label);
    if (labeled || levels[col + 1].length >= 4) return 118;
    return width < 440 ? 39 : 68;
  });
  const margin = width < 440 ? 32 : 62;
  const units = [...weights, ...spaces].reduce((a, b) => a + b) + margin;
  const scale = Math.min(1.08, width / units);
  const stepHeight = clamp(144 * scale, 94, 146);
  const entryHeight = clamp(53 * scale, 42, 62);
  const boxHeight = levels.map((group, col) => {
    if (!col && entries) return entryHeight;
    return group.length >= 4 ? clamp(68 * scale, 56, 70) : stepHeight;
  });
  const pitch = levels.map((group, col) => {
    if (!col && entries) return Math.max(66, scale * 94);
    return boxHeight[col] + (group.length >= 4 ? 15 : clamp(scale * 49, 26, 52));
  });
  const heights = levels.map((group, col) => (group.length - 1) * pitch[col] + boxHeight[col]);
  const padding = clamp(34 * scale, 20, 40);
  const top = above.length ? 24 + (above.length - 1) * 25 + padding : padding;
  const bottom = top + Math.max(...heights);
  const height = bottom + (below.length ? 28 + (below.length - 1) * 25 : 0) + padding;
  const mid = (top + bottom) / 2;
  const boxes: Box[] = [];
  const extraGap = clamp((width - scale * units) / (count - 1), 0, 100);
  let x = (width - scale * (units - margin) - extraGap * (count - 1)) / 2;
  levels.forEach((group, col) => {
    const w = weights[col] * scale;
    const entry = !col && entries;
    const parents = (i: number) => edges.filter(e => e.side && e.right === i).map(e => boxes[e.left].y);
    const center = (i: number) => {
      const ys = parents(i);
      return ys.length ? ys.reduce((a, b) => a + b) / ys.length : mid;
    };
    // Orden estable por posición de las entradas para evitar cruces.
    group.sort((a, b) => center(a) - center(b));
    group.forEach((i, row) => {
      const h = boxHeight[col];
      const y = group.length === 1 ? clamp(center(i), top + h / 2, bottom - h / 2)
        : mid + (row - (group.length - 1) / 2) * pitch[col];
      boxes[i] = { x: x + w / 2, y, width: w, height: h, entry, compact: !entry && group.length >= 4 };
    });
    x += w + (spaces[col] ?? 0) * scale + extraGap;
  });

  const size = clamp(5 * scale, 2.7, 5);
  const head = (x: number, y: number, dx: number, dy: number) =>
    `M${x} ${y} l${size * (-1.7 * dx + dy)} ${size * (-1.7 * dy - dx)} l${-2 * size * dy} ${2 * size * dx}Z`;
  const tags: Tag[] = [];
  function tag(x: number, y: number, space: number, label: string) {
    if (!label || space < 32) return;
    const w = Math.min(space, label.length * 7 + 10);
    if (tags.some(t => Math.abs(t.y - y) < 19 && Math.abs(t.x - x) < (t.width + w) / 2 + 3)) return;
    const value = { x, y, width: w, label };
    tags.push(value);
    return value;
  }

  // Ordenar las conexiones de cada lado reparte los puntos de anclaje.
  function port(i: number, side: "left" | "right", edge: number) {
    const b = boxes[i];
    if (b.entry) return b.y + b.height / 2 - 1;
    const other = side === "left" ? "right" : "left";
    const group = edges.filter(e => e.side && e[side] === i)
      .sort((a, b) => boxes[a[other]].y - boxes[b[other]].y || Number(a.back) - Number(b.back));
    return b.y + spread(group.findIndex(e => e.i === edge), group.length) * b.height * .54;
  }

  const routes = edges.map(({ left, right, side, back, track, i }): Route => {
    const a = boxes[left], b = boxes[right];
    const { label, bidirectional } = links[i];
    const gap = b.x - b.width / 2 - (a.x + a.width / 2);
    const inset = Math.min(6, gap / 4);
    if (side) {
      const x1 = a.x + a.width / 2 + (back || bidirectional ? inset : 0);
      const x2 = b.x - b.width / 2 - (!back || bidirectional ? inset : 0);
      const y1 = port(left, "left", i), y2 = port(right, "right", i);
      const bend = (x2 - x1) * .54;
      // La rama superior de un intercambio puede salir por arriba sin
      // cruzarse con el retorno ni con otras fichas de la misma columna.
      const arch = !back && !bidirectional && !label && levels[rank[left]].length === 1 &&
        levels[rank[right]].length === 2 && y2 < a.y - a.height / 2 &&
        edges.some(e => e.back && e.side && e.left === left && e.right === right);
      const path = arch
        ? `M${a.x} ${a.y - a.height / 2} C${a.x} ${y2} ${x1} ${y2} ${x2} ${y2}`
        : `M${x1} ${y1} C${x1 + bend} ${y1} ${x2 - bend} ${y2} ${x2} ${y2}`;
      const arrow = (back || bidirectional ? head(x1, y1, -1, 0) : "") +
        (!back || bidirectional ? head(x2, y2, 1, 0) : "");
      const shared = edges.some(e => e.i < i && e.side && e.left === left && e.back === back && links[e.i].label === label);
      const straight = Math.abs(y2 - y1) < 24;
      const note = shared ? undefined : tag((x1 + x2) / 2, (y1 + y2) / 2 - (straight ? 15 : 0), gap - (straight ? 5 : 20), label);
      return { path, arrow, back, tag: note };
    }

    // Las vueltas y los saltos usan el exterior del mapa. Si hay otra ficha
    // encima o debajo, se llega al carril por el hueco entre columnas.
    const sign = back ? 1 : -1;
    const y = (back ? bottom : top) + sign * (24 + track * 25);
    const note = tag((a.x + b.x) / 2, y, b.x - a.x - 14, label);
    const outer = (node: number) => {
      const column = levels[rank[node]];
      return column[back ? column.length - 1 : 0] === node;
    };
    if (outer(left) && outer(right)) {
      const y1 = a.y + sign * (a.height / 2 + (back || bidirectional ? inset : 0));
      const y2 = b.y + sign * (b.height / 2 + (!back || bidirectional ? inset : 0));
      // Terminar la curva antes de entrar en las columnas intermedias.
      const r = Math.min((b.x - a.x) * .42, a.width / 2 + spaces[rank[left]] * scale,
        b.width / 2 + spaces[rank[right] - 1] * scale);
      const path = `M${a.x} ${y1} C${a.x} ${y} ${a.x + r * .5} ${y} ${a.x + r} ${y} `
        + `L${b.x - r} ${y} C${b.x - r * .5} ${y} ${b.x} ${y} ${b.x} ${y2}`;
      const arrow = (back || bidirectional ? head(a.x, y1, 0, -sign) : "") +
        (!back || bidirectional ? head(b.x, y2, 0, -sign) : "");
      return { path, arrow, back, tag: note };
    }
    function end(node: number, dir: number, arrow: boolean) {
      const box = boxes[node], outside = outer(node);
      const shift = arrow ? inset : 0;
      const px = outside ? box.x : box.x + dir * (box.width / 2 + shift);
      const py = outside ? box.y + sign * (box.height / 2 + shift) : box.y + sign * box.height * .33;
      const dx = outside ? 0 : dir, dy = outside ? sign : 0;
      const tip = arrow ? head(px, py, -dx, -dy) : "";
      const radius = Math.min(26, spaces[rank[node] - (dir < 0 ? 1 : 0)] * scale * .43);
      const x = outside ? px : box.x + dir * (box.width / 2 + radius);
      const turn = outside ? 0 : Math.min(14, Math.abs(px - x));
      const r = Math.min(Math.abs(y - py) - turn, gap / 3, box.width * .8);
      const path = `M${px} ${py} Q${x} ${py} ${x} ${py + sign * turn} L${x} ${y - sign * r} Q${x} ${y} ${x + dir * r} ${y}`;
      return { path, tip, x: x + dir * r };
    }
    const start = end(left, 1, back || !!bidirectional);
    const finish = end(right, -1, !back || !!bidirectional);
    const path = `${start.path} L${finish.x} ${y} ${finish.path}`;
    return { path, arrow: start.tip + finish.tip, back, tag: note };
  });
  return { boxes, routes, width, height };
}
