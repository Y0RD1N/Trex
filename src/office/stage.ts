/** Cuánto se amplía la oficina y hacia dónde se acerca la cámara. */
import { WIDTH } from "./building";

export type Size = { w: number; h: number };
/** Tamaño del lienzo, en píxeles del dibujo, y dónde empieza el edificio dentro de él. */
export type World = Size & { x: number; y: number };
export type Fit = { px: number; world: World; /** La ventana no alcanza: hay que desplazarse. */ scrollX: boolean; scrollY: boolean };

/** Cielo y suelo que hacen falta alrededor del edificio. */
export const SKY_ROOM = 56;
export const GROUND_ROOM = 34;
const SIDE = 4;
const MAX_PX = 4;
/** Un edificio alto no se encoge por debajo de esto: se desplaza. */
const COMFORT_PX = 2;
/** En una ventana estrecha tampoco: más pequeños, los dibujos no se entienden. */
const MIN_PX = 1.4;

const clamp = (value: number, min: number, max: number): number => Math.max(min, Math.min(max, value));

/**
 * Tamaño de cada píxel del dibujo. Va de medio en medio píxel físico para que se vea
 * nítido, y todo lo grande que quepa sin que los dibujos se hagan diminutos.
 */
export function fitStage(view: Size, street: number, ratio: number): Fit {
  const step = .5 / ratio, least = WIDTH + 2 * SIDE, tall = SKY_ROOM + street + GROUND_ROOM;
  const wide = view.w / least;
  const wanted = Math.min(wide, Math.max(view.h / tall, Math.min(wide, COMFORT_PX)));
  const px = clamp(Math.floor(wanted / step + 1e-6) * step, Math.ceil(MIN_PX / step - 1e-6) * step, MAX_PX);
  const w = Math.max(Math.ceil(view.w / px), least), h = Math.max(Math.ceil(view.h / px), tall);
  return { px, world: { w, h, x: Math.floor((w - WIDTH) / 2), y: h - GROUND_ROOM - street }, scrollX: w * px - view.w >= px, scrollY: h * px - view.h >= px };
}

export type Camera = { scale: number; x: number; y: number };
/** Se acerca a una sala, centrada en el hueco que deja la ficha abierta. */
export function zoomOn(room: Size & { x: number; y: number }, { px, world }: Fit, view: Size, scroll: { left: number; top: number }, taken: { right: number; bottom: number }): Camera {
  const free = { w: view.w - taken.right, h: view.h - taken.bottom };
  const scale = clamp(Math.min(free.w * .9 / (room.w * px), free.h * .82 / (room.h * px), 6 / px), 1, 2.5);
  const axis = (center: number, size: number, start: number, room: number): number =>
    clamp(start + room / 2 - center * px * scale, start + room - size * px * scale, start);
  return { scale, x: axis(world.x + room.x + room.w / 2, world.w, scroll.left, free.w), y: axis(world.y + room.y + room.h / 2, world.h, scroll.top, free.h) };
}
