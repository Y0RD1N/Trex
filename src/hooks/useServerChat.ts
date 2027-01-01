/**
 * Un chat que vive en el servidor de este equipo: la misma `ChatSession` que dan `useClaudeChat`, `useCodexChat`,
 * `useTrexChat` y `useAntigravityChat`, sin proceso aquí. La ventana pide y muestra; el trabajo sigue aunque se
 * cierre. Su protocolo, sus permisos y sus herramientas los lleva `crates/trex-engine`.
 */
import { useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { initialChatState, type ChatState } from "../chatState";
import { serverChats } from "../engine";
import { isGeneral } from "../general";
import { nativeSubagents, type NativeHistoryPage } from "../nativeSubagents";
import type { AgentWorkflow } from "../agentWorkflow";
import type { ServerChat, ServerGroup, ServerOpening, ServerView } from "../serverChat";
import { ServerSessions } from "../serverSession";
import type { AgentProvider } from "../types";
import type { ChatSession, ChatSessionOptions } from "./chatSession";

export type ServerChatOptions = ChatSessionOptions & {
  /** El de la pestaña. En una sala puede no ser el del agente que recibe los mensajes. */
  provider?: AgentProvider;
  projectId?: string;
  projectRoot?: string;
  projectName: string;
  profileId?: string | null;
  profileName?: string | null;
  sessionTitle?: string;
  workflow?: AgentWorkflow | null;
  onMessage: (message: string) => void;
};

/** La sala o el equipo de la pestaña, para abrirlo allí si todavía no está. */
export type ServerGroupOpening = Pick<ServerGroup, "field"> & { saved: { id: string } };

const opening = (options: ServerChatOptions, provider: AgentProvider, group?: ServerGroupOpening): ServerOpening => {
  const root = options.projectRoot ?? options.cwd;
  return {
    tab: {
      id: options.sessionId, projectId: options.projectId ?? "", kind: options.provider ?? provider, subtitle: options.sessionTitle ?? "",
      conversationId: options.conversationId, chatMode: options.mode, chatModel: options.model ?? null, chatEffort: options.effort ?? null,
      ...(options.cwd !== root ? { workspace: options.cwd } : {}), ...(options.workflow ? { workflow: options.workflow } : {}),
      ...(group ? { [group.field]: group.saved } : {}),
      launch: { profileId: options.profileId ?? null, profileName: options.profileName ?? null, command: options.command, args: options.args,
        shell: options.shell, launchMode: "arg", env: options.env },
    },
    project: !options.projectId || isGeneral(options.projectId) ? null : { id: options.projectId, name: options.projectName, path: root },
    fast: options.fast ?? null,
  };
};

/** Lo abre (o vuelve al que ya está) y lo sigue mientras alguien lo muestre. */
export function useServerView(options: ServerChatOptions, provider: AgentProvider, group?: ServerGroupOpening): { chat: ServerChat; view: ServerView; sessions: ServerSessions } {
  const { sessionId } = options;
  const latest = useRef({ options, group });
  latest.current = { options, group };
  const kind = group ? `${group.field}/${group.saved.id}` : "chat";
  const chat = useMemo(() => serverChats.get(sessionId, () => {
    const { mode, model, effort, fast } = latest.current.options;
    return initialChatState(mode, model, effort, fast);
  }, () => opening(latest.current.options, provider, latest.current.group), kind), [sessionId, provider, kind]);
  useEffect(() => serverChats.hold(chat), [chat]);
  const view = useSyncExternalStore(chat.subscribe, chat.getView);
  const sessions = useMemo(() => new ServerSessions(chat, message => latest.current.options.onMessage(message)), [chat]);

  // El chat carga su historial y arranca su asistente la primera vez que se mira.
  useEffect(() => { if (options.visible) void chat.show().catch(() => undefined); }, [chat, options.visible]);
  useEffect(() => { void chat.rename(options.sessionTitle ?? "").catch(() => undefined); }, [chat, options.sessionTitle]);
  return { chat, view, sessions };
}

export function useServerChat(options: ServerChatOptions, provider: AgentProvider): ChatSession {
  const { sessionId } = options;
  const { chat, view, sessions } = useServerView(options, provider);
  const latest = useRef(options);
  latest.current = options;
  const { state } = view;

  const process = useRef<ChatState["process"]>("starting");
  useEffect(() => {
    const before = process.current;
    process.current = state.process;
    if (before === state.process) return;
    if (state.process === "exited") latest.current.onExit(sessionId, state.exitCode);
    else if (state.process === "ready" || before === "exited") latest.current.onRunning(sessionId);
  }, [sessionId, state.process, state.exitCode]);

  // Los subagentes se muestran desde su propio almacén: el panel y la barra lateral lo leen de ahí.
  const subagents = nativeSubagents(sessionId);
  useEffect(() => { subagents.mirror(view.subagents); }, [subagents, view.subagents]);
  useEffect(() => {
    subagents.setReader((child, cursor) => chat.act<NativeHistoryPage>({ do: "readSubagent", id: child.id, cursor: cursor ?? null }));
    return () => subagents.setReader(undefined);
  }, [subagents, chat]);

  return sessions.session(view, provider);
}
