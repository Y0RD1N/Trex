import { sanitizeHandoffText } from "./handoff";
import type { VoiceJob } from "./voiceCoordinator";
import { jobLabel } from "./voiceCoordinator";
import type { VoiceLiveEvent } from "./voiceLive";
import type { RemoteSession } from "./remoteProtocol";

const OPTIONS = "trex.voice.options.v1";
const MEMORY = "trex.voice.topics.v1";
const retention = 14 * 86_400_000;
export const idleChoices = [0, 1, 5, 10, 15] as const;
export function idleMinutes(value: unknown) {
  return idleChoices.find(minutes => minutes === value) ?? 0;
}
type Preferences = { coordinate: boolean; remember: boolean; compact: boolean; idleMinutes: number };
type Topic = {
  at: number; project: string; session?: string; note: string;
  provider?: VoiceJob["provider"]; key?: string; state?: string; multiple?: boolean;
};
type Usage = Extract<VoiceLiveEvent, { kind: "usage" }>;
const clean = (value: string) => sanitizeHandoffText(value).replace(/\s+/g, " ").slice(0, 320);
const normalize = (value: string) => value.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");
const read = (key: string) => {
  try { return JSON.parse(localStorage.getItem(key) ?? "null"); }
  catch { return null; }
};

function options(): Preferences {
  const value = read(OPTIONS);
  return { coordinate: value?.coordinate === true, remember: value?.coordinate === true && value?.remember === true,
    compact: value?.compact === true, idleMinutes: idleMinutes(value?.idleMinutes) };
}

function recent(): Topic[] {
  const value = read(MEMORY);
  if (!Array.isArray(value)) return [];
  return value.filter(t => t && typeof t.note === "string" && typeof t.project === "string"
    && Number.isSafeInteger(t.at) && t.at >= Date.now() - retention && t.at <= Date.now()).slice(-40);
}

let prefs = options();
let topics = prefs.remember ? recent() : [];
// Expirar también al arrancar aunque no haya más llamadas.
try {
  if (topics.length) localStorage.setItem(MEMORY, JSON.stringify(topics));
  else localStorage.removeItem(MEMORY);
} catch { /* Un entorno sin almacenamiento conserva los ajustes de fábrica. */ }
let usage: Usage | null = null;
// Solo metadatos de la última llamada en esta ventana. No guardar audio ni transcripciones.
let callSummary = "";
const observers = new Set<() => void>();
const publish = () => observers.forEach(fn => fn());
export const subscribeVoice = (fn: () => void) => { observers.add(fn); return () => { observers.delete(fn); }; };
export const voiceOptions = () => prefs;
export const lastUsage = () => usage;
export const lastCall = () => callSummary;
export function updateLastCall(summary: string) { callSummary = summary; publish(); }
export function updateUsage(value: Usage | null) { usage = value; publish(); }
export const topicCount = () => topics.length;

export function clearTopics() {
  localStorage.removeItem(MEMORY);
  topics = [];
  publish();
}

export function configureVoice(options: Partial<Preferences>) {
  const next = { ...prefs, ...options };
  next.idleMinutes = idleMinutes(next.idleMinutes);
  if (!next.coordinate) next.remember = false;
  if (!next.remember) clearTopics();
  localStorage.setItem(OPTIONS, JSON.stringify(next));
  prefs = next;
  publish();
}

function save(topic: Topic) {
  if (!prefs.remember || !topic.note) return;
  // Los avisos de un encargo anterior no cambian el referente de «dile que siga».
  topics = topics.filter(t => t.at >= Date.now() - retention);
  const index = topic.key ? topics.findIndex(t => t.key === topic.key) : -1;
  if (index >= 0) topics[index] = topic;
  else topics = [...topics.slice(-39), topic];
  try { localStorage.setItem(MEMORY, JSON.stringify(topics)); }
  catch { /* Una cuota de disco no debe cortar la llamada ni repetir un encargo. */ }
  publish();
}

export function rememberTopic(text: string, project: string, session?: string) {
  if (prefs.remember && text.trim().length >= 6) save({ note:clean(text), at:Date.now(), project, session });
}

export function rememberJob(job: VoiceJob) {
  if (!prefs.remember) return;
  const key = job.created + "-" + job.id;
  // Borrar la memoria también olvida los trabajos que continúen en segundo plano.
  if (job.status !== "sent" && !topics.some(t => t.key === key)) return;
  save({ key, at:job.created, note:clean(job.text), session:job.session, project:job.project,
    provider:job.provider, state:jobLabel[job.status], multiple:job.multiple });
}

/** Resuelve «dile que continúe» sin incluir ni interpretar el contenido de otro chat. */
export function recentDestination(sessions: RemoteSession[], alias: (id: string) => string) {
  if (!prefs.remember) return null;
  const topic = [...topics].reverse().find(t => t.key && t.at >= Date.now() - retention);
  if (!topic || topic.multiple) return null;
  const open = sessions.find(s => s.id === topic.session && s.project.id === topic.project && s.status !== "exited"
    && (topic.provider === "equipo" || topic.provider === s.provider));
  return open ? { session:alias(open.id), proyecto:clean(open.project.name), agente:topic.provider } : null;
}

export function recallTopics(input: Record<string, unknown>, projects: {id:string;name:string}[],
  sessions: RemoteSession[], alias: (id: string) => string) {
  if (!prefs.remember) return { error:"La memoria entre llamadas está apagada." };
  const query = typeof input.query === "string" ? normalize(input.query).trim().slice(0, 80) : "";
  const days = input.daysAgo;
  if (days !== undefined && (typeof days !== "number" || !Number.isInteger(days) || days < 0 || days > 14)) {
    return { error:"Elige un día de las últimas dos semanas." };
  }
  const day = new Date();
  if (typeof days === "number") day.setDate(day.getDate() - days);
  const matches = topics.slice().reverse().flatMap(t => {
    const project = projects.find(p => p.id === t.project);
    if (!project || t.at < Date.now() - retention || (days !== undefined && new Date(t.at).toDateString() !== day.toDateString())) return [];
    const note = clean(t.note);
    if (!normalize([note,project.name,t.provider].join(" ")).includes(query)) return [];
    const open = sessions.find(s => s.id === t.session && s.project.id === t.project && s.status !== "exited"
      && (!t.provider || t.provider === "equipo" || s.provider === t.provider));
    return [{ fecha:new Date(t.at).toLocaleString("es"), proyecto:clean(project.name), tema:note,
      agente:t.provider, ultimo_estado:t.state, session:open ? alias(open.id) : null }];
  });
  return { recuerdos:matches.slice(0, 6) };
}
