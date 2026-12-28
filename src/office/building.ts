/**
 * El campus de la oficina, con dos edificios unidos por un puente de cristal: la casa, donde
 * descansan los asistentes (una planta para cada uno), y Trex, donde trabajan (una planta
 * por cada proyecto a la vista en la barra lateral y un despacho por chat).
 *
 * Todo se mide en píxeles del dibujo: la columna 0 es el muro izquierdo de la casa y la
 * fila 0, lo más alto que llega un edificio. Las medidas de lo que ya viene dibujado (la
 * casa, la cueva, el puente y el sótano) son las de `scripts/office-art/campus.py`.
 */
import { FREE, LEISURE, LEISURE_W, LOOKS, LOUNGE, MAIL, MEETING, NOOK_GROW, NOOKS, OFFICE, STYLES, styleOf, type Agent, type Style } from "./rooms";
export type { Agent } from "./rooms";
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
  /** El otro asistente, si el chat es de dos. */
  partner: Agent | null;
};
export type OfficeProject = { id: string; name: string; /** El espacio de los chats fuera de los proyectos: vive en la planta baja. */ general?: boolean };

/** `office` y `meeting` son despachos con chat; `nook`, los cuartitos sin dueño; `den`, el rincón de un asistente en la casa. */
export type RoomKind = "office" | "meeting" | "free" | "nook" | "mail" | "lounge" | "lobby" | "servers" | "garage" | "den" | "canteen";
export type Room = {
  key: string;
  kind: RoomKind;
  /** Dibujo de la sala; null si ya viene en el del edificio. */
  art: string | null;
  x: number; y: number; w: number; h: number;
  /** Planta contada desde la calle: la baja es la 0 y el sótano, la -1. */
  level: number;
  /** Quién trabaja o vive aquí. */
  agent: Agent | null;
  chat: string | null;
  project: string | null;
};
/** Una planta de Trex con proyecto. `x` y `w` son su interior. */
export type Floor = {
  /** Sale del proyecto y no de la altura: sigue siendo la misma aunque se añada otra debajo. */
  key: string; level: number; x: number; y: number; w: number; h: number; style: Style; project: OfficeProject | null;
  /** Solo la primera planta de cada proyecto lleva su nombre. */
  sign: string | null;
  /** Tabiques entre sus salas. */
  walls: number[];
};
export type Building = {
  rooms: Room[];
  /** De arriba abajo; la última es la baja, donde vive General. */
  floors: Floor[];
  /** Fila de la acera. */
  street: number;
  /** La última planta es un ático: a su derecha queda una terraza. */
  attic: boolean;
};

export const WALL = 5;
export const PARTITION = 3;
export const SLAB = 8;
export const ROOM_H = 54;
export const GROUND_H = 64;
/** La casa, el hueco entre los dos edificios y Trex, de izquierda a derecha. */
export const HOUSE_W = 188;
export const HQ = { x: 236, w: 448 } as const;
export const WIDTH = HQ.x + HQ.w;
export const SHAFT = { x: 241, w: 26 } as const;
/** Interior de una planta de Trex, y lo que mide un ático. */
export const INSIDE = { x: 268, w: 411, attic: 244 } as const;
/** Alto de la casa, con su cúpula. */
const HOUSE_H = 288;
const PITCH = ROOM_H + SLAB;
const LOBBY_W = 226;
const SERVERS_W = 113;
/** El garaje llega hasta el muro derecho: su puerta da al túnel por el que sale la furgoneta. */
const GARAGE_X = 500;
/** Despachos de una planta antes de que los chats en reposo dejen sitio a los cuartitos. */
const ROOMY = 3;
/** En lo alto, uno menos: así cabe en un ático y queda terraza. */
const ROOMY_ATTIC = 2;

/** Trabaja, te necesita o acaba de terminar: está en su despacho y no en casa. */
export const awake = (chat: OfficeChat): boolean => chat.mood === "work" || chat.mood === "ask" || chat.mood === "done";

/** Fila donde empieza cada planta. Los dos edificios comparten alturas: por eso el puente es recto. */
export const topOf = (level: number, street: number): number => level > 0 ? street - GROUND_H - level * PITCH : level ? street + SLAB : street - GROUND_H;
/** Fila por la que se anda en cada planta. */
export const feetOf = (level: number, street: number): number => topOf(level, street) + (level ? ROOM_H : GROUND_H) - 3;

// ------------------------------------------------------------------ qué salas caben en una planta

type Nook = readonly [name: string, width: number];
const nooksOf = (style: (typeof STYLES)[number]): Nook[] => Object.entries(NOOKS[style]);
/** Lo que puede llevar una planta además de despachos: sus cuartitos y su sala de recreo. */
export type Fun = { nooks: readonly Nook[]; play: string };
const funOf = (style: (typeof STYLES)[number]): Fun => ({ nooks: nooksOf(style), play: LEISURE[style] });
/** Lo de otros estilos, una cosa de cada uno: para la segunda planta de un estilo que ya gastó lo suyo. */
const medley = (style: (typeof STYLES)[number], round: number): Fun => {
  const others = STYLES.filter(item => item !== style), other = (index: number) => others[(index + round * 4) % others.length];
  return { nooks: [0, 1, 2, 3].map(index => { const nooks = nooksOf(other(index)); return nooks[(index + round) % nooks.length]; }), play: LEISURE[other(4)] };
};
type Piece = { kind: RoomKind; art: string; min: number; grow: number; chat?: OfficeChat };
const total = (pieces: readonly Piece[], key: "min" | "grow"): number => pieces.reduce((sum, piece) => sum + piece[key], 0);
const officeSize = (chat: OfficeChat): { w: number; grow: number } => chat.partner ? MEETING : OFFICE;
/** ¿Caben estos despachos en una planta? */
const fits = (chats: readonly OfficeChat[]): boolean => chats.reduce((sum, chat) => sum + officeSize(chat).w + PARTITION, -PARTITION) <= INSIDE.w;

/**
 * Completa una planta con cuartitos hasta que no sobre ni un píxel: los del estilo del
 * proyecto primero, su sala de recreo si queda mucho sitio y, en último caso, alguno de
 * otro estilo. Devuelve null si no hay manera.
 */
export function furnish(width: number, offices: readonly Piece[], style: (typeof STYLES)[number], free: boolean, used: ReadonlySet<string>, mine: Fun = funOf(style)): Piece[] | null {
  const nooks = (from: readonly Nook[]): Piece[] => from.filter(([name]) => !used.has(name)).map(([art, min]) => ({ kind: "nook", art, min, grow: NOOK_GROW }));
  const own = nooks(mine.nooks), taken = new Set(mine.nooks.map(([name]) => name)), others = nooks(STYLES.filter(item => item !== style).flatMap(nooksOf).filter(([name]) => !taken.has(name)));
  const big: Piece[] = [...(used.has(mine.play) ? [] : [{ art: mine.play, min: LEISURE_W }]), { art: `meeting-${style}`, min: MEETING.w }].map(piece => ({ ...piece, kind: "nook", grow: 0 }));
  const desk: Piece[] = free ? [{ kind: "free", art: `free-${style}`, min: FREE.w, grow: FREE.grow }] : [];
  for (const borrowed of [0, 2, 4]) {
    const pool = [...desk, ...big, ...own, ...others.slice(0, borrowed)];
    let best = 0, score = -1;
    for (let mask = 0; mask < 1 << pool.length; mask++) {
      let count = offices.length, min = total(offices, "min"), max = min + total(offices, "grow"), points = 0;
      // La pecera es otra sala de reuniones: con una por planta basta.
      let tank = false, meeting = offices.some(piece => piece.kind === "meeting");
      for (let index = 0; index < pool.length; index++) if (mask >> index & 1) {
        const piece = pool[index];
        count++; min += piece.min; max += piece.min + piece.grow;
        points += piece.kind === "free" ? 50 : piece.grow ? 10 : 7;
        tank ||= piece.art === "tank"; meeting ||= piece.art.startsWith("meeting");
      }
      const gaps = (count - 1) * PARTITION;
      if (count && points > score && min + gaps <= width && max + gaps >= width && !(tank && meeting)) { best = mask; score = points; }
    }
    if (score >= 0) return [...offices, ...pool.filter((_, index) => best >> index & 1)];
  }
  return null;
}

/** Alterna despachos y cuartitos, para que ninguna planta sea una fila de puertas iguales. */
function mingle(offices: readonly Piece[], others: readonly Piece[]): Piece[] {
  const out: Piece[] = [];
  let a = 0, b = 0;
  while (a < offices.length || b < others.length) out.push(b >= others.length || a < offices.length && a / offices.length <= b / others.length ? offices[a++] : others[b++]);
  return out;
}

/** Reparte los chats de un proyecto en plantas. Quien está despierto siempre tiene despacho; los demás, mientras quede sitio para los cuartitos. */
function allot(chats: readonly OfficeChat[], roomy: number): OfficeChat[][] {
  const floors: OfficeChat[][] = [[]];
  for (const chat of chats.filter(awake)) {
    const last = floors[floors.length - 1];
    if (fits([...last, chat])) last.push(chat); else floors.push([chat]);
  }
  for (const chat of chats.filter(item => !awake(item)).sort((a, b) => b.updatedAt - a.updatedAt)) {
    floors.find(floor => floor.length < roomy && fits([...floor, chat]))?.push(chat);
  }
  const order = new Map(chats.map((chat, index) => [chat.id, index]));
  return floors.map(floor => floor.sort((a, b) => order.get(a.id)! - order.get(b.id)!));
}

/**
 * Qué despacho lleva cada chat: el que le toca por orden de llegada, salvo que esté cogido.
 * Si un asistente tiene más chats que despachos distintos, sigue con los de otro estilo.
 */
function decorator(chats: readonly OfficeChat[], style: Style): (chat: OfficeChat) => string {
  const taken = new Set<string>();
  return chat => {
    if (chat.partner) return `meeting-${style}`;
    const { agent } = chat, count = LOOKS[agent];
    const first = chats.filter(other => other.agent === agent && !other.partner).findIndex(other => other.id === chat.id);
    const looks = Array.from({ length: count }, (_, index) => (first + index) % count);
    const names = [style, ...STYLES.filter(item => item !== style)].flatMap(item => looks.map(look => `${agent}${look}-${item}`));
    const name = names.find(item => !taken.has(item)) ?? names[0];
    taken.add(name);
    return name;
  };
}

/**
 * Cada proyecto conserva su estilo: enseñar u ocultar uno no cambia de aspecto a los demás.
 * Si a dos les toca el mismo, el segundo toma uno que nadie más quiera. Con más proyectos que
 * estilos se empieza otra vuelta, sin repetir el de la planta de al lado.
 */
function dress(projects: readonly OfficeProject[]): Map<string, (typeof STYLES)[number]> {
  const styles = new Map<string, (typeof STYLES)[number]>();
  for (let from = 0; from < projects.length; from += STYLES.length) {
    const group = projects.slice(from, from + STYLES.length), free = new Set<string>(STYLES), below = from ? styles.get(projects[from - 1].id) : undefined;
    const take = (project: OfficeProject, not?: string): void => {
      const first = styleOf(project.name), style = STYLES.map((_, step) => STYLES[(first + step) % STYLES.length]).find(item => free.has(item) && item !== not)!;
      free.delete(style);
      styles.set(project.id, style);
    };
    take(group[0], below);
    for (const project of group) if (!styles.has(project.id) && free.has(STYLES[styleOf(project.name)])) take(project);
    for (const project of group) if (!styles.has(project.id)) take(project);
  }
  return styles;
}

/**
 * Levanta los dos edificios. `projects` son los que se ven en la barra lateral y en su orden:
 * cada uno tiene su planta, con chats o sin ellos. El primero queda junto al puente y los
 * demás se apilan encima.
 */
export function buildOffice(projects: readonly OfficeProject[], chats: readonly OfficeChat[]): Building {
  const of = (project: OfficeProject): OfficeChat[] => chats.filter(chat => chat.project === project.id);
  const general = projects.find(project => project.general) ?? null;
  const visible = projects.filter(project => !project.general);
  // En la planta baja caben dos despachos (o una sala de reuniones); si General tiene más chats despiertos, sube a una planta suya.
  const residents = general ? of(general) : [];
  const ranked = [...residents].sort((a, b) => Number(awake(b)) - Number(awake(a)) || b.updatedAt - a.updatedAt);
  const below = ranked[0]?.partner ? ranked.slice(0, 1) : ranked.filter(chat => !chat.partner).slice(0, 2);
  const above = residents.filter(chat => awake(chat) && !below.includes(chat));

  type Plan = { project: OfficeProject | null; style: (typeof STYLES)[number]; chats: OfficeChat[]; name: (chat: OfficeChat) => string; /** Cuál de las plantas de su proyecto es. */ nth: number };
  const styles = dress([...visible, ...(general && above.length ? [general] : [])]);
  const plans: Plan[] = [];
  const add = (project: OfficeProject, mine: readonly OfficeChat[], top: boolean): void => {
    const style = styles.get(project.id)!, name = decorator(mine, style);
    allot(mine, top ? ROOMY_ATTIC : ROOMY).forEach((group, index) => plans.push({ project, style, chats: group, name, nth: index }));
  };
  const last = above.length ? null : visible.length > 1 ? visible[visible.length - 1] : null;
  for (const project of visible) add(project, of(project), project === last);
  if (general && above.length) add(general, above, visible.length > 0);
  if (!plans.length) plans.push({ project: null, style: STYLES[0], chats: [], name: () => "", nth: 0 });

  const street = Math.max(HOUSE_H, GROUND_H + SLAB + plans.length * PITCH);
  const rooms: Room[] = [], floors: Floor[] = [];
  // Los cuartitos de los estilos a la vista son de sus plantas: nadie se los pide prestados antes.
  const used = new Set<string>();
  const reserved = (style: Style): string[] => plans.filter(plan => plan.style !== style).flatMap(plan => Object.keys(NOOKS[plan.style]));
  let attic = false;

  /** Coloca las salas de izquierda a derecha y reparte entre ellas los píxeles que sobran. */
  const lay = (pieces: readonly Piece[], base: { key: string; x: number; y: number; h: number; level: number; project: string | null }, width: number): number[] => {
    let spare = width - total(pieces, "min") - (pieces.length - 1) * PARTITION, x = base.x;
    const grown = pieces.map(() => 0);
    while (spare > 0) {
      const before = spare;
      pieces.forEach((piece, index) => { if (spare > 0 && grown[index] < piece.grow) { grown[index]++; spare--; } });
      if (spare === before) break;
    }
    return pieces.map((piece, index) => {
      const w = piece.min + grown[index];
      rooms.push({ key: piece.chat?.id ?? (piece.kind === "mail" ? "mail" : `${piece.art}@${base.key}`), kind: piece.kind, art: piece.art, x, y: base.y, w, h: base.h, level: base.level,
        agent: piece.chat?.agent ?? null, chat: piece.chat?.id ?? null, project: base.project });
      x += w + PARTITION;
      return x - PARTITION;
    }).slice(0, -1);
  };
  const office = (chat: OfficeChat, art: string): Piece => ({ kind: chat.partner ? "meeting" : "office", art, min: officeSize(chat).w, grow: officeSize(chat).grow, chat });

  const worn = new Map<Style, number>();
  plans.forEach((plan, index) => {
    const level = index + 1, y = topOf(level, street), offices = plan.chats.map(chat => office(chat, plan.name(chat)));
    const top = index === plans.length - 1, taken = new Set([...used, ...reserved(plan.style)]), round = worn.get(plan.style) ?? 0;
    worn.set(plan.style, round + 1);
    const fill = (width: number, free: boolean): Piece[] | null => furnish(width, offices, plan.style, free, taken)
      ?? (round ? furnish(width, offices, plan.style, free, new Set(), medley(plan.style, round)) : null);
    // En un ático con dos despachos no cabe además uno libre: el chat nuevo se abre desde la ficha de la planta.
    const small = top && index > 0 && offices.length <= 2 ? fill(INSIDE.attic, !!plan.project && offices.length < 2) : null;
    const pieces = small ?? fill(INSIDE.w, !!plan.project) ?? furnish(INSIDE.w, offices, plan.style, !!plan.project, new Set()) ?? offices;
    if (small) attic = true;
    for (const piece of pieces) if (piece.kind === "nook") used.add(piece.art);
    // Los cuartitos empiezan por uno distinto en cada estilo: así los despachos libres no quedan en columna.
    const others = pieces.slice(offices.length), turn = (STYLES.indexOf(plan.style) * 2 + round) % (others.length || 1);
    const key = plan.project ? `floor-${plan.project.id}${plan.nth ? `-${plan.nth}` : ""}` : "floor-empty";
    const w = small ? INSIDE.attic : INSIDE.w, base = { key, x: INSIDE.x, y, h: ROOM_H, level, project: plan.project?.id ?? null };
    floors.unshift({ key, level, x: INSIDE.x, y, w, h: ROOM_H, style: plan.style, project: plan.project, sign: plan.nth ? null : plan.project?.name ?? null,
      walls: lay(mingle(offices, [...others.slice(turn), ...others.slice(0, turn)]), base, w) });
  });

  // Planta baja: el vestíbulo y, al fondo, General con el correo.
  const y = topOf(0, street), start = INSIDE.x + LOBBY_W + PARTITION, w = INSIDE.x + INSIDE.w - start;
  const plain = { agent: null, chat: null, project: null };
  rooms.push({ key: "lobby", kind: "lobby", art: "lobby", x: INSIDE.x, y, w: LOBBY_W, h: GROUND_H, level: 0, ...plain });
  const name = decorator(residents, "general"), own = below.map(chat => office(chat, name(chat)));
  if (own.length < 2) {
    // Con General oculto en la barra, su despacho es una sala de espera.
    const free: Piece = general ? { kind: "free", art: "free-general", min: FREE.w, grow: FREE.grow } : { kind: "lounge", art: "lounge", min: LOUNGE.w, grow: LOUNGE.grow };
    own.push(own.length && own[0].kind === "office" ? { kind: "mail", art: "mail", min: MAIL.w, grow: MAIL.grow } : free);
    if (!below.length) own.push({ kind: "mail", art: "mail", min: MAIL.w, grow: MAIL.grow });
  }
  floors.push({ key: "floor-ground", level: 0, x: start, y, w, h: GROUND_H, style: "general", project: general, sign: general?.name ?? null, walls: [start - PARTITION, ...lay(own, { key: "floor-ground", x: start, y, h: GROUND_H, level: 0, project: general?.id ?? null }, w)] });

  const under = topOf(-1, street);
  rooms.push({ key: "servers", kind: "servers", art: "servers", x: INSIDE.x, y: under, w: SERVERS_W, h: ROOM_H, level: -1, ...plain });
  rooms.push({ key: "garage", kind: "garage", art: null, x: GARAGE_X, y: under, w: INSIDE.x + INSIDE.w - GARAGE_X, h: ROOM_H, level: -1, ...plain });

  // La casa viene dibujada entera: aquí solo se dice dónde está cada rincón.
  const den = (agent: Agent, level: number, box = { x: WALL, y: topOf(level, street), w: 178, h: ROOM_H }): Room => ({ key: `den-${agent}`, kind: "den", art: null, ...box, level, ...plain, agent });
  rooms.push(den("agy", 3, { x: 0, y: street - HOUSE_H, w: HOUSE_W, h: 92 }), den("codex", 2), den("claude", 1),
    { key: "canteen", kind: "canteen", art: null, x: WALL, y, w: 178, h: GROUND_H, level: 0, ...plain }, den("trex", -1));
  return { rooms, floors, street, attic };
}

// ------------------------------------------------------------------ dónde está cada uno

export type Pose = "work" | "ask" | "done" | "coffee" | "sleep" | "talk" | "walk";
/** Sitio de un dinosaurio: esquina de su celda de 60 × 48 y hacia dónde mira. */
export type Spot = {
  agent: Agent; x: number; y: number; flip: boolean; pose: Pose; room: string; level: number;
  /** Cuál de los sitios de la sala ocupa. */
  seat: number;
  /** Corre de un lado a otro esta distancia, en vez de quedarse quieto. */
  lap?: number;
};

const DESK: Record<Agent, { y: number } & Record<"work" | "ask" | "done", number>> = {
  claude: { y: 5, work: 7, ask: -5, done: -3 },
  codex: { y: 1, work: 4, ask: 4, done: 4 },
  trex: { y: 5, work: 4, ask: 2, done: 2 },
  agy: { y: 3, work: -5, ask: -7, done: -5 },
};
type Seat = { pose: Pose; x: number; y: number; flip?: boolean; lap?: number };
/** Sitios de cada rincón de la casa, por orden de preferencia. */
const DENS: Record<Agent, readonly Seat[]> = {
  claude: [{ pose: "coffee", x: 28, y: 5 }, { pose: "coffee", x: 90, y: 5 }],
  codex: [{ pose: "walk", x: -7, y: 5, lap: 42 }, { pose: "sleep", x: 79, y: 1 }, { pose: "coffee", x: 111, y: 5 }],
  trex: [{ pose: "sleep", x: 2, y: -2 }, { pose: "coffee", x: 64, y: 5 }],
  agy: [{ pose: "sleep", x: 42, y: 27 }, { pose: "sleep", x: 100, y: 38 }],
};
/** El comedor. De la barra del techo solo se cuelga quien vuela. */
const TABLES: readonly Seat[] = [{ pose: "coffee", x: -1, y: 15 }, { pose: "sleep", x: 56, y: 7 }, { pose: "coffee", x: 112, y: 15 }];
const RAIL: Seat = { pose: "sleep", x: 17, y: 16 };

/** El segundo asistente de un chat de dos se sienta enfrente mientras el chat está despierto. */
export const partnerId = (chat: string): string => `${chat}+`;
export const denOf = (agent: Agent): string => `den-${agent}`;

export type Placement = { spots: Map<string, Spot>; /** Chats que no caben a la vista en cada rincón de la casa. */ hidden: Map<string, number> };

/**
 * Coloca a todos. Quien está despierto, en su despacho. Los demás, en casa: cada uno en la
 * planta de su asistente, y en el comedor, el último en responder y los que ya no caben en
 * la suya. Quien sigue en la misma sala que `before` no cambia de asiento.
 */
export function placeAll(building: Building, chats: readonly OfficeChat[], before: ReadonlyMap<string, Spot> = new Map()): Placement {
  const spots = new Map<string, Spot>(), hidden = new Map<string, number>();
  const rooms = new Map(building.rooms.map(room => [room.key, room]));
  const at = (room: Room, agent: Agent, seat: Seat, index = 0): Spot =>
    ({ agent, x: room.x + seat.x, y: room.y + seat.y, flip: !!seat.flip, pose: seat.pose, room: room.key, level: room.level, seat: index, ...seat.lap && { lap: seat.lap } });

  const resting: OfficeChat[] = [];
  for (const chat of chats) {
    const office = rooms.get(chat.id);
    if (!awake(chat) || !office) { resting.push(chat); continue; }
    const { agent, partner } = chat, pose = chat.mood as "work" | "ask" | "done", drop = office.h - ROOM_H;
    if (!partner) { spots.set(chat.id, at(office, agent, { pose, x: DESK[agent][pose], y: DESK[agent].y + drop })); continue; }
    const height = (who: Agent): number => (who === "agy" ? 3 : 5) + drop;
    spots.set(chat.id, at(office, agent, { pose: pose === "work" ? "talk" : pose, x: agent === "agy" ? -4 : -6, y: height(agent) }));
    spots.set(partnerId(chat.id), at(office, partner, { pose: "talk", x: 54, y: height(partner), flip: true }));
  }

  resting.sort((a, b) => Number(a.mood === "off") - Number(b.mood === "off") || b.updatedAt - a.updatedAt || (a.id < b.id ? -1 : 1));
  const guests: OfficeChat[] = [], hangs = (chat: OfficeChat): boolean => chat.agent === "agy";
  const invite = (chat: OfficeChat | undefined): void => {
    if (chat && chat.mood === "idle" && !guests.includes(chat) && (hangs(chat) ? !guests.some(hangs) : guests.filter(guest => !hangs(guest)).length < TABLES.length)) guests.push(chat);
  };
  if (resting.length > 2) invite(resting[0]);
  for (const chat of resting) {
    if (resting.filter(other => other.agent === chat.agent && !guests.includes(other)).length > DENS[chat.agent].length) invite(chat);
  }

  /** Sienta a un grupo: primero quien ya tenía asiento ahí, luego el resto en los libres. */
  const settle = (room: Room, group: readonly OfficeChat[], seats: readonly Seat[]): void => {
    const free = new Set(seats.keys());
    const kept = group.filter(chat => { const last = before.get(chat.id); return last?.room === room.key && free.delete(last.seat); });
    for (const chat of group) {
      const seat = kept.includes(chat) ? before.get(chat.id)!.seat : free.values().next().value;
      if (seat === undefined) { hidden.set(room.key, (hidden.get(room.key) ?? 0) + 1); continue; }
      free.delete(seat);
      spots.set(chat.id, at(room, chat.agent, seats[seat], seat));
    }
  };
  const canteen = rooms.get("canteen")!;
  settle(canteen, guests.filter(chat => !hangs(chat)), TABLES);
  for (const chat of guests.filter(hangs)) spots.set(chat.id, at(canteen, chat.agent, RAIL, TABLES.length));
  for (const agent of Object.keys(DENS) as Agent[]) {
    settle(rooms.get(denOf(agent))!, resting.filter(chat => chat.agent === agent && !guests.includes(chat)), DENS[agent]);
  }
  return { spots, hidden };
}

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
  return { chat: null, action: null, text: chats.length ? "Todo está en calma: tus asistentes descansan en casa." : "La oficina está vacía. Abre un chat para estrenarla." };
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
