import { SHORTCUT_ACTIONS } from "./shortcuts";

export const SECTION_NAMES = {
  appearance: "Apariencia",
  window: "Ventana",
  sessions: "Inicio y cierre",
  notifications: "Avisos",
  terminal: "Texto y shell",
  cursor: "Cursor",
  palette: "Colores",
  shortcuts: "Atajos",
  profiles: "Perfiles",
  messages: "Mensajes en cola",
  summary: "Resumen automático",
  memory: "Memoria",
  skills: "Skills",
  projects: "Proyectos",
  voice: "Conversación",
  audio: "Micrófono y dictado",
  orb: "Esfera",
  integrations: "Control del equipo",
  browser: "Navegador",
  apps: "Aplicaciones",
  remote: "Acceso remoto",
  about: "Acerca de trex",
};
export type SectionId = keyof typeof SECTION_NAMES;
export type VoiceSection = "voice" | "audio" | "orb";
export type SettingsGroup = { label: string; category: string; pages: SectionId[] };

export const GROUPS: SettingsGroup[] = [
  { label: "General", category: "Preferencias", pages: ["appearance", "window", "sessions", "notifications"] },
  { label: "Terminal", category: "Preferencias", pages: ["terminal", "cursor", "palette"] },
  { label: "Atajos", category: "Preferencias", pages: ["shortcuts"] },
  { label: "Asistentes", category: "Trabajo", pages: ["profiles", "messages", "summary", "memory", "skills"] },
  { label: "Proyectos", category: "Trabajo", pages: ["projects"] },
  { label: "Voz", category: "Trabajo", pages: ["voice", "audio", "orb"] },
  { label: "Control del equipo", category: "Conexiones", pages: ["integrations"] },
  { label: "Navegador", category: "Conexiones", pages: ["browser"] },
  { label: "Aplicaciones", category: "Conexiones", pages: ["apps"] },
  { label: "Acceso remoto", category: "Conexiones", pages: ["remote"] },
];
export const ABOUT: SettingsGroup = { label: SECTION_NAMES.about, category: "", pages: ["about"] };
export const groupOf = (page: SectionId) => GROUPS.find((group) => group.pages.includes(page)) ?? ABOUT;
export const SECTIONS = [...GROUPS, ABOUT].flatMap((group) => group.pages.map((id) => ({ id, label: SECTION_NAMES[id], group })));

export type SettingResult = { page: SectionId; label: string; path: string; target?: string };
type Entry = [label: string, target?: string, keywords?: string];
const entries: Record<SectionId, Entry[]> = {
  appearance: [
    ["Tema", "theme", "claro oscuro sistema"],
    ["Color de acento", "accent", "hex rgb hsl"],
    ["Tono", "tone"],
    ["Bienvenida del chat", "greeting"],
    ["Zoom de la interfaz", "zoom"],
    ["Formato de hora", "clock"],
    ["Ocultar barras de desplazamiento automáticamente", "scrollbars", "scroll scrollbar scrollbars desplazamiento ocultar mostrar siempre visibles"],
  ],
  window: [
    ["Marco", "frame", "margen borde redondeado"],
    ["Transparencias", "glass", "cristal opacidad fondo mica acrílico"],
    ["Reducir animaciones", "motion", "movimiento"],
  ],
  sessions: [
    ["Abrir con un asistente", "start"],
    ["Restaurar la sesión anterior", "start", "reabrir"],
    ["Confirmar el cierre", "exit"],
    ["Mantener en la bandeja", "exit"],
    ["Los chats siguen al cerrar trex", "exit", "servidor segundo plano fondo continuar"],
  ],
  notifications: [["Notificaciones del escritorio", undefined, "aviso prueba primer plano"]],
  terminal: [
    ["Tamaño del texto", "size"],
    ["Shell", "shell", "powershell"],
    ["Copiar al seleccionar", "clipboard"],
    ["Revisar capturas al pegar", "clipboard"],
    ["Fuente", "font"],
    ["Historial", "history", "líneas"],
  ],
  cursor: [
    ["Forma y grosor", undefined, "bloque subrayado barra"],
    ["Parpadeo", "blink"],
  ],
  palette: [["Paleta del terminal", undefined, "grafito océano bosque ciruela"]],
  shortcuts: [...SHORTCUT_ACTIONS.map(({ id, label }) => [label, id] as Entry), ["Pegar texto e imágenes", "paste"]],
  profiles: [["Asistentes y conexiones", undefined, "claude code codex antigravity trex cli api proveedor predeterminado argumentos"]],
  summary: [["Umbral de tokens", undefined, "compactación contexto claude codex trex cli"]],
  messages: [["Entrega automática", undefined, "mensajes en cola durante la tarea después enviar ahora"]],
  memory: [["Memoria global y por proyecto", undefined, "recuerdos"]],
  skills: [["Skills compartidas", undefined, "reglas procedimientos aprendizaje automático mejoras agentes"]],
  projects: [
    ["Espacio General", "general", "chats fuera de proyectos sin proyecto limpiar equipo barra lateral ocultar mostrar"],
    ["Carpetas de proyectos", "folders"],
    ["Lanzador", "launcher", "abrir con atajo volver chat"],
    ["Espacios de trabajo Git", "worktrees", "worktree repositorio"],
  ],
  voice: [
    ["Modo de llamada", "wake", "oye trex"],
    ["Conversación en tiempo real", "call", "gemini live interrumpir"],
    ["Voz de las respuestas", "reply", "elevenlabs local"],
    ["Actividad de voz", "activity"],
  ],
  audio: [
    ["Micrófono", "mic", "filtros"],
    ["Dictado", "dictation"],
    ["Modelos de voz", "models", "descarga"],
  ],
  orb: [["Posición y tamaño", undefined, "sonidos activación cierre"]],
  integrations: [
    ["Escritorio", "desktop", "integraciones pantalla monitor ratón desktop chats nuevos"],
    ["Modo rápido", "desktop-fast"],
    ["Percepción local", "desktop-local", "ollama"],
    ["Compartir en Gemini Live", "desktop-live"],
    ["Accesibilidad", "a11y", "integraciones permisos ventana motor uia chats nuevos"],
    ["Modo rápido", "a11y-fast"],
    ["Atajos de teclado", "a11y-keyboard"],
    ["Capturas de ventanas", "a11y-capture"],
    ["Privacidad", "privacy", "proveedor datos privados"],
  ],
  browser: [["Extensión del navegador", undefined, "chrome brave edge emparejar desvincular puerto pestaña perfil captura"]],
  apps: [
    ["Imágenes con Codex", "images", "integraciones generar editar galería prompt chatgpt"],
    ["GitHub CLI", "github", "integraciones"],
    ["Blender en vivo", "blender", "integraciones puente"],
    ["HyperFrames", "hyperframes", "integraciones vídeo"],
    ["Dependencias", "runtime", "node ffmpeg"],
  ],
  remote: [
    ["Red y puerto", undefined, "vpn tailscale https"],
    ["Emparejar un móvil", undefined, "dispositivos qr"],
  ],
  about: [
    ["Versión y plataforma", "version"],
    ["Archivo de configuración", "config"],
    ["Actualizaciones", "updates", "claude code codex cli"],
  ],
};

const normalize = (s: string) =>
  s
    .toLowerCase()
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .trim();
const index = SECTIONS.flatMap(({ id: page, label: title, group }) => {
  const items: Entry[] = [[title], ...entries[page]];
  return items.map(([label, target, extra]) => {
    const scope = target?.startsWith("desktop") ? "Escritorio" : target?.startsWith("a11y") ? "Accesibilidad" : "";
    const path = [...new Set([group.category, group.label, scope || title].filter((part) => part && part !== label))].join(" · ");
    return { page, label, target, path, name: normalize(label), search: normalize([title, label, path, extra].join(" ")) };
  });
});

export function searchSettings(text: string, windows: boolean): SettingResult[] {
  const query = normalize(text);
  if (!query) return [];
  const words = query.split(/\s+/);
  const score = (name: string) => (name === query ? 0 : name.startsWith(query) ? 1 : name.includes(query) ? 2 : 3);
  return index
    .filter(
      (item) =>
        (windows || !["desktop-fast", "desktop-local", "desktop-live", "a11y-fast"].includes(item.target ?? "")) &&
        words.every((word) => item.search.includes(word)),
    )
    .sort((a, b) => score(a.name) - score(b.name));
}
