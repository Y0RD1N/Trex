import { useEffect, useId, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import type { AgentProvider, TabState } from "../types";
import { nativeSubagents, type NativeChild, type NativeEntry, type NativeStatus } from "../nativeSubagents";
import { AssistantText } from "./chat/ChatItems";
import { ChevronIcon } from "./Icons";
import "./NativeSubagents.css";

export type SubagentSelection = { tab: string; id: string; source: "native" | "team" };
type BranchItem = Pick<NativeChild, "id" | "title" | "status" | "parent"> & { source: SubagentSelection["source"] };

const labels: Record<NativeStatus, string> = {
  starting: "Iniciando", running: "En curso", waiting: "Espera una respuesta", idle: "En reposo",
  completed: "Completado", failed: "Falló", interrupted: "Interrumpido", unknown: "Estado sin confirmar",
};
const glyphs: Record<NativeStatus, string> = {
  starting: "◌", running: "◉", waiting: "◈", idle: "○", completed: "✓", failed: "×", interrupted: "–", unknown: "◌",
};
const providers: Record<AgentProvider, string> = { codex: "Codex", claude: "Claude", antigravity: "Antigravity", trex: "Trex CLI" };

function BranchRows({ items, selected, select }: {
  items: BranchItem[]; selected?: SubagentSelection; select: (item: BranchItem) => void;
}) {
  const nativeIds = new Set(items.filter(item => item.source === "native").map(item => item.id));
  const render = (item: BranchItem, ancestors: readonly string[]): ReactNode => {
    if (ancestors.includes(item.id)) return null;
    const children = item.source === "native" ? items.filter(child => child.source === "native" && child.parent === item.id) : [];
    const active = selected?.id === item.id && selected.source === item.source;
    return <li key={item.source + ":" + item.id}>
      <button type="button" className="native-child-row" aria-current={active ? "page" : undefined}
        title={item.title + " · " + labels[item.status] + " · " + (item.source === "team" ? "Equipo Trex" : "Subagente nativo")}
        onClick={() => select(item)}>
        <span className="native-child-status" data-state={item.status} aria-hidden="true">{glyphs[item.status]}</span>
        <span className="native-child-name">{item.title}</span>
        <span className="native-sr">{labels[item.status]}</span>
        {item.source === "team" && <small className="native-team-label">Equipo</small>}
      </button>
      {children.length > 0 && <ul className="native-branch">{children.map(child => render(child, [...ancestors, item.id]))}</ul>}
    </li>;
  };
  return <>{items.filter(item => item.source === "team" || !nativeIds.has(item.parent)).map(item => render(item, []))}</>;
}

export function SubagentBranch({ tab, selected, select, renderChat }: {
  tab: TabState; selected?: SubagentSelection; select: (selection: SubagentSelection) => void;
  renderChat: (toggle?: ReactNode, count?: number) => ReactNode;
}) {
  const store = nativeSubagents(tab.id);
  const children = useSyncExternalStore(store.subscribe, store.getSnapshot);
  const teamStates = useSyncExternalStore(store.subscribe, store.getTeamSnapshot);
  const id = useId();
  const [expanded, setExpanded] = useState(true);
  const active = selected?.tab === tab.id ? selected : undefined;
  const activeId = active?.source === "native" ? store.resolve(active.id) : active?.id;
  useEffect(() => {
    if (active) setExpanded(true);
  }, [active]);
  useEffect(() => {
    if (!store.rootId && tab.conversationId && !tab.agentTeam && !tab.agentRoom) store.bind(tab.conversationId);
  }, [store, tab.conversationId, tab.agentTeam, tab.agentRoom]);
  const items: BranchItem[] = [
    ...children.map(child => ({ ...child, source: "native" as const })),
    ...tab.agentTeam?.workers.flatMap(member => {
      const status = teamStates.get(member.id);
      return status || member.conversationId ? [{
        id: member.id, parent: tab.id, status: status ?? "unknown", title: member.name, source: "team" as const,
      }] : [];
    }) ?? [],
  ];
  if (!items.length) return renderChat();
  return <>
    {renderChat(<button type="button" className="native-branch-toggle" aria-controls={id} aria-expanded={expanded}
      title={expanded ? "Contraer subagentes" : "Expandir subagentes"}
      aria-label={(expanded ? "Contraer " : "Expandir ") + items.length + " subagentes"}
      onClick={() => setExpanded(value => !value)}><ChevronIcon size={12} /></button>, items.length)}
    <ul className="native-branch" id={id} hidden={!expanded} aria-label="Subagentes">
      <BranchRows items={items} selected={active && activeId ? { ...active, id: activeId } : undefined}
        select={item => select({ tab: tab.id, id: item.id, source: item.source })} />
    </ul>
  </>;
}

export function NativeSubagentView({ tab, id, provider, onBack }: {
  tab: string; id: string; provider: AgentProvider; onBack: () => void;
}) {
  const store = nativeSubagents(tab);
  const children = useSyncExternalStore(store.subscribe, store.getSnapshot);
  const child = children.find(item => item.id === store.resolve(id));
  const [page, setPage] = useState<{ key: string; entries: NativeEntry[]; nextCursor?: string; failed?: boolean }>();
  const [pending, setPending] = useState<string | null>(null);
  const [view, setView] = useState<"activity" | "transcript">("activity");
  const back = useRef<HTMLButtonElement>(null);
  useEffect(() => { back.current?.focus(); }, []);
  const transcriptId = child?.transcriptId;
  const childId = child?.id;
  const root = store.rootId;
  const pageKey = root + ":" + childId + ":" + transcriptId;
  const hasPage = page?.key === pageKey;
  useEffect(() => {
    if (!childId || !transcriptId || hasPage) return;
    const current = store.getSnapshot().find(item => item.id === childId);
    if (!current || !store.canRead(current)) return;
    let keep = true;
    setPending(pageKey);
    void store.read(current).then(result => {
      if (keep) { setPage({ key: pageKey, ...result }); setPending(null); }
    }, () => {
      if (keep) { setPage({ key: pageKey, entries: [], failed: true }); setPending(null); }
    });
    return () => { keep = false; };
  }, [childId, transcriptId, store, hasPage, pageKey]);

  const loadEarlier = (): void => {
    if (!child || !hasPage || !page?.nextCursor || pending) return;
    const cursor = page.nextCursor;
    setPending(pageKey);
    void store.read(child, cursor).then(result => {
      setPage(previous => previous?.key === pageKey ? {
        key: pageKey, entries: [...result.entries, ...previous.entries],
        nextCursor: result.nextCursor === cursor ? undefined : result.nextCursor,
      } : previous);
    }, () => {
      setPage(previous => previous?.key === pageKey ? { ...previous, failed: true } : previous);
    }).finally(() => setPending(previous => previous === pageKey ? null : previous));
  };
  const combined = new Map<string, NativeEntry>();
  if (hasPage) for (const entry of page?.entries ?? []) combined.set(entry.kind + ":" + entry.id, entry);
  for (const entry of child?.entries ?? []) combined.set(entry.kind + ":" + entry.id, entry);
  const entries = [...combined.values()].filter(entry => view === "activity" ? entry.kind === "activity" : entry.kind !== "activity");
  return <section className="native-subagent-view" aria-label="Detalle de subagente nativo">
    <button ref={back} type="button" className="native-back" onClick={onBack}>← Volver al chat</button>
    {!child ? <p>El subagente ya no está disponible en esta conversación.</p> : <>
      <p className="native-detail-provider">Subagente nativo · {providers[provider]}</p>
      <h2>{child.title}</h2>
      <div className="native-detail-meta" aria-live="polite">
        <span className="native-child-status" data-state={child.status}>{glyphs[child.status]} {labels[child.status]}</span>
        <span>{child.historical ? "Historial recuperado" : child.status === "unknown" ? "Actividad parcial" : "Actividad observada"}</span>
      </div>
      {child.prompt && <div className="native-assignment"><strong>Encargo</strong><p>{child.prompt}</p></div>}
      <div className="native-detail-tabs" aria-label="Contenido del detalle">
        <button type="button" aria-pressed={view === "activity"} onClick={() => setView("activity")}>Actividad</button>
        <button type="button" aria-pressed={view === "transcript"} onClick={() => setView("transcript")}>Transcripción</button>
      </div>
      {hasPage && page?.failed && <div className="native-detail-tabs">
        <p className="native-detail-provider">El proveedor no devolvió todo el historial.</p>
        <button type="button" onClick={() => { if (page.nextCursor) loadEarlier(); else setPage(undefined); }}>Reintentar</button>
      </div>}
      {hasPage && page?.nextCursor && !page.failed && <button className="native-back" disabled={pending === pageKey} onClick={loadEarlier}>Cargar historial anterior</button>}
      {pending === pageKey && <p className="native-detail-provider" role="status">Cargando historial…</p>}
      {entries.length ? <ol className="native-detail-entries">
        {entries.map(entry => <li key={entry.kind + ":" + entry.id}>
          {entry.at && <time dateTime={new Date(entry.at).toISOString()}>{new Date(entry.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</time>}
          {entry.kind === "activity" ? <p>{entry.text}</p> : <AssistantText text={entry.text} streaming={false} actions={false} />}
        </li>)}
      </ol> : <p className="native-detail-provider">{view === "activity" ? "Todavía no hay actividad registrada." : "Todavía no hay transcripción disponible."}</p>}
    </>}
  </section>;
}
