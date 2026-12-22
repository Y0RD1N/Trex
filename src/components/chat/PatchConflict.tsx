import { conflictPreview, type EditConflict } from "../../editConflict";
import { BranchIcon, ChevronIcon } from "../Icons";
import "./PatchConflict.css";

export default function PatchConflict({ files, onResolve }: { files: EditConflict[]; onResolve?: () => void }) {
  return <section className="chat-patch-conflict" aria-label="Parche pendiente">
    <details className="patch-details">
      <summary><BranchIcon size={16} />
        <span>Parche pendiente · {files.length === 1 ? "1 conflicto" : `${files.length} conflictos`}</span>
        <ChevronIcon size={13} />
      </summary>
      <p>{files.length === 1 ? "El archivo conserva su versión actual." : "Los archivos conservan su versión actual."}</p>
      {files.map(file => <details key={file.path} className="patch-file">
        <summary>{file.path}</summary>
        <pre tabIndex={0}>{conflictPreview(file.preview)}</pre>
        {file.truncated && <small>Vista previa abreviada.</small>}
      </details>)}
    </details>
    {onResolve && <button type="button" className="btn btn-small" onClick={onResolve}>Preparar resolución</button>}
  </section>;
}
