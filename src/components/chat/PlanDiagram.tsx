import { useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { mermaidPlan, parseVisualPlan, planDestinations, planMentions, type VisualPlan, type PlanStep } from "../../planDiagram";
import { planMap } from "../../planMap";
import { ArrowRightIcon, ChevronIcon, CloseIcon, LinesIcon } from "../Icons";
import PlanArt from "./PlanArt";
import "./PlanDiagram.css";

type View = "map" | "list" | "paper";
const preference = "trex:plan-view";
function preferredView(): View {
  try {
    const view = localStorage.getItem(preference);
    return view === "list" || view === "paper" ? view : "map";
  } catch { return "map"; }
}
const number = (i: number) => String(i + 1).padStart(2, "0");

function Mark({ kind }: { kind: "map" | "paper" | "focus" | "expand" }) {
  return <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {kind === "map" ? <>
      <rect x="2" y="9" width="6" height="6" rx="1.4" /><rect x="16" y="3" width="6" height="6" rx="1.4" />
      <rect x="16" y="15" width="6" height="6" rx="1.4" /><path d="M8 12h2q2 0 2-2V8q0-2 2-2h2m-6 6q2 0 2 2v2q0 2 2 2h2" />
    </> : kind === "paper" ? <path d="M5 20h14q2 0 2-2V7h-4M5 20q-2 0-2-2V4h14v14q0 2 2 2M7 8h6M7 12h6m-6 4h2m3 0h1" />
      : kind === "focus" ? <>
        <path d="M3 9V6q0-3 3-3h3m6 0h3q3 0 3 3v3M3 15v3q0 3 3 3h3m6 0h3q3 0 3-3v-3" />
        <circle cx="12" cy="12" r="4" />
      </> : <path d="M3 9V4q0-1 1-1h5m6 0h5q1 0 1 1v5m0 6v5q0 1-1 1h-5M9 21H4q-1 0-1-1v-5" />}
  </svg>;
}

type Selection = { plan: VisualPlan; active: number; select: (index: number) => void };

function Stage({ step, index, active, select, style, paper, entry, compact, dim }: Omit<Selection, "plan"> & {
  step: PlanStep; index: number; style?: CSSProperties; paper?: boolean; entry?: boolean; compact?: boolean; dim?: boolean;
}) {
  return <button type="button" className="pd-step" data-step={index} data-tone={step.color} style={style}
    data-entry={entry || undefined} data-compact={compact || undefined} data-state={dim ? "dim" : undefined} title={step.label}
    aria-label={`Etapa ${index + 1}. ${step.label}`} aria-pressed={index === active} onClick={() => select(index)}>
    <span className="pd-number">{number(index)}</span>
    <PlanArt icon={step.icon} entry={entry} />
    <span className="pd-label">{step.label}</span>
    {paper && (step.caption || step.detail) && <span className="pd-caption">{step.caption || step.detail}</span>}
  </button>;
}

function Newspaper({ plan, ...selection }: Selection) {
  return <div className="pd-paper">
    <div className="pd-mast"><span>El proceso</span><b>{plan.headline}</b><span>{plan.steps.length} etapas</span></div>
    <div className="pd-columns" style={{ "--pd-count": Math.min(5, plan.steps.length) } as CSSProperties}>
      {plan.steps.map((step, i) => <Stage key={i} step={step} index={i} paper {...selection} />)}
    </div>
  </div>;
}

function Destinations({ plan, index, select }: { plan: VisualPlan; index: number; select: Selection["select"] }) {
  return <div className="pd-targets">
    {planDestinations(plan, index).map(({ to, label, bidirectional }, i) => <button type="button" key={i}
      onClick={() => select(to)} data-tone={plan.steps[to].color}>
      {label && <span>{label}</span>}
      {bidirectional ? <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" role="img" aria-label="Ida y vuelta">
        <path d="M1.5 8h13M5 4.5 1.5 8 5 11.5M11 4.5 14.5 8 11 11.5" />
      </svg> : <ArrowRightIcon size={14} />}{number(to)} · {plan.steps[to].label}
    </button>)}
  </div>;
}

function MapView({ plan, active, select, focused }: Selection & { focused: boolean }) {
  const canvas = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const element = canvas.current!;
    const measure = () => setWidth(element.clientWidth);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const layout = useMemo(() => planMap(plan, width), [plan, width]);
  useLayoutEffect(() => {
    // Al avanzar por un plan largo, desplazar solo el mapa, nunca el chat.
    const el = canvas.current!;
    const box = layout.boxes[active];
    if (box.x - box.width / 2 < el.scrollLeft || box.x + box.width / 2 > el.scrollLeft + el.clientWidth) {
      el.scrollLeft = box.x - el.clientWidth / 2;
    }
  }, [active, layout]);
  const related = new Set([active]);
  const routes = layout.routes.map((route, i) => {
    const { from, to } = plan.links[i];
    const direct = from === active || to === active;
    if (direct) related.add(from).add(to);
    return { ...route, direct, i };
  });
  const returns = routes.some(r => r.back);
  const state = (direct: boolean) => direct ? "direct" : focused ? "dim" : undefined;
  return <div className="pd-map">
    <div className="pd-viewport" ref={canvas}>
      <div className="pd-chart" style={{ height: layout.height, width: layout.width }}>
        <svg className="pd-lines" width="100%" height="100%" fill="none" stroke="currentColor"
          strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          {routes.map(({ path, arrow, back, direct, i }) => <g key={i} data-state={state(direct)} data-tone={back ? "gold" : "mint"}>
            <path d={path} strokeDasharray={back ? "5 6" : undefined} /><path fill="currentColor" strokeWidth=".7" d={arrow} />
          </g>)}
        </svg>
        {routes.map(({ tag, back, direct, i }) => tag && <span key={i} className="pd-link" aria-hidden="true"
          data-state={state(direct)} data-tone={back ? "gold" : "mint"}
          style={{ left: tag.x, top: tag.y, maxWidth: tag.width }}>{tag.label}</span>)}
        {plan.steps.map((step, i) => {
          const { x, y, width, height, entry, compact } = layout.boxes[i];
          return <Stage key={i} step={step} index={i} active={active} select={select} entry={entry} compact={compact}
            dim={focused && !related.has(i)} style={{ left: x, top: y, width, height }} />;
        })}
      </div>
    </div>
    {returns && <div className="pd-key">
      <span><svg viewBox="0 0 30 16" aria-hidden="true"><path d="M1 8h27m-6-5 6 5-6 5" /></svg>Ida</span>
      <span><svg viewBox="0 0 30 16" aria-hidden="true"><path d="M2 8h27" strokeDasharray="4 4" /><path d="m8 3-6 5 6 5" /></svg>Retorno</span>
    </div>}
  </div>;
}

function Directory({ plan, ...selection }: Selection) {
  return <div className="pd-map pd-directory">
    {plan.steps.map((step, i) => <div key={i} className="pd-route">
      <Stage step={step} index={i} {...selection} />
      <Destinations plan={plan} index={i} select={selection.select} />
    </div>)}
  </div>;
}

function PlanPanel({ plan, view, change, active, select, focused, setFocused, onExpand, expanded }: Selection & {
  focused: boolean; setFocused: (value: boolean) => void;
  view: View; change: (view: View) => void; onExpand: () => void; expanded: boolean;
}) {
  const step = plan.steps[active];
  const outgoing = planDestinations(plan, active);
  const detail = step.detail || step.caption;
  const parts = useMemo(() => planMentions(plan, active, detail), [plan, active, detail]);
  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const current = (event.target as HTMLElement).closest<HTMLElement>(".pd-step")?.dataset.step;
    if (current === undefined || event.altKey || event.metaKey || event.ctrlKey) return;
    const last = plan.steps.length - 1;
    const next = ({ ArrowRight: Math.min(last, +current + 1), ArrowDown: Math.min(last, +current + 1),
      ArrowLeft: Math.max(0, +current - 1), ArrowUp: Math.max(0, +current - 1), Home: 0, End: last } as Record<string, number>)[event.key];
    if (typeof next !== "number") return;
    event.preventDefault();
    event.stopPropagation();
    select(next);
    event.currentTarget.querySelector<HTMLButtonElement>(`[data-step="${next}"]`)?.focus();
  };
  const showLinks = outgoing.some(e => e.bidirectional || e.label || !parts.some(part => part.stage === e.to));
  return <div className="pd-panel" role="group" aria-label={plan.title} onKeyDown={onKey}>
    <div className="pd-header">
      <span className="pd-title"><Mark kind="map" />{plan.title}</span>
      <div className="pd-switch" role="group" aria-label="Vista del plan">
        <button type="button" aria-pressed={view === "map"} onClick={() => change("map")}><Mark kind="map" />Mapa</button>
        <button type="button" aria-pressed={view === "list"} onClick={() => change("list")}><LinesIcon size={17} />Lista</button>
        <button type="button" aria-pressed={view === "paper"} onClick={() => change("paper")}><Mark kind="paper" />Periódico</button>
      </div>
      <button type="button" className="pd-tool" aria-label={expanded ? "Cerrar vista ampliada" : "Ampliar el plan"} onClick={onExpand}>
        {expanded ? <CloseIcon /> : <Mark kind="expand" />}
      </button>
    </div>
    {view === "map" ? <MapView plan={plan} active={active} select={select} focused={focused} />
      : view === "list" ? <Directory plan={plan} active={active} select={select} />
      : <Newspaper plan={plan} active={active} select={select} />}
    <div className="pd-detail" data-tone={step.color}>
      <div className="pd-reading" aria-live="polite" aria-atomic="true">
        <div className="pd-heading"><span className="pd-number">{number(active)}</span>{step.label}
          {step.owner && <span className="pd-owner">{step.owner}</span>}
        </div>
        {detail && <div className="pd-text">{parts.map(({ text, stage }, i) => stage === undefined ? text :
          <button key={i} type="button" data-tone={plan.steps[stage].color} onClick={() => select(stage)}
            title={`Ir a ${plan.steps[stage].label}`}>{text}</button>)}</div>}
      </div>
      <div className="pd-controls">
        {view === "map" && <button type="button" className="pd-focus" aria-pressed={focused}
          aria-label="Enfocar conexiones directas" title="Destacar las entradas y salidas de esta etapa"
          onClick={() => setFocused(!focused)}><Mark kind="focus" /><span>Enfocar</span></button>}
        <button type="button" aria-label="Etapa anterior" disabled={!active} onClick={() => select(active - 1)}><ChevronIcon direction="left" /></button>
        <span>{active + 1} / {plan.steps.length}</span>
        <button type="button" aria-label="Etapa siguiente" disabled={active === plan.steps.length - 1} onClick={() => select(active + 1)}><ChevronIcon /></button>
      </div>
      {showLinks && outgoing.length > 0 && <Destinations plan={plan} index={active} select={select} />}
    </div>
  </div>;
}

function Enlarged({ title, close, children }: { title: string; close: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = ref.current!;
    window.dispatchEvent(new Event("trex:dialog-open"));
    dialog.showModal();
    dialog.querySelector<HTMLButtonElement>(".pd-tool")?.focus({ preventScroll: true });
    return () => dialog.close();
  }, []);
  return <dialog ref={ref} className="pd-dialog" role="dialog" aria-label={title}
    onKeyDown={e => { if (e.key === "Escape") e.stopPropagation(); }}
    onCancel={e => { e.preventDefault(); close(); }}
    onClick={e => { if (e.target === e.currentTarget) close(); }}>
    {children}
  </dialog>;
}

function InteractivePlan({ plan }: { plan: VisualPlan }) {
  const [view, setView] = useState(preferredView);
  const [active, select] = useState(plan.focus);
  const [focused, setFocused] = useState(false);
  const [expanded, expand] = useState(false);
  const change = (next: View) => {
    setView(next);
    try { localStorage.setItem(preference, next); } catch { /* También funciona sin almacenamiento. */ }
  };
  const props = { plan, active, select, view, change, focused, setFocused };
  return <>
    <PlanPanel {...props} expanded={false} onExpand={() => expand(true)} />
    {expanded && <Enlarged title={plan.title} close={() => expand(false)}>
      <PlanPanel {...props} expanded onExpand={() => expand(false)} />
    </Enlarged>}
  </>;
}

/** El bloque original queda disponible incluso si el plan es inválido o no se puede convertir. */
export default function PlanDiagram({ source, mermaid, children }: { source: string; mermaid: boolean; children: ReactNode }) {
  const plan = useMemo(() => mermaid ? mermaidPlan(source) : parseVisualPlan(source), [source, mermaid]);
  const [original, setOriginal] = useState(false);
  if (!plan) return <>{children}</>;
  return <div className="pd-block">
    <InteractivePlan key={source} plan={plan} />
    <details className="pd-source" onToggle={e => setOriginal(e.currentTarget.open)}>
      <summary>{mermaid ? "Ver original Mermaid" : "Ver código del plan"}</summary>
      {original && children}
    </details>
  </div>;
}
