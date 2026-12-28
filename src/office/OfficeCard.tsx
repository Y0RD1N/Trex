/** Fichas de la oficina: qué pasa en la sala elegida y qué se puede hacer desde aquí. */
import type { ReactNode } from "react";
import { agoLabel } from "../components/AccountUsage";
import AgentIcon from "../components/AgentIcon";
import { BranchIcon, CloseIcon, PlusIcon, TerminalIcon } from "../components/Icons";
import type { AgentProvider } from "../types";
import { awake, type Agent, type OfficeChat } from "./building";
import type { OfficeData } from "./useOffice";

const provider = (agent: Agent): AgentProvider => agent === "agy" ? "antigravity" : agent;
export const AGENT_NAME: Record<Agent, string> = { claude: "Claude Code", codex: "Codex", trex: "Trex CLI", agy: "Antigravity" };

/** Una petición corta se puede leer y responder sin abrir nada. */
export const isBrief = (chat: OfficeChat): boolean => !!chat.need?.item && chat.need.command && !!chat.need.full && chat.need.full.length <= 90 && !chat.need.full.includes("\n");

export function stateText(chat: OfficeChat, now: number): string {
  switch (chat.mood) {
    case "work": return chat.activity ?? "Trabajando";
    case "ask": return chat.need?.kind === "permission" ? "Pide permiso" : chat.need?.kind === "plan" ? "Propone un plan y espera tu decisión" : chat.need ? "Te hace una pregunta" : "Espera tu respuesta";
    case "done": return "Ha terminado y aún no has visto el resultado";
    case "off": return "Su proceso se cerró. Abre el chat para retomarlo";
    default: return now - chat.updatedAt < 60_000 ? "En espera" : `En espera desde ${agoLabel(chat.updatedAt, now)}`;
  }
}

export type Answering = { item: string; error: string | null } | null;

export function AnswerButtons({ chat, answering, onAnswer }: { chat: OfficeChat; answering: Answering; onAnswer: (chat: OfficeChat, allowed: boolean) => void }) {
  const busy = answering?.item === chat.need?.item && !answering?.error;
  return <>
    <button type="button" className="btn btn-small" disabled={busy} onClick={() => onAnswer(chat, false)}>Rechazar</button>
    <button type="button" className="btn btn-small btn-primary" disabled={busy} onClick={() => onAnswer(chat, true)}>Permitir</button>
  </>;
}

/** Las tareas, como huesos por desenterrar. */
function Bones({ done, total }: { done: number; total: number }) {
  if (!total) return null;
  const shown = Math.min(total, 10), filled = done === total ? shown : Math.min(shown - 1, Math.floor(done / total * shown));
  return <div className="office-bones">
    {Array.from({ length: shown }, (_, index) => <i key={index} data-on={index < filled || undefined} aria-hidden="true" />)}
    <span>{done} de {total} tareas</span>
  </div>;
}

function Row({ icon, title, detail, onClick }: { icon: ReactNode; title: string; detail: string; onClick: () => void }) {
  return <li><button type="button" className="office-row" onClick={onClick}>{icon}<span><strong>{title}</strong><small>{detail}</small></span></button></li>;
}

export type CardContent =
  | { kind: "chat"; chat: OfficeChat; project: string }
  | { kind: "free"; project: { id: string; name: string } }
  | { kind: "floor"; project: { id: string; name: string } }
  | { kind: "den"; agent: Agent }
  | { kind: "canteen"; chats: readonly OfficeChat[] }
  | { kind: "servers" | "lobby" | "garage" | "legend" };

type Props = {
  content: CardContent;
  data: OfficeData;
  profiles: readonly { id: string; name: string; provider: AgentProvider }[];
  projectName: (id: string) => string;
  answering: Answering;
  bones: { done: number; total: number };
  onAnswer: (chat: OfficeChat, allowed: boolean) => void;
  onOpenChat: (tab: string) => void;
  onOpenProject: (project: string) => void;
  onNewChat: (project: string, profile: string) => void;
  onSelect: (chat: string) => void;
  /** Elegir asistente para un chat nuevo en este proyecto. */
  onHire: (project: string) => void;
  onClose: () => void;
};

const TITLES = { free: "Chat nuevo", canteen: "Comedor", servers: "Servidores", lobby: "Vestíbulo", garage: "Garaje", legend: "Qué significa" };

export default function OfficeCard(props: Props) {
  const { content, onClose } = props;
  const agent = content.kind === "chat" ? content.chat.agent : content.kind === "den" ? content.agent : null;
  const title = content.kind === "chat" ? content.chat.title : content.kind === "den" ? AGENT_NAME[content.agent] : content.kind === "floor" ? content.project.name : TITLES[content.kind];
  return (
    <aside className="office-card" tabIndex={-1} aria-label={title}>
      <header>
        {agent && <AgentIcon kind={provider(agent)} size={18} />}
        <div>
          <h3>{title}</h3>
          {content.kind === "chat" && <p>{content.chat.profile} en {content.project}</p>}
          {content.kind === "free" && <p>{content.project.name}</p>}
          {content.kind === "den" && <p>{content.agent === "trex" ? "Su cueva, bajo la casa" : "Su planta de la casa"}</p>}
          {content.kind === "canteen" && <p>En la planta baja de la casa</p>}
        </div>
        <button type="button" className="icon-btn" aria-label="Cerrar la ficha" onClick={onClose}><CloseIcon size={15} /></button>
      </header>
      <Body {...props} />
    </aside>
  );
}

function Body(props: Props) {
  const { content, data, projectName, bones, onSelect } = props;
  const now = Date.now();
  const icon = (agent: Agent): ReactNode => <AgentIcon kind={provider(agent)} size={16} />;
  const recent = (chats: readonly OfficeChat[]): OfficeChat[] => [...chats].sort((a, b) => Number(awake(b)) - Number(awake(a)) || b.updatedAt - a.updatedAt);
  const resters = (chats: readonly OfficeChat[]): ReactNode => <ul className="office-rows">{recent(chats).map(chat => <Row key={chat.id} icon={icon(chat.agent)} title={chat.title}
    detail={`${projectName(chat.project)}, ${agoLabel(chat.updatedAt, now)}`} onClick={() => onSelect(chat.id)} />)}</ul>;
  switch (content.kind) {
    case "chat": return <ChatBody {...props} chat={content.chat} now={now} />;
    case "free": return <>
      <p>¿Quién se queda con el despacho?</p>
      <ul className="office-rows">{props.profiles.map(profile => <Row key={profile.id} icon={<AgentIcon kind={profile.provider} size={16} />}
        title={profile.name} detail="Abrir un chat" onClick={() => props.onNewChat(content.project.id, profile.id)} />)}</ul>
    </>;
    case "servers": return <>
      <p>{data.terminals.length ? "Un armario encendido por cada terminal abierta." : "No hay terminales abiertas. Cuando abras una, se encenderá un armario."}</p>
      <ul className="office-rows">{data.terminals.map(terminal => <Row key={terminal.id} icon={<TerminalIcon size={16} />} title={terminal.title} detail={projectName(terminal.project)}
        onClick={() => props.onOpenChat(terminal.id)} />)}</ul>
    </>;
    case "floor": {
      const chats = data.chats.filter(chat => chat.project === content.project.id);
      return <>
        {!chats.length && <p>Todavía no hay chats abiertos en esta planta.</p>}
        <ul className="office-rows">{recent(chats).map(chat => <Row key={chat.id} icon={icon(chat.agent)} title={chat.title} detail={stateText(chat, now)} onClick={() => onSelect(chat.id)} />)}</ul>
        <div className="office-actions">
          <button type="button" className="btn btn-small btn-ghost" onClick={() => props.onOpenProject(content.project.id)}>Abrir proyecto</button>
          <button type="button" className="btn btn-small" onClick={() => props.onHire(content.project.id)}><PlusIcon size={14} />Chat nuevo</button>
        </div>
      </>;
    }
    case "den": {
      const chats = data.chats.filter(chat => chat.agent === content.agent), home = chats.filter(chat => !awake(chat));
      return <>
        <p>{home.length ? "Sus chats descansan aquí. Escríbeles y cruzarán el puente hasta su oficina." : chats.length ? "No hay nadie en casa: todos sus chats están en la oficina." : "No tiene chats abiertos."}</p>
        {resters(home)}
      </>;
    }
    case "canteen": return <>
      <p>{content.chats.length ? "Aquí para el último en responder, y quien ya no cabe en su planta." : "No hay nadie comiendo ahora mismo."}</p>
      {resters(content.chats)}
    </>;
    case "lobby": {
      const listed = data.chats.filter(chat => chat.tasks.total > 0).sort((a, b) => b.updatedAt - a.updatedAt);
      return <>
        <p>{bones.total ? `El esqueleto se completa con las tareas: ${bones.done} de ${bones.total} hechas.` : "El esqueleto está entero: no hay tareas pendientes."}</p>
        <ul className="office-rows">{listed.map(chat => <Row key={chat.id} icon={icon(chat.agent)} title={chat.title}
          detail={`${chat.tasks.done} de ${chat.tasks.total} tareas`} onClick={() => onSelect(chat.id)} />)}</ul>
      </>;
    }
    case "garage": return <>
      <p>{data.changes?.length ? "La furgoneta está cargada: hay cambios sin confirmar o sin subir." : "Garaje vacío: no hay cambios por confirmar ni por subir en los proyectos con chats abiertos."}</p>
      <ul className="office-rows">{data.changes?.map(change => <Row key={change.project} icon={<BranchIcon size={15} />} title={change.name}
        detail={[change.files && `${change.files} ${change.files === 1 ? "archivo" : "archivos"} sin confirmar`, change.ahead && `${change.ahead} ${change.ahead === 1 ? "commit" : "commits"} sin subir`].filter(Boolean).join(", ")}
        onClick={() => props.onOpenProject(change.project)} />)}</ul>
    </>;
    default: return <dl className="office-legend">
      {([
        ["La casa", "Donde descansan los asistentes, cada uno en su planta: Antigravity en la cúpula, Codex en el gimnasio, Claude entre libros y Trex en la cueva."],
        ["Trex", "La oficina general. Tiene una planta por cada proyecto que ves en la barra lateral, con su propio estilo, y un despacho por chat."],
        ["Planta a oscuras", "En ese proyecto no hay nadie trabajando."],
        ["Cruzar el puente", "Al escribir a un chat, su dinosaurio va de casa al despacho. Cuando ves lo que hizo, vuelve."],
        ["Despacho a oscuras", "Su chat está en casa, en espera. Si alguien levanta un cartel, necesita tu respuesta."],
        ["Crías", "Subagentes que hacen recados mientras el chat trabaja."],
        ["Cápsulas entre plantas", "Mensajes que se mandan los chats entre sí."],
        ["Esqueleto del vestíbulo", "Las tareas: se completa cuando están todas hechas."],
        ["Sótano", "Un armario encendido por cada terminal abierta. La furgoneta espera si hay cambios sin confirmar o sin subir, y se va por el túnel al subirlos."],
        ["Volcán", data.usage ? `Asoma entre los dos edificios y crece con el plan que más has gastado. Ahora, ${data.usage.name} va por el ${data.usage.percent} %.` : "Asoma entre los dos edificios y crece con el plan que más has gastado."],
      ] as const).map(([term, text]) => <div key={term}><dt>{term}</dt><dd>{text}</dd></div>)}
    </dl>;
  }
}

function ChatBody({ chat, now, answering, onAnswer, onOpenChat }: Props & { chat: OfficeChat; now: number }) {
  const need = chat.need, asks = need?.kind === "permission";
  return <>
    <p className={`office-state is-${chat.mood}`}>{chat.mood === "work" && <i className="activity-mark" aria-hidden="true" />}{stateText(chat, now)}</p>
    {chat.mood === "idle" && <p>Descansa en casa. Escríbele y cruzará a su despacho.</p>}
    {need && !asks && <p>{need.label}</p>}
    {asks && need.note && <p>{need.note}</p>}
    {asks && (need.full && need.item
      ? <pre className="office-request" tabIndex={0} aria-label="Lo que pide">{need.full}</pre>
      : <p>{need.label}. La petición no cabe aquí: léela entera en el chat antes de responder.</p>)}
    {asks && need.item && answering?.item === need.item && answering.error && <p className="office-error" role="alert">{answering.error}</p>}
    {chat.partner && <p>Trabaja a medias con {AGENT_NAME[chat.partner]}.</p>}
    {chat.babies.length > 0 && <p>{chat.babies.length === 1 ? "Un subagente le ayuda." : `${chat.babies.length} subagentes le ayudan.`}</p>}
    <Bones {...chat.tasks} />
    <div className="office-actions">
      {asks && need.full && need.item ? <>
        <button type="button" className="btn btn-small btn-ghost" onClick={() => onOpenChat(chat.id)}>Abrir chat</button>
        <AnswerButtons chat={chat} answering={answering} onAnswer={onAnswer} />
      </> : <button type="button" className="btn btn-small btn-primary" onClick={() => onOpenChat(chat.id)}>Abrir chat</button>}
    </div>
  </>;
}
