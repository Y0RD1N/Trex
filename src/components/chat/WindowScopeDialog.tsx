import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { a11yWindows, formatError, saveA11yWindowScope, type A11yWindow } from "../../api";
import FeatureDialog from "../FeatureDialog";

export default function WindowScopeDialog({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  const [windows, setWindows] = useState<A11yWindow[] | null>(null);
  const [selected, setSelected] = useState<string[] | null>(null);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    let mounted = true;
    void a11yWindows(sessionId).then(result => {
      if (mounted) {
        setWindows(result.windows);
        setSelected(result.selected);
      }
    }, reason => { if (mounted) setError(formatError(reason)); });
    return () => { mounted = false; };
  }, [sessionId]);

  const save = async () => {
    setSaving(true);
    setError("");
    try {
      await saveA11yWindowScope(sessionId, selected);
      onClose();
    } catch (reason) {
      setError(formatError(reason));
      setSaving(false);
    }
  };
  return createPortal(<FeatureDialog title="Ventanas compartidas" onClose={() => { if (!saving) onClose(); }}
    className="window-scope-dialog" footer={<>
      <button type="button" className="btn" disabled={saving} onClick={onClose}>Cancelar</button>
      <button type="button" className="btn btn-primary" disabled={!windows || saving} onClick={() => void save()}>Guardar</button>
    </>}>
    <p>El agente podrá leer y controlar estas ventanas en su próxima acción.</p>
    {error && <p role="alert">{error}</p>}
    {!windows && !error && <p role="status">Buscando ventanas abiertas…</p>}
    {windows && <fieldset disabled={saving}>
      <legend className="sr-only">Acceso por accesibilidad</legend>
      <label><input type="radio" checked={selected === null} onChange={() => setSelected(null)} /> Todas las ventanas</label>
      <label><input type="radio" checked={selected !== null} onChange={() => setSelected([])} /> Solo las seleccionadas</label>
      {selected !== null && <div className="window-scope-list">
        {selected.length > 0 && <button type="button" className="btn btn-small btn-ghost" onClick={() => setSelected([])}>Desmarcar todas</button>}
        {windows.length === 0 && <p>No hay ventanas disponibles.</p>}
        {windows.map(window => <label key={window.token}>
          <input type="checkbox" role="switch" checked={selected.includes(window.token)}
            onChange={event => setSelected(event.currentTarget.checked
              ? [...selected, window.token] : selected.filter(token => token !== window.token))} />
          <span>{window.title} <small>{window.app}</small></span>
        </label>)}
        {selected.some(token => !windows.some(window => window.token === token)) && <p>Algunas ventanas compartidas ya no están abiertas.</p>}
      </div>}
    </fieldset>}
  </FeatureDialog>, document.body);
}
