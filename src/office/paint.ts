/**
 * Pinta la oficina a tamaño real (un píxel del dibujo, un píxel del lienzo); el CSS la
 * amplía. Lo que no se mueve va en un lienzo aparte que solo se repinta al cambiar algo.
 */
import atlas from "./art/atlas.json";
import day from "./art/day.webp";
import evening from "./art/evening.webp";
import night from "./art/night.webp";
import { CORRIDOR, isAgentRoom, PARTNER, SHAFT, SLAB, TUBE, WALL, WIDTH, type Agent, type Building, type OfficeChat, type Room, type Spot } from "./building";
import { fitText, textWidth, type Glyphs } from "./lettering";
import { ADULT_CENTER, BABY_CENTER, capsuleAt, type Traffic } from "./motion";
import type { World } from "./stage";

export type Light = "day" | "evening" | "night";
/** Lo que se ve además de los chats. */
export type Extras = { bones: number; lava: number; van: boolean; terminals: number; partner: Agent | null; activeProject: string | null };
export type Scene = { building: Building; chats: ReadonlyMap<string, OfficeChat>; spots: ReadonlyMap<string, Spot>; extras: Extras; world: World };

const CELL = 60;
const SHEETS: Record<Light, string> = { day, evening, night };
const pieces = atlas.pieces as unknown as Record<string, number[]>;
const sprites = atlas.sprites as unknown as Record<string, number[]>;
const glyphs = atlas.font.glyphs as unknown as Glyphs;
const loaded = new Map<Light, Promise<HTMLImageElement>>();

export function loadSheet(light: Light): Promise<HTMLImageElement> {
  let sheet = loaded.get(light);
  if (!sheet) {
    const image = new Image();
    image.src = SHEETS[light];
    sheet = image.decode().then(() => image);
    // Un fallo de lectura no deja la vista sin dibujos para siempre: se puede volver a intentar.
    sheet.catch(() => loaded.delete(light));
    loaded.set(light, sheet);
  }
  return sheet;
}

export const skyColor = (light: Light): string => atlas.skies[light][0];
export const deepColor = (light: Light): string => atlas.deep[light];

/** Dónde poner la etiqueta de un dinosaurio: el centro de su cuerpo y lo alto de su cabeza. */
export function headOf(agent: Agent, spot: Spot): { x: number; y: number } {
  const [, , w, , dx, dy] = sprites[`${agent}-${spot.pose}`];
  const center = dx + w / 2;
  return { x: spot.x + (spot.flip ? CELL - center : center), y: spot.y + dy };
}
/** Alto de un dinosaurio andando, desde los pies. */
export const walkerHeight = (agent: Agent): number => 46 - sprites[`${agent}-walk`][5];

/** Duración de cada animación, en segundos. */
const PACE: Record<string, number> = { work: .72, ask: 1.1, done: .9, coffee: 2.7, sleep: 2.7, nap: 3.1, talk: 1.6, walk: .6 };
/** Las estrellas salen siempre en el mismo sitio. */
const random = (seed: number) => (): number => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296;

export class Painter {
  private amber: HTMLCanvasElement | null = null;
  constructor(private readonly sheet: HTMLImageElement, private readonly light: Light) {}

  private piece(ctx: CanvasRenderingContext2D, name: string, x: number, y: number, flip = false): void {
    const [sx, sy, w, h, dx, dy] = pieces[name];
    if (!flip) { ctx.drawImage(this.sheet, sx, sy, w, h, x + dx, y + dy, w, h); return; }
    ctx.save();
    ctx.translate(x + w, y + dy);
    ctx.scale(-1, 1);
    ctx.drawImage(this.sheet, sx, sy, w, h, 0, 0, w, h);
    ctx.restore();
  }

  /** Repite una pieza ancha a los lados, en espejo para que no se note la unión. `anchor` es dónde cae su columna `from`. */
  private strip(ctx: CanvasRenderingContext2D, name: string, y: number, anchor: number, from: number, width: number): void {
    const w = pieces[name][2];
    let tile = Math.floor((from - anchor) / w);
    for (let x = anchor - from + tile * w; x < width; x += w, tile++) this.piece(ctx, name, x, y, tile % 2 !== 0);
  }

  private text(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, source: CanvasImageSource = this.sheet): void {
    const [fx, fy] = source === this.sheet ? atlas.font.at : [0, 0];
    for (const char of text) {
      const [gx, w] = glyphs[char];
      ctx.drawImage(source, fx + gx, fy, w, atlas.font.rows, x, y, w, atlas.font.rows);
      x += w + 1;
    }
  }

  /** Las cifras del ascensor, en ámbar. */
  private digits(): HTMLCanvasElement {
    if (this.amber) return this.amber;
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(...Object.values(glyphs).map(([x, w]) => x + w));
    canvas.height = atlas.font.rows;
    const ctx = canvas.getContext("2d")!;
    ctx.drawImage(this.sheet, atlas.font.at[0], atlas.font.at[1], canvas.width, canvas.height, 0, 0, canvas.width, canvas.height);
    ctx.globalCompositeOperation = "source-in";
    ctx.fillStyle = "#ffb84d";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    return this.amber = canvas;
  }

  // ---------------------------------------------------------------- lo que no se mueve

  still(ctx: CanvasRenderingContext2D, scene: Scene): void {
    const { building, world } = scene;
    ctx.imageSmoothingEnabled = false;
    ctx.clearRect(0, 0, world.w, world.h);
    const street = world.y + building.street;
    this.sky(ctx, world, street);
    const common = building.floors.find(floor => floor.level === 1)!;
    const crater = world.x + building.rooms.find(room => room.key === "meeting")!.x + 18;
    this.strip(ctx, "hills", street - 152, crater, 274, world.w);
    this.piece(ctx, "volcano", crater - 60, world.y + common.y - 5);
    if (scene.extras.lava) this.piece(ctx, `lava${scene.extras.lava}`, crater - 60, world.y + common.y - 5);
    this.strip(ctx, "city", street - pieces.city[3], crater, 274, world.w);
    this.strip(ctx, "ground", street, crater, 274, world.w);
    ctx.fillStyle = deepColor(this.light);
    if (street + pieces.ground[3] < world.h) ctx.fillRect(0, street + pieces.ground[3], world.w, world.h);
    this.streetside(ctx, world, street);
    ctx.save();
    ctx.translate(world.x, world.y);
    this.building(ctx, scene);
    ctx.restore();
  }

  private sky(ctx: CanvasRenderingContext2D, world: World, street: number): void {
    const colors = atlas.skies[this.light].map(hex => [1, 3, 5].map(at => parseInt(hex.slice(at, at + 2), 16)));
    const span = Math.max(150, street * .72);
    const bayer = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    const strip = document.createElement("canvas");
    strip.width = 4; strip.height = world.h;
    const paint = strip.getContext("2d")!, data = paint.createImageData(4, world.h);
    for (let y = 0; y < world.h; y++) for (let x = 0; x < 4; x++) {
      const at = Math.min(.999, y / span) ** 1.05 * (colors.length - 1);
      const mixed = Math.max(0, Math.min(.999, (at % 1 - .5) * 2.2 + .5));
      const color = colors[Math.min(colors.length - 1, Math.floor(at) + (mixed > bayer[y % 4][x] / 16 ? 1 : 0))];
      data.data.set([...color, 255], (y * 4 + x) * 4);
    }
    paint.putImageData(data, 0, 0);
    ctx.fillStyle = ctx.createPattern(strip, "repeat-x")!;
    ctx.fillRect(0, 0, world.w, world.h);
    if (this.light === "night") {
      const next = random(8);
      for (let star = 0; star < world.w * street / 900; star++) {
        ctx.fillStyle = ["#eee6cd", "#96aaaa", "#647d82"][Math.floor(next() * 3)];
        ctx.fillRect(Math.floor(next() * world.w), Math.floor(next() * street * .7), 1, 1);
      }
    }
    const disc = pieces.disc[2];
    // Al lado del edificio si hay sitio; si no, asomando por encima de la azotea.
    this.piece(ctx, "disc", world.x > disc + 8 ? Math.round((world.x - disc) / 2) : world.x + 190, Math.max(4, world.y - 50));
  }

  private streetside(ctx: CanvasRenderingContext2D, world: World, street: number): void {
    const right = world.x + WIDTH;
    for (let block = 0; block * 150 < world.x + 20; block++) {
      const left = world.x - block * 150, next = right + block * 150;
      this.piece(ctx, "palm-b", left - 78, street); this.piece(ctx, "palm-a", left - 40, street); this.piece(ctx, "palm-c", left - 116, street);
      this.piece(ctx, "palm-a", next + 42, street); this.piece(ctx, "palm-b", next + 86, street); this.piece(ctx, "palm-c", next + 128, street);
      this.piece(ctx, "bench", left - 70, street); this.piece(ctx, "bench", next + 62, street);
      for (const [name, x] of [["fern-a", left - 30], ["fern-b", left - 8], ["fern-a", left - 98], ["fern-b", next + 10], ["fern-a", next + 32], ["fern-a", next + 108]] as const) this.piece(ctx, name, x, street);
      for (const x of [left - 24, next + 15]) { this.piece(ctx, "lamp", x, street); this.piece(ctx, "halo", x + 7 - 44, street - 30 - 40); }
    }
  }

  private building(ctx: CanvasRenderingContext2D, scene: Scene): void {
    const { building, extras } = scene;
    // Solo se pintan los muros: detrás de las ventanas tiene que verse la calle.
    const [fx, fy] = pieces.facade;
    ctx.fillStyle = "#1e1a18";
    ctx.fillRect(-1, 0, 1, building.street);
    ctx.fillRect(WIDTH, 0, 1, building.street);
    for (const x of [0, WIDTH - WALL]) ctx.drawImage(this.sheet, fx + x, fy, WALL, 2, x, 0, WALL, building.street);
    this.piece(ctx, "roof", -2, -pieces.roof[3]);
    const lit = this.litRooms(scene);
    for (const floor of building.floors) {
      const top = floor.y - SLAB;
      for (let x = 0; x < WIDTH; x += 22) {
        const [sx, sy, w, h] = pieces.slab, part = Math.min(w, WIDTH - x);
        ctx.drawImage(this.sheet, sx, sy, part, h, x, top, part, h);
      }
      if (top > 0) this.piece(ctx, "pipe", TUBE - 2, top);
    }
    for (const room of building.rooms) this.room(ctx, room, lit.has(room.key));
    for (const floor of building.floors) {
      this.piece(ctx, floor.level ? "shaft" : "shaft-low", SHAFT.x, floor.y);
      if (floor.level) {
        this.piece(ctx, `corridor${floor.level === 1 ? 2 : floor.level % 2}`, CORRIDOR.x, floor.y);
        this.piece(ctx, "glass", 117, floor.y);
        this.piece(ctx, "glass", CORRIDOR.x + CORRIDOR.w - 1, floor.y);
      }
      const digits = String(floor.level);
      this.text(ctx, digits, SHAFT.x + 13 - Math.floor(textWidth(digits, glyphs) / 2), floor.y + 1, this.digits());
      if (floor.sign) this.sign(ctx, floor.sign, floor.y - SLAB);
    }
    const ground = building.floors[building.floors.length - 1];
    for (let bone = 1; bone <= extras.bones; bone++) this.piece(ctx, `bone${bone}`, WALL, ground.y);
    if (extras.van) this.piece(ctx, "van", CORRIDOR.x, ground.y);
    this.piece(ctx, "door", 0, ground.y + 32);
  }

  private litRooms({ building, chats, spots, extras }: Scene): Set<string> {
    const lit = new Set(["cafe", "lobby", "garage"]);
    if (extras.terminals) lit.add("servers");
    for (const spot of spots.values()) if (spot.pose !== "nap") lit.add(spot.room);
    const awake = new Set([...chats.values()].filter(chat => chat.mood === "work" || chat.mood === "ask").map(chat => chat.project));
    for (const room of building.rooms) {
      if (!room.chat && room.project && (awake.has(room.project) || room.kind === "free" && room.project === extras.activeProject)) lit.add(room.key);
    }
    return lit;
  }

  private room(ctx: CanvasRenderingContext2D, room: Room, lit: boolean): void {
    const name = room.kind === "lobby" || room.kind === "garage" ? room.kind : `${room.kind}${room.look || ""}${lit ? "" : "-dark"}`;
    this.piece(ctx, name, room.x, room.y, room.flip);
  }

  /** Placa con el nombre del proyecto, montada en el canto del forjado. */
  private sign(ctx: CanvasRenderingContext2D, name: string, y: number): void {
    const text = fitText(name, glyphs, 78), w = textWidth(text, glyphs) + 8;
    ctx.fillStyle = "#15171a"; ctx.fillRect(7, y - 1, w + 2, 10);
    ctx.fillStyle = "#24272c"; ctx.fillRect(8, y, w, 8);
    this.text(ctx, text, 12, y + 1);
  }

  // ---------------------------------------------------------------- lo que se mueve

  private sprite(ctx: CanvasRenderingContext2D, name: string, frame: number, x: number, y: number, flip = false): void {
    const [sx, sy, w, h, dx, dy] = sprites[name];
    const left = Math.round(x) + (flip ? CELL - dx - w : dx), top = Math.round(y) + dy;
    if (!flip) { ctx.drawImage(this.sheet, sx + frame * w, sy, w, h, left, top, w, h); return; }
    ctx.save();
    ctx.translate(left + w, top);
    ctx.scale(-1, 1);
    ctx.drawImage(this.sheet, sx + frame * w, sy, w, h, 0, 0, w, h);
    ctx.restore();
  }

  /** Objeto de una sala. En un despacho en espejo cambia de lado, pero lo que se lee no se invierte. */
  private prop(ctx: CanvasRenderingContext2D, room: Room, name: string, frame: number, x: number, y: number, upright = true): void {
    if (!room.flip) { this.sprite(ctx, name, frame, room.x + x, room.y + y); return; }
    const [, , w, , dx] = sprites[name];
    if (upright) this.sprite(ctx, name, frame, room.x + room.w - x - 2 * dx - w, room.y + y);
    else this.sprite(ctx, name, frame, room.x + room.w - x - CELL, room.y + y, true);
  }

  /** `time` en segundos; null pinta una imagen fija (movimiento reducido). */
  moving(ctx: CanvasRenderingContext2D, scene: Scene, traffic: Traffic | null, time: number | null): void {
    const { building, chats, spots, extras, world } = scene;
    const at = (pace: number, shift = 0): number => time === null ? 1 : Math.floor((time + shift) / pace * atlas.frames) % atlas.frames;
    ctx.imageSmoothingEnabled = false;
    ctx.clearRect(0, 0, world.w, world.h);
    ctx.save();
    ctx.translate(world.x, world.y);
    this.sprite(ctx, "beacon", at(2.4), 194, -23);
    const walking = new Set(traffic?.walkers.map(walker => walker.id));
    building.rooms.forEach((room, index) => {
      if (isAgentRoom(room.kind)) this.desk(ctx, room, room.chat ? spots.get(room.chat) : undefined, !!room.chat && walking.has(room.chat), at, index * .37);
      else if (room.kind === "cafe") this.prop(ctx, room, "steam", at(1.8), 8, 19);
      else if (room.kind === "servers" && extras.terminals) {
        for (let rack = 0; rack < Math.min(3, extras.terminals); rack++) this.prop(ctx, room, "leds", at(1.5, rack * .4), 5 + rack * 18, 12);
        this.prop(ctx, room, "screen-term", at(2.2), 72, 16);
      } else if (room.kind === "meeting" && extras.partner) {
        this.prop(ctx, room, "plan", at(4.2), 38, 4);
      }
      if (room.kind === "cafe") this.sprite(ctx, "printer", at(2.2), CORRIDOR.x - 1, room.y + 33);
    });
    this.sprite(ctx, "cabin", 0, SHAFT.x + 1, (traffic?.lift.y ?? building.floors[building.floors.length - 1].y + 61) - 45);
    for (const [id, spot] of spots) {
      if (walking.has(id)) continue;
      const agent = id === PARTNER ? extras.partner : chats.get(id)?.agent;
      if (agent) this.sprite(ctx, `${agent}-${spot.pose}`, at(PACE[spot.pose], spot.x * .013), spot.x, spot.y, spot.flip);
    }
    if (extras.partner) {
      const table = building.rooms.find(room => room.kind === "meeting")!;
      const left = time === null || time % 4.8 < 2.4;
      this.prop(ctx, table, left ? "talk-left" : "talk-right", at(2.4), left ? 9 : 72, 0);
    }
    for (const walker of traffic?.walkers ?? []) {
      const idle = walker.riding !== "no";
      const name = walker.baby ? `baby-${walker.agent}${walker.loaded ? "" : "-back"}` : `${walker.agent}-walk`;
      const center = walker.baby ? BABY_CENTER : ADULT_CENTER;
      this.sprite(ctx, name, idle ? 0 : at(walker.baby ? .6 : .72, walker.x * .01), walker.x - (walker.flip ? CELL - center : center), walker.feet - 46, walker.flip);
    }
    for (const capsule of traffic?.capsules ?? []) {
      const { x, y, upright } = capsuleAt(capsule);
      ctx.save();
      ctx.translate(Math.round(x), Math.round(y));
      if (upright) ctx.rotate(Math.PI / 2);
      this.sprite(ctx, "capsule", at(.9), -5, -3);
      ctx.restore();
    }
    ctx.restore();
  }

  private desk(ctx: CanvasRenderingContext2D, room: Room, spot: Spot | undefined, away: boolean, at: (pace: number, shift?: number) => number, shift: number): void {
    const here = !!spot && !away && spot.room === room.key && spot.pose !== "nap";
    const screen = here && spot.pose !== "work" ? `screen-${spot.pose}` : `screen-${room.kind}`;
    const pace = here && spot.pose === "ask" ? 1.4 : 2.6;
    if (room.kind === "claude" && here) { this.prop(ctx, room, screen, at(pace, shift), 77, 17); this.prop(ctx, room, "steam", at(1.5, shift), 98, 21, false); }
    if (room.kind === "codex") {
      if (here) this.prop(ctx, room, screen, at(spot.pose === "work" ? 1.5 : pace, shift), 62, 19);
      this.prop(ctx, room, "leds", at(1.5, shift), 4, 16);
    }
    if (room.kind === "trex" && here) this.prop(ctx, room, screen, at(pace, shift), 66, 15);
    if (room.kind === "agy") {
      this.prop(ctx, room, here ? "plant" : "plant-dark", at(3.6, shift), 73, 18, false);
      this.prop(ctx, room, here ? "bits" : "bits-dark", at(4.2, shift), 5, 26, false);
      this.prop(ctx, room, here ? "desk-on" : "desk-off", at(3.6, shift), 41, 7, false);
    }
  }
}
