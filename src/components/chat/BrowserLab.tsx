import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { KeyboardEvent, MouseEvent, WheelEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { browserBridgeConfigure, browserBridgeStatus, formatError, type BrowserBridgeStatus } from "../../api";
import { projectChatsStore } from "../../projectRequests";
import type { AgentProvider } from "../../types";
import AgentIcon from "../AgentIcon";
import Select from "../Select";
import { ArrowRightIcon, CheckIcon, CloseIcon, GlobeIcon, MaximizeIcon, MinimizeIcon, PlusIcon, RefreshIcon, ShieldIcon, StopIcon } from "../Icons";
import "./BrowserLab.css";

type Props = { session: string; provider: AgentProvider; projectId?: string | null; visible: boolean };
type Args = Record<string, unknown>;
type Tab = { id: string; url: string; title: string };
type Step = { id: number; op: string; label: string; ms: number; ok: boolean; error?: string };
type Frame = { running: false } | {
  running: true; stamp: string; image: string | null; tabs: Tab[]; target: string; manual: boolean; mobile: boolean;
  cursor: [number, number] | null; dialog: string | null; steps: Step[]; shots: number[];
  console: { type: string; text: string }[];
  network: { method: string; url: string; status?: number; error?: string; ms?: number; bytes?: number }[];
};
const sections = ["Pruebas", "Consola", "Red", "Capturas"] as const;
type Section = typeof sections[number];
const names: Record<AgentProvider, string> = { antigravity: "Antigravity", claude: "Claude Code", codex: "Codex", trex: "Trex CLI" };
const keys = ["Enter", "Backspace", "Delete", "Tab", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"];
const request = <T,>(session: string, op: string, args: Args = {}) => invoke<T>("browser_lab", { session, op, args });
function point(event: MouseEvent<HTMLImageElement>, mobile: boolean) {
  const r = event.currentTarget.getBoundingClientRect();
  return { x: (event.clientX - r.left) * (mobile ? 390 : 1280), y: (event.clientY - r.top) * (mobile ? 844 : 800) };
}
function SymbolIcon({ icon }: { icon: "camera" | "desktop" | "mobile" | "compare" | "pointer" | "inspect" }) {
  const paths = { camera: "M3 7h4l2-3h6l2 3h4v13H3z M16 13a4 4 0 1 1-8 0 4 4 0 1 1 8 0",
    desktop: "M3 4h18v13H3z M12 17v3 M8 20h8", mobile: "M6 2h12v20H6z M11 19h2",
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
  const [previews, setPreviews] = useState<{id: number; data: string}[]>([]);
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
        const result = await request<{ selector?: string }>(session, op, args);
        if (op === "open" || op === "switch" || op === "close") { setDraft(null); setConfirm(false); }
        if (op === "close") setFrame({ running: false });
        if (op === "screenshot") { setSection("Capturas"); setFold(false); }
        if (op === "inspect") { setInspect(false); setSelection(result.selector ?? ""); }
      }
    } catch (e) { setError(formatError(e)); }
    finally { pending.current = false; setBusy(false); refresh(); }
  }
  const dispatch = (action: string, args: Args = {}) => void act("act", { action, ...args });
  async function show(ids: number[]) {
    setError("");
    try { setPreviews(await Promise.all(ids.map(async id => ({ id, data: await request<string>(session, "saved", { id }) })))); }
    catch (e) { setError(formatError(e)); }
  }
  const input = useRef(Promise.resolve());
  function send(args: Args) {
    input.current = input.current.then(() => request(session, "act", { ...args, manualInput: true, target: active?.id }))
      .then(() => undefined, e => setError(formatError(e)));
  }
  function keyDown(event: KeyboardEvent<HTMLImageElement>) {
    if (!manual || event.metaKey || event.ctrlKey || event.altKey || event.nativeEvent.isComposing) return;
    if (event.key === "Escape") { event.stopPropagation(); event.currentTarget.blur(); return; }
    if (keys.includes(event.key)) send({ action: "key", key: event.key === "Tab" && event.shiftKey ? "Shift+Tab" : event.key });
    else if ([...event.key].length === 1) send({ action: "type", text: event.key });
    else return;
    event.preventDefault(); event.stopPropagation();
  }
  const wheel = useRef(0);
  function scroll(event: WheelEvent<HTMLImageElement>) {
    if (!manual || !running || performance.now() < wheel.current) return;
    wheel.current = performance.now() + 40;
    send({ action: "scroll", ...point(event, frame.mobile), dy: event.deltaY, dx: event.deltaX });
  }
  const checks = running ? frame.steps.filter(s => s.op === "check") : [];
  const latest = checks[checks.length - 1];
  const preview = previews.length > 0;
  const actionLabel = manual ? "Devolver el control al agente" : "Pausar al agente y tomar el control";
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
            {([false,true] as const).map(m => <button type="button" key={String(m)} title={m ? "Móvil · 390 × 844" : "Escritorio · 1280 × 800"} aria-pressed={frame.mobile === m} disabled={busy || preview} onClick={() => void act("device",{mobile:m})}><SymbolIcon icon={m ? "mobile" : "desktop"}/></button>)}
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
            <header><SymbolIcon icon="compare" />{previews.length === 2 ? "Comparación visual" : "Captura de prueba"}<button onClick={() => setPreviews([])}>Volver <CloseIcon/></button></header>
            <div>{previews.map((p,i) => <figure key={p.id}><figcaption>{previews.length > 1 ? i ? "Después" : "Antes" : "Captura"} · #{p.id}
              <a href={"data:image/png;base64,"+p.data} download={`trex-${p.id}.png`}>Guardar PNG</a></figcaption>
              <img alt={`Captura ${p.id}`} src={"data:image/png;base64,"+p.data}/></figure>)}</div>
          </div> : !running ? <div className="lab-welcome"><GlobeIcon size={32}/><h3>{busy ? "Abriendo Chromium…" : "Listo para probar"}</h3>
            <p>Escribe una dirección arriba o pide a {owner} que pruebe tu proyecto. Si acabas de activarlo, abre un chat nuevo para conectar las herramientas.</p>

            <small>Perfil temporal · Se cierra tras 15 minutos sin uso</small></div>
          : frame.dialog != null ? <div className="lab-welcome"><p>{frame.dialog}</p>
            <button onClick={() => dispatch("dismiss")}>Cancelar</button><button className="lab-primary" onClick={() => dispatch("accept")}>Aceptar</button></div>
          : frame.image && <div className="lab-viewport" data-mobile={frame.mobile} data-control={manual} data-inspect={inspect}>
            <img alt={`Página de prueba de ${owner}`} draggable={false} tabIndex={manual || inspect ? 0 : -1}
              src={"data:image/jpeg;base64,"+frame.image} onWheel={scroll} onKeyDown={keyDown}
              onClick={e => {
                const xy = point(e, frame.mobile);
                if (inspect) void act("inspect", xy);
                else if (manual) { e.currentTarget.focus(); send({action:"click", ...xy}); }
              }} />
            {!manual && frame.cursor && <div className="lab-pointer" style={{ left: frame.cursor[0] / (frame.mobile ? 3.9 : 12.8) + "%", top: frame.cursor[1] / (frame.mobile ? 8.44 : 8) + "%" }}>
              <SymbolIcon icon="pointer" /><b>{owner}</b></div>}
          </div>}
          {!preview && running && frame.dialog == null && (manual || inspect) && <div className="lab-float">
            {inspect ? "Toca un elemento para ver su selector" : "Tienes el control · Esc libera el teclado"}
            <button onClick={() => inspect ? setInspect(false) : void act("manual",{value:false})}>{inspect ? "Cancelar" : "Devolver control"}</button></div>}
        </div>
        {running && <>
          <div className="lab-dock">
            {sections.map(s => <button key={s} aria-pressed={section === s && !fold} onClick={() => {setSection(s);setFold(false);}}>
              {s}{s === "Pruebas" && checks.length > 0 && <small>{checks.filter(c => c.ok).length}/{checks.length}</small>}
              {s === "Consola" && frame.console.some(c => ["error","warning","warn"].includes(c.type)) && <i/>}</button>)}
            {section === "Pruebas" && latest && <button className="lab-cta" title="Repetir la última comprobación" disabled={busy} onClick={() => void act("repeat",{id:latest.id})}><RefreshIcon size={13}/><span>Repetir</span></button>}
            {section === "Capturas" && frame.shots.length > 1 && <button className="lab-cta" onClick={() => void show(frame.shots.slice(-2))}><SymbolIcon icon="compare"/><span>Comparar</span></button>}
            <button title={fold ? "Desplegar herramientas" : "Contraer herramientas"} onClick={() => setFold(!fold)}>{fold ? "⌃" : "⌄"}</button>
          </div>
          {!fold && <div className="lab-list">
            {section === "Pruebas" && [...frame.steps].reverse().map(s => <div key={s.id} className="lab-row" data-error={!s.ok} title={s.error || s.label}>
              {s.ok ? s.op === "check" ? <CheckIcon size={14}/> : <ArrowRightIcon size={14}/> : <CloseIcon size={14}/>}
              <span>{s.label}</span><small>{s.ok ? s.op === "check" ? "Verificado" : "Ejecutado" : "Falló"}</small><time>{s.ms} ms</time>
              {s.op === "check" && <button title="Repetir comprobación" disabled={busy} onClick={() => void act("repeat",{id:s.id})}><RefreshIcon size={13}/></button>}</div>)}
            {section === "Consola" && [...frame.console].reverse().map((m,i) => <details key={i}><summary data-error={m.type === "error"}>{m.type} · {m.text}</summary><pre>{m.text}</pre></details>)}
            {section === "Red" && [...frame.network].reverse().map((r,i) => <div key={i} className="lab-row" data-error={!!r.error || (r.status ?? 0) >= 400} title={r.error ?? r.url}>
              <strong>{r.error ?? r.status ?? "…"}</strong><small>{r.method}</small><span>{r.url}</span><small>{r.bytes != null ? Math.round(r.bytes/1024) + " kB" : ""}</small><time>{r.ms != null ? r.ms+" ms" : "…"}</time></div>)}
            {section === "Capturas" && <div className="lab-shots"><button disabled={busy} onClick={() => void act("screenshot", { fullPage: true })}><SymbolIcon icon="camera" /> Página completa</button>{frame.shots.map((id,i) => <div key={id}>
              <button onClick={() => void show([id])}><SymbolIcon icon="camera" /> Captura #{id}</button>
              {!!i && <button onClick={() => void show([frame.shots[i-1],id])}>Comparar con #{frame.shots[i-1]}</button>}</div>)}</div>}
            {section === "Capturas" && !frame.shots.length && <p>Usa la cámara para guardar hasta cinco capturas por sesión.</p>}
            {section === "Consola" && !frame.console.length && <p>Sin mensajes en la consola.</p>}
            {section === "Red" && !frame.network.length && <p>Sin solicitudes registradas.</p>}
          </div>}
        </>}
      </>}
    {error && <div className="lab-notice" role="alert"><span>{error}</span><button aria-label="Descartar aviso" onClick={() => setError("")}><CloseIcon/></button></div>}
  </>;
}
