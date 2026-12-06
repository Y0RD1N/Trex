import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";

const STORAGE_KEY = "trex:interface-zoom";
const DEFAULT_ZOOM = 100;
const ZOOM_STEP = 10;
export const INTERFACE_ZOOM_LEVELS = [70, 80, 90, 100, 110, 120, 130, 140, 150];

const listeners = new Set<() => void>();
const savedZoom = Number(localStorage.getItem(STORAGE_KEY));
let zoom = INTERFACE_ZOOM_LEVELS.includes(savedZoom) ? savedZoom : DEFAULT_ZOOM;

export function getInterfaceZoom(): number {
  return zoom;
}

export function onInterfaceZoomChange(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function applyInterfaceZoom(): void {
  if (isTauri()) {
    void getCurrentWebview().setZoom(zoom / 100).catch(error => {
      console.error("No se pudo aplicar el zoom de la interfaz", error);
    });
  }
}

export function setInterfaceZoom(next: number): void {
  if (!INTERFACE_ZOOM_LEVELS.includes(next) || next === zoom) return;
  zoom = next;
  localStorage.setItem(STORAGE_KEY, String(zoom));
  applyInterfaceZoom();
  for (const listener of listeners) listener();
}

export function installInterfaceZoom(): void {
  if (!isTauri()) return;
  if (zoom !== DEFAULT_ZOOM) applyInterfaceZoom();

  let lastStep = -Infinity;
  window.addEventListener("wheel", event => {
    if (!event.ctrlKey || event.deltaY === 0) return;
    event.preventDefault();
    event.stopPropagation();
    // Evita varios saltos seguidos con ruedas de alta resolución y gestos táctiles.
    if (event.timeStamp - lastStep < 80) return;
    lastStep = event.timeStamp;
    setInterfaceZoom(zoom - Math.sign(event.deltaY) * ZOOM_STEP);
  }, { capture: true, passive: false });
}
