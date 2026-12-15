import { memo, useId, useImperativeHandle, useRef, useState, type ComponentProps, type MouseEventHandler, type ReactNode, type Ref } from "react";
import { flushSync } from "react-dom";
import { contextPercent, contextTokensLabel, formatTokens, type ContextUsage } from "../../chatState";
import type { FloatingAnchor } from "../../hooks/useFloatingPosition";
import { headlineWindow, type PlanUsage, type UsageSeverity } from "../../planUsage";
import DropdownMenu from "../DropdownMenu";
import BranchMenu from "./BranchMenu";
import { BranchIcon, ChevronIcon, HistoryIcon, ProfilesIcon, RefreshIcon } from "../Icons";
import { useTimeFormat } from "../../hooks/useTimeFormat";
import { resetShort } from "../AccountUsage";
import { composerAnchor, ComposerLink, ComposerMenuHeader } from "./ComposerMenu";
import { cacheHitRate, cacheHitRateLabel, cacheReadTokens, costKind, newTokenParts, newTokens, type ApiUsage } from "../../tokenUsage";
import { ContextDetails } from "./ContextMeter";
import { PlanWindows } from "./PlanMeter";
import "./UsageMenu.css";
import "./TokenUsage.css";
import { formatNumber } from "../../intl";

type Props = {
  openRef: Ref<() => void>;
  git?: ComponentProps<typeof BranchMenu>;
  usage: ContextUsage | null;
  plan: PlanUsage | null;
  costUsd?: number | null;
  apiUsage?: ApiUsage | null;
  showUnavailable?: boolean;
  controls?: { loading: boolean; error: string | null; refresh: () => Promise<void> };
  product: string;
  busy: boolean;
  onCompact: () => void;
  canCompact?: boolean;
  /** Umbral de resumen automático elegido en Ajustes con el que arrancó la sesión. */
  autoCompactAt?: number | null;
  onOpenAll: () => void;
};

const TICK_COUNT = 30;
const severityRank: Record<UsageSeverity, number> = { normal: 0, warning: 1, critical: 2 };
const percentLabel = (percent: number): string => percent > 0 && percent < 1 ? "<1 %" : `${Math.round(percent)} %`;

const titles = { context: "Contexto", plan: "Uso del plan", tokens: "Tokens del chat" };
type Detail = keyof typeof titles;

function UsageDial({ label, percent, severity, caption, onClick }: {
  label: string; percent: number | null; severity: "context" | UsageSeverity; caption: ReactNode; onClick: MouseEventHandler<HTMLButtonElement>;
}) {
  const steps = 48;
  const filled = percent && percent > 0 ? Math.max(1, Math.round(steps * percent / 100)) : 0;
  return <button type="button" className="usage-dial" data-severity={severity} onClick={onClick}>
    <span className="usage-dial-face">
      <svg width="84" height="84" viewBox="0 0 84 84" fill="none" stroke="currentColor" strokeLinecap="round" strokeWidth="2.35" aria-hidden="true">
        {Array.from({ length: steps }, (_, i) => <path key={i} d="M42 2.8v6.4"
          transform={`rotate(${360 * i / steps} 42 42)`} className={i < filled ? undefined : "empty"} />)}
      </svg>
      <strong>{percent === null ? "—" : <>{percent > 0 && percent < 1 ? "<1" : Math.round(percent)}<span> %</span></>}</strong>
    </span>
    <b>{label}</b><small>{caption}</small>
  </button>;
}

/** Un único acceso al contexto de la conversación y a los límites de la cuenta. */
function UsageMenu({ openRef, git, usage, plan, apiUsage, costUsd, product, busy, controls, showUnavailable, onCompact, canCompact, autoCompactAt, onOpenAll }: Props) {
  const id = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const [anchor, setAnchor] = useState<FloatingAnchor | null>(null);
  const [detail, setDetail] = useState<Detail | null>(null);
  const timeFormat = useTimeFormat();
  const previous = useRef<HTMLButtonElement | null>(null);
  const show = (next: Detail): MouseEventHandler<HTMLButtonElement> => event => {
    previous.current = event.currentTarget;
    flushSync(() => setDetail(next));
    document.getElementById(id)?.querySelector<HTMLButtonElement>(".composer-menu-heading button")?.focus();
  };
  const back = (): void => {
    flushSync(() => setDetail(null));
    previous.current?.focus({ preventScroll: true });
  };
  const branchRef = useRef<() => void>(null);
  const open = (): void => { if (triggerRef.current) setAnchor(composerAnchor(triggerRef.current)); };
  useImperativeHandle(openRef, () => open);
  const percent = contextPercent(usage);
  const contextSeverity = percent === null ? 0 : percent >= 90 ? 2 : percent >= 70 ? 1 : 0;
  // Una ventana secundaria puede alcanzar el límite después de elegirse la principal.
  const headline = headlineWindow(plan);
  const limiting = plan?.windows.reduce((best, window) => !best
    || severityRank[window.severity] > severityRank[best.severity]
    || severityRank[window.severity] === severityRank[best.severity] && window.percent > best.percent
    ? window : best, headline) ?? null;
  const planSeverity = limiting ? severityRank[limiting.severity] : 0;
  // El anillo mide el contexto. El color avisa también si se agota una cuota del plan.
  const severity = Math.max(contextSeverity, planSeverity);
  const level = severity >= 2 ? " critical" : severity >= 1 ? " high" : "";
  const contextLevel = contextSeverity >= 2 ? " critical" : contextSeverity >= 1 ? " high" : "";
  const contextSummary = usage
    ? `Contexto: ${percent === null ? "porcentaje no disponible" : percentLabel(percent)} · ${contextTokensLabel(usage)}`
    : "Contexto: no disponible";
  const planSummary = plan?.windows.length
    ? `Uso del plan: ${plan.windows.map(window => `${window.label}: ${percentLabel(window.percent)}`).join(" · ")}`
    : "Uso del plan: porcentajes no disponibles";
  const reportedCost = apiUsage?.costUsd ?? costUsd;
  const money = (value: number): string => formatNumber(value, { style: "currency", currency: "USD", maximumFractionDigits: 6 });
  const cost = typeof reportedCost === "number" && Number.isFinite(reportedCost) && reportedCost >= 0 ? reportedCost > 0 && reportedCost < .000001 ? `< ${money(.000001)}` : money(reportedCost) : null;
  const costPartial = apiUsage?.costUsd !== null && apiUsage?.costUsd !== undefined && apiUsage.costPartial;
  // Lo nuevo de este chat; las lecturas de caché son reutilización barata del mismo contexto.
  const chatTokens = newTokens(apiUsage);
  const cachedTokens = cacheReadTokens(apiUsage);
  const hitRate = cacheHitRateLabel(cacheHitRate(apiUsage));
  const cacheNote = cachedTokens > 0 ? ` (+ ${formatNumber(cachedTokens)} leídos de caché${hitRate ? ` · ${hitRate} de aciertos` : ""})` : "";
  // Casi todo lo «nuevo» del primer turno es escribir en caché el prompt fijo del agente.
  const parts = newTokenParts(apiUsage);
  const partsNote = parts && parts.cacheWrite > 0
    ? `\n  entrada ${formatNumber(parts.input)} · escritura de caché ${formatNumber(parts.cacheWrite)} · salida ${formatNumber(parts.output)}` : "";
  const summary = `${contextSummary}${plan ? `\n${planSummary}` : ""}${chatTokens ? `\nTokens nuevos de este chat: ${formatNumber(chatTokens)}${cacheNote}${partsNote}` : ""}${cost ? `\n${costKind(apiUsage)}: ${cost}` : ""}`;
  const details = git ? `${summary}\nRama de Git: ${git.branch}` : summary;
  const ringPercent = percent ?? limiting?.percent ?? 0;
  const ticks = ringPercent > 0 ? Math.max(1, Math.round(ringPercent * TICK_COUNT / 100)) : 0;
  const close = (): void => { setAnchor(null); setDetail(null); };
  const closeAndFocus = (): void => {
    triggerRef.current?.focus({ preventScroll: true });
    close();
  };
  const runAction = (action: () => void): void => {
    triggerRef.current?.focus({ preventScroll: true });
    // El diálogo siguiente debe recordar el botón persistente para devolverle el foco.
    flushSync(close);
    action();
  };

  const supportsCompact = canCompact ?? (product === "Claude Code" || product === "Codex");
  const reset = limiting ? resetShort(limiting.resetsAt, Date.now(), timeFormat) : null;
  const account = plan?.plan ? `${product} · ${plan.plan}` : product;
  const contextCaption = !usage || usage.measured === false ? "Sin medición"
    : usage.window ? `${formatTokens(usage.used)} / ${formatTokens(usage.window)}` : contextTokensLabel(usage);
  const tokenLabel = chatTokens !== null ? `${formatTokens(chatTokens)} nuevos` : "Sin datos";
  const costLabel = cost ? `${cost}${costPartial ? " (parcial)" : ""}` : null;

  return <>
    <button ref={triggerRef} type="button" className={`chat-icon-btn chat-usage-trigger${level}`}
      aria-haspopup="dialog" aria-expanded={!!anchor} aria-controls={anchor ? id : undefined}
      aria-label={`Uso y contexto: ${details}`}
      data-tip={anchor ? undefined : [contextSummary, plan && planSummary].filter(Boolean).join("\n")}
      onClick={() => anchor ? closeAndFocus() : open()}
      onKeyDown={event => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          open();
        }
      }}>
      <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeLinecap="round" strokeWidth="1.26" aria-hidden="true">
        {Array.from({ length: TICK_COUNT }, (_, i) => <path key={i} d="M12 2.2v2.15" transform={`rotate(${i * 360 / TICK_COUNT} 12 12)`}
          className={i < ticks ? undefined : "empty"} />)}
      </svg>
    </button>
    <DropdownMenu id={id} anchor={anchor} triggerRef={triggerRef} role="dialog" label="Uso y contexto"
      className="chat-glass-menu composer-menu chat-usage-menu" onBack={detail ? back : undefined} onClose={close}>
      <ComposerMenuHeader focusClose title={detail ? titles[detail] : "Uso y contexto"} onClose={closeAndFocus} onBack={detail ? back : undefined}>
        {!detail && git && <button type="button" className="chat-usage-branch" aria-haspopup="dialog"
          aria-label={`Rama de Git: ${git.branch}. Ver ramas`} title={git.branch} onClick={() => runAction(() => branchRef.current?.())}>
          <BranchIcon size={14} /><span>{git.branch}</span><ChevronIcon size={11} direction="down" />
        </button>}
        {controls && <button type="button" className="icon-btn" aria-label="Actualizar uso" title="Actualizar uso"
          disabled={busy || controls.loading} aria-busy={controls.loading} onClick={() => void controls.refresh().catch(() => undefined)}>
          {controls.loading ? <span className="chat-spinner" /> : <RefreshIcon size={14} />}
        </button>}
      </ComposerMenuHeader>
      {controls?.error && <p className="chat-context-note error" role="status">No se pudo actualizar el uso: {controls.error} Se conserva la última lectura.</p>}
      <div hidden={!!detail}>
        <div className="usage-dials">
          {(usage || showUnavailable || !plan) && <UsageDial label="Contexto" percent={percent} caption={contextCaption} onClick={show("context")}
            severity={contextSeverity === 2 ? "critical" : contextSeverity === 1 ? "warning" : "context"} />}
          {plan && <UsageDial label={limiting?.label === "Semana" ? "Cuota semanal" : limiting?.label ?? "Plan"}
            percent={limiting?.percent ?? null} severity={limiting?.severity ?? "normal"} onClick={show("plan")}
            caption={reset ? <><HistoryIcon size={13} /><span className="sr-only">Reinicio </span>{reset}</> : plan.plan ?? product} />}
        </div>
        <hr className="composer-menu-divider" />
        {usage && supportsCompact && <button type="button" className="context-item" disabled={busy} onClick={() => runAction(onCompact)}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M4 4l6 6m-5 0h5V5m10 15-6-6m5 0h-5v5" />
          </svg>
          Resumir chat<small className="usage-command">/compact</small>
        </button>}
        {(apiUsage || showUnavailable || cost) && <ComposerLink label="Tokens del chat" value={costLabel ?? tokenLabel} onClick={show("tokens")}
          icon={<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" aria-hidden="true">
            <path d="M4 19h16M6 15v-4m6 4V5m6 10V8" />
          </svg>} />}
        <ComposerLink label="Cuentas" value={account} icon={<ProfilesIcon />} onClick={() => runAction(onOpenAll)} />
      </div>
      {detail === "context" && <div className={`chat-usage-section chat-context-menu${contextLevel}`}>
        {usage ? <ContextDetails usage={usage} product={product} busy={busy} canCompact={canCompact} autoCompactAt={autoCompactAt} inline onCompact={() => runAction(onCompact)} />
          : <p className="chat-context-note">El proveedor aún no ha informado del contexto.</p>}
      </div>}
      {detail === "plan" && <div className="chat-usage-section">
        <p className="chat-usage-plan-name">{account}</p>
        {!plan?.windows.length && <p className="chat-menu-empty">Sin datos de cuota.</p>}
        {plan && <PlanWindows usage={plan} now={Date.now()} />}
      </div>}
      {detail === "tokens" && <div className="chat-usage-section">
        {apiUsage ? <>
          <dl className="chat-api-usage">
            {([["Tokens nuevos", chatTokens], ["Entrada", apiUsage.inputTokens], ["Salida", apiUsage.outputTokens], ["Razonamiento", apiUsage.reasoningTokens],
              ["Lectura de caché", apiUsage.cachedReadTokens], ["Escritura de caché", apiUsage.cachedWriteTokens],
              ["Total procesado", apiUsage.totalTokens], ["Intentos de API", apiUsage.requests]] as const).filter(([, value]) => value !== null).map(([label, value]) =>
              <div key={label}><dt>{label}</dt><dd>{formatNumber(value!)}</dd></div>)}
            {hitRate && <div><dt>Aciertos de caché</dt><dd>{hitRate}</dd></div>}
          </dl>
          {apiUsage.partial && <p className="chat-context-note">Consumo parcial. Faltan contadores del proveedor.</p>}
          <details className="usage-explanation"><summary tabIndex={0}>Cómo se calcula</summary>
            <p>Los tokens nuevos incluyen la entrada sin caché, la salida y la escritura de caché. Las lecturas reutilizan contenido anterior.
              {hitRate && " Los aciertos indican qué parte de la entrada vino de caché en las solicitudes con datos."}</p>
          </details>
        </> : <p className="chat-context-note">Sin datos de tokens.</p>}
        {costLabel ? <p className="chat-usage-plan-name">{costKind(apiUsage)} · <strong>{costLabel}</strong></p>
          : showUnavailable && <p className="chat-context-note">El proveedor no informó del coste.</p>}
      </div>}
    </DropdownMenu>
    {git && <BranchMenu {...git} external={{ triggerRef, open: branchRef, onBack: open }} />}
  </>;
}

/** Memorizado: el chat se repinta con cada tanda de texto y este componente no depende de ella. */
export default memo(UsageMenu);
