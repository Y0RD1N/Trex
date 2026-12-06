import type { VoiceDictated } from "./voice";

type Phase = "starting" | "listening" | "finishing";
type Notice = Pick<VoiceDictated, "target" | "id"> & { kind: "ended"; error?: string };
type Opening = { target: string; id: string; notify: (event: VoiceDictated) => void };
type Run = Opening & {
  phase: Phase;
  ready: Promise<unknown>;
  done: Promise<boolean>;
  resolve: (ok: boolean) => void;
  timer?: ReturnType<typeof setTimeout>;
  cancelled: boolean;
  nextSegment: number;
};
type Transport = {
  listen: (event: (value: VoiceDictated) => void) => Promise<unknown>;
  start: (target: string, id: string) => Promise<unknown>;
  stop: (id: string, flush: boolean) => Promise<boolean>;
  id: () => string;
  formatError: (error: unknown) => string;
};

export function createDictationController(transport: Transport) {
  let listener: Promise<unknown> | undefined;
  let opening: Opening | null = null;
  let current: Run | null = null;
  let state: { target: string | null; phase: Phase | null; opening: string | null } = {
    target: null, phase: null, opening: null,
  };
  const subscribers = new Set<() => void>();
  const publish = () => {
    state = { target: current?.target ?? null, phase: current?.phase ?? null, opening: opening?.target ?? null };
    subscribers.forEach(callback => callback());
  };
  const ended = (run: Opening, error?: string): Notice => ({ target: run.target, id: run.id, kind: "ended", error });
  const finish = (run: Run, ok: boolean, error?: string) => {
    if (current !== run) return;
    clearTimeout(run.timer);
    current = null;
    run.notify(ended(run, error));
    run.resolve(ok);
    publish();
  };
  const abandon = (run: Run, error: string) => {
    if (current !== run) return;
    run.cancelled = true;
    // Si la petición de inicio todavía está en tránsito, la cancelación la sigue.
    void run.ready.then(() => transport.stop(run.id, false)).catch(() => undefined);
    finish(run, false, error);
  };
  const close = (run: Run, flush: boolean): Promise<boolean> => {
    if (run.phase === "finishing" && flush) return run.done;
    if (!flush) run.cancelled = true;
    run.phase = "finishing";
    clearTimeout(run.timer);
    run.timer = setTimeout(() => abandon(run, "El dictado tardó demasiado en terminar. El texto visible se conservó."), 20_000);
    publish();
    void run.ready.then(async () => {
      if (current !== run) return;
      const accepted = await transport.stop(run.id, flush);
      if (!flush) finish(run, false);
      else if (!accepted) finish(run, false, "El motor de voz ya había cerrado el dictado.");
    }).catch(error => finish(run, false, transport.formatError(error)));
    return run.done;
  };
  const receive = (event: VoiceDictated) => {
    const run = current;
    if (!run || run.id !== event.id || run.target !== event.target || run.cancelled) return;
    switch (event.kind) {
      case "started":
        if (run.phase === "starting") {
          clearTimeout(run.timer);
          run.phase = "listening";
          publish();
        }
        break;
      case "ended": finish(run, !event.error, event.error); break;
      case "partial":
        if (run.phase === "listening" && event.segment >= run.nextSegment) run.notify(event);
        break;
      case "final":
        if (event.segment < run.nextSegment) break;
        run.nextSegment = event.segment + 1;
        run.notify(event);
        break;
    }
  };

  async function launch(next: Opening): Promise<void> {
    if (current) await close(current, true);
    if (opening !== next) return;
    try {
      listener ??= transport.listen(receive).catch(error => { listener = undefined; throw error; });
      await listener;
    } catch (error) {
      if (opening !== next) return;
      opening = null;
      next.notify(ended(next, transport.formatError(error)));
      publish();
      return;
    }
    if (opening !== next) return;
    let resolve!: (ok: boolean) => void;
    const done = new Promise<boolean>(callback => { resolve = callback; });
    const run: Run = { ...next, phase: "starting", ready: Promise.resolve(), done, resolve, cancelled: false, nextSegment: 0 };
    opening = null;
    current = run;
    run.ready = Promise.resolve().then(() => transport.start(run.target, run.id));
    run.timer = setTimeout(() => abandon(run, "El micrófono tardó demasiado en abrirse."), 10_000);
    publish();
    await run.ready.catch(error => finish(run, false, transport.formatError(error)));
  }
  function stop(target: string): Promise<boolean> | null {
    if (opening?.target === target) {
      const next = opening;
      opening = null;
      next.notify(ended(next));
      publish();
    }
    return current?.target === target ? close(current, true) : null;
  }
  return {
    get: () => state,
    subscribe(callback: () => void) {
      subscribers.add(callback);
      return () => { subscribers.delete(callback); };
    },
    toggle(target: string, notify: Opening["notify"]) {
      if (current?.target === target || opening?.target === target) { void stop(target); return; }
      if (opening) opening.notify(ended(opening));
      const next = { target, id: transport.id(), notify };
      opening = next;
      publish();
      void launch(next);
    },
    stop,
    cancel(target: string) {
      if (opening?.target === target) { opening = null; publish(); }
      if (current?.target === target) void close(current, false);
    },
  };
}
