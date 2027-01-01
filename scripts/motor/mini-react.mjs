/**
 * React mínimo, sin pantalla: solo los hooks que usa el motor de los chats.
 *
 * Un componente se vuelve a ejecutar cuando cambia su estado, en una microtarea, y sus efectos corren
 * justo después. Es más inmediato que el React de la ventana, así que nada depende de cuándo pinta.
 */
const MAX_PASSES = 50;
const sameDeps = (a, b) => a && b && a.length === b.length && a.every((value, index) => Object.is(value, b[index]));

/** Los hooks del componente que se está ejecutando. */
let current;

export function createHost(body) {
  const slots = [], layoutEffects = [], effects = [];
  let cursor = 0, dirty = false, scheduled = false, disposed = false, value;

  const schedule = () => {
    dirty = true;
    if (scheduled || disposed) return;
    scheduled = true;
    queueMicrotask(() => { scheduled = false; if (!disposed) render(); });
  };
  const change = (slot, next) => { if (!Object.is(next, slot.value)) { slot.value = next; schedule(); } };
  const resolve = (next, previous) => typeof next === "function" ? next(previous) : next;
  const effect = (list, run, deps) => {
    const index = cursor++, previous = slots[index];
    if (previous && sameDeps(previous.deps, deps)) return;
    const slot = slots[index] = { deps, cleanup: previous?.cleanup };
    list.push(() => { slot.cleanup?.(); slot.cleanup = run() || undefined; });
  };
  const hooks = {
    useRef: initial => slots[cursor++] ??= { current: initial },
    useState(initial) {
      const slot = slots[cursor++] ??= { value: resolve(initial) };
      slot.set ??= next => change(slot, resolve(next, slot.value));
      return [slot.value, slot.set];
    },
    useReducer(reducer, initial, initialize) {
      const slot = slots[cursor++] ??= { value: initialize ? initialize(initial) : initial };
      slot.reducer = reducer;
      slot.dispatch ??= action => change(slot, slot.reducer(slot.value, action));
      return [slot.value, slot.dispatch];
    },
    useMemo(compute, deps) {
      const index = cursor++;
      if (!sameDeps(slots[index]?.deps, deps)) slots[index] = { deps, value: compute() };
      return slots[index].value;
    },
    useCallback: (callback, deps) => hooks.useMemo(() => callback, deps),
    useEffect: (run, deps) => effect(effects, run, deps),
    useLayoutEffect: (run, deps) => effect(layoutEffects, run, deps),
  };

  function render() {
    for (let pass = 0; ; pass++) {
      if (pass === MAX_PASSES) throw new Error("El hook no deja de actualizarse.");
      dirty = false;
      cursor = 0;
      const outer = current;
      current = hooks;
      try { value = body(); } finally { current = outer; }
      for (const run of [...layoutEffects.splice(0), ...effects.splice(0)]) run();
      if (!dirty) return;
    }
  }

  return {
    render,
    get value() { return value; },
    dispose() { disposed = true; for (const slot of slots) slot?.cleanup?.(); },
  };
}

const hook = name => (...args) => current[name](...args);
export const useRef = hook("useRef"), useState = hook("useState"), useReducer = hook("useReducer"), useMemo = hook("useMemo"),
  useCallback = hook("useCallback"), useEffect = hook("useEffect"), useLayoutEffect = hook("useLayoutEffect");
export function useSyncExternalStore(subscribe, read) {
  const [value, setValue] = useState(read);
  useEffect(() => subscribe(() => setValue(() => read())), [subscribe]);
  return value;
}
