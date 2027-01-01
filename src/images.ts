import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { ImageBridge } from "./imageGeneration";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatError } from "./api";
import { serverImages } from "./engine";
import { imageAccess, imageAccount, imageProfile, type GenerationRequest, type ImageJob, type Photo } from "./imageGeneration";
import type { AgentProvider, Settings } from "./types";

/** Con el chat en el servidor de este equipo, es él quien crea sus imágenes: siguen aunque se cierre trex. */
type Ask = <T>(command: string, args: Record<string, unknown>) => Promise<T>;

export const imageBridge = (session: string) => invoke<ImageBridge>("images_mcp", { session });

type Options = {
  session: string; settings: Settings; provider: AgentProvider; cwd: string; mode: string; blocked: boolean; nativeHome?: string; server?: boolean;
};
export type Studio = ReturnType<typeof useImages>;
export type StudioDraft = { prompt: string; transparent?: boolean; reference?: string; preview?: string; label?: string };

export function useImages({ session, settings, provider, cwd, mode, blocked, nativeHome, server = false }: Options) {
  const ask: Ask = server ? serverImages : invoke;
  const prefs = settings.imageGeneration;
  const profile = imageProfile(settings);
  const access = imageAccess(settings, provider, mode, blocked);
  const enabled = access !== "disabled";
  // Compare the binding by value. Unrelated settings saves must not interrupt a paid turn.
  const binding = enabled && profile && prefs ? JSON.stringify({
    cwd, provider, profile: imageAccount(profile), nativeHome, limit: prefs.limit, confirm: prefs.confirm,
  }) : "";
  const [bound, setBound] = useState("");
  const [jobs, setJobs] = useState<ImageJob[]>([]);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState<StudioDraft | null>(null);
  // Photos that a reply is showing right now, with how many cards show each one.
  const [shown, setShown] = useState<ReadonlyMap<string, number>>(new Map());
  const library = useRef<Promise<Photo[]> | null>(null);
  const used = useRef(false);
  const report = useCallback((reason: unknown) => setError(formatError(reason)), []);
  useEffect(() => () => {
    if (used.current && !server) void invoke("images_bind", { session, scope: null, release: true }).catch(() => {});
  }, [session, server]);
  useEffect(() => {
    setBound(""); setDraft(null); setError(""); setJobs([]); library.current = null;
  }, [session, binding]);
  useEffect(() => {
    let stopped = false;
    let seq = 0;
    let off: (() => void) | undefined;
    if (!binding && !used.current) return;
    used.current = true;
    const refresh = async () => {
      const index = ++seq;
      const snapshot = await ask<ImageJob[]>("images_jobs", { session });
      if (!stopped && seq === index) setJobs(snapshot);
    };
    void (async () => {
      // El servidor ya sabe qué puede hacer cada uno de sus chats.
      if (!server) await invoke("images_bind", { session, scope: binding ? JSON.parse(binding) : null, fullAccess: access === "full" });
      if (!binding || stopped) return;
      off = await listen<string>("images-changed", event => {
        if (!stopped && event.payload === session) void refresh().catch(report);
      });
      if (stopped) { off(); return; }
      setBound(binding);
      await refresh();
    })().catch(reason => { if (!stopped) report(reason); });
    return () => { stopped = true; off?.(); };
  }, [session, binding, access, report, server, ask]);
  const create = useCallback(async (request: GenerationRequest) => {
    await ask("images_create", { session, request });
    setDraft(null);
  }, [session, ask]);
  const decide = useCallback((id: string, approve: boolean) => {
    void ask("images_decide", { session, id, approve }).catch(report);
  }, [session, report, ask]);
  const load = useCallback(() => ask<Photo[]>("images_library", { session }), [session, ask]);
  /** A photo of this project by its id. The library is read once, and again only for an id it lacks. */
  const find = useCallback(async (id: string): Promise<Photo | undefined> => {
    const search = async (pending: Promise<Photo[]>) => (await pending).find(photo => photo.id === id);
    const known = library.current;
    const found = known && await search(known).catch(() => undefined);
    if (found) return found;
    if (!library.current || library.current === known) library.current = load();
    return search(library.current);
  }, [load]);
  /** A reply shows this photo: its job card stops repeating it until the returned function runs. */
  const show = useCallback((id: string) => {
    const count = (step: number) => setShown(previous => {
      const next = new Map(previous), total = (next.get(id) ?? 0) + step;
      if (total > 0) next.set(id, total); else next.delete(id);
      return next;
    });
    count(1);
    return () => count(-1);
  }, []);
  const importNative = useCallback((item: unknown) => ask<Photo>("images_import", { session, item }), [session, ask]);
  const ready = !!binding && bound === binding;
  const open = useCallback((initial: StudioDraft) => setDraft(initial), []);
  const close = useCallback(() => setDraft(null), []);
  const clearError = useCallback(() => setError(""), []);
  return useMemo(() => ({
    ready, enabled, profile, prefs, jobs, error, draft, shown, open, close, report, clearError, load, find, show, create, decide, importNative,
  }), [ready, enabled, profile, prefs, jobs, error, draft, shown, open, close, report, clearError, load, find, show, create, decide, importNative]);
}
