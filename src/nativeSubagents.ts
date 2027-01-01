import { list, record, text, type Json } from "./chatState";

export type NativeStatus = "starting" | "running" | "waiting" | "idle" | "completed" | "failed" | "interrupted" | "unknown";

export type NativeEntry = {
  id: string;
  kind: "assistant" | "message" | "activity";
  text: string;
  at?: number;
};

export type NativeChild = {
  id: string;
  parent: string;
  title: string;
  prompt: string;
  status: NativeStatus;
  historical: boolean;
  entries: NativeEntry[];
  transcriptId?: string;
  run?: string;
  turn?: string;
};

const EMPTY: readonly NativeChild[] = [];
const MAX_CHILDREN = 64;
const MAX_ENTRIES = 100;
const MAX_TEXT = 4000;
const STATUS_EVENT: Partial<Record<NativeStatus, string>> = {
  running: "Trabajo iniciado", waiting: "Espera una respuesta", idle: "Trabajo en reposo",
  completed: "Trabajo completado", failed: "El proveedor informó un fallo", interrupted: "Trabajo interrumpido",
};

function title(prompt: string, fallback: string): string {
  return prompt.trim().split("\n", 1)[0].slice(0, 100) || fallback;
}

function terminal(status: unknown): NativeStatus | undefined {
  switch (status) {
    case "completed": return "completed";
    case "failed": case "errored": case "error": return "failed";
    case "interrupted": case "cancelled": case "canceled": case "killed": case "stopped": case "shutdown": return "interrupted";
    default: return undefined;
  }
}

function blocks(value: unknown): Json[] {
  return list(value).flatMap(raw => {
    const block = record(raw);
    return block ? [block] : [];
  });
}

function body(value: unknown): string {
  return text(value) || blocks(value).filter(block => block.type === "text").map(block => text(block.text)).join("\n");
}

export type NativeHistoryPage = { entries: NativeEntry[]; nextCursor?: string };
type Reader = (child: NativeChild, cursor?: string) => Promise<NativeHistoryPage>;

export class NativeSubagents {
  private root = "";
  private children = new Map<string, NativeChild>();
  private links = new Map<string, string>();
  private listeners = new Set<() => void>();
  private snapshot = EMPTY;
  private reader?: Reader;
  private team: ReadonlyMap<string, NativeStatus> = new Map();
  private pendingClaude = new Map<string, Json>();
  private earlyCodex = new Map<string, Json[]>();
  private acpLive = new Set<string>();
  private acpChunks = new Set<string>();
  private sequence = 0;
  private pendingSave: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly tab: string) {}

  getSnapshot = (): readonly NativeChild[] => this.snapshot;
  getTeamSnapshot = (): ReadonlyMap<string, NativeStatus> => this.team;
  setTeamSnapshot(next: ReadonlyMap<string, NativeStatus>): void {
    if (next.size === this.team.size && [...next].every(([id, status]) => this.team.get(id) === status)) return;
    this.team = next;
    this.listeners.forEach(listener => listener());
  }
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  private publish(): void {
    this.snapshot = this.children.size ? [...this.children.values()] : EMPTY;
    this.listeners.forEach(listener => listener());
    if (!this.root || typeof window === "undefined" || this.pendingSave) return;
    this.pendingSave = setTimeout(() => { this.pendingSave = undefined; this.save(); }, 500);
  }

  private get storageKey(): string { return "trex:native-subagents:" + this.tab; }

  private save(): void {
    if (typeof window === "undefined") return;
    try {
      if (!this.root || !this.children.size) { window.localStorage.removeItem(this.storageKey); return; }
      const children = this.snapshot.slice(-MAX_CHILDREN).map(child => ({
        ...child,
        historical: true,
        status: terminal(child.status) ?? "unknown",
        prompt: "",
        entries: [],
      }));
      window.localStorage.setItem(this.storageKey, JSON.stringify({ root: this.root, children, links: [...this.links].slice(-MAX_CHILDREN) }));
    } catch { /* The provider history is still available if local storage cannot be written. */ }
  }

  get rootId(): string { return this.root; }

  has(id: string): boolean { return this.children.has(id); }
  resolve(id: string): string { return this.links.get(id) ?? id; }
  isAcpLive(id: string): boolean { return this.acpLive.has(id); }
  setReader(reader: Reader | undefined): void { this.reader = reader; }
  canRead(child: NativeChild): boolean { return !!this.reader && !!child.transcriptId; }
  async read(child: NativeChild, cursor?: string): Promise<NativeHistoryPage> {
    if (!this.reader || this.children.get(child.id)?.transcriptId !== child.transcriptId || !child.transcriptId) return { entries: [] };
    return this.reader(child, cursor);
  }

  bind(root: string): void {
    if (!root || root === this.root) return;
    this.root = root;
    this.children.clear();
    this.acpLive.clear();
    this.acpChunks.clear();
    this.links.clear();
    this.pendingClaude.clear();
    this.earlyCodex.clear();
    if (typeof window !== "undefined") {
      try {
        const cached = JSON.parse(window.localStorage.getItem(this.storageKey) ?? "null") as { root?: string; children?: NativeChild[]; links?: [string, string][] } | null;
        if (cached?.root === root && Array.isArray(cached.children)) {
          for (const child of cached.children.slice(-MAX_CHILDREN)) {
            if (typeof child?.id !== "string" || typeof child.parent !== "string" || !Array.isArray(child.entries)) continue;
            this.children.set(child.id, { ...child, historical: true, status: terminal(child.status) ?? "unknown" });
          }
          if (Array.isArray(cached.links)) for (const pair of cached.links) {
            if (Array.isArray(pair) && typeof pair[0] === "string" && typeof pair[1] === "string" && this.children.has(pair[1])) this.links.set(...pair);
          }
        }
      } catch { /* An unreadable cache does not prevent provider recovery. */ }
    }
    this.publish();
  }

  /** Los lleva el servidor de este equipo: aquí solo se muestran, y su historial lo guarda él. */
  mirror(children: readonly NativeChild[]): void {
    if (!children.length && !this.children.size) return;
    this.children = new Map(children.map(child => [child.id, child]));
    this.snapshot = children.length ? children : EMPTY;
    this.listeners.forEach(listener => listener());
  }

  disconnected(): void {
    this.acpLive.clear();
    this.acpChunks.clear();
    for (const [id, child] of this.children) {
      this.children.set(id, { ...child, historical: true,
        status: terminal(child.status) ?? "unknown" });
    }
    this.earlyCodex.clear();
    this.pendingClaude.clear();
    this.publish();
  }

  reset(): void {
    this.root = "";
    this.acpLive.clear();
    this.acpChunks.clear();
    this.children.clear();
    this.links.clear();
    this.earlyCodex.clear();
    this.pendingClaude.clear();
    this.save();
    this.publish();
  }

  private patch(id: string, props: Partial<NativeChild>, historical = false): void {
    if (!id || id.length > 256 || id === this.root) return;
    const prev = this.children.get(id);
    if (historical && prev && !prev.historical) {
      this.children.set(id, { ...prev, transcriptId: prev.transcriptId ?? props.transcriptId });
    } else {
      if (!prev && this.children.size >= MAX_CHILDREN) return;
      this.children.set(id, {
        id, parent: this.root, title: "Subagente", prompt: "", status: "unknown", entries: [],
        ...prev, ...props, historical,
      });
    }
    const current = this.children.get(id)!;
    const message = props.status && STATUS_EVENT[props.status];
    if (message && current.status === props.status && current.status !== prev?.status) {
      this.entry(id, {
        id: "state:" + Date.now() + ":" + ++this.sequence,
        kind: "activity", text: message, at: historical ? undefined : Date.now(),
      });
      return;
    }
    this.publish();
  }

  private entry(id: string, row: NativeEntry, append = false): void {
    const child = this.children.get(id);
    if (!child || !row.text) return;
    const entries = [...child.entries];
    const index = entries.findIndex(value => value.id === row.id && value.kind === row.kind);
    const old = entries[index];
    const next = { ...row, at: row.at ?? (child.historical ? undefined : Date.now()), text: ((append && old ? old.text : "") + row.text).slice(0, MAX_TEXT) };
    if (index >= 0) entries[index] = { ...next, at: old.at ?? next.at };
    else entries.push(next);
    this.children.set(id, { ...child, entries: entries.slice(-MAX_ENTRIES) });
    this.publish();
  }

  codex(message: Json, historical = false): void {
    const method = text(message.method), params = record(message.params);
    if (!params) return;
    if (method === "thread/started") { this.codexThread(params.thread, historical); return; }
    const thread = text(params.threadId), item = record(params.item), id = text(item?.id);
    if (!thread || !this.root) return;
    if (thread !== this.root && !this.has(thread)) {
      if (!historical && ["turn/started", "turn/completed", "item/started", "item/completed", "item/agentMessage/delta"].includes(method)
        && (this.earlyCodex.has(thread) || this.earlyCodex.size < 16)) {
        const pending = this.earlyCodex.get(thread) ?? [];
        if (pending.length < 20) this.earlyCodex.set(thread, [...pending, message]);
      }
      return;
    }
    if (item?.type === "subAgentActivity") {
      const receiver = text(item.agentThreadId);
      const status = terminal(item.kind) ?? (!historical && item.kind === "started" ? "running" : undefined);
      if (receiver !== thread && (item.kind === "started" || this.has(receiver))) {
        this.patch(receiver, { parent: this.children.get(receiver)?.parent ?? thread, transcriptId: receiver,
          ...(!this.has(receiver) && text(item.agentPath) ? { title: title(text(item.agentPath), "Subagente Codex") } : {}),
          ...(status ? { status } : {}),
        }, historical);
        this.flushCodex(receiver);
      }
    }
    if (item?.type === "collabAgentToolCall" && (method === "item/started" || method === "item/completed")) {
      const spawn = ["spawnAgent", "spawn_agent"].includes(text(item.tool));
      const prompt = text(item.prompt).slice(0, MAX_TEXT);
      const receivers = list(item.receiverThreadIds).map(text).filter(Boolean);
      const states = record(item.agentsStates);
      const placeholder = "codex-call:" + id;
      if (spawn && !receivers.length && id && !this.links.has(placeholder)) {
        const outcome = terminal(item.status);
        const status = outcome === "failed" || outcome === "interrupted" ? outcome
          : historical || method === "item/completed" ? "unknown" : "starting";
        this.patch(placeholder, { parent: thread, prompt, title: title(prompt, "Subagente Codex"), status }, historical);
      }
      for (const receiver of receivers) {
        if (receiver === thread || receiver === this.root) continue;
        if (spawn) {
          const ref = blocks(item.receiverAgents).find(value => value.threadId === receiver);
          if (id) this.links.set(placeholder, receiver);
          this.children.delete(placeholder);
          this.patch(receiver, { parent: this.children.get(receiver)?.parent ?? thread, transcriptId: receiver,
            ...(prompt ? { prompt, title: title(prompt, "Subagente Codex") } : {}),
            ...(text(ref?.agentNickname) && !prompt ? { title: text(ref?.agentNickname) } : {}) }, historical);
        }
        const state = record(states?.[receiver]), status = terminal(state?.status)
          ?? (!historical && state?.status === "running" ? "running" : undefined)
          ?? (!historical && state?.status === "pendingInit" ? "starting" : undefined);
        if (this.has(receiver) && status) this.patch(receiver, { status }, historical);
        this.entry(receiver, { id, kind: "assistant", text: text(state?.message) });
        this.flushCodex(receiver);
      }
    }
    if (thread === this.root || !this.has(thread)) return;
    const turn = record(params.turn), turnId = text(turn?.id ?? params.turnId);
    const child = this.children.get(thread)!;
    if (method === "turn/started" && !historical && (!turnId || child.turn !== turnId)) {
      this.patch(thread, { turn: turnId, status: "running" });
    }
    if (method === "turn/completed" && (historical || !child.turn || !turnId || child.turn === turnId)) {
      const status = terminal(turn?.status);
      if (status) this.patch(thread, { turn: turnId, status }, historical);
    }
    if (method === "thread/status/changed" && !historical) {
      const status = record(params.status);
      if (status?.type === "active") {
        const flags = list(status.activeFlags);
        this.patch(thread, { status: flags.some(flag => ["waitingOnApproval", "waitingOnUserInput"].includes(text(flag))) ? "waiting" : "running" });
      } else if (status?.type === "idle" || status?.type === "notLoaded") {
        if (!terminal(child.status)) this.patch(thread, { status: status.type === "idle" ? "idle" : "unknown" });
      } else if (status?.type === "systemError") this.patch(thread, { status: "failed" });
    }
    if (method === "item/agentMessage/delta") this.entry(thread, { id: text(params.itemId), kind: "assistant", text: text(params.delta) }, true);
    if (item && method === "item/completed" && item.type === "agentMessage") this.entry(thread, { id, kind: "assistant", text: text(item.text) });
    if (item && method === "item/started") {
      this.entry(thread, { id, kind: "activity", text: codexActivity(item) });
    }
    if (method === "turn/plan/updated") {
      this.entry(thread, { id: "plan:" + turnId, kind: "activity",
        text: blocks(params.plan).map(step => text(step.step) + " · " + text(step.status)).join("\n") });
    }
  }

  private flushCodex(id: string): void {
    const early = this.earlyCodex.get(id) ?? [];
    this.earlyCodex.delete(id);
    early.forEach(event => this.codex(event));
  }

  codexThread(raw: unknown, historical = false): void {
    const thread = record(raw);
    const source = record(record(record(thread?.source)?.subAgent)?.thread_spawn);
    const parent = text(thread?.parentThreadId ?? source?.parent_thread_id);
    const id = text(thread?.id);
    if (!id || !parent || (parent !== this.root && !this.has(parent)) || id === parent || id === this.root) return;
    const previous = this.children.get(id);
    if (previous && previous.parent !== parent) return;
    const prompt = text(thread?.preview);
    const label = text(thread?.name) || text(thread?.agentNickname) || text(source?.agent_nickname);
    const current = record(thread?.status);
    this.patch(id, { parent, transcriptId: id,
      ...(!previous?.prompt && prompt ? { prompt: prompt.slice(0, MAX_TEXT) } : {}),
      ...(!previous || previous.title === "Subagente" ? { title: title(label || prompt, "Subagente Codex") } : {}),
      ...(!historical && current?.type === "active" ? { status: "running" } : {}),
    }, historical);
    this.flushCodex(id);
  }

  codexHistory(turns: unknown[], thread = this.root): void {
    for (const turn of blocks(turns)) {
      for (const item of blocks(turn.items)) this.codex({ method: "item/completed", params: { threadId: thread, turnId: turn.id, item } }, true);
      if (thread !== this.root) this.codex({ method: "turn/completed", params: { threadId: thread, turn } }, true);
    }
  }

  private claudeChild(call: string): string { return this.links.get(call) ?? call; }

  claude(event: Json, historical = false): void {
    if (!this.root) return;
    const session = text(event.session_id);
    if (session && session !== this.root) return;
    const parentCall = text(event.parent_tool_use_id);
    let childId = this.claudeChild(parentCall) || text(event.agent_id);
    const message = record(event.message), subtype = text(event.subtype);
    if (event.type === "system" && subtype === "background_tasks_changed" && !historical) {
      const tasks = blocks(event.tasks).filter(task => task.task_type === "local_agent" && !task.ambient);
      for (const task of tasks) this.claude({ ...task, type: "system", subtype: "task_started" });
      return;
    }
    if (event.type === "system" && text(event.task_id)) {
      const id = text(event.task_id), call = text(event.tool_use_id);
      const linked = this.claudeChild(call) || this.snapshot.find(child => child.transcriptId === id)?.id || "";
      if (event.ambient || (event.task_type && event.task_type !== "local_agent")) return;
      if (subtype !== "task_started" && !this.has(id) && !this.has(linked)) {
        if (this.pendingClaude.size < MAX_CHILDREN) this.pendingClaude.set(id, event);
        return;
      }
      if (!this.has(id) && !this.has(linked) && event.task_type !== "local_agent") return;
      const prev = this.children.get(id) ?? this.children.get(linked);
      const run = text(event.run_id);
      if (run && prev?.run && run < prev.run) return;
      if (linked && linked !== id) {
        if (call) this.links.set(call, id);
        this.links.set(linked, id);
        for (const [key, value] of this.links) if (value === linked) this.links.set(key, id);
        this.children.delete(linked);
      }
      const description = text(event.description);
      const status = terminal(record(event.patch)?.status ?? event.status);
      this.patch(id, { ...(prev ? { ...prev, id } : {}), transcriptId: id,
        parent: this.claudeChild(text(event.parent_task_id)) || prev?.parent || this.root,
        ...(description && !prev?.prompt ? { title: title(description, "Subagente Claude"), prompt: description.slice(0, MAX_TEXT) } : {}),
        ...(run ? { run } : {}),
        ...(status ? { status } : subtype === "task_started" && (!prev || !terminal(prev.status) || (run && run !== prev.run)) ? { status: "running" } : {}),
      }, historical);
      const usage = record(event.usage);
      const summary = [text(event.summary), text(event.last_tool_name),
        typeof usage?.tool_uses === "number" ? usage.tool_uses + " usos de herramientas" : "",
      ].filter(Boolean).join(" · ");
      this.entry(id, { id: text(event.uuid) || subtype + ":" + summary, kind: subtype === "task_notification" ? "assistant" : "activity", text: summary });
      const pending = this.pendingClaude.get(id);
      if (pending) { this.pendingClaude.delete(id); this.claude(pending, historical); }
      return;
    }
    if (childId && !this.has(childId)) childId = "";
    const observed = this.children.get(childId);
    if (!historical && event.type === "assistant" && observed && ["starting", "unknown"].includes(observed.status)) {
      this.patch(childId, { status: "running" });
    }
    if (childId && event.type === "stream_event") {
      const stream = record(event.event), current = this.children.get(childId)!;
      if (stream?.type === "message_start") {
        this.patch(childId, { turn: text(record(stream.message)?.id) || text(event.uuid) || current.turn, status: "running" });
      } else if (stream?.type === "content_block_delta" && current.turn) {
        const delta = record(stream.delta);
        if (delta?.type === "text_delta") this.entry(childId, { id: current.turn + ":" + String(stream.index), kind: "assistant", text: text(delta.text) }, true);
      }
    }
    if (event.type === "assistant" || event.type === "user") {
      const entries = blocks(message?.content);
      entries.forEach((block, index) => {
        const id = text(block.id);
        if (block.type === "tool_use" && ["Task", "Agent"].includes(text(block.name)) && id && (!parentCall || childId)) {
          const input = record(block.input), prompt = text(input?.prompt).slice(0, MAX_TEXT);
          const existing = this.claudeChild(id);
          this.patch(existing, { parent: childId || this.root, title: title(text(input?.description) || prompt, "Subagente Claude"),
            prompt: prompt || text(input?.description).slice(0, MAX_TEXT),
            ...(!historical && !this.has(existing) ? { status: "starting" } : {}) }, historical);
        } else if (block.type === "tool_result") {
          const call = text(block.tool_use_id), linked = this.claudeChild(call), child = this.children.get(linked);
          if (!child) return;
          const result = body(block.content);
          const nativeId = text(event.agentId ?? record(event.toolUseResult)?.agentId) || (/\bagentId:\s*([a-z0-9_-]{1,128})\b/i.exec(result)?.[1] ?? child.transcriptId);
          if (nativeId && nativeId !== linked && this.has(nativeId)) {
            this.links.set(call, nativeId);
            this.children.delete(linked);
            this.publish();
          }
          const key = this.claudeChild(call);
          const resultStatus = terminal(event.agentStatus ?? record(event.toolUseResult)?.status ?? record(block.content)?.status);
          this.patch(key, { transcriptId: nativeId,
            ...(block.is_error === true ? { status: "failed" } : resultStatus ? { status: resultStatus } : {}) }, historical);
          if (!/\basync_launched\b/.test(result)) this.entry(key, { id: "result:" + call, kind: "assistant", text: result });
        } else if (childId && block.type === "tool_use") {
          this.entry(childId, { id, kind: "activity", text: text(block.name) });
        } else if (childId && block.type === "text" && event.type === "assistant") {
          this.entry(childId, { id: (text(message?.id ?? event.uuid) || "message") + ":" + index, kind: "assistant", text: text(block.text) });
        }
      });
    }
  }

  acp(session: string, update: Json, historical: boolean): boolean {
    const type = text(update.sessionUpdate);
    if (!this.root) return false;
    if (type === "subagent_update") {
      if (session !== this.root && !this.has(session)) return true;
      const id = text(update.sessionId), prior = this.children.get(id);
      if (!id || id === session || (prior && prior.parent !== session)) return true;
      const state = record(update.state);
      let status: NativeStatus | undefined;
      if (state?.state === "running") status = "running";
      if (state?.state === "requires_action") status = "waiting";
      if (state?.state === "idle") status = terminal(state.stopReason) ?? (state.stopReason === "end_turn" ? "completed" : "idle");
      if (state?.state === "unknown" || update.state === null) status = "unknown";
      if (historical && status && !terminal(status)) status = "unknown";
      this.patch(id, { parent: session, ...(status ? { status } : {}),
        ...(typeof update.title === "string" ? { title: title(update.title, "Subagente Antigravity") } : {}),
        ...(typeof update.description === "string" ? { prompt: update.description.slice(0, MAX_TEXT) } : {}),
      }, historical);
      if (!historical && this.has(id)) this.acpLive.add(id);
      return true;
    }
    if (session === this.root && ["tool_call", "tool_call_update"].includes(type)) {
      const metadata = record(record(update._meta)?.antigravity);
      const name = text(metadata?.toolName ?? metadata?.name ?? update.toolName ?? update.name ?? update.title);
      const id = "acp-call:" + text(update.toolCallId);
      const sessionRef = blocks(update.content).find(part => part.type === "session");
      const receiver = text(sessionRef?.sessionId);
      if (receiver && this.has(receiver)) {
        this.links.set(id, receiver);
        this.children.delete(id);
        this.publish();
      }
      if (!this.links.has(id) && (name === "invoke_subagent" || this.has(id))) {
        const input = record(update.rawInput);
        const prompt = text(input?.prompt ?? input?.task);
        this.patch(id, {
          ...(prompt ? { title: title(prompt, "Subagente Antigravity"), prompt: prompt.slice(0, MAX_TEXT) } : {}),
          ...(update.status === "failed" ? { status: "failed" } : {}),
        }, historical);
        this.entry(id, { id, kind: "activity", text: "Invocación observada en el chat principal" });
      }
    }
    if (session === this.root || !this.has(session)) return false;
    if (type === "agent_message_chunk" || type === "session_message" || type === "session_message_chunk") {
      const id = text(update.messageId) || "acp-message";
      const key = JSON.stringify([session, id, type]);
      const chunk = type.endsWith("_chunk");
      const append = chunk && (!historical || this.acpChunks.has(key));
      if (historical && chunk && this.acpChunks.size < MAX_CHILDREN * MAX_ENTRIES) this.acpChunks.add(key);
      this.entry(session, { id, kind: type === "agent_message_chunk" ? "assistant" : "message",
        text: body(update.content) || text(record(update.content)?.text) }, append);
    }
    if (["tool_call", "tool_call_update"].includes(type)) {
      const label = text(update.title) || text(update.kind) || "Herramienta";
      const status = text(update.status);
      this.entry(session, { id: text(update.toolCallId), kind: "activity", text: status ? label + " · " + status : label });
    }
    if (type === "plan") this.entry(session, { id: "plan", kind: "activity",
      text: blocks(update.entries).map(step => text(step.content) + " · " + text(step.status)).join("\n") });
    return true;
  }
}

export function codexActivity(item: Json): string {
  switch (item.type) {
    case "commandExecution": return text(item.command) || "Comando";
    case "fileChange": return "Cambios en archivos";
    case "mcpToolCall": case "dynamicToolCall": return text(item.tool) || "Herramienta";
    case "webSearch": return "Búsqueda web";
    default: return "";
  }
}

export function codexTranscript(turns: unknown[]): NativeEntry[] {
  return blocks(turns).flatMap(turn => blocks(turn.items).flatMap((item): NativeEntry[] => {
    const id = text(item.id);
    const message = item.type === "agentMessage" ? text(item.text) : item.type === "userMessage" ? body(item.content) : "";
    const activity = codexActivity(item);
    if (message) return [{ id, kind: item.type === "userMessage" ? "message" : "assistant", text: message.slice(0, MAX_TEXT) }];
    return activity ? [{ id, kind: "activity", text: activity.slice(0, MAX_TEXT) }] : [];
  })).slice(-MAX_ENTRIES);
}

export function claudeTranscript(entries: unknown[]): NativeEntry[] {
  return blocks(entries).flatMap(event => blocks(record(event.message)?.content).flatMap((block, index): NativeEntry[] => {
    const id = text(block.id) || text(event.uuid) + ":" + index;
    const at = Date.parse(text(event.timestamp)) || undefined;
    if (block.type === "text" && text(block.text)) return [{ id, at, kind: event.type === "assistant" ? "assistant" : "message", text: text(block.text).slice(0, MAX_TEXT) }];
    if (block.type === "tool_use") return [{ id, at, kind: "activity", text: text(block.name) }];
    return [];
  })).slice(-MAX_ENTRIES);
}

const stores = new Map<string, NativeSubagents>();

export function nativeSubagents(tab: string): NativeSubagents {
  let store = stores.get(tab);
  if (!store) { store = new NativeSubagents(tab); stores.set(tab, store); }
  return store;
}
