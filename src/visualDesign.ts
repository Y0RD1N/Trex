/** Preferencias visuales compartidas; independientes del sistema operativo. */
export type ColorScheme = "trex" | "ocean" | "forest" | "rose";
export type MotionPreference = "system" | "reduced";
/** Fondos nativos. Se conserva la preferencia al mover la configuración entre equipos. */
export type WindowMaterial = typeof WINDOW_MATERIALS[number]["id"] | typeof MAC_WINDOW_MATERIALS[number]["id"];
/** Tono de la interfaz: matiz (0–360°) e intensidad (0–100 %) con los que se tiñen las superficies. */
export const DEFAULT_SURFACE_HUE = 40;
export const DEFAULT_SURFACE_TINT = 100;
export const CHAT_WELCOMES = [
  { id: "horizon", name: "Horizonte" },
  { id: "fossil", name: "Fósil" },
  { id: "emblem", name: "Emblema" },
  { id: "classic", name: "Clásica" },
] as const;
export type ChatWelcomeStyle = typeof CHAT_WELCOMES[number]["id"];

export type DesignSettings = {
  chatWelcome: ChatWelcomeStyle;
  colorScheme: ColorScheme;
  terminalRadius: number;
  terminalMargin: number;
  terminalBorder: boolean;
  autoHideScrollbars: boolean;
  motion: MotionPreference;
  /** Material nativo y cristal en las superficies flotantes. */
  glass: boolean;
  windowBackdrop: WindowMaterial;
  /** Opacidad (45–90 %) del gris grafito que tiñe el material de la ventana. */
  materialTint: number;
  /** Matiz (0–360°) del tono de la interfaz; 40 es el marrón «sedimento». */
  surfaceHue: number;
  /** Intensidad (0–100 %) del tono; 0 es un gris puro. */
  surfaceTint: number;
};

const bounded = (value: unknown, fallback: number, max: number): number =>
  typeof value === "number" && Number.isFinite(value) ? Math.min(max, Math.max(0, Math.round(value))) : fallback;

export const normalizeDesign = (raw: Partial<Record<keyof DesignSettings, unknown>>): DesignSettings => ({
  chatWelcome: CHAT_WELCOMES.find(style => style.id === raw.chatWelcome)?.id ?? "horizon",
  colorScheme: raw.colorScheme === "ocean" || raw.colorScheme === "forest" || raw.colorScheme === "rose" ? raw.colorScheme : "trex",
  terminalRadius: bounded(raw.terminalRadius, 22, 36),
  terminalMargin: bounded(raw.terminalMargin, 12, 24),
  terminalBorder: typeof raw.terminalBorder === "boolean" ? raw.terminalBorder : true,
  autoHideScrollbars: raw.autoHideScrollbars !== false,
  motion: raw.motion === "reduced" ? "reduced" : "system",
  glass: typeof raw.glass === "boolean" ? raw.glass : false,
  windowBackdrop: WINDOW_MATERIALS.find(item => item.id === raw.windowBackdrop)?.id
    ?? MAC_WINDOW_MATERIALS.find(item => item.id === raw.windowBackdrop)?.id ?? "solid",
  materialTint: typeof raw.materialTint === "number" && Number.isFinite(raw.materialTint)
    ? Math.min(90, Math.max(45, Math.round(raw.materialTint))) : 60,
  surfaceHue: bounded(raw.surfaceHue, DEFAULT_SURFACE_HUE, 360),
  surfaceTint: bounded(raw.surfaceTint, DEFAULT_SURFACE_TINT, 100),
});

/**
 * Combinaciones de un clic: un tono de interfaz y el acento que mejor le va. Elegir una cambia
 * ambos; el acento se puede retocar después. Con `matchingTone` se reconoce cuál está activa.
 */
export const TONE_PRESETS = [
  { id: "sedimento", name: "Sedimento", description: "Marrón de tierra y rosa cinta", hue: 40, tint: 100, accent: "#f06a8d" },
  { id: "grafito", name: "Grafito", description: "Gris oscuro y ocre", hue: 0, tint: 0, accent: "#dcaa4a" },
  { id: "pizarra", name: "Pizarra", description: "Azul grisáceo y pátina", hue: 215, tint: 70, accent: "#4fb8a3" },
  { id: "bosque", name: "Bosque", description: "Verde profundo y óxido", hue: 150, tint: 60, accent: "#e0793f" },
  { id: "tinta", name: "Tinta", description: "Azul tinta y rosa cinta", hue: 235, tint: 85, accent: "#f06a8d" },
  { id: "vino", name: "Vino", description: "Granate suave y ocre", hue: 350, tint: 55, accent: "#dcaa4a" },
] as const;

export const matchingTone = (settings: Pick<DesignSettings, "surfaceHue" | "surfaceTint">): typeof TONE_PRESETS[number]["id"] | null =>
  TONE_PRESETS.find(preset => preset.hue === settings.surfaceHue && preset.tint === settings.surfaceTint)?.id ?? null;

/** Opciones del fondo, de sólido a más transparente. */
const SOLID = { id: "solid", name: "Sólido", description: "Fondo opaco con el tono de la app" } as const;
export const WINDOW_MATERIALS = [
  SOLID,
  { id: "mica", name: "Mica", description: "Un toque del color de tu fondo de escritorio" },
  { id: "mica-alt", name: "Mica intensa", description: "Más color de tu fondo de escritorio" },
  { id: "acrylic", name: "Acrílico", description: "Deja ver difuminado lo que hay detrás" },
] as const;

export const MAC_WINDOW_MATERIALS = [
  SOLID,
  { id: "vibrancy", name: "Vibrancy", description: "Desenfoque suave del fondo" },
  { id: "vibrancy-strong", name: "Vibrancy intensa", description: "Mayor contraste con el escritorio" },
  { id: "liquid-glass", name: "Liquid Glass", description: "Cristal de macOS 26 o Vibrancy en versiones anteriores" },
] as const;

export const FRAME_PRESETS = [
  { id: "compact", name: "Compacto", description: "Más espacio para trabajar", terminalRadius: 12, terminalMargin: 6, terminalBorder: true },
  { id: "comfortable", name: "Cómodo", description: "Esquinas suaves y aire alrededor", terminalRadius: 22, terminalMargin: 12, terminalBorder: true },
  { id: "minimal", name: "Minimalista", description: "Un contorno discreto", terminalRadius: 16, terminalMargin: 4, terminalBorder: false },
] as const;

export const matchingFrame = (settings: DesignSettings): typeof FRAME_PRESETS[number]["id"] | null =>
  FRAME_PRESETS.find(preset => preset.terminalRadius === settings.terminalRadius && preset.terminalMargin === settings.terminalMargin && preset.terminalBorder === settings.terminalBorder)?.id ?? null;

/** «Reducir transparencias» del sistema apaga el cristal aunque el ajuste esté encendido. */
export const glassActive = (enabled: unknown, systemReduced: boolean): boolean =>
  enabled !== false && !systemReduced;

export const systemReducesTransparency = (): boolean =>
  typeof window !== "undefined" && typeof window.matchMedia === "function"
    && window.matchMedia("(prefers-reduced-transparency: reduce)").matches;

/** La preferencia del sistema también se respeta cuando no se fuerza la reducción. */
export const reducedMotion = (preference: unknown, systemReduced: boolean): boolean =>
  preference === "reduced" || systemReduced;

export const applyDesign = (settings: DesignSettings): void => {
  const clean = normalizeDesign(settings);
  const root = document.documentElement;
  root.style.setProperty("--terminal-gap-setting", `${clean.terminalMargin}px`);
  root.style.setProperty("--terminal-radius-setting", `${clean.terminalRadius}px`);
  root.style.setProperty("--terminal-border-color", clean.terminalBorder ? "var(--edge-soft)" : "transparent");
  root.style.setProperty("--terminal-focus-color", clean.terminalBorder ? "var(--edge-selected)" : "transparent");
  root.style.setProperty("--terminal-shadow", clean.terminalBorder ? "var(--shadow-sm)" : "none");
  root.dataset.glass = glassActive(clean.glass, systemReducesTransparency()) ? "on" : "off";
  const scrollbars = clean.autoHideScrollbars ? "auto" : "always";
  if (root.dataset.scrollbars !== scrollbars) {
    root.dataset.scrollbars = scrollbars;
    window.dispatchEvent(new Event("trex:scrollbars-change"));
  }
  root.style.setProperty("--material-tint", `${clean.materialTint}%`);
  if (root.dataset.motion !== clean.motion) {
    root.dataset.motion = clean.motion;
    window.dispatchEvent(new Event("trex:motion-change"));
  }
};
