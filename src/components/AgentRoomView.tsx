import { useLayoutEffect, useRef, type ReactNode } from "react";
import { useAntigravityChat } from "../hooks/useAntigravityChat";
import { useCoordination } from "../hooks/useCoordination";
import { roomQueueAddress, type RoomRole } from "../agentRoom";
import { defaultAgentPermission } from "../agentPermissions";
import { serverOn } from "../engine";
import type { ChatSession } from "../hooks/chatSession";
import { ROLE_NAMES, ROLES, useAgentRoom, type AgentRoomControls, type AgentRoomMember, type AgentRoomProps } from "../hooks/useAgentRoom";
import { useClaudeChat } from "../hooks/useClaudeChat";
import { useCodexChat } from "../hooks/useCodexChat";
import { useServerRoom } from "../hooks/useServerRoom";
import { useTrexChat } from "../hooks/useTrexChat";
import { ChatPanel } from "./ChatView";
import AgentIcon from "./AgentIcon";
import { MapIcon } from "./Icons";
import AgentRoomToolbar from "./AgentRoomToolbar";
import Select from "./Select";
import "./AgentRoomView.css";

export type AgentRoomViewProps = AgentRoomProps;

type RuntimeProps = Omit<AgentRoomMember, "key"> & { publish: (role: RoomRole, session: ChatSession) => void };

function ReportSession({ role, label, options, session, publish }: RuntimeProps & { session: ChatSession }) {
  // Cada participante es una sesión más del proyecto: sus ediciones y avisos se coordinan con las demás.
  useCoordination(session, { id: options.queueId ?? options.sessionId, project: options.cwd, label });
  useLayoutEffect(() => { publish(role, session); });
  return null;
}
function ClaudeRuntime(props: RuntimeProps) {
  return <ReportSession {...props} session={useClaudeChat(props.options)} />;
}
function CodexRuntime(props: RuntimeProps) {
  return <ReportSession {...props} session={useCodexChat(props.options)} />;
}
function AntigravityRuntime(props: RuntimeProps) { return <ReportSession {...props} session={useAntigravityChat(props.options)} />; }
function TrexRuntime(props: RuntimeProps) {
  return <ReportSession {...props} session={useTrexChat(props.options)} />;
}
const RUNTIMES = { claude: ClaudeRuntime, codex: CodexRuntime, antigravity: AntigravityRuntime, trex: TrexRuntime };

const noop = (): void => undefined;

/** Two independent provider sessions, one composer and a durable serial handoff. */
export default function AgentRoomView(props: AgentRoomViewProps) {
  // Se elige al abrirla: cambiar el ajuste no mueve de sitio una sala en marcha.
  const server = useRef(serverOn()).current;
  return server ? <ServerRoom {...props} /> : <LocalRoom {...props} />;
}

function LocalRoom(props: AgentRoomViewProps) {
  const { members, publish, ...controls } = useAgentRoom(props);
  return <RoomPanel {...props} controls={controls}>
    {members.map(({ key, role, options, label }) => {
      const Runtime = RUNTIMES[props.room[role].agent.provider];
      return <Runtime key={key} role={role} options={options} publish={publish} label={label} />;
    })}
  </RoomPanel>;
}

/** Vive en el servidor de este equipo: sus dos sesiones están allí. */
function ServerRoom(props: AgentRoomViewProps) {
  const { room, ...controls } = useServerRoom(props);
  return <RoomPanel {...props} room={room} controls={controls} />;
}

function RoomPanel({ controls, children, ...props }: AgentRoomViewProps & { controls: AgentRoomControls; children?: ReactNode }) {
  const { room } = props;
  const { root, sessions, states, aggregate, itemLabels, roomTaskPlan, lock, busy, working, hasQueue, disableSelection,
    reviewing, setReviewing, planIntent, setPlanIntent, selectRole, newPlanning, resume, continueQueue, stop, setModel, setEffort, retry, cancelMessage,
    beforeSend, queuedSendReason, localCommandReason, sendRoomMessage } = controls;

  const toolbar = <AgentRoomToolbar room={room} states={states} disabled={disableSelection} busy={busy || lock}
    onSelect={selectRole} onModel={setModel} onEffort={setEffort} onRetry={retry}
    onStop={stop} onNewPlanning={newPlanning} onReview={() => setReviewing(value => !value)}>
    {(room.error || reviewing) && <div className="agent-room-note"><span>{room.error}</span>{reviewing && <>
      <p>Revisa las dos conversaciones. Al continuar, el agente comprobará el estado actual y los pasos ya realizados.</p>
      <button type="button" className="agent-room-action" disabled={busy || working || hasQueue} onClick={resume}>Continuar {room.pending?.role === "planner" || (!room.pending && room.active === "planner") ? "planificación" : "ejecución"}</button>
      {ROLES.map(role => {
        const queue = sessions[role]?.queue;
        if (!queue || (!queue.snapshot.messages.length && !queue.snapshot.receipt)) return null;
        return <div key={role} className="agent-room-queue-review">
          <strong>{ROLE_NAMES[role]} · Mensajes pendientes</strong>
          {queue.snapshot.messages.map(message => <div key={message.id}><span>{message.text || "Imágenes adjuntas"}</span>
            <button type="button" className="agent-room-action" disabled={busy || working} onClick={() => cancelMessage(role, message.id)}>Cancelar mensaje</button></div>)}
          <button type="button" className="agent-room-action" disabled={busy || working} onClick={() => { void continueQueue(role); }}>Continuar cola del {ROLE_NAMES[role].toLowerCase()}</button>
        </div>;
      })}
    </>}</div>}
  </AgentRoomToolbar>;
  const composerLead = <div className="agent-room-composer-lead"><div className="agent-room-target"><span>Enviar a</span>
    <Select aria-label="Agente destinatario" value={room.active} disabled={disableSelection} onChange={value => selectRole(value as RoomRole)}
      options={ROLES.map(role => ({ value: role, label: `${ROLE_NAMES[role]} · ${room[role].agent.profileName}`, icon: <AgentIcon kind={room[role].agent.provider} size={13} /> }))} />
    </div>
    <button type="button" className={`agent-room-plan-action${planIntent ? " is-active" : ""}`} aria-pressed={planIntent} disabled={disableSelection}
      onClick={() => planIntent ? setPlanIntent(false) : newPlanning()} title="La siguiente tarea inicia un ciclo. También puedes escribir /plan tarea.">
      <MapIcon size={13} />Planear y ejecutar</button>
    {planIntent && <small>Escribe la nueva tarea · /plan</small>}
  </div>;

  return <div className="agent-room" ref={root}>
    {children}
    {aggregate ? <ChatPanel {...props} provider={room[room.active].agent.provider} profileId={room[room.active].agent.profileId}
      controlSources={ROLES.flatMap(role => {
        const session = sessions[role];
        return session ? [{ id: props.sessionId + "-" + role, title: role === "planner" ? "Planificación" : "Implementación",
          session, stopGroup: "Detener flujo" as const }] : [];
      })}
      profileName={room[room.active].agent.profileName} conversationId={room[room.active].conversationId}
      terminalOwners={ROLES.flatMap(role=>{const session=sessions[role]?.terminals;return session?[{id:role,label:room[role].agent.profileName+" · "+(role==="planner"?"Planificación":"Implementación"),provider:room[role].agent.provider,session}]:[];})} session={aggregate} toolbar={toolbar} composerLead={composerLead} itemLabels={itemLabels} taskPlan={roomTaskPlan} taskAuthor={roomTaskPlan[0]?.owner ?? room[room.active].agent.profileName} inputLocked={lock}
      emptyState={{title:"Tu flujo está listo",description:"Escribe tu idea en este chat. Primero se preparará el plan y después el ejecutor lo implementará; aquí podrás conversar con ambos.",
        participants:ROLES.map(role=>({id:role,name:room[role].agent.profileName,role:role==="planner"?"Planificación":"Implementación",provider:room[role].agent.provider,model:room[role].agent.model,effort:room[role].agent.effort}))}}
      composerPlaceholder={room.active==="planner"?"Escribe tu idea para preparar el plan…":"Escribe una indicación para el ejecutor…"}
      historyReadOnly planningOnly={(room[room.active].mode ?? defaultAgentPermission(room[room.active].agent.provider, room.active !== "planner")) === "plan"} onBeforeSend={beforeSend}
      queuedSendReason={queuedSendReason} onQueuedSend={message => sendRoomMessage(roomQueueAddress(message.id).role, message.text, message.images, message.previews, undefined, true)}
      localCommandReason={localCommandReason}
      onConversation={noop} onMode={noop} onModel={noop} onEffort={noop} onHandoffRequest={undefined} onPlanHere={undefined} />
      : <div className="agent-room-starting">{toolbar}<p>Preparando las dos conversaciones…</p></div>}
  </div>;
}
