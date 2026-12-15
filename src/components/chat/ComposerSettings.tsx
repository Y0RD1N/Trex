import { memo, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import DropdownMenu from "../DropdownMenu";
import { BoltIcon, CheckIcon, GaugeIcon, MapIcon, PencilIcon, PlusIcon, ShieldAlertIcon, ShieldIcon } from "../Icons";
import { composerAnchor, ComposerLink, ComposerMenuHeader } from "./ComposerMenu";
import type { SelectOption } from "../Select";
import { EFFORT_LEVELS, type ModelInfo } from "../../chatState";
import type { FloatingAnchor } from "../../hooks/useFloatingPosition";
import "./ComposerSettings.css";

type Props = {
  mode: string;
  modes: SelectOption[];
  onMode: (value: string) => void;
  levels: string[];
  effort: string | null;
  onEffort: (value: string) => void;
  speed: ModelInfo["fast"] | null;
  fast: boolean;
  onFast: (value: boolean) => void;
  openSignal?: { mode: number; effort: number };
};

type Section = "mode" | "effort";
const fullAccess = (mode: string): boolean => mode === "full" || mode === "bypassPermissions";

/** Riesgo de un modo de permisos: lectura, con aprobación, edición o acceso total. */
export type PermissionRisk = "read" | "ask" | "edit" | "full";
export function permissionRisk(mode: string): PermissionRisk {
  if (fullAccess(mode) || mode === "dontAsk") return "full";
  if (mode === "acceptEdits" || mode === "auto") return "edit";
  if (mode === "plan" || mode === "read-only") return "read";
  return "ask";
}
const RISK_LABELS: Record<PermissionRisk, string> = { read: "Lectura", ask: "Con aprobación", edit: "Edición", full: "Acceso total" };
function PermissionBadge({ mode }: { mode: string }) {
  const risk = permissionRisk(mode);
  const Icon = risk === "full" ? ShieldAlertIcon : mode === "plan" ? MapIcon : risk === "edit" ? PencilIcon : ShieldIcon;
  return <span className="permission-badge" data-risk={risk} aria-hidden="true"><Icon size={16} /></span>;
}

/** Acción secundaria del chat que vive en el menú «Más acciones». */
export type ComposerAction = { id: string; label: string; hint?: string; shortcut?: string; icon: ReactNode; disabled?: boolean; run: () => void };

/** Menú «+» de la caja de mensaje: acciones secundarias con su motivo cuando no están disponibles. */
export function ComposerMoreMenu({ actions }: { actions: ComposerAction[] }) {
  const id = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const [anchor, setAnchor] = useState<FloatingAnchor | null>(null);
  if (!actions.length) return null;
  return <>
    <button ref={triggerRef} type="button" className="chat-tray-chip chat-more-trigger tip" aria-label="Adjuntar y más acciones"
      data-tip={anchor ? undefined : "Adjuntar y más acciones"} aria-haspopup="menu" aria-expanded={!!anchor} aria-controls={anchor ? id : undefined}
      onClick={() => setAnchor(anchor ? null : composerAnchor(triggerRef.current!))}>
      <PlusIcon size={20} />
    </button>
    <DropdownMenu id={id} anchor={anchor} triggerRef={triggerRef} label="Más acciones" align="start"
      className="chat-glass-menu composer-menu chat-more-menu" onClose={() => setAnchor(null)}>
      {actions.map(action => <button key={action.id} type="button" role="menuitem" className="context-item chat-more-item"
        disabled={action.disabled} aria-describedby={action.hint ? `${id}-${action.id}` : undefined}
        onClick={() => { triggerRef.current?.focus({ preventScroll: true }); setAnchor(null); action.run(); }}>
        <span className="context-icon" aria-hidden="true">{action.icon}</span>
        <span className="chat-more-text"><span>{action.label}</span>
          {action.hint && <small id={`${id}-${action.id}`}>{action.hint}</small>}</span>
        {action.shortcut && <kbd aria-hidden="true">{action.shortcut}</kbd>}
      </button>)}
    </DropdownMenu>
  </>;
}

function ComposerSettings({ mode, modes, onMode, levels, effort, onEffort, speed, fast, onFast, openSignal }: Props) {
  const menuId = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const [anchor, setAnchor] = useState<FloatingAnchor | null>(null);
  const [section, setSection] = useState<Section>("mode");
  const [focusRequest, setFocusRequest] = useState(0);
  const signalsRef = useRef({ mode: 0, effort: 0 });
  const modeSignal = openSignal?.mode ?? 0;
  const effortSignal = openSignal?.effort ?? 0;
  const selectedMode = modes.find(option => option.value === mode);
  const modeLabel = selectedMode?.label ?? mode;
  const risk = permissionRisk(mode);
  const triggerText = fullAccess(mode) ? "Acceso total" : mode === "plan" ? "Planificar" : modeLabel;
  const knownLevels = levels.filter(level => EFFORT_LEVELS[level]);
  const modeTarget = modes.find(option => option.value === mode && !option.disabled) ?? modes.find(option => !option.disabled);
  const effortTarget = knownLevels.find(level => level === effort) ?? knownLevels[0];
  const focusEffort = section === "effort" && !!effortTarget;
  const focusSpeed = section === "effort" && !focusEffort && !!speed;
  const focusMode = !focusEffort && !focusSpeed;

  const close = (): void => {
    setAnchor(null);
    setFocusRequest(0);
  };
  const restoreAndClose = (): void => {
    triggerRef.current?.focus({ preventScroll: true });
    close();
  };
  const open = (target: Section): void => {
    if (!triggerRef.current) return;
    setSection(target);
    if (anchor) setFocusRequest(request => request + 1);
    else setAnchor(composerAnchor(triggerRef.current));
  };

  useEffect(() => {
    const previous = signalsRef.current;
    signalsRef.current = { mode: modeSignal, effort: effortSignal };
    if (effortSignal !== previous.effort && effortSignal) open("effort");
    else if (modeSignal !== previous.mode && modeSignal) open("mode");
  }, [modeSignal, effortSignal]);

  // DropdownMenu handles initial focus; an already open dialog needs a fresh
  // focus request for each slash command, even when it targets the same section.
  useLayoutEffect(() => {
    if (!anchor || !focusRequest) return;
    const target = document.getElementById(menuId)?.querySelector<HTMLElement>("[data-menu-autofocus]");
    target?.focus({ preventScroll: true });
    target?.scrollIntoView({ block: "nearest" });
  }, [anchor, focusRequest, menuId]);

  return <>
    <button ref={triggerRef} type="button"
      className="chat-tray-chip chat-composer-settings-trigger" data-risk={risk}
      data-tip={anchor ? undefined : `Permisos, esfuerzo y velocidad · ${modeLabel}`}
      aria-label={`Ajustes del agente: ${modeLabel} · ${RISK_LABELS[risk]}`} aria-haspopup="dialog" aria-expanded={!!anchor}
      aria-controls={anchor ? menuId : undefined}
      onClick={() => anchor ? close() : open("mode")}
      onKeyDown={event => {
        if (event.key === "ArrowUp" || event.key === "ArrowDown") {
          event.preventDefault();
          event.stopPropagation();
          open("mode");
        }
      }}>
      <span className="chat-tray-icon" aria-hidden="true">{risk === "full" ? <ShieldAlertIcon /> : <ShieldIcon size={17} />}</span>
      <span className="chat-tray-text">{triggerText}</span>
    </button>
    <DropdownMenu id={menuId} anchor={anchor} triggerRef={triggerRef} label="Ajustes del agente" role="dialog" align="start"
      className="chat-glass-menu composer-menu chat-composer-settings" onClose={close} onBack={focusEffort ? () => open("mode") : undefined}>
      <ComposerMenuHeader title={focusEffort ? "Esfuerzo" : "Ajustes del agente"} onClose={restoreAndClose}
        onBack={focusEffort ? () => open("mode") : undefined} focusClose={focusMode && !modeTarget} />
      {focusEffort ? knownLevels.map(level => {
        const selected = effort === level;
        return <button key={level} type="button" className="context-item" aria-pressed={selected} title={EFFORT_LEVELS[level].hint}
          data-menu-autofocus={level === effortTarget ? "" : undefined}
          onClick={() => { if (!selected) onEffort(level); }}>
          <span className="composer-setting-copy">{EFFORT_LEVELS[level].label}
            {selected && <small>{EFFORT_LEVELS[level].hint}</small>}
          </span>
          {selected && <CheckIcon size={15} />}
        </button>;
      }) : <>
        <section aria-labelledby={`${menuId}-permissions`}>
          <h3 id={`${menuId}-permissions`} className="composer-setting-label">Permisos</h3>
          {modes.map(option => {
            const selected = option.value === mode;
            const full = fullAccess(option.value);
            const hint = full ? "Edita y ejecuta sin pedir permiso." : option.description;
            return <button key={option.value} type="button" disabled={option.disabled} aria-pressed={selected}
              className="context-item" data-risk={permissionRisk(option.value)} title={option.description}
              data-menu-autofocus={focusMode && option === modeTarget ? "" : undefined}
              onClick={() => { if (!selected) onMode(option.value); }}>
              <PermissionBadge mode={option.value} />
              <span className="composer-setting-copy">{full ? "Acceso total" : option.label}
                {hint && <small className={selected || full || option.disabled ? undefined : "sr-only"}>{hint}</small>}
              </span>
              {selected && <CheckIcon size={15} />}
            </button>;
          })}
        </section>
        {(knownLevels.length > 0 || speed) && <hr className="composer-menu-divider" />}
        {knownLevels.length > 0 && <ComposerLink icon={<GaugeIcon />} label="Esfuerzo"
          value={effort && EFFORT_LEVELS[effort]?.label || "Predeterminado"} onClick={() => open("effort")} />}
        {speed && <button type="button" role="switch" aria-checked={fast} className="context-item chat-composer-settings-speed"
          data-menu-autofocus={focusSpeed ? "" : undefined} onClick={() => onFast(!fast)}
          aria-labelledby={`${menuId}-speed`} aria-describedby={`${menuId}-speed-hint`}>
          <BoltIcon size={16} />
          <span className="composer-setting-copy"><span id={`${menuId}-speed`}>Modo rápido</span>
            <small id={`${menuId}-speed-hint`}>{speed.hint}</small>
          </span>
          <span className="chat-composer-settings-switch" aria-hidden="true"><span /></span>
        </button>}
      </>}
    </DropdownMenu>
  </>;
}

/** Memorizado: el chat se repinta con cada tanda de texto y este componente no depende de ella. */
export default memo(ComposerSettings);
