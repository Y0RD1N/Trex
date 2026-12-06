import { useEffect, useState, useSyncExternalStore } from "react";
import { formatError } from "../api";
import { capturePreview } from "../capturePreviews";
import { searchHistory, searchWorkspace, workspaceDeliveries, type MessageMatch, type WorkspaceSection } from "../chatWorkspace";
import { projectRequestsStore, requestOpen } from "../projectRequests";
import { remoteBridge } from "../remoteBridge";
import type { LauncherProfile, TabState } from "../types";
import FeatureDialog, { type FeatureDialogMotionProps } from "./FeatureDialog";
import { useImageViewer } from "./ImageViewer";
import { SharedFilesContext, FileLink } from "./chat/SharedFiles";
import "./ChatWorkspaceDialog.css";

const LABELS = { attention: "Atención", search: "Buscar conversaciones", files: "Entregables" } as const;

export default function ChatWorkspaceDialog({ initial, tabs, projects, profiles, shell, projectId, onClose, onSession, onMessage, ...motion }: {
  initial: WorkspaceSection;
  tabs: readonly TabState[];
  projects: readonly { id: string; name: string; path: string }[];
  profiles: readonly LauncherProfile[];
  shell: string;
  projectId: string | null;
  onClose: () => void;
  onSession: (id: string) => void;
  onMessage: (match: MessageMatch) => void;
} & FeatureDialogMotionProps) {
  const [section, setSection] = useState(initial);
  const [selected, setSelected] = useState(projectId ?? projects[0]?.id ?? "");
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState("");
  const [matches, setMatches] = useState<MessageMatch[]>([]);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const requests = useSyncExternalStore(projectRequestsStore.subscribe, projectRequestsStore.get);
  const images = useImageViewer();

  useEffect(() => {
    let active = true;
    setMatches([]);
    setNotice("");
    const load = section === "search" && search.length >= 2 ? async () => {
      const local = await searchWorkspace(search);
      const archived = await searchHistory(search, profiles, projects, shell).catch(() => []);
      const known = new Set(local.map(entry => `${entry.location.profileId}:${entry.location.conversationId}:${entry.snippet}`));
      return [...local, ...archived.filter(entry => !known.has(`${entry.location.profileId}:${entry.location.conversationId}:${entry.snippet}`))].slice(0, 100);
    }
      : section === "files" && selected ? () => workspaceDeliveries(selected) : null;
    setBusy(!!load);
    if (!load) return;
    const timer = window.setTimeout(() => {
      void load().then(results => {
        if (active) setMatches(results);
      }).catch(error => {
        if (active) setNotice(formatError(error));
      }).finally(() => {
        if (active) setBusy(false);
      });
    }, section === "search" ? 240 : 0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [section, search, selected, profiles, projects, shell]);

  const waiting = tabs.filter(tab => tab.activity === "waiting" && !tab.exited);
  const complete = requests.slice().reverse().filter(request => !requestOpen(request)
    && request.kind !== "message" && ["answered", "failed", "uncertain"].includes(request.status)).slice(0, 30);
  const open = (id: string) => { onClose(); onSession(id); };
  const jump = (entry: MessageMatch) => { onClose(); onMessage(entry); };

  return <FeatureDialog title={LABELS[section]} className="chat-workspace-dialog" onClose={onClose} {...motion}>
    <nav className="chat-workspace-nav" aria-label="Espacio de conversaciones">
      {(Object.keys(LABELS) as WorkspaceSection[]).map(key =>
        <button key={key} type="button" className="btn btn-small" aria-pressed={key === section}
          onClick={() => setSection(key)}>{LABELS[key]}</button>)}
    </nav>
    {section === "attention" ? <div className="chat-workspace-list">
      <h3>Esperan tu intervención</h3>
      {waiting.length ? waiting.map(tab => {
        const need = remoteBridge.sessionNeed(tab.id);
        const reason = need?.kind === "permission" ? "Permiso pendiente" : need?.kind === "question" ? "Pregunta pendiente"
          : need?.kind === "plan" ? "Plan para revisar" : "Requiere tu intervención";
        return <div className="chat-workspace-row" key={tab.id}>
          <div><strong>{tab.subtitle}</strong><small>{projects.find(project => project.id === tab.projectId)?.name} · {reason}</small></div>
          <button type="button" className="btn btn-small" onClick={() => open(tab.id)}>Ir al chat</button>
        </div>;
      }) : <p>No hay chats esperando.</p>}
      <h3>Peticiones terminadas</h3>
      {complete.length ? complete.map(request => {
        const session = tabs.find(tab => tab.id === request.fromSession) ?? tabs.find(tab => tab.id === request.toSession);
        return <div className="chat-workspace-row" key={request.id}>
          <div><strong>{request.chatTitle ?? request.question}</strong>
            <small>{request.toName} · {request.status === "answered" ? "Completada" : request.status === "uncertain" ? "Requiere revisión" : "Interrumpida"}</small>
            {request.report && <p>{request.report.slice(0, 220)}</p>}</div>
          {session && <button type="button" className="btn btn-small" onClick={() => open(session.id)}>Ir al chat</button>}
        </div>;
      }) : <p>Los informes de los encargos aparecen aquí al terminar.</p>}
    </div> : <>
      {section === "search"
        ? <form className="chat-workspace-search" onSubmit={event => { event.preventDefault(); setSearch(query.trim()); }}>
          <input data-autofocus type="search" aria-label="Buscar en mensajes" placeholder="Texto o ruta de archivo" value={query} onChange={event => setQuery(event.target.value)} />
          <button type="submit" className="btn btn-small" disabled={query.trim().length < 2}>Buscar</button>
        </form>
        : <label className="chat-workspace-project">Proyecto
          <select value={selected} onChange={event => setSelected(event.target.value)}>
            {projects.map(project => <option key={project.id} value={project.id}>{project.name}</option>)}
          </select>
        </label>}
      <div className="chat-workspace-list" aria-busy={busy}>
        {notice && <p role="alert">{notice}</p>}
        {busy && <p role="status">{section === "search" ? "Buscando en los historiales locales…" : "Cargando entregables…"}</p>}
        {!notice && !busy && !matches.length && <p role="status">{section === "files" ? "Todavía no hay entregables para este proyecto."
          : search.length < 2 ? "Escribe un texto o una ruta para buscar." : "Sin coincidencias."}</p>}
        {matches.map((entry, index) => <div className="chat-workspace-row" key={`${entry.location.conversationId}:${entry.itemId}:${index}`}>
          <div>
            {entry.file && !entry.file.capture
              ? <SharedFilesContext.Provider value={{ cwd: entry.location.cwd, streaming: false }}>
                <FileLink path={entry.file.path}>{entry.file.label}</FileLink>
              </SharedFilesContext.Provider>
              : <strong>{entry.snippet}</strong>}
            <small>{entry.location.projectName} · {entry.location.title}</small>
          </div>
          {entry.file?.capture && capturePreview(entry.file.path) && <button type="button" className="btn btn-small" onClick={() => {
            const preview = capturePreview(entry.file!.path);
            if (preview) { onClose(); images.open([{ src: preview.url, name: entry.file!.label }]); }
          }}>Ver captura</button>}
          <button type="button" className="btn btn-small" onClick={() => jump(entry)}>Ir al mensaje</button>
        </div>)}
      </div>
    </>}
  </FeatureDialog>;
}
