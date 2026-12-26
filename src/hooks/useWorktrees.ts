import { useCallback, useEffect, useMemo, useRef } from "react";
import type { AppConfig, TabState } from "../types";
import { userProjects } from "../general";
import { WORKTREES_CHANGED, worktreeCleanup, type WorktreeCleanup } from "../worktrees";

export function useWorktrees(config: AppConfig | null, tabs: readonly TabState[], ready: boolean) {
  const state = useRef({ config, tabs });
  state.current = { config, tabs };
  const active = useRef<Promise<WorktreeCleanup> | null>(null);
  const openPaths = useCallback(() => {
    const { config, tabs } = state.current;
    const projects = new Map(config?.projects.map(project => [project.id, project.path]));
    return [...new Set(tabs.map(tab => tab.workspace ?? projects.get(tab.projectId)).filter((path): path is string => !!path))];
  }, []);
  const cleanup = useCallback((project?: string): Promise<WorktreeCleanup> => {
    if (active.current) return active.current;
    const config = state.current.config;
    const projects = userProjects(config?.projects ?? []).filter(entry => !project || entry.path === project).map(entry => entry.path);
    const operation = worktreeCleanup(projects, openPaths(), config?.settings.integrations.github === true).then(result => {
      window.dispatchEvent(new Event(WORKTREES_CHANGED));
      return result;
    }).finally(() => { active.current = null; });
    active.current = operation;
    return operation;
  }, [openPaths]);
  const worktreesInUse = JSON.stringify(openPaths());
  useEffect(() => {
    if (!ready) return;
    const tick = () => { void cleanup().catch(() => undefined); };
    const first = window.setTimeout(tick, 2500);
    const interval = window.setInterval(tick, 120_000);
    return () => { window.clearTimeout(first); window.clearInterval(interval); };
  }, [cleanup, ready, worktreesInUse]);
  return useMemo(() => ({ cleanup, openPaths }), [cleanup, openPaths]);
}

export type ProjectWorktrees = ReturnType<typeof useWorktrees>;
