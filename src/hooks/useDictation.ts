import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { formatError } from "../api";
import { createDictationController } from "../dictationSession";
import type { VoiceDictated } from "../voice";
import { VOICE_DICTATION_EVENT, voiceDictationStart, voiceDictationStop } from "../voiceApi";

const controller = createDictationController({
  listen: callback => listen<VoiceDictated>(VOICE_DICTATION_EVENT, event => callback(event.payload)),
  start: voiceDictationStart,
  stop: voiceDictationStop,
  id: () => crypto.randomUUID(),
  formatError,
});

export type Dictation = {
  active: boolean;
  starting: boolean;
  finishing: boolean;
  error: string | null;
  toggle: () => void;
  stop: () => Promise<boolean> | null;
  cancel: () => void;
};

export function useDictation(sessionId: string, onEvent: (event: VoiceDictated) => void): Dictation {
  const state = useSyncExternalStore(controller.subscribe, controller.get);
  const [error, setError] = useState<string | null>(null);
  const latest = useRef(onEvent);
  latest.current = onEvent;
  const stop = useCallback(() => controller.stop(sessionId), [sessionId]);
  const cancel = useCallback(() => controller.cancel(sessionId), [sessionId]);
  const active = state.target === sessionId;
  const starting = state.opening === sessionId || active && state.phase === "starting";
  const finishing = active && state.phase === "finishing";
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; cancel(); };
  }, [cancel]);

  const toggle = useCallback(() => {
    if (!isTauri()) return;
    setError(null);
    controller.toggle(sessionId, event => {
      if (!mounted.current) return;
      if (event.kind === "ended" && event.error) setError(event.error);
      latest.current(event);
    });
  }, [sessionId]);
  useEffect(() => {
    if (!error) return;
    const timer = window.setTimeout(() => setError(null), 6000);
    return () => window.clearTimeout(timer);
  }, [error]);

  return { active, starting, finishing, error, toggle, stop, cancel };
}
