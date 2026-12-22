import { useEffect, useRef, useState } from "react";
import type { ChatSession } from "./chatSession";
import { deliverDuringTurn, type DeliveryMode, type QueuedMessage } from "../messageQueue";
import { formatError } from "../api";

/** Only messages created here during this turn may steer it. Reloads, stops
 * and new turns never reissue a previous automatic delivery. */
export function useTurnDelivery(session: ChatSession, enabled: boolean, busy: boolean,
  lifecycle: { current: { generation: number; mounted: boolean } }) {
  const generation = lifecycle.current.generation;
  const { state, queue } = session;
  const [choice, choose] = useState<string | null>(null);
  const [sending, setSending] = useState<string | null>(null);
  const [received, setReceived] = useState<string | null>(null);
  const pending = useRef(new Set<string>());
  const inFlight = useRef(false);
  const token = state.pendingTurns && !state.interruptedMessageIds.length ? state.pendingMessageIds[0] : undefined;
  const latest = useRef({ token, client: queue.client });
  latest.current = { token, client: queue.client };
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; pending.current.clear(); };
  }, []);
  useEffect(() => { pending.current.clear(); }, [token, generation, queue.client]);
  useEffect(() => { choose(null); }, [enabled, token]);
  useEffect(() => {
    if (!received) return;
    const timer = window.setTimeout(() => setReceived(null), 2300);
    return () => window.clearTimeout(timer);
  }, [received]);

  const mode: DeliveryMode = enabled
    ? choice === "after" || choice === "now" ? choice : "auto"
    : choice === "now" ? "now" : "queue";
  const enqueue = async (text: string, images: QueuedMessage["images"], previews: string[], source: "composer" | "remote" = "composer") => {
    // A mobile send must not inherit or clear the one-shot choice in the desktop composer.
    const selected = source === "remote" ? (enabled ? "auto" : "queue") : mode;
    if (selected === "queue") return queue.enqueue(text, images, previews);
    const delivery = selected === "auto" && token ? "auto" : "after";
    const message: QueuedMessage = { text, images, previews, delivery, id: crypto.randomUUID(), createdAt: Date.now() };
    if (delivery === "auto") pending.current.add(message.id);
    try {
      const result = await queue.client.enqueue(message);
      if (source === "composer") choose(null);
      return result;
    } catch (error) {
      pending.current.delete(message.id);
      throw error;
    }
  };

  // The provider gets one signal per new batch. No timers, background reads
  // or retries on a later turn. The native outbox owns uncertain writes.
  useEffect(() => {
    if (!token || busy || inFlight.current || !pending.current.size || !queue.ready || queue.snapshot.outbox?.length
      || (session.notifyInbox && queue.snapshot.receipt)) return;
    const waiting = queue.snapshot.messages.filter(m => pending.current.has(m.id));
    const next = waiting[0];
    if (!next) return;
    const current = () => alive.current && lifecycle.current.mounted && latest.current.token === token
      && lifecycle.current.generation === generation && latest.current.client === queue.client;
    if (session.notifyInbox) {
      for (const m of waiting) pending.current.delete(m.id);
      void session.notifyInbox().catch(() => {
        if (current()) session.notice("info", "Tu indicación quedó guardada para el próximo turno.");
      });
      return;
    }
    const steer = session.steer;
    if (!steer) return;
    pending.current.delete(next.id);
    inFlight.current = true;
    setSending(next.id);
    void deliverDuringTurn(queue.client, next, steer, current).then(result => {
      if (!alive.current) return;
      if (result === "accepted") setReceived(next.id);
      else if (result === "defer" && current()) {
        pending.current.clear();
        session.notice("info", "La indicación se conserva para el próximo turno.");
      }
    }).catch(error => {
      if (current()) session.notice("warn", formatError(error));
    }).finally(() => {
      inFlight.current = false;
      if (alive.current) setSending(null);
    });
  }, [busy, generation, lifecycle, queue, queue.snapshot, sending, session, token]);
  return { mode, choose, enqueue, sending, received };
}
