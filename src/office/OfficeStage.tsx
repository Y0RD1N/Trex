/** El campus: dos lienzos ampliados, un botón por sala y por planta, y una etiqueta por chat. */
import { useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type Ref } from "react";
import { type Building, type Floor, type OfficeChat, type Placement, type Room, type Spot } from "./building";
import { skyAt, skyHour, type Light } from "./daylight";
import { pacing, Traffic } from "./motion";
import { deepColor, headOf, loadSheet, Painter, skyColor, walkerHeight, type Extras, type Scene } from "./paint";
import { areaBox, fitStage, zoomOn, type Area, type Camera, type Fit, type Size } from "./stage";

export type StageHandle = { /** Manda una cápsula de un chat a otro. */ send: (id: string, from: string, to: string) => void };
type Props = {
  ref?: Ref<StageHandle>;
  building: Building;
  chats: ReadonlyMap<string, OfficeChat>;
  placement: Placement;
  extras: Extras;
  light: Light;
  /** Hora del equipo, con decimales. */
  hour: number;
  /** Sala o planta a la que se acerca la cámara. */
  focus: string | null;
  /** Qué se mira cuando no hay nada elegido. */
  area: Area;
  /** Sala que se ve al entrar si el edificio no cabe. */
  start: string | null;
  /** Sin animaciones ni paseos. */
  still: boolean;
  label: (room: Room) => string | null;
  floorLabel: (floor: Floor) => string | null;
  onRoom: (room: Room) => void;
  onFloor: (floor: Floor) => void;
  onChat: (id: string) => void;
  /** Se pudieron leer los dibujos o no. */
  onReady: (ready: boolean) => void;
};

/** Catorce imágenes por segundo: el ritmo de los dibujos, y muy poco gasto. */
const FRAME_MS = 70;
/** Lo que tarda en pasar de una luz a otra. */
const DUSK_MS = 1100;
/** Sitio de la ficha abierta: a la derecha, o abajo si la vista es estrecha. */
const CARD_WIDTH = 344, NARROW = 720;
/** Alto de los controles de arriba. */
const BAR = 56;
/** Alto de la etiqueta más grande, la de quien pregunta. */
const TAG_HEIGHT = 28;
/** Lo que tarda en acercarse a un edificio. */
const FLY_MS = 560;
/** Lo que brilla una planta recién levantada. */
const FRESH_MS = 1800;
/** Los proyectos con planta. */
const tenants = (building: Building): Set<string> => new Set(building.floors.flatMap(floor => floor.project ? [floor.project.id] : []));
const WHOLE: Camera = { scale: 1, x: 0, y: 0 };

/** Deja encima la imagen anterior mientras se desvanece: la luz cambia sin saltos. */
function dissolve(veil: HTMLCanvasElement, layers: readonly HTMLCanvasElement[]): void {
  veil.width = layers[0].width;
  veil.height = layers[0].height;
  const ctx = veil.getContext("2d")!;
  for (const layer of layers) ctx.drawImage(layer, 0, 0);
  for (const running of veil.getAnimations()) running.cancel();
  veil.animate({ opacity: [1, 0] }, { duration: DUSK_MS, easing: "ease-in-out" });
}

export default function OfficeStage({ ref, building, chats, placement, extras, light, hour, focus, area, start, still, label, floorLabel, onRoom, onFloor, onChat, onReady }: Props) {
  const { spots, hidden } = placement;
  const scroller = useRef<HTMLDivElement>(null);
  const back = useRef<HTMLCanvasElement>(null), front = useRef<HTMLCanvasElement>(null), veil = useRef<HTMLCanvasElement>(null);
  const tags = useRef(new Map<string, HTMLElement>());
  const traffic = useRef<Traffic | null>(null);
  const placed = useRef<{ plan: string; building: Building; spots: ReadonlyMap<string, Spot>; chats: ReadonlyMap<string, OfficeChat> } | null>(null);
  const [view, setView] = useState<Size | null>(null);
  const [painter, setPainter] = useState<{ light: Light; use: Painter } | null>(null);
  const ready = useRef(onReady); ready.current = onReady;

  useLayoutEffect(() => {
    const element = scroller.current!;
    const measure = (): void => setView({ w: element.offsetWidth, h: element.offsetHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useLayoutEffect(() => {
    let current = true;
    loadSheet(light).then(sheet => { if (current) { setPainter({ light, use: new Painter(sheet, light) }); ready.current(true); } }, () => { if (current) ready.current(false); });
    return () => { current = false; };
  }, [light]);

  const fit = useMemo(() => view && fitStage(view, building.street, window.devicePixelRatio || 1, area), [view, building.street, area]);
  // Mientras se carga la luz nueva, el cielo se queda como estaba: el sol no salta al sitio de la luna.
  const shown = useRef(0);
  if (!painter || painter.light === light) shown.current = skyHour(light, hour);
  const at = shown.current;
  const sky = useMemo(() => fit && skyAt(at, fit.world, building.street), [fit, at, building.street]);
  // Se pinta también lo que hay a la derecha del campus: asoma junto a la ficha al acercarse a la última sala.
  const canvas = useMemo(() => fit && { ...fit.world, w: fit.world.w + Math.ceil(CARD_WIDTH / fit.px) }, [fit]);
  const scene = useMemo<Scene | null>(() => canvas && sky && { building, chats, spots, extras, world: canvas, sky }, [canvas, sky, building, chats, spots, extras]);
  const latest = useRef(scene); latest.current = scene;

  /** La cámara está sobre una sala o una planta. */
  const near = useRef(false);
  /** Píxeles de pantalla por píxel del dibujo, con la cámara puesta. */
  const zoom = useRef(2);

  // Quién se mueve: quien cambia de sala va andando, aunque a la vez se añada un despacho.
  const plan = `${building.street} ${building.rooms.map(room => [room.key, room.art, room.x, room.y, room.w].join()).join("|")}`;
  useLayoutEffect(() => {
    const moving = traffic.current ??= new Traffic(building), before = placed.current;
    if (before && before.plan !== plan) moving.rebuild(building);
    moving.keep(spots);
    if (before && !still && !document.hidden) for (const [id, spot] of spots) {
      const last = before.spots.get(id), walking = moving.walkers.some(walker => walker.id === id);
      if (!last) {
        // Descansaba sin sitio a la vista, o es la pareja de quien vuelve al trabajo: sale de su rincón de la casa.
        if (before.chats.has(id.replace(/\+$/, ""))) moving.summon(id, spot);
      } else if (last.room !== spot.room || walking && (last.x !== spot.x || last.level !== spot.level)) {
        // Su sala anterior puede haberse corrido al llegar o irse otro chat.
        const old = before.building.rooms.find(room => room.key === last.room), now = building.rooms.find(room => room.key === last.room);
        moving.travel(id, old && now ? { ...last, x: last.x + now.x - old.x, level: now.level } : last, spot);
      }
    }
    // Si lo que cambia es qué proyectos se ven, la furgoneta no va ni viene: nadie ha subido nada.
    const same = !before || [...tenants(before.building)].sort().join() === [...tenants(building)].sort().join();
    moving.park(extras.van, still || document.hidden || !same);
    moving.setBabies(still ? [] : [...chats.values()].flatMap(chat => chat.babies.slice(0, 2).map(id => ({ id, agent: chat.agent, room: chat.id }))));
    placed.current = { plan, building, spots, chats };
  }, [building, plan, spots, chats, still, extras.van]);

  useImperativeHandle(ref, () => ({ send: (id, from, to) => { if (!still) traffic.current?.send(id, from, to); } }), [still]);

  // El fondo solo se repinta cuando cambia algo que se ve en él.
  const backdrop = scene && painter && JSON.stringify([painter.light, scene.sky, scene.world, plan, building.floors.map(floor => [floor.sign, floor.style]), extras, [...chats.values()].map(chat => [chat.id, chat.project, chat.mood === "work" || chat.mood === "ask"]), [...spots.values()].map(spot => spot.room)]);
  const lit = useRef<Light | null>(null);
  useLayoutEffect(() => {
    const ctx = back.current?.getContext("2d");
    if (!ctx || !painter || !latest.current) return;
    if (lit.current && lit.current !== painter.light && !still) dissolve(veil.current!, [back.current!, front.current!]);
    lit.current = painter.light;
    painter.use.still(ctx, latest.current);
  }, [backdrop, painter]);

  useLayoutEffect(() => {
    const ctx = front.current?.getContext("2d");
    if (!ctx || !painter || !fit) return;
    const { px, world } = fit;
    const draw = (time: number | null): void => {
      const now = latest.current, moving = still ? null : traffic.current;
      if (!now) return;
      painter.use.moving(ctx, now, moving, time);
      const tops = new Map(now.building.rooms.filter(room => room.chat).map(room => [room.key, room.y]));
      const walkers = new Map(moving?.walkers.map(walker => [walker.id, walker]));
      for (const [id, tag] of tags.current) {
        const spot = now.spots.get(id), chat = now.chats.get(id), walker = walkers.get(id);
        if (!spot || !chat) continue;
        const head = walker ? { x: walker.x, y: walker.feet - walkerHeight(walker.agent) } : headOf(pacing(spot, time));
        // Bajo el canto de la planta: así no tapa el nombre del proyecto.
        const beam = walker || !tops.has(spot.room) ? -Infinity : tops.get(spot.room)! + 2 + TAG_HEIGHT / zoom.current;
        tag.style.left = `${(world.x + head.x) * px}px`;
        tag.style.top = `${(world.y + Math.max(head.y - 1, beam)) * px}px`;
      }
    };
    if (still) { draw(null); return; }
    let frame = 0, last = 0;
    const loop = (now: number): void => {
      frame = requestAnimationFrame(loop);
      if (now - last < FRAME_MS) return;
      traffic.current?.step(Math.min(.2, (now - last) / 1000));
      last = now;
      draw(now / 1000);
    };
    draw(performance.now() / 1000);
    frame = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(frame);
    // Con animación, el bucle ya lee la última escena; sin ella hay que repintar en cada cambio.
  }, [painter, fit, still, still ? scene : null]);

  // Al entrar, a la vista queda quien te necesita o el proyecto abierto; al cambiar de vista, el edificio elegido;
  // al enseñar un proyecto en la barra lateral, su planta. Si solo cambia la altura, la calle no se mueve del sitio.
  const world = useRef<HTMLDivElement>(null);
  const scrolled = useRef({ left: 0, top: 0 });
  const seen = useRef<{ fit: Fit; area: Area; building: Building } | null>(null);
  const [fresh, setFresh] = useState<ReadonlySet<string>>(new Set());
  useLayoutEffect(() => {
    const element = scroller.current, last = seen.current;
    if (!fit || !element) return;
    seen.current = { fit, area, building };
    const residents = last && tenants(last.building);
    const raised = residents ? building.floors.filter(floor => floor.sign && floor.level > 0 && !residents.has(floor.project!.id)) : [];
    if (raised.length) setFresh(new Set(raised.map(floor => floor.key)));
    const entering = last?.area !== area;
    if (last && !entering && !raised.length && last.building.street === building.street) return;
    // Con una ficha abierta manda la cámara, que ya sigue a su sala.
    if (last && !entering && near.current) return;
    const { left, top } = last ? scrolled.current : { left: 0, top: 0 };
    const middle = { w: element.clientWidth / 2, h: element.clientHeight / 2 };
    if (entering || !last) {
      const room = area === "all" ? building.rooms.find(item => item.key === start) : undefined, box = room ?? areaBox(area, building.street, building.floors[0].y);
      element.scrollLeft = (fit.world.x + box.x + box.w / 2) * fit.px - middle.w;
      element.scrollTop = (fit.world.y + box.y + box.h / 2) * fit.px - middle.h;
    } else {
      const { px, world: old } = last.fit, floor = raised[raised.length - 1];
      element.scrollLeft = (fit.world.x + (left + middle.w) / px - old.x) * fit.px - middle.w;
      element.scrollTop = (fit.world.y + (floor ? floor.y + floor.h / 2 : building.street + (top + middle.h) / px - old.y - last.building.street)) * fit.px - middle.h;
    }
    scrolled.current = { left: element.scrollLeft, top: element.scrollTop };
    if (!last || still) return;
    // Sale de donde estaba la calle, con el tamaño de antes, y llega a su sitio.
    const k = last.fit.px / fit.px;
    const shift = [last.fit.world.x * last.fit.px - left + element.scrollLeft - k * fit.world.x * fit.px,
      (last.fit.world.y + last.building.street) * last.fit.px - top + element.scrollTop - k * (fit.world.y + building.street) * fit.px];
    if (k !== 1 || Math.abs(shift[0]) >= 1 || Math.abs(shift[1]) >= 1) world.current?.animate({ transform: [`translate(${shift[0]}px, ${shift[1]}px) scale(${k})`, "none"] }, { duration: FLY_MS, easing: "cubic-bezier(.3, .7, .2, 1)" });
  }, [fit, area, building, start, still]);
  useEffect(() => {
    if (!fresh.size) return;
    const timer = setTimeout(() => setFresh(new Set()), FRESH_MS);
    return () => clearTimeout(timer);
  }, [fresh]);

  const target = focus ? building.rooms.find(room => room.key === focus) ?? building.floors.find(floor => floor.key === focus) : undefined;
  near.current = !!target;
  const narrow = !!view && view.w < NARROW;
  const camera = useMemo(() => {
    if (!target || !fit || !view || !scroller.current) return WHOLE;
    const { scrollLeft: left, scrollTop: top } = scroller.current;
    return zoomOn(target, fit, view, { left, top }, narrow ? { top: BAR, right: 0, bottom: view.h * .46 } : { top: BAR, right: CARD_WIDTH, bottom: 0 });
  }, [target?.key, target?.x, target?.y, fit, view, narrow]);

  const button = (place: Room | Floor, name: string | null, onClick: () => void) => fit && name && (
    <button key={place.key} type="button" className="office-room" data-room={place.key} data-fresh={fresh.has(place.key) || undefined} aria-label={name} aria-pressed={focus === place.key}
      style={{ left: (fit.world.x + place.x) * fit.px, top: (fit.world.y + place.y) * fit.px, width: place.w * fit.px, height: place.h * fit.px }} onClick={onClick} />
  );
  // Donde se juntan más de dos, las etiquetas se acortan para no taparse.
  const company = new Map<string, number>();
  for (const spot of spots.values()) company.set(spot.room, (company.get(spot.room) ?? 0) + 1);
  const unit = zoom.current = (fit?.px ?? 2) * camera.scale;
  return (
    <div ref={scroller} onScroll={event => { scrolled.current = { left: event.currentTarget.scrollLeft, top: event.currentTarget.scrollTop }; }} tabIndex={-1} className={`office-scroll${target ? " is-near" : ""}`} data-scroll-x={fit?.scrollX || undefined} data-scroll-y={fit?.scrollY || undefined}
      style={{ background: `linear-gradient(${skyColor(light)} 50%, ${deepColor(light)} 50%)` }}>
      {fit && <div ref={world} className="office-world" data-ready={painter ? "" : undefined}
        style={{ width: fit.world.w * fit.px, height: fit.world.h * fit.px, transform: `translate(${camera.x}px, ${camera.y}px) scale(${camera.scale})`,
          "--unit": `${unit}px`, "--shrink": 1 / camera.scale } as CSSProperties}>
        <canvas ref={back} width={canvas!.w} height={canvas!.h} style={{ width: canvas!.w * fit.px }} aria-hidden="true" />
        <canvas ref={front} width={canvas!.w} height={canvas!.h} style={{ width: canvas!.w * fit.px }} aria-hidden="true" />
        <canvas ref={veil} className="office-veil" width={1} height={1} style={{ width: canvas!.w * fit.px }} aria-hidden="true" />
        {/* Las plantas, detrás: se eligen por sus cuartitos y tabiques, que no son de nadie. */}
        {building.floors.map(floor => button(floor, floorLabel(floor), () => onFloor(floor)))}
        {building.rooms.map(room => button(room, label(room), () => onRoom(room)))}
        {painter && [...chats.values()].filter(chat => spots.has(chat.id)).map(chat => (
          // La sala ya lo dice todo a quien usa teclado o lector de pantalla.
          <span key={chat.id} className={`office-tag is-${chat.mood}`} data-home={spots.get(chat.id)!.room === chat.id ? undefined : company.get(spots.get(chat.id)!.room)! > 2 ? "full" : ""} aria-hidden="true"
            ref={element => { if (!element) return; tags.current.set(chat.id, element); return () => { tags.current.delete(chat.id); }; }}
            onClick={() => onChat(chat.id)}>
            {chat.mood === "work" && <i className="activity-mark" />}<span>{chat.title}</span>
          </span>
        ))}
        {painter && building.rooms.filter(room => hidden.has(room.key)).map(room => (
          <span key={room.key} className="office-tag office-more" aria-hidden="true" onClick={() => onRoom(room)}
            style={{ left: (fit.world.x + room.x + room.w - 24) * fit.px, top: (fit.world.y + room.y + room.h - 4) * fit.px }}>{hidden.get(room.key)} más</span>
        ))}
      </div>}
    </div>
  );
}
