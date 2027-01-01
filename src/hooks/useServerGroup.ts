/**
 * Una sala o un equipo que vive en el servidor de este equipo. Allí se decide todo (`crates/trex-engine/src/room`
 * y `team`): quién tiene el turno, qué se entrega y cuándo. La ventana muestra y pide.
 */
import { useEffect, useMemo, useRef } from "react";
import { formatError } from "../api";
import type { ChatItem, OutgoingImage } from "../chatState";
import { memberItems, type ServerMember } from "../serverChat";
import type { AgentProvider } from "../types";
import type { ChatSession } from "./chatSession";
import { useServerView, type ServerChatOptions, type ServerGroupOpening } from "./useServerChat";

/** Un aviso pasajero del grupo (`Said` en `crates/trex-engine/src/group.rs`): cada `id` se enseña una vez. */
type Said = { id: number; text: string };
type BeforeSend = "continue" | "accepted" | { blocked: string };

export type ServerGroupChat<Saved, View> = {
  /** Ya se sabe cómo está; antes de eso, `saved` es lo que guardaba la pestaña y no hay agentes. */
  ready: boolean;
  /** Lo que guarda la pestaña, como está allí ahora. */
  saved: Saved;
  /** Lo demás que se ve (`view()`); vacío hasta que llega. */
  view: Partial<View>;
  /** El chat conjunto: su hilo junta los de todos y lo que se le pide va a quien toca. */
  session: ChatSession;
  /** Cada agente con su parte del hilo. Lo que se le pide va a él directamente. */
  members: Record<string, ChatSession>;
  /** Una orden propia de este tipo de grupo. Si falla, se enseña el motivo y devuelve `null`. */
  request: <T = null>(action: { do: string } & Record<string, unknown>) => Promise<T | null>;
  /** Para `onBeforeSend` de `ChatPanel`: el grupo se ocupa del mensaje, no puede ahora, o que siga su camino. */
  beforeSend: (text: string, images: OutgoingImage[], previews: string[]) => Promise<boolean | "blocked">;
};

/**
 * `provider`: el del agente que recibe los mensajes. `onSaved` recibe lo guardado cada vez que cambia allí, para
 * que la pestaña lo conserve; `onTitle`, el nombre que le puso su primera tarea.
 */
export function useServerGroup<Saved extends { id: string }, View>(options: ServerChatOptions, provider: AgentProvider, group: ServerGroupOpening & { saved: Saved },
  onSaved: (saved: Saved) => void, onTitle: (title: string) => void): ServerGroupChat<Saved, View> {
  const { chat, view, sessions } = useServerView(options, provider, group);
  const latest = useRef({ options, onSaved, onTitle });
  latest.current = { options, onSaved, onTitle };
  const ready = view.group !== null;
  const saved = (view.group?.saved ?? group.saved) as unknown as Saved;

  useEffect(() => { if (view.group) latest.current.onSaved(view.group.saved as unknown as Saved); }, [view.group?.saved]);
  useEffect(() => { if (view.title && view.title !== latest.current.options.sessionTitle) latest.current.onTitle(view.title); }, [view.title]);

  const said = (view.group?.view as { said?: Said | null } | undefined)?.said ?? null;
  const heard = useRef<number | null>(null);
  useEffect(() => {
    if (!ready) return;
    // Lo que se dijo antes de abrir la ventana ya no viene a cuento.
    const before = heard.current;
    heard.current = said?.id ?? before ?? 0;
    if (said && before !== null && said.id !== before) latest.current.options.onMessage(said.text);
  }, [ready, said]);

  // Cada agente solo cambia de identidad si cambió algo suyo: llega texto muchas veces por segundo.
  const threads = useRef(new Map<string, { member: ServerMember; items: ChatItem[]; talk: ServerMember }>());
  const members = useMemo(() => Object.fromEntries(view.members.map(member => {
    const known = threads.current.get(member.id), fresh = memberItems(view.state.items, member.id);
    const items = known && known.items.length === fresh.length && fresh.every((item, at) => item === known.items[at]) ? known.items : fresh;
    const talk = known?.member === member && known.items === items ? known.talk : { ...member, state: { ...member.state, items } };
    threads.current.set(member.id, { member, items, talk });
    return [member.id, sessions.session(talk, member.provider, member.id)];
  })), [view.members, view.state.items, sessions]);

  const actions = useMemo<Pick<ServerGroupChat<Saved, View>, "request" | "beforeSend">>(() => ({
    request: async action => {
      try { return await chat.act({ do: "request", action }); }
      catch (error) { latest.current.options.onMessage(formatError(error)); return null; }
    },
    beforeSend: async (text, images, previews) => {
      try {
        const result = await chat.act<BeforeSend>({ do: "beforeSend", message: { text, images, previews } });
        if (result === "accepted") return true;
        if (result === "continue") return false;
        latest.current.options.onMessage(result.blocked);
      } catch (error) { latest.current.options.onMessage(formatError(error)); }
      return "blocked";
    },
  }), [chat]);

  return { ready, saved, view: (view.group?.view ?? {}) as Partial<View>, session: sessions.session(view, provider), members, ...actions };
}
