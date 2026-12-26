/** Fichas de la oficina: qué pasa en la sala elegida y qué se puede hacer desde aquí. */
import type { ReactNode } from "react";
import { agoLabel } from "../components/AccountUsage";
import AgentIcon from "../components/AgentIcon";
import { BranchIcon, CloseIcon, TerminalIcon } from "../components/Icons";
import type { AgentProvider } from "../types";
import type { Agent, OfficeChat } from "./building";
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
  | { kind: "servers" | "meeting" | "cafe" | "lobby" | "garage" | "legend" };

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
  onClose: () => void;
};

const TITLES = { free: "Despacho libre", servers: "Servidores", meeting: "Sala de reuniones", cafe: "Cafetería", lobby: "Vestíbulo", garage: "Garaje", legend: "Qué significa" };

export default function OfficeCard(props: Props) {
  const { content, onClose } = props;
  const chat = content.kind === "chat" ? content.chat : null;
  const title = content.kind === "chat" ? content.chat.title : TITLES[content.kind];
  return (
    <aside className="office-card" tabIndex={-1} aria-label={title}>
      <header>
        {chat && <AgentIcon kind={provider(chat.agent)} size={18} />}
        <div>
          <h3>{title}</h3>
          {content.kind === "chat" && <p>{content.chat.profile} en {content.project}</p>}
          {content.kind === "free" && <p>{content.project.name}</p>}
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
  switch (content.kind) {
    case "chat": return <ChatBody {...props} chat={content.chat} now={now} />;
    case "free": return <>
      <p>¿Quién se muda aquí? Se abre un chat nuevo en {content.project.name}.</p>
      <ul className="office-rows">{props.profiles.map(profile => <Row key={profile.id} icon={<AgentIcon kind={profile.provider} size={16} />}
        title={profile.name} detail="Abrir un chat" onClick={() => props.onNewChat(content.project.id, profile.id)} />)}</ul>
    </>;
    case "servers": return <>
      <p>{data.terminals.length ? "Un armario encendido por cada terminal abierta." : "No hay terminales abiertas. Cuando abras una, se encenderá un armario."}</p>
      <ul className="office-rows">{data.terminals.map(terminal => <Row key={terminal.id} icon={<TerminalIcon size={16} />} title={terminal.title} detail={projectName(terminal.project)}
        onClick={() => props.onOpenChat(terminal.id)} />)}</ul>
    </>;
    case "meeting": {
      const pairs = data.chats.filter(chat => chat.partner && chat.mood === "work");
      return <>
        <p>{pairs.length ? "Dos asistentes trabajan juntos en el mismo chat." : "Sala libre. Aquí se reúnen los asistentes de un equipo o de un chat de plan y ejecución mientras trabajan."}</p>
        <ul className="office-rows">{pairs.map(chat => <Row key={chat.id} icon={icon(chat.agent)} title={chat.title}
          detail={`${AGENT_NAME[chat.agent]} y ${AGENT_NAME[chat.partner!]}`} onClick={() => onSelect(chat.id)} />)}</ul>
      </>;
    }
    case "cafe": {
      const resting = data.chats.filter(chat => chat.mood === "idle").sort((a, b) => b.updatedAt - a.updatedAt);
      return <>
        <p>{resting.length ? "Chats en espera. Escríbeles y volverán a su despacho." : "Nadie descansa ahora mismo."}</p>
        <ul className="office-rows">{resting.map(chat => <Row key={chat.id} icon={icon(chat.agent)} title={chat.title}
          detail={`${projectName(chat.project)}, ${agoLabel(chat.updatedAt, now)}`} onClick={() => onSelect(chat.id)} />)}</ul>
      </>;
    }
    case "lobby": {
      const listed = data.chats.filter(chat => chat.tasks.total > 0).sort((a, b) => b.updatedAt - a.updatedAt);
      return <>
        <p>{bones.total ? `El esqueleto se completa con las tareas: ${bones.done} de ${bones.total} hechas.` : "El esqueleto está entero: no hay tareas pendientes."}</p>
        <ul className="office-rows">{listed.map(chat => <Row key={chat.id} icon={icon(chat.agent)} title={chat.title}
          detail={`${chat.tasks.done} de ${chat.tasks.total} tareas`} onClick={() => onSelect(chat.id)} />)}</ul>
      </>;
    }
    case "garage": return <>
      <p>{data.changes.length ? "La furgoneta está cargada: hay cambios sin confirmar o sin subir." : "Garaje vacío: no hay cambios por confirmar ni por subir en los proyectos con chats abiertos."}</p>
      <ul className="office-rows">{data.changes.map(change => <Row key={change.project} icon={<BranchIcon size={15} />} title={change.name}
        detail={[change.files && `${change.files} ${change.files === 1 ? "archivo" : "archivos"} sin confirmar`, change.ahead && `${change.ahead} ${change.ahead === 1 ? "commit" : "commits"} sin subir`].filter(Boolean).join(", ")}
        onClick={() => props.onOpenProject(change.project)} />)}</ul>
    </>;
    default: return <dl className="office-legend">
      {([
        ["Plantas y despachos", "Cada planta es un proyecto y cada despacho, un chat."],
        ["Despacho encendido", "Ese chat está trabajando. Si levanta un cartel, espera tu respuesta."],
        ["Crías", "Subagentes que hacen recados mientras el chat trabaja."],
        ["Cafetería", "Chats en espera. Los que llevan más tiempo duermen en su despacho, a oscuras."],
        ["Cápsulas en los tubos", "Mensajes que se mandan los chats entre sí."],
        ["Esqueleto del vestíbulo", "Las tareas: se completa cuando están todas hechas."],
        ["Furgoneta", "Cambios sin confirmar o sin subir en tus proyectos."],
        ["Armarios encendidos", "Terminales abiertas."],
        ["Volcán", data.usage ? `Se ve desde la sala de reuniones y crece con el plan que más has gastado. Ahora, ${data.usage.name} va por el ${data.usage.percent} %.` : "Se ve desde la sala de reuniones y crece con el plan que más has gastado."],
      ] as const).map(([term, text]) => <div key={term}><dt>{term}</dt><dd>{text}</dd></div>)}
    </dl>;
  }
}

function ChatBody({ chat, now, answering, onAnswer, onOpenChat }: Props & { chat: OfficeChat; now: number }) {
  const need = chat.need, asks = need?.kind === "permission";
  return <>
    <p className={`office-state is-${chat.mood}`}>{chat.mood === "work" && <i className="activity-mark" aria-hidden="true" />}{stateText(chat, now)}</p>
    {need && !asks && <p>{need.label}</p>}
    {asks && need.note && <p>{need.note}</p>}
    {asks && (need.full && need.item
      ? <pre className="office-request" tabIndex={0} aria-label="Lo que pide">{need.full}</pre>
      : <p>{need.label}. La petición no cabe aquí: léela entera en el chat antes de responder.</p>)}
    {asks && need.item && answering?.item === need.item && answering.error && <p className="office-error" role="alert">{answering.error}</p>}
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
