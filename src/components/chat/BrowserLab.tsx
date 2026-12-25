import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { ClipboardEvent, KeyboardEvent, MouseEvent, WheelEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { browserBridgeConfigure, browserBridgeStatus, formatError, type BrowserBridgeStatus } from "../../api";
import { projectChatsStore } from "../../projectRequests";
import type { AgentProvider } from "../../types";
import AgentIcon from "../AgentIcon";
import Select from "../Select";
import { ArrowRightIcon, CheckIcon, CloseIcon, GlobeIcon, MaximizeIcon, MinimizeIcon, MoonIcon, PlusIcon, RefreshIcon, ShieldIcon, StopIcon, SunIcon } from "../Icons";
import "./BrowserLab.css";

type Props = { session: string; provider: AgentProvider; projectId?: string | null; visible: boolean };
type Args = Record<string, unknown>;
type Tab = { id: string; url: string; title: string };
type Step = { id: number; op: string; label: string; ms: number; ok: boolean; error?: string };
type Dialog = { type: string; message: string; default: string };
type Frame = { running: false } | {
  running: true; stamp: string; image: string | null; tabs: Tab[]; target: string; manual: boolean; mobile: boolean;
  width: number; height: number; dark: boolean; stalled: boolean;
  cursor: [number, number] | null; dialog: Dialog | null; steps: Step[]; shots: number[];
  console: { type: string; text: string; at?: string }[];
  network: { method: string; url: string; status?: number; error?: string; canceled?: string; body?: string; ms?: number; bytes?: number }[];
};
type Preview = { id: number; data: string };
type Difference = { percent: number; image: { data: string }; note?: string };
const sections = ["Pruebas", "Consola", "Red", "Capturas", "Calidad"] as const;
type Section = typeof sections[number];
const names: Record<AgentProvider, string> = { antigravity: "Antigravity", claude: "Claude Code", codex: "Codex", trex: "Trex CLI" };
const keys = ["Enter", "Backspace", "Delete", "Tab", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"];
const request = <T,>(session: string, op: string, args: Args = {}) => invoke<T>("browser_lab", { session, op, args });
const sizes = [
  { value: "mobile", label: "Móvil", width: 390, height: 844, icon: "mobile" },
  { value: "tablet", label: "Tableta", width: 820, height: 1180, icon: "tablet" },
  { value: "desktop", label: "Escritorio", width: 1280, height: 800, icon: "desktop" },
  { value: "wide", label: "Pantalla ancha", width: 1920, height: 1080, icon: "desktop" },
] as const;
/** Del ratón sobre la imagen a píxeles de la página emulada. */
function point(event: { clientX: number; clientY: number }, image: HTMLElement, page: { width: number; height: number }) {
  const r = image.getBoundingClientRect();
  return { x: (event.clientX - r.left) / r.width * page.width, y: (event.clientY - r.top) / r.height * page.height };
}
function SymbolIcon({ icon }: { icon: "camera" | "desktop" | "mobile" | "tablet" | "compare" | "pointer" | "inspect" }) {
  const paths = { camera: "M3 7h4l2-3h6l2 3h4v13H3z M16 13a4 4 0 1 1-8 0 4 4 0 1 1 8 0",
    desktop: "M3 4h18v13H3z M12 17v3 M8 20h8", mobile: "M6 2h12v20H6z M11 19h2", tablet: "M4 3h16v18H4z M11 18h2",
    inspect: "M4 9V4h5 M15 4h5v5 M4 15v5h5 M11 11l10 4-4 2-2 4z",
    pointer: "M3 3l17 7-7 3-3 7z", compare: "M12 2v20 M9 5H4v14h5 M15 5h5v14h-5" };
  return <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinejoin="round" strokeLinecap="round" aria-hidden><path d={paths[icon]} /></svg>;
}

function sessionOption(value: string, provider: AgentProvider, text: string) {
  const label = text.trim().replace(/^(?:\[Imagen \d+\]\s*)+/i, "").replace(/\s+/g, " ") || "Chat sin título";
  return { value, label, description: names[provider], title: `${names[provider]} · ${label}`, icon: <AgentIcon kind={provider} /> };
}

export default function BrowserLab({ session, projectId, provider, visible }: Props) {
  const chats = useSyncExternalStore(projectChatsStore.subscribe, projectChatsStore.get);
  const [selected, setSelected] = useState<string | null>(null);
  const [wide, setWide] = useState(false);
  const options = [sessionOption(session, provider, "Este chat"), ...chats
    .filter(c => !!projectId && c.projectId === projectId && c.session !== session)
    .map(c => sessionOption(c.session, c.provider, c.label))];
  const current = options.find(option => option.value === selected) ?? options[0];
  return <section className="trex-lab" id={`lab-${session}`} aria-label="Navegador de pruebas" data-wide={wide}>
    <LabSession key={current.value} session={current.value} visible={visible} owner={current.description} controls={<>
      <Select className="lab-session" menuClassName="lab-session-menu" align="end" autoFocus={selected === current.value}
        aria-label="Sesión de pruebas" title={current.title} value={current.value} options={options} onChange={setSelected} />
      <button title={wide ? "Volver al chat" : "Ampliar navegador"} aria-label={wide ? "Volver al chat" : "Ampliar navegador"} onClick={() => setWide(!wide)}>{wide ? <MinimizeIcon /> : <MaximizeIcon />}</button>
    </>} />
  </section>;
}

function LabSession({ session, visible, owner, controls }: { session: string; visible: boolean; owner: string; controls: React.ReactNode }) {
  const [status, setStatus] = useState<BrowserBridgeStatus>();
  const [frame, setFrame] = useState<Frame>({ running: false });
  const [draft, setDraft] = useState<string | null>(null);
  const [section, setSection] = useState<Section>("Pruebas");
  const [fold, setFold] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [inspect, setInspect] = useState(false);
  const [selection, setSelection] = useState("");
  const [previews, setPreviews] = useState<Preview[]>([]);
  const [difference, setDifference] = useState<Difference | null>(null);
  const [marked, setMarked] = useState(false);
  const [reply, setReply] = useState<string | null>(null);
  const [review, setReview] = useState<string[] | null>(null);
  const [confirm, setConfirm] = useState(false);
  const [revision, setRevision] = useState(0);
  const pending = useRef(false);
  const newTab = useRef(false);
  const address = useRef<HTMLInputElement>(null);
  const running = frame.running;
  const enabled = !!status?.labEnabled;
  const active = running ? frame.tabs.find(t => t.id === frame.target) : undefined;
  const manual = running && frame.manual;
  const refresh = useCallback(() => setRevision(n => n + 1), []);
  useEffect(() => {
    let live = true, seq = 0;
    function update() {
      const n = ++seq;
      void browserBridgeStatus().then(s => {
        if (live && n === seq) {
          setStatus(s);
          if (!s.labEnabled) { setFrame({ running: false }); setPreviews([]); }
        }
      }).catch(e => { if (live) setError(formatError(e)); });
    }
    update();
    const off = listen("browser-bridge://status", update);
    return () => { live = false; void off.then(unlisten => unlisten()); };
  }, []);
  // Ninguna cola de imágenes. En segundo plano el agente sigue trabajando sin capturar la pantalla.
  useEffect(() => {
    if (!visible || !enabled || previews.length) return;
    let live = true, timer = 0, fetching = false, stamp = "", idle = 0, interval = 275;
    const poll = async () => {
      clearTimeout(timer);
      if (!live || document.hidden || fetching) return;
      let delay = 1200;
      fetching = true;
      try {
        const data = await request<Frame | { unchanged: true }>(session, "frame", { stamp });
        if (!live) return;
        if ("unchanged" in data) {
          delay = ++idle > 8 ? 800 : interval;
          return;
        }
        idle = 0;
        stamp = data.running ? data.stamp : "";
        setFrame(data);
        if (data.running) {
          interval = data.manual ? 115 : 275;
          delay = interval;
        }
      } catch (e) { if (live) setError(formatError(e)); delay = 3000; }
      finally { fetching = false; if (live && !document.hidden) timer = window.setTimeout(poll, delay); }
    };
    void poll();
    document.addEventListener("visibilitychange", poll);
    return () => { live = false; clearTimeout(timer); document.removeEventListener("visibilitychange", poll); };
  }, [session, visible, enabled, revision, previews.length]);
  async function act(op: string, args: Args = {}) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true); setError(""); setSelection("");
    try {
      if (op === "enable" && status) {
        const next = await browserBridgeConfigure({ enabled: status.enabled, port: status.port, labEnabled: true });
        setStatus(next);
      } else {
        const result = await request<{ selector?: string; text?: string }>(session, op, args);
        if (op === "open" || op === "switch" || op === "close") { setDraft(null); setConfirm(false); }
        if (op === "close") setFrame({ running: false });
        if (op === "screenshot") { setSection("Capturas"); setFold(false); }
        if (op === "audit") setReview((result.text ?? "").split("\n").slice(1));
        if (op === "inspect") { setInspect(false); setSelection(result.selector ?? ""); }
      }
    } catch (e) { setError(formatError(e)); }
    finally { pending.current = false; setBusy(false); refresh(); }
  }
  const dispatch = (action: string, args: Args = {}) => void act("act", { action, ...args });
  async function show(ids: number[]) {
    setError(""); setDifference(null); setMarked(false);
    try {
      setPreviews(await Promise.all(ids.map(async id => ({ id, data: await request<string>(session, "saved", { id }) }))));
      if (ids.length === 2) setDifference(await request<Difference>(session, "compare", { before: ids[0], after: ids[1] }));
    } catch (e) { setError(formatError(e)); }
  }
  const input = useRef(Promise.resolve());
  function send(args: Args) {
    input.current = input.current.then(() => request(session, "act", { ...args, manualInput: true, target: active?.id }))
      .then(() => undefined, e => setError(formatError(e)));
  }
  // Un movimiento a la vez: si la página va más lenta que el ratón, solo cuenta la última posición.
  const move = useRef<{ next: Args | null; busy: boolean }>({ next: null, busy: false });
  function moveTo(at: Args) {
    move.current.next = at;
    if (move.current.busy) return;
    move.current.busy = true;
    const step = () => {
      const next = move.current.next;
      move.current.next = null;
      if (!next) { move.current.busy = false; return; }
      send({ action: "move", ...next });
      input.current = input.current.then(() => { window.setTimeout(step, 25); });
    };
    step();
  }
  const release = useRef<(() => void) | null>(null);
  useEffect(() => () => release.current?.(), []);
  function press(event: MouseEvent<HTMLImageElement>) {
    if (!manual || inspect || event.button !== 0 || !running) return;
    event.preventDefault();
    const image = event.currentTarget, page = { width: frame.width, height: frame.height }, count = Math.min(event.detail || 1, 3);
    image.focus();
    send({ action: "down", count, ...point(event, image, page) });
    // El gesto sigue aunque el ratón salga de la imagen, como en cualquier navegador.
    const drag = (e: globalThis.MouseEvent) => moveTo(point(e, image, page));
    const stop = () => { window.removeEventListener("mousemove", drag); window.removeEventListener("mouseup", up); release.current = null; };
    const up = (e: globalThis.MouseEvent) => {
      if (e.button !== 0) return;
      stop();
      const at = point(e, image, page);
      if (move.current.next) { move.current.next = null; send({ action: "move", ...at }); }
      send({ action: "up", count, ...at });
    };
    release.current?.();
    release.current = stop;
    window.addEventListener("mousemove", drag);
    window.addEventListener("mouseup", up);
  }
  function keyDown(event: KeyboardEvent<HTMLImageElement>) {
    if (!manual || event.nativeEvent.isComposing) return;
    if (event.key === "Escape") { event.stopPropagation(); event.currentTarget.blur(); return; }
    // AltGr llega como Ctrl+Alt, pero escribe: así se teclean @, # o [ en un teclado español.
    const typed = [...event.key].length === 1, shortcut = (event.ctrlKey || event.metaKey || event.altKey) && !event.getModifierState("AltGraph");
    if (shortcut) {
      if (!typed && !keys.includes(event.key)) return;
      // Copiar, cortar y pegar siguen siendo del equipo. Pegar llega por onPaste.
      if ((event.ctrlKey || event.metaKey) && ["c", "x", "v"].includes(event.key.toLowerCase())) return;
      const parts = [event.ctrlKey && "Control", event.metaKey && "Meta", event.altKey && "Alt", event.shiftKey && "Shift", event.key === " " ? "Space" : event.key];
      send({ action: "key", key: parts.filter(Boolean).join("+") });
    } else if (keys.includes(event.key)) send({ action: "key", key: event.shiftKey ? `Shift+${event.key}` : event.key });
    else if (typed) send({ action: "type", text: event.key });
    else return;
    event.preventDefault(); event.stopPropagation();
  }
  function paste(event: ClipboardEvent<HTMLImageElement>) {
    const text = event.clipboardData.getData("text/plain");
    if (!manual || !text) return;
    event.preventDefault(); event.stopPropagation();
    if (new Blob([text]).size > 16000) { setError("El texto pegado supera 16 KB."); return; }
    send({ action: "paste", text });
  }
  const wheel = useRef(0);
  function scroll(event: WheelEvent<HTMLImageElement>) {
    if (!manual || !running || performance.now() < wheel.current) return;
    wheel.current = performance.now() + 40;
    send({ action: "scroll", ...point(event, event.currentTarget, frame), dy: event.deltaY, dx: event.deltaX });
  }
  const checks = running ? frame.steps.filter(s => s.op === "check") : [];
  const latest = checks[checks.length - 1];
  const preview = previews.length > 0;
  const actionLabel = manual ? "Devolver el control al agente" : "Pausar al agente y tomar el control";
  const size = running ? sizes.find(s => s.width === frame.width && s.height === frame.height) : undefined;
  const dialog = running ? frame.dialog : null;
  useEffect(() => setReply(null), [dialog?.message, dialog?.type]);
  const url = draft ?? (active?.url === "about:blank" ? "" : active?.url ?? "");
  return <>
    <div className="lab-strip">
      <div className="lab-tabs">
        {running ? frame.tabs.map(t => <div key={t.id} className="lab-tab" data-active={frame.target === t.id && !preview}>
          <button title={t.url} onClick={() => { setPreviews([]); if (frame.target !== t.id) void act("switch", { id: t.id }); }}><GlobeIcon size={14}/><span>{t.title || t.url}</span></button>
          {frame.tabs.length > 1 && <button title="Cerrar pestaña" aria-label="Cerrar pestaña" onClick={() => void act("close_tab", { id: t.id })}><CloseIcon size={12} /></button>}
        </div>) : <span className="lab-empty-tab"><GlobeIcon /> Sesión aislada</span>}
        {running && <button aria-label="Nueva pestaña" title="Abrir una URL en otra pestaña" onClick={() => { setPreviews([]); newTab.current = true; setDraft(""); address.current?.focus(); }}><PlusIcon /></button>}
      </div>
      {running && <button className="lab-live" aria-label={actionLabel} title={actionLabel} aria-pressed={manual} disabled={busy} onClick={() => void act("manual", { value: !manual })}><i/>{manual ? "Tu control ▶" : "En vivo Ⅱ"}</button>}
      {controls}
    </div>
    {!enabled ? <div className="lab-welcome"><GlobeIcon size={32} /><h3>Un navegador para probar tu trabajo</h3>
      <p>Codex, Claude Code, Antigravity y Trex CLI podrán probar páginas y consultar capturas y registros. Cada chat tendrá un perfil temporal separado de tus cuentas.</p>
      <button className="lab-primary" disabled={busy || !status} onClick={() => void act("enable")}>Activar navegador de pruebas</button>
      <small>También en Ajustes › Conexiones › Navegador</small></div> :
      <>
        <form className="lab-bar" onSubmit={e => {
          e.preventDefault();
          const raw = url.trim();
          if (!raw) return;
          if (/^[a-z][\w+.-]*:(?!\d)/i.test(raw) && !/^https?:\/\//i.test(raw)) { setError("Usa una dirección HTTP o HTTPS."); return; }
          setPreviews([]);
          void act("open", { url: /^https?:\/\//i.test(raw) ? raw : "http://" + raw, newTab: running && newTab.current });
          newTab.current = false;
        }}>
          {(["back", "forward", "reload"] as const).map((action,i) => <button type="button" className={`lab-nav ${action}`} key={action} title={["Atrás","Adelante","Recargar"][i]} disabled={!running || busy || preview} onClick={() => dispatch(action)}>{i === 2 ? <RefreshIcon/> : <ArrowRightIcon/>}</button>)}
          <label className="lab-address"><ShieldIcon size={14} /><input ref={address} value={url} spellCheck={false} placeholder="http://localhost:5173" aria-label="Dirección de prueba"
            onFocus={e => e.currentTarget.select()} onChange={e => setDraft(e.target.value)} onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); setDraft(null); newTab.current = false; } }} />
            <button type="submit" aria-label="Abrir dirección" disabled={busy || !url.trim()}><ArrowRightIcon size={14}/></button></label>
          {running && <>
            <Select className="lab-size" align="end" aria-label={`Tamaño de pantalla · ${frame.width} × ${frame.height}`} title={`${size?.label ?? "A medida"} · ${frame.width} × ${frame.height}`}
              disabled={busy || preview} value={size?.value ?? "custom"} onChange={preset => { if (preset !== "custom") void act("device", { preset }); }}
              options={[...sizes.map(s => ({ value: s.value, label: s.label, description: `${s.width} × ${s.height}`, icon: <SymbolIcon icon={s.icon}/> })),
                ...(size ? [] : [{ value: "custom", label: "A medida", description: `${frame.width} × ${frame.height}`, icon: <SymbolIcon icon={frame.mobile ? "mobile" : "desktop"}/> }])]} />
            <button type="button" title={frame.dark ? "Probar en tema claro" : "Probar en tema oscuro"} aria-label="Tema oscuro de la página" aria-pressed={frame.dark} disabled={busy || preview} onClick={() => void act("device", { dark: !frame.dark })}>{frame.dark ? <SunIcon/> : <MoonIcon/>}</button>
            <button type="button" title="Inspeccionar elemento" aria-pressed={inspect} disabled={preview} onClick={() => setInspect(!inspect)}><SymbolIcon icon="inspect" /></button>
            <button type="button" title="Guardar captura" disabled={busy || preview} onClick={() => void act("screenshot")}><SymbolIcon icon="camera" /></button>
            <button type="button" title="Cerrar sesión de prueba" onClick={() => setConfirm(!confirm)}><StopIcon size={14}/></button>
          </>}
        </form>
        {confirm && <div className="lab-notice">¿Cerrar Chromium y descartar este perfil y sus capturas?<button onClick={() => {setPreviews([]);void act("close");}}>Cerrar sesión</button><button onClick={() => setConfirm(false)}>Cancelar</button></div>}
        {selection && <div className="lab-notice"><code>{selection}</code><button onClick={() => void act("check", {selector:selection,label:"Elemento visible · " + selection})}>Comprobar</button><button onClick={() => setSelection("")}><CloseIcon/></button></div>}
        {status?.error && <div className="lab-notice" role="alert">Conexión de los agentes · {status.error}</div>}
        <div className="lab-stage">
          {preview ? <div className="lab-compare">
            <header><SymbolIcon icon="compare" />{previews.length === 2 ? "Comparación visual" : "Captura de prueba"}
              {difference && <small>{difference.percent === 0 ? "Sin diferencias" : `Cambió el ${difference.percent.toLocaleString("es", { maximumFractionDigits: 2 })} %`}{difference.note && " · distinto tamaño"}</small>}
              {!!difference?.percent && <button aria-pressed={marked} onClick={() => setMarked(!marked)}>Señalar cambios</button>}<button onClick={() => setPreviews([])}>Volver <CloseIcon/></button></header>
            <div>{previews.map((p,i) => <figure key={p.id}><figcaption>{previews.length > 1 ? i ? "Después" : "Antes" : "Captura"} · #{p.id}
              <a href={"data:image/png;base64,"+p.data} download={`trex-${p.id}.png`}>Guardar PNG</a></figcaption>
              <img alt={marked && i ? `Cambios de la captura ${p.id}` : `Captura ${p.id}`} src={"data:image/png;base64,"+(marked && i && difference ? difference.image.data : p.data)}/></figure>)}</div>
          </div> : !running ? <div className="lab-welcome"><GlobeIcon size={32}/><h3>{busy ? "Abriendo Chromium…" : "Listo para probar"}</h3>
            <p>Escribe una dirección arriba o pide a {owner} que pruebe tu proyecto. Si acabas de activarlo, abre un chat nuevo para conectar las herramientas.</p>

            <small>Perfil temporal · Se cierra tras 15 minutos sin uso</small></div>
          : dialog ? <form className="lab-welcome" onSubmit={e => { e.preventDefault(); dispatch("accept", dialog.type === "prompt" ? { text: reply ?? dialog.default } : {}); }}>
            <small>La página pregunta</small><p>{dialog.message || (dialog.type === "beforeunload" ? "¿Salir de la página? Los cambios sin guardar se perderán." : "Sin texto")}</p>
            {dialog.type === "prompt" && <input className="lab-reply" autoFocus aria-label="Respuesta" value={reply ?? dialog.default} onChange={e => setReply(e.target.value)} />}
            <div>{dialog.type !== "alert" && <button type="button" disabled={busy} onClick={() => dispatch("dismiss")}>Cancelar</button>}<button className="lab-primary" disabled={busy}>Aceptar</button></div></form>
          : !frame.image ? frame.stalled && <div className="lab-welcome"><p>La página no responde. Puede estar en un bucle o cargando algo muy pesado.</p><button disabled={busy} onClick={() => dispatch("reload")}>Recargar</button></div>
          : <div className="lab-viewport" data-mobile={frame.mobile} data-control={manual} data-inspect={inspect} style={{ "--lab-ratio": frame.width / frame.height } as React.CSSProperties}>
            <img alt={`Página de prueba de ${owner}`} draggable={false} tabIndex={manual || inspect ? 0 : -1}
              src={"data:image/jpeg;base64,"+frame.image} onWheel={scroll} onKeyDown={keyDown} onPaste={paste} onMouseDown={press}
              onMouseMove={e => { if (manual && !inspect && !e.buttons) moveTo(point(e, e.currentTarget, frame)); }}
              onContextMenu={e => { if (!manual || inspect) return; e.preventDefault(); send({ action: "context", ...point(e, e.currentTarget, frame) }); }}
              onClick={e => { if (inspect) void act("inspect", point(e, e.currentTarget, frame)); }} />
            {!manual && frame.cursor && <div className="lab-pointer" style={{ left: frame.cursor[0] / frame.width * 100 + "%", top: frame.cursor[1] / frame.height * 100 + "%" }}>
              <SymbolIcon icon="pointer" /><b>{owner}</b></div>}
          </div>}
          {!preview && running && !dialog && (manual || inspect) && <div className="lab-float">
            {inspect ? "Toca un elemento para ver su selector" : "Tienes el control · Ctrl+V pega · Esc libera el teclado"}
            <button onClick={() => inspect ? setInspect(false) : void act("manual",{value:false})}>{inspect ? "Cancelar" : "Devolver control"}</button></div>}
        </div>
        {running && <>
          <div className="lab-dock">
            {sections.map(s => <button key={s} aria-pressed={section === s && !fold} onClick={() => {setSection(s);setFold(false);}}>
              {s}{s === "Pruebas" && checks.length > 0 && <small>{checks.filter(c => c.ok).length}/{checks.length}</small>}
              {s === "Consola" && frame.console.some(c => ["error","warning","warn"].includes(c.type)) && <i/>}</button>)}
            {section === "Pruebas" && latest && <button className="lab-cta" title="Repetir la última comprobación" disabled={busy} onClick={() => void act("repeat",{id:latest.id})}><RefreshIcon size={13}/><span>Repetir</span></button>}
            {section === "Calidad" && <button className="lab-cta" title="Contraste, etiquetas y desbordes, también en móvil" disabled={busy || !!dialog} onClick={() => void act("audit", { mobile: true })}><RefreshIcon size={13}/><span>{review ? "Repetir" : "Revisar"}</span></button>}
            {section === "Capturas" && frame.shots.length > 1 && <button className="lab-cta" onClick={() => void show(frame.shots.slice(-2))}><SymbolIcon icon="compare"/><span>Comparar</span></button>}
            <button title={fold ? "Desplegar herramientas" : "Contraer herramientas"} onClick={() => setFold(!fold)}>{fold ? "⌃" : "⌄"}</button>
          </div>
          {!fold && <div className="lab-list">
            {section === "Pruebas" && [...frame.steps].reverse().map(s => <div key={s.id} className="lab-row" data-error={!s.ok} title={s.error || s.label}>
              {s.ok ? s.op === "check" ? <CheckIcon size={14}/> : <ArrowRightIcon size={14}/> : <CloseIcon size={14}/>}
              <span>{s.label}</span><small>{s.ok ? s.op === "check" ? "Verificado" : "Ejecutado" : "Falló"}</small><time>{s.ms} ms</time>
              {s.op === "check" && <button title="Repetir comprobación" disabled={busy} onClick={() => void act("repeat",{id:s.id})}><RefreshIcon size={13}/></button>}</div>)}
            {section === "Consola" && [...frame.console].reverse().map((m,i) => <details key={i}><summary data-error={m.type === "error"}>{m.type} · {m.text}</summary><pre>{m.text}{m.at && `\n${m.at}`}</pre></details>)}
            {section === "Red" && [...frame.network].reverse().map((r,i) => {
              const row = <div className="lab-row" data-error={!!r.error || (r.status ?? 0) >= 400} title={r.error ?? r.url}>
                <strong>{r.error ?? r.status ?? (r.canceled ? "cancelada" : "…")}</strong><small>{r.method}</small><span>{r.url}</span><small>{r.bytes != null ? Math.round(r.bytes/1024) + " kB" : ""}</small><time>{r.ms != null ? r.ms+" ms" : "…"}</time></div>;
              return r.body ? <details key={i}><summary className="lab-plain">{row}</summary><pre>{r.body}</pre></details> : <div key={i}>{row}</div>;
            })}
            {section === "Capturas" && <div className="lab-shots"><button disabled={busy} onClick={() => void act("screenshot", { fullPage: true })}><SymbolIcon icon="camera" /> Página completa</button>{frame.shots.map((id,i) => <div key={id}>
              <button onClick={() => void show([id])}><SymbolIcon icon="camera" /> Captura #{id}</button>
              {!!i && <button onClick={() => void show([frame.shots[i-1],id])}>Comparar con #{frame.shots[i-1]}</button>}</div>)}</div>}
            {section === "Capturas" && !frame.shots.length && <p>Usa la cámara para guardar hasta cinco capturas por sesión.</p>}
            {section === "Calidad" && (review ? review.map((line, i) => <p key={i} className="lab-review" data-kind={line[0] === "✗" ? "bad" : line[0] === "✓" ? "good" : undefined}>{line}</p>)
              : <p>Mide el contraste, busca campos y botones sin nombre, imágenes rotas y contenido que se sale en escritorio y en móvil.</p>)}
            {section === "Consola" && !frame.console.length && <p>Sin mensajes en la consola.</p>}
            {section === "Red" && !frame.network.length && <p>Sin solicitudes registradas.</p>}
          </div>}
        </>}
      </>}
    {error && <div className="lab-notice" role="alert"><span>{error}</span><button aria-label="Descartar aviso" onClick={() => setError("")}><CloseIcon/></button></div>}
  </>;
}
