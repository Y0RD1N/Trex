/** El edificio: dos lienzos ampliados, un botón por sala y una etiqueta por chat. */
import { useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type Ref } from "react";
import { PARTNER, type Building, type OfficeChat, type Room, type Spot } from "./building";
import { Traffic } from "./motion";
import { deepColor, headOf, loadSheet, Painter, skyColor, walkerHeight, type Extras, type Light, type Scene } from "./paint";
import { fitStage, zoomOn, type Camera, type Size } from "./stage";

export type StageHandle = { /** Manda una cápsula de un chat a otro. */ send: (id: string, from: string, to: string) => void };
type Props = {
  ref?: Ref<StageHandle>;
  building: Building;
  chats: ReadonlyMap<string, OfficeChat>;
  spots: ReadonlyMap<string, Spot>;
  extras: Extras;
  light: Light;
  /** Sala a la que se acerca la cámara. */
  focus: string | null;
  /** Sala que se ve al entrar si el edificio no cabe. */
  start: string | null;
  /** Sin animaciones ni paseos. */
  still: boolean;
  label: (room: Room) => string | null;
  onRoom: (room: Room) => void;
  onChat: (id: string) => void;
  /** Se pudieron leer los dibujos o no. */
  onReady: (ready: boolean) => void;
};

/** Catorce imágenes por segundo: el ritmo de los dibujos, y muy poco gasto. */
const FRAME_MS = 70;
/** Sitio de la ficha abierta: a la derecha, o abajo si la vista es estrecha. */
const CARD_WIDTH = 344, NARROW = 720;
const WHOLE: Camera = { scale: 1, x: 0, y: 0 };

export default function OfficeStage({ ref, building, chats, spots, extras, light, focus, start, still, label, onRoom, onChat, onReady }: Props) {
  const scroller = useRef<HTMLDivElement>(null);
  const back = useRef<HTMLCanvasElement>(null), front = useRef<HTMLCanvasElement>(null);
  const tags = useRef(new Map<string, HTMLElement>());
  const traffic = useRef<Traffic | null>(null);
  const placed = useRef<{ plan: string; spots: ReadonlyMap<string, Spot> }>({ plan: "", spots: new Map() });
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

  const fit = useMemo(() => view && fitStage(view, building.street, window.devicePixelRatio || 1), [view, building.street]);
  const scene = useMemo<Scene | null>(() => fit && { building, chats, spots, extras, world: fit.world }, [fit, building, chats, spots, extras]);
  const latest = useRef(scene); latest.current = scene;

  // Quién se mueve: si el edificio es el mismo, quien cambia de sala va andando.
  const plan = building.rooms.map(room => `${room.key} ${room.kind}`).join("|");
  useLayoutEffect(() => {
    const moving = traffic.current ??= new Traffic(building);
    if (placed.current.plan !== plan) moving.rebuild(building);
    else if (!still && !document.hidden) for (const [id, spot] of spots) {
      const before = placed.current.spots.get(id), chat = chats.get(id);
      if (before && chat && id !== PARTNER && before.room !== spot.room) moving.travel(id, chat.agent, before, spot);
    }
    moving.setBabies(still ? [] : [...chats.values()].flatMap(chat => chat.babies.slice(0, 2).map(id => ({ id, agent: chat.agent, room: chat.id }))));
    placed.current = { plan, spots };
  }, [building, plan, spots, chats, still]);

  useImperativeHandle(ref, () => ({ send: (id, from, to) => { if (!still) traffic.current?.send(id, from, to); } }), [still]);

  // El fondo solo se repinta cuando cambia algo que se ve en él.
  const backdrop = scene && painter && JSON.stringify([painter.light, scene.world, plan, building.floors.map(floor => floor.sign), extras, [...chats.values()].map(chat => [chat.id, chat.project, chat.mood === "work" || chat.mood === "ask"]), [...spots.values()].map(spot => [spot.room, spot.pose === "nap"])]);
  useLayoutEffect(() => {
    const ctx = back.current?.getContext("2d");
    if (ctx && painter && latest.current) painter.use.still(ctx, latest.current);
  }, [backdrop, painter]);

  useLayoutEffect(() => {
    const ctx = front.current?.getContext("2d");
    if (!ctx || !painter || !fit) return;
    const { px, world } = fit;
    const draw = (time: number | null): void => {
      const now = latest.current, moving = still ? null : traffic.current;
      if (!now) return;
      painter.use.moving(ctx, now, moving, time);
      const walkers = new Map(moving?.walkers.map(walker => [walker.id, walker]));
      for (const [id, tag] of tags.current) {
        const spot = now.spots.get(id), chat = now.chats.get(id), walker = walkers.get(id);
        if (!spot || !chat) continue;
        const head = walker ? { x: walker.x, y: walker.feet - walkerHeight(chat.agent) } : headOf(chat.agent, spot);
        // Quien duerme colgado de la barra la lleva más arriba, para no tapar a los demás; la de quien pregunta, más abajo: no tapa el nombre del proyecto.
        const lift = walker ? 0 : spot.room === "cafe" && chat.agent === "agy" ? 8 : spot.pose === "ask" ? -3 : 0;
        tag.style.left = `${(world.x + head.x) * px}px`;
        tag.style.top = `${(world.y + head.y - 1 - lift) * px}px`;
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

  // Al entrar, a la vista queda quien te necesita o el proyecto abierto.
  const arrived = useRef(false);
  useLayoutEffect(() => {
    if (!fit || arrived.current || !scroller.current) return;
    arrived.current = true;
    const room = building.rooms.find(item => item.key === start);
    scroller.current.scrollTop = room ? (fit.world.y + room.y + room.h / 2) * fit.px - scroller.current.clientHeight / 2 : fit.world.h * fit.px;
    scroller.current.scrollLeft = (scroller.current.scrollWidth - scroller.current.clientWidth) / 2;
  }, [fit, building, start]);

  const target = focus ? building.rooms.find(room => room.key === focus) : undefined;
  const narrow = !!view && view.w < NARROW;
  const camera = useMemo(() => {
    if (!target || !fit || !view || !scroller.current) return WHOLE;
    const { scrollLeft: left, scrollTop: top } = scroller.current;
    return zoomOn(target, fit, view, { left, top }, narrow ? { right: 0, bottom: view.h * .46 } : { right: CARD_WIDTH, bottom: 0 });
  }, [target?.key, target?.y, fit, view, narrow]);

  const unit = (fit?.px ?? 2) * camera.scale;
  return (
    <div ref={scroller} tabIndex={-1} className={`office-scroll${target ? " is-near" : ""}`} data-scroll-x={fit?.scrollX || undefined} data-scroll-y={fit?.scrollY || undefined}
      style={{ background: `linear-gradient(${skyColor(light)} 50%, ${deepColor(light)} 50%)` }}>
      {fit && <div className="office-world" data-ready={painter ? "" : undefined}
        style={{ width: fit.world.w * fit.px, height: fit.world.h * fit.px, transform: `translate(${camera.x}px, ${camera.y}px) scale(${camera.scale})`,
          "--unit": `${unit}px`, "--shrink": 1 / camera.scale } as CSSProperties}>
        <canvas ref={back} width={fit.world.w} height={fit.world.h} aria-hidden="true" />
        <canvas ref={front} width={fit.world.w} height={fit.world.h} aria-hidden="true" />
        {building.rooms.map(room => {
          const name = label(room);
          return name && <button key={room.key} type="button" className="office-room" data-room={room.key} aria-label={name} aria-pressed={focus === room.key}
            style={{ left: (fit.world.x + room.x) * fit.px, top: (fit.world.y + room.y) * fit.px, width: room.w * fit.px, height: room.h * fit.px }}
            onClick={() => onRoom(room)} />;
        })}
        {painter && [...chats.values()].filter(chat => spots.has(chat.id)).map(chat => (
          // La sala ya lo dice todo a quien usa teclado o lector de pantalla.
          <span key={chat.id} className={`office-tag is-${chat.mood}`} data-shared={["cafe", "meeting"].includes(spots.get(chat.id)!.room) || undefined} aria-hidden="true"
            ref={element => { if (!element) return; tags.current.set(chat.id, element); return () => { tags.current.delete(chat.id); }; }}
            onClick={() => onChat(chat.id)}>
            {chat.mood === "work" && <i className="activity-mark" />}<span>{chat.title}</span>
          </span>
        ))}
      </div>}
    </div>
  );
}
