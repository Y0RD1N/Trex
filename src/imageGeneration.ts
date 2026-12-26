import type { AgentProvider, LauncherProfile, Settings } from "./types";
import type { BrowserConfig } from "./browser";
import { allowsAll, type ChatItem } from "./chatState";

/** A local capability scoped to this chat. Pass it through the adapter environment only. */
export type ImageBridge = BrowserConfig & { token: string };

export type ImagePreferences = {
  enabled: boolean;
  profileId: string;
  agents: AgentProvider[];
  confirm: "session" | "always";
  limit: number;
};
export const IMAGE_PROVIDERS: AgentProvider[] = ["codex", "claude", "antigravity", "trex"];
export function imagePreferences(raw?: unknown): ImagePreferences {
  const data = (raw && typeof raw === "object" ? raw : {}) as Partial<ImagePreferences>;
  const agents = data.agents;
  return {
    enabled: data.enabled === true,
    profileId: typeof data.profileId === "string" ? data.profileId : "",
    agents: IMAGE_PROVIDERS.filter(name => agents === undefined || (Array.isArray(agents) && agents.includes(name))),
    confirm: data.confirm === "always" ? "always" : "session",
    limit: Number.isInteger(data.limit) && data.limit! >= 1 && data.limit! <= 4 ? data.limit! : 1,
  };
}
export function imageProfile(settings: Settings): LauncherProfile | undefined {
  return settings.profiles.find(p => p.provider === "codex" && p.id === settings.imageGeneration?.profileId);
}
export const imageAccount = (profile: LauncherProfile) => ({
  id: profile.id, program: profile.command, configDir: profile.configDir,
});
export function imagesAllowed(settings: Settings, provider: AgentProvider, mode?: string | null): boolean {
  const prefs = settings.imageGeneration;
  return !!prefs?.enabled && prefs.agents.includes(provider) && !!imageProfile(settings)
    && !["plan","read-only","readOnly","readonly","observe"].includes(mode ?? "");
}

/** Only the active chat may grant full access. It is never a saved image preference. */
export function imageAccess(settings: Settings, provider: AgentProvider, mode: string, blocked: boolean) {
  if (blocked || !imagesAllowed(settings, provider, mode)) return "disabled";
  return allowsAll(mode) ? "full" : "confirm";
}

export type Photo = {
  id: string; path: string; preview: string; created: number; prompt: string;
  width: number; height: number; transparent: boolean; source: string | null;
};
export type ImageJob = {
  id: string; requestId: string; status: "approval" | "queued" | "running" | "completed" | "cancelled" | "failed";
  prompt: string; reference?: string; photos: Photo[]; error: string | null; count: number; transparent: boolean;
};
export type GenerationRequest = { prompt: string; count: number; transparent: boolean; reference?: string; requestId: string };
export const activeImageJob = (j: ImageJob) => j.status === "queued" || j.status === "running" || j.status === "approval";

/** Library files are named after the photo, so a path in a reply is enough to recognise one. */
export const libraryPhotoId = (path: string): string | null => /(?:^|[\\/])([\da-f]{64})\.png$/i.exec(path)?.[1].toLowerCase() ?? null;

/**
 * The item each job follows (-1 when the chat has none). A job asked by the agent
 * stays under its tool call. Any other stays after the item that was last when it
 * appeared: `spots` remembers it, so later messages go below the card.
 */
export function placeImageJobs(items: ChatItem[], jobs: ImageJob[], spots: Map<string, string>): Map<string, number> {
  const placed = new Map<string, number>();
  for (const job of jobs) {
    let index = items.findIndex(item => item.kind === "tool" && item.name.endsWith("generate_image") && item.input.requestId === job.requestId);
    const spot = spots.get(job.id);
    if (index < 0 && spot) index = items.findIndex(item => item.id === spot);
    // Without a call or a known spot (the history was rebuilt) it settles where the chat is now.
    // An empty spot means it was requested before the first message.
    if (index < 0 && spot !== "") index = items.length - 1;
    spots.set(job.id, items[index]?.id ?? "");
    placed.set(job.id, index);
  }
  return placed;
}
