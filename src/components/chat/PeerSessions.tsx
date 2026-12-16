/**
 * Las otras sesiones que trabajan en este proyecto: qué hace cada una y qué
 * tiene reservado. Las reservas solo avisan (no bloquean nada) y caducan
 * solas; aquí la persona puede soltar cualquiera y reanudar la conversación
 * entre agentes cuando se pausa.
 */
import { memo, useEffect, useId, useState } from "react";
import { coordinationHub, coordinationRelease, peerNoteParts, peersOf, WAKE_LIMIT, type PeerBoard, type PeerClaim } from "../../coordination";
import AgentIcon from "../AgentIcon";
import { AlertIcon, BellIcon, ChevronIcon, CloseIcon, HistoryIcon, ProfilesIcon, SessionsIcon } from "../Icons";
import { formatClock, formatDateTime } from "../../timeFormat";
import { useTimeFormat } from "../../hooks/useTimeFormat";
import type { TabKind } from "../../types";
import "./TaskPanel.css";
import "./PeerSessions.css";

const PROVIDERS: readonly string[] = ["claude", "codex", "antigravity", "trex"];
const minutesLeft = (claim: PeerClaim, now: number): string => `${Math.max(1, Math.ceil((claim.expires - now) / 60_000))} min`;

export default function PeerSessions({ board, session, project, showHelp, helpId, closeHelp, panelId }: {
  board: PeerBoard | null; session: string; project: string; showHelp: boolean; helpId: string; closeHelp: () => void; panelId?: string;
}) {
  const id = useId();
  const [now, setNow] = useState(() => Date.now());
  const [releasing, setReleasing] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);
  const peers = peersOf(board, session);
  const claims = board?.claims ?? [];
  const paused = coordinationHub.paused(project);
  const release = (claim: PeerClaim): void => {
    setReleasing(claim.id);
    setError(null);
    void coordinationRelease(project, claim.id)
      .then(() => coordinationHub.refresh(project))
      .catch(reason => setError(`No se pudo liberar la reserva: ${String(reason)}`))
      .finally(() => setReleasing(null));
  };
  const claimList = (list: PeerClaim[]) => list.length > 0 && <ul className="peer-claims">{list.map(claim =>
    <li key={claim.id}>
      <span className="peer-claim-name" title={claim.name}>{claim.kind === "resource" ? <em>{claim.name}</em> : claim.name}</span>
      <small>{[claim.reason, `quedan ${minutesLeft(claim, now)}`].filter(Boolean).join(" · ")}</small>
      <button type="button" className="btn btn-small" disabled={releasing === claim.id} onClick={() => release(claim)}
        aria-label={`Liberar la reserva de ${claim.name} (${claim.holder})`}>Liberar</button>
    </li>)}</ul>;
  const mine = claims.filter(claim => claim.session === session);
  return <aside id={panelId} className="chat-task-panel peer-sessions" aria-labelledby={id}>
    <h2 id={id} className="sr-only">Sesiones del proyecto</h2>
    <section className="peer-hint" id={helpId} hidden={!showHelp}>
      <div><strong>Cómo se coordinan</strong>
        <button type="button" className="icon-btn" aria-label="Cerrar ayuda" onClick={closeHelp}><CloseIcon size={14} /></button>
      </div>
      <p><SessionsIcon size={14} />Hasta {WAKE_LIMIT} mensajes seguidos</p>
      <p><BellIcon size={14} />Aviso si editan el mismo archivo</p>
      <p><HistoryIcon size={14} />Reservas temporales sin bloqueo</p>
    </section>
    {paused && <div className="peer-paused" role="status">
      <p>Coordinación en pausa tras {WAKE_LIMIT} mensajes seguidos.</p>
      <button type="button" className="btn btn-small" onClick={() => coordinationHub.resetWakes(project)}>Dejar que sigan</button>
    </div>}
    <ul className="peer-list">{peers.map(peer => {
      const reservations = claims.filter(claim => claim.session === peer.id);
      const [agent, ...title] = peer.label.split(" · ");
      const heading = <>
        {PROVIDERS.includes(peer.agent) && <AgentIcon kind={peer.agent as TabKind} size={16} />}
        <span className="peer-name"><strong title={peer.label}>{title.join(" · ") || peer.label}</strong>
          <span className={`peer-state${peer.working ? " is-working" : ""}`}>{title.length > 0 && `${agent} · `}{peer.working ? "Trabajando" : "En espera"}
            {reservations.length > 0 && ` · ${reservations.length} ${reservations.length === 1 ? "reserva" : "reservas"}`}</span>
        </span>
        {peer.working && <span className="activity-mark" aria-hidden="true" />}
      </>;
      return <li key={peer.id}>{peer.task || reservations.length
        ? <details><summary className="peer-head">{heading}<ChevronIcon size={12} /></summary>
          {peer.task && <p className="peer-task">{peer.task}</p>}
          {claimList(reservations)}
        </details>
        : <div className="peer-head">{heading}</div>}</li>;
    })}</ul>
    {mine.length > 0 && <details className="peer-mine"><summary>Mis reservas · {mine.length}<ChevronIcon size={13} /></summary>{claimList(mine)}</details>}
    {error && <p className="peer-error" role="alert">{error}</p>}
  </aside>;
}

/**
 * Un turno que trajo mensajes de otras sesiones (el que las despierta o el que
 * se recupera del historial): se pinta como su mensaje, no como uno tuyo.
 */
export const PeerMessage = memo(function PeerMessage({ notes, at, animate = false }: { notes: string[]; at?: number; animate?: boolean }) {
  const timeFormat = useTimeFormat();
  const parts = notes.map(peerNoteParts);
  const senders = [...new Set(parts.flatMap(part => part.from ? [part.from] : []))];
  const who = senders.length === 1 ? senders[0] : "Otras sesiones";
  return <div className={`chat-peer-turn${animate ? " chat-enter" : ""}`} role="group" aria-label={`Mensaje de ${who}`}>
    <div className="chat-user-head">
      <span className="chat-peer-who"><ProfilesIcon size={13} />{who}</span>
      {at !== undefined && Number.isFinite(at) && <time className="chat-user-time tip" data-tip={formatDateTime(at, timeFormat)}
        dateTime={new Date(at).toISOString()}>{formatClock(at, timeFormat)}</time>}
    </div>
    <ul className="chat-peer-notes">{parts.map((part, index) => <li key={index} className={part.from ? undefined : "is-conflict"}>
      {!part.from && <AlertIcon size={13} />}
      <span>{part.from && senders.length > 1 && <strong>{part.from}: </strong>}{part.text}</span>
    </li>)}</ul>
  </div>;
});
