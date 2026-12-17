import { a11yActivity, a11yToolName, type ChatItem } from "./chatState";
import type { AgentProvider } from "./types";

export const controlNames: Record<AgentProvider, string> = {
  claude: "Claude", codex: "Codex", trex: "Trex CLI", antigravity: "Antigravity",
};

const desktopActions: Record<string, string> = {
  screenshot: "Lee la pantalla", actions: "Ejecuta acciones", click: "Clic", move: "Mueve el ratón", drag: "Arrastra",
  scroll: "Desplaza", type: "Escribe", key: "Pulsa una tecla", wait: "En espera",
};
const windowActions: Record<string, string> = {
  list_windows: "Busca ventanas", snapshot: "Lee la ventana", get: "Lee un control", find: "Busca un control",
  click: "Clic", set_value: "Escribe", type: "Escribe", toggle: "Cambia un ajuste", expand: "Despliega un menú",
  select: "Elige una opción", scroll: "Desplaza", scroll_to: "Desplaza", press: "Envía un atajo", window: "Ajusta la ventana",
  launch: "Abre una aplicación", wait: "En espera", screenshot: "Captura la ventana", batch: "Ejecuta acciones",
};

export type Control = { mode: "desktop" | "window"; action: string; waiting: boolean };

/** Solo se muestra la acción y, si se conoce, la aplicación. Nunca el texto que escribió el agente. */
export function activeControl(items: readonly ChatItem[]): Control | null {
  for (let index = items.length - 1; index >= 0; index--) {
    const item = items[index];
    if (item.kind === "user" || item.kind === "text") return null;
    if (item.kind !== "tool") continue;
    const desktop = /^(?:mcp__trex_desktop__|mcp_trex_desktop_|trex_desktop[/:.])?desktop_([a-z_]+?)(?:_[0-9a-f]{8})?$/.exec(item.name)?.[1];
    const window = a11yToolName(item.name);
    if (window && item.status === "error" && /\b(USER_ACTIVE|WINDOW_BUSY)\b/.test(item.output ?? ""))
      return { mode: "window", action: "Ventana en uso", waiting: true };
    if (item.status === "error" || (item.status === "done" && (desktop === "wait" || window === "wait"))) return null;
    if (desktop && Object.prototype.hasOwnProperty.call(desktopActions, desktop))
      return { mode: "desktop", action: desktopActions[desktop], waiting: desktop === "wait" && item.status === "running" };
    if (!window || !Object.prototype.hasOwnProperty.call(windowActions, window)) return null;
    // En «launch», app puede contener una ruta o argumentos. Solo mostrar nombres breves.
    const candidate = a11yActivity(items)?.app;
    const app = candidate && /^[\p{L}\p{N} ._+-]{1,48}$/u.test(candidate) ? candidate : null;
    const action = windowActions[window];
    return { mode: "window", action: app ? `${action} · ${app}` : action, waiting: window === "wait" && item.status === "running" };
  }
  return null;
}

export type Controller = Control & {
  sessionId: string;
  project: string;
  name: string;
  title: string;
  since: number | null;
  stop: () => void;
  stopGroup?: "Pausar equipo" | "Detener flujo";
};

// Una fila por sesión montada. Los turnos de otro proyecto y sus controles
// no entran en este panel, aunque compartan proveedor o carpeta de trabajo.
export function controlStore() {
  const observers = new Set<() => void>();
  let rows: readonly Controller[] = [];
  const notify = () => observers.forEach(listener => listener());
  return {
    subscribe(listener: () => void) {
      observers.add(listener);
      return () => { observers.delete(listener); };
    },
    snapshot: () => rows,
    register(row: Controller) {
      rows = [...rows.filter(existing => existing.sessionId !== row.sessionId), row];
      notify();
      return () => {
        if (!rows.includes(row)) return;
        rows = rows.filter(existing => existing !== row);
        notify();
      };
    },
  };
}

export function projectControls(rows: readonly Controller[], project: string, current: string) {
  return rows.filter(row => row.project === project).sort((a, b) =>
    Number(b.sessionId === current) - Number(a.sessionId === current) || (a.since ?? 0) - (b.since ?? 0) || a.sessionId.localeCompare(b.sessionId));
}
