/**
 * Avisos con la app cerrada. El navegador da a este móvil una dirección y el equipo le manda ahí cada aviso,
 * cifrado (`crates/trex-core/src/push.rs`); lo enseña `public/remote-sw.js`.
 */
import { useCallback, useEffect, useState } from "react";
import { phoneNotices } from "./client";
import { sameKey, whyNot } from "./noticeRules";

export type NoticesState = {
  /** `missing`: aquí no se puede; `why` dice qué falta. `blocked`: la persona los bloqueó en el sistema. */
  status: "checking" | "missing" | "off" | "on" | "blocked";
  why: string;
  busy: boolean;
  error: string | null;
  start: () => void;
  stop: () => void;
};

const WORKER = "/remote-sw.js";
/** La persona los apagó aquí: no se vuelven a activar solos aunque el sistema siga dando permiso. */
const OFF = "trex-remote-notices-off";
const remembered = { get off(): boolean { try { return localStorage.getItem(OFF) === "1"; } catch { return false; } },
  set off(value: boolean) { try { if (value) localStorage.setItem(OFF, "1"); else localStorage.removeItem(OFF); } catch { /* sin almacenamiento */ } } };
const iphone = (): boolean => /iP(hone|ad|od)/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);

const message = (error: unknown): string => error instanceof Error ? error.message : String(error);

/** La suscripción de este móvil con la clave del equipo. La de un equipo anterior no le sirve. */
async function subscribe(key: string): Promise<PushSubscription> {
  const worker = await navigator.serviceWorker.register(WORKER).then(() => navigator.serviceWorker.ready);
  const known = await worker.pushManager.getSubscription();
  if (known && sameKey(known.options.applicationServerKey, key)) return known;
  await known?.unsubscribe();
  return worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
}

/** `online`: hay conexión con el equipo. */
export function useNotices(online: boolean): NoticesState {
  const why = whyNot({ secure: window.isSecureContext, push: "serviceWorker" in navigator && "PushManager" in window && "Notification" in window,
    iphone: iphone(), standalone: matchMedia("(display-mode: standalone)").matches || (navigator as { standalone?: boolean }).standalone === true });
  const [status, setStatus] = useState<NoticesState["status"]>(why ? "missing" : "checking");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (why || !online) return;
    let left = false;
    void (async () => {
      const mine = await phoneNotices();
      if (left) return;
      setKey(mine.key);
      if (Notification.permission === "denied") { setStatus("blocked"); return; }
      // Con el permiso ya dado en este navegador, un equipo que aún no tiene su dirección la recibe sin preguntar.
      const on = Notification.permission === "granted" && !remembered.off;
      // Solo se dice que están activados cuando el equipo tiene una dirección.
      setStatus(!on ? "off" : mine.endpoint ? "on" : "checking");
      if (!on) return;
      try {
        // El navegador puede cambiar la dirección por su cuenta: se le dice la de ahora.
        const now = await subscribe(mine.key);
        if (now.endpoint !== mine.endpoint) await phoneNotices(now);
        if (!left) setStatus("on");
      } catch (reason) {
        if (!left) setStatus(status => status === "checking" ? "off" : status);
        throw reason;
      }
    })().catch(reason => { if (!left) setError(message(reason)); });
    return () => { left = true; };
  }, [why, online]);

  const run = useCallback((work: () => Promise<NoticesState["status"]>) => {
    setBusy(true); setError(null);
    void work().then(setStatus, reason => setError(message(reason))).finally(() => setBusy(false));
  }, []);
  const start = useCallback(() => run(async () => {
    // Lo primero: el sistema solo pregunta en respuesta a un toque.
    const permission = await Notification.requestPermission();
    if (permission !== "granted") return permission === "denied" ? "blocked" : "off";
    await phoneNotices(await subscribe(key || (await phoneNotices()).key), true);
    remembered.off = false;
    return "on";
  }), [run, key]);
  const stop = useCallback(() => run(async () => {
    remembered.off = true;
    await phoneNotices(null);
    await navigator.serviceWorker.getRegistration(WORKER).then(worker => worker?.pushManager.getSubscription()).then(known => known?.unsubscribe());
    return "off";
  }), [run]);
  return { status, why, busy, error, start, stop };
}
