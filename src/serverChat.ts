/**
 * Los chats que viven en el servidor de este equipo, vistos desde la ventana.
 *
 * El servidor cuenta de cada chat solo lo que cambió (`crates/trex-engine/src/chats/mirror.rs`); aquí se
 * aplica sobre lo último que se sabía, y lo que no cambió conserva su identidad para no volver a pintarse. El
 * primer envío es como los demás: lo que cambia desde un chat vacío.
 *
 * Sin nada de Tauri: la conexión se la da `engine.ts`.
 */
import type { TerminalSnapshot } from "./agentTerminals";
import { initialChatState, type ChatItem, type ChatState } from "./chatState";
import { EMPTY_QUEUE, type QueueSnapshot } from "./messageQueue";
import type { NativeChild } from "./nativeSubagents";
import type { AgentProvider, PersistedTab, Project } from "./types";

/** Lo que ofrecen solo algunos asistentes (`SessionExtras` en `crates/trex-engine/src/session.rs`). */
export type ServerExtras = {
  modes: { value: string; label: string; description: string | null }[] | null;
  /** `actions` son los nombres de los botones, que es también como se piden. */
  setup: { busy: boolean; description: string; actions: string[] } | null;
  usage: { loading: boolean; error: string | null } | null;
  supportsCompact: boolean | null;
};

/** Una conversación: la del chat o la de uno de los agentes de una sala o de un equipo. */
export type ServerTalk = {
  state: ChatState;
  queue: { snapshot: QueueSnapshot; ready: boolean; error: string | null };
  terminals: TerminalSnapshot | null;
  subagents: NativeChild[];
  autoCompactAt: number | null;
  extras: ServerExtras;
};

/** Su hilo es la parte del hilo del chat cuyos ids empiezan por el suyo ([`memberItems`]): aquí viene vacío. */
export type ServerMember = ServerTalk & { id: string; label: string; provider: AgentProvider };

type Fields = Record<string, unknown>;
export type ServerGroup = {
  /** Dónde lo guarda la pestaña. */
  field: "agentRoom" | "agentTeam";
  /** Lo que guarda la pestaña: un `AgentRoom` o un `AgentTeam`. */
  saved: Fields;
  /** Lo demás que se ve de él (`view()` en `crates/trex-engine/src/{room,team}`). */
  view: Fields;
};

export type ServerView = ServerTalk & {
  /** Solo en una sala o en un equipo: su nombre, que puede decidirlo el servidor. */
  title: string | null;
  group: ServerGroup | null;
  members: ServerMember[];
};

type TalkPatch = {
  state?: Partial<ChatState>;
  /** Campos opcionales del estado que ya no están. */
  gone?: string[];
  items?: { length: number; set?: [number, ChatItem][]; grow?: [number, string][] };
  queue?: ServerTalk["queue"];
  terminals?: TerminalSnapshot | null;
  subagents?: { order: string[]; set: NativeChild[] };
  autoCompactAt?: number | null;
  extras?: ServerExtras;
};
/** `more`: lo que se añadió al final de una lista que solo creció. */
type FieldsPatch = { gone?: string[]; set?: Fields; more?: Record<string, unknown[]> };
type MemberPatch = TalkPatch & { id: string; fresh?: boolean; label?: string; provider?: AgentProvider };

export type ServerPatch = TalkPatch & {
  chat: string;
  /** El seguimiento al que pertenece: lo de uno anterior no vale. */
  stream: number;
  /** Cuántos envíos van. Una acción dice cuál hay que haber visto para ver su efecto. */
  seen: number;
  title?: string;
  group?: { field: ServerGroup["field"]; saved?: FieldsPatch; view?: FieldsPatch };
  /** `fresh`: su asistente se volvió a arrancar y lo anterior no vale. */
  members?: { order: string[]; set: MemberPatch[] };
};

/** Lo que hace falta para abrirlo allí: lo que la ventana guarda de él y su proyecto, si acaba de crearse. */
export type ServerOpening = { tab: PersistedTab; project: Pick<Project, "id" | "name" | "path"> | null; fast: boolean | null };

/** Lo que pasó mientras Trex estaba cerrado. */
export type Away = {
  chats: PersistedTab[];
  /** De esos, los que están trabajando o esperando una respuesta. */
  working: string[];
  closed: string[];
  favorites: Record<string, boolean>;
  /** Los que creó un chat a petición de otro. */
  projects: Project[];
};

/** La lista de proyectos con lo que cambió en el servidor; la misma si no cambió nada. */
export function projectsAfterAway(projects: Project[], away: Away): Project[] {
  const added = away.projects.filter(project => !projects.some(known => known.id === project.id));
  if (!added.length && !projects.some(project => (away.favorites[project.id] ?? project.favorite) !== project.favorite)) return projects;
  return [...projects.map(project => project.id in away.favorites ? { ...project, favorite: away.favorites[project.id] } : project), ...added];
}

const NO_EXTRAS: ServerExtras = { modes: null, setup: null, usage: null, supportsCompact: null };
const emptyTalk = (state: ChatState): ServerTalk => ({ state, queue: { snapshot: EMPTY_QUEUE, ready: false, error: null }, terminals: null, subagents: [], autoCompactAt: null, extras: NO_EXTRAS });
export const emptyView = (state: ChatState): ServerView => ({ ...emptyTalk(state), title: null, group: null, members: [] });

export function applyPatch(view: ServerView, patch: ServerPatch): ServerView {
  const next = applyTalk(view, patch);
  if (patch.title !== undefined) next.title = patch.title;
  if (patch.group) {
    const { field, saved, view: seen } = patch.group;
    next.group = { field, saved: applyFields(view.group?.saved ?? {}, saved), view: applyFields(view.group?.view ?? {}, seen) };
  }
  if (patch.members) {
    const members = new Map(view.members.map(member => [member.id, member]));
    for (const change of patch.members.set) {
      const known = change.fresh ? undefined : members.get(change.id);
      const member = applyTalk<ServerMember>(known ?? { ...emptyTalk(initialChatState()), id: change.id, label: "", provider: "claude" }, change);
      if (change.label !== undefined) member.label = change.label;
      if (change.provider) member.provider = change.provider;
      members.set(change.id, member);
    }
    next.members = patch.members.order.flatMap(id => members.get(id) ?? []);
  }
  return next;
}

function applyFields(before: Fields, patch: FieldsPatch | undefined): Fields {
  if (!patch) return before;
  const next = { ...before, ...patch.set };
  for (const name of patch.gone ?? []) delete next[name];
  for (const [name, more] of Object.entries(patch.more ?? {})) next[name] = [...(before[name] as unknown[]), ...more];
  return next;
}

/** El hilo de uno de los agentes. Sus elementos llevan en el hilo conjunto el id del agente delante. */
export const memberItems = (items: readonly ChatItem[], member: string): ChatItem[] => items.filter(item => item.id.startsWith(`${member}::`));

function applyTalk<T extends ServerTalk>(view: T, patch: TalkPatch): T {
  const next = { ...view };
  if (patch.state || patch.gone || patch.items) {
    const state = { ...view.state, ...patch.state } as ChatState & Record<string, unknown>;
    for (const name of patch.gone ?? []) delete state[name];
    state.items = patch.items ? applyItems(view.state.items, patch.items) : view.state.items;
    next.state = state;
  }
  if (patch.queue) next.queue = patch.queue;
  if (patch.terminals !== undefined) next.terminals = patch.terminals;
  if (patch.autoCompactAt !== undefined) next.autoCompactAt = patch.autoCompactAt;
  if (patch.extras) next.extras = patch.extras;
  if (patch.subagents) {
    const known = new Map([...view.subagents, ...patch.subagents.set].map(child => [child.id, child]));
    next.subagents = patch.subagents.order.flatMap(id => known.get(id) ?? []);
  }
  return next;
}

function applyItems(before: ChatItem[], patch: NonNullable<ServerPatch["items"]>): ChatItem[] {
  const items = before.slice(0, patch.length);
  for (const [at, item] of patch.set ?? []) items[at] = item;
  for (const [at, more] of patch.grow ?? []) {
    const item = items[at];
    if (item?.kind === "text" || item?.kind === "thinking") items[at] = { ...item, text: item.text + more };
  }
  return items;
}

export type ServerLink = {
  call: <T>(method: string, params: Record<string, unknown>) => Promise<T>;
  /** Reparte los cambios por tandas, como las líneas de los demás asistentes. */
  schedule: (job: () => void) => void;
};

/** Un envío llega enseguida: si se perdió, no se espera más por él. */
const PATIENCE_MS = 2_000;
/** Una ventana recargada sigue por la misma conexión: sus seguimientos no se confunden con los de antes. */
let streams = Date.now();

export class ServerChat {
  view: ServerView;
  /** Quién lo está mostrando. Sin nadie, se cierra. */
  holders = 0;
  /** El nombre con el que lo conoce el servidor. */
  private title = "";
  private stream = 0;
  private seen = 0;
  private shown = false;
  private failed = false;
  private inbox: ServerPatch[] = [];
  private waiting = new Set<() => void>();
  private listeners = new Set<() => void>();
  private opened: Promise<void> = Promise.reject(new Error("El chat todavía no está abierto."));

  constructor(readonly id: string, readonly kind: string, private blank: ChatState, private opening: () => ServerOpening, private link: ServerLink) {
    this.view = emptyView(blank);
    this.opened.catch(() => undefined);
  }

  subscribe = (listener: () => void): (() => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };
  getView = (): ServerView => this.view;
  private publish(view: ServerView): void { this.view = view; for (const listener of this.listeners) listener(); }

  /** Lo abre en el servidor, o vuelve al que ya está en marcha, y empieza a recibir cómo va. */
  connect(): Promise<void> {
    const stream = this.stream = ++streams, watched = this.shown;
    this.inbox = []; this.seen = 0; this.failed = false;
    this.wake();
    const opening = this.opening();
    this.title = opening.tab.subtitle;
    const work = (async () => {
      await this.link.call("chat.open", opening);
      if (this.stream === stream) await this.link.call("chat.follow", { chat: this.id, stream });
      await this.reach(stream, 1);
      // Tras un corte vuelve a cargar lo que se estaba viendo.
      if (watched && this.stream === stream) await this.link.call("chat.act", { chat: this.id, action: { do: "show" } });
    })();
    this.opened = work;
    work.catch(error => { if (this.stream === stream) this.fail(error instanceof Error ? error.message : String(error)); });
    return work;
  }

  /** El servidor no está o no quiso abrirlo: se ve por qué y se puede reintentar. */
  fail(reason: string): void {
    this.failed = true; this.stream = 0; this.wake();
    this.publish({ ...this.view, state: { ...this.view.state, process: "failed", exitCode: null, pendingTurns: 0, pendingMessageIds: [], interruptedMessageIds: [], stderr: [reason] } });
  }

  /** Ya no lo mira nadie. */
  leave(): void { this.stream = 0; this.wake(); }

  receive(patch: ServerPatch): void {
    if (patch.stream !== this.stream) return;
    this.inbox.push(patch);
    this.link.schedule(this.drain);
  }

  private drain = (): void => {
    const patches = this.inbox;
    if (!patches.length) return;
    this.inbox = [];
    const view = patches.reduce(applyPatch, this.seen ? this.view : emptyView(this.blank));
    this.seen = patches[patches.length - 1].seen;
    this.publish(view);
    this.wake();
  };

  private wake(): void { for (const done of [...this.waiting]) done(); }

  /** Espera a haber aplicado ese envío. Si el seguimiento ya es otro, no hay nada que esperar. */
  private reach(stream: number, seen: number): Promise<void> {
    const reached = (): boolean => this.stream !== stream || this.seen >= seen;
    if (!reached() && this.inbox.some(patch => patch.seen >= seen)) this.drain();
    if (reached()) return Promise.resolve();
    return new Promise(resolve => {
      const finish = (): void => { this.waiting.delete(check); clearTimeout(timer); resolve(); };
      const check = (): void => { if (reached()) finish(); };
      const timer = setTimeout(finish, PATIENCE_MS);
      this.waiting.add(check);
    });
  }

  /** Pide algo al chat, o a uno de los agentes de una sala o de un equipo, y espera a que se vea aquí. */
  async act<T = null>(action: { do: string } & Record<string, unknown>, member?: string): Promise<T> {
    await this.opened;
    const stream = this.stream;
    const { result, seen } = await this.link.call<{ result: T; seen: number }>("chat.act", { chat: this.id, action, ...(member ? { member } : {}) });
    await this.reach(stream, seen);
    return result;
  }

  async show(): Promise<void> {
    if (this.shown) return;
    this.shown = true;
    await this.act({ do: "show" });
  }

  async rename(title: string): Promise<void> {
    if (!title || title === this.title) return;
    this.title = title;
    await this.act({ do: "title", value: title });
  }

  get broken(): boolean { return this.failed; }
}

export class ServerChats {
  private chats = new Map<string, ServerChat>();
  constructor(private link: ServerLink) {}

  /**
   * El de esa pestaña. No se abre hasta que alguien lo muestra ([`hold`]). `kind` distingue un chat de la sala o
   * el equipo en que se convierte: la pestaña es la misma, pero es otro chat.
   */
  get(id: string, blank: () => ChatState, opening: () => ServerOpening, kind = "chat"): ServerChat {
    let chat = this.chats.get(id);
    if (!chat || chat.kind !== kind) { chat = new ServerChat(id, kind, blank(), opening, this.link); this.chats.set(id, chat); }
    return chat;
  }

  has(id: string): boolean { return this.chats.has(id); }

  /** Alguien lo muestra. Al soltarlo el último, se cierra también en el servidor. */
  hold(chat: ServerChat): () => void {
    this.chats.set(chat.id, chat);
    if (!chat.holders++) void chat.connect().catch(() => undefined);
    let held = true;
    return () => {
      if (!held) return;
      held = false;
      chat.holders--;
      // Al cambiar de sitio en la ventana se suelta y se vuelve a tomar en el mismo momento.
      setTimeout(() => {
        if (chat.holders || this.chats.get(chat.id) !== chat) return;
        this.chats.delete(chat.id);
        chat.leave();
        this.close(chat.id);
      });
    };
  }

  close(id: string): void { void this.link.call("chat.close", { chat: id }).catch(() => undefined); }

  receive(patch: ServerPatch): void { this.chats.get(patch.chat)?.receive(patch); }

  private held(): ServerChat[] { return [...this.chats.values()].filter(chat => chat.holders); }

  /** Hay otra conexión: los que se muestran se vuelven a seguir por ella. */
  reconnect(): void { for (const chat of this.held()) void chat.connect().catch(() => undefined); }

  lost(reason: string): void { for (const chat of this.held()) chat.fail(reason); }
}

/**
 * Las pestañas que hay que mostrar al volver, y los chats del servidor que sobran. `restore`: la persona
 * quiere recuperar lo que dejó abierto; si no, solo quedan los que siguen trabajando.
 */
export function mergeAway(tabs: readonly PersistedTab[], away: Away | null, restore: boolean): { tabs: PersistedTab[]; close: string[] } {
  if (!away) return { tabs: restore ? [...tabs] : [], close: [] };
  const chats = new Map(away.chats.flatMap(chat => chat.id ? [[chat.id, chat] as const] : []));
  const keep = (id: string | undefined): boolean => restore || (!!id && away.working.includes(id));
  const closed = new Set(away.closed);
  const known = tabs.filter(tab => keep(tab.id) && !(tab.id && closed.has(tab.id))).map(tab => {
    const chat = tab.id ? chats.get(tab.id) : undefined;
    return chat ? { ...tab, subtitle: chat.subtitle || tab.subtitle, conversationId: chat.conversationId ?? tab.conversationId,
      chatMode: chat.chatMode, chatModel: chat.chatModel, chatEffort: chat.chatEffort,
      // Una sala o un equipo siguió avanzando allí: lo que guardó la ventana es más viejo.
      ...(chat.agentRoom ? { agentRoom: chat.agentRoom } : {}), ...(chat.agentTeam ? { agentTeam: chat.agentTeam } : {}) } : tab;
  });
  const ids = new Set(tabs.map(tab => tab.id));
  const opened = [...chats.values()].filter(chat => !ids.has(chat.id) && keep(chat.id));
  return { tabs: [...known, ...opened], close: [...chats.keys()].filter(id => !keep(id)) };
}
