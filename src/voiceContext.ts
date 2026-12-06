import { describeTool, type ChatState } from "./chatState";
import { sharedDeliveries } from "./chatWorkspace";
import type { ChatTask } from "./chatTasks";
import { sanitizeHandoffText } from "./handoff";
import { splitAttachedFiles } from "./imageReferences";
import { changeTurn, type ProjectRequest } from "./projectRequests";
import type { RemoteSession } from "./remoteProtocol";
import { baseName } from "./sharedFiles";
import { matchProject, type BrainProject } from "./voiceBrain";

const TURN_ITEMS = 80;
const PROJECT_CHATS = 6;

function excerpt(text: string, limit: number): string {
  const clean = sanitizeHandoffText(text).replace(/\s+/g, " ").trim();
  return clean.length > limit ? `${clean.slice(0, limit - 1)}…` : clean;
}

function fileLabels(paths: readonly string[]): string[] {
  return [...new Set(paths.map(path => excerpt(baseName(path), 100)).filter(Boolean))].slice(0, 8);
}

export function chatVoiceDetail(
  state: ChatState, cwd: string, tasks: readonly ChatTask[], observed: Record<string, string[]>,
  requests: readonly ProjectRequest[],
) {
  const recent = state.items.slice(-TURN_ITEMS);
  let requestIndex = (state.pendingTurns > 0 ? state.turnItemStart ?? state.items.length : state.items.length) - 1;
  while (requestIndex >= 0 && state.items[requestIndex]?.kind !== "user") requestIndex--;
  const request = state.items[requestIndex];
  const instruction = request?.kind === "user"
    ? excerpt(changeTurn(request.text)?.task ?? splitAttachedFiles(request.text).text, 700) || null
    : null;
  const turn = recent.slice(Math.max(0, requestIndex + 1 - (state.items.length - recent.length)));
  const newest = [...turn].reverse();
  const result = newest.find(item => item.kind === "text" && item.final && item.text.trim());
  const partial = state.pendingTurns > 0
    ? newest.find(item => item.kind === "text" && !item.final && item.text.trim()) : undefined;
  const files = result?.kind === "text" ? sharedDeliveries(result.text, cwd).map(file => file.path) : [];
  const lastTurn = [...recent].reverse().find(item => item.kind === "turn");
  const tools = turn.flatMap(item => {
    if (item.kind !== "tool") return [];
    const { icon, verb, target } = describeTool(item.name, item.input, cwd, item.status === "running");
    if (["todo", "question", "plan"].includes(icon)) return [];
    // Reconoce pruebas y compilaciones habituales sin pasar el comando al modelo.
    const checks = icon === "run" && /^(?:(?:npm|pnpm|yarn)\s+(?:run\s+)?test\b|cargo\s+(?:\+\S+\s+)?test\b|(?:node|bun)\s+--test\b|pytest\b|(?:go|dotnet)\s+test\b)/i.test(target.trim());
    const build = icon === "run" && /^(?:(?:npm|pnpm|yarn)\s+(?:run\s+)?build\b|cargo\s+(?:\+\S+\s+)?build\b|(?:go|dotnet)\s+build\b)/i.test(target.trim());
    return [{
      action: checks ? "Pruebas" : build ? "Compilación" : excerpt(verb, 60),
      file: icon === "read" || icon === "edit" ? fileLabels([target]).join(", ") || null : null,
      status: item.status,
    }];
  });
  const relevantTasks = [...tasks.filter(task => task.status !== "completed").slice(0, 8),
    ...tasks.filter(task => task.status === "completed").slice(-4)];
  const liveOrRecentRequests = requests.filter(request => request.kind === "change")
    .sort((a, b) => b.updatedAt - a.updatedAt).slice(0, 3);
  return {
    instruction,
    outcome: state.pendingTurns > 0 ? null : state.lastCompletion?.status ?? null,
    agentReport: result?.kind === "text" ? excerpt(result.text, 1_000) : null,
    partialReport: partial?.kind === "text" ? excerpt(partial.text, 400) : null,
    tasks: relevantTasks.map(task => ({ title: excerpt(task.title, 120), status: task.status, owner: excerpt(task.owner, 65) })),
    tasksCompleted: tasks.filter(task => task.status === "completed").length,
    tasksTotal: tasks.length,
    tools: [...tools.filter(tool => tool.status === "running").slice(-3),
      ...tools.filter(tool => tool.status !== "running").slice(-4)],
    observedFilesLastCompletedTurn: lastTurn ? fileLabels(observed[lastTurn.id.replace(/^history-/, "")] ?? []) : [],
    deliveries: fileLabels(files),
    delegated: liveOrRecentRequests.map(request => ({
      title: excerpt(request.chatTitle || request.toName, 100),
      instruction: excerpt(request.question, 200),
      status: request.status,
      report: request.report ? excerpt(request.report, 350) : null,
      deliveries: fileLabels(request.reportFile ? [request.reportFile] : []),
    })),
  };
}

export type VoiceChatDetail = ReturnType<typeof chatVoiceDetail>;
export type VoiceWorkTarget = { session: string | null; project: string | null };
export type VoiceWorkFocus = { sessionId: string } | { projectId: string };
export type VoiceWorkData = {
  projects: BrainProject[];
  sessions: RemoteSession[];
  ids: ReadonlyMap<string, string>;
  activeSessionId: string | null;
  activeProjectId: string | null;
  focus: VoiceWorkFocus | null;
  detailOf: (id: string) => VoiceChatDetail | null;
};

/** Lee la sesión o el proyecto recién elegidos, de nuevo en cada pregunta. */
export function inspectVoiceWork(target: VoiceWorkTarget, data: VoiceWorkData) {
  let scope: VoiceWorkFocus | null = data.focus;
  if (target.session) {
    const sessionId = data.ids.get(target.session.toLowerCase());
    if (!sessionId) return { error: "No encontré ese chat." };
    scope = { sessionId };
  } else if (target.project) {
    const project = matchProject(target.project, data.projects);
    if (!project) return { error: "No encontré ese proyecto." };
    scope = { projectId: project.id };
  } else if (!scope) {
    if (data.activeSessionId && data.sessions.some(session => session.id === data.activeSessionId)) scope = { sessionId: data.activeSessionId };
    else if (data.activeProjectId) scope = { projectId: data.activeProjectId };
  }
  if (!scope) return { error: "Indícame qué chat o proyecto quieres consultar." };

  const snapshot = (session: RemoteSession) => ({
    project: excerpt(session.project.name, 100),
    title: excerpt(session.title, 100),
    provider: session.provider,
    agent: excerpt(session.agent, 100),
    status: session.status,
    need: session.need ? { kind: session.need.kind,
      label: session.need.kind === "permission" ? null : excerpt(session.need.label, 150) } : null,
    updatedAt: session.updatedAt || null,
    detail: data.detailOf(session.id),
  });
  if ("sessionId" in scope) {
    const sessionId = scope.sessionId;
    const chat = data.sessions.find(session => session.id === sessionId);
    return chat ? { focus: scope, result: { scope: "chat", chats: [snapshot(chat)] } }
      : { error: "Ese chat ya no está abierto. Indícame cuál quieres consultar." };
  }
  const projectId = scope.projectId;
  const project = data.projects.find(candidate => candidate.id === projectId);
  if (!project) return { error: "Ese proyecto ya no está disponible." };
  const priority = { needs: 0, working: 1, idle: 2, exited: 3 };
  const chats = data.sessions.filter(session => session.project.id === projectId)
    .sort((a, b) => priority[a.status] - priority[b.status] || b.updatedAt - a.updatedAt);
  return { focus: scope, result: { scope: "project", project: excerpt(project.name, 100), openChats: chats.length,
    chats: chats.slice(0, PROJECT_CHATS).map(snapshot) } };
}
