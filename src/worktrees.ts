import { invoke } from "@tauri-apps/api/core";

export type WorktreeStatus = "active" | "locked" | "branchChanged" | "operation" | "ignored" | "dirty"
  | "integrated" | "pending" | "unknownBase" | "unavailable";
export type ManagedWorktree = { id: string; path: string; branch: string | null; base: string | null; status: WorktreeStatus };
export type WorktreeCleanup = { removed: string[]; warnings: string[] };
export const WORKTREES_CHANGED = "trex:worktrees-changed";

export const worktreeList = (project: string, openPaths: readonly string[]): Promise<ManagedWorktree[]> =>
  invoke("worktree_list", { project, openPaths });
export const worktreeCleanup = (projects: string[], openPaths: string[], github: boolean): Promise<WorktreeCleanup> =>
  invoke("worktree_cleanup", { projects, openPaths, github });
export async function availableWorktree(path: string | null | undefined): Promise<string | undefined> {
  return path && await invoke<boolean>("worktree_directory_available", { path }).catch(() => false) ? path : undefined;
}

const STATES: Record<WorktreeStatus, string> = {
  active: "En uso", locked: "Protegido en Git", branchChanged: "Rama cambiada", operation: "Operación Git en curso",
  ignored: "Archivos ignorados en disco", dirty: "Cambios locales", integrated: "Listo para limpiar", pending: "Pendiente de integrar",
  unknownBase: "Rama principal sin identificar", unavailable: "No se pudo comprobar",
};
export const worktreeLabel = (state: WorktreeStatus): string => STATES[state] ?? STATES.unavailable;
