import { useId, useLayoutEffect, useRef, useState } from "react";
import { refreshAccounts, type UsageReading } from "../accountUsageStore";
import { extraLabel, PACE_LABELS, usageWindowState, type PlanWindow } from "../planUsage";
import type { TimeFormat } from "../timeFormat";
import type { LauncherProfile } from "../types";
import { agoLabel, hueStyle, QuietAccounts, resetShort, useAccountReadings } from "./AccountUsage";
import AgentIcon from "./AgentIcon";
import { AlertIcon, ArrowUpIcon, BoltIcon, ChevronIcon, InfoIcon, RefreshIcon } from "./Icons";
import "./AccountSummary.css";

function shortLabel(window: PlanWindow): string {
  return window.label.replace(/sesión\s*\(5 h\)/i, "Sesión de 5 h");
}

function AccountRow({ profile, reading, window, now, timeFormat, onOpen }: {
  profile: LauncherProfile; reading: UsageReading; window?: PlanWindow; now: number; timeFormat: TimeFormat; onOpen: () => void;
}) {
  const { usage, error, loading, at } = reading;
  const state = window && usageWindowState(window, now);
  const reset = window && resetShort(window.resetsAt, now, timeFormat);
  const alert = state && state.severity !== "normal";
  const fast = state?.pace?.tone === "fast";
  const pending = loading ? "Actualizando…" : "Sin lectura";
  const period = window && state ? shortLabel(window) : extraLabel(usage?.extra ?? null) ?? (usage ? "Ver plan" : pending);
  const status = error ? (at ? "Última lectura " + agoLabel(at, now) : "Sin conexión")
    : alert ? (state.percent >= 100 ? "Al límite" : `${100 - state.percent} % libre`) : reset;
  const description = [profile.name, usage?.plan, period, state && state.percent + " % usado",
    reset && "Reinicio " + reset, state?.pace?.tone && PACE_LABELS[state.pace.tone],
    error && "Error al actualizar"].filter(Boolean).join(" · ");

  return <button type="button" className="account-row" aria-label={description}
    data-account={profile.id} data-severity={state?.severity} onClick={onOpen}>
    <span className="account-orbit" aria-hidden="true">
      <svg viewBox="0 0 42 42" fill="none" stroke="currentColor" strokeWidth="2.6">
        <circle cx="21" cy="21" r="18.5" opacity=".19" />
        {state && state.percent > 0 && <circle cx="21" cy="21" r="18.5" pathLength={100} strokeLinecap="round"
          strokeDasharray={`${state.percent} 100`} transform="rotate(-90 21 21)" />}
      </svg>
      <AgentIcon kind={profile.provider} size={19} />
    </span>
    <span className="account-identity">
      <span className="account-name"><strong title={profile.name}>{profile.name}</strong>{usage?.plan && <small>{usage.plan}</small>}
        {fast && !error && !alert && <span className="account-fast"><ArrowUpIcon size={15} /></span>}
      </span>
      <span className="account-meta">{error ? status : <>{period}{status && <> · <span>{status}</span></>}</>}</span>
    </span>
    {(error || alert) && <span className="account-alert"><AlertIcon size={15} /></span>}
    {state && <span className="account-percent">{state.percent}<small>%</small></span>}
    <ChevronIcon size={13} />
  </button>;
}

function AccountDetail({ profile, reading, now, timeFormat }: {
  profile: LauncherProfile; reading: UsageReading; now: number; timeFormat: TimeFormat;
}) {
  const usage = reading.usage;
  const windows = usage?.windows ?? [];
  const extra = extraLabel(usage?.extra ?? null);
  return <>
    <div className="account-heading"><AgentIcon kind={profile.provider} size={21} />
      <strong>{profile.name}</strong><small>{usage?.plan}</small></div>
    {reading.error && <p className="account-error" role="status">{reading.error}</p>}
    {!usage && !reading.error && <p className="account-note">{reading.loading ? "Leyendo el uso…" : "Sin lectura todavía."}</p>}
    {windows.map(window => {
      const { percent, pace, severity } = usageWindowState(window, now);
      const reset = resetShort(window.resetsAt, now, timeFormat);
      const label = shortLabel(window);
      const note = pace ? `${pace.elapsed} % del periodo transcurrido` : "";
      return <div className="account-period" key={window.id} data-severity={severity}>
        <div className="account-metric"><span>{label}</span><strong>{severity !== "normal" && <AlertIcon size={14} />}{percent} %</strong></div>
        <div className="account-track" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100}
          aria-valuenow={percent} aria-valuetext={`${percent} % usado${note && " · " + note}`} data-tip={note || undefined}>
          <span style={{ width: percent + "%" }} />
          {pace && <i style={{ left: pace.elapsed + "%" }} />}
        </div>
        <div className="account-timing">
          {reset && <span><RefreshIcon size={13} />Reinicio {reset}</span>}
          {percent >= 100 ? <b>Límite alcanzado</b> : pace?.tone && <b data-pace={pace.tone}>
            {pace.tone === "fast" && <span className="account-fast"><ArrowUpIcon size={13} /></span>}
            {PACE_LABELS[pace.tone]}</b>}
        </div>
        {windows.length === 1 && pace && <p className="account-note">{note}</p>}
      </div>;
    })}
    {windows.length > 1 && windows.some(window => usageWindowState(window, now).pace) &&
      <p className="account-note account-key">La marca indica el tiempo transcurrido.</p>}
    {extra && <p className="account-credit">{extra}</p>}
    {usage && usage.resetCredits > 0 && <p className="account-credit"><BoltIcon size={15} />
      {usage.resetCredits} {usage.resetCredits === 1 ? "reinicio gratis" : "reinicios gratis"}</p>}
  </>;
}

/** Resumen lateral. El detalle sustituye a la lista sin abrir otro menú ni releer la cuenta. */
export default function AccountSummary({ profiles, id }: { profiles: LauncherProfile[]; id: string }) {
  const { now, timeFormat, readings, hues, peaks, limited, quiet, loading } = useAccountReadings(profiles);
  const [selectedId, setSelected] = useState<string | null>(null);
  const [help, setHelp] = useState(false);
  const selected = limited.find(profile => profile.id === selectedId);
  const root = useRef<HTMLDivElement>(null);
  const back = useRef<HTMLButtonElement>(null);
  const previous = useRef<string | null>(null);
  const helpId = useId();
  const activeId = selected?.id ?? null;
  // Al regresar, recuperar la fila incluso si cambió el orden de los perfiles.
  useLayoutEffect(() => {
    const last = previous.current;
    previous.current = activeId;
    if (activeId) back.current?.focus();
    else if (last) {
      const rows = root.current?.querySelectorAll<HTMLButtonElement>("[data-account]");
      (rows && (Array.from(rows).find(row => row.dataset.account === last) ?? rows[0]))?.focus();
      setSelected(null);
    }
  }, [activeId]);
  useLayoutEffect(() => {
    if (help) document.getElementById(helpId)?.scrollIntoView({ block: "nearest" });
  }, [help, helpId]);

  const shown = selected ? [selected] : limited;
  const entries = shown.map(profile => readings.get(profile.id)!);
  const oldest = entries.length ? Math.min(...entries.map(entry => entry.at ?? 0)) : 0;
  const failed = entries.some(entry => entry.error);
  const status = loading ? "Actualizando…" : failed ? "Error al actualizar"
    : oldest ? "Actualizado " + agoLabel(oldest, now) : "Actualizar uso";
  const open = (account: string | null): void => { setHelp(false); setSelected(account); };
  return <div ref={root} id={id} className="account-summary" onKeyDown={event => {
    if (event.key !== "Escape" || !help && !selected) return;
    event.preventDefault();
    if (help) setHelp(false);
    else open(null);
  }}>
    {selected ? <section className="account-detail" style={hueStyle(hues.get(selected.id))}>
      <button ref={back} type="button" className="account-return" data-tip="Volver al resumen · Esc" onClick={() => open(null)}>
        <ChevronIcon size={13} direction="left" />Todas las cuentas</button>
      <AccountDetail profile={selected} reading={readings.get(selected.id)!} now={now} timeFormat={timeFormat} />
    </section> : <div className="account-list">
      {limited.map(profile => <div key={profile.id} style={hueStyle(hues.get(profile.id))}>
        <AccountRow profile={profile} reading={readings.get(profile.id)!} now={now} timeFormat={timeFormat}
          window={peaks.find(peak => peak.profile.id === profile.id)?.window} onOpen={() => open(profile.id)} />
      </div>)}
      {!limited.length && <QuietAccounts profiles={quiet} hues={hues} />}
      {!profiles.length && <p className="account-note">Añade un perfil en Ajustes para ver su uso.</p>}
    </div>}
    {profiles.length > 0 && <div className="account-footer">
      {profiles.some(profile => profile.provider !== "trex") ?
        <button type="button" className="account-update" aria-label="Actualizar uso" aria-busy={loading} aria-disabled={loading}
          data-stale={failed || !!oldest && now - oldest > 15 * 60_000 || undefined} data-tip="Actualizar uso · No consume tokens"
          onClick={() => { if (!loading) void refreshAccounts(selected ? [selected] : profiles); }}>
          <RefreshIcon size={15} /><span role="status">{status}</span>
        </button> : <span>Uso en cada chat</span>}
      <button type="button" className="account-info" aria-label="Cómo leer el uso" data-tip="Cómo leer el uso"
        aria-expanded={help} aria-controls={help ? helpId : undefined} onClick={() => setHelp(!help)}><InfoIcon /></button>
    </div>}
    {help && <div id={helpId} className="account-help">
      <p>{selected ? "La marca de tiempo permite comparar cuánto ha pasado del periodo con el porcentaje consumido."
        : "Cada anillo indica el límite más usado de esa cuenta y la fecha de reinicio aparece debajo del nombre. La flecha indica un ritmo de consumo alto."}
        {" "}Actualizar no consume tokens.</p>
      {!selected && !!limited.length && <QuietAccounts profiles={quiet} hues={hues} />}
    </div>}
  </div>;
}
