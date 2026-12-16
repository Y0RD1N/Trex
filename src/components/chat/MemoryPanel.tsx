/**
 * Panel «Memoria» del chat: lo que recuerdan todos los agentes (Claude Code, Codex, Antigravity y
 * Trex CLI) de este proyecto y de la persona. Aquí se revisa lo que guardan, se corrige, se lleva a
 * lo global, se olvida (a la papelera) y se recupera. La memoria vive en `memory.rs`.
 */
import { useCallback, useEffect, useId, useMemo, useState } from "react";
import { openFolder } from "../../sharedFiles";
import { formatError } from "../../api";
import { AlertIcon, CheckIcon, ChevronIcon, CloseIcon, SearchIcon, FolderIcon, GlobeIcon, PencilIcon, PlusIcon, RotateIcon, TrashIcon } from "../Icons";
import {
  MEMORY_CHANGED, MEMORY_KINDS, memoryApprove, memoryForget, memoryKindLabel, memoryMove, memoryName, memoryOverview, memoryRead,
  memoryRestore, memoryWrite, type MemoryKind, type MemoryOverview, type MemoryScope, type MemorySummary,
} from "../../memory";
import { formatDateTime } from "../../timeFormat";
import { useTimeFormat } from "../../hooks/useTimeFormat";
import "./TaskPanel.css";
import "./MemoryPanel.css";

type Draft = { scope: MemoryScope; title: string; kind: MemoryKind; description: string; body: string; version: string | null; name: string | null; projectOverview?: string | null };
const emptyDraft = (scope: MemoryScope): Draft => ({ scope, title: "", kind: scope === "global" ? "user" : "project", description: "", body: "", version: null, name: null });

const normalize = (text: string): string => text.normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();

export default function MemoryPanel({ project, onClose, panelId }: { project: string; onClose: () => void; panelId?: string }) {
  const id = useId();
  const timeFormat = useTimeFormat();
  const [overview, setOverview] = useState<MemoryOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [scope, setScope] = useState<MemoryScope | "trash">("project");
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [bodies, setBodies] = useState<Record<string, string>>({});
  const [draft, setDraft] = useState<Draft | null>(null);

  const refresh = useCallback(() => {
    void memoryOverview(project).then(next => { setOverview(next); setError(null); },
      reason => setError(`No se pudo leer la memoria: ${String(reason)}`));
  }, [project]);
  useEffect(() => { refresh(); }, [refresh]);
  // Los agentes guardan durante sus turnos: el panel se pone al día solo.
  useEffect(() => {
    const listener = (event: Event): void => {
      const changed = (event as CustomEvent<{ project?: string }>).detail?.project;
      if (!changed || changed === project) refresh();
    };
    window.addEventListener(MEMORY_CHANGED, listener);
    return () => window.removeEventListener(MEMORY_CHANGED, listener);
  }, [project, refresh]);

  const key = (entry: Pick<MemorySummary, "scope" | "name">): string => `${entry.scope}:${entry.name}`;
  const act = (work: () => Promise<unknown>, after?: () => void): void => {
    setBusy(true);
    setError(null);
    void work().then(() => { after?.(); refresh(); }, reason => setError(String(reason))).finally(() => setBusy(false));
  };
  const toggle = (entry: MemorySummary): void => {
    const k = key(entry);
    if (open === k) { setOpen(null); return; }
    setOpen(k);
    setDraft(null);
    void memoryRead(project, entry.scope, entry.name).then(read => setBodies(current => ({ ...current, [k]: read.body })),
      reason => setError(`No se pudo leer «${entry.name}»: ${String(reason)}`));
  };
  const edit = (entry: MemorySummary): void => setDraft({ scope: entry.scope, title: entry.name, kind: entry.kind, description: entry.description,
    body: bodies[key(entry)] ?? "", version: entry.version, name: entry.name, projectOverview: entry.projectOverview });
  const save = (): void => {
    if (!draft) return;
    const name = draft.name ?? memoryName(draft.title);
    if (!name) { setError("Pon un título con letras o números."); return; }
    act(() => memoryWrite(project, { scope: draft.scope, name, kind: draft.kind, description: draft.description, body: draft.body, version: draft.version }),
      () => { setDraft(null); setScope(draft.scope); setQuery(""); setOpen(`${draft.scope}:${name}`); setBodies(current => ({ ...current, [`${draft.scope}:${name}`]: draft.body })); });
  };

  const memories = useMemo(() => {
    const words = normalize(query).split(/\s+/).filter(Boolean);
    return (overview?.memories ?? []).filter(entry => {
      const text = normalize(`${entry.projectOverview ?? entry.name} ${entry.description} ${bodies[key(entry)] ?? ""}`);
      return words.every(word => text.includes(word));
    });
  }, [overview, query, bodies]);
  const flagged = memories.filter(entry => entry.flagged);
  const projectEntries = memories.filter(entry => !entry.flagged && entry.scope === "project");
  const globalEntries = memories.filter(entry => !entry.flagged && entry.scope === "global");
  const trash = (overview?.trash ?? []).filter(entry => normalize(query).split(/\s+/)
    .every(word => normalize(`${entry.name} ${entry.description}`).includes(word)));
  const entries = scope === "project" ? projectEntries : globalEntries;
  const enabled = overview?.enabled !== false;

  const form = draft && <form className="memory-form" onSubmit={event => { event.preventDefault(); save(); }}>
    {!draft.name && <label>Título<input className="input" value={draft.title} maxLength={64} autoFocus required
      onChange={event => setDraft({ ...draft, title: event.target.value })} placeholder="Estilo de commits" /></label>}
    <label>Resumen (una línea: decide cuándo es relevante)<input className="input" value={draft.description} maxLength={200} required
      onChange={event => setDraft({ ...draft, description: event.target.value })} /></label>
    <div className="memory-form-row">
      {!draft.projectOverview && <label>Tipo<select className="input" value={draft.kind} onChange={event => setDraft({ ...draft, kind: event.target.value as MemoryKind })}>
        {MEMORY_KINDS.map(kind => <option key={kind.value} value={kind.value} title={kind.hint}>{kind.label}</option>)}</select></label>}
      {!draft.name && <label>Ámbito<select className="input" value={draft.scope} onChange={event => setDraft({ ...draft, scope: event.target.value as MemoryScope })}>
        <option value="project">Este proyecto</option><option value="global">Global (todos los proyectos)</option></select></label>}
    </div>
    <label>Contenido<textarea className="input" rows={6} value={draft.body} maxLength={8192} required
      onChange={event => setDraft({ ...draft, body: event.target.value })} placeholder={"El hecho y su porqué.\n**Why:** …\n**How to apply:** …"} /></label>
    <div className="memory-actions">
      <button type="submit" className="btn btn-small btn-primary" disabled={busy}>Guardar</button>
      <button type="button" className="btn btn-small" onClick={() => setDraft(null)}>Cancelar</button>
    </div>
  </form>;

  const item = (entry: MemorySummary) => {
    const k = key(entry), expanded = open === k;
    return <li key={k} className={entry.flagged ? "is-flagged" : undefined}>
      <button type="button" className="memory-entry" disabled={!!draft} aria-expanded={expanded} onClick={() => toggle(entry)}>
        {entry.flagged && <AlertIcon size={15} />}
        <span className="memory-entry-head">
          <strong title={entry.name}>{entry.projectOverview ?? entry.name.replace(/[-_]+/g, " ")}</strong>
          <span className="memory-kind">{entry.projectOverview ? "Ficha del proyecto" : memoryKindLabel(entry.kind)}
            {" · "}{new Date(entry.modifiedMs).toLocaleDateString("es", { day: "numeric", month: "short" })}</span>
        </span>
        <ChevronIcon size={12} />
      </button>
      {expanded && (draft?.name === entry.name && draft.scope === entry.scope ? form : <div className="memory-detail">
        {entry.flagged && <p className="memory-warning"><AlertIcon size={13} />Posibles instrucciones. Los agentes no podrán leerlas hasta que las apruebes.</p>}
        <p className="memory-entry-description">{entry.description}</p>
        <div className="memory-body">{bodies[k] ?? "Cargando…"}</div>
        <p className="memory-meta">{[entry.source ? `Guardado por ${entry.source}` : null, formatDateTime(entry.modifiedMs, timeFormat)].filter(Boolean).join(" · ")}</p>
        <div className="memory-actions">
          {entry.flagged && <button type="button" className="btn btn-small" disabled={busy} onClick={() => act(() => memoryApprove(project, entry))}><CheckIcon size={13} />Aprobar</button>}
          <button type="button" className="btn btn-small" disabled={busy || bodies[k] === undefined} onClick={() => edit(entry)}><PencilIcon size={13} />Editar</button>
          {!entry.flagged && !entry.projectOverview && <button type="button" className="btn btn-small" disabled={busy} onClick={() => act(() => memoryMove(project, entry), () => { setOpen(null); setScope(entry.scope === "project" ? "global" : "project"); })}>
            <GlobeIcon size={13} />{entry.scope === "project" ? "Hacer global" : "Solo este proyecto"}</button>}
          <button type="button" className="btn btn-small" disabled={busy} onClick={() => act(() => memoryForget(project, entry), () => setOpen(null))}><TrashIcon size={13} />Olvidar</button>
        </div>
      </div>)}
    </li>;
  };
  const section = (title: string, list: MemorySummary[], empty: string) => <section className="memory-section">
    <h3>{title}<small>{list.length}</small></h3>
    {list.length ? <ul className="memory-list">{list.map(item)}</ul> : <p className="memory-empty">{empty}</p>}
  </section>;

  return <aside id={panelId} className="chat-task-panel memory-panel" aria-labelledby={id}>
    <header className="memory-toolbar"><h2 id={id}>Memoria</h2>
      <label className="memory-search-box"><SearchIcon size={15} />
        <input className="input memory-search" type="search" disabled={!!draft} value={query} placeholder="Buscar en memoria" aria-label="Buscar en la memoria" onChange={event => setQuery(event.target.value)} /></label>
      <button type="button" className="icon-btn tip" data-tip="Nuevo recuerdo" aria-label="Nuevo recuerdo" disabled={busy || !!draft}
        onClick={() => { setOpen(null); const target = scope === "global" ? "global" : "project"; setScope(target); setDraft(emptyDraft(target)); }}><PlusIcon size={14} /></button>
      {overview && <button type="button" className="icon-btn tip" aria-label="Abrir carpeta de memoria" data-tip="Abrir carpeta de memoria" disabled={busy}
        onClick={() => void openFolder(overview.projectDir).catch(reason => setError(formatError(reason)))}>
        <FolderIcon size={15} /></button>}
      <button type="button" className="icon-btn" onClick={onClose} aria-label="Contraer la memoria"><CloseIcon size={14} /></button>
    </header>
    {!enabled && <p className="memory-off">La memoria está desactivada en Configuración → Asistentes → Memoria.</p>}
    {error && <p className="memory-error" role="alert">{error}</p>}
    <div className="memory-scopes" role="group" aria-label="Ámbito de memoria">
      <button type="button" disabled={!!draft} aria-pressed={scope === "project"} onClick={() => setScope("project")}>Proyecto <small>{projectEntries.length}</small></button>
      <button type="button" disabled={!!draft} aria-pressed={scope === "global"} onClick={() => setScope("global")}>Global <small>{globalEntries.length}</small></button>
      <button type="button" disabled={!!draft} aria-pressed={scope === "trash"} onClick={() => setScope("trash")} title="Papelera" aria-label={`Papelera, ${trash.length} recuerdos`}><TrashIcon size={15} />{trash.length > 0 && <small>{trash.length}</small>}</button>
    </div>
    <div className="memory-scroll" key={scope}>
      {draft && !draft.name && <section className="memory-section"><h3>Nuevo recuerdo</h3>{form}</section>}
      {scope !== "trash" && (entries.length > 0
        ? <ul className="memory-list">{entries.map(item)}</ul>
        : overview && <p className="memory-empty">{query ? "Sin coincidencias." : "Sin recuerdos en este ámbito."}</p>)}
      {flagged.length > 0 && scope !== "trash" && section("Por revisar", flagged, "")}
      {(overview?.problems.length ?? 0) > 0 && <section className="memory-section"><h3>No se pudieron leer<small>{overview!.problems.length}</small></h3>
        <ul className="memory-plain">{overview!.problems.map(problem => <li key={`${problem.scope}:${problem.file}`}><AlertIcon size={13} /><span><strong>{problem.file}</strong> {problem.reason}</span></li>)}</ul></section>}
      {scope === "trash" && (trash.length ?
        <ul className="memory-plain">{trash.map(entry => <li key={`${entry.scope}:${entry.file}`}>
          <span><strong>{entry.name}</strong> {entry.description}<small>{formatDateTime(entry.deletedMs, timeFormat)}{entry.scope === "global" ? " · global" : ""}</small></span>
          <button type="button" className="btn btn-small" disabled={busy} onClick={() => act(() => memoryRestore(project, entry))}><RotateIcon size={13} />Recuperar</button>
        </li>)}</ul> : <p className="memory-empty">{query ? "Sin coincidencias." : "Papelera vacía."}</p>)}
    </div>
  </aside>;
}
