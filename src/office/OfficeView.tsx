import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatError } from "../api";
import { CloseIcon, QuestionIcon } from "../components/Icons";
import { isGeneral } from "../general";
import { useReducedMotion } from "../hooks/useReducedMotion";
import { remoteBridge } from "../remoteBridge";
import type { AgentNotice, AgentProvider, Project, TabState } from "../types";
import { awake, bonesShown, buildOffice, denOf, lavaLevel, placeAll, summarize, type Agent, type Floor, type OfficeChat, type OfficeProject, type Placement, type Room } from "./building";
import { hourOf, lightAt, type Light } from "./daylight";
import OfficeCard, { AGENT_NAME, AnswerButtons, isBrief, stateText, type Answering, type CardContent } from "./OfficeCard";
import OfficeStage, { type StageHandle } from "./OfficeStage";
import type { Area } from "./stage";
import { useOffice, type OfficeMail } from "./useOffice";
import "./office.css";

type Props = {
  tabs: readonly TabState[];
  projects: readonly Project[];
  /** Los que se ven en la barra lateral, en su orden y con General delante: una planta para cada uno. */
  visible: readonly string[];
  /** Proyecto recién pulsado en la barra lateral. */
  visit: { project: string } | null;
  activeProjectId: string | null;
  profiles: readonly { id: string; name: string; provider: AgentProvider }[];
  notices: readonly AgentNotice[];
  seenAt: (tab: string) => number;
  onOpenChat: (tab: string) => void;
  onOpenProject: (project: string) => void;
  onNewChat: (project: string, profile: string) => void;
  onClose: () => void;
};
/** `at` es la sala donde se pulsó; sin ella, la cámara va adonde esté el dinosaurio. */
type Selection = { type: "chat"; id: string; at?: string } | { type: "room"; key: string } | { type: "new"; project: string; at: string | null } | { type: "legend" } | null;

const AREAS = [["all", "Todo"], ["home", "Casa"], ["hq", "Trex"]] as const;
const LIGHT_KEY = "trex:office-light";
const LIGHTS = [["auto", "Auto"], ["morning", "Mañana"], ["day", "Día"], ["evening", "Tarde"], ["night", "Noche"]] as const;
type LightChoice = (typeof LIGHTS)[number][0];
const savedLight = (): LightChoice => {
  try { const saved = localStorage.getItem(LIGHT_KEY); return LIGHTS.find(([id]) => id === saved)?.[0] ?? "auto"; } catch { return "auto"; }
};

export default function OfficeView({ tabs, projects, visible, visit, activeProjectId, profiles, notices, seenAt, onOpenChat, onOpenProject, onNewChat, onClose }: Props) {
  const still = useReducedMotion();
  const root = useRef<HTMLElement>(null), stage = useRef<StageHandle>(null);
  // Lo que pasa en un proyecto que no está a la vista tampoco se ve aquí: ni sus chats, ni sus terminales, ni sus cambios.
  const listed = useMemo(() => new Set(visible), [visible]);
  const cast = useRef<ReadonlySet<string>>(new Set());
  const mail = useCallback((item: OfficeMail) => { if (cast.current.has(item.from) || cast.current.has(item.to)) stage.current?.send(item.id, item.from, item.to); }, []);
  const everything = useOffice({ tabs, projects, notices, general: isGeneral, seenAt }, mail);
  const data = useMemo(() => {
    const here = (item: { project: string }): boolean => listed.has(item.project);
    return { ...everything, chats: everything.chats.filter(here), terminals: everything.terminals.filter(here), changes: everything.changes?.filter(here) ?? null };
  }, [everything, listed]);
  cast.current = useMemo(() => new Set(data.chats.map(chat => chat.id)), [data.chats]);
  const [selection, setSelection] = useState<Selection>(null);
  const [area, setArea] = useState<Area>("all");
  const [answering, setAnswering] = useState<Answering>(null);
  const [art, setArt] = useState<"loading" | "ready" | "failed">("loading");

  const [choice, setChoice] = useState(savedLight);
  const [hour, setHour] = useState(() => hourOf(new Date()));
  useEffect(() => {
    const tick = (): void => setHour(hourOf(new Date()));
    const timer = setInterval(tick, 60_000);
    // Al volver de otra ventana o de la suspensión, la hora se pone al día en el acto.
    document.addEventListener("visibilitychange", tick);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", tick); };
  }, []);
  const now = lightAt(hour), light: Light = choice === "auto" ? now : choice;

  const { chats } = data;
  const projectName = (id: string): string => projects.find(project => project.id === id)?.name ?? "trex";
  // Por su contenido: la lista de proyectos es otra cada vez que se guarda la configuración.
  const roll = JSON.stringify(visible.flatMap(id => projects.filter(project => project.id === id).map(({ name }) => ({ id, name, general: isGeneral(id) }))));
  const building = useMemo(() => buildOffice(JSON.parse(roll) as OfficeProject[], chats), [roll, chats]);
  // Quien sigue en la misma sala conserva su asiento.
  const seated = useRef<Placement["spots"]>(new Map());
  const placement = useMemo(() => {
    const next = placeAll(building, chats, seated.current);
    seated.current = next.spots;
    return next;
  }, [building, chats]);
  const { spots } = placement;
  const byId = useMemo(() => new Map(chats.map(chat => [chat.id, chat])), [chats]);
  const bones = bonesShown(chats), summary = summarize(chats);
  const lava = lavaLevel(data.usage?.percent ?? null), van = data.changes && data.changes.length > 0;
  const extras = useMemo(() => ({ bones: bones.bones, lava, van, terminals: data.terminals.length, activeProject: activeProjectId }),
    [bones.bones, lava, van, data.terminals.length, activeProjectId]);

  // Lo que se eligió puede haberse cerrado mientras tanto.
  const key = selection?.type === "room" ? selection.key : null;
  const room = building.rooms.find(item => item.key === key), floor = building.floors.find(item => item.key === key);
  const chosen = selection?.type === "chat" ? byId.get(selection.id) : undefined;
  const named = (id: string): { id: string; name: string } => ({ id, name: projectName(id) });
  let content: CardContent | null = null;
  if (chosen) content = { kind: "chat", chat: chosen, project: projectName(chosen.project) };
  else if (selection?.type === "new") content = { kind: "free", project: named(selection.project) };
  else if (selection?.type === "legend") content = { kind: "legend" };
  else if (floor?.project) content = { kind: "floor", project: floor.project };
  else if (room?.kind === "free" && room.project) content = { kind: "free", project: named(room.project) };
  else if (room?.kind === "den") content = { kind: "den", agent: room.agent! };
  else if (room?.kind === "canteen") content = { kind: "canteen", chats: chats.filter(chat => spots.get(chat.id)?.room === room.key) };
  else if (room?.kind === "servers" || room?.kind === "lobby" || room?.kind === "garage") content = { kind: room.kind };
  const office = selection?.type === "chat" && selection.at ? building.rooms.find(item => item.key === selection.at)?.key : undefined;
  const focus = chosen ? office ?? spots.get(chosen.id)?.room ?? denOf(chosen.agent) : selection?.type === "new" ? selection.at : content ? key : null;

  /** Con el foco en el edificio, las flechas lo desplazan y Esc cierra la oficina. */
  const ground = (): HTMLElement | null => root.current?.querySelector<HTMLElement>(".office-scroll") ?? null;
  const origin = useRef<string | null>(null);
  const select = (next: Selection, from: string | null): void => { origin.current = from; setSelection(next); };
  const close = (): void => {
    setSelection(null);
    const from = origin.current;
    (from && root.current?.querySelector<HTMLElement>(`[data-room="${CSS.escape(from)}"]`) || ground())?.focus({ preventScroll: true });
  };
  // Pulsar un proyecto en la barra lateral lleva a su planta; pulsarlo otra vez, también.
  const visited = useRef(visit);
  useEffect(() => {
    if (!visit || visited.current === visit) return;
    visited.current = visit;
    const place = building.floors.find(item => item.sign && item.project?.id === visit.project);
    if (place) select({ type: "room", key: place.key }, place.key);
  }, [visit, building]);
  const shown = content && (content.kind === "chat" ? content.chat.id : content.kind === "free" ? `new-${content.project.id}` : content.kind === "floor" ? content.project.id : content.kind === "den" ? content.agent : content.kind);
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

  const count = (amount: number, one: string, many: string): string => amount === 1 ? one : `${amount} ${many}`;
  const resting = (agent: Agent | null): number => chats.filter(chat => !awake(chat) && (!agent || chat.agent === agent)).length;
  const label = (item: Room): string | null => {
    if (item.chat) {
      const chat = byId.get(item.chat);
      return chat ? `${chat.title}. ${AGENT_NAME[chat.agent]} en ${projectName(chat.project)}. ${stateText(chat, Date.now())}` : null;
    }
    switch (item.kind) {
      case "free": return item.project && `Despacho libre en ${projectName(item.project)}`;
      case "servers": return `Servidores: ${count(data.terminals.length, "una terminal abierta", "terminales abiertas")}`;
      case "den": return `Casa, planta de ${AGENT_NAME[item.agent!]}: ${count(resting(item.agent), "un chat descansa", "chats descansan")}`;
      case "canteen": return "Casa, comedor";
      case "lobby": return bones.total ? `Vestíbulo: ${bones.done} de ${bones.total} tareas hechas` : "Vestíbulo: sin tareas pendientes";
      case "garage": return van ? "Garaje: hay cambios sin confirmar o sin subir" : "Garaje: sin cambios pendientes";
      default: return null;
    }
  };
  const floorLabel = ({ project }: Floor): string | null => project && `Planta de ${project.name}: ${count(chats.filter(chat => chat.project === project.id).length, "un chat", "chats")}`;

  const answer = (chat: OfficeChat, allowed: boolean): void => {
    const item = chat.need?.item;
    if (!item) return;
    // Los botones quedan parados hasta que la petición desaparece: no se responde dos veces.
    setAnswering({ item, error: null });
    remoteBridge.run(chat.id, { kind: "answer", item, allowed, remember: false, choices: null })
      .catch(failure => setAnswering({ item, error: formatError(failure) }));
  };
  // Si la oficina está vacía porque la barra lateral esconde proyectos, se dice.
  const hidden = chats.length ? null : !visible.some(id => !isGeneral(id)) && projects.some(project => !isGeneral(project.id)) ? "No hay proyectos a la vista. Elige en la barra lateral los que quieras ver aquí."
    : everything.chats.length ? "No hay chats abiertos en los proyectos que ves en la barra lateral." : null;
  const waiting = summary.action === "ask" && summary.chat ? byId.get(summary.chat) : undefined;
  const brief = waiting && isBrief(waiting) && chats.filter(chat => chat.mood === "ask").length === 1 ? waiting : undefined;

  const start = useRef<string | null | undefined>(undefined);
  if (start.current === undefined) start.current = chats.find(chat => chat.mood === "ask")?.id ?? building.rooms.find(item => item.project === activeProjectId)?.key ?? null;

  return (
    <section ref={root} className="office" aria-label="Oficina" data-light={light}>
      <OfficeStage ref={stage} building={building} chats={byId} placement={placement} extras={extras} light={light} hour={hour} focus={focus} area={area} start={start.current} still={still}
        label={label} floorLabel={floorLabel} onFloor={item => select({ type: "room", key: item.key }, item.key)} onReady={ready => setArt(ready ? "ready" : "failed")} onChat={id => select({ type: "chat", id }, id)}
        onRoom={item => select(item.chat ? { type: "chat", id: item.chat, at: item.key } : { type: "room", key: item.key }, item.key)} />
      {art !== "ready" && <p className="office-loading" role="status">{art === "loading"
        ? <><i className="activity-mark" aria-hidden="true" />Abriendo la oficina…</> : "No se pudieron leer los dibujos de la oficina. Ciérrala y vuelve a abrirla."}</p>}

      <div className="office-bar">
        <h2 className="office-pill">Oficina</h2>
        {/* Con una ficha abierta no hay ninguna marcada: elegir cualquiera la cierra y vuelve a esa vista. */}
        <fieldset className="office-pill office-picks office-areas">
          <legend className="sr-only">Qué se ve</legend>
          {AREAS.map(([id, name]) => <label key={id}><input type="radio" name="office-area" value={id} checked={!focus && area === id} onChange={() => { setSelection(null); setArea(id); }} /><span>{name}</span></label>)}
        </fieldset>
        <span className="office-gap" />
        <fieldset className="office-pill office-picks office-lights">
          <legend className="sr-only">Luz</legend>
          {LIGHTS.map(([id, name]) => <label key={id} data-now={choice === "auto" && id === now || undefined}
            title={id === "auto" ? `Sigue la hora del equipo. Ahora: ${LIGHTS.find(([other]) => other === now)![1].toLowerCase()}` : undefined}><input type="radio" name="office-light" value={id} checked={choice === id} onChange={() => {
            setChoice(id);
            try { localStorage.setItem(LIGHT_KEY, id); } catch { /* Sin guardar: vale para esta vez. */ }
          }} /><span>{name}</span></label>)}
        </fieldset>
        <button type="button" className="office-pill office-help" aria-label="Qué significa" aria-pressed={content?.kind === "legend"}
          onClick={() => content?.kind === "legend" ? close() : select({ type: "legend" }, null)}><QuestionIcon size={16} /><span>Qué significa</span></button>
        <button type="button" className="office-pill office-close" aria-label="Cerrar la oficina" onClick={onClose}><CloseIcon size={16} /></button>
      </div>

      {content && <OfficeCard key={shown} content={content} data={data} profiles={profiles} projectName={projectName} answering={answering} bones={bones}
        onAnswer={answer} onOpenChat={onOpenChat} onOpenProject={onOpenProject} onNewChat={onNewChat} onSelect={id => select({ type: "chat", id }, id)} onHire={project => setSelection({ type: "new", project, at: focus })} onClose={close} />}

      <footer className="office-summary" hidden={!!content}>
        <p role="status">{brief ? <>«{brief.title}» pide permiso para ejecutar <code>{brief.need!.full}</code></> : hidden ?? summary.text}</p>
        {brief && answering?.item === brief.need!.item && answering.error && <p className="office-error" role="alert">{answering.error}</p>}
        {brief ? <AnswerButtons chat={brief} answering={answering} onAnswer={answer} />
          : summary.chat && <button type="button" className="btn btn-small btn-primary" onClick={() => select({ type: "chat", id: summary.chat! }, summary.chat)}>
            {summary.action === "ask" ? "Ver qué pide" : "Ver quién"}</button>}
      </footer>
    </section>
  );
}
