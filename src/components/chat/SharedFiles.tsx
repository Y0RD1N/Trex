/**
 * Archivos que el asistente comparte en sus respuestas.
 *
 * Un enlace a un archivo local en una línea propia es un adjunto: una tarjeta
 * con su tipo, tamaño y carpeta, y botones para abrirlo, mostrarlo en su
 * carpeta o guardarlo donde se quiera. Al pulsarla, los documentos, el código,
 * las tablas y los PDF se leen en el visor de la app (`FileViewer`) y las
 * imágenes se amplían en el de imágenes; el resto se abre con el sistema. Un
 * enlace dentro de una frase es una referencia: queda en el texto y se abre igual.
 */
import { createContext, useContext, useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { formatError, getAppInfo } from "../../api";
import { readImageFile } from "../../chatImages";
import { decodePreview, htmlPreview, previewKind, readPreview } from "../../filePreview";
import {
  baseName, canPreviewProjectFile, fileInfo, fileKind, fileKindLabel, folderLabel, formatBytes, openFile, revealFile, saveFileCopy,
  type Attachment, type FileInfo,
} from "../../sharedFiles";
import { useFileViewer } from "../FileViewer";
import { useImageViewer, type ViewerImage } from "../ImageViewer";
import { useLibraryPhoto, type PhotoAction } from "../ImageStudio";
import { CheckIcon, DownloadIcon, ExternalIcon, FileIcon, FolderIcon } from "../Icons";

/** Carpeta del proyecto (para las rutas relativas) y si la respuesta aún está llegando. */
export const SharedFilesContext = createContext<{ cwd: string; projectRoot?: string; streaming: boolean }>({ cwd: "", streaming: false });

let homeDir: Promise<string> | null = null;
const home = (): Promise<string> => homeDir ??= getAppInfo().then(info => info.homeDir).catch(() => "");

/** Carpeta personal del usuario (vacía mientras llega), para describir dónde está un archivo. */
export function useHome(): string {
  const [value, setValue] = useState("");
  useEffect(() => { void home().then(setValue); }, []);
  return value;
}

function useFileInfo(path: string): FileInfo | null {
  const [info, setInfo] = useState<FileInfo | null>(null);
  useEffect(() => {
    let alive = true;
    setInfo(null);
    void fileInfo(path).then(result => { if (alive) setInfo(result ?? null); }).catch(() => undefined);
    return () => { alive = false; };
  }, [path]);
  return info;
}

/** Imágenes ya leídas, para no repetir la lectura al volver a pintar el hilo. */
const imageCache = new Map<string, Promise<string>>();
const IMAGE_CACHE_SIZE = 40;

function loadImage(path: string): Promise<string> {
  let pending = imageCache.get(path);
  if (!pending) {
    pending = readImageFile(path).then(image => `data:${image.mediaType};base64,${image.data}`);
    pending.catch(() => imageCache.delete(path));
    imageCache.set(path, pending);
    if (imageCache.size > IMAGE_CACHE_SIZE) imageCache.delete(imageCache.keys().next().value!);
  }
  return pending;
}

function useImage(path: string, enabled: boolean, project?: string): { src: string | null; failed: boolean } {
  const key = JSON.stringify([path, project]);
  const [state, setState] = useState<{ key: string; src: string | null; failed: boolean } | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    const load = project
      ? readImageFile(path, project).then(image => `data:${image.mediaType};base64,${image.data}`)
      : loadImage(path);
    void load.then(src => { if (alive) setState({ key, src, failed: false }); },
      () => { if (alive) setState({ key, src: null, failed: true }); });
    return () => { alive = false; };
  }, [path, enabled, project, key]);
  return enabled && state?.key === key ? state : { src: null, failed: false };
}

function useNearViewport(ref: RefObject<HTMLElement | null>, enabled: boolean): boolean {
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    if (!enabled || seen || !ref.current) return;
    if (typeof IntersectionObserver !== "function") { setSeen(true); return; }
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) {
        setSeen(true);
        observer.disconnect();
      }
    }, { rootMargin: "160px" });
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, [ref, enabled, seen]);
  return enabled && seen;
}

export function InlineImage({ path, alt, linked }: { path: string; alt: string; linked: boolean }) {
  const { cwd, projectRoot = cwd, streaming } = useContext(SharedFilesContext);
  const ref = useRef<HTMLSpanElement>(null);
  const viewer = useImageViewer();
  const allowed = fileKind(path) === "image" && canPreviewProjectFile(path, projectRoot);
  const visible = useNearViewport(ref, allowed && !streaming);
  const image = useImage(path, visible, projectRoot);
  const name = alt || baseName(path);
  const picture = image.src ? <img src={image.src} alt={name} decoding="async" /> : null;
  const expand = () => {
    if (image.src) viewer.open([{ src: image.src, name: baseName(path), path }]);
  };
  const fallback = linked ? name : <FileLink path={path}>{name}</FileLink>;
  return <span ref={ref} className="chat-inline-image">
    {picture ? (linked ? picture : <button type="button" aria-label={`Ampliar ${name}`} onClick={expand}>{picture}</button>) : fallback}
  </span>;
}

const HTML_THUMBNAIL_MAX = 256 * 1024;
const HTML_THUMBNAIL_WIDTH = 800;

function HtmlThumbnail({ path, project, name, open }: {
  path: string; project: string; name: string; open: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const visible = useNearViewport(ref, true);
  const [preview, setPreview] = useState<ReturnType<typeof htmlPreview> | null>(null);
  const [failed, setFailed] = useState(false);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    if (!visible) return;
    let active = true;
    void readPreview(path, HTML_THUMBNAIL_MAX + 1, project).then(bytes => {
      if (!active) return;
      const { text, binary } = decodePreview(bytes);
      if (binary || bytes.length > HTML_THUMBNAIL_MAX || !text.trim()) setFailed(true);
      else setPreview(htmlPreview(text));
    }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [visible, path, project]);
  useEffect(() => {
    const element = ref.current;
    if (!element || failed || !preview || preview.needsScript) return;
    const measure = () => setWidth(element.clientWidth);
    measure();
    if (typeof ResizeObserver !== "function") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [preview, failed]);
  if (failed) return null;
  return <div ref={ref} className="chat-html-preview" data-dynamic={preview?.needsScript || undefined}>
    {preview && !preview.needsScript && <iframe srcDoc={preview.srcDoc} title={name} aria-hidden="true" tabIndex={-1} sandbox="" referrerPolicy="no-referrer"
      style={{ transform: `scale(${width / HTML_THUMBNAIL_WIDTH})` }} />}
    <button type="button" aria-label={`Ver maqueta ${name}${preview?.needsScript ? " (requiere JavaScript)" : ""}`} onClick={open}>
      {!preview ? "Vista previa HTML" : preview.needsScript ? "Página interactiva · Requiere JavaScript" : null}
    </button>
  </div>;
}

const extension = (name: string): string => /\.([a-z0-9]{1,5})$/i.exec(name)?.[1]?.toUpperCase() ?? "";

/** Icono del archivo: su extensión sobre el color de su tipo. */
export function FileBadge({ name, dir }: { name: string; dir: boolean }) {
  const kind = dir ? "folder" : fileKind(name);
  const ext = extension(name);
  return <span className="chat-file-badge" data-kind={kind} aria-hidden="true">
    {dir ? <FolderIcon size={17} /> : ext && ext.length <= 4 ? ext : <FileIcon size={17} />}
  </span>;
}

/** Botones de la tarjeta: abrir, mostrar en la carpeta y guardar como. */
function FileActions({ path, name, dir, onError }: { path: string; name: string; dir: boolean; onError: (message: string | null) => void }) {
  const [saved, setSaved] = useState(false);
  const run = (action: () => Promise<void>): void => {
    onError(null);
    void action().catch(error => onError(formatError(error)));
  };
  return <span className="chat-file-actions">
    <button type="button" className="chat-file-btn tip" data-tip={dir ? "Abrir la carpeta" : "Abrir con la aplicación del sistema"}
      aria-label={`Abrir ${name}`} onClick={event => { event.stopPropagation(); run(() => openFile(path)); }}><ExternalIcon size={15} /></button>
    <button type="button" className="chat-file-btn tip" data-tip="Mostrar en la carpeta" aria-label={`Mostrar ${name} en la carpeta`}
      onClick={event => { event.stopPropagation(); run(() => revealFile(path)); }}><FolderIcon size={15} /></button>
    {!dir && <button type="button" className="chat-file-btn tip" data-tip={saved ? "Guardado" : "Guardar como…"} aria-label={`Guardar ${name} como`}
      onClick={event => {
        event.stopPropagation();
        run(async () => {
          const target = await save({ defaultPath: name, title: `Guardar ${name}` });
          if (!target) return;
          await saveFileCopy(path, target);
          setSaved(true);
          window.setTimeout(() => setSaved(false), 1600);
        });
      }}>{saved ? <CheckIcon size={15} /> : <DownloadIcon size={15} />}</button>}
  </span>;
}

/** Botones de una imagen creada con Trex: adjuntar, editar, reutilizar las instrucciones y copiar. */
function PhotoButtons({ actions, name, onError }: { actions: PhotoAction[]; name: string; onError: (message: string | null) => void }) {
  const [done, setDone] = useState("");
  return <span className="chat-file-actions">{actions.map(action => <button key={action.label} type="button" className="chat-file-btn tip" disabled={action.disabled}
    data-tip={done === action.label ? action.done : action.label} aria-label={`${action.label}: ${name}`}
    onClick={() => {
      onError(null);
      void action.run().then(() => {
        if (!action.done) return;
        setDone(action.label);
        window.setTimeout(() => setDone(""), 1600);
      }).catch(error => onError(formatError(error)));
    }}>{done === action.label ? <CheckIcon size={15} /> : action.icon(15)}</button>)}</span>;
}

function FileCard({ item, gallery }: { item: Attachment; gallery: Attachment[] }) {
  const { cwd, projectRoot = cwd, streaming } = useContext(SharedFilesContext);
  const homePath = useHome();
  const info = useFileInfo(item.path);
  const viewer = useImageViewer();
  const files = useFileViewer();
  const [error, setError] = useState<string | null>(null);
  const name = item.label || baseName(item.path);
  const dir = !!info?.isDir;
  const isImage = !dir && fileKind(item.path) === "image";
  const kind = previewKind(item.path);
  const readable = !dir && !!files && kind !== null;
  const htmlPreview = readable && kind === "html" && !!info?.exists && !streaming && canPreviewProjectFile(item.path, projectRoot);
  const image = useImage(item.path, isImage && !!info?.exists);
  const missing = info !== null && !info.exists;
  const pending = info === null || (missing && streaming);
  const photo = useLibraryPhoto(item.path, name, !!image.src);

  const show = (): void => {
    if (!info?.exists) return;
    if (isImage && image.src) {
      // Las imágenes del mismo grupo se recorren con las flechas del visor.
      const images = gallery.filter(entry => fileKind(entry.path) === "image");
      const items: ViewerImage[] = images.map(entry => ({ src: entry.path === item.path ? image.src! : "", name: entry.label || baseName(entry.path), path: entry.path }));
      void Promise.all(items.map((entry, index) => entry.src ? entry.src : loadImage(images[index].path).catch(() => "")))
        .then(sources => {
          const ready = items.map((entry, index) => ({ ...entry, src: sources[index] })).filter(entry => entry.src);
          viewer.open(ready, Math.max(0, ready.findIndex(entry => entry.path === item.path)));
        });
      return;
    }
    setError(null);
    if (readable && files) files.open({ path: item.path, name, cwd: projectRoot });
    else void openFile(item.path).catch(reason => setError(formatError(reason)));
  };

  const details = missing && !pending ? "No se encuentra el archivo"
    : [dir ? "Carpeta" : fileKindLabel(item.path), info && !dir && info.exists ? formatBytes(info.size) : "",
      folderLabel(item.path, cwd, homePath)].filter(Boolean).join(" · ");

  return <div className={`chat-file${isImage ? " image" : ""}${missing && !pending ? " missing" : ""}${pending ? " pending" : ""}`}
    title={item.path}>
    {htmlPreview && <HtmlThumbnail key={JSON.stringify([item.path, projectRoot])} path={item.path} project={projectRoot} name={name} open={show} />}
    {isImage && !missing && <button type="button" className="chat-file-preview" aria-label={`Ver ${name}`} onClick={show} disabled={!image.src}>
      {image.src ? <img src={image.src} alt={name} /> : <span className="chat-file-preview-empty">{image.failed ? "Sin vista previa" : ""}</span>}
    </button>}
    <div className={`chat-file-row${photo.length ? " photo" : ""}`}>
      <button type="button" className="chat-file-main" onClick={show} disabled={!info?.exists}
        aria-label={isImage || readable ? `Ver ${name}` : `Abrir ${name}`}>
        {!isImage && <FileBadge name={item.path} dir={dir} />}
        <span className="chat-file-text">
          <span className="chat-file-name">{name}</span>
          <span className="chat-file-detail">{error ?? details}</span>
        </span>
      </button>
      {info?.exists && !!photo.length && <PhotoButtons actions={photo} name={name} onError={setError} />}
      {info?.exists && <FileActions path={item.path} name={baseName(item.path)} dir={dir} onError={setError} />}
    </div>
  </div>;
}

/** Adjuntos de una respuesta: una tarjeta por archivo. */
export function FileCards({ items }: { items: Attachment[] }) {
  return <div className="chat-files">{items.map(item => <FileCard key={item.path} item={item} gallery={items} />)}</div>;
}

/** Enlace a un archivo dentro de una frase: se abre (o se ve, si es una imagen) al pulsarlo. */
export function FileLink({ path, children }: { path: string; children: ReactNode }) {
  const viewer = useImageViewer();
  const files = useFileViewer();
  const { cwd, projectRoot = cwd } = useContext(SharedFilesContext);
  const [failed, setFailed] = useState(false);
  const open = (): void => {
    setFailed(false);
    if (fileKind(path) === "image") {
      void loadImage(path).then(src => viewer.open([{ src, name: baseName(path), path }]))
        .catch(() => openFile(path).catch(() => setFailed(true)));
    } else if (files && previewKind(path)) {
      // Una carpeta o un archivo que ya no está no tienen vista previa: se intenta con el sistema.
      void fileInfo(path).then(info => {
        if (info?.exists && !info.isDir) files.open({ path, name: baseName(path), cwd: projectRoot });
        else return openFile(path);
      }).catch(() => setFailed(true));
    } else void openFile(path).catch(() => setFailed(true));
  };
  return <a href={path} className={`chat-file-link${failed ? " failed" : ""}`} title={failed ? `No se pudo abrir ${path}` : path}
    onClick={event => { event.preventDefault(); open(); }}>
    <FileIcon size={13} />{children}
  </a>;
}
