import type { AgentTeam } from "./agentTeam";
import type { ChatState } from "./chatState";
import type { RemoteSession } from "./remoteProtocol";
import type { AgentProvider } from "./types";
import type { BrainProject } from "./voiceBrain";
import { sanitizeHandoffText } from "./handoff";

export type VoiceProfile = { id: string; name: string; provider: AgentProvider };
export type VoiceSnapshot = {
  state: ChatState;
  ready: boolean;
  pending?: string;
  team?: AgentTeam;
};
export type JobStatus = "sent" | "queued" | "accepted" | "running" | "needs" | "failed" | "interrupted" | "completed" | "uncertain";
export const jobLabel: Record<JobStatus, string> = {
  sent: "Enviando", queued: "En cola", accepted: "Aceptado", running: "En curso", needs: "Requiere atención",
  failed: "Falló", interrupted: "Interrumpido", completed: "Turno terminado", uncertain: "Sin confirmar",
};
export type VoiceJob = {
  id: number; session: string; project: string; provider: AgentProvider | "equipo";
  status: JobStatus; text: string; created: number; multiple: boolean;
};
type Watch = {
  job: VoiceJob; baseline: Set<string>; message?: string; waiting: boolean;
  evidence: string[]; teamRunning: boolean;
};
type Target = { session?: string; project: string; profile?: VoiceProfile; provider: VoiceJob["provider"]; text: string };
type Directory = {
  projects: BrainProject[]; profiles: VoiceProfile[]; sessions: RemoteSession[];
  resolve: (ref: string) => string | undefined;
  ref: (id: string) => string;
};
type Actions = {
  open: (project: string, profile: string) => string | null;
  ready: (id: string) => Promise<boolean>;
  snapshot: (id: string) => VoiceSnapshot | undefined;
  send: (id: string, text: string) => Promise<"queued" | "accepted">;
  changed: (job: VoiceJob) => void;
};
const terminal = (value: JobStatus) => ["completed", "interrupted", "failed", "uncertain"].includes(value);
const key = (value: string) => value.trim().toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");
const plain = (text: string) => sanitizeHandoffText(text).replace(/\s+/g, " ").slice(0, 180);

function destination(task: unknown, directory: Directory, snapshot: Actions["snapshot"]): Target {
  if (!task || typeof task !== "object" || Array.isArray(task)) throw new Error("Encargo inválido.");
  const data = task as Record<string, unknown>;
  for (const [name, value] of Object.entries(data)) {
    if (!["session", "project", "agent", "profile", "text"].includes(name) || typeof value !== "string") {
      throw new Error("El encargo contiene un parámetro inválido.");
    }
  }
  const field = (name: string) => ((data[name] ?? "") as string).trim();
  const text = field("text");
  if (text.length > 12000 || text.includes("\u0000")) throw new Error("La instrucción no es válida o es demasiado larga.");
  if (field("session")) {
    if (!text || field("project") || field("agent") || field("profile")) throw new Error("Usa solo el alias del chat y el texto.");
    const id = directory.resolve(field("session").toLowerCase());
    const session = directory.sessions.find(s => s.id === id);
    if (!session || session.status === "exited") throw new Error("El chat no está disponible. Actualiza el directorio.");
    const team = snapshot(session.id)?.team;
    if (team && (team.phase === "paused" || team.phase === "failed")) throw new Error("Reanuda el equipo en Trex antes de continuar.");
    return { project: session.project.id, session: session.id, text, provider: team ? "equipo" : session.provider };
  }
  const projects = directory.projects.filter(item => key(item.name) === key(field("project")));
  if (projects.length !== 1) throw new Error("Indica un proyecto exacto y sin ambigüedad.");
  const provider = key(field("agent")).replace(/[-_ ]/g, "").replace(/^trexcli$/, "trex").replace(/^claudecode$/, "claude");
  const profiles = directory.profiles.filter(profile => profile.provider === provider &&
    (!field("profile") || key(profile.name) === key(field("profile"))));
  if (!profiles.length) throw new Error("Ese agente o perfil de chat no está disponible. Consulta get_status.");
  if (profiles.length > 1) throw new Error("Hay varias cuentas. Pregunta cuál usar: " + profiles.map(p => plain(p.name)).join(", "));
  return { project: projects[0].id, profile: profiles[0], provider: profiles[0].provider, text };
}

/** El envío sobrevive a la llamada. Nunca se reintenta una entrega de resultado incierto. */
export class VoiceCoordinator {
  private next = 1;
  private watching = new Set<Watch>();
  private recent: VoiceJob[] = [];
  private issued = new Set<string>();
  private tails = new Map<string, Promise<void>>();
  constructor(private actions: Actions) {}

  newTurn() { this.issued.clear(); }

  endCall() {
    this.newTurn();
    this.recent = [];
  }

  belongsToCall(job: VoiceJob) { return this.recent.includes(job); }

  directory(directory: Directory) {
    const teams = directory.sessions.flatMap(session => {
      const team = this.actions.snapshot(session.id)?.team;
      return team ? [{ session: directory.ref(session.id), proyecto: plain(session.project.name), estado: team.phase,
        principal: team.master.agent.provider, miembros: team.workers.map(w => ({ agente: w.agent.provider, rol: w.role })) }] : [];
    });
    return {
      perfiles: directory.profiles.map(p => ({ agent: p.provider, profile: plain(p.name) })),
      equipos: teams,
      encargos: this.recent.slice(-12).reverse().map(job => ({ id:job.id, agent:job.provider, estado:jobLabel[job.status],
        session: directory.sessions.some(s => s.id === job.session) ? directory.ref(job.session) : null })),
    };
  }

  delegate(tasks: unknown, directory: Directory) {
    if (!Array.isArray(tasks) || !tasks.length || tasks.length > 8) throw new Error("Indica entre uno y ocho encargos.");
    // Validación de todo el lote antes de abrir la primera pestaña.
    const targets = tasks.map(value => destination(value, directory, this.actions.snapshot));
    const keys = targets.map(t => JSON.stringify([t.project, t.session, t.profile?.id, t.text]));
    if (new Set(keys).size !== keys.length || keys.some(k => this.issued.has(k))) {
      throw new Error("Hay una orden repetida. Consulta el estado antes de repetirla.");
    }
    if (this.watching.size + targets.length > 64) throw new Error("Hay demasiados encargos pendientes.");
    const results = targets.map((target, i) => {
      this.issued.add(keys[i]);
      let session: string | null;
      try { session = target.session ?? this.actions.open(target.project, target.profile!.id); }
      catch { return { error: "Apertura sin confirmar. Revisa el chat.", agent:target.provider }; }
      if (!session) return { error: "No se pudo abrir el chat.", agent:target.provider };
      const ref = directory.ref(session);
      if (!target.text) return { session: ref, agent:target.provider, estado:"Chat abierto sin enviar una orden" };
      const job: VoiceJob = { id:this.next++, session, project:target.project, provider:target.provider,
        created:Date.now(), text:target.text, status:"sent", multiple:targets.length > 1 };
      this.recent = [...this.recent.slice(-31), job];
      const watch: Watch = { job, baseline:new Set(), waiting:true, evidence:[], teamRunning:false };
      this.watching.add(watch);
      this.actions.changed(job);
      // Un chat recibe sus correcciones en orden. Los demás pueden arrancar en paralelo.
      const previous = this.tails.get(session) ?? Promise.resolve();
      const sending = previous.then(() => this.deliver(watch)).finally(() => {
        if (this.tails.get(session) === sending) this.tails.delete(session);
      });
      this.tails.set(session, sending);
      return { id:job.id, session:ref, agent:job.provider, estado:jobLabel[job.status] };
    });
    return { encargos:results };
  }

  private update(watch: Watch, status: JobStatus) {
    if (watch.job.status === status || !this.watching.has(watch)) return;
    watch.job.status = status;
    if (terminal(status)) this.watching.delete(watch);
    this.actions.changed(watch.job);
  }

  private async deliver(watch: Watch) {
    const { session, text } = watch.job;
    try {
      if (!await this.actions.ready(session)) { this.update(watch, "failed"); return; }
      const current = this.actions.snapshot(session);
      if (!current) { this.update(watch, "failed"); return; }
      watch.baseline = new Set(current.state.items.filter(item => item.kind === "user").map(item => item.id));
      watch.waiting = false;
      const receipt = await this.actions.send(session, text);
      if (watch.job.status === "sent") this.update(watch, receipt);
      this.observe(session);
    } catch {
      this.update(watch, "failed");
    }
  }

  observe(session: string) {
    for (const watch of this.watching) {
      if (watch.waiting || session !== watch.job.session) continue;
      const snapshot = this.actions.snapshot(session);
      if (!snapshot) { this.update(watch, "uncertain"); continue; }
      const { state, pending, team } = snapshot;
      const last = state.lastCompletion;
      if (!watch.message) {
        const item = state.items.slice(state.historyCount ?? 0).find(i => i.kind === "user" && !watch.baseline.has(i.id) &&
          (i.text === watch.job.text || i.text.split("\n\n").includes(watch.job.text)));
        if (item?.kind === "user") {
          watch.message = item.id;
          watch.evidence = item.fromQueue ? [...(state.activeMessageIds?.length ? state.activeMessageIds : state.pendingMessageIds)] : [item.id];
          watch.baseline.clear();
        }
      }
      const matched = last && last.messageIds.some(id => watch.evidence.includes(id));
      if (team && watch.message && team.phase === "running") watch.teamRunning = true;
      if (team && watch.teamRunning && team.phase === "completed") this.update(watch, "completed");
      else if (team && (team.phase === "failed" || team.phase === "paused")) this.update(watch, team.phase === "failed" ? "failed" : "interrupted");
      else if (!team && matched) this.update(watch, last.status);
      else if (state.process === "failed" || state.process === "exited") this.update(watch, "uncertain");
      else if (pending) this.update(watch, "needs");
      else if (watch.message && (watch.teamRunning || watch.evidence.some(id => state.pendingMessageIds.includes(id)))) {
        if (watch.job.status !== "sent") this.update(watch, "running");
      } else if (watch.job.status === "needs") this.update(watch, "queued");
    }
  }
}
