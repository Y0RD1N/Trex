import { formatClock } from "../timeFormat";
import { useTimeFormat } from "../hooks/useTimeFormat";
import { useRef, useState, type RefObject } from "react";
import type { AgentNotice } from "../types";
import type { FloatingAnchor } from "../hooks/useFloatingPosition";
import { noticeLabel } from "../agentNotices";
import { AlertIcon, BellIcon, CheckIcon, FolderIcon, SoundIcon, TrashIcon } from "./Icons";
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

export default function NotificationCenter({ anchor, onAnchor: setAnchor, optionsRef, notices, soundEnabled, liveTabIds, onOpenSession,
  onMarkRead, onClear, onToggleSound, onPreviewSound }: Props) {
  const timeFormat = useTimeFormat();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const unread = notices.filter(notice => !notice.read).length;
  const [unreadOnly, setUnreadOnly] = useState(false);
  const visible = unreadOnly ? notices.filter(notice => !notice.read) : notices;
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
        {unread > 0 && <button type="button" role="menuitem" tabIndex={-1} className="notification-text-action" onClick={onMarkRead}><CheckIcon size={14} />Marcar leídas</button>}
      </div>
      {notices.length > 0 && <div className="notification-filters" role="group" aria-label="Filtrar avisos">
        <button type="button" role="menuitemradio" tabIndex={-1} aria-checked={!unreadOnly} onClick={() => setUnreadOnly(false)}>Todas</button>
        <button type="button" role="menuitemradio" tabIndex={-1} aria-checked={unreadOnly} onClick={() => setUnreadOnly(true)}>Sin leer <small>{unread}</small></button>
      </div>}
      {visible.length === 0 ? <div className="notification-empty" role="status"><BellIcon size={20} />
        <span>Todo al día</span></div>
        : <div className="notification-list">{visible.map(notice => <button key={notice.id} type="button" role="menuitem" tabIndex={-1}
          className={`notification-item${notice.read ? "" : " unread"}`} data-kind={notice.kind} onClick={() => { setAnchor(null); onOpenSession(notice); }}>
          <span className={`notification-symbol ${notice.kind}`} aria-hidden="true">{notice.kind === "ready" ? <CheckIcon size={16} /> : notice.kind === "answer" ? <FolderIcon size={16} /> : <AlertIcon size={16} />}</span>
          <span className="notification-copy"><span className="notification-item-heading"><span className="notification-item-title">{noticeLabel(notice.kind)}</span>
          <time className="notification-time" dateTime={new Date(notice.createdAt).toISOString()}>
            {formatClock(notice.createdAt, timeFormat)}</time></span>
            <span className="notification-project"><AgentIcon kind={notice.provider} size={12} /><span title={`${notice.sessionName} · ${notice.projectName}`}>{notice.sessionName} · {notice.projectName}</span>{!liveTabIds.has(notice.tabId) && <span className="notification-closed">Cerrada</span>}{!notice.read && <span className="sr-only">Sin leer</span>}</span>
          </span>
        </button>)}</div>}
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
