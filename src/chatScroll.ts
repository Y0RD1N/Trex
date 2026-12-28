/**
 * Cuándo sigue el hilo al final y cuándo se queda quieto.
 *
 * Mientras la persona se desplaza, el hilo no se mueve por su cuenta ni cambia las
 * filas pintadas: hacerlo a mitad del gesto daba un salto junto a la caja de mensaje.
 * Lo que falte para llegar al final se recorre cuando el desplazamiento termina.
 */
export type ScrollPoint = { top: number; height: number; view: number };
export type ScrollFollow = {
  /** El hilo acompaña al final conforme crece. */
  stick: boolean;
  /** El último movimiento iba hacia el final. */
  towards: boolean;
};

/** Hasta aquí se considera que se está viendo el final (se oculta la flecha). */
export const NEAR_END = 80;
/** Margen por el redondeo de los píxeles con el escalado del sistema. */
export const AT_END = 2;
/** Sin movimiento durante este tiempo, el desplazamiento terminó. */
export const SETTLE_MS = 140;

export const endGap = (point: ScrollPoint): number => Math.max(0, point.height - point.top - point.view);

/** Lee un desplazamiento: solo subir suelta el final, y solo llegar a él lo vuelve a sujetar. */
export function scrollFollow(before: ScrollPoint | null, now: ScrollPoint, follow: ScrollFollow): ScrollFollow {
  if (endGap(now) <= AT_END) return { stick: true, towards: true };
  if (!before) return follow;
  // Si el hilo encoge, el navegador recoloca la vista: eso no es la persona subiendo.
  const reachable = Math.min(before.top, now.height - now.view);
  if (now.top < reachable - 0.5) return { stick: false, towards: false };
  return now.top > before.top + 0.5 ? { ...follow, towards: true } : follow;
}

/** Al terminar de desplazarse: si se quedó a un paso del final viniendo de arriba, se completa. */
export const settlesAtEnd = (now: ScrollPoint, follow: ScrollFollow): boolean =>
  follow.stick || (follow.towards && endGap(now) < NEAR_END);

/** Siguiente posición del recorrido suave hasta el final. */
export function approachEnd(now: ScrollPoint): number {
  const gap = endGap(now);
  return gap <= AT_END ? now.height : now.top + Math.max(1, gap * 0.3);
}
