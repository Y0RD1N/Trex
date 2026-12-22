import { useCallback, useEffect, useRef, useState } from "react";
import { formatError } from "../api";
import { loadMemory, MEMORY_CHANGED, resetSessionContext } from "../memory";
import { changeSkill, setSkillMode, skillMarkdown, skillOverview, type SkillChange, type SkillDraft,
  type SkillEntry, type SkillOverview, type SkillRevision, type SkillScope } from "../skills";
import { useDialog } from "./DialogProvider";
import { ChevronIcon, CopyIcon, PlusIcon, RefreshIcon } from "./Icons";
import Select from "./Select";
import "./SkillSettings.css";

type Row = { name: string; scope: SkillScope; entry: SkillEntry };
type Editor = { name: string; scope: SkillScope; version?: string; draft: SkillDraft };
const blank: SkillDraft = { kind: "procedure", description: "", body: "", reason: "" };
const keyOf = ({ scope, name }: Row) => scope + "/" + name;
const kindOf = (draft: SkillDraft) => draft.kind === "rule" ? "Regla" : "Procedimiento";
const scopeOf = (scope: SkillScope) => scope === "project" ? "Proyecto" : "Global";

function Revision({ label, revision }: { label: string; revision: SkillRevision }) {
  return <div className="skill-revision">
    <div className="skill-meta"><strong>{label} · {kindOf(revision)}</strong>
      <span title={revision.source}>{revision.source.split(" · sesión ")[0]} · {new Date(revision.createdMs).toLocaleDateString("es-PE")}</span></div>
    <p>{revision.description}</p>
    <pre>{revision.body}</pre>
    <p className="skill-reason">{revision.reason}</p>
  </div>;
}

export default function SkillSettings({ project }: { project: string }) {
  const dialog = useDialog();
  const [view, setView] = useState<SkillOverview | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [open, setOpen] = useState("");
  const [search, setSearch] = useState("");
  const [notice, setNotice] = useState("");
  const [editor, setEditor] = useState<Editor | null>(null);
  const editing = !!editor;
  const requests = useRef(0);
  const refresh = useCallback(async () => {
    const id = ++requests.current;
    try {
      const next = await skillOverview(project);
      if (requests.current === id) { setView(next); setError(""); }
    } catch (err) {
      if (requests.current === id) setError(formatError(err));
    }
  }, [project]);

  useEffect(() => {
    void refresh();
    return () => { requests.current++; };
  }, [refresh]);

  useEffect(() => {
    if (editing || busy) return;
    const onChange = () => { void refresh(); };
    window.addEventListener(MEMORY_CHANGED, onChange);
    return () => window.removeEventListener(MEMORY_CHANGED, onChange);
  }, [refresh, editing, busy]);

  async function persist(work: () => Promise<void>, message = "Cambios guardados para las próximas sesiones.") {
    if (busy) return;
    setBusy(true);
    requests.current++;
    setError("");
    setNotice("");
    try {
      await work();
      await refresh();
      resetSessionContext();
      if (project) void loadMemory(project);
      setEditor(null);
      setOpen("");
      setNotice(message);
    } catch (err) {
      setError(formatError(err));
    } finally {
      setBusy(false);
    }
  }

  function act(row: Row, action: SkillChange["action"]) {
    const { scope, name, entry } = row;
    void persist(() => changeSkill(project, { action, name, scope, version: entry.version }));
  }

  function edit(row?: Row) {
    setNotice("");
    if (!row) {
      setEditor({ name: "", scope: project ? "project" : "global", draft: blank });
      return;
    }
    const { name, scope, entry } = row;
    const { kind, description, body, reason } = (entry.pending ?? entry.current)!;
    setEditor({ name, scope, version: entry.version, draft: { kind, description, body, reason } });
  }

  const active = view && view.mode !== "off";
  const rows: Row[] = (["project", "global"] as const).flatMap(scope =>
    Object.entries(view?.[scope] ?? {}).map(([name, entry]) => ({ name, scope, entry })));
  const pending = rows.filter(row => row.entry.pending).length;
  const matching = rows.filter(({ name, entry, scope }) => [name, entry.current?.description, entry.pending?.description, scopeOf(scope)]
    .join(" ").toLowerCase().includes(search.trim().toLowerCase()))
    .sort((a, b) => Number(!!b.entry.pending) - Number(!!a.entry.pending));
  const projectName = project.split(/[\\/]/).filter(Boolean).pop();
  const draft = editor?.draft;
  function patch(input: Partial<SkillDraft>) {
    if (editor) setEditor({ ...editor, draft: { ...editor.draft, ...input } });
  }

  return <>
    <div className="settings-toggles skill-switches">
      <label className="settings-toggle">
        <span className="setting-field-info"><span>Skills compartidas</span>
          <small>Codex, Claude, Antigravity y Trex CLI aprenden de tus correcciones y proponen mejoras para que las revises.</small></span>
        <input className="settings-switch" type="checkbox" role="switch" aria-label="Skills compartidas" checked={!!active}
          disabled={busy || !view || !!editor} onChange={event => {
            const on = event.currentTarget.checked;
            void persist(() => setSkillMode(on ? "review" : "off"), on ? "Abre un chat nuevo para empezar a usarlas." : "Skills desactivadas. Se conserva la biblioteca.");
          }} />
      </label>
      {active && <label className="settings-toggle">
        <span className="setting-field-info"><span>Aprendizaje automático</span>
          <small>Los agentes pueden publicar y actualizar procedimientos del proyecto sin revisión. Las reglas y los cambios globales siempre pasan por ti.</small></span>
        <input className="settings-switch" type="checkbox" role="switch" aria-label="Aprendizaje automático" checked={view.mode === "auto"}
          disabled={busy || !!editor} onChange={event => {
            const mode = event.currentTarget.checked ? "auto" : "review";
            void persist(() => setSkillMode(mode));
          }} />
      </label>}
    </div>
    <div className="skill-library">
      <header>
        <div><h4>{editor ? editor.version ? "Editar skill" : "Nueva skill" : "Biblioteca"}</h4>
          <small title={project}>{projectName ? projectName + " y globales" : "Globales"}{pending ? " · " + pending + " por revisar" : ""}</small>
        </div>
        {!editor && <div className="skill-actions">
          <button className="icon-btn" aria-label="Actualizar biblioteca" disabled={busy} onClick={() => void refresh()}><RefreshIcon /></button>
          <button className="btn btn-small" disabled={busy || !view} onClick={() => edit()}><PlusIcon size={14} />Nueva skill</button>
        </div>}
      </header>
      {notice && <div role="status" className="settings-note">{notice}</div>}
      {error && <div role="alert" className="skill-error">{error}</div>}
      {editor && draft ? <form className="settings-surface skill-form" onSubmit={event => {
        event.preventDefault();
        void persist(() => changeSkill(project, { ...editor, action: "save" }));
      }}>
        <label>Nombre<input className="input" required autoFocus={!editor.version} disabled={!!editor.version || busy}
          placeholder="revisar-interfaz" value={editor.name} maxLength={64} pattern="[a-z0-9]+(-[a-z0-9]+)*"
          title="Minúsculas sin acentos, números y guiones entre palabras" onChange={e => setEditor({ ...editor, name: e.currentTarget.value })} /></label>
        <div className="skill-pair">
          <Select aria-label="Tipo" value={draft.kind} disabled={busy} onChange={kind => patch({ kind: kind === "rule" ? "rule" : "procedure" })}
            options={[{ value: "procedure", label: "Procedimiento" }, { value: "rule", label: "Regla" }]} />
          <Select aria-label="Ámbito" value={editor.scope} disabled={busy || !!editor.version || !project}
            onChange={scope => setEditor({ ...editor, scope: scope === "global" ? "global" : "project" })}
            options={[{ value: "project", label: "Este proyecto" }, { value: "global", label: "Todos los proyectos" }]} />
        </div>
        <label>Cuándo usarla<input className="input" required maxLength={300} value={draft.description}
          placeholder="Al cambiar un panel de Ajustes" onChange={e => patch({ description: e.currentTarget.value })} /></label>
        <label>{draft.kind === "rule" ? "Regla para cada sesión · hasta 240 caracteres" : "Pasos y comprobaciones · Markdown"}
          <textarea className="input" required value={draft.body} maxLength={draft.kind === "rule" ? 240 : 8000}
            rows={draft.kind === "rule" ? 2 : 5} placeholder={draft.kind === "rule" ? "Conserva las esquinas redondeadas." : "Comprueba la navegación con teclado y revisa el panel en una ventana estrecha."}
            onChange={e => patch({ body: e.currentTarget.value })} /></label>
        <label>Por qué se aprendió<input className="input" required maxLength={400} value={draft.reason}
          placeholder="Qué se corrigió o cómo se verificó" onChange={e => patch({ reason: e.currentTarget.value })} /></label>
        <div className="skill-actions">
          <button type="button" disabled={busy} className="btn btn-small btn-ghost" onClick={() => { setEditor(null); setError(""); }}>Cancelar</button>
          <button type="submit" disabled={busy} className="btn btn-small btn-primary">{editor.version ? "Guardar cambios" : "Crear skill"}</button>
        </div>
      </form> : <>
        {(rows.length > 5 || !!search) && <input type="search" className="input" aria-label="Buscar skills" placeholder="Buscar por nombre o descripción"
          value={search} onChange={event => setSearch(event.currentTarget.value)} />}
        {view && !rows.length && <div className="settings-surface skill-examples">
          <p>Una <strong>regla</strong> se incluye en cada sesión. Un <strong>procedimiento</strong> se consulta cuando la tarea lo requiere.</p>
          <small>Prueba a decirle al agente</small>
          <blockquote>“Cuando termines de revisar el panel, guarda como skill los pasos que funcionaron para que los demás puedan repetirlos.”</blockquote>
        </div>}
        {!!rows.length && !matching.length && <p className="settings-note">No se encontraron skills.</p>}
        {!!matching.length && <div className="settings-surface skill-list">{matching.map(row => {
          const { name, scope, entry: { pending, current, previous, paused } } = row;
          const expanded = open === keyOf(row);
          const rev = (pending ?? current)!;
          const local = view?.project[name];
          const shadowed = scope === "global" && local?.current && !local.paused;
          return <section key={keyOf(row)}>
            <button type="button" className="skill-row" aria-expanded={expanded} onClick={() => { setOpen(expanded ? "" : keyOf(row)); setNotice(""); }}>
              <ChevronIcon size={14} direction={expanded ? "down" : "right"} />
              <span><strong>{name}</strong><small>{rev.description}</small></span>
              <span className="skill-state"><span className={pending ? "skill-pending" : ""}>{pending ? current ? "Mejora propuesta" : "Por revisar" : paused ? "Pausada" : shadowed ? "Prioridad local" : kindOf(rev)}</span>
                <small>{scopeOf(scope)}</small></span>
            </button>
            {expanded && <div className="skill-detail">
              {pending && <Revision label="Propuesta" revision={pending} />}
              {current && <Revision label={paused ? "Pausada" : "Versión actual"} revision={current} />}
              {previous && !pending && <details><summary>Versión anterior</summary>
                <Revision label="Anterior" revision={previous} />
                <button disabled={busy} className="btn btn-small" onClick={() => act(row, "restore")}>Recuperar versión</button>
              </details>}
              <div className="skill-actions">
                {pending && <>
                  <button disabled={busy} className="btn btn-small btn-primary" onClick={() => act(row, "approve")}>Aprobar</button>
                  <button disabled={busy} className="btn btn-small" onClick={() => act(row, "reject")}>Descartar</button>
                </>}
                <button disabled={busy} className="btn btn-small" onClick={() => edit(row)}>{pending ? "Editar propuesta" : "Editar"}</button>
                {current && <button disabled={busy} className="btn btn-small" onClick={() => act(row, paused ? "resume" : "pause")}>{paused ? "Reactivar" : "Pausar"}</button>}
                {current && <button disabled={busy} className="btn btn-small btn-ghost" onClick={() => void navigator.clipboard.writeText(skillMarkdown(name, current))
                  .then(() => setNotice("SKILL.md copiado.")).catch(err => setError(formatError(err)))}><CopyIcon size={13} />Copiar SKILL.md</button>}
                {current && !pending && <button disabled={busy} className="btn btn-small btn-ghost" onClick={async event => {
                  if (await dialog.confirm({ trigger: event.currentTarget, title: "Eliminar " + name, tone: "danger", confirmLabel: "Eliminar",
                    message: "Se eliminarán todas sus versiones " + (scope === "global" ? "para todos los proyectos." : "en este proyecto.") })) act(row, "delete");
                }}>Eliminar</button>}
              </div>
            </div>}
          </section>;
        })}</div>}
        {active && <small>Escribe <code>$trex:</code> en el chat para elegir una skill. Las del proyecto tienen prioridad sobre las globales del mismo nombre.</small>}
      </>}
    </div>
  </>;
}
