/** El reloj de un guion: solo avanza cuando se le pide, y con él los temporizadores. */
export function createClock(start) {
  let now = start, counter = 0;
  const timers = new Map();

  const add = (callback, delay, args, every) => {
    const id = ++counter;
    timers.set(id, { at: now + Math.max(0, Number(delay) || 0), run: () => callback(...args), every });
    return id;
  };
  const next = limit => [...timers].filter(([, timer]) => timer.at <= limit).sort((a, b) => a[1].at - b[1].at || a[0] - b[0])[0];

  class VirtualDate extends Date {
    constructor(...args) { if (args.length) super(...args); else super(now); }
    static now() { return now; }
  }

  return {
    Date: VirtualDate,
    now: () => now,
    setTimeout: (callback, delay = 0, ...args) => add(callback, delay, args),
    setInterval: (callback, delay = 0, ...args) => add(callback, delay, args, Math.max(1, Number(delay) || 0)),
    clearTimeout: id => { timers.delete(id); },
    /** Avanza `ms` y dispara lo que venza por el camino, en su hora; `quiet` espera a que se asiente cada cosa. */
    async advance(ms, quiet) {
      const end = now + ms;
      for (let due = next(end); due; due = next(end)) {
        const [id, timer] = due;
        now = Math.max(now, timer.at);
        if (timer.every) timer.at += timer.every; else timers.delete(id);
        timer.run();
        await quiet();
      }
      now = end;
    },
  };
}
