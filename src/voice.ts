/** Modo llamada: tipos y textos del estado de la voz (ver `src-tauri/src/voice.rs`). Sin Tauri, para poder probarlo. */

export type VoicePhase = "off" | "loading" | "idle" | "hearing" | "transcribing" | "speaking" | "live" | "dictating";

/** Quién conversa: lo local (Whisper + Claude, sin costo) o Gemini Live (de pago). */
export type VoiceMode = "local" | "live";
/** Voz de las respuestas en el modo local. */
export type VoiceSpeech = "local" | "elevenlabs";
export type VoiceKeyProvider = "gemini" | "elevenlabs";
export type VoiceCloudVoice = { id: string; name: string; detail: string };

export type VoiceStatus = {
  /** `false` en los sistemas donde el modo llamada aún no existe. */
  supported: boolean;
  enabled: boolean;
  rawCapture: boolean;
  /** Micrófono elegido (su id en el sistema); vacío = el predeterminado. */
  device: string;
  mode: VoiceMode;
  liveVoice: string;
  /** Voces de Gemini que se pueden elegir. */
  liveVoices: string[];
  /** En tiempo real, dejar que la persona interrumpa a trex (requiere auriculares). */
  bargeIn: boolean;
  speech: VoiceSpeech;
  cloudVoice: string;
  /** Hay clave guardada; su valor nunca llega aquí. */
  hasGeminiKey: boolean;
  hasCloudKey: boolean;
  /** Por qué la voz de nube no sonó la última vez (se usó la local). */
  speechError: string | null;
  phase: VoicePhase;
  error: string | null;
  modelsInstalled: boolean;
  /** La voz neuronal de trex está instalada; si no, habla con la de Windows. */
  speechInstalled: boolean;
  /** El modelo del dictado está instalado; si no, se dicta con el modelo base. */
  dictationInstalled: boolean;
  dictationBytes: number;
  /** Chat al que se está dictando ahora, si hay alguno. */
  dictating: string | null;
  downloading: boolean;
  downloadedBytes: number;
  totalBytes: number;
  /** La esfera que aparece al llamar a trex (ver `crates/trex-voice/src/orb.rs`). */
  orb: boolean;
  orbSounds: boolean;
  orbPosition: VoiceOrbPosition;
  orbSize: VoiceOrbSize;
};

export type VoiceOrbPosition = "corner" | "center" | "trex";
export type VoiceOrbSize = "small" | "medium" | "large";

export const ORB_POSITION_OPTIONS: { value: VoiceOrbPosition; label: string; description?: string }[] = [
  { value: "corner", label: "Esquina inferior derecha" },
  { value: "center", label: "Centro, abajo" },
  { value: "trex", label: "Sobre trex", description: "En el centro de su ventana; si está minimizada, en la esquina" },
];

export const ORB_SIZE_OPTIONS: { value: VoiceOrbSize; label: string; description: string }[] = [
  { value: "small", label: "Pequeña", description: "200 px" },
  { value: "medium", label: "Mediana", description: "260 px" },
  { value: "large", label: "Grande", description: "320 px" },
];

export type VoiceMicrophone = { id: string; name: string; isDefault: boolean };

/** Lo que capta el micrófono ahora mismo, unas cuatro veces por segundo. */
export type VoiceLevel = { peak: number; voice: boolean; deaf: boolean };

/** Opciones del selector de micrófono: primero «el del sistema», luego los conectados. */
export function microphoneOptions(list: VoiceMicrophone[], chosen: string): { value: string; label: string; description?: string }[] {
  const system = list.find(mic => mic.isDefault);
  const options = [
    { value: "", label: "Predeterminado del sistema", description: system ? system.name : undefined },
    ...list.map(mic => ({ value: mic.id, label: mic.name })),
  ];
  // Un micrófono elegido que ya no está conectado sigue a la vista: trex usa el del sistema mientras tanto.
  if (chosen && !list.some(mic => mic.id === chosen)) options.push({ value: chosen, label: "Micrófono no conectado", description: "Se usa el predeterminado hasta que vuelva" });
  return options;
}

/** Opciones del selector de voz de ElevenLabs; la voz elegida sigue a la vista aunque no se haya cargado la lista. */
export function cloudVoiceOptions(list: VoiceCloudVoice[], chosen: string): { value: string; label: string; description?: string }[] {
  const options = list.map(voice => ({ value: voice.id, label: voice.name, description: voice.detail || undefined }));
  if (chosen && !list.some(voice => voice.id === chosen)) options.unshift({ value: chosen, label: "Voz elegida", description: "Carga las voces para ver su nombre" });
  return options;
}

/** Altura del medidor, de 0 a 100. La escala no es lineal: la voz normal ronda el 10–30 % del máximo. */
export const levelPercent = (peak: number): number => Math.round(Math.sqrt(Math.max(0, Math.min(1, peak))) * 100);

/** Una frase dirigida a trex: llegó con "oye trex" o dentro de la ventana de conversación. */
export type VoiceUtterance = { text: string; command: string; wake: boolean; at: number };

export const VOICE_PHASE_LABEL: Record<VoicePhase, string> = {
  off: "Apagado",
  loading: "Preparando…",
  idle: "En espera",
  hearing: "Te oigo…",
  transcribing: "Entendiendo…",
  speaking: "Hablando",
  live: "En llamada",
  dictating: "Dictando",
};

/** Qué dibuja el micrófono de la barra superior y qué dice al pasar el ratón. */
export type VoiceIndicatorKind = "idle" | "hearing" | "working" | "speaking" | "live" | "dictating";

export function voiceIndicator(
  phase: VoicePhase,
  call: { thinking: boolean; live: { state: "connecting" | "reconnecting" | "talking" } | null },
): { kind: VoiceIndicatorKind; label: string } {
  if (call.live?.state === "reconnecting") return { kind: "live", label: "Reconectando la llamada… · clic para colgar" };
  if (call.live) return { kind: "live", label: call.live.state === "connecting" ? "Conectando la llamada…" : "En llamada · clic para colgar" };
  if (phase === "live") return { kind: "live", label: "En llamada · clic para colgar" };
  if (phase === "dictating") return { kind: "dictating", label: "Dictando" };
  if (phase === "hearing") return { kind: "hearing", label: "Te oigo…" };
  if (phase === "transcribing") return { kind: "working", label: "Entendiendo…" };
  // Mientras Claude prepara la respuesta el micrófono ya está en espera: se dice que piensa.
  if (call.thinking) return { kind: "working", label: "Pensando…" };
  if (phase === "speaking") return { kind: "speaking", label: "Hablando · clic para callar" };
  return { kind: "idle", label: "En espera: di «oye trex»" };
}

/** Transcripción de un intento de dictado ligado a su chat. */
export type VoiceDictated = { target: string; id: string } & (
  | { kind: "started" }
  | { kind: "partial" | "final"; segment: number; text: string }
  | { kind: "ended"; error?: string }
);

/**
 * Inserta una frase dictada donde está el cursor (o sustituye la selección). Añade el
 * espacio que la separa de lo anterior y deja el cursor al final de lo insertado.
 */
export function insertDictated(draft: string, point: { start: number; end: number }, text: string): { text: string; selection: { start: number; end: number } } {
  const start = Math.max(0, Math.min(point.start, draft.length));
  const end = Math.max(start, Math.min(point.end, draft.length));
  const before = draft.slice(0, start);
  const after = draft.slice(end);
  const phrase = text.trim();
  if (!phrase) return { text: draft, selection: { start, end } };
  const lead = before && !/\s$/.test(before) ? " " : "";
  // Si lo que sigue empieza pegado, también se separa.
  const tail = after && !/^[\s.,;:!?)]/.test(after) ? " " : "";
  const caret = before.length + lead.length + phrase.length;
  return { text: `${before}${lead}${phrase}${tail}${after}`, selection: { start: caret, end: caret } };
}

/** Lo que se guarda al aplicar un cambio en Ajustes: todo menos el estado. */
export type VoiceSettingsPatch = Pick<VoiceStatus,
  "enabled" | "rawCapture" | "device" | "mode" | "liveVoice" | "bargeIn" | "speech" | "cloudVoice" | "orb" | "orbSounds" | "orbPosition" | "orbSize">;

export const voiceSettingsOf = (status: VoiceStatus): VoiceSettingsPatch => ({
  enabled: status.enabled, rawCapture: status.rawCapture, device: status.device, mode: status.mode,
  liveVoice: status.liveVoice, bargeIn: status.bargeIn, speech: status.speech, cloudVoice: status.cloudVoice,
  orb: status.orb, orbSounds: status.orbSounds, orbPosition: status.orbPosition, orbSize: status.orbSize,
});

/** Qué le falta a cada opción de pago para funcionar, en una frase; null si está lista. */
export function voiceModeBlocker(status: Pick<VoiceStatus, "mode" | "hasGeminiKey">): string | null {
  return status.mode === "live" && !status.hasGeminiKey ? "Falta tu clave de Gemini: hasta que la guardes, trex responde en modo local." : null;
}

export function voiceSpeechBlocker(status: Pick<VoiceStatus, "speech" | "hasCloudKey" | "cloudVoice" | "speechError">): string | null {
  if (status.speech !== "elevenlabs") return null;
  if (!status.hasCloudKey) return "Falta tu clave de ElevenLabs: hasta que la guardes, trex usa la voz local.";
  if (!status.cloudVoice) return "Elige una voz de ElevenLabs; mientras tanto trex usa la voz local.";
  return status.speechError ? `${status.speechError} Se usó la voz local.` : null;
}

/** El estado en una palabra para la cabecera de Ajustes. */
export function voiceStateLabel(status: VoiceStatus): string {
  if (!status.supported) return "No disponible";
  if (!status.enabled) return "Apagado";
  if (status.downloading) return "Descargando";
  if (!status.modelsInstalled) return "Faltan modelos";
  if (status.phase === "off") return status.error ? "Con error" : "Arrancando…";
  return status.phase === "loading" ? "Preparando…" : "Escuchando";
}

/** `true` cuando el micrófono está abierto y trex atiende. */
export const voiceListening = (status: VoiceStatus): boolean =>
  status.enabled && status.phase !== "off" && status.phase !== "loading";

export function downloadPercent(status: Pick<VoiceStatus, "downloadedBytes" | "totalBytes">): number {
  if (status.totalBytes <= 0) return 0;
  return Math.max(0, Math.min(100, Math.floor((status.downloadedBytes / status.totalBytes) * 100)));
}

/** Qué ofrece la tarjeta de modelos de Ajustes: nada, todo, o solo la voz de trex. */
export function voiceDownloadOffer(status: Pick<VoiceStatus, "modelsInstalled" | "speechInstalled">): "none" | "all" | "speech" {
  if (!status.modelsInstalled) return "all";
  return status.speechInstalled ? "none" : "speech";
}

export const megabytes =(bytes: number): string => `${Math.round(bytes / (1024 * 1024))} MB`;

/** Lo que se muestra de una frase: la orden, o un aviso si solo se dijo el nombre. */
export const heardLabel = (utterance: VoiceUtterance): string => utterance.command.trim() || "(solo te llamó)";

/** Añade una frase al historial corto que se enseña en Ajustes, la más reciente primero. */
export function pushHeard(list: VoiceUtterance[], utterance: VoiceUtterance, max = 6): VoiceUtterance[] {
  return [utterance, ...list].slice(0, max);
}
