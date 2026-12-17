import { useEffect, useLayoutEffect, useState, useSyncExternalStore } from "react";
import { formatDuration } from "../../chatState";
import { controlStore, projectControls, type Controller } from "../../controlActivity";
import { StopIcon } from "../Icons";

const controls = controlStore();

/** El registro sigue al turno aunque la pestaña se oculte. Al salir desaparece también su botón. */
export function ControlRegistration({ row }: { row: Controller }) {
  const { sessionId, project, name, title, since, mode, action, waiting, stop, stopGroup } = row;
  useLayoutEffect(() => controls.register({ sessionId, project, name, title, since, mode, action, waiting, stop, stopGroup }),
    [sessionId, project, name, title, since, mode, action, waiting, stop, stopGroup]);
  return null;
}

/** Solo este texto se repinta cada segundo. */
export function WorkingTime({ since, live }: { since: number; live: boolean }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!live) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [since, live]);
  return <span className="chat-working-time">{formatDuration(now - since)}</span>;
}

function ControlIcon({ desktop }: { desktop: boolean }) {
  return <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7"
    strokeLinejoin="round" strokeLinecap="round" aria-hidden="true">
    {desktop ? <path d="m4 3 16 10-7 1.2-3 6.8Z M13.4 14.4 19 20" />
      : <><rect x="3" y="3" width="7" height="6" rx="1.5" /><rect x="14" y="14" width="7" height="6" rx="1.5" /><path d="M6.5 9v6a2 2 0 0 0 2 2H14" /></>}
  </svg>;
}

export function ControlActivity({ project, current }: { project: string; current: string }) {
  const all = useSyncExternalStore(controls.subscribe, controls.snapshot);
  const rows = projectControls(all, project, current);
  if (!rows.length) return null;
  return <div className="chat-control-activity" role="group" aria-label="Control de escritorio y accesibilidad">
    {rows.map(row => {
      const desktop = row.mode === "desktop";
      const mode = desktop ? "Escritorio" : "Accesibilidad";
      const sameName = rows.some(other => other !== row && other.name === row.name);
      const name = (sameName || row.stopGroup) && row.title ? `${row.name} · ${row.title}` : row.name;
      const stopLabel = row.stopGroup ? `${row.stopGroup} · ${name}` : `Detener a ${name} · ${mode}`;
      return <div key={row.sessionId} className={`chat-control is-${row.mode}${row.waiting ? " is-waiting" : ""}`}>
        {row.waiting ? <svg width="12" height="12" viewBox="0 0 12 12" aria-label="En espera"><path d="M4 2v8m4-8v8" stroke="currentColor" strokeWidth="2" /></svg>
          : <span className="activity-mark" aria-hidden="true" />}
        <strong title={name}>{name}</strong>
        <span className="chat-control-mode" title={mode}><ControlIcon desktop={desktop} />{mode}</span>
        <span className="chat-control-action" role="status" title={row.action}>{row.action}</span>
        {row.since !== null && <WorkingTime since={row.since} live />}
        <button type="button" className="chat-working-stop" onClick={row.stop} aria-label={stopLabel}
          title={stopLabel + (row.sessionId === current ? " (Esc)" : "")}>
          <StopIcon size={15} /><span className={row.stopGroup ? "stop-group" : undefined}>{row.stopGroup ?? "Detener"}</span>
        </button>
      </div>;
    })}
  </div>;
}
