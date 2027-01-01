/**
 * El servidor de este equipo, si la persona lo activa en Ajustes («Los chats siguen al cerrar trex»).
 *
 * `src-tauri/src/engine.rs` lo arranca y mantiene la conexión; por aquí la ventana sabe si está, le pide cosas
 * de sus chats y recibe cómo van. Lo que se hace con ello está en `serverChat.ts`.
 */
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { formatError } from "./api";
import { agentEvents } from "./lineBatch";
import { MEMORY_CHANGED } from "./memory";
import { ServerChats, type Away, type ServerPatch } from "./serverChat";

export type ServerStatus = { state: "off" | "starting" | "on" | "failed"; error: string | null; link: number };

const call = <T>(method: string, params: Record<string, unknown>): Promise<T> => invoke<T>("server_call", { method, params });

export const serverChats = new ServerChats({ call, schedule: agentEvents.schedule });

let status: ServerStatus = { state: "off", error: null, link: 0 };
const listeners = new Set<() => void>();
export const serverStatus = (): ServerStatus => status;
export const onServerStatus = (listener: () => void): (() => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
/** Los chats que se abran ahora van al servidor. */
export const serverOn = (): boolean => status.state === "on";

/** Pide algo de las imágenes de un chat que vive en el servidor. Los cambios llegan con `images-changed`, como los de aquí. */
export const serverImages = <T>(command: string, args: Record<string, unknown>): Promise<T> => call<T>("desk.images", { command, args });

const review = (): Promise<Away> => call<Away>("desk.review", {});

let started: Promise<Away | null> | null = null;
/**
 * Al abrir la ventana: espera a saber si hay servidor y devuelve lo que pasó sin ella. `later` recibe lo mismo
 * si se conecta después, porque la persona lo activó o porque se había cortado.
 */
export function startServer(later: (away: Away) => void): Promise<Away | null> {
  return started ??= (async () => {
    let link = 0, ready = false;
    const update = (next: ServerStatus): void => {
      status = next;
      if (next.state === "failed") serverChats.lost(next.error ?? "El servidor de este equipo no está en marcha.");
      if (next.state === "on" && next.link !== link) {
        link = next.link;
        if (ready) { serverChats.reconnect(); void review().then(later).catch(error => console.warn("El servidor no dijo qué chats tiene:", formatError(error))); }
      }
      for (const listener of [...listeners]) listener();
    };
    const channel = new Channel<ServerPatch>();
    channel.onmessage = patch => serverChats.receive(patch);
    try {
      await listen<ServerStatus>("server://status", event => update(event.payload));
      await invoke("server_listen", { channel });
      const found = await invoke<ServerStatus>("server_ready");
      // Un aviso posterior a esta respuesta pudo llegar antes que ella.
      if (found.link >= link) update(found);
    } catch (error) { console.warn("Sin servidor de este equipo:", formatError(error)); return null; }
    finally { ready = true; }
    window.addEventListener(MEMORY_CHANGED, event => {
      if (serverOn()) void call("desk.memory", { project: (event as CustomEvent<{ project?: string }>).detail?.project ?? null }).catch(() => undefined);
    });
    return serverOn() ? review() : null;
  })();
}

/** Vuelve a intentarlo tras un fallo y espera a que esté. */
export async function retryServer(): Promise<void> {
  await invoke("server_retry");
  const found = await invoke<ServerStatus>("server_ready");
  if (found.state !== "on") throw new Error(found.error ?? "El servidor de este equipo está apagado.");
}
