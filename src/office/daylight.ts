/** La hora del equipo, llevada a la luz y al cielo de la oficina. */
import { WIDTH } from "./building";
import type { World } from "./stage";

export type Light = "morning" | "day" | "evening" | "night";
/** Lo que cambia en el cielo sin cambiar de luz. De 0 a 1: cuántas estrellas han salido y cuánta ciudad duerme. */
export type Sky = { disc: { x: number; y: number }; stars: number; asleep: number };

const DAWN = 6, DUSK = 20;
/** Lado del dibujo del sol y de la luna. */
export const DISC = 43;
/** La hora que representa a cada luz cuando se elige a mano. */
const TYPICAL: Record<Light, number> = { morning: 8, day: 12, evening: 18.5, night: 22 };

/** Hora local con decimales: las 18:30 son 18,5. */
export const hourOf = (date: Date): number => date.getHours() + date.getMinutes() / 60;

export const lightAt = (hour: number): Light =>
  hour < DAWN || hour >= DUSK ? "night" : hour < 10 ? "morning" : hour < 17 ? "day" : "evening";

/** Si la luz elegida es la que toca ahora, el cielo sigue el reloj; si no, se queda en su hora típica. */
export const skyHour = (light: Light, now: number): number => lightAt(now) === light ? now : TYPICAL[light];

/** Une con tramos rectos los puntos [entrada, valor], en orden. */
function along(at: number, points: readonly (readonly [number, number])[]): number {
  const next = points.findIndex(([start]) => at < start);
  if (next <= 0) return points[next ? points.length - 1 : 0][1];
  const [from, low] = points[next - 1], [to, high] = points[next];
  return low + (high - low) * (at - from) / (to - from);
}

/**
 * El sol cruza el cielo de seis de la mañana a ocho de la tarde y la luna, el resto. Suben
 * por la izquierda desde detrás de la ciudad, pasan sobre la azotea (el edificio nunca los
 * tapa) y bajan por la derecha. La esquina de los botones la cruzan deprisa.
 */
export function discAt(hour: number, world: World, street: number): { x: number; y: number } {
  const sun = hour >= DAWN && hour < DUSK;
  const way = sun ? (hour - DAWN) / (DUSK - DAWN) : (hour - DUSK + 24) % 24 / (24 - DUSK + DAWN);
  const top = Math.max(4, world.y - 50), low = Math.max(top, world.y + street - 145);
  const side = world.x - DISC, end = world.w - DISC;
  if (side <= 0) return { x: Math.round(end * way), y: top };
  const x = along(way, [[0, 0], [.28, side], [.62, world.x + WIDTH * .55], [.67, world.x + WIDTH], [1, end]]);
  // Cuánto le falta para llegar al edificio: 1 en el borde de la vista, 0 al tocarlo.
  const gap = Math.max(0, way < .5 ? side - x : x - world.x - WIDTH) / side;
  return { x: Math.round(x), y: Math.round(top + (low - top) * Math.min(1, gap) ** .8) };
}

/** De veinte en veinte: el fondo no se repinta por una estrella. Tras la medianoche se sigue contando desde 24. */
const share = (hour: number, points: readonly (readonly [number, number])[]): number => Math.round(along(hour < 12 ? hour + 24 : hour, points) * 20) / 20;

export const skyAt = (hour: number, world: World, street: number): Sky => ({
  disc: discAt(hour, world, street),
  stars: share(hour, [[19, 0], [21, 1], [28.5, 1], [30, .2], [30, 0]]),
  asleep: share(hour, [[22, 0], [25.5, 1], [28.5, 1], [30, .5], [30, 0]]),
});
