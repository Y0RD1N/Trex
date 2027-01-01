/**
 * Modo en tiempo real (Gemini Live): lo que la app hace cuando el modelo pide una
 * herramienta. La conexión y el audio viven en `crates/trex-voice/src/live.rs`; aquí solo
 * se ejecutan las acciones, por el mismo camino y con la misma validación que el modo
 * local (`voiceBrain.ts`). Sin Tauri ni React, para poder probarlo.
 */
import type { RemoteSession } from "./remoteProtocol";
import { describeSessions, matchProject, parseBrainReply, runBrainActions, summarySessions, type BrainDeps, type BrainProject, type BrainSession, type SummaryProject } from "./voiceBrain";
import type { VoiceChatDetail, VoiceWorkTarget } from "./voiceContext";

/** Lo que cuenta Rust de una llamada en curso (`voice://live`). */
export type VoiceLiveEvent =
  | { kind: "state"; state: "connecting" | "reconnecting" | "talking" | "ended"; reason?: string; error?: string; call?: number; firstWords?: string; durationSeconds?: number }
  | { kind: "idleWarning"; seconds: number }
  | { kind: "usage"; prompt: number; cached: number | null; output: number; thoughts: number; savedUsd?: number | null }
  | { kind: "notice" }
  | { kind: "heard"; text: string }
  | { kind: "said"; text: string }
  | { kind: "interrupted" }
  | { kind: "turn" };

export type VoiceToolRequest = { id: string; name: string; args: unknown; call: number };

/**
 * Alias estables de sesión durante la conversación. «s2» sigue apuntando al mismo chat
 * aunque una sesión nueva cambie el orden de la lista.
 */
export class SessionRefs {
  private byId = new Map<string, string>();
  private byRef = new Map<string, string>();

  refOf(id: string): string {
    let ref = this.byId.get(id);
    if (!ref) {
      ref = `s${this.byId.size + 1}`;
      this.byId.set(id, ref);
      this.byRef.set(ref, id);
    }
    return ref;
  }

  /** Alias → id real, en el formato que espera `runBrainActions`. */
  ids(): Map<string, string> { return new Map(this.byRef); }
  idOf(ref: string): string | undefined { return this.byRef.get(ref); }
}

/** Describe las sesiones abiertas con sus alias estables. */
export function liveSessions(
  sessions: RemoteSession[],
  refs: SessionRefs,
  now: number,
  primaryId: string | null = null,
): BrainSession[] {
  const described = describeSessions(sessions, now, primaryId);
  return described.sessions.map(session => ({ ...session, ref: refs.refOf(described.ids.get(session.ref) ?? session.ref) }));
}

export type LiveToolDeps = Omit<BrainDeps, "sessionIds"> & {
  coordination?: {
    directory: () => Record<string, unknown>;
    delegate: (tasks: unknown) => Record<string, unknown>;
    read: (input: Record<string, unknown>) => Record<string, unknown>;
    recall: (input: Record<string, unknown>) => Record<string, unknown>;
    search: (input: Record<string, unknown>) => Promise<Record<string, unknown>>;
  };
  activeProject: string | null;
  activeSession: string | null;
  sessions: () => BrainSession[];
  refs: SessionRefs;
  inspect: (target: VoiceWorkTarget) => Record<string, unknown>;
  summaryDetail: (ref: string) => VoiceChatDetail | null;
  /** Las consultas con detalle se responden sin ejecutar órdenes en el mismo turno. */
  reading: () => boolean;
  markReading: () => void;
  /** Commits de un proyecto en las últimas `hours` horas. */
  commits: (project: BrainProject, hours: number) => Promise<string[]>;
};

type ToolResult = Record<string, unknown>;

const status = (deps: LiveToolDeps): ToolResult => ({
  proyectos: deps.projects.map(project => project.name),
  proyecto_a_la_vista: deps.activeProject,
  sesion_a_la_vista: deps.activeSession,
  sesiones_abiertas: deps.sessions(),
  ...deps.coordination?.directory(),
});

/** Ejecuta una herramienta pedida por el modelo. Nunca lanza: un fallo vuelve como `error` para que lo diga. */
export async function runLiveTool(name: string, args: unknown, deps: LiveToolDeps): Promise<ToolResult> {
  try {
    const input = (args && typeof args === "object" ? args : {}) as Record<string, unknown>;
    if (name === "get_status") return status(deps);
    if (name === "delegate_tasks") {
      if (!deps.coordination) return { error: "La coordinación por voz está apagada." };
      if (deps.reading()) return { error: "Este turno es de consulta. Hace falta otra instrucción." };
      return deps.coordination.delegate(input.tasks);
    }
    if (name === "read_context" || name === "recall" || name === "search_chats") {
      if (!deps.coordination) return { error: "La coordinación por voz está apagada." };
      deps.markReading();
      if (name === "search_chats") return await deps.coordination.search(input);
      return name === "read_context" ? deps.coordination.read(input) : deps.coordination.recall(input);
    }
    if (deps.coordination && (name === "open_session" || name === "send_message")) {
      return { error: "Usa delegate_tasks con el destino exacto." };
    }
    if (name === "inspect_work") {
      deps.markReading();
      const [action] = parseBrainReply({ actions: [{ ...input, tool: name }] }).actions;
      return action?.tool === "inspect_work" ? deps.inspect({ session: action.session, project: action.project })
        : { error: "Indica un chat o un proyecto." };
    }
    if (name === "recent_work") {
      deps.markReading();
      const [action] = parseBrainReply({ actions: [{ tool: "summarize", hours: input.hours, project: input.project }] }).actions;
      if (!action || action.tool !== "summarize") return { error: "No entendí el periodo." };
      const only = action.project ? matchProject(action.project, deps.projects) : null;
      if (action.project && !only) return { error: `No encontré el proyecto ${action.project}.` };
      const sessions = deps.sessions();
      const projects: SummaryProject[] = await Promise.all((only ? [only] : deps.projects).map(async project => ({
        name: project.name,
        commits: (await deps.commits(project, action.hours)).slice(0, 25),
        sessions: summarySessions(sessions, project.id, deps.summaryDetail),
      })));
      return { horas: action.hours, proyectos: projects.filter(project => project.commits.length > 0 || project.sessions.length > 0) };
    }
    // El resto son las mismas acciones del modo local: pasan por su validación.
    const [action] = parseBrainReply({ actions: [{ ...input, tool: name }] }).actions;
    if (!action || action.tool === "summarize" || action.tool === "inspect_work") return { error: "Esa acción no existe o le faltan datos." };
    if (deps.reading()) return { error: "Este turno es de consulta. Las órdenes necesitan una instrucción nueva de la persona." };
    // Para que el alias de una sesión nueva exista aunque el modelo no haya pedido el estado.
    deps.sessions();
    const outcome = await runBrainActions([action], { ...deps, sessionIds: deps.refs.ids() });
    return outcome.problems.length ? { error: outcome.problems.join(" ") } : { ok: true };
  } catch (failure) {
    return { error: failure instanceof Error ? failure.message : String(failure) };
  }
}

/** Texto corto para el indicador: lo último que se dijo en la llamada. */
export function liveCaption(current: string, piece: string, max = 160): string {
  const joined = `${current}${piece}`.replace(/\s+/g, " ").trimStart();
  return joined.length > max ? `…${joined.slice(joined.length - max + 1)}` : joined;
}

/** Por qué terminó la llamada, en una frase para la persona; vacío si fue lo normal. */
export function liveEndMessage(event: Extract<VoiceLiveEvent, { kind: "state" }>): string {
  if (event.error) return event.error;
  if (event.reason === "stopped") return "Se interrumpió la captura de audio.";
  return event.reason === "idle" ? "La llamada se cerró por silencio." : "";
}

export function liveSummary(event: Extract<VoiceLiveEvent, { kind: "state" }>) {
  const seconds = event.durationSeconds;
  const duration = typeof seconds === "number" && Number.isSafeInteger(seconds) && seconds >= 0
    ? Math.floor(seconds / 60) + " min " + seconds % 60 + " s · " : "";
  const reason = event.error ? "Error de conexión o servicio" : event.reason === "idle" ? "Cierre por silencio"
    : event.reason === "hangup" ? "Cierre manual" : event.reason === "goodbye" ? "Despedida"
    : event.reason === "stopped" ? "Captura de audio interrumpida" : "Llamada finalizada";
  return duration + reason;
}
