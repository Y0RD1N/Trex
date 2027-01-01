/**
 * Agrupa los eventos que llegan de los asistentes en tandas.
 *
 * Con `--include-partial-messages` un asistente escribe una línea por fragmento de texto, y cada
 * línea llegaba a React como una actualización propia. En un chat eso es una renderización por
 * fragmento; en un equipo, además, cada una recomponía el hilo mezclado de todos los miembros
 * (coste proporcional al historial total), de modo que varios agentes escribiendo a la vez
 * saturaban el hilo principal y la ventana dejaba de responder.
 *
 * Todas las sesiones comparten un único temporizador: al dispararse, vacía las colas de todas en la
 * misma tarea y React las agrupa en una sola renderización. La primera línea tras un rato en silencio
 * se procesa sin esperar, y con la ventana oculta no se retrasa nada (los temporizadores se frenan).
 */
export const BATCH_MS = 50;
/**
 * Con la ventana sin foco (Trex a la vista mientras se trabaja en otra aplicación) el texto se pinta
 * cada 200 ms: cada tanda cuesta un render de React, estilo, layout, pintado y presentar la ventana,
 * y nadie lo está leyendo palabra a palabra. Al recuperar el foco lo pendiente se entrega al momento.
 */
export const BLURRED_BATCH_MS = 200;

export type BatchEnvironment = {
  now: () => number;
  hidden: () => boolean;
  setTimer: (callback: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
  /** Un fallo en un manejador no debe impedir que se procesen los demás. */
  onError: (error: unknown) => void;
  /** Intervalo vigente entre tandas (por ejemplo, más largo sin foco); si falta, el fijo. */
  interval?: () => number;
};

export type BatchScheduler = {
  /** Programa la tarea para la próxima tanda; la misma función no se duplica. */
  schedule: (job: () => void) => void;
  /** Ejecuta ya todo lo pendiente. */
  flush: () => void;
  cancel: (job: () => void) => void;
  readonly pending: number;
};

export function createBatchScheduler(env: BatchEnvironment, interval = BATCH_MS): BatchScheduler {
  const jobs = new Set<() => void>();
  let timer: unknown = null;
  let last = Number.NEGATIVE_INFINITY;
  const run = (): void => {
    if (timer !== null) { env.clearTimer(timer); timer = null; }
    last = env.now();
    const batch = [...jobs];
    jobs.clear();
    for (const job of batch) {
      try { job(); } catch (error) { env.onError(error); }
    }
  };
  return {
    schedule(job) {
      jobs.add(job);
      if (env.hidden()) { run(); return; }
      if (timer !== null) return;
      const wait = (env.interval?.() ?? interval) - (env.now() - last);
      if (wait <= 0) run();
      else timer = env.setTimer(() => { timer = null; run(); }, wait);
    },
    flush() { if (jobs.size) run(); },
    cancel(job) { jobs.delete(job); },
    get pending() { return jobs.size; },
  };
}

export type OrderedQueue<T> = {
  push: (item: T) => void;
  /** Procesa ya lo acumulado, en orden (p. ej. al salir el proceso). */
  drainNow: () => void;
  clear: () => void;
};

/**
 * Cola de una sesión: conserva el orden entre tipos de evento y descarta lo que quede cuando la
 * sesión deja de estar vigente (`alive`), como hacía la entrega directa.
 */
export function createOrderedQueue<T>(scheduler: BatchScheduler, handle: (item: T) => void, alive: () => boolean, onError: (error: unknown) => void): OrderedQueue<T> {
  const items: T[] = [];
  const drain = (): void => {
    const batch = items.splice(0);
    for (const item of batch) {
      if (!alive()) return;
      try { handle(item); } catch (error) { onError(error); }
    }
  };
  return {
    push(item) {
      if (!alive()) return;
      items.push(item);
      scheduler.schedule(drain);
    },
    drainNow() { scheduler.cancel(drain); drain(); },
    clear() { items.length = 0; scheduler.cancel(drain); },
  };
}

/** La tanda que comparten todas las sesiones, las de aquí y las del servidor. */
export const agentEvents = createBatchScheduler({
  now: () => performance.now(),
  hidden: () => typeof document !== "undefined" && document.hidden,
  setTimer: (callback, ms) => setTimeout(callback, ms),
  clearTimer: handle => clearTimeout(handle as ReturnType<typeof setTimeout>),
  // Se relanza fuera de la tanda para que llegue al registro de errores sin cortar al resto.
  onError: error => { setTimeout(() => { throw error; }); },
  interval: () => typeof document === "undefined" || document.hasFocus() ? BATCH_MS : BLURRED_BATCH_MS,
});
// Al ocultarse la ventana los temporizadores se frenan: lo pendiente se entrega ya. Al volver
// el foco, también: quien mira la ventana ve el texto al día sin esperar a la tanda lenta.
if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", () => { if (document.hidden) agentEvents.flush(); });
  window.addEventListener("focus", () => agentEvents.flush());
}
