/**
 * Una sala que vive en el servidor de este equipo. Quién tiene el turno, qué se entrega y cuándo lo decide
 * `crates/trex-engine/src/room`, y sigue aunque se cierre la ventana. Esto da lo mismo que `useAgentRoom` para que
 * `AgentRoomView` la dibuje igual, pero pide en vez de decidir.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { roomQueueAddress, type AgentRoom, type RoomRole } from "../agentRoom";
import { localCommand } from "../chatCommands";
import type { ChatState } from "../chatState";
import { roomTasks } from "../chatTasks";
import { ROLE_NAMES, ROLES, type AgentRoomControls, type AgentRoomProps } from "./useAgentRoom";
import type { ChatSession } from "./chatSession";
import { useServerGroup } from "./useServerGroup";

/** `RoomView` en `crates/trex-engine/src/room/session.rs`. Las órdenes son las de `RoomRequest`, en el mismo archivo. */
type RoomView = {
  working: boolean;
  planIntent: boolean;
  /** Hay una entrega en marcha: no se puede escribir. */
  locked: boolean;
  busy: boolean;
  queued: boolean;
  /** Por qué no se puede enviar ahora un mensaje de la cola de cada uno. */
  sendReasons: Partial<Record<RoomRole, string>>;
  /** Por qué no se puede ejecutar ahora un comando que cambia la conversación. */
  commandReason: string | null;
};

export function useServerRoom(props: AgentRoomProps): AgentRoomControls & { room: AgentRoom } {
  const { sessionId } = props;
  const latest = useRef(props);
  latest.current = props;
  const root = useRef<HTMLDivElement>(null);
  const [reviewing, setReviewing] = useState(false);
  const { ready, saved: room, view, session, members, request, beforeSend } = useServerGroup<AgentRoom, RoomView>(props, props.room[props.room.active].agent.provider,
    { field: "agentRoom", saved: props.room }, props.onRoomChange, title => props.onTitle(sessionId, title));
  const sessions: Partial<Record<RoomRole, ChatSession>> = members;
  const { planner, executor } = sessions;
  const states = useMemo(() => {
    const states: Partial<Record<RoomRole, ChatState>> = {};
    if (planner) states.planner = planner.state;
    if (executor) states.executor = executor.state;
    return states;
  }, [planner?.state, executor?.state]);

  // La pestaña está en marcha si lo está cualquiera de los dos, y solo se da por cerrada cuando no queda ninguno.
  const processes = ROLES.map(role => states[role]?.process ?? "starting");
  const process = processes.includes("ready") ? "ready" : processes.includes("exited") && !processes.includes("starting") ? "exited" : "starting";
  const before = useRef(process);
  useEffect(() => {
    const previous = before.current;
    before.current = process;
    if (process === "exited") latest.current.onExit(sessionId, ROLES.map(role => states[role]).find(state => state?.process === "exited")?.exitCode ?? null);
    else if (process === "ready" || previous === "exited") latest.current.onRunning(sessionId);
  }, [sessionId, process]);

  // La revisión se abre con la sala parada: si pasa a otra cosa, ya no hace falta.
  useEffect(() => { setReviewing(false); }, [room.phase]);

  const { items } = session.state, { agent: planning } = room.planner, { agent: executing } = room.executor;
  const itemLabels = useMemo(() => Object.fromEntries(items.flatMap(({ id }) => {
    const role = ROLES.find(role => id.startsWith(`${role}::`));
    if (!role) return [];
    const { provider, profileName } = role === "planner" ? planning : executing;
    return [[id, { provider, label: `${ROLE_NAMES[role]} · ${profileName}` }]];
  })), [items, planning, executing]);
  const roomTaskPlan = useMemo(() => roomTasks(items, { planner: planning.profileName, executor: executing.profileName }), [items, planning.profileName, executing.profileName]);

  // Hasta que llega no hay nada que detener, pero tampoco se puede pedir nada.
  const lock = view.locked === true, busy = view.busy === true, hasQueue = view.queued === true;
  const focusComposer = (): void => { requestAnimationFrame(() => root.current?.querySelector<HTMLTextAreaElement>("textarea")?.focus()); };
  return {
    room, root, sessions, states, itemLabels, roomTaskPlan, lock, busy, hasQueue, reviewing, setReviewing, beforeSend,
    // Si no se pudo abrir allí, el chat dice por qué y deja reintentarlo.
    aggregate: ready || session.state.process === "failed" ? session : null,
    working: !ready || view.working === true, planIntent: view.planIntent === true, disableSelection: !ready || lock || busy || hasQueue,
    setPlanIntent: value => { void request({ do: value ? "newPlanning" : "cancelPlanning" }); },
    selectRole: role => { if (role !== room.active) void request({ do: "select", role }).then(focusComposer); },
    newPlanning: () => { void request({ do: "newPlanning" }).then(focusComposer); },
    resume: () => { void request({ do: "resume" }); },
    continueQueue: async role => { await request({ do: "continueQueue", role }); },
    stop: () => { setReviewing(false); session.interrupt(); },
    setModel: (role, model) => { void request({ do: "setModel", role, model }); },
    setEffort: (role, effort) => { void request({ do: "setEffort", role, effort }); },
    retry: role => { void request({ do: "retry", role }); },
    cancelMessage: (role, id) => { void request({ do: "cancelMessage", role, id }); },
    queuedSendReason: message => view.sendReasons?.[roomQueueAddress(message.id).role] ?? null,
    localCommandReason: name => {
      const command = localCommand(room[room.active].agent.provider, name);
      if (!command || ["model", "effort", "fast", "permissions", "status", "help"].includes(command)) return null;
      return ["clear", "new", "reset"].includes(command) ? "Usa Nueva planificación para conservar las dos conversaciones." : view.commandReason ?? null;
    },
    // El chat conjunto se lo da al que tiene el turno; si ya es el otro, este mensaje no le toca.
    sendRoomMessage: async (role, text, images, previews, display, immediate) => role === room.active
      && await (immediate && session.sendNow ? session.sendNow : session.send)(text, images, previews, display) !== false,
  };
}
