import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { openPath } from "@tauri-apps/plugin-opener";
import { formatError } from "../../api";
import type { ProjectWorktrees } from "../../hooks/useWorktrees";
import { projectRequestsStore } from "../../projectRequests";
import { WORKTREES_CHANGED, worktreeLabel, worktreeList, type ManagedWorktree } from "../../worktrees";
import { FolderIcon, RefreshIcon } from "../Icons";

export default function GitWorktrees({ project, manager, visible, panelId, labelledBy }: {
  project: string; manager: ProjectWorktrees; visible: boolean; panelId: string; labelledBy: string;
}) {
  const [entries, setEntries] = useState<ManagedWorktree[] | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [pending, setPending] = useState(false);
  const requests = useSyncExternalStore(projectRequestsStore.subscribe, projectRequestsStore.get);
  const seq = useRef(0);
  const refresh = useCallback(async () => {
    const token = ++seq.current;
    try {
      const next = await worktreeList(project, manager.openPaths());
      if (token === seq.current) { setEntries(next); setError(""); }
    } catch (cause) { if (token === seq.current) setError(formatError(cause)); }
  }, [project, manager]);
  useEffect(() => {
    if (!visible) return;
    const changed = () => void refresh();
    changed();
    window.addEventListener(WORKTREES_CHANGED, changed);
    return () => { ++seq.current; window.removeEventListener(WORKTREES_CHANGED, changed); };
  }, [visible, refresh]);
  const cleanup = async () => {
    if (pending) return;
    setPending(true); setNotice(""); setError("");
    try {
      const result = await manager.cleanup(project);
      const count = result.removed.length;
      setNotice(count === 1 ? "Se liberó un espacio integrado." : count ? `Se liberaron ${count} espacios integrados.` : "No hay espacios listos para limpiar.");
      if (result.warnings.length) setError(result.warnings[0]);
    } catch (cause) { setError(formatError(cause)); }
    finally { setPending(false); }
  };
  return <section className="git-pr-panel git-worktrees" id={panelId} role="tabpanel" aria-labelledby={labelledBy}>
    <div className="git-pr-toolbar">
      <button type="button" className="btn btn-small" disabled={pending || !entries?.length} onClick={() => void cleanup()}>{pending ? "Comprobando…" : "Limpiar integrados"}</button>
      <button type="button" className="icon-btn" disabled={pending} title="Actualizar espacios" aria-label="Actualizar espacios" onClick={() => void refresh()}><RefreshIcon size={14} /></button>
    </div>
    {notice && <p className="git-hint" role="status">{notice}</p>}
    {error && <p className="git-error" role="status">{error}</p>}
    {!error && entries === null && <p className="git-empty" role="status">Consultando espacios…</p>}
    {entries?.length === 0 && <p className="git-empty">Este proyecto no tiene worktrees administrados.</p>}
    {!!entries?.length && <ul className="git-pr-list" aria-label="Espacios de trabajo Git">
      {entries.map(entry => {
        const title = requests.find(request => request.id === entry.id)?.chatTitle;
        return <li className="git-pr-card" key={entry.id}>
        <div className="git-pr-card-heading">
          <span className={`git-pr-state${entry.status === "integrated" ? " open" : ""}`}>{worktreeLabel(entry.status)}</span>
          <button type="button" className="icon-btn" title="Abrir carpeta" aria-label={`Abrir carpeta de ${entry.branch ?? entry.id}`}
            onClick={() => void openPath(entry.path).catch(cause => setError(formatError(cause)))}><FolderIcon size={14} /></button>
        </div>
        <strong title={entry.path}>{title || entry.branch || entry.id}</strong>
        {title && entry.branch && <small className="git-pr-branches">{entry.branch}</small>}
        {entry.base && <small>Rama principal · {entry.base}</small>}
        </li>;
      })}
    </ul>}
  </section>;
}
