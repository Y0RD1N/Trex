/** Cuánto se amplía la oficina y hacia dónde se acerca la cámara. */
import { HOUSE_W, HQ, WIDTH } from "./building";

export type Size = { w: number; h: number };
export type Box = Size & { x: number; y: number };
/** Tamaño del lienzo, en píxeles del dibujo, y dónde empieza el campus dentro de él. */
export type World = Box;
export type Fit = { px: number; world: World; /** La ventana no alcanza: hay que desplazarse. */ scrollX: boolean; scrollY: boolean };

/** Cielo que hace falta sobre los edificios, y suelo bajo la acera: el que ocupa el sótano. */
export const SKY_ROOM = 48;
export const GROUND_ROOM = 82;
/** A la izquierda sobresale el toldo del comedor. */
const SIDE = 26;
const MAX_PX = 4;
/** Un campus alto no se encoge por debajo de esto: se desplaza. */
const COMFORT_PX = 1.5;
/** En una ventana estrecha tampoco: más pequeños, los dibujos no se entienden. */
const MIN_PX = 1.4;
/** Cuánto más cerca se ve un edificio solo. */
const CLOSER = 1.3;

const clamp = (value: number, min: number, max: number): number => Math.max(min, Math.min(max, value));

/** Lo que se mira cuando no hay nada elegido: todo, la casa o Trex. */
export type Area = "all" | "home" | "hq";
export const areaBox = (area: Area, street: number, top: number): Box =>
  area === "all" ? { x: -SIDE, y: 0, w: WIDTH + 2 * SIDE, h: street }
    // La veleta de la cúpula y el cráneo de la azotea también cuentan.
    : area === "home" ? { x: -SIDE, y: -20, w: SIDE + HOUSE_W + 14, h: street + 88 } : { x: HQ.x - 14, y: top - 42, w: HQ.w + 28, h: street - top + 110 };

/** De medio en medio píxel físico se ve nítido; por debajo de dos, medio ya es mucho y va de cuarto en cuarto. */
const crisp = (px: number, ratio: number, round = Math.floor): number => { const step = (px * ratio < 2 ? .25 : .5) / ratio; return round(px / step + (round === Math.floor ? 1e-6 : -1e-6)) * step; };

/**
 * Tamaño de cada píxel del dibujo: todo lo grande que quepa sin que los dibujos se hagan
 * diminutos. Un solo edificio se ve más de cerca, aunque haya que desplazarse a lo alto.
 */
export function fitStage(view: Size, street: number, ratio: number, area: Area = "all"): Fit {
  const least = WIDTH + 2 * SIDE, tall = SKY_ROOM + street + GROUND_ROOM;
  const wide = view.w / least;
  const wanted = Math.min(wide, Math.max(view.h / tall, Math.min(wide, COMFORT_PX)));
  let px = clamp(crisp(wanted, ratio), crisp(MIN_PX, ratio, Math.ceil), MAX_PX);
  if (area !== "all") px = Math.max(px, crisp(Math.min(view.w / areaBox(area, street, 0).w, px * CLOSER, MAX_PX), ratio));
  const w = Math.max(Math.ceil(view.w / px), least), h = Math.max(Math.ceil(view.h / px), tall);
  return { px, world: { w, h, x: Math.floor((w - WIDTH) / 2), y: h - GROUND_ROOM - street }, scrollX: w * px - view.w >= px, scrollY: h * px - view.h >= px };
}

export type Camera = { scale: number; x: number; y: number };
/** Lo que tapan la ficha abierta y los controles. */
export type Taken = { top?: number; right: number; bottom: number };
/** Se acerca a un sitio, centrado en el hueco que dejan la ficha y los controles. */
export function zoomOn(box: Box, { px, world }: Fit, view: Size, scroll: { left: number; top: number }, taken: Taken): Camera {
  const over = taken.top ?? 0, free = { w: view.w - taken.right, h: view.h - taken.bottom - over };
  const scale = clamp(Math.min(free.w * .9 / (box.w * px), free.h * .82 / (box.h * px), 6 / px), 1, 3);
  const axis = (center: number, size: number, start: number, room: number, before: number): number =>
    clamp(start + before + room / 2 - center * px * scale, start + before + room - size * px * scale, start);
  return { scale, x: axis(world.x + box.x + box.w / 2, world.w, scroll.left, free.w, 0), y: axis(world.y + box.y + box.h / 2, world.h, scroll.top, free.h, over) };
}
