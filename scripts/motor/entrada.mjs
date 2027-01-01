/** Entrada del paquete: los mismos hooks que usa la ventana, abiertos sin ella. */
import { createHost } from "react";
import { useAntigravityChat } from "../../src/hooks/useAntigravityChat.ts";
import { useAgentRoom } from "../../src/hooks/useAgentRoom.ts";
import { TEAM_COMMANDS, teamMemberStatuses, useAgentTeam } from "../../src/hooks/useAgentTeam.ts";
import { useClaudeChat } from "../../src/hooks/useClaudeChat.ts";
import { useCodexChat } from "../../src/hooks/useCodexChat.ts";
import { useServerRoom } from "../../src/hooks/useServerRoom.ts";
import { useServerTeam } from "../../src/hooks/useServerTeam.ts";
import { useTrexChat } from "../../src/hooks/useTrexChat.ts";
import { serverChats } from "../../src/engine.ts";
import { dispatchQueuedMessage, INBOX_WAKE } from "../../src/messageQueue.ts";
import { nativeSubagents } from "../../src/nativeSubagents.ts";
import { openGroup } from "./miembro.mjs";

const HOOKS = { claude: useClaudeChat, codex: useCodexChat, antigravity: useAntigravityChat, trex: useTrexChat };

globalThis.engine = {
  INBOX_WAKE,
  /** `options` se lee en cada pasada: para cambiarlas basta con modificarlas y volver a ejecutar. */
  open: (provider, options) => createHost(() => HOOKS[provider]({ ...options })),
  /** Una sala o un equipo, con sesiones simuladas: `grupo.mjs`. */
  openGroup, useAgentRoom, useAgentTeam, TEAM_COMMANDS, teamMemberStatuses, dispatchQueuedMessage,
  /** Lo que la ventana muestra de un grupo que vive en el servidor: `ventana.mjs`. */
  openHook: createHost, useServerRoom, useServerTeam, serverChats,
  /** La ventana los mira aparte: no van en el estado del chat. */
  subagents: sessionId => nativeSubagents(sessionId).getSnapshot(),
};
