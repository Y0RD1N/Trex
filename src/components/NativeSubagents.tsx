import { useEffect, useId, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from "react";
import type { AgentProvider, TabState } from "../types";
import { nativeSubagents, type NativeChild, type NativeEntry, type NativeStatus } from "../nativeSubagents";
import { AssistantText } from "./chat/ChatItems";
import { ChevronIcon } from "./Icons";
import "./NativeSubagents.css";

export type SubagentSelection = { tab: string; id: string; source: "native" | "team" };
type BranchItem = Pick<NativeChild, "id" | "title" | "status" | "parent"> & { source: SubagentSelection["source"] };

const labels: Record<NativeStatus, string> = {
  starting: "Iniciando", running: "En curso", waiting: "Espera una respuesta", idle: "En reposo",
  completed: "Finalizado", failed: "Falló", interrupted: "Interrumpido", unknown: "Estado sin confirmar",
};
const providers: Record<AgentProvider, string> = { codex: "Codex", claude: "Claude", antigravity: "Antigravity", trex: "Trex CLI" };
const working = (status: NativeStatus): boolean => status === "running" || status === "starting";

/** Glifo de estado: forma y color. En curso es el zarpazo de Trex (`.loader`), el mismo del chat. */
function StatusGlyph({ status }: { status: NativeStatus }) {
  return <span className="native-glyph" data-state={status} aria-hidden="true">{working(status) && <span className="loader" />}</span>;
}

/** Flechas, Inicio y Fin recorren las filas visibles de un árbol o de una lista de pestañas. */
function moveFocus(event: KeyboardEvent<HTMLElement>, selector: string, keys: { next: string; previous: string }): void {
  const items = [...event.currentTarget.querySelectorAll<HTMLElement>(selector)].filter(item => !item.closest("[hidden]"));
  const index = items.indexOf(document.activeElement as HTMLElement);
  if (index === -1) return;
  const target = event.key === keys.next ? items[index + 1] : event.key === keys.previous ? items[index - 1]
    : event.key === "Home" ? items[0] : event.key === "End" ? items[items.length - 1] : undefined;
  if (!target) return;
  event.preventDefault();
  target.focus();
}

function BranchRows({ items, selected, select }: {
  items: BranchItem[]; selected?: SubagentSelection; select: (item: BranchItem) => void;
}) {
  const nativeIds = new Set(items.filter(item => item.source === "native").map(item => item.id));
  const render = (item: BranchItem, ancestors: readonly string[]): ReactNode => {
    if (ancestors.includes(item.id)) return null;
    const children = item.source === "native" ? items.filter(child => child.source === "native" && child.parent === item.id) : [];
    const active = selected?.id === item.id && selected.source === item.source;
    const detail = [labels[item.status], children.length ? children.length + (children.length === 1 ? " subagente" : " subagentes") : ""]
      .filter(Boolean).join(" · ");
    return <li key={item.source + ":" + item.id}>
      <button type="button" className="native-child-row" aria-current={active ? "page" : undefined}
        title={item.title + " · " + labels[item.status] + " · " + (item.source === "team" ? "Equipo Trex" : "Subagente nativo")}
        onClick={() => select(item)}>
        <StatusGlyph status={item.status} />
        <span className="native-child-name">{item.title}</span>
        <small className="native-child-detail" data-state={item.status}>{detail}</small>
      </button>
      {children.length > 0 && <ul className="native-branch">{children.map(child => render(child, [...ancestors, item.id]))}</ul>}
    </li>;
  };
  const roots = items.filter(item => item.source === "team" || !nativeIds.has(item.parent));
  const natives = roots.filter(item => item.source === "native");
  const team = roots.filter(item => item.source === "team");
  const grouped = natives.length > 0 && team.length > 0;
  return <>
    {grouped && <li className="native-group" role="presentation">Nativos</li>}
    {natives.map(item => render(item, []))}
    {grouped && <li className="native-group" role="presentation">Equipo Trex</li>}
    {team.map(item => render(item, []))}
  </>;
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
  const running = items.filter(item => working(item.status)).length;
  const waiting = items.filter(item => item.status === "waiting").length;
  return <>
    {renderChat(undefined, items.length)}
    <button type="button" className="native-branch-toggle" aria-controls={id} aria-expanded={expanded}
      aria-label={(expanded ? "Contraer " : "Expandir ") + items.length + " subagentes"
        + (running ? ", " + running + " en curso" : "") + (waiting ? ", " + waiting + " en espera" : "")}
      onClick={() => setExpanded(value => !value)}>
      <ChevronIcon size={10} />
      <span>Subagentes · {items.length}</span>
      {running > 0 ? <span className="native-tally" data-state="running"><span className="loader" aria-hidden="true" />{running} en curso</span>
        : waiting > 0 && <span className="native-tally" data-state="waiting">{waiting} en espera</span>}
    </button>
    <ul className="native-tree" id={id} hidden={!expanded} aria-label="Subagentes"
      onKeyDown={event => moveFocus(event, ".native-child-row", { next: "ArrowDown", previous: "ArrowUp" })}>
      <BranchRows items={items} selected={active && activeId ? { ...active, id: activeId } : undefined}
        select={item => select({ tab: tab.id, id: item.id, source: item.source })} />
    </ul>
  </>;
}

const clock = (at?: number): string | undefined =>
  at ? new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : undefined;

type ActivityRun = { key: string; text: string; count: number; first?: number; last?: number };

/** Junta las llamadas seguidas con el mismo texto («Bash», «Bash», «Bash» → «Bash ×3»). */
function activityRuns(entries: NativeEntry[]): ActivityRun[] {
  const runs: ActivityRun[] = [];
  for (const entry of entries) {
    const previous = runs[runs.length - 1];
    if (previous && previous.text === entry.text) {
      previous.count += 1;
      previous.last = entry.at ?? previous.last;
      continue;
    }
    runs.push({ key: entry.id, text: entry.text, count: 1, first: entry.at, last: entry.at });
  }
  return runs;
}

function ActivityList({ runs, live }: { runs: ActivityRun[]; live: boolean }) {
  return <ol className="native-acts">
    {runs.map((run, index) => {
      const current = live && index === runs.length - 1;
      const start = clock(run.first), end = clock(run.last);
      const multiline = run.text.includes("\n");
      return <li key={run.key} className="native-act" data-live={current || undefined}>
        <span className="native-act-mark" aria-hidden="true">{current ? <span className="loader" /> : "·"}</span>
        <span className={multiline ? "native-act-text multiline" : "native-act-text"} title={multiline ? undefined : run.text}>{run.text}</span>
        {run.count > 1 && <span className="native-act-count" aria-label={run.count + " veces"}>×{run.count}</span>}
        {start && <time className="native-act-time">{start !== end && end ? start + "–" + end : start}</time>}
      </li>;
    })}
  </ol>;
}

/** Encargo: el eco de la caja del chat («❯»). Si es largo se pliega a tres líneas. */
function Assignment({ text }: { text: string }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const long = text.length > 280 || text.split("\n").length > 4;
  return <div className={"native-assignment" + (long ? " long" : "") + (open ? " open" : "")}>
    <p id={id} className="native-assignment-text">{long && !open ? text.replace(/\n\s*\n/g, "\n") : text}</p>
    <div className="native-assignment-foot">
      <span>encargo</span>
      {long && <button type="button" aria-expanded={open} aria-controls={id} onClick={() => setOpen(value => !value)}>
        {open ? "Plegar" : "Ver encargo completo"}<ChevronIcon size={10} direction={open ? "up" : "down"} />
      </button>}
    </div>
  </div>;
}

export function NativeSubagentView({ tab, id, provider, parentLabel, onBack, onOpen }: {
  tab: string; id: string; provider: AgentProvider; parentLabel: string; onBack: () => void; onOpen: (id: string) => void;
}) {
  const store = nativeSubagents(tab);
  const children = useSyncExternalStore(store.subscribe, store.getSnapshot);
  const child = children.find(item => item.id === store.resolve(id));
  const parentChild = child ? children.find(item => item.id === child.parent) : undefined;
  const [page, setPage] = useState<{ key: string; entries: NativeEntry[]; nextCursor?: string; failed?: boolean }>();
  const [pending, setPending] = useState<string | null>(null);
  const [view, setView] = useState<"activity" | "transcript">("activity");
  const back = useRef<HTMLButtonElement>(null);
  const tabsId = useId();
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
  const all = [...combined.values()];
  const activity = all.filter(entry => entry.kind === "activity");
  const messages = all.filter(entry => entry.kind !== "activity");
  const live = !!child && working(child.status);
  const parentName = parentChild?.title ?? parentLabel;
  const goBack = (): void => { if (parentChild) onOpen(parentChild.id); else onBack(); };

  // En la transcripción, las herramientas entre dos mensajes se resumen en una sola línea.
  const transcript: ReactNode[] = [];
  let tools: NativeEntry[] = [];
  const flushTools = (): void => {
    if (!tools.length) return;
    const summary = activityRuns(tools).map(run => run.count > 1 ? run.text.split("\n")[0] + " ×" + run.count : run.text.split("\n")[0]).join(" · ");
    transcript.push(<li key={"tools:" + tools[0].id} className="native-tools-line"><span aria-hidden="true">└─</span><span title={summary}>{summary}</span></li>);
    tools = [];
  };
  for (const entry of all) {
    if (entry.kind === "activity") { tools.push(entry); continue; }
    flushTools();
    const at = clock(entry.at);
    transcript.push(entry.kind === "message"
      ? <li key={"message:" + entry.id} className="native-message"><p>{entry.text}</p>{at && <time>{at}</time>}</li>
      : <li key={"assistant:" + entry.id} className="native-reply">{at && <time>{at}</time>}<AssistantText text={entry.text} streaming={false} actions={false} /></li>);
  }
  flushTools();

  const onTabsKey = (event: KeyboardEvent<HTMLDivElement>): void => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const next = view === "activity" ? "transcript" : "activity";
    setView(next);
    event.currentTarget.querySelector<HTMLElement>(`#${CSS.escape(tabsId + next)}`)?.focus();
  };

  return <section className="native-subagent-view" aria-label="Detalle de subagente nativo"
    onKeyDown={event => { if (event.key === "Escape" && !event.defaultPrevented) { event.preventDefault(); goBack(); } }}>
    <header className="native-head"><div className="native-head-inner">
      <div className="native-crumb">
        <button ref={back} type="button" className="native-back" aria-label={"Volver a " + parentName + " (Esc)"} onClick={goBack}>
          <span className="native-back-cell" aria-hidden="true"><span>←</span></span>
          <span className="native-back-label"><span>{parentName}</span><kbd aria-hidden="true">Esc</kbd></span>
        </button>
        <span aria-hidden="true">›</span>
        <span>subagente · {providers[provider]}</span>
      </div>
      {child && <>
        <h2 className="native-title">{child.title}</h2>
        <div className="native-side">
          <span className="native-status" data-state={child.status} role="status">
            <span className="native-status-cell"><StatusGlyph status={child.status} /></span>
            <span className="native-status-text">{labels[child.status]}</span>
          </span>
          <span className="native-meta">{child.historical ? "Historial recuperado" : child.status === "unknown" ? "Actividad parcial" : "Actividad observada"}</span>
        </div>
      </>}
    </div></header>
    <div className="native-column">
      {!child ? <p className="native-empty">El subagente ya no está disponible en esta conversación.</p> : <>
        {child.status === "unknown" && <div className="native-notice" role="note">
          <span aria-hidden="true">i</span>
          <p><strong>Estado sin confirmar.</strong> El proveedor dejó de informar sobre este subagente. Puede haber terminado o haberse interrumpido.</p>
        </div>}
        {hasPage && page?.failed && <div className="native-notice" role="alert">
          <span aria-hidden="true">i</span>
          <p>El proveedor no devolvió todo el historial.{" "}
            <button type="button" onClick={() => { if (page.nextCursor) loadEarlier(); else setPage(undefined); }}>Reintentar</button></p>
        </div>}
        {child.prompt && <Assignment key={child.id} text={child.prompt} />}
        <div className="native-tabs" role="tablist" aria-label="Contenido del subagente" onKeyDown={onTabsKey}>
          {(["activity", "transcript"] as const).map(name => <button key={name} type="button" role="tab" id={tabsId + name}
            aria-selected={view === name} aria-controls={tabsId + name + "-panel"} tabIndex={view === name ? 0 : -1}
            onClick={() => setView(name)}>
            {name === "activity" ? "Actividad" : "Transcripción"}
            <span className="native-tab-count">{name === "activity" ? activity.length : messages.length}</span>
          </button>)}
          {live && <span className="native-live"><span className="loader" aria-hidden="true" />en vivo</span>}
        </div>
        <div role="tabpanel" id={tabsId + view + "-panel"} aria-labelledby={tabsId + view}>
          {hasPage && page?.nextCursor && !page.failed && <button type="button" className="native-more" disabled={pending === pageKey}
            onClick={loadEarlier}>Cargar historial anterior</button>}
          {pending === pageKey && <p className="native-empty" role="status">Cargando historial…</p>}
          {view === "activity"
            ? activity.length ? <ActivityList runs={activityRuns(activity)} live={live} /> : <p className="native-empty">Todavía no hay actividad registrada.</p>
            : messages.length ? <ol className="native-transcript">{transcript}</ol> : <p className="native-empty">Todavía no hay transcripción disponible.</p>}
          {live && <p className="native-working" role="status"><span className="loader" aria-hidden="true" />Trabajando…</p>}
        </div>
      </>}
    </div>
  </section>;
}
