import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ChatItem } from "../chatState";
import { mergePullRequestLinks, pullRequestActivity, pullRequestKey, pullRequestStorageKey, readPullRequestLinks, type PullRequestLink } from "../githubPullRequests";

const EMPTY: PullRequestLink[] = [];
const EMPTY_ITEMS: ChatItem[] = [];
function storage(): Storage | undefined {
  try { return window.localStorage; } catch { return undefined; }
}

export function useChatPullRequests(tabId: string, scope: string, conversationId: string | null, items: ChatItem[], enabled: boolean) {
  const pendingKey = pullRequestStorageKey(scope, tabId, true);
  const key = conversationId ? pullRequestStorageKey(scope, conversationId) : pendingKey;
  const [stored, setStored] = useState<{ key: string; links: PullRequestLink[] }>(() => ({ key, links: readPullRequestLinks(storage(), key) }));
  const current = useRef(stored);
  const observed = useRef({ key, refs: new Set<string>() });
  const loaded = useMemo(() => readPullRequestLinks(storage(), key), [key]);
  const links = stored.key === key ? stored.links : loaded;
  const activity = useMemo(() => pullRequestActivity(enabled ? items : EMPTY_ITEMS), [enabled, items]);

  const add = useCallback((additions: readonly PullRequestLink[]) => {
    if (current.current.key !== key) return;
    const previous = current.current.links, db = storage();
    const next = mergePullRequestLinks(mergePullRequestLinks(previous, readPullRequestLinks(db, key)), additions);
    if (next === previous) return;
    try { db?.setItem(key, JSON.stringify(next)); } catch { /* Keep the links for this open chat. */ }
    current.current = { key, links: next };
    setStored(current.current);
  }, [key]);

  useEffect(() => {
    if (current.current.key !== key) {
      current.current = { key, links: loaded };
      setStored(current.current);
    }
    if (key !== pendingKey) {
      const db = storage();
      const pending = readPullRequestLinks(db, pendingKey);
      if (pending.length) {
        add(pending);
        try { db?.removeItem(pendingKey); } catch { /* The stored IDs are deduplicated on load. */ }
      }
    }
  }, [key, loaded, pendingKey, add]);

  useEffect(() => {
    if (observed.current.key !== key) observed.current = { key, refs: new Set() };
    const additions: PullRequestLink[] = [];
    for (const ref of activity.create) {
      const id = pullRequestKey(ref);
      if (observed.current.refs.has(id)) continue;
      observed.current.refs.add(id);
      additions.push({ ...ref, source: "agent" });
    }
    if (additions.length) add(additions);
  }, [activity, add, key]);

  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key === key) add(readPullRequestLinks(storage(), key));
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, [key, add]);

  return useMemo(() => ({ key, links: enabled ? links : EMPTY, updated: activity.updated, enabled, add }), [key, links, activity.updated, enabled, add]);
}

export type ChatPullRequests = ReturnType<typeof useChatPullRequests>;
