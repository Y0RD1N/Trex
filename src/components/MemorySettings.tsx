import { useEffect, useState } from "react";
import { formatError } from "../api";
import { memoryEnabled, memorySetEnabled } from "../memory";

export default function MemorySettings() {
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    void memoryEnabled().then(value => { if (current) setEnabled(value); })
      .catch(reason => { if (current) setError(formatError(reason)); });
    return () => { current = false; };
  }, []);

  const change = async (value: boolean): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      await memorySetEnabled(value);
      setEnabled(value);
    } catch (reason) {
      setError(formatError(reason));
    } finally {
      setBusy(false);
    }
  };

  return <div className="settings-toggles">
    <label className="settings-toggle">
      <span className="setting-field-info">
        <span>Memoria global y por proyecto</span>
        <small>Permite que los agentes guarden y consulten recuerdos. Los archivos se conservan al desactivarla.</small>
      </span>
      <input type="checkbox" className="settings-switch" role="switch" aria-label="Memoria global y por proyecto"
        checked={enabled === true} disabled={busy || enabled === null}
        onChange={event => void change(event.currentTarget.checked)} />
    </label>
    {error && <p className="settings-note" role="alert">{error}</p>}
  </div>;
}
