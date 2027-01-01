/**
 * La `ChatSession` de una conversación que vive en el servidor de este equipo: la del chat o la de uno de los
 * agentes de una sala o de un equipo. Aquí no hay proceso ni protocolo: se pide y se muestra lo que llega
 * (`serverChat.ts`). Cada asistente ofrece lo mismo que daba su propio hook.
 */
import { formatError } from "./api";
import { retryServer } from "./engine";
import { MessageQueue, type DeliveryResult, type QueuedMessage, type QueueSnapshot } from "./messageQueue";
import type { TerminalSession } from "./agentTerminals";
import type { ServerChat, ServerTalk, ServerView } from "./serverChat";
import type { AgentProvider } from "./types";
import type { ChatSession } from "./hooks/chatSession";

type Action = { do: string } & Record<string, unknown>;

/** Los que cada uno atiende fuera de la conversación; los de Claude Code los resuelve el propio CLI al recibirlos. */
const COMMANDS: Record<AgentProvider, string[]> = {
  claude: [], codex: ["compact", "review", "init", "mcp"], trex: ["compact", "recover"], antigravity: ["new", "clear"],
};

type Fixed = Omit<ChatSession, "state" | "queue" | "terminals" | "modes" | "setup" | "usageControls" | "supportsCompact" | "autoCompactAt"> & {
  client: MessageQueue;
  enqueue: ChatSession["queue"]["enqueue"];
  terminal: Omit<TerminalSession, "snapshot">;
  setup: (action: string) => Promise<void>;
  refreshUsage: () => Promise<void>;
};

export class ServerSessions {
  private fixed = new Map<string, Fixed>();
  private made = new Map<string, { talk: ServerTalk; provider: AgentProvider; session: ChatSession }>();

  /** `tell` enseña un aviso pasajero. */
  constructor(private chat: ServerChat, private tell: (message: string) => void) {}

  /** La de esa conversación. Si nada de ella cambió, es la misma de antes y no se vuelve a pintar. */
  session(talk: ServerTalk, provider: AgentProvider, member?: string): ChatSession {
    const key = member ?? "", known = this.made.get(key);
    if (known && known.talk === talk && known.provider === provider) return known.session;
    const { client, enqueue, terminal, setup, refreshUsage, ...actions } = this.actions(provider, member);
    const { modes, setup: missing, usage, supportsCompact } = talk.extras;
    const queue = known?.provider === provider && known.talk.queue === talk.queue ? known.session.queue : { ...talk.queue, client, reload: client.load, enqueue };
    const session: ChatSession = {
      // Las imágenes de una sala o un equipo las pide la persona desde la ventana, que es quien las crea.
      ...actions, onServer: !member && !(talk as Partial<ServerView>).group, state: talk.state, queue, autoCompactAt: talk.autoCompactAt,
      ...(talk.terminals ? { terminals: known?.talk.terminals === talk.terminals && known.session.terminals ? known.session.terminals : { ...terminal, snapshot: talk.terminals } } : {}),
      ...(modes ? { modes: modes.map(({ value, label, description }) => ({ value, label, ...(description === null ? {} : { description }) })) } : {}),
      ...(missing ? { setup: { busy: missing.busy, description: missing.description, actions: missing.actions.map(label => ({ label, run: () => setup(label) })) } } : {}),
      ...(usage ? { usageControls: { ...usage, refresh: refreshUsage } } : {}),
      ...(supportsCompact === null ? {} : { supportsCompact }),
    };
    this.made.set(key, { talk, provider, session });
    return session;
  }

  /** Lo que se le puede pedir, que no cambia mientras el chat esté abierto. */
  private actions(provider: AgentProvider, member?: string): Fixed {
    const key = `${provider}/${member ?? ""}`, known = this.fixed.get(key);
    if (known) return known;
    const { chat } = this;
    const act = <T = null>(action: Action): Promise<T> => chat.act<T>(action, member);
    const report = (error: unknown): void => { if (!chat.broken) this.tell(formatError(error)); };
    const tell = (action: Action): void => { void act(action).catch(report); };
    const done = async (action: Action): Promise<void> => { await act(action); };

    const queued = (action: Action): Promise<QueueSnapshot> => act<QueueSnapshot>(action);
    const theirs = (): Promise<never> => Promise.reject(new Error("La cola de este chat la lee su asistente en el servidor."));
    const client = new MessageQueue({
      list: () => queued({ do: "loadQueue" }), enqueue: message => queued({ do: "enqueue", message }), remove: id => queued({ do: "remove", id }),
      read: theirs, ack: theirs, update: (id, text, expected) => queued({ do: "update", id, text, expected }),
      claimDirect: (id, expected) => queued({ do: "claimDirect", id, expected }), ackDirect: id => queued({ do: "ackDirect", id }), restoreDirect: id => queued({ do: "restoreDirect", id }),
      // Lo que se muestra llega con los demás cambios del chat.
    }, () => undefined);

    const deliver = async (what: "send" | "sendNow", ...[text, images, previews, display]: Parameters<ChatSession["send"]>): Promise<boolean> => {
      try { return await act<boolean>({ do: what, message: { text, images, previews, ...(display === undefined ? {} : { display }) } }); }
      catch (error) { report(error); return false; }
    };
    /** En el hilo conjunto, las peticiones de un agente llevan su id delante. */
    const own = (id: string): string => member && id.startsWith(`${member}::`) ? id.slice(member.length + 2) : id;

    const fixed: Fixed = {
      provider, client,
      enqueue: (text, images, previews) => client.enqueue({ id: crypto.randomUUID(), text, images, previews, createdAt: Date.now() } satisfies QueuedMessage),
      terminal: {
        refresh: () => done({ do: "refreshTerminals" }), read: id => done({ do: "readTerminal", id }),
        write: (id, text) => done({ do: "writeTerminal", id, text }), stop: id => done({ do: "stopTerminal", id }),
      },
      setup: async action => { try { await act({ do: "setup", action }); } catch (error) { report(error); } },
      // Si falla, el motivo llega con lo demás.
      refreshUsage: async () => { try { await act({ do: "refreshUsage" }); } catch { /* se ve en `error` */ } },
      start: async () => {
        if (chat.broken) { await retryServer(); await chat.connect(); }
        await act({ do: "start" });
      },
      send: (text, images, previews, display) => deliver("send", text, images, previews, display),
      sendNow: (text, images, previews, display, onInterrupt) => {
        const state = this.made.get(member ?? "")?.session.state;
        // Trex CLI dice qué turno corta para que un flujo no lo tome por una parada de la persona.
        if (state?.pendingTurns && state.pendingMessageIds[0]) onInterrupt?.(state.pendingMessageIds[0]);
        return deliver("sendNow", text, images, previews, display);
      },
      // Trex CLI lee la cola él mismo durante el turno: basta con avisarle.
      ...(provider === "trex" ? { notifyInbox: () => done({ do: "notifyInbox" }), recover: () => done({ do: "recover" }) }
        : { steer: ({ text, images, previews }: QueuedMessage) => act<DeliveryResult>({ do: "steer", message: { text, images, previews } }) }),
      edit: (id, text, images, previews) => done({ do: "edit", id, message: { text, images, previews } }),
      reset: () => tell({ do: "reset" }),
      runCommand: (name, args) => {
        if (!COMMANDS[provider].includes(name)) return false;
        tell({ do: "command", name, args });
        return true;
      },
      refreshSkills: () => done({ do: "refreshSkills" }),
      notice: (tone, text) => tell({ do: "notice", tone, text }),
      interrupt: () => tell({ do: "interrupt" }),
      answer: (item, allowed, remember, choices) => tell({ do: "answer", item: own(item.id), allowed, remember, ...(choices ? { choices } : {}) }),
      setMode: value => tell({ do: "mode", value }),
      setModel: value => tell({ do: "model", value }),
      setEffort: value => tell({ do: "effort", value }),
      setFast: value => tell({ do: "fast", value }),
    };
    this.fixed.set(key, fixed);
    return fixed;
  }
}
