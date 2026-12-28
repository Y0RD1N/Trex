/**
 * Lo que puede haber en una planta: estilos, despachos y cuartitos. Los nombres y las
 * medidas son los de `scripts/office-art/offices.py`; una prueba comprueba que coinciden.
 */
export type Agent = "claude" | "codex" | "trex" | "agy";
/** El de `general` es de planta baja; los demás se reparten entre los proyectos. */
export const STYLES = ["ladrillo", "madera", "vineta", "costa", "metro", "nieve", "espacio", "circo", "papel"] as const;
export type Style = (typeof STYLES)[number] | "general";

/** Ancho mínimo de una sala y cuánto puede crecer para que la planta encaje. */
export type Size = { w: number; grow: number };
export const OFFICE: Size = { w: 78, grow: 12 };
/** Chats de dos asistentes: trabajan juntos en una sala más ancha. */
export const MEETING: Size = { w: 113, grow: 0 };
export const FREE: Size = { w: 58, grow: 18 };
export const MAIL: Size = { w: 83, grow: 21 };
/** La sala de espera de la planta baja, cuando General no está a la vista. */
export const LOUNGE: Size = { w: 58, grow: 18 };

/** Despachos distintos de cada asistente en cada estilo. */
export const LOOKS: Record<Agent, number> = { claude: 4, codex: 3, trex: 3, agy: 3 };

/** Los despachos de Codex que tienen un armario de servidores junto a la mesa. */
export const RACKS: ReadonlySet<string> = new Set(["codex0-ladrillo", "codex2-madera", "codex1-vineta", "codex2-costa", "codex1-metro", "codex0-general"]);

/** Cuartitos propios de cada estilo. */
export const NOOKS: Record<(typeof STYLES)[number], Record<string, number>> = {
  ladrillo: { nursery: 44, tank: 70, board: 40, seedlings: 38 },
  madera: { coffee: 46, ladder: 38, booth: 30, copies: 33 },
  vineta: { reading: 46, drawing: 37, photos: 33, figures: 41 },
  costa: { aquarium: 44, surf: 36, juice: 46, hammock: 44 },
  metro: { studio: 48, vending: 35, train: 45, gate: 37 },
  nieve: { stove: 42, skis: 36, cablecar: 48, cocoa: 40 },
  espacio: { porthole: 46, bunks: 38, hydro: 42, airlock: 40 },
  circo: { popcorn: 38, cannon: 44, trapeze: 40, mirrors: 38 },
  papel: { tatami: 46, bonsai: 36, sand: 44, ramen: 46 },
};
export const NOOK_GROW = 14;
/** La sala de recreo de cada estilo, para las plantas con mucho sitio. */
export const LEISURE: Record<(typeof STYLES)[number], string> = { ladrillo: "arcade", madera: "greenhouse", vineta: "cinema", costa: "pool", metro: "laundry", nieve: "karaoke", espacio: "robots", circo: "bowling", papel: "golf" };
export const LEISURE_W = 113;

/** Color de la placa con el nombre del proyecto. */
export const SIGNS: Record<Style, string> = { ladrillo: "#2c6d5f", madera: "#6b2f35", vineta: "#8a4f86", costa: "#2a6f86", metro: "#8a5f0c", nieve: "#4c6794", espacio: "#33386f", circo: "#b12b36", papel: "#4c5a33", general: "#8a5a38" };

/** Elegida para que los primeros proyectos se vean como en el diseño aprobado y los demás se repartan bien. */
const SEED = 30528;

/** Estilo que le toca a un nombre: siempre el mismo, aunque cambie el orden de los proyectos. */
export function styleOf(name: string): number {
  let hash = SEED;
  for (let index = 0; index < name.length; index++) hash = Math.imul(hash ^ name.charCodeAt(index), 16777619);
  hash ^= hash >>> 13;
  return (hash >>> 0) % STYLES.length;
}
