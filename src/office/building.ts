/**
 * El edificio de la oficina: una planta por proyecto y un despacho por chat.
 *
 * Todo se mide en píxeles del dibujo, desde la esquina superior izquierda del
 * último forjado. De arriba abajo: plantas de proyecto, planta común (terminales,
 * reuniones y cafetería) y planta baja (vestíbulo y garaje).
 */
export type Agent = "claude" | "codex" | "trex" | "agy";
/** Qué hace un chat: trabaja, te necesita, ha terminado y no lo has visto, está en espera o su proceso se cerró. */
export type Mood = "work" | "ask" | "done" | "idle" | "off";

export type OfficeNeed = {
  kind: "permission" | "question" | "plan";
  /** Id de la petición, para responderla; null si solo se puede ver en el chat. */
  item: string | null;
  label: string;
  /** Todo lo que pide, sin recortar. Sin esto no se puede responder desde aquí. */
  full: string | null;
  /** Es un comando: se lee entero de un vistazo. */
  command: boolean;
  /** Para qué lo pide, si el asistente lo dijo. */
  note: string | null;
};
export type OfficeChat = {
  id: string;
  project: string;
  agent: Agent;
  title: string;
  /** Nombre del perfil: «Claude Code», «Codex trabajo»… */
  profile: string;
  mood: Mood;
  /** Qué hace ahora («Editando App.tsx»). */
  activity: string | null;
  need: OfficeNeed | null;
  tasks: { done: number; total: number };
  updatedAt: number;
  /** Subagentes trabajando ahora mismo: sus crías. */
  babies: string[];
  /** Con quién se reúne, si el chat es de dos agentes y están trabajando. */
  partner: Agent | null;
};
export type OfficeProject = { id: string; name: string };

export type RoomKind = Agent | "free" | "arcade" | "archive" | "greenhouse" | "servers" | "meeting" | "cafe" | "lobby" | "garage";
export type Room = {
  key: string;
  kind: RoomKind;
  x: number; y: number; w: number; h: number;
  /** Planta contada desde la calle: la baja es la 0. */
  level: number;
  /** Variante de color del despacho. */
  look: number;
  /** Dibujado en espejo, para que dos despachos iguales no parezcan copias. */
  flip: boolean;
  chat: string | null;
  project: string | null;
};
export type Floor = { level: number; /** Altura del techo de la planta. */ y: number; h: number; project: OfficeProject | null; /** Solo la primera planta de cada proyecto lleva su nombre. */ sign: string | null };
export type Building = { rooms: Room[]; floors: Floor[]; street: number };

export const WIDTH = 396;
export const WALL = 5;
export const ROOM_W = 113;
export const ROOM_H = 54;
export const SLAB = 8;
export const GROUND_H = 64;
export const SLOTS = [5, 118, 278] as const;
export const SHAFT = { x: 231, w: 26 } as const;
export const CORRIDOR = { x: 257, w: 21 } as const;
/** Eje del tubo que baja por los pasillos. */
export const TUBE = 271;
const PITCH = ROOM_H + SLAB;
const LOOKS: Record<Agent, number> = { claude: 3, codex: 2, trex: 1, agy: 1 };
const SPARE: RoomKind[] = ["arcade", "greenhouse", "archive"];

export const isAgentRoom = (kind: RoomKind): kind is Agent => kind in LOOKS;

const seed = (text: string): number => {
  let hash = 2166136261;
  for (let index = 0; index < text.length; index++) hash = Math.imul(hash ^ text.charCodeAt(index), 16777619);
  return hash >>> 0;
};

/**
 * Reparte los chats. Un proyecto con más chats que despachos ocupa varias plantas; el
 * proyecto activo tiene planta aunque esté vacía, para poder abrir ahí el primer chat.
 */
export function buildOffice(projects: readonly OfficeProject[], chats: readonly OfficeChat[], activeProject: string | null): Building {
  const plans: { project: OfficeProject; chats: OfficeChat[]; first: boolean; start: number }[] = [];
  for (const project of projects) {
    const mine = chats.filter(chat => chat.project === project.id);
    if (!mine.length && project.id !== activeProject) continue;
    for (let start = 0; start === 0 || start < mine.length; start += SLOTS.length) {
      plans.push({ project, chats: mine.slice(start, start + SLOTS.length), first: start === 0, start });
    }
  }
  const rooms: Room[] = [];
  const floors: Floor[] = [];
  const seen = new Map<string, number>();
  plans.forEach((plan, index) => {
    const y = SLAB + index * PITCH;
    const level = plans.length + 1 - index;
    floors.push({ level, y, h: ROOM_H, project: plan.project, sign: plan.first ? plan.project.name : null });
    let spare = seed(plan.project.id);
    SLOTS.forEach((x, slot) => {
      const chat = plan.chats[slot];
      const base = { x, y, w: ROOM_W, h: ROOM_H, level, project: plan.project.id };
      if (chat) {
        const nth = seen.get(`${plan.project.id} ${chat.agent}`) ?? 0;
        seen.set(`${plan.project.id} ${chat.agent}`, nth + 1);
        rooms.push({ ...base, key: chat.id, kind: chat.agent, look: nth % LOOKS[chat.agent], flip: nth % 2 === 1, chat: chat.id });
      } else {
        const free = slot === plan.chats.length;
        rooms.push({ ...base, key: `${free ? "free" : "spare"}-${plan.project.id}-${plan.start + slot}`, kind: free ? "free" : SPARE[spare++ % SPARE.length], look: 0, flip: false, chat: null });
      }
    });
  });
  const common = SLAB + plans.length * PITCH;
  floors.push({ level: 1, y: common, h: ROOM_H, project: null, sign: null });
  (["servers", "meeting", "cafe"] as const).forEach((kind, slot) =>
    rooms.push({ key: kind, kind, x: SLOTS[slot], y: common, w: ROOM_W, h: ROOM_H, level: 1, look: 0, flip: false, chat: null, project: null }));
  const ground = common + PITCH;
  floors.push({ level: 0, y: ground, h: GROUND_H, project: null, sign: null });
  rooms.push({ key: "lobby", kind: "lobby", x: SLOTS[0], y: ground, w: ROOM_W * 2, h: GROUND_H, level: 0, look: 0, flip: false, chat: null, project: null });
  rooms.push({ key: "garage", kind: "garage", x: CORRIDOR.x, y: ground, w: CORRIDOR.w + ROOM_W, h: GROUND_H, level: 0, look: 0, flip: false, chat: null, project: null });
  return { rooms, floors, street: ground + GROUND_H };
}

// ------------------------------------------------------------------ dónde está cada uno

export type Pose = "work" | "ask" | "done" | "coffee" | "sleep" | "nap" | "talk" | "walk";
/** Sitio de un dinosaurio: esquina de su celda de 60 × 48 y hacia dónde mira. */
export type Spot = { x: number; y: number; flip: boolean; pose: Pose; room: string; level: number };

const DESK: Record<Agent, Partial<Record<Pose, [number, number]>>> = {
  claude: { work: [32, 5], ask: [20, 5], done: [22, 5], nap: [22, 5] },
  codex: { work: [20, 1], ask: [20, 1], done: [20, 1], nap: [16, 1] },
  trex: { work: [19, 5], ask: [17, 5], done: [17, 5], nap: [14, 5] },
  agy: { work: [19, 3], ask: [17, 3], done: [19, 3], nap: [-16, 8] },
};
/** Celda en espejo dentro de un despacho en espejo. */
const mirrored = (x: number): number => ROOM_W - 60 - x;

const at = (room: Room, pose: Pose, x: number, y: number, flip = false): Spot =>
  ({ x: room.x + (room.flip ? mirrored(x) : x), y: room.y + y, flip: flip !== room.flip, pose, room: room.key, level: room.level });

/** Sitio libre en la cafetería. La barra colgante es solo para quien vuela. */
const CAFE = [
  { id: "bar", pose: "coffee", x: -1, y: 5 },
  { id: "sofa", pose: "sleep", x: 56, y: -3 },
] as const;
const RAIL = { pose: "sleep", x: 17, y: 6 } as const;

/**
 * Coloca a todos: quien trabaja o te necesita está en su despacho, la pareja que se reúne
 * en la sala, y de los que esperan, los últimos en hablar bajan a la cafetería. El resto
 * duerme en su despacho con la luz apagada.
 */
export function placeAll(building: Building, chats: readonly OfficeChat[]): Map<string, Spot> {
  const spots = new Map<string, Spot>();
  const room = (key: string): Room | undefined => building.rooms.find(item => item.key === key);
  const meeting = room("meeting")!, cafe = room("cafe")!;
  const host = chats.filter(chat => chat.partner && chat.mood === "work").sort((a, b) => b.updatedAt - a.updatedAt)[0];
  const seats: (typeof CAFE)[number][] = [...CAFE];
  let rail = true;
  for (const chat of [...chats].sort((a, b) => b.updatedAt - a.updatedAt || (a.id < b.id ? -1 : 1))) {
    const office = room(chat.id);
    if (!office) continue;
    if (chat === host) {
      spots.set(chat.id, at(meeting, "talk", chat.agent === "agy" ? -4 : -6, chat.agent === "agy" ? 3 : 5));
      spots.set(PARTNER, at(meeting, "talk", 54, chat.partner === "agy" ? 3 : 5, true));
      continue;
    }
    if (chat.mood === "idle") {
      if (chat.agent === "agy" && rail) { rail = false; spots.set(chat.id, at(cafe, RAIL.pose, RAIL.x, RAIL.y)); continue; }
      const seat = chat.agent === "agy" ? undefined : seats.shift();
      if (seat) { spots.set(chat.id, at(cafe, seat.pose, seat.x, seat.y)); continue; }
    }
    const pose: Pose = chat.mood === "work" || chat.mood === "ask" || chat.mood === "done" ? chat.mood : "nap";
    const [x, y] = DESK[chat.agent][pose]!;
    spots.set(chat.id, at(office, pose, x, y));
  }
  return spots;
}
/** El segundo participante de una reunión: no tiene despacho propio. */
export const PARTNER = "partner";
/** Quién se sienta enfrente en la reunión que se ve ahora. */
export const partnerOf = (chats: readonly OfficeChat[]): Agent | null =>
  chats.filter(chat => chat.partner && chat.mood === "work").sort((a, b) => b.updatedAt - a.updatedAt)[0]?.partner ?? null;

// ------------------------------------------------------------------ resumen y tareas

const plural = (count: number, one: string, many: string): string => count === 1 ? one : `${count} ${many}`;

export type Summary = { text: string; /** Chat al que lleva el botón. */ chat: string | null; action: "ask" | "done" | null };

/** Una frase con lo que pasa; primero, lo que espera por ti. */
export function summarize(chats: readonly OfficeChat[]): Summary {
  const by = (mood: Mood): OfficeChat[] => chats.filter(chat => chat.mood === mood).sort((a, b) => b.updatedAt - a.updatedAt);
  const ask = by("ask"), done = by("done"), work = by("work");
  if (ask.length === 1) {
    const [chat] = ask;
    return { chat: chat.id, action: "ask", text: chat.need?.label ? `«${chat.title}» te necesita: ${chat.need.label}` : `«${chat.title}» espera tu respuesta.` };
  }
  if (ask.length) return { chat: ask[0].id, action: "ask", text: `${ask.length} chats esperan tu respuesta.` };
  const babies = work.reduce((sum, chat) => sum + chat.babies.length, 0);
  const working = work.length ? `${work.length === 1 ? `«${work[0].title}» está trabajando` : `${work.length} chats están trabajando`}${babies ? ` con ${plural(babies, "un subagente", "subagentes")}` : ""}` : "";
  if (done.length) {
    const ended = done.length === 1 ? `«${done[0].title}» ha terminado` : `${done.length} chats han terminado`;
    return { chat: done[0].id, action: "done", text: working ? `${ended} y ${working}.` : `${ended}.` };
  }
  if (working) return { chat: null, action: null, text: `${working}.` };
  return { chat: null, action: null, text: chats.length ? "Todo está en calma: nadie está trabajando." : "La oficina está vacía. Abre un chat para estrenarla." };
}

/** Huesos a la vista: los ocho cuando no queda nada pendiente. */
export function bonesShown(chats: readonly OfficeChat[]): { done: number; total: number; bones: number } {
  // Las tareas de un chat en reposo ya no cuentan si las terminó todas.
  const open = chats.filter(chat => chat.tasks.total > 0 && (chat.mood !== "idle" && chat.mood !== "off" || chat.tasks.done < chat.tasks.total));
  const done = open.reduce((sum, chat) => sum + chat.tasks.done, 0), total = open.reduce((sum, chat) => sum + chat.tasks.total, 0);
  return { done, total, bones: total ? done === total ? 8 : Math.min(7, Math.floor(done / total * 8)) : 8 };
}

/** De dormido (0) a en erupción (4), según el plan más gastado. */
export const lavaLevel = (percent: number | null): number =>
  percent === null || percent < 10 ? 0 : percent < 40 ? 1 : percent < 70 ? 2 : percent < 90 ? 3 : 4;

/** De quién es un perfil, para elegir su dinosaurio. */
export const agentOf = (provider: string): Agent => provider === "antigravity" ? "agy" : provider === "codex" || provider === "trex" ? provider : "claude";
