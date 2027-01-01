/**
 * trex remoto: la app móvil («cuaderno de campo», docs/design/remoto-movil.html).
 *
 * Lo que te necesita va primero; las acciones viven abajo, al alcance del pulgar.
 * Pantallas: emparejar (A), sesiones (B), chat en vivo (C) y hojas inferiores para
 * permisos (D) y preguntas (E). El PC manda: aquí solo se pinta lo que publica y se
 * le envían órdenes.
 */
import { createContext, memo, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import ReactMarkdown, { defaultUrlTransform, type Components } from "react-markdown";
import { diagramFence, type HastNode } from "../chatMarkdown";
import PlanDiagram from "../components/chat/PlanDiagram";
import remarkGfm from "remark-gfm";
import ProjectCore from "../components/ProjectCore";
import { AlertIcon, ArrowUpIcon, CheckIcon, ChevronIcon, CloseIcon, DotIcon, FileIcon, ImageIcon, LinesIcon, MapIcon, PencilIcon, PhoneIcon, PlusIcon, QuestionIcon, StopIcon } from "../components/Icons";
import { MAX_IMAGES, prepareImage } from "../chatImages";
import { insertImageReferences, removeImageReference, type ReferenceKind } from "../imageReferences";
import { timeAgo, type RemoteChoice, type RemoteDetail, type RemoteItem, type RemotePending, type RemoteQuestion, type RemoteSession } from "../remoteProtocol";
import { viewportReport } from "./viewport";
import { REMOTE_THEME_TOKENS } from "../remoteTheme";
import { SKULL_BONE, SKULL_BOX, SKULL_EYE, SKULL_SHADE } from "../components/brandSkull";
import { useNotices, type NoticesState } from "./notices";
import { RemoteClient, defaultDeviceName, forgetToken, pairDevice, projectIcon, storedToken, uploadFile, type ConnectionState, type PhoneAction, type RemoteTheme } from "./client";

const PROVIDER_NAME: Record<string, string> = { claude: "Claude", codex: "Codex", antigravity: "Antigravity", trex: "Trex" };

// --- Piezas pequeñas -------------------------------------------------------------

/** El cráneo de la marca, igual que en el PC. `size` es el alto. */
function Brand({ size = 18 }: { size?: number }) {
  const [x, y, width, height] = SKULL_BOX;
  return <svg className="r-brand" width={Math.round((size * width) / height)} height={size} viewBox={`${x} ${y} ${width} ${height}`} aria-hidden="true">
    <path d={SKULL_BONE} /><path d={SKULL_SHADE} opacity=".55" /><path d={SKULL_EYE} className="r-brand-eye" />
  </svg>;
}

// Tres arañazos de garra sobre una retícula de 11 x 11, cada uno la diagonal x + y = c entre dos
// filas (el mismo dibujo que el loader del PC, scripts/make_loader_sprite.py). Cada arañazo va en
// dos mitades, que se marcan en pasos seguidos; las puntas, más suaves.
const CLAWS = [[7, 0, 7], [10, 0, 10], [13, 3, 10]];
const CLAW_HALVES = CLAWS.flatMap(([c, y0, y1]) => {
  const middle = y0 + Math.round((y1 - y0) / 2);
  const half = (from: number, to: number) =>
    Array.from({ length: to - from + 1 }, (_, i) => from + i).map(y => ({ x: c - y, y, tip: y === y0 || y === y1 }));
  return [half(y0, middle), half(middle + 1, y1)];
});

/** Un zarpazo: tres arañazos que se marcan uno tras otro y se desvanecen. */
function Loader({ size = 14 }: { size?: number }) {
  return <svg className="r-loader" width={size} height={size} viewBox="0 0 11 11" shapeRendering="crispEdges" aria-hidden="true">
    {CLAW_HALVES.map((cells, i) => <g key={i}>{cells.map(({ x, y, tip }) => <rect key={y} x={x} y={y} width="1" height="1" opacity={tip ? .55 : undefined} />)}</g>)}
  </svg>;
}

/** El logo del proyecto, como en la barra lateral del PC; sin logo, la carpeta con sus estratos. */
const ProjectIcon = memo(function ProjectIcon({ id, size = 18 }: { id: string; size?: number }) {
  const [icon, setIcon] = useState<{ id: string; url: string | null } | null>(null);
  useEffect(() => {
    let alive = true;
    void projectIcon(id).then(url => { if (alive) setIcon({ id, url }); });
    return () => { alive = false; };
  }, [id]);
  const url = icon?.id === id ? icon.url : null;
  return <span className="r-picon" style={{ width: size, height: size }} aria-hidden="true">
    {url ? <img src={url} alt="" width={size} height={size} draggable={false} /> : <ProjectCore seed={id} size={size} />}
  </span>;
});

const Chevron = ({ open }: { open?: boolean }) => <span className={`r-chev${open ? " is-open" : ""}`} aria-hidden="true"><ChevronIcon size={14} strokeWidth={2} /></span>;

const safeUrl = (url: string): string => {
  const value = defaultUrlTransform(url);
  return /^(https?:|mailto:|#)/i.test(value) ? value : "";
};

const RemoteSource = createContext("");
const markdownComponents: Components = {
  a: ({ href, children }) => <a href={href} target="_blank" rel="noopener noreferrer">{children}</a>,
  img: () => null,
  pre: function Code({ node, children }) {
    const diagram = diagramFence(useContext(RemoteSource), node as HastNode | undefined);
    const code = <pre>{children}</pre>;
    return diagram?.closed ? <PlanDiagram source={diagram.text} mermaid={diagram.mermaid}>{code}</PlanDiagram> : code;
  },
};

const Markdown = memo(function Markdown({ text }: { text: string }) {
  return <RemoteSource.Provider value={text}><div className="r-md">
    <ReactMarkdown remarkPlugins={[remarkGfm]} urlTransform={safeUrl} components={markdownComponents}>{text}</ReactMarkdown>
  </div></RemoteSource.Provider>;
});

function useNow(interval = 30_000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const timer = setInterval(() => setNow(Date.now()), interval); return () => clearInterval(timer); }, [interval]);
  return now;
}

const duration = (ms: number): string => {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `${minutes} m ${seconds % 60} s` : `${Math.floor(minutes / 60)} h ${minutes % 60} m`;
};

function applyTheme(theme: RemoteTheme | null): void {
  const root = document.documentElement;
  if (!theme) return;
  root.dataset.theme = theme.mode;
  for (const [key, token] of Object.entries(REMOTE_THEME_TOKENS)) {
    const value = theme.colors[key];
    if (typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value)) root.style.setProperty(token, value);
  }
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content", theme.colors.sidebar ?? "#110f0b");
}

// --- A · Emparejar -----------------------------------------------------------------

function PairScreen({ reason }: { reason: string | null }) {
  const fromLink = useMemo(() => /[#&]pair=([A-Za-z0-9-]{4,12})/.exec(location.hash)?.[1] ?? "", []);
  const [code, setCode] = useState(fromLink.toUpperCase().replace(/[^A-Z0-9]/g, ""));
  const [name, setName] = useState(defaultDeviceName);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(reason);
  const auto = useRef(!!fromLink);

  const submit = useCallback(async (value = code) => {
    if (value.length < 6 || busy) return;
    setBusy(true); setError(null);
    try {
      await pairDevice(value, name);
      history.replaceState(null, "", location.pathname);
      location.reload();
    } catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)); setBusy(false); }
  }, [code, name, busy]);

  // Desde el QR el código ya viene en el enlace: se empareja sin teclear nada.
  useEffect(() => { if (auto.current) { auto.current = false; void submit(code); } }, [code, submit]);

  const chars = code.padEnd(6, " ").slice(0, 6).split("");
  return <div className="r-screen">
    <header className="r-top"><Brand /><span className="r-wordmark">trex</span></header>
    <main className="r-pair">
      <h1>Conecta con tu PC</h1>
      <details className="r-pair-help">
        <summary>¿Dónde está el código?</summary>
        <p>En Trex, abre Ajustes › Conexiones › Remoto. Pulsa «Emparejar un móvil» y escanea el QR o escribe los seis caracteres.</p>
      </details>
      <div className="r-rule"><span>Código de emparejamiento</span></div>
      <label className="r-code" onClick={event => (event.currentTarget.querySelector("input") as HTMLInputElement | null)?.focus()}>
        {chars.map((char, index) => <span key={index} className={`r-code-cell${index === code.length ? " is-current" : ""}`}>{char.trim()}</span>).flatMap((cell, index) => index === 3 ? [<em key="dash">–</em>, cell] : [cell])}
        <input aria-label="Código de emparejado" autoComplete="one-time-code" autoCapitalize="characters" spellCheck={false} value={code} maxLength={8}
          onChange={event => setCode(event.currentTarget.value.toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 6))}
          onKeyDown={event => { if (event.key === "Enter") void submit(); }} />
      </label>
      <label className="r-field"><span>Nombre de este dispositivo</span>
        <input value={name} maxLength={60} onChange={event => setName(event.currentTarget.value)} /></label>
      <div className="r-addr"><span>servidor</span><span>{location.host}</span></div>
      {error && <p className="r-error" role="alert">{error}</p>}
      <div className="r-cta"><button type="button" className="r-btn is-primary is-large" disabled={code.length < 6 || busy} onClick={() => void submit()}>
        {busy ? <><Loader />Emparejando…</> : "Vincular dispositivo"}</button></div>
    </main>
  </div>;
}

// --- Cabecera y estado de la conexión --------------------------------------------------

function LinkChip({ state, host, latency }: { state: ConnectionState; host: string; latency: number | null }) {
  const online = state === "online";
  return <span className={`r-link${online ? "" : " is-off"}`} role="status">
    <span className="r-bars" aria-hidden="true"><i /><i /><i /></span>
    {online ? <>{host || "PC"}{latency !== null && <> · {latency} ms</>}</> : state === "connecting" ? "conectando…" : "sin conexión"}
  </span>;
}

// --- B · Sesiones, agrupadas por proyecto como en la barra lateral del PC ----------------

const ORDER: Record<RemoteSession["status"], number> = { needs: 0, working: 1, idle: 2, exited: 3 };
/** Icono de estado: el mismo idioma que la barra lateral (el triángulo te espera, la «t» en estratos trabaja). */
function StatusGlyph({ session }: { session: RemoteSession }) {
  if (session.status === "needs") return <span className="r-glyph is-warn" aria-label="Te necesita">{session.need?.kind === "question" ? <QuestionIcon size={15} /> : <AlertIcon size={15} />}</span>;
  if (session.status === "working") return <span className="r-glyph" aria-label="Trabajando"><Loader size={13} /></span>;
  if (session.status === "exited") return <span className="r-glyph is-dim" aria-label="Cerrada"><CloseIcon size={13} /></span>;
  return <span className="r-glyph is-dim" aria-hidden="true"><DotIcon filled size={8} /></span>;
}

function SessionRow({ session, now, onOpen, onQuick }: { session: RemoteSession; now: number; onOpen: () => void; onQuick: (allowed: boolean) => Promise<void> }) {
  const [busy, setBusy] = useState<"allow" | "deny" | null>(null);
  const quick = async (allowed: boolean) => {
    setBusy(allowed ? "allow" : "deny");
    try { await onQuick(allowed); } finally { setBusy(null); }
  };
  const need = session.need;
  const line = need ? `${need.kind === "permission" ? "pide permiso · " : need.kind === "question" ? "pregunta · " : ""}${need.label}`
    : session.status === "working" ? session.activity ?? "trabajando" : null;
  return <div className={`r-session${need ? " is-need" : ""}${session.status === "exited" ? " is-exited" : ""}`}>
    <button type="button" className="r-session-main" onClick={onOpen}>
      <StatusGlyph session={session} />
      <span className="r-sbody">
        <span className="r-sh"><span className="r-ttl">{session.title}</span>
          <span className="r-when">{session.status === "exited" ? "cerrada" : timeAgo(session.updatedAt, now)}</span></span>
        <span className="r-meta">{session.agent}{session.model ? ` · ${session.model}` : ""}</span>
        {line && <span className={`r-st${need ? " is-warn" : ""}`}>{line}</span>}
      </span>
    </button>
    {need?.kind === "permission" && <div className="r-quick">
      <button type="button" className="r-btn" disabled={!!busy} onClick={() => void quick(false)}>{busy === "deny" ? <Loader /> : "Rechazar"}</button>
      <button type="button" className="r-btn is-warn" disabled={!!busy} onClick={() => void quick(true)}>{busy === "allow" ? <Loader /> : "Permitir"}</button>
    </div>}
  </div>;
}

type ProjectGroup = { id: string; name: string; order: number; sessions: RemoteSession[] };

function SessionList({ sessions, onlyWaiting, expanded, onToggle, onShowWaiting, onOpen, onQuick }: {
  sessions: RemoteSession[]; onlyWaiting: boolean;
  /** Proyectos desplegados. Al abrir la app todos empiezan plegados, como la barra lateral. */
  expanded: Set<string>; onToggle: (project: string) => void; onShowWaiting: () => void;
  onOpen: (id: string) => void; onQuick: (session: RemoteSession, allowed: boolean) => Promise<void>;
}) {
  const now = useNow();
  const groups = useMemo(() => {
    const byProject = new Map<string, ProjectGroup>();
    for (const session of sessions) {
      if (onlyWaiting && session.status !== "needs") continue;
      const { id, name, order } = session.project;
      const group = byProject.get(id) ?? { id, name, order: order ?? Number.MAX_SAFE_INTEGER, sessions: [] };
      group.sessions.push(session);
      byProject.set(id, group);
    }
    const list = [...byProject.values()];
    for (const group of list) group.sessions.sort((a, b) => ORDER[a.status] - ORDER[b.status] || b.updatedAt - a.updatedAt);
    return list.sort((a, b) => a.order - b.order || a.name.localeCompare(b.name));
  }, [sessions, onlyWaiting]);
  const waiting = sessions.filter(session => session.status === "needs").length;
  const working = sessions.filter(session => session.status === "working").length;
  return <div className="r-scroll">
    <div className="r-rule r-sec"><span>{onlyWaiting ? "Te esperan" : "Proyectos"}</span><span className="r-n">{groups.length}</span></div>
    {!onlyWaiting && (waiting > 0 || working > 0) && <p className="r-summary">
      {waiting > 0 && <button type="button" className="is-warn" onClick={onShowWaiting}><AlertIcon size={13} />{waiting} {waiting === 1 ? "te espera" : "te esperan"}<ChevronIcon size={12} strokeWidth={2} /></button>}
      {working > 0 && <span><Loader size={12} />{working} trabajando</span>}
    </p>}
    {!groups.length && <div className="r-empty">{onlyWaiting ? "Nada te espera ahora mismo." : "No hay sesiones de chat abiertas en el PC."}</div>}
    {groups.map(group => {
      // Plegado solo queda la cabecera con su estado (el triángulo te espera, la «t» trabaja), como en el PC.
      const open = onlyWaiting || expanded.has(group.id);
      const needs = group.sessions.filter(session => session.status === "needs").length;
      const busy = group.sessions.some(session => session.status === "working");
      const shown = open ? group.sessions : [];
      return <section key={group.id} className="r-project">
        <button type="button" className="r-project-head" aria-expanded={open} disabled={onlyWaiting} onClick={() => onToggle(group.id)}>
          {!onlyWaiting && <Chevron open={open} />}
          <ProjectIcon id={group.id} size={20} />
          <span className="r-project-name">{group.name}</span>
          {needs > 0 ? <span className="r-glyph is-warn" aria-label={`${needs} te esperan`}><AlertIcon size={14} /></span> : busy ? <Loader size={13} /> : null}
          <span className="r-n">{group.sessions.length}</span>
        </button>
        {shown.length > 0 && <div className="r-project-sessions">
          {shown.map(session => <SessionRow key={session.id} session={session} now={now} onOpen={() => onOpen(session.id)}
            onQuick={allowed => onQuick(session, allowed)} />)}
        </div>}
      </section>;
    })}
  </div>;
}

// --- C · Chat en vivo ------------------------------------------------------------------------

const ItemRow = memo(function ItemRow({ item }: { item: RemoteItem }) {
  switch (item.kind) {
    case "user": return <div className="r-me">
      <span className="r-me-mark" aria-hidden="true"><ChevronIcon size={13} strokeWidth={2} /></span>
      {item.text && <span className="r-me-text">{item.text}</span>}
      {(item.images > 0 || item.files.length > 0) && <span className="r-me-files">
        {item.images > 0 && <span className="r-file-tag"><ImageIcon size={15} />{item.images} imagen{item.images === 1 ? "" : "es"}</span>}
        {item.files.map((name, index) => <span key={index} className="r-file-tag"><FileIcon size={15} />{name}</span>)}
      </span>}
    </div>;
    case "text": return <div className="r-ai"><Markdown text={item.text} /></div>;
    case "notice": return <div className={`r-notice is-${item.tone}`}>{item.text}</div>;
    case "turn": return <div className="r-turn">respuesta en {duration(item.durationMs)}</div>;
    case "tool": return null;
  }
});

/** Herramientas seguidas, en un solo árbol: «├─ ✓ Leyó …». */
function ToolTree({ tools }: { tools: Extract<RemoteItem, { kind: "tool" }>[] }) {
  return <div className="r-tree">{tools.map((tool, index) => <div key={tool.id} className="r-tree-row">
    <span className="r-tree-branch">{index === tools.length - 1 ? "└─" : "├─"}</span>
    {tool.status === "running" ? <Loader size={12} /> : <span className={tool.status === "error" ? "r-tree-err" : "r-tree-ok"}>{tool.status === "error" ? <CloseIcon size={12} strokeWidth={2} /> : <CheckIcon size={13} strokeWidth={2} />}</span>}
    <span className="r-tree-text">{tool.verb} {tool.target}</span>
    {(tool.added > 0 || tool.removed > 0) && <span className="r-diff"><span className="is-add">+{tool.added}</span> <span className="is-del">−{tool.removed}</span></span>}
  </div>)}</div>;
}

function Thread({ items }: { items: RemoteItem[] }) {
  const blocks: ReactNode[] = [];
  let tools: Extract<RemoteItem, { kind: "tool" }>[] = [];
  const flush = () => { if (tools.length) { blocks.push(<ToolTree key={`tree-${tools[0].id}`} tools={tools} />); tools = []; } };
  for (const item of items) {
    if (item.kind === "tool") { tools.push(item); continue; }
    flush();
    blocks.push(<ItemRow key={item.id} item={item} />);
  }
  flush();
  return <>{blocks}</>;
}

function WorkingLine({ since }: { since: number | null }) {
  const now = useNow(1000);
  return <div className="r-working"><Loader />trabajando{since ? ` · ${duration(now - since)}` : ""}</div>;
}

// --- Adjuntos: se suben al PC al elegirlos y el mensaje solo lleva sus ids ---------------------

const MAX_ATTACHED_FILES = 10;
type Attachment = {
  key: string; kind: ReferenceKind; name: string; size: number; preview: string | null;
  progress: number; id: string | null; error: string | null; abort: AbortController;
};

const formatSize = (bytes: number): string => bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${Math.round(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
const isPicture = (file: File): boolean => /^image\/(png|jpe?g|gif|webp|heic|heif)$/i.test(file.type);
const withExtension = (name: string, type: string): string => {
  const ext = type === "image/jpeg" ? "jpg" : type === "image/png" ? "png" : null;
  return ext ? `${name.replace(/\.[^.]+$/, "") || "foto"}.${ext}` : name;
};

/** Base64 → bytes sin pasar por fetch (la CSP de la app no deja leer URLs data:). */
function base64Blob(data: string, type: string): Blob {
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
  return new Blob([bytes], { type });
}

/**
 * Reduce una foto como en el PC. Si el navegador no sabe abrirla como mapa de bits (HEIC
 * del iPhone en algunas versiones), se dibuja desde una <img>, que sí la entiende, y se
 * pasa a JPEG. Si tampoco, viaja tal cual y el PC la tratará como archivo.
 */
async function shrinkPhoto(file: File, name: string): Promise<{ blob: Blob; type: string }> {
  try {
    const prepared = await prepareImage(file, name);
    return { blob: base64Blob(prepared.data, prepared.mediaType), type: prepared.mediaType };
  } catch {
    const url = URL.createObjectURL(file);
    try {
      const image = new Image();
      image.src = url;
      await image.decode();
      const scale = Math.min(1, 1920 / Math.max(image.naturalWidth, image.naturalHeight, 1));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
      canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
      canvas.getContext("2d")?.drawImage(image, 0, 0, canvas.width, canvas.height);
      const blob = await new Promise<Blob | null>(resolve => canvas.toBlob(resolve, "image/jpeg", 0.86));
      if (blob) return { blob, type: "image/jpeg" };
    } catch { /* se envía el original */ } finally { URL.revokeObjectURL(url); }
    return { blob: file, type: file.type };
  }
}

function AttachmentChip({ item, index, onRemove }: { item: Attachment; index: number; onRemove: () => void }) {
  const uploading = !item.id && !item.error;
  return <div className={`r-att${item.error ? " is-error" : ""}`} title={item.error ?? item.name}>
    <span className="r-att-thumb">{item.preview ? <img src={item.preview} alt="" /> : <FileIcon size={20} />}</span>
    <span className="r-att-body">
      <span className="r-att-ref">[{item.kind} {index + 1}]<small>{item.error ? "no se subió" : uploading ? `${Math.round(item.progress * 100)} %` : formatSize(item.size)}</small></span>
      <span className="r-att-name">{item.error ?? item.name}</span>
    </span>
    {uploading && <span className="r-att-bar" style={{ transform: `scaleX(${Math.max(0.04, item.progress)})` }} />}
    <button type="button" className="r-att-x" aria-label={`Quitar ${item.name}`} onClick={onRemove}>
      <CloseIcon size={16} strokeWidth={2} /></button>
  </div>;
}

function Composer({ detail, onSend, onToast }: { detail: RemoteDetail; onSend: (text: string, attachments: string[]) => Promise<void>; onToast: (text: string) => void }) {
  const [text, setText] = useState("");
  const [items, setItems] = useState<Attachment[]>([]);
  const [busy, setBusy] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const textRef = useRef(text);
  textRef.current = text;
  const itemsRef = useRef(items);
  itemsRef.current = items;
  useEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 150)}px`;
  }, [text]);
  // Las vistas previas son URLs de objeto y las subidas siguen vivas: todo se suelta al salir.
  useEffect(() => () => { for (const item of itemsRef.current) { item.abort.abort(); if (item.preview) URL.revokeObjectURL(item.preview); } }, []);

  const update = (key: string, patch: Partial<Attachment>) => setItems(list => list.map(item => item.key === key ? { ...item, ...patch } : item));
  const caret = () => {
    const el = area.current;
    const end = textRef.current.length;
    return el && document.activeElement === el ? { start: el.selectionStart, end: el.selectionEnd } : { start: end, end };
  };

  const add = (files: File[]) => {
    const current = itemsRef.current;
    const pictures = files.filter(isPicture);
    const others = files.filter(file => !isPicture(file));
    const roomImages = MAX_IMAGES - current.filter(item => item.kind === "Imagen").length;
    const roomFiles = MAX_ATTACHED_FILES - current.filter(item => item.kind === "Archivo").length;
    if (pictures.length > roomImages) onToast(`Puedes adjuntar hasta ${MAX_IMAGES} imágenes por mensaje.`);
    if (others.length > roomFiles) onToast(`Puedes adjuntar hasta ${MAX_ATTACHED_FILES} archivos por mensaje.`);
    const accepted = [...pictures.slice(0, Math.max(0, roomImages)).map(file => ({ file, kind: "Imagen" as const })),
      ...others.slice(0, Math.max(0, roomFiles)).map(file => ({ file, kind: "Archivo" as const }))];
    if (!accepted.length) return;
    // Las citas «[Imagen 1]» van donde estaba el cursor, como en el PC.
    let draft = textRef.current;
    let selection = caret();
    for (const kind of ["Imagen", "Archivo"] as const) {
      const count = accepted.filter(entry => entry.kind === kind).length;
      const first = current.filter(item => item.kind === kind).length;
      const next = insertImageReferences(draft, selection, first, count, kind);
      draft = next.text;
      selection = next.selection;
    }
    setText(draft);
    const fresh: Attachment[] = accepted.map(({ file, kind }) => ({
      key: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`, kind, name: file.name || (kind === "Imagen" ? "foto.jpg" : "archivo"),
      size: file.size, preview: kind === "Imagen" ? URL.createObjectURL(file) : null, progress: 0, id: null, error: null, abort: new AbortController(),
    }));
    // Primero las imágenes y luego los archivos: así se numeran en el PC.
    setItems(list => [...list.filter(item => item.kind === "Imagen"), ...fresh.filter(item => item.kind === "Imagen"),
      ...list.filter(item => item.kind === "Archivo"), ...fresh.filter(item => item.kind === "Archivo")]);
    for (const [index, { file, kind }] of accepted.entries()) {
      const item = fresh[index];
      void (async () => {
        try {
          // Las fotos se reducen en el móvil (como en el PC): suben antes y gastan menos contexto.
          let body: Blob = file;
          let name = item.name;
          if (kind === "Imagen") {
            const prepared = await shrinkPhoto(file, item.name);
            body = prepared.blob;
            name = withExtension(item.name, prepared.type);
            update(item.key, { size: body.size, name });
          }
          const uploaded = await uploadFile(body, name, progress => update(item.key, { progress }), item.abort.signal);
          update(item.key, { id: uploaded.id, progress: 1, size: uploaded.size });
        } catch (error) {
          if (item.abort.signal.aborted) return;
          const message = error instanceof Error ? error.message : String(error);
          update(item.key, { error: message });
          onToast(`${item.name}: ${message}`);
        }
      })();
    }
  };

  const remove = (key: string) => {
    const list = itemsRef.current;
    const item = list.find(value => value.key === key);
    if (!item) return;
    item.abort.abort();
    if (item.preview) URL.revokeObjectURL(item.preview);
    const same = list.filter(value => value.kind === item.kind);
    const next = removeImageReference(textRef.current, caret(), same.indexOf(item), same.length, item.kind);
    setText(next.text);
    setItems(list.filter(value => value.key !== key));
  };

  const uploading = items.some(item => !item.id && !item.error);
  const failed = items.some(item => item.error);
  const ready = (text.trim().length > 0 || items.length > 0) && !uploading && !failed;
  const send = async () => {
    if (!ready || busy) return;
    setBusy(true);
    try {
      await onSend(text.trim(), items.flatMap(item => item.id ? [item.id] : []));
      for (const item of items) if (item.preview) URL.revokeObjectURL(item.preview);
      setText("");
      setItems([]);
    } catch { /* el aviso lo muestra quien envía */ } finally { setBusy(false); }
  };
  if (detail.locked) return <div className="r-composer"><div className="r-locked">{detail.locked}</div></div>;
  return <div className="r-composer">
    {detail.queues && <div className="r-queued">se entregará al terminar el turno{detail.queued > 0 ? ` · ${detail.queued} en cola` : ""}</div>}
    {items.length > 0 && <div className="r-atts">
      {items.map(item => <AttachmentChip key={item.key} item={item} index={items.filter(value => value.kind === item.kind).indexOf(item)} onRemove={() => remove(item.key)} />)}
    </div>}
    <div className="r-box">
      <button type="button" className="r-attach" aria-label="Adjuntar fotos o archivos" onClick={() => picker.current?.click()}>
        <PlusIcon size={22} />
      </button>
      <input ref={picker} type="file" multiple hidden onChange={event => {
        const files = [...(event.currentTarget.files ?? [])];
        event.currentTarget.value = "";
        add(files);
      }} />
      <textarea ref={area} rows={1} value={text} placeholder={detail.queues ? "Escribe para encolar…" : "Escribe una indicación…"} aria-label="Mensaje"
        onChange={event => setText(event.currentTarget.value)} />
      <button type="button" className="r-send" aria-label={detail.queues ? "Añadir a la cola" : "Enviar"} disabled={!ready || busy} onClick={() => void send()}>
        {busy || uploading ? <Loader /> : <ArrowUpIcon size={19} />}
      </button>
    </div>
  </div>;
}

function ChatScreen({ session, detail, onBack, onCommand, onToast }: {
  session: RemoteSession | null; detail: RemoteDetail | null; onBack: () => void;
  onCommand: (action: PhoneAction) => Promise<void>; onToast: (text: string) => void;
}) {
  const thread = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [sheetClosed, setSheetClosed] = useState<string | null>(null);
  const pending = detail?.pending ?? null;
  const sheetOpen = !!pending && sheetClosed !== pending.item;
  useEffect(() => {
    const el = thread.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [detail]);
  // Con el teclado abierto el hilo encoge: se mantiene pegado al final.
  useEffect(() => {
    const viewport = window.visualViewport;
    if (!viewport) return;
    const keep = () => { const el = thread.current; if (el && stick.current) el.scrollTop = el.scrollHeight; };
    viewport.addEventListener("resize", keep);
    return () => viewport.removeEventListener("resize", keep);
  }, []);
  const run = async (action: PhoneAction): Promise<void> => {
    try { await onCommand(action); } catch (error) { onToast(error instanceof Error ? error.message : String(error)); throw error; }
  };
  const title = session?.title ?? "Sesión";
  return <div className="r-screen">
    <header className="r-chat-head">
      <div className="r-chat-top">
        <button type="button" className="r-back" aria-label="Volver a las sesiones" onClick={onBack}>
          <ChevronIcon size={24} strokeWidth={2} direction="left" /></button>
        <div className="r-who"><b>{title}</b>
          <span>{session ? <><ProjectIcon id={session.project.id} size={13} />{session.project.name} · {session.agent}{session.model ? ` · ${session.model}` : ""}</> : "cargando…"}</span></div>
        {detail?.running && <button type="button" className="r-stop" onClick={() => void run({ kind: "interrupt" }).catch(() => undefined)}><StopIcon size={13} />Detener</button>}
      </div>
      {detail && detail.tasks.total > 0 && <div className="r-tasks">
        <div className="r-tasks-h"><b>{detail.tasks.current ?? (detail.tasks.done === detail.tasks.total ? "Tareas completadas" : "Tareas")}</b><span>{detail.tasks.done}/{detail.tasks.total}</span></div>
        <div className="r-seglist" style={{ gridTemplateColumns: `repeat(${Math.min(detail.tasks.total, 24)}, 1fr)` }}>
          {Array.from({ length: Math.min(detail.tasks.total, 24) }, (_, index) => {
            const scaled = Math.floor(index * detail.tasks.total / Math.min(detail.tasks.total, 24));
            return <i key={index} className={scaled < detail.tasks.done ? "is-done" : scaled === detail.tasks.done && detail.tasks.current ? "is-active" : ""} />;
          })}
        </div>
      </div>}
    </header>
    <div className="r-thread" ref={thread} onScroll={event => {
      const el = event.currentTarget;
      stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    }}>
      {!detail && <div className="r-empty"><Loader size={20} /></div>}
      {detail?.dormant && <div className="r-notice is-info">Esta sesión aún no se abrió en el PC desde que arrancó trex: su historial no está cargado. Lo que envíes desde aquí la reanuda.</div>}
      {detail && detail.hidden > 0 && <div className="r-turn">{detail.hidden} mensajes anteriores en el PC</div>}
      {detail && <Thread items={detail.items} />}
      {detail?.running && <WorkingLine since={detail.turnStartedAt} />}
      {pending && !sheetOpen && <button type="button" className="r-pending-bar" onClick={() => setSheetClosed(null)}>
        {pending.kind === "question" ? <><QuestionIcon size={15} />Te hace una pregunta</> : pending.kind === "plan" ? <><MapIcon size={15} />Propone un plan</> : <><AlertIcon size={15} />Pide permiso</>} · ver</button>}
    </div>
    {detail && <Composer detail={detail} onToast={onToast} onSend={(text, attachments) => run({ kind: "send", text, attachments })} />}
    {sheetOpen && pending && <Sheet agent={PROVIDER_NAME[session?.provider ?? ""] ?? session?.agent ?? "El agente"} pending={pending}
      onClose={() => setSheetClosed(pending.item)}
      onAnswer={(allowed, remember, choices) => run({ kind: "answer", item: pending.item, allowed, remember, choices })} />}
  </div>;
}

// --- D/E · Hojas inferiores -------------------------------------------------------------------

function Sheet({ agent, pending, onClose, onAnswer }: { agent: string; pending: RemotePending; onClose: () => void;
  onAnswer: (allowed: boolean, remember: boolean, choices: RemoteChoice[] | null) => Promise<void> }) {
  return <div className="r-sheet-wrap">
    <button type="button" className="r-scrim" aria-label="Ocultar" onClick={onClose} />
    <div className="r-sheet" role="dialog" aria-modal="true" aria-label={pending.kind === "question" ? `${agent} pregunta` : `${agent} pide permiso`}>
      <button type="button" className="r-grab" aria-label="Ocultar" onClick={onClose} />
      {pending.kind === "question" ? <QuestionSheet agent={agent} pending={pending} onAnswer={onAnswer} />
        : pending.kind === "plan" ? <PlanSheet agent={agent} pending={pending} onAnswer={onAnswer} />
        : <PermissionSheet agent={agent} pending={pending} onAnswer={onAnswer} />}
    </div>
  </div>;
}

function useBusy(): [string | null, (key: string, work: () => Promise<void>) => void] {
  const [busy, setBusy] = useState<string | null>(null);
  return [busy, (key, work) => { if (busy) return; setBusy(key); void work().catch(() => undefined).finally(() => setBusy(null)); }];
}

function PermissionSheet({ agent, pending, onAnswer }: { agent: string; pending: Extract<RemotePending, { kind: "permission" }>; onAnswer: (allowed: boolean, remember: boolean, choices: null) => Promise<void> }) {
  const [busy, act] = useBusy();
  const what = pending.command ? "ejecutar un comando" : pending.added || pending.removed ? `editar ${pending.target}` : `${pending.verb.toLowerCase()} ${pending.target}`.trim();
  return <>
    <div className="r-rule"><span>{agent} pide permiso</span></div>
    <div className="r-perm">
      <div className="r-perm-what">Quiere <b>{what}</b> en tu PC</div>
      {pending.command && <div className="r-cmd"><span className="r-cmd-p">$</span> {pending.command}<span className="r-cmd-cwd">{pending.cwd}</span></div>}
      {!pending.command && pending.detail && <div className="r-cmd">{pending.detail}</div>}
      {(pending.added > 0 || pending.removed > 0) && <div className="r-diff"><span className="is-add">+{pending.added}</span> <span className="is-del">−{pending.removed}</span></div>}
      {pending.description && <div className="r-why">{pending.description}</div>}
    </div>
    <div className="r-acts">
      <button type="button" className="r-btn is-tall" disabled={!!busy} onClick={() => act("deny", () => onAnswer(false, false, null))}>{busy === "deny" ? <Loader /> : "Rechazar"}</button>
      <button type="button" className="r-btn is-warn is-tall" disabled={!!busy} onClick={() => act("allow", () => onAnswer(true, false, null))}>{busy === "allow" ? <Loader /> : "Permitir una vez"}</button>
      {pending.remember && <button type="button" className="r-btn is-ghost is-wide" disabled={!!busy} onClick={() => act("always", () => onAnswer(true, true, null))}>{busy === "always" ? <Loader /> : pending.remember}</button>}
    </div>
    <div className="r-hint">también lo verás en el PC · lo que respondas primero manda</div>
  </>;
}

function PlanSheet({ agent, pending, onAnswer }: { agent: string; pending: Extract<RemotePending, { kind: "plan" }>; onAnswer: (allowed: boolean, remember: boolean, choices: null) => Promise<void> }) {
  const [busy, act] = useBusy();
  return <>
    <div className="r-rule"><span>{agent} terminó el plan</span></div>
    <div className="r-plan"><Markdown text={pending.plan || "Sin detalles."} /></div>
    <div className="r-acts">
      <button type="button" className="r-btn is-tall" disabled={!!busy} onClick={() => act("deny", () => onAnswer(false, false, null))}>{busy === "deny" ? <Loader /> : "Seguir planificando"}</button>
      <button type="button" className="r-btn is-primary is-tall" disabled={!!busy} onClick={() => act("allow", () => onAnswer(true, false, null))}>{busy === "allow" ? <Loader /> : "Aprobar plan"}</button>
    </div>
  </>;
}

function QuestionSheet({ agent, pending, onAnswer }: { agent: string; pending: Extract<RemotePending, { kind: "question" }>; onAnswer: (allowed: boolean, remember: boolean, choices: RemoteChoice[]) => Promise<void> }) {
  const questions = pending.questions;
  const [step, setStep] = useState(0);
  const [choices, setChoices] = useState<RemoteChoice[]>(() => questions.map(q => ({ question: q.question, selected: [], other: "" })));
  const [writing, setWriting] = useState(false);
  const [busy, act] = useBusy();
  const question: RemoteQuestion | undefined = questions[step];
  if (!question) return null;
  const choice = choices[step];
  const last = step === questions.length - 1;
  const answered = choice.selected.length > 0 || choice.other.trim().length > 0;
  const update = (next: RemoteChoice) => setChoices(list => list.map((value, index) => index === step ? next : value));
  const advance = (list = choices) => {
    if (!last) { setStep(step + 1); setWriting(false); return; }
    act("send", () => onAnswer(true, false, list));
  };
  const pick = (label: string) => {
    if (question.multiSelect) { update({ ...choice, selected: choice.selected.includes(label) ? choice.selected.filter(v => v !== label) : [...choice.selected, label] }); return; }
    const next = choices.map((value, index) => index === step ? { ...value, selected: [label], other: "" } : value);
    setChoices(next);
  };
  return <>
    <div className="r-rule"><span>{pending.title || `${agent} pregunta`}</span>{questions.length > 1 && <span className="r-n">{step + 1} de {questions.length}</span>}</div>
    <p className="r-q">{question.question}</p>
    <div className="r-opts">
      {question.options.map((option, index) => <button type="button" key={option.label} className={`r-opt${choice.selected.includes(option.label) ? " is-sel" : ""}`}
        aria-pressed={choice.selected.includes(option.label)} onClick={() => pick(option.label)}>
        <span className="r-opt-k">{index + 1}</span>
        <span><b>{option.title}{option.recommended && <small> · recomendada</small>}</b>{option.description && <span>{option.description}</span>}</span>
      </button>)}
      {question.other && (writing || !question.options.length
        ? <textarea className="r-other-input" autoFocus={question.options.length > 0} rows={2} value={choice.other} placeholder="Tu respuesta…"
            onChange={event => update({ ...choice, other: event.currentTarget.value, selected: question.multiSelect ? choice.selected : [] })} />
        : <button type="button" className="r-other" onClick={() => setWriting(true)}><PencilIcon size={15} />Otra respuesta…</button>)}
    </div>
    <div className="r-row">
      <button type="button" className="r-btn is-ghost is-tall" disabled={!!busy} onClick={() => act("skip", () => onAnswer(false, false, choices))}>Omitir</button>
      <button type="button" className="r-btn is-primary is-tall r-grow" disabled={!answered || !!busy} onClick={() => advance()}>
        {busy === "send" ? <Loader /> : last ? "Responder" : "Siguiente"}</button>
    </div>
  </>;
}

// --- Este dispositivo ---------------------------------------------------------------------------

/** Medidas de la pantalla, para diagnosticar huecos o recortes en un móvil concreto. */
function ScreenInfo() {
  const [, redraw] = useState(0);
  useEffect(() => {
    const update = () => redraw(value => value + 1);
    window.addEventListener("resize", update);
    window.visualViewport?.addEventListener("resize", update);
    return () => { window.removeEventListener("resize", update); window.visualViewport?.removeEventListener("resize", update); };
  }, []);
  return <div><span className="r-meta">pantalla</span><b className="r-mono">{viewportReport()}</b></div>;
}

/** Avisos con la app cerrada: apagados hasta que la persona los pide en este móvil. */
function Notices({ status, why, busy, error, start, stop }: NoticesState) {
  return <>
    {status === "missing" ? <p className="r-note">{why}</p>
      : status === "blocked" ? <p className="r-note">Los avisos de trex están bloqueados en este móvil. Permítelos en los ajustes del sistema y vuelve aquí.</p>
      : status === "checking" ? <p className="r-note">{error ? "No se pudo comprobar si están activados." : "Comprobando…"}</p>
      : <>
        <p className="r-note">{status === "on" ? "Te avisa cuando una sesión te necesita, termina o falla, aunque la app esté cerrada."
          : "Recibe un aviso cuando una sesión te necesite, termine o falle, aunque la app esté cerrada."}</p>
        <button type="button" className="r-btn" disabled={busy} onClick={status === "on" ? stop : start}>
          {busy ? <Loader /> : status === "on" ? "Desactivar avisos" : "Activar avisos"}</button>
      </>}
    {error && <p className="r-note" role="alert">{error}</p>}
  </>;
}

function DeviceScreen({ host, device, notices, onForget }: { host: string; device: { id: string; name: string } | null; notices: NoticesState; onForget: () => void }) {
  return <div className="r-scroll">
    <div className="r-rule r-sec"><span>Este dispositivo</span></div>
    <div className="r-card r-device">
      <div><span className="r-meta">nombre</span><b>{device?.name ?? "—"}</b></div>
      <div><span className="r-meta">conectado a</span><b>{host || "PC"} · {location.host}</b></div>
      <ScreenInfo />
    </div>
    <div className="r-rule r-sec"><span>Avisos</span></div>
    <div className="r-card r-device">
      <Notices {...notices} />
    </div>
    <div className="r-rule r-sec"><span>Seguridad</span></div>
    <div className="r-card r-device">
      <p className="r-note">Para quitarle el acceso a este dispositivo, desvincúlalo aquí o en Ajustes › Acceso remoto del PC.</p>
      <button type="button" className="r-btn is-danger" onClick={onForget}>Olvidar este dispositivo</button>
    </div>
  </div>;
}

// --- Aplicación ---------------------------------------------------------------------------------

type Tab = "sessions" | "waiting" | "device";

export default function RemoteApp() {
  const client = useRef<RemoteClient | null>(null);
  const [state, setState] = useState<ConnectionState>(storedToken() ? "connecting" : "denied");
  const [reason, setReason] = useState<string | null>(null);
  const [host, setHost] = useState("");
  const [device, setDevice] = useState<{ id: string; name: string } | null>(null);
  const [latency, setLatency] = useState<number | null>(null);
  const [sessions, setSessions] = useState<RemoteSession[]>([]);
  const [open, setOpen] = useState<string | null>(null);
  const [detail, setDetail] = useState<RemoteDetail | null>(null);
  const [tab, setTab] = useState<Tab>("sessions");
  const [toast, setToast] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const toggleProject = (project: string) => setExpanded(previous => {
    const next = new Set(previous);
    if (!next.delete(project)) next.add(project);
    return next;
  });
  const openRef = useRef(open);
  openRef.current = open;
  const notices = useNotices(state === "online");

  useEffect(() => {
    const instance = new RemoteClient({
      state: (next, why) => { setState(next); if (why) setReason(why); },
      ready: info => { setHost(info.host); setDevice(info.device); },
      sessions: list => {
        setSessions(list);
      },
      detail: (id, value) => { if (id === openRef.current) setDetail(value); },
      theme: applyTheme,
      latency: setLatency,
    });
    client.current = instance;
    instance.connect();
    return () => instance.stop();
  }, []);

  // Atrás del sistema (Android) vuelve a la lista.
  useEffect(() => {
    const back = () => { setOpen(null); setDetail(null); client.current?.watch(null); };
    window.addEventListener("popstate", back);
    return () => window.removeEventListener("popstate", back);
  }, []);

  // Al tocar un aviso se abre su chat: el que dice la dirección si la app estaba cerrada, o el que manda el aviso.
  const openNotice = useRef((_: string) => {});
  useEffect(() => {
    const linked = /[#&]chat=([^&]+)/.exec(location.hash)?.[1];
    if (linked) { history.replaceState(null, "", location.pathname); openNotice.current(decodeURIComponent(linked)); }
    const told = (event: MessageEvent) => { if (typeof event.data?.open === "string") openNotice.current(event.data.open); };
    navigator.serviceWorker?.addEventListener("message", told);
    return () => navigator.serviceWorker?.removeEventListener("message", told);
  }, []);

  useEffect(() => { if (!toast) return; const timer = setTimeout(() => setToast(null), 4200); return () => clearTimeout(timer); }, [toast]);

  const openSession = (id: string) => {
    setOpen(id); setDetail(null);
    client.current?.watch(id);
    history.pushState({ session: id }, "");
  };
  openNotice.current = id => { if (openRef.current !== id) openSession(id); };
  const closeSession = () => { if (history.state?.session) history.back(); else { setOpen(null); setDetail(null); client.current?.watch(null); } };
  const command = (session: string, action: PhoneAction) => client.current?.command(session, action) ?? Promise.reject(new Error("Sin conexión."));
  const quick = async (session: RemoteSession, allowed: boolean) => {
    if (!session.need) return;
    try { await command(session.id, { kind: "answer", item: session.need.item, allowed, remember: false, choices: null }); }
    catch (error) { setToast(error instanceof Error ? error.message : String(error)); }
  };
  const forget = () => { if (notices.status === "on") notices.stop(); forgetToken(); client.current?.stop(); setState("denied"); setReason(null); };

  if (state === "denied") return <div className="r-app"><PairScreen reason={reason} /></div>;

  const waiting = sessions.filter(session => session.status === "needs").length;
  const current = open ? sessions.find(session => session.id === open) ?? null : null;
  const offline = state !== "online";

  return <div className="r-app">
    {open ? <ChatScreen session={current} detail={detail} onBack={closeSession} onCommand={action => command(open, action)} onToast={setToast} />
      : <div className="r-screen">
        <header className="r-top"><Brand /><span className="r-wordmark">trex</span><LinkChip state={state} host={host} latency={latency} /></header>
        {tab === "device" ? <DeviceScreen host={host} device={device} notices={notices} onForget={forget} />
          : state === "connecting" && !sessions.length ? <div className="r-empty"><Loader size={22} /><span>Conectando con tu PC…</span></div>
          : <SessionList sessions={sessions} onlyWaiting={tab === "waiting"} expanded={expanded} onToggle={toggleProject}
            onShowWaiting={() => setTab("waiting")} onOpen={openSession} onQuick={quick} />}
        <nav className="r-dock" aria-label="Secciones">
          <button type="button" className={`r-tab${tab === "sessions" ? " is-on" : ""}`} aria-current={tab === "sessions" ? "page" : undefined} onClick={() => setTab("sessions")}>
            <LinesIcon size={23} />Sesiones</button>
          <button type="button" className={`r-tab${tab === "waiting" ? " is-on" : ""}`} aria-current={tab === "waiting" ? "page" : undefined} onClick={() => setTab("waiting")}>
            <AlertIcon size={23} />
            <span>Esperan{waiting > 0 && <span className="r-badge">{waiting}</span>}</span></button>
          <button type="button" className={`r-tab${tab === "device" ? " is-on" : ""}`} aria-current={tab === "device" ? "page" : undefined} onClick={() => setTab("device")}>
            <PhoneIcon size={23} />Este móvil</button>
        </nav>
      </div>}
    {offline && open && <div className="r-offline" role="status">{state === "connecting" ? "Reconectando…" : "Sin conexión con el PC. Reintentando…"}</div>}
    {toast && <div className="r-toast" role="alert" onClick={() => setToast(null)}>{toast}</div>}
  </div>;
}
