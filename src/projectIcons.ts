/** Logo de cada proyecto en la barra lateral; sin logo se muestra la carpeta. */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

const cache = new Map<string, Promise<string | null>>();
const waiting: (() => void)[] = [];
let active = 0;

// Cada búsqueda puede recorrer varios paquetes. Da prioridad al primer
// fotograma y evita abrir un hilo de disco por cada proyecto al mismo tiempo.
function nextIcon(): void {
  if (active >= 2 || !waiting.length) return;
  active++;
  const start = waiting.shift()!;
  if (window.requestIdleCallback) window.requestIdleCallback(start, { timeout: 500 });
  else window.setTimeout(start, 0);
}

function loadIcon(path: string): Promise<string | null> {
  return new Promise(resolve => {
    waiting.push(async () => {
      try { resolve(await invoke<string | null>("project_icon", { path })); }
      catch { resolve(null); }
      finally { active--; nextIcon(); }
    });
    nextIcon();
  });
}

/** Se busca una vez por ruta mientras la app está abierta. */
export function projectIcon(path: string): Promise<string | null> {
  let pending = cache.get(path);
  if (!pending) {
    pending = isTauri() ? loadIcon(path) : Promise.resolve(null);
    cache.set(path, pending);
  }
  return pending;
}

export function useProjectIcon(path: string): string | null {
  const [icon, setIcon] = useState<{ path: string; url: string | null } | null>(null);
  useEffect(() => {
    let alive = true;
    void projectIcon(path).then(url => { if (alive) setIcon({ path, url }); });
    return () => { alive = false; };
  }, [path]);
  return icon?.path === path ? icon.url : null;
}
