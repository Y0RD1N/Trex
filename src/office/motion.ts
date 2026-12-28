/**
 * Lo que se mueve por el campus: dinosaurios que van de casa al despacho y vuelven, crías
 * con encargos, un ascensor para todos y cápsulas entre despachos. No dibuja nada ni conoce
 * el reloj: `step` avanza los segundos que le digan.
 */
import { denOf, feetOf, HOUSE_W, HQ, SHAFT, SLAB, WIDTH, type Agent, type Building, type Room, type Spot } from "./building";

/** Un paso del recorrido: andar hasta una x, subir por la escalera de la casa o ir en ascensor. */
type Leg = { to: "x"; x: number } | { to: "climb"; level: number } | { to: "lift"; level: number };
type Place = { x: number; level: number };
export type Walker = {
  id: string;
  agent: Agent;
  baby: boolean;
  /** Las crías llevan el encargo a la ida y vuelven con las manos vacías. */
  loaded: boolean;
  /** Centro del cuerpo y fila de los pies. */
  x: number;
  feet: number;
  level: number;
  flip: boolean;
  legs: Leg[];
  riding: "no" | "waiting" | "inside";
};
export type Capsule = { id: string; points: [number, number][]; done: number };

const ADULT_SPEED = 46;
const BABY_SPEED = 28;
const CLIMB_SPEED = 38;
const LIFT_SPEED = 64;
const CAPSULE_SPEED = 110;
const RUN_SPEED = 24;
/** La furgoneta arranca despacio y se pierde de vista al fondo del túnel; al volver, frena al llegar. */
const VAN_SPEED = { start: 18, top: 110, pickup: .8 } as const;
const VAN_GONE = 900, VAN_BACK = 400;
const DOOR = SHAFT.x + SHAFT.w / 2;
/** Escalera y barra de bomberos de la casa: se sube por una y se baja por la otra. */
const LADDER = 171, POLE = 179;
/** Por dónde se pasa de un edificio a otro: el puente, o la galería de la cueva. */
const BRIDGE = 1, TUNNEL = -1;
/** Las cápsulas bajan pegadas al hueco del ascensor. */
const TUBE = SHAFT.x + SHAFT.w - 2;
/** Más gente que esta moviéndose a la vez sería un atasco: el resto aparece ya en su sitio. */
const MAX_WALKERS = 8;
const MAX_BABIES = 6;
const MAX_CAPSULES = 8;
/** Centro del cuerpo dentro de la celda de 60 de un adulto y de una cría. */
export const ADULT_CENTER = 25;
export const BABY_CENTER = 27;

const approach = (from: number, to: number, by: number): number => Math.abs(to - from) <= by ? to : from + Math.sign(to - from) * by;
const centerOf = (spot: Spot): Place => ({ x: spot.x + (spot.flip ? 60 - ADULT_CENTER : ADULT_CENTER), level: spot.level });
const home = (x: number): boolean => x < (HOUSE_W + HQ.x) / 2;

/** Camino entre dos puntos del campus. */
export function route(from: Place, to: Place): Leg[] {
  const legs: Leg[] = [], start = home(from.x), end = home(to.x);
  let { level } = from;
  const change = (inside: boolean, next: number): void => {
    if (level === next) return;
    // A la cueva no llega la barra: solo la escalera.
    legs.push({ to: "x", x: inside ? next < level && next >= 0 ? POLE : LADDER : DOOR }, inside ? { to: "climb", level: next } : { to: "lift", level: next });
    level = next;
  };
  if (start !== end) change(start, from.level === TUNNEL || to.level === TUNNEL ? TUNNEL : BRIDGE);
  change(end, to.level);
  legs.push({ to: "x", x: to.x });
  return legs;
}

export class Traffic {
  walkers: Walker[] = [];
  capsules: Capsule[] = [];
  lift = { y: 0, level: 0, passenger: null as string | null };
  /** Lo que se ha alejado la furgoneta de su plaza; null si no está. */
  van = { parked: null as boolean | null, away: null as number | null };
  private building: Building;
  private queue: string[] = [];
  private homes = new Map<string, { agent: Agent; room: string; turn: number }>();

  constructor(building: Building) {
    this.building = building;
    this.lift.y = this.feet(0);
  }

  private feet(level: number): number { return feetOf(level, this.building.street); }
  private room(key: string): Room | undefined { return this.building.rooms.find(item => item.key === key); }

  /** Cambian las plantas o los despachos: cada uno sigue su camino, salvo quien iba o venía de una planta que ahora es otra. */
  rebuild(building: Building): void {
    const drop = building.street - this.building.street;
    const owners = (item: Building): Map<number, string | null> => new Map(item.floors.map(floor => [floor.level, floor.project?.id ?? null]));
    const now = owners(building), was = owners(this.building);
    const moved = (level: number): boolean => level > 0 && now.get(level) !== was.get(level);
    this.building = building;
    this.capsules = [];
    const lost = (walker: Walker): boolean => !home(walker.x) && moved(walker.level) || walker.legs.some(leg => leg.to === "lift" && moved(leg.level));
    for (const walker of this.walkers.filter(lost)) this.leaveQueue(walker.id);
    this.walkers = this.walkers.filter(walker => !lost(walker));
    for (const walker of this.walkers) walker.feet += drop;
    for (const id of [...this.homes.keys()]) if (!this.walkers.some(walker => walker.id === id)) this.homes.delete(id);
    this.lift.y += drop;
    if (moved(this.lift.level)) this.lift = { y: this.feet(0), level: 0, passenger: null };
  }

  /** Un dinosaurio cambia de sala andando. Devuelve false si hay demasiada gente y debe aparecer ya allí. */
  travel(id: string, from: Spot, to: Spot): boolean {
    const current = this.walkers.find(walker => walker.id === id), target = centerOf(to);
    if (current) {
      // A media escalera o dentro del ascensor, termina ese tramo y desde ahí sigue hacia el sitio nuevo.
      const [leg] = current.legs;
      if (leg && leg.to !== "x" && current.riding !== "waiting") current.legs = [leg, ...route({ x: current.x, level: leg.level }, target)];
      else { this.leaveQueue(id); current.riding = "no"; current.legs = route(current, target); }
      return true;
    }
    if (this.walkers.filter(walker => !walker.baby).length >= MAX_WALKERS) return false;
    const start = centerOf(from);
    this.walkers.push({ id, agent: to.agent, baby: false, loaded: false, ...start, feet: this.feet(start.level), flip: from.flip, legs: route(start, target), riding: "no" });
    return true;
  }

  /** El segundo asistente de un chat de dos sale de su rincón de la casa. */
  summon(id: string, to: Spot): boolean {
    const den = this.room(denOf(to.agent));
    return !!den && this.travel(id, { ...to, x: den.x + den.w / 2, level: den.level, flip: false }, to);
  }

  /** Quien ya no tiene sitio (se cerró su chat o ya no cabe a la vista) deja de andar. */
  keep(ids: { has: (id: string) => boolean }): void {
    for (const walker of this.walkers) if (!walker.baby && !ids.has(walker.id)) this.leaveQueue(walker.id);
    this.walkers = this.walkers.filter(walker => walker.baby || ids.has(walker.id));
  }

  /** Hay cambios por subir (la furgoneta espera en el garaje) o ya no los hay (se los lleva). La primera vez, y con `now`, ya está en su sitio. */
  park(parked: boolean | null, now: boolean): void {
    const { van } = this;
    if (parked === null) return;
    if (now || van.parked === null) van.away = parked ? 0 : null;
    else if (parked && !van.parked) van.away = Math.min(van.away ?? VAN_BACK, VAN_BACK);
    van.parked = parked;
  }

  private moveVan(seconds: number): void {
    const { van } = this;
    if (van.away === null) return;
    van.away = approach(van.away, van.parked ? 0 : VAN_GONE, Math.min(VAN_SPEED.top, VAN_SPEED.start + van.away * VAN_SPEED.pickup) * seconds);
    if (van.away === VAN_GONE) van.away = null;
  }

  /** Las crías de cada despacho. Las que ya no están terminan el paseo y desaparecen. */
  setBabies(babies: readonly { id: string; agent: Agent; room: string }[]): void {
    const wanted = new Map(babies.slice(0, MAX_BABIES).map(baby => [baby.id, baby]));
    for (const id of [...this.homes.keys()]) if (!wanted.has(id)) this.homes.delete(id);
    for (const [id, baby] of wanted) {
      const room = this.room(baby.room);
      if (this.homes.has(id) || !room) continue;
      this.homes.set(id, { agent: baby.agent, room: baby.room, turn: this.homes.size });
      this.walkers = this.walkers.filter(walker => walker.id !== id);
      this.walkers.push({ id, agent: baby.agent, baby: true, loaded: true, ...this.doorstep(room), feet: this.feet(room.level), flip: false, legs: [], riding: "no" });
    }
  }

  private doorstep(room: Room): Place { return { x: room.x + room.w / 2 - 14, level: room.level }; }

  /** Siguiente encargo de una cría: a la ida lleva algo al garaje, a los servidores, al vestíbulo o a la guardería de su planta; a la vuelta, a casa. */
  private errand(walker: Walker): void {
    const office = this.homes.get(walker.id), room = office && this.room(office.room);
    if (!office || !room) return;
    const door = this.doorstep(room);
    if (walker.loaded && walker.level === door.level && Math.abs(walker.x - door.x) < 1) {
      const middle = (stop: Room | undefined, shift = 0): Place[] => stop ? [{ x: stop.x + stop.w / 2 + shift, level: stop.level }] : [];
      const nursery = this.building.rooms.find(item => item.level === room.level && item.art === "nursery");
      const stops = [...middle(nursery), ...middle(this.room("garage")), ...middle(this.room("servers"), 18), ...middle(this.room("lobby"))];
      walker.legs = route(walker, stops[office.turn++ % stops.length]);
      return;
    }
    walker.loaded = !walker.loaded;
    if (!walker.loaded) walker.legs = route(walker, door);
  }

  private leaveQueue(id: string): void {
    this.queue = this.queue.filter(item => item !== id);
    if (this.lift.passenger === id) this.lift.passenger = null;
  }

  /** Cápsula de un chat a otro, por los forjados y el hueco del ascensor. Quien no tiene despacho la recibe en el correo. */
  send(id: string, from: string, to: string): boolean {
    const a = this.room(from) ?? this.room("mail"), b = this.room(to) ?? this.room("mail");
    if (!a || !b || a === b || this.capsules.length >= MAX_CAPSULES || this.capsules.some(item => item.id === id)) return false;
    const mouth = (room: Room): [number, number] => [Math.round(room.x + room.w / 2), room.y + 6];
    const tube = (room: Room): number => room.y - SLAB / 2;
    const [ax, ay] = mouth(a), [bx, by] = mouth(b);
    const points: [number, number][] = [[ax, ay], [ax, tube(a)]];
    if (a.y !== b.y) points.push([TUBE, tube(a)], [TUBE, tube(b)]);
    points.push([bx, tube(b)], [bx, by]);
    this.capsules.push({ id, points, done: 0 });
    return true;
  }

  step(seconds: number): void {
    for (const capsule of this.capsules) capsule.done += CAPSULE_SPEED * seconds;
    this.capsules = this.capsules.filter(capsule => capsule.done < length(capsule.points));
    for (const walker of this.walkers) this.walk(walker, seconds);
    this.walkers = this.walkers.filter(walker => walker.legs.length > 0 || walker.baby && this.homes.has(walker.id));
    this.moveLift(seconds);
    this.moveVan(seconds);
  }

  private walk(walker: Walker, seconds: number): void {
    if (!walker.legs.length && walker.baby) this.errand(walker);
    const [leg] = walker.legs;
    if (!leg) return;
    if (leg.to === "climb") {
      walker.feet = approach(walker.feet, this.feet(leg.level), CLIMB_SPEED * seconds);
      if (walker.feet !== this.feet(leg.level)) return;
      walker.level = leg.level;
      walker.legs.shift();
      return;
    }
    if (leg.to === "lift") {
      if (leg.level === walker.level && walker.riding !== "inside") { walker.legs.shift(); return; }
      if (walker.riding === "no") { walker.riding = "waiting"; this.queue.push(walker.id); }
      return;
    }
    const x = Math.max(0, Math.min(WIDTH, leg.x));
    if (x !== walker.x) walker.flip = x < walker.x;
    walker.x = approach(walker.x, x, (walker.baby ? BABY_SPEED : ADULT_SPEED) * seconds);
    if (walker.x === x) walker.legs.shift();
  }

  private moveLift(seconds: number): void {
    const lift = this.lift;
    if (!lift.passenger) {
      while (this.queue.length && !this.walkers.some(walker => walker.id === this.queue[0])) this.queue.shift();
      lift.passenger = this.queue[0] ?? null;
    }
    const rider = this.walkers.find(walker => walker.id === lift.passenger);
    if (!rider) { lift.passenger = null; return; }
    const [leg] = rider.legs;
    if (leg?.to !== "lift") { this.leaveQueue(rider.id); rider.riding = "no"; return; }
    const target = rider.riding === "inside" ? leg.level : rider.level;
    lift.y = approach(lift.y, this.feet(target), LIFT_SPEED * seconds);
    if (rider.riding === "inside") rider.feet = lift.y;
    if (lift.y !== this.feet(target)) return;
    lift.level = target;
    if (rider.riding !== "inside") { rider.riding = "inside"; return; }
    rider.level = target;
    rider.riding = "no";
    rider.legs.shift();
    this.leaveQueue(rider.id);
  }
}

/** Dónde está ahora quien corre de un lado a otro. Sin `time`, en la salida. */
export function pacing(spot: Spot, time: number | null): Spot {
  if (!spot.lap || time === null) return spot;
  const way = time * RUN_SPEED % (spot.lap * 2), back = way > spot.lap;
  // En espejo, el cuerpo cae al otro lado de la celda: se corrige para que no dé un salto al girar.
  return { ...spot, x: spot.x + (back ? spot.lap * 2 - way + 2 * ADULT_CENTER - 60 : way), flip: back };
}

const length = (points: readonly [number, number][]): number =>
  points.slice(1).reduce((sum, [x, y], index) => sum + Math.abs(x - points[index][0]) + Math.abs(y - points[index][1]), 0);

/** Dónde va una cápsula y si el tramo es vertical. */
export function capsuleAt(capsule: Capsule): { x: number; y: number; upright: boolean } {
  let left = capsule.done;
  for (let index = 1; index < capsule.points.length; index++) {
    const [x0, y0] = capsule.points[index - 1], [x1, y1] = capsule.points[index];
    const size = Math.abs(x1 - x0) + Math.abs(y1 - y0);
    if (left <= size && size) return { x: x0 + (x1 - x0) * left / size, y: y0 + (y1 - y0) * left / size, upright: x0 === x1 };
    left -= size;
  }
  const [x, y] = capsule.points[capsule.points.length - 1];
  return { x, y, upright: true };
}
