/**
 * Las conversaciones de un grupo (una sala o un equipo), simuladas, y el grupo que las monta.
 *
 * Cada una hace lo que se ve de una sesión de verdad: arranca al enseñarla, apunta lo que le mandan en su hilo y
 * ocupa el turno. Lo que contesta el asistente lo pone el guion. La misma sesión, en Rust, está en
 * `crates/trex-engine/tests/support/group.rs`; las reglas son las de `README.md`.
 */
import { createHost, useLayoutEffect, useRef, useState } from "react";
import { initialChatState } from "../../src/chatState.ts";
import { useMessageQueue } from "../../src/hooks/useMessageQueue.ts";
import { deliverInbox, INBOX_WAKE } from "../../src/messageQueue.ts";

const OUTPUT = new Set(["text", "thinking", "tool", "permission"]);
/** Los ajustes que una sesión abierta sigue mientras vive; los demás valen desde que se abre. */
const LIVE = ["worktreeRoot", "integrations", "autoCompact"];
/** Con qué se abre una sesión, sin lo que solo usa la pestaña ni lo que está apagado. */
const opened = ({ visible: _visible, profileId: _id, profileName: _name, launchMode: _mode, ...options }) => Object.fromEntries(Object.entries(options).filter(([, value]) => value !== false));
const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);

/** Añade elementos al hilo o sustituye los que ya tienen ese id. */
function withItems(items, added = []) {
  const next = [...items];
  for (const item of added) {
    const at = next.findIndex(known => known.id === item.id);
    if (at < 0) next.push(item); else next[at] = item;
  }
  return next;
}

/** El hook de una sesión simulada. `script` dice cómo empieza y qué contesta: `take(método)` da su próxima respuesta. */
function useMember(options, script, publish) {
  const queue = useMessageQueue(options.queueId ?? options.sessionId);
  const [state, setState] = useState(() => ({ ...initialChatState(options.mode, options.model, options.effort, options.fast), ...script.state }));
  const now = useRef(state), latest = useRef(options), shown = useRef(false), completions = useRef(0);
  latest.current = options;
  const change = patch => { now.current = { ...now.current, ...patch }; setState(now.current); };
  const queueRef = useRef(queue);
  queueRef.current = queue;

  const call = (method, args) => script.log(method, args);
  /** Lo que contesta un método: `{ ok }` o `{ error }`, con `delay` si tarda. */
  const answer = (method, fallback) => {
    const { ok = fallback, error, delay } = script.take(method) ?? {};
    const finish = () => error === undefined ? Promise.resolve(ok) : Promise.reject(new Error(error));
    return { ok: error === undefined ? ok : undefined, done: delay ? script.wait(delay).then(finish) : finish() };
  };
  const issue = (text, images, previews) => {
    const id = crypto.randomUUID(), { items, pendingTurns, pendingMessageIds } = now.current;
    change({ items: [...items, { kind: "user", id, text, images: images.length, previews }], pendingTurns: pendingTurns + 1, pendingMessageIds: [...pendingMessageIds, id] });
  };
  const deliver = method => {
    call("deliverQueued");
    const { ok, done } = answer(method, true);
    return deliverInbox(queueRef.current.client, delivery => { if (ok === true) issue(delivery.display, delivery.images, delivery.previews); return done; }, () => true, () => undefined);
  };
  const send = method => (text, images, previews, display) => {
    if (text === INBOX_WAKE) return deliver(method);
    call(method, { text, images, previews, display });
    const { ok, done } = answer(method, true);
    if (ok === true) issue(display ?? text, images, previews);
    return done;
  };
  const launch = () => { change({ process: "ready", exitCode: null }); latest.current.onRunning(options.sessionId); };
  const record = (method, fallback) => args => { call(method, args); return answer(method, fallback).done; };

  const session = {
    provider: script.provider, state, queue, terminals: undefined, ...script.extras,
    start: () => { call("start"); const { ok, done } = answer("start", null); if (ok !== undefined) launch(); return done; },
    send: send("send"), sendNow: send("sendNow"),
    steer: message => record("steer", "accepted")({ text: message.text, images: message.images, previews: message.previews }),
    edit: (item, text, images, previews) => record("edit", null)({ item, text, images, previews }),
    reset: () => call("reset"),
    runCommand: (name, args) => { call("runCommand", { name, args }); return script.take("runCommand")?.ok ?? true; },
    refreshSkills: () => record("refreshSkills", null)(), recover: () => record("recover", null)(),
    notice: (tone, text) => call("notice", { tone, text }),
    interrupt: () => call("interrupt"),
    answer: (item, allowed, remember, choices) => {
      call("answer", { item: item.id, allowed, remember, choices });
      change({ items: now.current.items.map(known => known.id === item.id ? { ...known, state: allowed ? "allowed" : "denied" } : known) });
    },
    setMode: mode => { call("setMode", { mode }); if (!options.planningOnly) change({ modeChoice: mode, permissionMode: mode }); },
    setModel: model => { call("setModel", { model }); change({ modelChoice: model }); },
    setEffort: effort => { call("setEffort", { effort }); change({ effort, effortChoice: effort }); },
    setFast: fast => { call("setFast", { fast }); change({ fast, fastChoice: fast }); },
  };
  useLayoutEffect(() => { publish(session); });
  useLayoutEffect(() => {
    if (!options.visible || shown.current) return;
    shown.current = true;
    call("show");
    if (script.start !== false) launch();
  }, [options.visible]);

  /** Lo que hace el asistente: un cambio de estado, un turno que termina, el proceso que se cae. */
  const perform = step => {
    let patch = { ...step.state };
    if (step.items) patch.items = withItems(now.current.items, step.items);
    if (step.end) {
      const { pendingMessageIds } = now.current, items = patch.items ?? now.current.items;
      const from = items.findIndex(item => pendingMessageIds.includes(item.id));
      patch = { ...patch, pendingTurns: 0, pendingMessageIds: [], lastCompletion: { id: `turn-${++completions.current}`, status: step.end, messageIds: pendingMessageIds,
        itemIds: items.slice(from < 0 ? items.length : from).filter(item => OUTPUT.has(item.kind)).map(item => item.id) } };
    }
    if (step.exit !== undefined) patch = { ...patch, process: "exited", exitCode: step.exit };
    if (Object.keys(patch).length) change(patch);
    if (step.exit !== undefined) latest.current.onExit(options.sessionId, step.exit);
    if (step.running) launch();
    if (step.queue) void queueRef.current.reload().catch(() => undefined);
  };
  return { session, perform };
}

/**
 * Abre un grupo. `useGroup` es su lógica: recibe `props` (con `saved` y `onSaved`, lo que guarda la pestaña) y devuelve
 * al menos `members` (`{ key, role, options }`) y `publish(role, session)`. `script(options)` da el guion de una sesión.
 */
export function openGroup(useGroup, props, saved, script) {
  const mounted = new Map();
  const mount = ({ role, options }, publish) => {
    const current = { options, publish }, lines = script(options);
    lines.log("open", opened(options));
    const host = createHost(() => useMember(current.options, lines, session => current.publish(role, session)));
    host.render();
    return {
      name: lines.name,
      perform: step => host.value.perform(step),
      close() { lines.log("close"); host.dispose(); },
      follow(next, nextPublish) {
        const changed = LIVE.filter(name => !same(current.options[name], next[name]));
        if (changed.length) lines.log("configure", Object.fromEntries(changed.map(name => [name, next[name]])));
        Object.assign(current, { options: next, publish: nextPublish });
        host.render();
      },
    };
  };
  const host = createHost(() => {
    const [value, setValue] = useState(saved);
    const group = useGroup({ ...props, saved: value, onSaved: setValue });
    useLayoutEffect(() => {
      for (const [key, member] of [...mounted]) if (!group.members.some(entry => entry.key === key)) { mounted.delete(key); member.close(); }
      for (const member of group.members) {
        const known = mounted.get(member.key);
        if (known) known.follow(member.options, group.publish); else mounted.set(member.key, mount(member, group.publish));
      }
    });
    return { group, saved: value };
  });
  return {
    render: host.render,
    get value() { return host.value; },
    member: name => [...mounted.values()].findLast(member => member.name === name),
    dispose() { host.dispose(); for (const member of mounted.values()) member.close(); },
  };
}
