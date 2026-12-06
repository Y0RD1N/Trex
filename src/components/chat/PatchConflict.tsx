import { conflictPreview, type EditConflict } from "../../editConflict";
import "./PatchConflict.css";

export default function PatchConflict({ files, onResolve }: { files: EditConflict[]; onResolve?: () => void }) {
  return <section className="chat-patch-conflict" aria-label="Parche pendiente">
    <header><strong>Parche pendiente</strong><span>{files.length === 1 ? "1 archivo en conflicto" : `${files.length} archivos en conflicto`}</span></header>
    <p>El archivo conserva su versión actual.</p>
    {files.map(file => <details key={file.path}>
      <summary>{file.path}</summary>
      <pre tabIndex={0}>{conflictPreview(file.preview)}</pre>
      {file.truncated && <small>Vista previa abreviada.</small>}
    </details>)}
    {onResolve && <button type="button" className="btn btn-small" onClick={onResolve}>Preparar resolución</button>}
  </section>;
}
