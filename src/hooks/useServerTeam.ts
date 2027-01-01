/**
 * Un equipo que vive en el servidor de este equipo. Allí se reparte el trabajo, se entregan los informes y se vigila el
 * presupuesto (`crates/trex-engine/src/team`), y sigue aunque se cierre la ventana. Esto da lo mismo que `useAgentTeam`
 * para que `AgentTeamView` lo dibuje igual, pero pide en vez de decidir.
 */
import { useCallback, useEffect, useMemo, useRef } from "react";
import type { AgentTeam, TeamSnapshot } from "../agentTeam";
import type { ChatState } from "../chatState";
import { teamUsageView, type TeamUsageView } from "../teamUsage";
import type { AgentTeamLogic, AgentTeamProps } from "./useAgentTeam";
import { useServerGroup } from "./useServerGroup";

/** `TeamView` en `crates/trex-engine/src/team/view.rs`. Las órdenes son las de `TeamRequest`, en el mismo archivo. */
type TeamView = {
  snapshot: TeamSnapshot | null;
  opened: boolean;
  starting: boolean;
  preparing: boolean;
  busy: boolean;
  locked: boolean;
  restored: boolean;
  usage: TeamUsageView;
  permissionsLocked: string | null;
  /** Por qué un mensaje de la cola no se envía directamente. */
  sendReason: string;
  /** Los comandos que se pueden ejecutar ahora y por qué no los demás. */
  commands: string[];
  commandReason: string;
};
/** Por qué no se puede pedir nada hasta que llega. */
const WAITING = "Preparando el equipo…";

export function useServerTeam(props: AgentTeamProps): AgentTeamLogic {
  const { sessionId } = props;
  const latest = useRef(props);
  latest.current = props;
  const root = useRef<HTMLDivElement>(null);
  const { ready, saved: team, view, session, members: sessions, request, beforeSend } = useServerGroup<AgentTeam, TeamView>(props, props.team.master.agent.provider,
    { field: "agentTeam", saved: props.team }, props.onTeamChange, title => props.onTitle(sessionId, title));
  const states = useMemo(() => Object.fromEntries(Object.entries(sessions).map(([id, { state }]) => [id, state])) as Record<string, ChatState>, [sessions]);

  // La pestaña está en marcha desde que lo está alguno; que se cierre uno no la termina.
  const running = Object.keys(states).filter(id => states[id].process === "ready").join(" ");
  useEffect(() => { if (running) latest.current.onRunning(sessionId); }, [sessionId, running]);

  const { items } = session.state;
  const owners = useMemo(() => Object.fromEntries(items.map(({ id }) => {
    const cut = id.indexOf("::");
    return [id, { memberId: id.slice(0, cut), originalId: id.slice(cut + 2) }];
  })), [items]);

  // Un subagente puede estar elegido ya al abrir la pestaña: su conversación se pide en cuanto llega el equipo.
  const early = useRef(new Set<string>()), arrived = useRef(ready);
  arrived.current = ready;
  const loadMember = useCallback((member: string): void => {
    if (arrived.current) void request({ do: "load", member }); else early.current.add(member);
  }, [request]);
  useEffect(() => {
    if (!ready) return;
    for (const member of early.current) void request({ do: "load", member });
    early.current.clear();
  }, [ready, request]);

  // Reanudar abre otra época. Cuando llega la que se pidió aquí, se puede escribir.
  const reopening = useRef(false);
  useEffect(() => {
    if (!reopening.current) return;
    reopening.current = false;
    requestAnimationFrame(() => root.current?.querySelector<HTMLTextAreaElement>("textarea")?.focus());
  }, [team.epoch]);
  const reopen = (action: { do: string } & Record<string, unknown>): void => { reopening.current = true; void request(action); };

  const usage = useMemo(() => view.usage ?? teamUsageView(team, {}, {}), [view.usage, team]);
  return {
    root, team, sessions, states, owners, loadMember, beforeSend, usage,
    snapshot: view.snapshot ?? null, opened: view.opened === true, starting: !ready || view.starting === true, preparing: view.preparing === true,
    busy: view.busy === true, locked: !ready || view.locked === true, paused: ["paused", "failed"].includes(team.phase), restored: view.restored ?? team.phase === "paused",
    permissionsLocked: ready ? view.permissionsLocked ?? null : WAITING,
    // Si no se pudo abrir allí, el chat dice por qué y deja reintentarlo.
    aggregate: ready || session.state.process === "failed" ? session : null,
    stop: () => { void request({ do: "stop" }); },
    resume: () => reopen({ do: "resume" }),
    setBudget: budget => { void request({ do: "budget", budget }); },
    setMemberMode: (member, mode) => reopen({ do: "permission", member, mode }),
    stopMember: ({ id }) => { void request({ do: "stopMember", member: id }); },
    canRecover: ({ id }) => !!sessions[id]?.recover && states[id].process === "ready" && states[id].pendingTurns === 0,
    recoverMember: ({ id }) => { void request({ do: "recover", member: id }); },
    consumeHandoff: id => { void request({ do: "handoffConsumed", id }); },
    queuedSendReason: () => view.sendReason ?? WAITING,
    localCommandReason: name => view.commands?.includes(name) ? null : view.commandReason ?? WAITING,
  };
}
