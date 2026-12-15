import { useLayoutEffect, useRef, useState, type RefObject } from "react";

export type AnchorRect = Pick<DOMRectReadOnly, "left" | "right" | "top" | "bottom">;
export type FloatingAnchor = { element: HTMLElement; bottomInset?: number; above?: HTMLElement | null } | { rect: AnchorRect } | { x: number; y: number };
export type FloatingSide = "top" | "bottom";
/** `frozen` conserva la última posición: una capa que se desvanece no debe moverse. */
type Options = { side?: FloatingSide; align?: "start" | "center" | "end"; gap?: number; track?: boolean; frozen?: boolean; minHeight?: number; flip?: boolean };
type Position = { left: number; top: number; origin: string; side: FloatingSide };
type Measurement = { anchor: FloatingAnchor; surface: HTMLElement; position: Position };

/** Posiciona una capa en coordenadas de la ventana, midiendo su tamaño real. */
export function useFloatingPosition(
  anchor: FloatingAnchor | null,
  surfaceRef: RefObject<HTMLElement | null>,
  { side = "bottom", align = "end", gap = 6, track = false, frozen = false, minHeight = 0, flip = true }: Options = {},
): Position | null {
  const [measurement, setMeasurement] = useState<Measurement | null>(null);
  const updateRef = useRef<(() => void) | null>(null);

  useLayoutEffect(() => {
    if (!anchor) { setMeasurement(null); return; }
    if (!surfaceRef.current || frozen) return;
    const surface = surfaceRef.current;
    let lastAnchorRect: AnchorRect | null = null;
    const update = (): void => {
      // Relaxing the height for measurement can clamp a scroller's offset,
      // including the body of a confirmation. Restore it after the final size
      // is applied, before this layout effect or animation frame can paint.
      const scrollers = [surface, ...surface.querySelectorAll<HTMLElement>("*")]
        .filter(element => element.scrollTop || element.scrollLeft)
        .map(element => ({ element, top: element.scrollTop, left: element.scrollLeft }));
      const margin = 8;
      const viewport = window.visualViewport;
      const leftEdge = (viewport?.offsetLeft ?? 0) + margin;
      const topEdge = (viewport?.offsetTop ?? 0) + margin;
      const rightEdge = leftEdge + (viewport?.width ?? window.innerWidth) - margin * 2;
      // Los formularios con pie fijo pueden reservar su espacio antes de elegir el lado.
      const inset = "element" in anchor ? anchor.bottomInset ?? 0 : 0;
      const bottomEdge = topEdge + (viewport?.height ?? window.innerHeight) - margin * 2 - inset;
      surface.style.setProperty("--floating-max-width", `${Math.max(1, rightEdge - leftEdge)}px`);
      const rect = "element" in anchor
        ? anchor.element.getBoundingClientRect()
        : "rect" in anchor ? anchor.rect
        : { left: anchor.x, right: anchor.x, top: anchor.y, bottom: anchor.y };
      lastAnchorRect = rect;
      // offsetWidth no incluye la escala de la animación de entrada. La altura es
      // la del contenido completo (sin el recorte de una altura máxima anterior).
      // Measure the CSS-capped menu, without carrying a previous side's room
      // into this measurement. scrollHeight alone made tall menus float far
      // above the button even though their actual visible height was capped.
      surface.style.removeProperty("--floating-max-height");
      const width = surface.offsetWidth;
      const cssMax = Number.parseFloat(getComputedStyle(surface).maxHeight);
      const natural = Math.min(surface.scrollHeight + surface.offsetHeight - surface.clientHeight, Number.isFinite(cssMax) ? cssMax : Infinity);
      const roomAbove = rect.top - topEdge - gap;
      const roomBelow = bottomEdge - rect.bottom - gap;
      const resolvedSide = !flip ? side : side === "bottom"
        ? minHeight > 0 && roomBelow >= minHeight ? "bottom" : roomBelow < natural && roomAbove > roomBelow ? "top" : "bottom"
        : roomAbove < natural && roomBelow > roomAbove ? "bottom" : "top";
      // Junto a un botón, la capa crece hasta el espacio de su lado: solo se
      // desplaza por dentro si de verdad no cabe. Junto a un punto (menú
      // contextual) puede ocupar toda la ventana y montarse sobre él.
      const room = "x" in anchor ? bottomEdge - topEdge : resolvedSide === "top" ? roomAbove : roomBelow;
      const maxHeight = Math.max(1, Math.floor(room));
      surface.style.setProperty("--floating-max-height", `${maxHeight}px`);
      const height = Math.min(natural, maxHeight);
      const preferredLeft = align === "start" ? rect.left
        : align === "end" ? rect.right - width : (rect.left + rect.right - width) / 2;
      // Alinea la capa con el botón, pero deja visible todo su grupo si hay sitio arriba.
      const above = "element" in anchor ? anchor.above : null;
      const topAnchor = above && resolvedSide === "top" ? Math.min(above.getBoundingClientRect().top, rect.top) : rect.top;
      const preferredTop = resolvedSide === "top" ? topAnchor - height - gap : rect.bottom + gap;
      // Píxeles enteros: con medio píxel, WebKit recoloca la capa al empezar o acabar
      // una transición y el menú da un salto de 1 px.
      const left = Math.round(Math.max(leftEdge, Math.min(preferredLeft, rightEdge - width)));
      const top = Math.round(Math.max(topEdge, Math.min(preferredTop, bottomEdge - height)));
      const horizontalOrigin = Math.max(0, Math.min(width, (rect.left + rect.right) / 2 - left));
      const next: Position = {
        left, top, side: resolvedSide,
        origin: `${horizontalOrigin}px ${resolvedSide === "top" ? "bottom" : "top"}`,
      };
      for (const { element, top, left } of scrollers) {
        if (element.scrollTop !== top) element.scrollTop = top;
        if (element.scrollLeft !== left) element.scrollLeft = left;
      }
      setMeasurement(previous => previous?.anchor === anchor && previous.surface === surface
        && previous.position.left === next.left && previous.position.top === next.top
        && previous.position.origin === next.origin && previous.position.side === next.side
        ? previous : { anchor, surface, position: next });
    };
    updateRef.current = update;
    update();
    // Las confirmaciones siguen a su botón incluso durante una transición de layout.
    let frame = 0;
    if (track && "element" in anchor) {
      const follow = (): void => {
        const rect = anchor.element.getBoundingClientRect();
        // A stationary trigger needs no live remeasurement. Repeatedly
        // expanding a scrollable card was also invalidating WebKit's layers.
        if (!lastAnchorRect || rect.left !== lastAnchorRect.left || rect.right !== lastAnchorRect.right
          || rect.top !== lastAnchorRect.top || rect.bottom !== lastAnchorRect.bottom) update();
        frame = requestAnimationFrame(follow);
      };
      frame = requestAnimationFrame(follow);
    }
    const onScroll = (event: Event): void => {
      // Scrolling the content cannot move its external anchor. Measuring here
      // used to reset the scroll offset and enqueue another scroll event.
      if (event.target instanceof Node && surface.contains(event.target)) return;
      update();
    };
    const observer = new ResizeObserver(update);
    observer.observe(surface);
    if ("element" in anchor) {
      observer.observe(anchor.element);
      if (anchor.above) observer.observe(anchor.above);
    }
    window.addEventListener("resize", update);
    window.addEventListener("scroll", onScroll, true);
    window.visualViewport?.addEventListener("resize", update);
    window.visualViewport?.addEventListener("scroll", update);
    return () => {
      updateRef.current = null;
      observer.disconnect();
      cancelAnimationFrame(frame);
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", onScroll, true);
      window.visualViewport?.removeEventListener("resize", update);
      window.visualViewport?.removeEventListener("scroll", update);
    };
  }, [anchor, surfaceRef, side, align, gap, track, frozen, minHeight, flip]);

  // Recoloca el contenido de React antes de pintarlo (p. ej., al entrar en un
  // formulario). ResizeObserver cubre los cambios externos de tamaño, pero su
  // actualización de estado puede llegar después de un fotograma.
  useLayoutEffect(() => { updateRef.current?.(); });

  // Una reapertura no debe pintar ni enfocar con las coordenadas de otra capa.
  return measurement?.anchor === anchor && measurement.surface === surfaceRef.current
    ? measurement.position : null;
}
