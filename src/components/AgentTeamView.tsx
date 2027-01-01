import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useAntigravityChat } from "../hooks/useAntigravityChat";
import { useCoordination } from "../hooks/useCoordination";
import { TEAM_ROLES, teamTaskActive, type TeamMember } from "../agentTeam";
import { serverOn } from "../engine";
import { currentModel, effortLabel, modelName, pendingPermissions } from "../chatState";
import type { ChatSession } from "../hooks/chatSession";
import { teamMemberStatuses, useAgentTeam, type AgentTeamLogic, type AgentTeamProps, type AgentTeamRuntime } from "../hooks/useAgentTeam";
import { useClaudeChat } from "../hooks/useClaudeChat";
import { useCodexChat } from "../hooks/useCodexChat";
import { useServerTeam } from "../hooks/useServerTeam";
import { useTrexChat } from "../hooks/useTrexChat";
import { nativeSubagents } from "../nativeSubagents";
import { ChatPanel } from "./ChatView";
import AgentTeamToolbar from "./AgentTeamToolbar";
import { chatTasks, teamTasks } from "../chatTasks";
import AgentIcon from "./AgentIcon";
import { ChevronIcon, StopIcon } from "./Icons";
import "./AgentRoomView.css";
import "./AgentTeamView.css";

type Props = AgentTeamProps & { selectedMember?: string; onCloseSelectedMember?: () => void };
type RuntimeProps = Omit<AgentTeamRuntime, "key" | "provider"> & { publish: (id: string, epoch: string, session: ChatSession) => void };
function Publish({ id, epoch, label, options, session, publish }: RuntimeProps & { session: ChatSession }) {
  // Cada miembro es una sesión más del proyecto: sus ediciones y avisos se coordinan con las demás.
  useCoordination(session, { id: options.queueId ?? options.sessionId, project: options.cwd, label });
  useLayoutEffect(() => publish(id, epoch, session));
  return null;
}
function ClaudeRuntime(props: RuntimeProps) { return <Publish {...props} session={useClaudeChat(props.options)} />; }
function CodexRuntime(props: RuntimeProps) { return <Publish {...props} session={useCodexChat(props.options)} />; }
function AntigravityRuntime(props: RuntimeProps) { return <Publish {...props} session={useAntigravityChat(props.options)} />; }
function TrexRuntime(props: RuntimeProps) { return <Publish {...props} session={useTrexChat(props.options)} />; }
const RUNTIMES = { claude: ClaudeRuntime, codex: CodexRuntime, antigravity: AntigravityRuntime, trex: TrexRuntime };
const noop = (): void => undefined;
/**
 * Conversación completa de un subagente, de solo lectura: sus tareas las asigna el principal, y un
 * mensaje escrito aquí se confundiría con una delegación. Sus permisos y preguntas se responden
 * en su propia sesión. Nada de lo que muestra se informa a la pestaña (actividad, título, modo…).
 */
function SubagentChat({ member, session, props, waiting, onBack, onStop }: {
  member: TeamMember; session: ChatSession; props: Props; waiting: boolean; onBack: () => void; onStop: () => void;
}) {
  const back = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => { back.current?.focus({ preventScroll: true }); }, []);
  const state = session.state;
  const model = currentModel(state.models, state.model, state.modelChoice);
  const effort = state.effortChoice ?? state.effort ?? member.agent.effort ?? null;
  const working = state.pendingTurns > 0;
  const pending = pendingPermissions(state) > 0;
  const modelLabel = [member.agent.profileName, model ? modelName(model) : member.agent.model ?? "Modelo del perfil", effort ? effortLabel(effort) : null].filter(Boolean).join(" · ");
  const readOnly = (): "blocked" => { props.onMessage("Este subagente recibe sus tareas del principal. Escribe en el chat principal."); return "blocked"; };
  return <div className="agent-subchat">
    <header className="agent-subchat-head">
      <button ref={back} type="button" className="agent-subchat-back" onClick={onBack} aria-label={waiting ? "Volver al principal: hay una solicitud pendiente" : "Volver al principal"}>
        <ChevronIcon size={14} /><span>Principal</span>{waiting && <i className="agent-subchat-dot" aria-hidden="true" />}</button>
      <span className="agent-subchat-title"><AgentIcon kind={member.agent.provider} size={18} activity={working ? "working" : pending ? "waiting" : "idle"} />
        <span><strong>{member.name}</strong><small>{TEAM_ROLES[member.role].name} · {modelLabel}</small></span></span>
      <span className="agent-subchat-status" role="status">{pending ? "Necesita tu respuesta" : working ? <><span className="chat-spinner" aria-hidden="true" />Trabajando</> : "Solo lectura"}</span>
      {working && <button type="button" className="agent-subchat-stop" onClick={onStop} aria-label={`Detener a ${member.name}`} title="Detener a este subagente y pausar el equipo"><StopIcon size={12} />Detener</button>}
    </header>
    <ChatPanel {...props} sessionId={props.sessionId + "-" + member.id} provider={member.agent.provider} session={session}
      visible={props.visible} focused={props.focused}
      profileId={member.agent.profileId} profileName={member.agent.profileName} conversationId={member.conversationId}
      terminalOwners={session.terminals ? [{ id: member.id, label: member.name + " · " + TEAM_ROLES[member.role].name, provider: member.agent.provider, session: session.terminals }] : []}
      toolbar={undefined} itemLabels={undefined} controlSources={[]} taskPlan={undefined} taskAuthor={member.name} onOpenSubagent={undefined}
      historyReadOnly planningOnly={!member.canWrite} inputLocked
      emptyState={{ title: "Aún no ha trabajado", description: "Cuando el principal le delegue una tarea, aquí verás todo lo que haga.",
        participants: [{ id: member.id, name: member.name, role: TEAM_ROLES[member.role].name, provider: member.agent.provider, model: member.agent.model, effort: member.agent.effort }] }}
      handoff={undefined} handoffRestored={undefined} onHandoffConsumed={undefined}
      onActivity={noop} onNotice={noop} onTitle={noop} onConversation={noop} onMode={noop} onModel={noop} onEffort={noop} onPlanHere={undefined} onHandoffRequest={undefined}
      onBeforeSend={readOnly} onQueuedSend={undefined} queuedSendReason={() => "Este subagente recibe sus tareas del principal."} localCommandReason={() => "Esta conversación es de solo lectura."} />
  </div>;
}
/** El dibujo del equipo. `children`: las sesiones montadas, que no se ven. */
function Team({ props, logic, children }: { props: Props; logic: AgentTeamLogic; children?: ReactNode }) {
  const {root,team,sessions,states,owners,snapshot,starting,preparing,busy,paused,locked,permissionsLocked,usage,aggregate,loadMember}=logic;
  const latest = useRef(props); latest.current = props;
  // Subagente cuya conversación completa se está viendo; null es el chat del principal.
  const [focusId, setFocusId] = useState<string | null>(null);
  const focusReturn = useRef<HTMLElement | null>(null);
  const externalFocus = useRef<string | undefined>(undefined);
  const openSubagent=useCallback((memberId:string):void=>{
    if(!latest.current.team.workers.some(member=>member.id===memberId))return;
    focusReturn.current=document.activeElement instanceof HTMLElement?document.activeElement:null;
    loadMember(memberId);
    setFocusId(memberId);
  },[loadMember]);
  const closeSubagent=useCallback((): void=>{
    setFocusId(null);
    latest.current.onCloseSelectedMember?.();
    requestAnimationFrame(()=>{const target=focusReturn.current;focusReturn.current=null;if(target?.isConnected)target.focus({preventScroll:true});});
  },[]);
  useEffect(() => {
    if (props.selectedMember) openSubagent(props.selectedMember);
    else {
      const previousExternal = externalFocus.current;
      setFocusId(previous => previous === previousExternal ? null : previous);
    }
    externalFocus.current = props.selectedMember;
  }, [props.selectedMember, openSubagent]);
  useEffect(() => { nativeSubagents(props.sessionId).setTeamSnapshot(teamMemberStatuses(snapshot)); }, [props.sessionId, snapshot]);
  const members=useMemo(()=>[team.master,...team.workers],[team.master,team.workers]);
  const main=sessions[team.master.id];
  const publishedTasks=teamTasks(snapshot,members);
  const taskPlan=publishedTasks.length?publishedTasks:chatTasks(main?.state.items??[],team.master.name);
  const focusedMember=focusId?team.workers.find(member=>member.id===focusId)??null:null;
  const subSession=focusedMember?sessions[focusedMember.id]??null:null;
  const toolbar=<AgentTeamToolbar team={team} states={states} snapshot={snapshot} starting={starting} busy={busy}
    usage={usage} onBudgetChange={logic.setBudget}
    onStop={logic.stop} onResume={logic.resume}
    onOpen={member=>openSubagent(member.id)}
    onPermission={(member,mode)=>logic.setMemberMode(member.id,mode)} permissionsLocked={permissionsLocked}
    onLoad={member=>loadMember(member.id)}
    canRecover={logic.canRecover}
    onRecover={logic.recoverMember} />;
  // Una etiqueta por miembro (no por elemento del hilo): el hilo tiene miles de elementos y se mezcla
  // con cada fragmento de texto. Los elementos de un mismo miembro comparten el objeto.
  const memberLabels=new Map(members.map(member=>{
    const state=sessions[member.id]?.state;
    const model=state?currentModel(state.models,state.model,state.modelChoice):null;
    return [member.id,{provider:member.agent.provider,label:member.name,profile:member.agent.profileName,memberId:member.id,role:TEAM_ROLES[member.role].name,
      model:model?modelName(model):member.agent.model,effort:state?.effortChoice??state?.effort??member.agent.effort,worker:member.id!==team.master.id,busy:(state?.pendingTurns??0)>0}];
  }));
  const labels=Object.fromEntries(Object.entries(owners).flatMap(([id,owner])=>{
    const label=memberLabels.get(owner.memberId);
    return label?[[id,label]]:[];
  }));
  const subOpen=!!focusedMember && !!subSession;
  return <div className={"agent-room agent-team"+(subOpen?" is-subchat":"")} ref={root}>
    {children}
    {aggregate?<ChatPanel {...props} voiceTeam={team} visible={props.visible && !subOpen} focused={props.focused && !subOpen} onOpenSubagent={openSubagent} provider={team.master.agent.provider} session={aggregate}
      controlSources={members.flatMap(member => {
        const session = sessions[member.id];
        return session ? [{ id: props.sessionId + "-" + member.id, title: member.name, session, stopGroup: "Pausar equipo" as const }] : [];
      })}
      profileId={team.master.agent.profileId} profileName={team.master.agent.profileName} conversationId={team.master.conversationId}
      terminalOwners={members.flatMap(member=>{const session=sessions[member.id]?.terminals;return session?[{id:member.id,label:member.name+" · "+TEAM_ROLES[member.role].name,provider:member.agent.provider,session}]:[];})} toolbar={toolbar} itemLabels={labels} taskPlan={taskPlan} taskAuthor={team.master.name+" · Principal"} tasksPaused={paused} historyReadOnly planningOnly={!team.master.canWrite} inputLocked={locked||preparing}
      emptyState={{title:paused?"Tu equipo está en pausa":"Tu equipo está listo",description:paused?"La configuración está guardada. Revisa las cuentas y el historial antes de reanudar.":`Escribe tu idea a ${team.master.name}. Preparará el plan, repartirá las tareas y revisará los resultados contigo.`,
        participants:members.map((member,index)=>({id:member.id,name:member.name,role:index===0?"Principal · planificación y coordinación":TEAM_ROLES[member.role].name,provider:member.agent.provider,model:member.agent.model,effort:member.agent.effort}))}}
      composerPlaceholder="Escribe tu idea para que el principal prepare el plan…"
      handoff={team.initial} handoffRestored={logic.restored}
      onHandoffConsumed={(_id,id)=>logic.consumeHandoff(id)}
      onConversation={noop} onMode={noop} onModel={noop} onEffort={noop} onPlanHere={undefined} onHandoffRequest={undefined}
      onBeforeSend={logic.beforeSend}
      queuedSendReason={logic.queuedSendReason}
      localCommandReason={logic.localCommandReason}
      composerLead={<div className="agent-room-composer-lead"><span>Enviar al principal</span><strong>{team.master.name}</strong>
        {team.setup&&(preparing||!busy)&&<small>{preparing?"Preparando tu idea y el contexto del equipo…":"Escribe tu idea aquí; el principal preparará el plan y coordinará al equipo."}</small>}
        {snapshot?.tasks.some(teamTaskActive)&&<small>{snapshot.tasks.filter(task=>["claimed","running"].includes(task.status)).length} delegaciones en curso; las aclaraciones pueden añadirse a la cola.</small>}</div>} />
      :<div className="agent-room-starting">{toolbar}<p>{starting?"Preparando el equipo…":paused?"Revisa el equipo para recuperar la conversación.":"Conectando al agente principal…"}</p></div>}
    {subOpen && focusedMember && subSession && <SubagentChat key={focusedMember.id} member={focusedMember} session={subSession} props={props}
      waiting={Object.entries(states).some(([id,state])=>id!==focusedMember.id && pendingPermissions(state)>0)}
      onBack={closeSubagent}
      onStop={()=>logic.stopMember(focusedMember)} />}
  </div>;
}

/** Sus sesiones están montadas en esta ventana, que decide. */
function LocalTeam(props: Props) {
  const {runtimes,publish,...logic}=useAgentTeam(props);
  return <Team props={props} logic={logic}>
    {runtimes.map(({key,provider,...runtime})=>{ const Runtime=RUNTIMES[provider]; return <Runtime key={key} {...runtime} publish={publish} />; })}
  </Team>;
}
/** Vive en el servidor de este equipo: sigue si se cierra trex. */
function ServerTeam(props: Props) {
  return <Team props={props} logic={useServerTeam(props)} />;
}

export default function AgentTeamView(props: Props) {
  // Se elige al abrirlo: cambiar el ajuste no mueve de sitio un equipo en marcha.
  const server = useRef(serverOn()).current;
  return server ? <ServerTeam {...props} /> : <LocalTeam {...props} />;
}
