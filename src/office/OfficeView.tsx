import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatError } from "../api";
import { CloseIcon, QuestionIcon } from "../components/Icons";
import { isGeneral } from "../general";
import { useReducedMotion } from "../hooks/useReducedMotion";
import { remoteBridge } from "../remoteBridge";
import type { AgentNotice, AgentProvider, Project, TabState } from "../types";
import { bonesShown, buildOffice, isAgentRoom, lavaLevel, partnerOf, placeAll, summarize, type OfficeChat, type Room } from "./building";
import OfficeCard, { AGENT_NAME, AnswerButtons, isBrief, stateText, type Answering, type CardContent } from "./OfficeCard";
import OfficeStage, { type StageHandle } from "./OfficeStage";
import type { Light } from "./paint";
import { useOffice, type OfficeMail } from "./useOffice";
import "./office.css";

type Props = {
  tabs: readonly TabState[];
  /** En el orden de la barra lateral, con General delante. */
  projects: readonly Project[];
  activeProjectId: string | null;
  profiles: readonly { id: string; name: string; provider: AgentProvider }[];
  notices: readonly AgentNotice[];
  seenAt: (tab: string) => number;
  onOpenChat: (tab: string) => void;
  onOpenProject: (project: string) => void;
  onNewChat: (project: string, profile: string) => void;
  onClose: () => void;
};
type Selection = { type: "chat"; id: string } | { type: "room"; key: string } | { type: "legend" } | null;

const LIGHT_KEY = "trex:office-light";
const LIGHTS = [["auto", "Auto"], ["day", "Día"], ["evening", "Tarde"], ["night", "Noche"]] as const;
type LightChoice = (typeof LIGHTS)[number][0];
const lightNow = (): Light => { const hour = new Date().getHours(); return hour >= 7 && hour < 18 ? "day" : hour >= 18 && hour < 21 ? "evening" : "night"; };
const savedLight = (): LightChoice => {
  try { const saved = localStorage.getItem(LIGHT_KEY); return LIGHTS.find(([id]) => id === saved)?.[0] ?? "auto"; } catch { return "auto"; }
};

export default function OfficeView({ tabs, projects, activeProjectId, profiles, notices, seenAt, onOpenChat, onOpenProject, onNewChat, onClose }: Props) {
  const still = useReducedMotion();
  const root = useRef<HTMLElement>(null), stage = useRef<StageHandle>(null);
  const mail = useCallback((item: OfficeMail) => stage.current?.send(item.id, item.from, item.to), []);
  const data = useOffice({ tabs, projects, notices, general: isGeneral, seenAt }, mail);
  const [selection, setSelection] = useState<Selection>(null);
  const [answering, setAnswering] = useState<Answering>(null);
  const [art, setArt] = useState<"loading" | "ready" | "failed">("loading");

  const [choice, setChoice] = useState(savedLight);
  const [clock, setClock] = useState(lightNow);
  useEffect(() => { const timer = setInterval(() => setClock(lightNow()), 60_000); return () => clearInterval(timer); }, []);
  const light = choice === "auto" ? clock : choice;

  const { chats } = data;
  const names = useMemo(() => projects.map(({ id, name }) => ({ id, name })), [projects]);
  const projectName = (id: string): string => names.find(project => project.id === id)?.name ?? "trex";
  const building = useMemo(() => buildOffice(names, chats, activeProjectId), [names, chats, activeProjectId]);
  const spots = useMemo(() => placeAll(building, chats), [building, chats]);
  const byId = useMemo(() => new Map(chats.map(chat => [chat.id, chat])), [chats]);
  const bones = bonesShown(chats), summary = summarize(chats);
  const lava = lavaLevel(data.usage?.percent ?? null), van = data.changes.length > 0, partner = partnerOf(chats);
  const extras = useMemo(() => ({ bones: bones.bones, lava, van, terminals: data.terminals.length, partner, activeProject: activeProjectId }),
    [bones.bones, lava, van, data.terminals.length, partner, activeProjectId]);

  // Lo que se eligió puede haberse cerrado mientras tanto.
  const room = selection?.type === "room" ? building.rooms.find(item => item.key === selection.key) : undefined;
  const chosen = selection?.type === "chat" ? byId.get(selection.id) : undefined;
  let content: CardContent | null = null;
  if (chosen) content = { kind: "chat", chat: chosen, project: projectName(chosen.project) };
  else if (room?.kind === "free" && room.project) content = { kind: "free", project: { id: room.project, name: projectName(room.project) } };
  else if (room && ["servers", "meeting", "cafe", "lobby", "garage"].includes(room.kind)) content = { kind: room.kind as "servers" };
  else if (selection?.type === "legend") content = { kind: "legend" };
  const focus = chosen ? spots.get(chosen.id)?.room ?? null : room && content ? room.key : null;

  /** Con el foco en el edificio, las flechas lo desplazan y Esc cierra la oficina. */
  const ground = (): HTMLElement | null => root.current?.querySelector<HTMLElement>(".office-scroll") ?? null;
  const origin = useRef<string | null>(null);
  const select = (next: Selection, from: string | null): void => { origin.current = from; setSelection(next); };
  const close = (): void => {
    setSelection(null);
    const from = origin.current;
    (from && root.current?.querySelector<HTMLElement>(`[data-room="${CSS.escape(from)}"]`) || ground())?.focus({ preventScroll: true });
  };
  const shown = content && (content.kind === "chat" ? content.chat.id : content.kind === "free" ? room!.key : content.kind);
  useEffect(() => { if (shown) root.current?.querySelector<HTMLElement>(".office-card")?.focus({ preventScroll: true }); }, [shown]);
  useEffect(() => { ground()?.focus({ preventScroll: true }); }, []);

  // En la ventana: al responder, el botón con el foco desaparece y la tecla llegaría al documento.
  const back = useRef<() => void>(onClose); back.current = content ? close : onClose;
  useEffect(() => {
    const onKey = (event: KeyboardEvent): void => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (event.target !== document.body && !root.current?.contains(event.target as Node)) return;
      if (document.querySelector('[aria-modal="true"], [role="alertdialog"]')) return;
      event.preventDefault();
      back.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const label = (item: Room): string | null => {
    if (item.chat && isAgentRoom(item.kind)) {
      const chat = byId.get(item.chat);
      return chat ? `${chat.title}. ${AGENT_NAME[chat.agent]} en ${projectName(chat.project)}. ${stateText(chat, Date.now())}` : null;
    }
    switch (item.kind) {
      case "free": return `Despacho libre en ${projectName(item.project!)}`;
      case "servers": return `Servidores: ${data.terminals.length === 1 ? "una terminal abierta" : `${data.terminals.length} terminales abiertas`}`;
      case "meeting": return partner ? "Sala de reuniones, ocupada" : "Sala de reuniones, libre";
      case "cafe": return "Cafetería: chats en espera";
      case "lobby": return bones.total ? `Vestíbulo: ${bones.done} de ${bones.total} tareas hechas` : "Vestíbulo: sin tareas pendientes";
      case "garage": return van ? "Garaje: hay cambios sin confirmar o sin subir" : "Garaje: sin cambios pendientes";
      default: return null;
    }
  };

  const answer = (chat: OfficeChat, allowed: boolean): void => {
    const item = chat.need?.item;
    if (!item) return;
    // Los botones quedan parados hasta que la petición desaparece: no se responde dos veces.
    setAnswering({ item, error: null });
    remoteBridge.run(chat.id, { kind: "answer", item, allowed, remember: false, choices: null })
      .catch(failure => setAnswering({ item, error: formatError(failure) }));
  };
  const waiting = summary.action === "ask" && summary.chat ? byId.get(summary.chat) : undefined;
  const brief = waiting && isBrief(waiting) && chats.filter(chat => chat.mood === "ask").length === 1 ? waiting : undefined;

  const start = useRef<string | null | undefined>(undefined);
  if (start.current === undefined) start.current = chats.find(chat => chat.mood === "ask")?.id ?? building.rooms.find(item => item.project === activeProjectId)?.key ?? null;

  return (
    <section ref={root} className="office" aria-label="Oficina" data-light={light}>
      <OfficeStage ref={stage} building={building} chats={byId} spots={spots} extras={extras} light={light} focus={focus} start={start.current} still={still}
        label={label} onReady={ready => setArt(ready ? "ready" : "failed")} onChat={id => select({ type: "chat", id }, id)}
        onRoom={item => select(item.chat ? { type: "chat", id: item.chat } : { type: "room", key: item.key }, item.key)} />
      {art !== "ready" && <p className="office-loading" role="status">{art === "loading"
        ? <><i className="activity-mark" aria-hidden="true" />Abriendo la oficina…</> : "No se pudieron leer los dibujos de la oficina. Ciérrala y vuelve a abrirla."}</p>}

      <div className="office-bar">
        {focus && content ? <button type="button" className="office-pill office-whole" onClick={close}>Ver todo</button> : <h2 className="office-pill">Oficina</h2>}
        <span className="office-gap" />
        <fieldset className="office-pill office-lights">
          <legend className="sr-only">Luz</legend>
          {LIGHTS.map(([id, name]) => <label key={id}><input type="radio" name="office-light" value={id} checked={choice === id} onChange={() => {
            setChoice(id);
            try { localStorage.setItem(LIGHT_KEY, id); } catch { /* Sin guardar: vale para esta vez. */ }
          }} /><span>{name}</span></label>)}
        </fieldset>
        <button type="button" className="office-pill office-help" aria-label="Qué significa" aria-pressed={content?.kind === "legend"}
          onClick={() => content?.kind === "legend" ? close() : select({ type: "legend" }, null)}><QuestionIcon size={16} /><span>Qué significa</span></button>
        <button type="button" className="office-pill office-close" aria-label="Cerrar la oficina" onClick={onClose}><CloseIcon size={16} /></button>
      </div>

      {content && <OfficeCard key={shown} content={content} data={data} profiles={profiles} projectName={projectName} answering={answering} bones={bones}
        onAnswer={answer} onOpenChat={onOpenChat} onOpenProject={onOpenProject} onNewChat={onNewChat} onSelect={id => select({ type: "chat", id }, id)} onClose={close} />}

      <footer className="office-summary" hidden={!!content}>
        <p role="status">{brief ? <>«{brief.title}» pide permiso para ejecutar <code>{brief.need!.full}</code></> : summary.text}</p>
        {brief && answering?.item === brief.need!.item && answering.error && <p className="office-error" role="alert">{answering.error}</p>}
        {brief ? <AnswerButtons chat={brief} answering={answering} onAnswer={answer} />
          : summary.chat && <button type="button" className="btn btn-small btn-primary" onClick={() => select({ type: "chat", id: summary.chat! }, summary.chat)}>
            {summary.action === "ask" ? "Ver qué pide" : "Ver quién"}</button>}
      </footer>
    </section>
  );
}
