import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ChatState } from "../chatState";

type Observation = { head: string | null; files: Record<string, string> };
type Turns = Record<string, string[]>;
const EMPTY: Turns = {};
const keyOf = (conversation: string): string => `trex:git-turns:${conversation}`;
const snapshot = (cwd: string) => invoke<Observation | null>("git_turn_state", { cwd }).catch(() => null);

function saved(conversation: string | null): Turns {
  if (!conversation) return EMPTY;
  try { return JSON.parse(localStorage.getItem(keyOf(conversation)) ?? "{}") as Turns; }
  catch { return EMPTY; }
}

export function useChatGitChanges(cwd: string, state: ChatState, enabled: boolean) {
  const [turns, setTurns] = useState<Turns>(EMPTY);
  const before = useRef<ReturnType<typeof snapshot> | null>(null);
  const completed = useRef<string | null>(null);
  const scope = useRef(0);
  const conversation = state.sessionId;

  useEffect(() => {
    before.current = null;
    completed.current = null;
    const version = ++scope.current;
    return () => { if (scope.current === version) scope.current++; };
  }, [cwd, enabled]);
  useEffect(() => { setTurns(saved(conversation)); }, [conversation]);

  const prepare = useCallback(async () => {
    if (!enabled) return;
    const pending = snapshot(cwd);
    let timer: ReturnType<typeof setTimeout> | undefined;
    before.current = pending;
    try {
      await Promise.race([pending, new Promise<null>(resolve => { timer = setTimeout(() => {
        if (before.current === pending) before.current = Promise.resolve(null);
        resolve(null);
      }, 700); })]);
    } finally { clearTimeout(timer); }
  }, [cwd, enabled]);

  const running = state.pendingTurns > 0;
  const outcome = state.lastCompletion;
  useEffect(() => {
    if (!enabled) return;
    if (outcome && completed.current !== outcome.id) {
      completed.current = outcome.id;
      const start = before.current;
      before.current = null;
      const item = state.items[state.items.length - 1];
      if (start && outcome.status === "completed" && item?.kind === "turn") {
        const after = snapshot(cwd);
        const version = scope.current;
        if (running) before.current = after;
        void Promise.all([start, after]).then(async ([old, current]) => {
          if (!old || !current || scope.current !== version) return;
          const paths = new Set([...Object.keys(old.files), ...Object.keys(current.files)]
            .filter(path => old.files[path] !== current.files[path]));
          if (old.head && current.head && old.head !== current.head) {
            const changed = await invoke<string[]>("git_turn_committed", {
              cwd, before: old.head, after: current.head,
            }).catch(() => []);
            for (const path of changed) paths.add(path);
          }
          if (!paths.size || scope.current !== version) return;
          const files = [...paths].sort().slice(0, 160);
          setTurns(previous => ({ ...previous, [item.id]: files }));
          if (conversation) {
            try {
              const entries = Object.entries({ ...saved(conversation), [item.id]: files }).slice(-60);
              localStorage.setItem(keyOf(conversation), JSON.stringify(Object.fromEntries(entries)));
            } catch { /* The in-memory result remains available. */ }
          }
        });
      }
    }
    if (running && !before.current) before.current = snapshot(cwd);
  }, [cwd, enabled, running, outcome, state.items, conversation]);
  return { prepare, turns };
}
