/**
 * Lo que se mueve por la oficina: dinosaurios que cambian de sala, crías con encargos,
 * un ascensor para todos y cápsulas por los tubos. No dibuja nada ni conoce el reloj:
 * `step` avanza los segundos que le digan.
 */
import { CORRIDOR, SHAFT, SLAB, TUBE, WIDTH, type Agent, type Building, type Room, type Spot } from "./building";

/** Un paso del recorrido: andar hasta una x, o ir en ascensor a otra planta. */
type Leg = { to: "x"; x: number } | { to: "level"; level: number };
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

const ADULT_SPEED = 34;
const BABY_SPEED = 24;
const LIFT_SPEED = 40;
const CAPSULE_SPEED = 95;
const DOOR = SHAFT.x + SHAFT.w / 2;
/** Más gente que esta moviéndose a la vez sería un atasco: el resto aparece ya en su sitio. */
const MAX_WALKERS = 5;
const MAX_BABIES = 6;
const MAX_CAPSULES = 8;
/** Centro del cuerpo dentro de la celda de 60 de un adulto y de una cría. */
export const ADULT_CENTER = 25;
export const BABY_CENTER = 27;

const approach = (from: number, to: number, by: number): number => Math.abs(to - from) <= by ? to : from + Math.sign(to - from) * by;

export class Traffic {
  walkers: Walker[] = [];
  capsules: Capsule[] = [];
  lift = { y: 0, level: 0, passenger: null as string | null };
  private building: Building;
  private queue: string[] = [];
  private homes = new Map<string, { agent: Agent; room: string; turn: number }>();

  constructor(building: Building) {
    this.building = building;
    this.lift.y = this.feet(0);
  }

  private feet(level: number): number {
    const floor = this.building.floors.find(item => item.level === level) ?? this.building.floors[this.building.floors.length - 1];
    return floor.y + floor.h - 3;
  }

  private room(key: string): Room | undefined { return this.building.rooms.find(item => item.key === key); }

  /** Cambia el edificio (se abrió o se cerró un chat): nadie puede seguir andando por una planta que ya no está ahí. */
  rebuild(building: Building): void {
    this.building = building;
    this.walkers = [];
    this.capsules = [];
    this.queue = [];
    this.homes.clear();
    this.lift = { y: this.feet(0), level: 0, passenger: null };
  }

  private route(level: number, to: Spot | { x: number; level: number }): Leg[] {
    return to.level === level ? [{ to: "x", x: to.x }] : [{ to: "x", x: DOOR }, { to: "level", level: to.level }, { to: "x", x: to.x }];
  }

  /** Un dinosaurio cambia de sala andando. Devuelve false si hay demasiada gente y debe aparecer ya allí. */
  travel(id: string, agent: Agent, from: Spot, to: Spot): boolean {
    const current = this.walkers.find(walker => walker.id === id);
    const target = { x: to.x + (to.flip ? 60 - ADULT_CENTER : ADULT_CENTER), level: to.level };
    if (current) {
      // Ya iba de camino: termina el viaje en ascensor que tenga a medias y sigue hacia el sitio nuevo.
      if (current.riding === "inside" && current.legs[0]?.to === "level") current.legs = [current.legs[0], ...this.route(current.legs[0].level, target)];
      else { this.leaveQueue(id); current.riding = "no"; current.legs = this.route(current.level, target); }
      return true;
    }
    if (this.walkers.filter(walker => !walker.baby).length >= MAX_WALKERS) return false;
    this.walkers.push({ id, agent, baby: false, loaded: false, x: from.x + (from.flip ? 60 - ADULT_CENTER : ADULT_CENTER), feet: this.feet(from.level), level: from.level,
      flip: from.flip, legs: this.route(from.level, target), riding: "no" });
    return true;
  }

  /** Las crías de cada despacho. Las que ya no están vuelven a casa y desaparecen. */
  setBabies(babies: readonly { id: string; agent: Agent; room: string }[]): void {
    const wanted = new Map(babies.slice(0, MAX_BABIES).map(baby => [baby.id, baby]));
    for (const id of [...this.homes.keys()]) if (!wanted.has(id)) this.homes.delete(id);
    for (const [id, baby] of wanted) {
      if (this.homes.has(id)) continue;
      const home = this.room(baby.room);
      if (!home) continue;
      this.homes.set(id, { agent: baby.agent, room: baby.room, turn: this.homes.size });
      const x = this.doorstep(home);
      this.walkers.push({ id, agent: baby.agent, baby: true, loaded: true, x, feet: this.feet(home.level), level: home.level, flip: false, legs: [], riding: "no" });
    }
  }

  private doorstep(room: Room): number { return room.x + room.w / 2 + (room.flip ? 14 : -14); }

  /** Siguiente encargo de una cría: a la ida lleva algo al garaje, a los servidores o al vestíbulo; a la vuelta, a casa. */
  private errand(walker: Walker): void {
    const home = this.homes.get(walker.id);
    const room = home && this.room(home.room);
    if (!home || !room) return;
    if (walker.loaded && walker.level === room.level && Math.abs(walker.x - this.doorstep(room)) < 1) {
      const stops = [{ x: CORRIDOR.x + 48, level: 0 }, { x: this.room("servers")!.x + 74, level: 1 }, { x: this.room("lobby")!.x + 66, level: 0 }];
      walker.legs = this.route(walker.level, stops[(home.turn++) % stops.length]);
      return;
    }
    walker.loaded = !walker.loaded;
    if (!walker.loaded) walker.legs = this.route(walker.level, { x: this.doorstep(room), level: room.level });
  }

  private leaveQueue(id: string): void {
    this.queue = this.queue.filter(item => item !== id);
    if (this.lift.passenger === id) this.lift.passenger = null;
  }

  /** Cápsula de un chat a otro por los tubos de los forjados y del pasillo. */
  send(id: string, from: string, to: string): boolean {
    const a = this.room(from), b = this.room(to);
    if (!a || !b || a === b || this.capsules.length >= MAX_CAPSULES || this.capsules.some(item => item.id === id)) return false;
    const mouth = (room: Room): [number, number] => [room.x + stubX(room), room.y + 6];
    const tube = (room: Room): number => room.y - SLAB / 2;
    const [ax, ay] = mouth(a), [bx, by] = mouth(b);
    const points: [number, number][] = [[ax, ay], [ax, tube(a)]];
    if (a.y !== b.y) points.push([TUBE, tube(a)], [TUBE, tube(b)]);
    points.push([bx, tube(b)], [bx, by]);
    this.capsules.push({ id, points, done: 0 });
    return true;
  }

  get busy(): boolean { return this.walkers.length > 0 || this.capsules.length > 0 || this.lift.y !== this.feet(this.lift.level); }

  step(seconds: number): void {
    for (const capsule of this.capsules) capsule.done += CAPSULE_SPEED * seconds;
    this.capsules = this.capsules.filter(capsule => capsule.done < length(capsule.points));
    for (const walker of this.walkers) this.walk(walker, seconds);
    this.walkers = this.walkers.filter(walker => walker.legs.length > 0 || walker.baby && this.homes.has(walker.id));
    this.moveLift(seconds);
  }

  private walk(walker: Walker, seconds: number): void {
    if (!walker.legs.length && walker.baby) this.errand(walker);
    const leg = walker.legs[0];
    if (!leg) return;
    if (leg.to === "level") {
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
    const leg = rider.legs[0];
    if (leg?.to !== "level") { this.leaveQueue(rider.id); rider.riding = "no"; return; }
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

/** Boca del tubo dentro de cada sala. */
export function stubX(room: Room): number {
  const x = room.kind === "claude" ? 91 : room.kind === "codex" ? 59 : room.kind === "trex" ? 90 : room.kind === "agy" ? 79 : 75;
  return room.flip ? room.w - 1 - x : x;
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
