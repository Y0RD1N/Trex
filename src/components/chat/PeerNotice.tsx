/** Los avisos en directo y las notas recuperadas de un turno comparten la misma vista. */
import { memo, useId, useMemo, useRef, useState, useLayoutEffect } from "react";
import { fileGroups, peerSections, type FileNotice, type PeerFiles } from "../../noticeGroups";
import { ChevronIcon, CopyIcon, FileIcon, FolderIcon, ShieldAlertIcon, SessionsIcon } from "../Icons";
import { formatClock, formatDateTime } from "../../timeFormat";
import { useTimeFormat } from "../../hooks/useTimeFormat";
import "./PeerNotice.css";

function SessionName({ label }: { label: string }) {
  const cut = label.indexOf(" · ");
  return <span className="peer-signature" title={label}>
    <strong>{cut < 0 ? label : label.slice(0, cut)}</strong>
    {cut >= 0 && <><span aria-hidden="true">/</span><span>{label.slice(cut + 3)}</span></>}
  </span>;
}

/** Mantiene el texto original seleccionable y mide el corte real al cambiar de ancho. */
function MessageBody({ text }: { text: string }) {
  const id = useId();
  const ref = useRef<HTMLParagraphElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [long, setLong] = useState(false);
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node || expanded) return;
    const measure = () => {
      if (node.clientWidth) setLong(node.scrollHeight > node.clientHeight + 1);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [expanded, text]);
  return <div className="peer-letter-body">
    <p id={id} ref={ref} className={expanded ? "" : "is-folded"}>{text}</p>
    {long && <button type="button" className="peer-read" aria-expanded={expanded} aria-controls={id}
      onClick={() => setExpanded(value => !value)}>
      {expanded ? "Contraer mensaje" : "Leer mensaje completo"}<ChevronIcon direction={expanded ? "up" : "down"} size={12} />
    </button>}
  </div>;
}

function FileRow({ file, directory = "" }: { file: FileNotice; directory?: string }) {
  const path = file.path.slice(directory.length);
  const split = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1;
  const claimed = file.notes.some(note => note.view.claimed);
  return <details className="peer-file-row">
    <summary title={file.path}>
      {claimed ? <ShieldAlertIcon size={14} /> : <FileIcon size={14} />}
      <code><span>{path.slice(0, split)}</span><wbr />{path.slice(split)}</code>
      <small>{claimed ? "Reserva" : file.notes.length > 1 ? `${file.notes.length} avisos` : file.notes[0].view.age}</small>
      <ChevronIcon size={11} />
    </summary>
    {file.notes.map(({ raw }, index) => <p key={index}>{raw}</p>)}
  </details>;
}

function FileBatch({ peer, several }: { peer: PeerFiles; several: boolean }) {
  const groups = fileGroups(peer);
  const count = peer.files.size;
  const split = Math.ceil(groups.length / 2);
  const reserved = peer.reserved;
  const heading = reserved === count
    ? (count === 1 ? "1 archivo reservado recibió cambios" : `${count} archivos reservados recibieron cambios`)
    : reserved ? `${count} archivos con cambios entre sesiones`
    : (count === 1 ? "1 archivo editado por dos sesiones" : `${count} archivos editados por dos sesiones`);
  return <details className="peer-batch">
    <summary>
      {reserved ? <ShieldAlertIcon size={17} /> : <CopyIcon size={17} />}
      <span className="peer-batch-title">
        <strong aria-live="polite" aria-atomic="true">{heading}</strong>
        {reserved > 0 && reserved < count && <span>{reserved} con reserva</span>}
        {several && <span className="peer-source" title={peer.label}>{peer.label}</span>}
      </span>
      <span className="peer-batch-toggle"><span>{count > 1 ? "Ver archivos" : "Ver archivo"}</span><span>Ocultar</span></span>
      <ChevronIcon direction="down" size={14} />
    </summary>
    <div className="peer-files">
      <SessionName label={peer.label} />
      <p>{reserved ? "Coordina las ediciones antes de continuar. Abre un archivo para consultar la reserva." :
        "Revisa los cambios antes de editar. Abre un archivo para leer el aviso original."}</p>
      <div className="peer-folders">
        {[groups.slice(0, split), groups.slice(split)].map((column, index) => column.length > 0 && <div key={index}>
          {column.map(({ directory, files }) => directory
            ? <details key={directory} className="peer-folder">
              <summary><FolderIcon size={14} /><code>{directory}</code><small>{files.length} archivos</small><ChevronIcon size={11} /></summary>
              {files.map(file => <FileRow key={file.path} file={file} directory={directory} />)}
            </details>
            : <FileRow key={files[0].path} file={files[0]} />)}
        </div>)}
      </div>
    </div>
  </details>;
}

export const PeerMessage = memo(function PeerMessage({ notes, at, animate = false }: { notes: string[]; at?: number; animate?: boolean }) {
  const timeFormat = useTimeFormat();
  const { messages, peers, other } = useMemo(() => peerSections(notes), [notes]);
  return <div className={`peer-exchange${animate ? " chat-enter" : ""}`} role="group" aria-label="Otras sesiones del proyecto">
    {messages.map(({ from, age, text }, index) => <article className="peer-letter" key={`${from}:${index}`}>
      <header>
        <SessionsIcon size={17} /><SessionName label={from} />
        {at !== undefined && Number.isFinite(at) ? <time title={formatDateTime(at, timeFormat)}
          dateTime={new Date(at).toISOString()}>{formatClock(at, timeFormat)}</time> : <small>{age}</small>}
      </header>
      <MessageBody text={text} />
    </article>)}
    {peers.map(peer => <FileBatch key={peer.label} peer={peer} several={peers.length > 1} />)}
    {other.map((text, index) => <div className="peer-letter" key={index}><MessageBody text={text} /></div>)}
  </div>;
}, (before, after) => before.at === after.at && before.animate === after.animate &&
  before.notes.length === after.notes.length && before.notes.every((note, index) => note === after.notes[index]));
