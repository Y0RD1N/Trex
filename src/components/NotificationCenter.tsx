import { formatClock, formatDateTime } from "../timeFormat";
import { useTimeFormat } from "../hooks/useTimeFormat";
import { useId, useMemo, useRef, useState, type RefObject } from "react";
import type { AgentNotice } from "../types";
import type { FloatingAnchor } from "../hooks/useFloatingPosition";
import { groupNotifications, noticeLabel } from "../agentNotices";
import { AlertIcon, BellIcon, CheckIcon, ChevronIcon, ErrorIcon, FolderIcon, SoundIcon, TrashIcon } from "./Icons";
import AgentIcon from "./AgentIcon";
import DropdownMenu from "./DropdownMenu";
import "./NotificationCenter.css";

type Props = {
  anchor: FloatingAnchor | null;
  onAnchor: (anchor: FloatingAnchor | null) => void;
  optionsRef: RefObject<HTMLButtonElement | null>;
  notices: AgentNotice[];
  soundEnabled: boolean;
  liveTabIds: Set<string>;
  onOpenSession: (notice: AgentNotice) => void;
  onMarkRead: () => void;
  onClear: () => void;
  onToggleSound: () => void;
  onPreviewSound: () => void;
};

type EntryProps = { entries: AgentNotice[]; live: boolean; onOpen: (notice: AgentNotice) => void; nested?: boolean };

function NotificationEntry({ entries, live, onOpen, nested }: EntryProps) {
  const timeFormat = useTimeFormat();
  const listId = useId();
  const [expanded, setExpanded] = useState(false);
  const first = entries[0];
  const multiple = entries.length > 1;
  const unread = entries.filter(entry => !entry.read).length;
  const Glyph = first.kind === "ready" ? CheckIcon : first.kind === "answer" ? FolderIcon
    : first.kind === "error" ? ErrorIcon : AlertIcon;
  const title = multiple ? `${entries.length} tareas terminadas` : noticeLabel(first.kind);
  const source = `${first.sessionName} · ${first.projectName}`;
  return <>
    <button type="button" role="menuitem" tabIndex={-1} data-kind={first.kind}
      aria-expanded={multiple ? expanded : undefined} aria-controls={multiple && expanded ? listId : undefined}
      className={`notification-item${unread ? " unread" : ""}`}
      onClick={() => multiple ? setExpanded(value => !value) : onOpen(first)}>
      <span className={`notification-symbol ${first.kind}`} aria-hidden="true"><Glyph size={16} /></span>
      <span className="notification-copy">
        <span className="notification-item-heading">
          <span className="notification-item-title">{title}
            {multiple && <ChevronIcon direction={expanded ? "up" : "down"} size={13} />}
          </span>
          <time className="notification-time" dateTime={new Date(first.createdAt).toISOString()} title={formatDateTime(first.createdAt, timeFormat)}>
            {unread > 0 && <><span className="notification-unread-dot" aria-hidden="true" />
              <span className="sr-only">{multiple ? `${unread} sin leer` : "Sin leer"}</span></>}
            {formatClock(first.createdAt, timeFormat)}
          </time>
        </span>
        {nested ? <span className="sr-only">{source}{!live && " · Cerrada"}</span> :
          <span className="notification-project"><AgentIcon kind={first.provider} size={12} /><span title={source}>{source}</span>
          {!live && <span className="notification-closed">Cerrada</span>}
          </span>}
      </span>
    </button>
    {multiple && expanded && <div id={listId} role="group" aria-label={source} className="notification-children">
      {entries.map(entry => <NotificationEntry key={entry.id} entries={[entry]} live={live} onOpen={onOpen} nested />)}
    </div>}
  </>;
}

export default function NotificationCenter({ anchor, onAnchor: setAnchor, optionsRef, notices, soundEnabled, liveTabIds, onOpenSession,
  onMarkRead, onClear, onToggleSound, onPreviewSound }: Props) {
  const filterRef = useRef<HTMLButtonElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const unread = notices.filter(notice => !notice.read).length;
  const [unreadOnly, setUnreadOnly] = useState(false);
  const { review, activity } = useMemo(() => groupNotifications(notices, unreadOnly), [notices, unreadOnly]);
  const open = (notice: AgentNotice) => { setAnchor(null); onOpenSession(notice); };
  const latest = notices[0];
  const fromOptions = anchor && "element" in anchor && anchor.element === optionsRef.current;
  // Al marcar el último aviso, mantener el ancla hasta cerrar el menú.
  const showBell = unread > 0 || (!!anchor && !fromOptions);
  return <>
    {showBell && <button ref={triggerRef} type="button" className={`window-btn notification-bell tip tip-below${unread ? " has-unread" : ""}`}
      data-tip={`Notificaciones${unread ? ` (${unread} sin leer)` : ""}`} aria-label={`Notificaciones${unread ? `, ${unread} sin leer` : ""}`}
      aria-expanded={!!anchor && !fromOptions} aria-haspopup="menu"
      onClick={event => setAnchor(anchor ? null : { element: event.currentTarget })}
      onKeyDown={event => { if (event.key === "ArrowDown") { event.preventDefault(); setAnchor({ element: event.currentTarget }); } }}>
      <span key={latest?.id ?? "empty"} className={latest && !latest.read ? "notification-bell-motion" : undefined}><BellIcon /></span>
      {unread > 0 && <span className="notification-count" aria-hidden="true" />}
    </button>}
    <DropdownMenu anchor={anchor} triggerRef={fromOptions ? optionsRef : triggerRef} label="Notificaciones" className="notification-menu" onClose={() => setAnchor(null)}>
      <div className="notification-heading"><div className="notification-heading-copy"><strong>Notificaciones</strong></div>
        {unread > 0 && <button type="button" role="menuitem" tabIndex={-1} className="notification-text-action" onClick={() => { filterRef.current?.focus(); onMarkRead(); }}><CheckIcon size={14} />Marcar leídas</button>}
      </div>
      {notices.length > 0 && <div className="notification-filters" role="group" aria-label="Filtrar avisos">
        <button type="button" role="menuitemradio" ref={unreadOnly ? undefined : filterRef} tabIndex={-1} aria-checked={!unreadOnly} onClick={() => setUnreadOnly(false)}>Todas</button>
        <button type="button" role="menuitemradio" ref={unreadOnly ? filterRef : undefined} tabIndex={-1} aria-checked={unreadOnly} onClick={() => setUnreadOnly(true)}>Sin leer <small>{unread}</small></button>
      </div>}
      {!review.length && !activity.size ? <div className="notification-empty" role="status"><BellIcon size={20} />
        <span>Todo al día</span></div>
        : <div className="notification-list">
          {review.length > 0 && <div className="notification-section" role="group" aria-label="Por revisar">
            <div className="notification-section-title" aria-hidden="true">Por revisar</div>
            {review.map(entry => <NotificationEntry key={entry.id} entries={[entry]} live={liveTabIds.has(entry.tabId)} onOpen={open} />)}
          </div>}
          {activity.size > 0 && <div className="notification-section" role="group" aria-label="Actividad reciente">
            <div className="notification-section-title" aria-hidden="true">Actividad reciente</div>
            {[...activity].map(([key, entries]) => <NotificationEntry key={key} entries={entries} live={liveTabIds.has(entries[0].tabId)} onOpen={open} />)}
          </div>}
        </div>}
      <div className="notification-footer">
        <button type="button" role="menuitemcheckbox" tabIndex={-1} className="notification-sound" aria-checked={soundEnabled} onClick={onToggleSound}>
          <SoundIcon muted={!soundEnabled} />Sonido<span className="notification-sound-toggle" aria-hidden="true" /></button>
        {soundEnabled && <button type="button" role="menuitem" tabIndex={-1} className="notification-text-action" onClick={onPreviewSound}>Probar</button>}
        {notices.length > 0 && <button type="button" role="menuitem" tabIndex={-1} className="notification-text-action notification-clear" onClick={onClear}><TrashIcon size={14} />Limpiar</button>}
      </div>
    </DropdownMenu>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
      {latest ? `${latest.sessionName}: ${noticeLabel(latest.kind)}. Proyecto ${latest.projectName}.` : ""}
    </span>
  </>;
}
