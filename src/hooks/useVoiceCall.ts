/**
 * Modo llamada: conecta lo que oye el motor de voz con la app.
 *
 * Cada frase dirigida a trex (`voice://utterance`) se le pasa a Claude junto con el
 * estado de proyectos y sesiones; su respuesta se ejecuta sobre la app y se dice en
 * voz alta. Las frases se atienden de una en una. Con la voz apagada no llega ningún
 * evento y este hook no hace nada.
 */
import { useEffect, useRef, useSyncExternalStore } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { formatError } from "../api";
import { remoteBridge } from "../remoteBridge";
import type { Project } from "../types";
import type { VoiceUtterance } from "../voice";
import { VOICE_LIVE_EVENT, VOICE_TOOL_EVENT, VOICE_UTTERANCE_EVENT, voiceConversationEnd, voiceLiveToolResult } from "../voiceApi";
import { SessionRefs, liveCaption, liveEndMessage, liveSessions, runLiveTool, type LiveToolDeps, type VoiceLiveEvent, type VoiceToolRequest } from "../voiceLive";
import {
  BRAIN_SCHEMA, BRAIN_SYSTEM, SUMMARY_SCHEMA, SUMMARY_SYSTEM, WORK_SYSTEM, brainPrompt, isGoodbye, parseBrainReply, runBrainActions,
  spokenReply, summaryPrompt, summarySessions, workPrompt, type BrainExchange, type BrainProject, type SummaryProject,
} from "../voiceBrain";
import { inspectVoiceWork, type VoiceWorkFocus, type VoiceWorkTarget } from "../voiceContext";

/** Lo que el indicador enseña de la conversación en curso. */
export type VoiceCallState = {
  thinking: boolean;
  reply: string | null;
  /** Llamada en tiempo real en curso: lo último que dijo cada uno. */
  live: { state: "connecting" | "talking"; heard: string; said: string } | null;
};

let callState: VoiceCallState = { thinking: false, reply: null, live: null };
const listeners = new Set<() => void>();
function setCallState(next: VoiceCallState): void {
  callState = next;
  listeners.forEach(listener => listener());
}
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
export const useVoiceCallState = (): VoiceCallState => useSyncExternalStore(subscribe, () => callState);

type Options = {
  projects: Project[];
  activeProjectId: string | null;
  activeSessionId: string | null;
  selectProject: (projectId: string) => void;
  /** Abre una sesión con el asistente predeterminado y devuelve su id. */
  openSession: (projectId: string) => string | null;
};

const think = (system: string, prompt: string, schema: string): Promise<unknown> => invoke("voice_think", { system, prompt, schema });
const speak = (text: string): Promise<void> => invoke<void>("voice_speak", { text }).catch(() => undefined);
const wait = (ms: number) => new Promise<void>(resolve => window.setTimeout(resolve, ms));

function detailFromRef(refs: SessionRefs, ref: string) {
  const id = refs.idOf(ref);
  return id ? remoteBridge.voiceDetailOf(id) : null;
}

/** Una sesión recién abierta tarda un momento en montarse y apuntarse al puente. */
async function sessionReady(id: string): Promise<boolean> {
  for (let attempt = 0; attempt < 100; attempt++) {
    if (remoteBridge.has(id)) return true;
    await wait(150);
  }
  return false;
}

export function useVoiceCall(options: Options): void {
  const latest = useRef(options);
  latest.current = options;
  const history = useRef<BrainExchange[]>([]);
  const queue = useRef<Promise<void>>(Promise.resolve());

  useEffect(() => {
    if (!isTauri()) return;

    let localRefs = new SessionRefs();
    let localFocus: VoiceWorkFocus | null = null;
    let refs = new SessionRefs();
    let liveFocus: VoiceWorkFocus | null = null;
    let liveReading = false;
    let liveTurnEnded = false;

    function directory(references: SessionRefs) {
      const { activeSessionId } = latest.current;
      const sessions = liveSessions(remoteBridge.sessions(), references, Date.now(), activeSessionId);
      const activeSession = activeSessionId && remoteBridge.has(activeSessionId) ? references.refOf(activeSessionId) : null;
      return { sessions, activeSession };
    }

    function inspect(target: VoiceWorkTarget, references: SessionRefs, focus: VoiceWorkFocus | null, remember: (scope: VoiceWorkFocus) => void) {
      const { projects, activeProjectId, activeSessionId } = latest.current;
      const result = inspectVoiceWork(target, {
        projects, activeProjectId, activeSessionId, focus,
        ids: references.ids(), sessions: remoteBridge.sessions(), detailOf: id => remoteBridge.voiceDetailOf(id),
      });
      if (!result.focus) return { error: result.error };
      remember(result.focus);
      return { datos_de_la_consulta: result.result };
    }

    const say = async (command: string, reply: string, consulted = false): Promise<void> => {
      history.current = [...history.current, { you: command, trex: consulted ? "Consulté el trabajo." : reply }].slice(-4);
      const shown: VoiceCallState = { thinking: false, reply, live: null };
      setCallState(shown);
      await speak(reply);
      // La respuesta se queda un momento a la vista y luego el indicador vuelve a su estado normal.
      window.setTimeout(() => { if (callState === shown) setCallState({ thinking: false, reply: null, live: null }); }, 6000);
    };

    const summarize = async (hours: number, only: BrainProject | null, projects: BrainProject[]): Promise<string> => {
      const { sessions } = directory(localRefs);
      const data: SummaryProject[] = await Promise.all((only ? [only] : projects).map(async project => ({
        name: project.name,
        commits: await invoke<string[]>("voice_recent_commits", { cwd: project.path, hours }).catch(() => []),
        sessions: summarySessions(sessions, project.id, ref => detailFromRef(localRefs, ref)),
      })));
      const reply = await think(SUMMARY_SYSTEM, summaryPrompt(hours, data), SUMMARY_SCHEMA);
      const text = reply && typeof reply === "object" ? (reply as { say?: unknown }).say : null;
      return typeof text === "string" && text.trim() ? text.trim() : "No pude preparar el resumen.";
    };

    const attend = async (utterance: VoiceUtterance): Promise<void> => {
      if (utterance.wake) {
        localRefs = new SessionRefs();
        localFocus = null;
        history.current = [];
      }
      const command = utterance.command.trim();
      if (!command) { await say("", "Dime."); return; }
      if (isGoodbye(command)) {
        await say(command, "Vale.");
        localFocus = null;
        history.current = [];
        // Despedida: lo siguiente vuelve a necesitar «oye trex» y la esfera se va.
        await voiceConversationEnd().catch(() => undefined);
        return;
      }
      setCallState({ thinking: true, reply: null, live: null });
      try {
        const { projects, activeProjectId, selectProject, openSession } = latest.current;
        const brainProjects: BrainProject[] = projects.map(({ id, name, path }) => ({ id, name, path }));
        const { sessions, activeSession } = directory(localRefs);
        const reply = parseBrainReply(await think(BRAIN_SYSTEM, brainPrompt({
          now: new Date(), projects: brainProjects, sessions, activeSession, history: history.current, command,
          activeProject: projects.find(project => project.id === activeProjectId)?.name ?? null,
        }), BRAIN_SCHEMA));
        const inspection = reply.actions.find(action => action.tool === "inspect_work");
        if (inspection) {
          const work = inspect(inspection, localRefs, localFocus, scope => { localFocus = scope; });
          if (work.error) { await say(command, work.error, true); return; }
          const answer = await think(WORK_SYSTEM, workPrompt(command, work.datos_de_la_consulta), SUMMARY_SCHEMA) as { say?: unknown } | null;
          await say(command, typeof answer?.say === "string" && answer.say.trim() ? answer.say.trim()
            : "No pude preparar el estado del trabajo.", true);
          return;
        }
        const summaryAction = reply.actions.find(action => action.tool === "summarize");
        const actions = summaryAction ? [summaryAction] : reply.actions.filter(action => action.tool !== "inspect_work");
        const outcome = await runBrainActions(actions, {
          projects: brainProjects, sessionIds: localRefs.ids(), selectProject, openSession, sessionReady,
          send: (session, text) => remoteBridge.run(session, { kind: "send", text, files: [] }),
          interrupt: session => remoteBridge.run(session, { kind: "interrupt" }),
        });
        const summary = outcome.summarize ? await summarize(outcome.summarize.hours, outcome.summarize.project, brainProjects) : "";
        await say(command, spokenReply(summary || reply.say, outcome.problems) || "Hecho.", Boolean(summaryAction));
      } catch (failure) {
        await say(command, `No pude hacerlo. ${formatError(failure)}`);
      }
    };

    // --- Modo en tiempo real: Gemini pide herramientas y la app las ejecuta ---
    const liveDeps = (): LiveToolDeps => {
      const { projects, activeProjectId, selectProject, openSession } = latest.current;
      return {
        projects: projects.map(({ id, name, path }) => ({ id, name, path })),
        activeProject: projects.find(project => project.id === activeProjectId)?.name ?? null,
        activeSession: directory(refs).activeSession,
        refs,
        sessions: () => directory(refs).sessions,
        inspect: target => inspect(target, refs, liveFocus, scope => { liveFocus = scope; }),
        summaryDetail: ref => detailFromRef(refs, ref),
        reading: () => liveReading,
        markReading: () => { liveReading = true; },
        selectProject, openSession, sessionReady,
        send: (session, text) => remoteBridge.run(session, { kind: "send", text, files: [] }),
        interrupt: session => remoteBridge.run(session, { kind: "interrupt" }),
        commits: (project, hours) => invoke<string[]>("voice_recent_commits", { cwd: project.path, hours }).catch(() => []),
      };
    };

    const onLive = (event: VoiceLiveEvent): void => {
      const live = callState.live;
      if (event.kind === "state") {
        if (event.state === "ended") {
          const message = liveEndMessage(event);
          const shown: VoiceCallState = { thinking: false, reply: message || null, live: null };
          setCallState(shown);
          if (message) window.setTimeout(() => { if (callState === shown) setCallState({ thinking: false, reply: null, live: null }); }, 8000);
          return;
        }
        // Cada llamada empieza con alias de sesión nuevos.
        if (event.state === "connecting") {
          refs = new SessionRefs();
          liveFocus = null;
          liveReading = false;
          liveTurnEnded = false;
        }
        setCallState({ thinking: false, reply: null, live: { state: event.state, heard: live?.heard ?? "", said: live?.said ?? "" } });
      } else if (!live) {
        return;
      } else if (event.kind === "heard") {
        if (liveTurnEnded) {
          liveReading = false;
          liveTurnEnded = false;
        }
        // Al empezar a hablar la persona, lo que decía trex deja de estar a la vista.
        setCallState({ ...callState, live: { ...live, heard: liveCaption(live.said ? "" : live.heard, event.text), said: "" } });
      } else if (event.kind === "said") {
        setCallState({ ...callState, live: { ...live, said: liveCaption(live.said, event.text) } });
      } else if (event.kind === "turn" || event.kind === "interrupted") {
        liveTurnEnded = true;
        if (event.kind === "turn") setCallState({ ...callState, live: { ...live, heard: "" } });
      }
    };

    const unlisten = Promise.all([
      listen<VoiceUtterance>(VOICE_UTTERANCE_EVENT, event => {
        // De una en una: la siguiente frase espera a que termine la respuesta anterior.
        queue.current = queue.current.then(() => attend(event.payload)).catch(() => undefined);
      }),
      listen<VoiceLiveEvent>(VOICE_LIVE_EVENT, event => onLive(event.payload)),
      listen<VoiceToolRequest>(VOICE_TOOL_EVENT, event => {
        const { id, name, args } = event.payload;
        void runLiveTool(name, args, liveDeps()).then(result => voiceLiveToolResult(id, result)).catch(() => undefined);
      }),
    ]);
    return () => { void unlisten.then(list => list.forEach(stop => stop())); };
  }, []);
}
