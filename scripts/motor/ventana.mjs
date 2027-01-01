/**
 * La ventana de un grupo que vive en el servidor, con un servidor de mentira: apunta lo que se le pide, contesta lo
 * que diga la prueba y cuenta cómo está el grupo como lo hace `crates/trex-engine/src/chats/mirror.rs`.
 */
import { bundleEngine } from "./empaquetar.mjs";
import { browserGlobals, GLOBALS, plain, settle } from "./guion.mjs";
import { createClock } from "./reloj.mjs";

/** Lo que sustituye del todo a lo anterior. */
const whole = (before, after) => ({ set: after, gone: Object.keys(before ?? {}).filter(key => !(key in after)) });
const talk = (before, { state: { items, ...state }, queue, terminals = null, subagents = [], autoCompactAt = null, extras = { modes: null, setup: null, usage: null, supportsCompact: null } }, keepItems) => ({
  state, gone: whole(before?.state, state).gone, ...(keepItems ? { items: { length: 0, set: items.map((item, at) => [at, item]) } } : {}),
  queue, terminals, subagents: { order: subagents.map(({ id }) => id), set: subagents }, autoCompactAt, extras,
});

/** `hook`: el que se prueba (`useServerRoom`). Lo que devuelve abre la ventana de un grupo con esas propiedades. */
export async function createWindow(hook) {
  const evaluate = new Function(...GLOBALS, await bundleEngine());
  return (props, answers = {}) => {
    const calls = [];
    let seen = 0, shown = null;
    const globals = browserGlobals(createClock(0), {
      listen: async () => () => undefined,
      invoke: async (command, { method, params } = {}) => {
        if (command !== "server_call") return answers[command]?.() ?? null;
        calls.push([method, plain(params)]);
        const result = answers[method]?.(plain(params)) ?? null;
        return method === "chat.act" ? { result, seen } : result;
      },
    });
    // Aquí no se dibuja: lo que espera al siguiente fotograma va enseguida.
    globals.requestAnimationFrame = callback => { queueMicrotask(callback); return 0; };
    evaluate(...GLOBALS.map(name => globals[name]));
    const { engine } = globals.globalThis, view = engine.openHook(() => engine[hook]({ ...props }));
    view.render();
    return {
      calls, engine, render: view.render, close: view.dispose,
      get value() { return view.value; },
      /** Las órdenes pedidas desde la última vez, sin lo de abrirlo y mirarlo. */
      orders: () => calls.splice(0).filter(([method, { action }]) => method === "chat.act" && action.do !== "show" && action.do !== "title").map(([, { action, member }]) => member ? { ...action, member } : action),
      /** Cómo está ahora: `{ title, saved, view, state, queue, members: { id: { label, provider, state, queue } } }`. */
      async tell(group, field) {
        const now = plain(group), stream = calls.findLast(([method]) => method === "chat.follow")?.[1].stream ?? shown.stream;
        engine.serverChats.receive({
          chat: props.sessionId, stream, seen: ++seen, title: now.title, ...talk(shown?.now, now, true),
          group: { field, saved: whole(shown?.now.saved, now.saved), view: whole(shown?.now.view, now.view) },
          members: { order: Object.keys(now.members), set: Object.entries(now.members).map(([id, member]) => ({ id, fresh: true, label: member.label, provider: member.provider, ...talk(null, member, false) })) },
        });
        shown = { now, stream };
        await settle();
      },
    };
  };
}
