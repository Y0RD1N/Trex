import { invoke } from "@tauri-apps/api/core";
import type { ChatItem } from "./chatState";
import { sanitizeHandoffText } from "./handoff";
import { profileAccountDir } from "./conversations";
import type { LauncherProfile } from "./types";
import { localFilePath, baseName } from "./sharedFiles";

export type WorkspaceSection = "attention" | "search" | "files";
export type ChatLocation = {
  projectId: string; projectName: string; profileId: string; conversationId: string;
  sessionId: string; cwd: string; title: string;
};
export type Delivery = { path: string; label: string; capture: boolean };
export type MessageMatch = { location: ChatLocation; itemId: string; role: string; snippet: string; file?: Delivery };
export type ChatJump = { itemId: string; snippet: string; role: string; file?: Delivery };

export function sharedDeliveries(text: string, cwd: string): Delivery[] {
  const files = new Map<string, Delivery>();
  // Mismo formato de enlace local que se entrega en el hilo, incluidas rutas con espacios.
  for (const match of text.matchAll(/!?\[([^\]\n]+)\]\((?:<([^>\n]+)>|([^\s)]+))\)/g)) {
    const path = localFilePath(match[2] ?? match[3], cwd);
    if (path && /\.[a-z0-9]{1,12}$/i.test(path)) files.set(path, { path, label: match[1] || baseName(path), capture: false });
    if (files.size >= 30) break;
  }
  return [...files.values()];
}

export function indexChat(location: ChatLocation, items: readonly ChatItem[]): Promise<void> {
  const records = items.flatMap(item => {
    if (item.kind === "tool") {
      const files = item.artifacts?.filter(artifact => artifact.kind === "capture")
        .map(artifact => ({ path: artifact.id, label: "Captura de la sesión", capture: true }));
      return files?.length ? [{ id: item.id, text: "", files, role: "tool" }] : [];
    }
    if (item.kind !== "user" && (item.kind !== "text" || !item.final)) return [];
    const files = item.kind === "text" ? sharedDeliveries(item.text, location.cwd) : [];
    return [{ id: item.id, text: sanitizeHandoffText(item.text).slice(0, 8192), role: item.kind, files }];
  }).slice(-300);
  return records.length ? invoke("chat_workspace_index", { chat: { location, items: records } }) : Promise.resolve();
}

export const searchWorkspace = (query: string): Promise<MessageMatch[]> => invoke("chat_workspace_search", { query });
export async function searchHistory(query: string, profiles: readonly LauncherProfile[], projects: readonly {id: string; name: string; path: string}[], shell: string): Promise<MessageMatch[]> {
  const accounts = await Promise.all(profiles.filter(profile => profile.provider === "claude" || profile.provider === "codex")
    .map(async profile => ({ id: profile.id, provider: profile.provider, configDir: await profileAccountDir(profile, shell) })));
  return accounts.length ? invoke("chat_workspace_history", { query, profiles: accounts, projects }) : [];
}
export const workspaceDeliveries = (projectId: string): Promise<MessageMatch[]> => invoke("chat_workspace_files", { projectId });
