/**
 * Las otras sesiones que trabajan en este proyecto: qué hace cada una y qué
 * tiene reservado. Las reservas solo avisan (no bloquean nada) y caducan
 * solas; aquí la persona puede soltar cualquiera y reanudar la conversación
 * entre agentes cuando se pausa.
 */
import { useEffect, useId, useState } from "react";
import { coordinationHub, coordinationRelease, peersOf, WAKE_LIMIT, type PeerBoard, type PeerClaim } from "../../coordination";
import AgentIcon from "../AgentIcon";
import { BellIcon, ChevronIcon, CloseIcon, HistoryIcon, SessionsIcon, ShieldIcon } from "../Icons";
import { reservationGroups } from "../../noticeGroups";
import type { TabKind } from "../../types";
import "./TaskPanel.css";
import "./PeerSessions.css";

export { PeerMessage } from "./PeerNotice";

const PROVIDERS: readonly string[] = ["claude", "codex", "antigravity", "trex"];
const minutesLeft = (claim: PeerClaim, now: number): string => {
  const minutes = Math.ceil((claim.expires - now) / 60_000);
  return minutes < 1 ? "Caducada" : minutes === 1 ? "1 min restante" : `${minutes} min restantes`;
};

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
  const claimList = (list: PeerClaim[]) => reservationGroups(list).map(({ key, claims: batch, first }) => {
    const single = batch.length === 1;
    const kind = first.kind === "resource"
      ? (single ? "recurso reservado" : "recursos reservados")
      : (single ? "archivo reservado" : "archivos reservados");
    return <details className="peer-reservations" key={key}>
      <summary><ShieldIcon size={14} /><span>{batch.length} {kind}</span>
        <small>{minutesLeft(first, now)}</small><ChevronIcon size={12} /></summary>
      {first.reason && <p>{first.reason}</p>}
      <ul className="peer-claims">{batch.map(claim => {
        const split = claim.kind === "path" ? Math.max(claim.name.lastIndexOf("/"), claim.name.lastIndexOf("\\")) + 1 : 0;
        return <li key={claim.id}>
          <code title={claim.name}><span>{claim.name.slice(0, split)}</span><wbr />{claim.name.slice(split)}</code>
          <button type="button" className="btn btn-ghost btn-small" disabled={releasing !== null} onClick={() => release(claim)}
            aria-label={`Liberar la reserva de ${claim.name} (${claim.holder})`}>{releasing === claim.id ? "Liberando…" : "Liberar"}</button>
        </li>;
      })}</ul>
    </details>;
  });
  const mine = claims.filter(claim => claim.session === session);
  return <aside id={panelId} className="chat-task-panel peer-sessions" aria-labelledby={id}>
    <header><h2 id={id}><SessionsIcon size={16} />Sesiones del proyecto</h2></header>
    <section className="peer-hint" id={helpId} hidden={!showHelp}>
      <div><strong>Cómo se coordinan</strong>
        <button type="button" className="icon-btn" aria-label="Cerrar ayuda" onClick={closeHelp}><CloseIcon size={14} /></button>
      </div>
      <p><SessionsIcon size={14} />Hasta {WAKE_LIMIT} mensajes seguidos</p>
      <p><BellIcon size={14} />Aviso si editan el mismo archivo</p>
      <p><HistoryIcon size={14} />Reservas temporales sin bloqueo</p>
    </section>
    {paused && <div className="peer-paused" role="status">
      <details>
        <summary><HistoryIcon size={14} />Coordinación en pausa<ChevronIcon size={12} /></summary>
        <p>Los agentes se han escrito {WAKE_LIMIT} veces seguidas. Puedes intervenir en el chat o dejar que sigan.</p>
      </details>
      <button type="button" className="btn btn-small" onClick={() => coordinationHub.resetWakes(project)}>Dejar que sigan</button>
    </div>}
    <ul className="peer-list">{peers.map(peer => {
      const reservations = claims.filter(claim => claim.session === peer.id);
      const [agent, ...title] = peer.label.split(" · ");
      const task = peer.task?.trim();
      const topic = title.join(" · ");
      return <li key={peer.id}>
        <div className="peer-head">
          {PROVIDERS.includes(peer.agent) && <AgentIcon kind={peer.agent as TabKind} size={16} />}
          <strong>{agent}</strong>
          <span className={`peer-state${peer.working ? " is-working" : ""}`}>
            {peer.working && <span className="activity-mark" aria-hidden="true" />}
            {peer.working ? "Trabajando" : "En espera"}
          </span>
        </div>
        {topic && <div className="peer-topic">{topic}</div>}
        {task && task !== topic && (task.length > 96 || task.includes("\n")
          ? <details className="peer-task"><summary><span>{task}</span><ChevronIcon size={12} /></summary></details>
          : <p className="peer-task">{task}</p>)}
        {claimList(reservations)}
      </li>;
    })}</ul>
    {mine.length > 0 && <details className="peer-mine"><summary>Mis reservas · {mine.length}<ChevronIcon size={13} /></summary>{claimList(mine)}</details>}
    {error && <p className="peer-error" role="alert">{error}</p>}
  </aside>;
}
