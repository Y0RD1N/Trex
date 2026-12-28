/**
 * Pinta la oficina a tamaño real (un píxel del dibujo, un píxel del lienzo); el CSS la
 * amplía. Lo que no se mueve va en un lienzo aparte que solo se repinta al cambiar algo.
 */
import atlas from "./art/atlas.json";
import day from "./art/day.webp";
import evening from "./art/evening.webp";
import morning from "./art/morning.webp";
import night from "./art/night.webp";
import { HOUSE_W, HQ, INSIDE, partnerId, SHAFT, SLAB, topOf, WALL, WIDTH, type Agent, type Building, type Floor, type OfficeChat, type Room, type Spot } from "./building";
import type { Light, Sky } from "./daylight";
import { fitText, textWidth, type Glyphs } from "./lettering";
import { ADULT_CENTER, BABY_CENTER, capsuleAt, pacing, type Traffic } from "./motion";
import { RACKS, SIGNS } from "./rooms";
import type { World } from "./stage";

/** Lo que se ve además de los chats. */
export type Extras = { bones: number; lava: number; /** Hay cambios por subir; null hasta que se sabe. */ van: boolean | null; terminals: number; activeProject: string | null };
export type Scene = { building: Building; chats: ReadonlyMap<string, OfficeChat>; spots: ReadonlyMap<string, Spot>; extras: Extras; world: World; sky: Sky };

const CELL = 60;
const SHEETS: Record<Light, string> = { morning, day, evening, night };
const pieces = atlas.pieces as unknown as Record<string, number[]>;
const sprites = atlas.sprites as unknown as Record<string, number[]>;
const sleepy = atlas.sleepy as unknown as readonly (readonly [number, number])[];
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
export function headOf(spot: Spot): { x: number; y: number } {
  const [, , w, , dx, dy] = sprites[`${spot.agent}-${spot.pose}`];
  const center = dx + w / 2;
  return { x: spot.x + (spot.flip ? CELL - center : center), y: spot.y + dy };
}
/** Alto de un dinosaurio andando, desde los pies. */
export const walkerHeight = (agent: Agent): number => 46 - sprites[`${agent}-walk`][5];

/** Duración de cada animación, en segundos. */
const PACE: Record<string, number> = { work: .72, ask: 1.1, done: .9, coffee: 2.7, sleep: 2.7, talk: 1.6, walk: .6 };
/** Pantalla de cada mesa: esquina respecto a la pared izquierda y al suelo. */
const SCREEN: Partial<Record<Agent, [number, number]>> = { claude: [52, 35], codex: [46, 33], trex: [51, 37] };
/** Columna sobre la que asoma el volcán: el hueco entre los dos edificios. */
const CRATER = (HOUSE_W + HQ.x) / 2;
/** El techo del túnel de la furgoneta queda algo por debajo del techo del garaje. */
const TUNNEL_TOP = 8;
const EDGE = "#1e1a18";
/** Las estrellas salen siempre en el mismo sitio. */
const random = (seed: number) => (): number => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296;

export class Painter {
  private amber: HTMLCanvasElement | null = null;
  constructor(private readonly sheet: HTMLImageElement, private readonly light: Light) {}

  /** `width` recorta la pieza por la derecha: las salas se dibujan con sitio de sobra. */
  private piece(ctx: CanvasRenderingContext2D, name: string, x: number, y: number, width = Infinity): void {
    const [sx, sy, w, h, dx, dy] = pieces[name], shown = Math.min(w, width);
    ctx.drawImage(this.sheet, sx, sy, shown, h, x + dx, y + dy, shown, h);
  }

  private mirrored(ctx: CanvasRenderingContext2D, name: string, x: number, y: number): void {
    const [sx, sy, w, h] = pieces[name];
    ctx.save();
    ctx.translate(x + w, y);
    ctx.scale(-1, 1);
    ctx.drawImage(this.sheet, sx, sy, w, h, 0, 0, w, h);
    ctx.restore();
  }

  /** Repite una pieza ancha a los lados, en espejo para que no se note la unión. `anchor` es dónde cae su columna `from`. */
  private strip(ctx: CanvasRenderingContext2D, name: string, y: number, anchor: number, from: number, width: number): void {
    const w = pieces[name][2];
    let tile = Math.floor((from - anchor) / w);
    for (let x = anchor - from + tile * w; x < width; x += w, tile++) { if (tile % 2) this.mirrored(ctx, name, x, y); else this.piece(ctx, name, x, y); }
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
    this.sky(ctx, scene, street);
    const crater = world.x + CRATER;
    this.strip(ctx, "hills", street - 152, crater, 274, world.w);
    this.piece(ctx, "volcano", crater - 60, street - 158);
    if (scene.extras.lava) this.piece(ctx, `lava${scene.extras.lava}`, crater - 60, street - 158);
    this.strip(ctx, "city", street - pieces.city[3], crater, 274, world.w);
    if (this.light === "night") this.lightsOut(ctx, scene.sky.asleep, street - pieces.city[3], crater - 274, world.w);
    this.strip(ctx, "ground", street, crater, 274, world.w);
    ctx.fillStyle = deepColor(this.light);
    if (street + pieces.ground[3] < world.h) ctx.fillRect(0, street + pieces.ground[3], world.w, world.h);
    this.streetside(ctx, world, street);
    ctx.save();
    ctx.translate(world.x, world.y);
    this.building(ctx, scene);
    ctx.restore();
  }

  private sky(ctx: CanvasRenderingContext2D, { world, sky }: Scene, street: number): void {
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
    const next = random(8);
    if (sky.stars) for (let star = 0; star < world.w * street / 900; star++) {
      ctx.fillStyle = ["#eee6cd", "#96aaaa", "#647d82"][Math.floor(next() * 3)];
      const x = next(), y = next();
      // Salen de arriba abajo, según oscurece; cada una, siempre en su sitio.
      if (y < sky.stars) ctx.fillRect(Math.floor(x * world.w), Math.floor(y * street * .7), 1, 1);
    }
    this.piece(ctx, "disc", sky.disc.x, sky.disc.y);
  }

  /** De madrugada, la ciudad de enfrente se va a dormir. Sigue el mismo espejo que `strip`. */
  private lightsOut(ctx: CanvasRenderingContext2D, asleep: number, y: number, start: number, width: number): void {
    const w = pieces.city[2], off = Math.round(sleepy.length * asleep);
    ctx.fillStyle = atlas.unlit;
    let tile = Math.floor(-start / w);
    for (let x = start + tile * w; x < width; x += w, tile++) {
      for (let n = 0; n < off; n++) ctx.fillRect(x + (tile % 2 ? w - 2 - sleepy[n][0] : sleepy[n][0]), y + sleepy[n][1], 2, 2);
    }
  }

  private streetside(ctx: CanvasRenderingContext2D, world: World, street: number): void {
    const right = world.x + WIDTH;
    this.piece(ctx, "palm-c", world.x + CRATER, street); this.piece(ctx, "fern-a", world.x + CRATER - 13, street); this.piece(ctx, "fern-b", world.x + CRATER + 14, street);
    const row = (items: readonly (readonly [string, number])[], start: number): void => { for (const [name, x] of items) this.piece(ctx, name, start + x, street); };
    const lamp = (x: number): void => { this.piece(ctx, "lamp", x, street); this.piece(ctx, "halo", x + 7 - 44, street - 30 - 40); };
    for (let left = world.x; left > 0; left -= 150) {
      row([["palm-b", -88], ["palm-a", -44], ["palm-c", -126], ["bench", -80], ["fern-a", -32], ["fern-b", -58], ["fern-a", -108]], left);
      lamp(left - 64);
    }
    for (let next = right; next < world.w; next += 150) {
      row([["palm-a", 15], ["palm-b", 86], ["palm-c", 128], ["bench", 48], ["fern-b", 7], ["fern-a", 24], ["fern-a", 104]], next);
      lamp(next + 36);
    }
  }

  private building(ctx: CanvasRenderingContext2D, scene: Scene): void {
    const { building, extras, world } = scene, { floors, rooms, street, attic } = building;
    for (const name of ["bridge", "basement", "cave", "house"]) this.piece(ctx, name, 0, street);
    for (let x: number = WIDTH; x < world.w - world.x; x += pieces.tunnel[2]) this.piece(ctx, "tunnel", x, topOf(-1, street) + TUNNEL_TOP);
    this.tower(ctx, building);
    const lit = this.litRooms(scene);
    for (const room of rooms) if (room.art) this.piece(ctx, `${room.art}${lit.has(room.key) || !pieces[`${room.art}-dark`] ? "" : "-dark"}`, room.x, room.y, room.w);
    for (const floor of floors) {
      for (const x of floor.walls) this.piece(ctx, `wall-${floor.style}`, x, floor.y);
      this.piece(ctx, floor.level ? "shaft" : "shaft-low", SHAFT.x, floor.y);
    }
    ctx.fillStyle = EDGE;
    ctx.fillRect(INSIDE.x - 1, floors[0].y, 1, street - floors[0].y);
    for (const level of [...floors.map(floor => floor.level), -1]) {
      const digits = String(level);
      this.text(ctx, digits, SHAFT.x + 13 - Math.floor(textWidth(digits, glyphs) / 2), topOf(level, street) + 1, this.digits());
    }
    this.piece(ctx, "exit", HQ.x, topOf(1, street) + 18);
    this.piece(ctx, "porch", HQ.x, street);
    const roof = floors[0].y - SLAB, edge = INSIDE.x + INSIDE.attic + WALL;
    this.piece(ctx, "roof", HQ.x, roof);
    this.piece(ctx, attic ? "terrace" : "garden", edge, attic ? floors[1].y - SLAB : roof);
    for (const floor of floors) if (floor.sign) this.sign(ctx, floor);
    const lobby = rooms.find(room => room.kind === "lobby")!;
    for (let bone = 1; bone <= extras.bones; bone++) this.piece(ctx, `bone${bone}`, lobby.x, lobby.y);
  }

  /** Muros y forjados de Trex. Detrás de las ventanas tiene que verse la calle, así que solo se pinta lo macizo. */
  private tower(ctx: CanvasRenderingContext2D, { floors, street, attic }: Building): void {
    const [fx, fy] = pieces.facade, end = HQ.x + HQ.w, short = INSIDE.x + INSIDE.attic + WALL;
    const top = floors[0].y - SLAB, full = attic ? floors[1].y - SLAB : top;
    const wall = (x: number, from: number, side: 0 | 1): void => {
      ctx.fillStyle = EDGE;
      ctx.fillRect(side ? x + WALL : x - 1, from, 1, street - from);
      ctx.drawImage(this.sheet, fx + side * WALL, fy, WALL, 2, x, from, WALL, street - from);
    };
    wall(HQ.x, top, 0);
    wall(end - WALL, full, 1);
    if (attic) { wall(short - WALL, top, 1); }
    for (const floor of floors) {
      const right = attic && floor === floors[0] ? short : end;
      for (let x: number = HQ.x; x < right; x += pieces.slab[2]) this.piece(ctx, "slab", x, floor.y - SLAB, right - x);
    }
  }

  private litRooms({ building, chats, spots, extras }: Scene): Set<string> {
    const lit = new Set<string>();
    if (extras.terminals) lit.add("servers");
    for (const spot of spots.values()) lit.add(spot.room);
    const busy = new Set([...chats.values()].filter(chat => chat.mood === "work" || chat.mood === "ask").map(chat => chat.project));
    // Los cuartitos se encienden con su planta; un despacho a oscuras es el de quien está en casa. El libre siempre
    // tiene luz: en una planta sin nadie, es donde se abre el primer chat.
    for (const room of building.rooms) if (!room.chat && room.kind !== "servers" && (!room.project || room.kind === "free" || busy.has(room.project) || room.project === extras.activeProject)) lit.add(room.key);
    return lit;
  }

  /** Placa con el nombre del proyecto, montada en el canto del forjado. */
  private sign(ctx: CanvasRenderingContext2D, floor: Floor): void {
    const text = fitText(floor.sign!, glyphs, 110), w = textWidth(text, glyphs) + 8, x = floor.x + 4, y = floor.y - SLAB - 1;
    ctx.fillStyle = "#15171a"; ctx.fillRect(x - 1, y - 1, w + 2, 11);
    ctx.fillStyle = SIGNS[floor.style]; ctx.fillRect(x, y, w, 9);
    this.text(ctx, text, x + 4, y + 1);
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

  /** `time` en segundos; null pinta una imagen fija (movimiento reducido). */
  moving(ctx: CanvasRenderingContext2D, scene: Scene, traffic: Traffic | null, time: number | null): void {
    const { building, chats, spots, extras, world } = scene, { floors, rooms, street } = building;
    const at = (pace: number, shift = 0): number => time === null ? 1 : Math.floor((time + shift) / pace * atlas.frames) % atlas.frames;
    ctx.imageSmoothingEnabled = false;
    ctx.clearRect(0, 0, world.w, world.h);
    ctx.save();
    ctx.translate(world.x, world.y);
    this.sprite(ctx, "beacon", at(2.4), HQ.x + 69, floors[0].y - SLAB - 28);
    this.sprite(ctx, "steam", at(1.8), WALL + 8, topOf(0, street) + 29);
    this.sprite(ctx, "fire", at(.6), WALL + 66, topOf(1, street) + 38);
    this.sprite(ctx, "embers", at(.7), WALL + 107, topOf(-1, street) + 43);
    const walking = new Set(traffic?.walkers.map(walker => walker.id));
    rooms.forEach((room, index) => this.props(ctx, room, room.chat && !walking.has(room.chat) ? spots.get(room.chat) : undefined, extras, at, index * .37));
    const garage = rooms.find(room => room.kind === "garage")!, away = traffic ? traffic.van.away : extras.van ? 0 : null;
    if (away !== null && garage.x + away < world.w) this.piece(ctx, "van", garage.x + Math.round(away), garage.y);
    this.sprite(ctx, "cabin", 0, SHAFT.x + 1, (traffic?.lift.y ?? street - 3) - 45);
    for (const [id, place] of spots) {
      if (walking.has(id)) continue;
      const spot = pacing(place, time);
      this.sprite(ctx, `${spot.agent}-${spot.pose}`, at(PACE[spot.pose], place.x * .013), spot.x, spot.y, spot.flip);
    }
    for (const room of rooms) {
      if (room.kind !== "meeting" || !room.chat || chats.get(room.chat)?.mood !== "work" || walking.has(room.chat) || walking.has(partnerId(room.chat))) continue;
      const left = time === null || time % 4.8 < 2.4;
      this.sprite(ctx, left ? "talk-left" : "talk-right", at(2.4), room.x + (left ? 9 : 72), room.y + room.h - 54);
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

  /** Lo que se mueve dentro de una sala. `spot` es el sitio de su chat, si ya ha llegado. */
  private props(ctx: CanvasRenderingContext2D, room: Room, spot: Spot | undefined, extras: Extras, at: (pace: number, shift?: number) => number, shift: number): void {
    const here = spot?.room === room.key ? spot : undefined, floor = room.y + room.h - 2;
    if (room.kind === "servers" && extras.terminals) {
      for (let rack = 0; rack < Math.min(3, extras.terminals); rack++) this.sprite(ctx, "leds", at(1.5, rack * .4), room.x + 5 + rack * 18, room.y + 12);
      this.sprite(ctx, "screen-term", at(2.2), room.x + 72, room.y + 16);
    }
    if (room.kind === "meeting" && here) this.sprite(ctx, "plan", at(4.2), room.x + 40, room.y + 5);
    if (room.kind !== "office" || !room.agent) return;
    if (RACKS.has(room.art!)) this.sprite(ctx, "leds", at(1.5, shift), room.x + 2, room.y + 13);
    if (room.agent === "agy") { this.sprite(ctx, here ? "desk-on" : "desk-off", at(3.6, shift), room.x + 16, floor - 45); return; }
    if (!here) return;
    const [x, y] = SCREEN[room.agent]!, asks = here.pose === "ask";
    this.sprite(ctx, here.pose === "work" ? `screen-${room.agent}` : `screen-${here.pose}`, at(asks ? 1.4 : here.pose === "work" && room.agent === "codex" ? 1.5 : 2.6, shift), room.x + x, floor - y);
  }
}
