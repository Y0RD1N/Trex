import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { open, save } from "@tauri-apps/plugin-dialog";
import { formatError } from "../api";
import { readImageFile, type ChatAttachment } from "../chatImages";
import { saveFileCopy } from "../sharedFiles";
import { nativePicture } from "../codexChat";
import { activeImageJob, libraryPhotoId, type ImageJob, type Photo } from "../imageGeneration";
import type { Studio, StudioDraft } from "../images";
import type { ToolItem } from "../chatState";
import { useImageViewer } from "./ImageViewer";
import { CloseIcon, CopyIcon, DownloadIcon, ImageIcon, PaperclipIcon, PencilIcon, RotateIcon, SearchIcon } from "./Icons";
import "./ImageStudio.css";

type Controls = { studio: Studio; attach: (photo: Photo) => Promise<void>; canAttach: boolean };
export const ImageContext = createContext<Controls | null>(null);
const picture = async (path: string) => {
  const image = await readImageFile(path);
  return "data:" + image.mediaType + ";base64," + image.data;
};
function Thumbnail({ path, alt }: { path: string; alt: string }) {
  const [src, setSrc] = useState("");
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    let active = true;
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      void picture(path).then(url => { if (active) setSrc(url); }, () => { if (active) setSrc("error"); });
    }, { rootMargin: "180px" });
    if (ref.current) observer.observe(ref.current);
    return () => { active = false; observer.disconnect(); };
  }, [path]);
  return <span className="im-thumb" ref={ref}>{src && src !== "error" ? <img src={src} alt={alt} /> : src === "error" ? "Sin vista previa" : <ImageIcon />}</span>;
}
export type PhotoAction = { label: string; done?: string; icon: (size?: number) => ReactNode; disabled?: boolean; run: () => Promise<void> };
/** What can be done with a photo, shared by its card and by the reply that shows it. */
function photoActions({ studio, attach, canAttach }: Controls, photo: Photo, name: string): PhotoAction[] {
  return [
    { label: "Adjuntar al chat", icon: size => <PaperclipIcon size={size} />, disabled: !canAttach,
      run: async () => { await attach(photo); studio.close(); } },
    { label: "Editar imagen", icon: size => <PencilIcon size={size} />,
      run: async () => studio.open({ prompt: "", reference: photo.id, preview: photo.preview, label: name, transparent: photo.transparent }) },
    ...(photo.prompt ? [{ label: "Reutilizar instrucciones", icon: (size?: number) => <RotateIcon size={size} />,
      run: async () => studio.open({ prompt: photo.prompt, transparent: photo.transparent, reference: photo.source ?? undefined, label: photo.source ? "Referencia original" : undefined }) }] : []),
    { label: "Copiar imagen", done: "Imagen copiada", icon: size => <CopyIcon size={size} />, run: async () => {
      const data = await readImageFile(photo.path);
      const bytes = Uint8Array.from(atob(data.data), c => c.charCodeAt(0));
      await navigator.clipboard.write([new ClipboardItem({ "image/png": new Blob([bytes], { type: "image/png" }) })]);
    } },
  ];
}
/**
 * Actions for a file card of a reply when the file is a photo of the library,
 * also after reopening the chat. While the card has its picture on screen
 * (`visible`), the photo is not repeated where it was requested.
 */
export function useLibraryPhoto(path: string, name: string, visible: boolean): PhotoAction[] {
  const controls = useContext(ImageContext);
  const studio = controls?.studio;
  const id = libraryPhotoId(path);
  const recent = id ? studio?.jobs.flatMap(job => job.photos).find(photo => photo.id === id) : undefined;
  const [stored, setStored] = useState<Photo>();
  const find = studio?.ready ? studio.find : undefined;
  const show = studio?.show;
  const pending = !recent && stored?.id !== id;
  useEffect(() => {
    if (!id || !find || !pending) return;
    let live = true;
    void find(id).then(photo => { if (live) setStored(photo); }, () => {});
    return () => { live = false; };
  }, [id, find, pending]);
  useLayoutEffect(() => id && visible ? show?.(id) : undefined, [id, visible, show]);
  const photo = recent ?? (stored?.id === id ? stored : undefined);
  return controls && studio?.enabled && photo ? photoActions(controls, photo, name) : [];
}
function PhotoCard({ photo }: { photo: Photo }) {
  const controls = useContext(ImageContext)!;
  const viewer = useImageViewer();
  const name = "imagen-" + photo.id.slice(0,8) + ".png";
  const [feedback, setFeedback] = useState("");
  const act = (task: () => Promise<void>) => { setFeedback(""); void task().catch(reason => setFeedback(formatError(reason))); };
  const view = async () => {
    const src = await picture(photo.path);
    viewer.open([{ src, name, path: photo.path }], 0);
  };
  const saveAs = async () => {
    const target = await save({ title: "Guardar una copia", defaultPath: name, filters: [{ name: "PNG", extensions: ["png"] }] });
    if (target) { await saveFileCopy(photo.path, target); setFeedback("Copia guardada"); }
  };
  return <article className="im-card">
    <button type="button" className="im-view" onClick={() => act(view)} title={photo.prompt || name} aria-label="Ampliar imagen">
      <Thumbnail path={photo.preview} alt={photo.prompt || name} />
      <small>{photo.width} × {photo.height}</small>
    </button>
    <div className="im-tools">
      {photoActions(controls, photo, name).map(action => <button key={action.label} type="button" disabled={action.disabled} title={action.label} aria-label={action.label}
        onClick={() => act(async () => { await action.run(); if (action.done) setFeedback(action.done); })}>{action.icon()}</button>)}
      <button type="button" title="Guardar como…" aria-label="Guardar como" onClick={() => act(saveAs)}><DownloadIcon /></button>
    </div>
    {feedback && <small role="status">{feedback}</small>}
  </article>;
}
export function NativeImage({ item }: { item: ToolItem }) {
  const { studio } = useContext(ImageContext)!;
  const [photo, setPhoto] = useState<Photo>();
  const [error, setError] = useState("");
  const raw = nativePicture(item.input);
  useEffect(() => {
    if (!studio.ready || !raw) return;
    let mounted = true;
    void studio.importNative(raw).then(next => { if (mounted) setPhoto(next); }, reason => { if (mounted) setError(formatError(reason)); });
    return () => { mounted = false; };
  }, [raw, studio.ready, studio.importNative]);
  if (!studio.enabled || !raw) return null;
  return <div className="im-results">{photo ? <PhotoCard photo={photo} /> : <small role="status">{error || "Preparando imagen…"}</small>}</div>;
}

const status = { approval: "Por confirmar", queued: "En cola", running: "Generando", failed: "Error", cancelled: "Cancelada", completed: "Generada" };
function JobRow({ job }: { job: ImageJob }) {
  const { studio } = useContext(ImageContext)!;
  const active = activeImageJob(job);
  const photos = job.photos.filter(photo => !studio.shown.has(photo.id));
  // The reply already shows everything this job made.
  if (job.status === "completed" && job.photos.length && !photos.length) return null;
  return <div className="im-job">
    <div className="im-job-title" role="status"><ImageIcon size={15} /> {status[job.status]} · Codex
      {job.count > 1 && photos.length === job.photos.length && <span>{job.photos.length} de {job.count}</span>}
      {active && <button type="button" className="btn btn-small" onClick={() => studio.decide(job.id, false)}>Cancelar</button>}
    </div>
    <div className="im-prompt" title={job.prompt}>{job.prompt}</div>
    {job.error && <div className="im-error" role="alert">{job.error}</div>}
    {!!photos.length && <div className="im-results">{photos.map(photo => <PhotoCard key={photo.id} photo={photo} />)}</div>}
  </div>;
}
/** The jobs requested at one point of the chat. */
export function ImageJobs({ ids }: { ids: string[] }) {
  const { studio } = useContext(ImageContext)!;
  if (!studio.enabled) return null;
  return <>{studio.jobs.filter(job => ids.includes(job.id)).map(job => <JobRow key={job.id} job={job} />)}</>;
}
export function ImageConsent() {
  const { studio } = useContext(ImageContext)!;
  const job = studio.jobs.find(j => j.status === "approval");
  if (studio.error) return <div className="im-confirm"><small role="alert">{studio.error}</small>
    <button className="btn btn-small" type="button" onClick={studio.clearError}>Cerrar</button></div>;
  if (!job || !studio.enabled) return null;
  return <section className="im-confirm" aria-label="Autorizar imágenes">
    <strong>Generar {job.count === 1 ? "una imagen" : job.count + " imágenes"} con {studio.profile?.name}</strong>
    <div className="im-review"><p>{job.prompt}</p>{job.reference && <p>Referencia · {job.reference}</p>}</div>
    <small>Envía la solicitud a OpenAI y consume cuota o créditos de Codex.
      {studio.prefs?.confirm === "session" && " También autoriza las siguientes solicitudes de este chat."}</small>
    <div><button type="button" className="btn btn-small" onClick={() => studio.decide(job.id,false)}>Rechazar</button>
      <button type="button" className="btn btn-small btn-primary" onClick={() => studio.decide(job.id,true)}>
        {studio.prefs?.confirm === "session" ? "Permitir en este chat" : "Generar"}</button></div>
  </section>;
}

function ImageForm({ initial, attachments }: { initial: StudioDraft; attachments: ChatAttachment[] }) {
  const { studio } = useContext(ImageContext)!;
  const [prompt, setPrompt] = useState(initial.prompt);
  const [count, setCount] = useState(1);
  const [transparent, setTransparent] = useState(!!initial.transparent);
  const [reference, setReference] = useState(initial.reference);
  const [label, setLabel] = useState(initial.label);
  const [preview, setPreview] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const id = useRef(crypto.randomUUID());
  useEffect(() => {
    if (!initial.preview) return;
    let live = true;
    void picture(initial.preview).then(src => { if (live) setPreview(src); }, () => {});
    return () => { live = false; };
  }, [initial.preview]);
  const choose = async () => {
    setBusy(true);
    try {
      const path = await open({ multiple: false, filters: [{ name: "Imagen", extensions: ["png","jpg","jpeg"] }] });
      if (!path) return;
      const src = await picture(path);
      setReference(src); setPreview(src); setLabel(path.split(/[\\/]/).pop()); setError("");
    } catch (reason) { setError(formatError(reason)); }
    finally { setBusy(false); }
  };
  const submit = async () => {
    if (!prompt.trim() || busy) return;
    setBusy(true);
    try { await studio.create({ prompt: prompt.trim(), count, transparent, reference, requestId: id.current }); }
    catch (reason) { setError(formatError(reason)); setBusy(false); }
  };
  return <form className="im-form" onSubmit={event => { event.preventDefault(); void submit(); }}>
    <textarea autoFocus aria-label="Instrucciones de imagen" maxLength={6000} value={prompt} onChange={e => setPrompt(e.currentTarget.value)}
      placeholder={reference ? "¿Qué quieres cambiar y qué debe conservarse?" : "Describe la imagen, su composición y el estilo que buscas…"} />
    <div className="im-form-options">
      {reference ? <button className="im-source" type="button" title="Quitar referencia" onClick={() => { setReference(undefined); setPreview(undefined); }}>{preview && <img alt="" src={preview} />}<span>{label}</span><CloseIcon size={13} /></button>
        : <><button type="button" className="btn btn-small" disabled={busy} onClick={() => void choose()}><ImageIcon size={14} />Referencia</button>
          {attachments.filter(a => !a.preparing && ["image/png","image/jpeg"].includes(a.mediaType)).map(a =>
            <button type="button" key={a.id} className="im-attachment" title={"Usar " + a.name} onClick={() => { setReference(a.preview); setPreview(a.preview); setLabel(a.name); }}><img src={a.preview} alt={a.name} /></button>)}</>}
      <label><input type="checkbox" checked={transparent} onChange={e => setTransparent(e.currentTarget.checked)} />Fondo transparente</label>
    </div>
    <div className="im-submit">
      <small>{studio.profile?.name} · Usa cuota o créditos de Codex</small>
      {(studio.prefs?.limit ?? 1) > 1 && <select value={count} aria-label="Cantidad de imágenes" onChange={e => setCount(Number(e.currentTarget.value))}>
        {Array.from({length:studio.prefs!.limit},(_,i) => <option key={i} value={i+1}>{i+1}</option>)}</select>}
      <button type="submit" className="btn btn-primary" disabled={!prompt.trim() || busy || !studio.ready}>{busy ? "Enviando…" : reference ? "Crear versión" : "Generar"}</button>
    </div>
    {error && <small className="im-error" role="alert">{error}</small>}
  </form>;
}
export function ImageStudio({ attachments }: { attachments: ChatAttachment[] }) {
  const { studio } = useContext(ImageContext)!;
  const [photos, setPhotos] = useState<Photo[]>();
  const [query, setQuery] = useState("");
  const [failure, setFailure] = useState("");
  const panel = useRef<HTMLDivElement>(null);
  const [revision, setRevision] = useState(0);
  useEffect(() => { setRevision(value => value + 1); }, [studio.draft]);
  useEffect(() => {
    const opener = document.activeElement;
    return () => { if (opener instanceof HTMLElement && opener.isConnected) opener.focus({preventScroll:true}); };
  }, []);
  useEffect(() => {
    let live = true;
    void studio.load().then(value => { if (live) setPhotos(value); }, reason => { if (live) setFailure(formatError(reason)); });
    return () => { live = false; };
  }, [studio.load, studio.jobs]);
  if (!studio.draft) return null;
  const filtered = photos?.filter(p => p.prompt.toLowerCase().includes(query.toLowerCase().trim()));
  const keyboard = (e: KeyboardEvent) => {
    e.stopPropagation();
    if (e.key === "Escape") { e.preventDefault(); studio.close(); }
    if (e.key !== "Tab") return;
    const targets = panel.current?.querySelectorAll<HTMLElement>("button:not(:disabled),input,select,textarea");
    if (!targets?.length) return;
    const end = targets.length - 1;
    if (document.activeElement === targets[e.shiftKey ? 0 : end]) { e.preventDefault(); targets[e.shiftKey ? end : 0].focus(); }
  };
  return createPortal(<div className="im-overlay" onMouseDown={e => { if (e.target===e.currentTarget) studio.close(); }}>
    <div ref={panel} role="dialog" aria-modal="true" aria-label="Imágenes con Codex" className="im-panel" onKeyDown={keyboard}>
      <header><ImageIcon size={20} /><strong>Imágenes con Codex</strong>
        <button type="button" className="im-close" aria-label="Cerrar" onClick={studio.close}><CloseIcon /></button></header>
      <ImageForm key={revision} initial={studio.draft} attachments={attachments} />
      <div className="im-library-title"><strong>Biblioteca del proyecto</strong>
        {!!photos?.length && <label><SearchIcon size={14} /><input value={query} placeholder="Buscar" aria-label="Buscar imágenes" onChange={e => setQuery(e.currentTarget.value)} /></label>}</div>
      <div className="im-gallery">{failure || (!filtered ? "Cargando…" : !filtered.length ?
        <small>{query ? "No hay coincidencias." : "Aquí aparecerán las imágenes y sus versiones. Los originales se conservan en este equipo."}</small> :
        filtered.map(photo => <PhotoCard key={photo.id} photo={photo} />))}</div>
    </div>
  </div>,document.body);
}
