import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { ImageBridge } from "./imageGeneration";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatError } from "./api";
import { imageAccount, imageProfile, imagesAllowed, type GenerationRequest, type ImageJob, type Photo } from "./imageGeneration";
import type { AgentProvider, Settings } from "./types";

export const imageBridge = (session: string) => invoke<ImageBridge>("images_mcp", { session });

type Options = {
  session: string; settings: Settings; provider: AgentProvider; cwd: string; mode: string; blocked: boolean; nativeHome?: string;
};
export type Studio = ReturnType<typeof useImages>;
export type StudioDraft = { prompt: string; transparent?: boolean; reference?: string; preview?: string; label?: string };

export function useImages({ session, settings, provider, cwd, mode, blocked, nativeHome }: Options) {
  const prefs = settings.imageGeneration;
  const profile = imageProfile(settings);
  const enabled = !blocked && imagesAllowed(settings, provider, mode);
  // Compare the binding by value. Unrelated settings saves must not interrupt a paid turn.
  const binding = enabled && profile && prefs ? JSON.stringify({
    cwd, provider, profile: imageAccount(profile), nativeHome, limit: prefs.limit, confirm: prefs.confirm,
  }) : "";
  const [bound, setBound] = useState("");
  const [jobs, setJobs] = useState<ImageJob[]>([]);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState<StudioDraft | null>(null);
  const used = useRef(false);
  const report = useCallback((reason: unknown) => setError(formatError(reason)), []);
  useEffect(() => () => {
    if (used.current) void invoke("images_bind", { session, scope: null, release: true }).catch(() => {});
  }, [session]);
  useEffect(() => {
    let stopped = false;
    let seq = 0;
    let off: (() => void) | undefined;
    if (!binding && !used.current) return;
    used.current = true;
    setBound(""); setDraft(null); setError(""); setJobs([]);
    const refresh = async () => {
      const index = ++seq;
      const snapshot = await invoke<ImageJob[]>("images_jobs", { session });
      if (!stopped && seq === index) setJobs(snapshot);
    };
    void (async () => {
      await invoke("images_bind", { session, scope: binding ? JSON.parse(binding) : null });
      if (!binding || stopped) return;
      off = await listen<string>("images-changed", event => {
        if (!stopped && event.payload === session) void refresh().catch(report);
      });
      if (stopped) { off(); return; }
      setBound(binding);
      await refresh();
    })().catch(reason => { if (!stopped) report(reason); });
    return () => { stopped = true; off?.(); };
  }, [session, binding, report]);
  const create = useCallback(async (request: GenerationRequest) => {
    await invoke("images_create", { session, request });
    setDraft(null);
  }, [session]);
  const decide = useCallback((id: string, approve: boolean) => {
    void invoke("images_decide", { session, id, approve }).catch(report);
  }, [session, report]);
  const load = useCallback(() => invoke<Photo[]>("images_library", { session }), [session]);
  const importNative = useCallback((item: unknown) => invoke<Photo>("images_import", { session, item }), [session]);
  const ready = !!binding && bound === binding;
  const open = useCallback((initial: StudioDraft) => setDraft(initial), []);
  const close = useCallback(() => setDraft(null), []);
  const clearError = useCallback(() => setError(""), []);
  return useMemo(() => ({
    ready, enabled, profile, prefs, jobs, error, draft, open, close, report, clearError, load, create, decide, importNative,
  }), [ready, enabled, profile, prefs, jobs, error, draft, open, close, report, clearError, load, create, decide, importNative]);
}
