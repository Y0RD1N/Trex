import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { RefreshIcon } from "../Icons";
import { formatError } from "../../api";
import { HISTORY_LIMIT, HISTORY_PAGE, HISTORY_ROW_HEIGHT, layoutGitHistory, type GitHistory as History } from "../../gitHistory";

const shortDate = new Intl.DateTimeFormat("es", { day: "numeric", month: "short" });
const fullDate = new Intl.DateTimeFormat("es", { dateStyle: "medium", timeStyle: "short" });
const colors = [
  "var(--text-dim)", "light-dark(#14765e, #68d6b4)",
  "light-dark(#793b9e, #e5a8ff)", "light-dark(#845708, #fac779)",
  "light-dark(#a23352, #f898a6)", "light-dark(#146980, #83d5ee)",
];
const color = (lane: number) => colors[lane % colors.length];
const dateLabel = (value: string, formatter: Intl.DateTimeFormat) => {
  const date = new Date(value);
  return Number.isNaN(date.valueOf()) ? "Fecha desconocida" : formatter.format(date);
};

export default function GitHistory({ cwd, active, revision, id }: {
  cwd: string; active: boolean; revision: string; id: string;
}) {
  const [history, setHistory] = useState<History | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [request, setRequest] = useState({ limit: HISTORY_PAGE });
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const list = useRef<HTMLDivElement>(null);
  const pendingParent = useRef<string | null>(null);
  const commits = useMemo(() => history?.commits ?? [], [history]);
  const { nodes, laneCount, positions } = useMemo(() => layoutGitHistory(commits), [commits]);
  const current = commits[positions.get(selected ?? "") ?? 0];
  const pitch = Math.min(18, 72 / Math.max(1, laneCount - 1));
  const width = Math.max(34, 24 + (laneCount - 1) * pitch);
  const detail = useRef<HTMLDivElement>(null);
  const [extra, setExtra] = useState(0);
  const selectedIndex = positions.get(current?.sha ?? "") ?? 0;
  // Las referencias y los padres pueden ocupar varias líneas al cambiar el ancho.
  useLayoutEffect(() => {
    const element = detail.current?.parentElement;
    if (!active || !element) return;
    const measure = () => setExtra(element.offsetHeight - HISTORY_ROW_HEIGHT);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [active, current?.sha]);
  const height = commits.length * HISTORY_ROW_HEIGHT + extra;
  const x = (lane: number) => 12 + lane * pitch;
  const y = (index: number) => Math.min(height, (index + 0.5) * HISTORY_ROW_HEIGHT + (index > selectedIndex ? extra : 0));

  const select = (index: number, focus = false) => {
    const commit = commits[index];
    if (!commit) return;
    setSelected(commit.sha);
    setNotice("");
    if (focus) {
      const row = list.current?.querySelector<HTMLButtonElement>(`[data-commit="${commit.sha}"]`);
      row?.focus({ preventScroll: true });
      row?.scrollIntoView({ block: "nearest" });
    }
  };

  useEffect(() => {
    if (!active) return;
    let disposed = false;
    setLoading(true);
    setError("");
    void invoke<History>("git_project_history", { cwd, limit: request.limit })
      .then(value => { if (!disposed) setHistory(value); })
      .catch(cause => { if (!disposed) setError(formatError(cause)); })
      .finally(() => { if (!disposed) setLoading(false); });
    return () => { disposed = true; };
  }, [active, cwd, request, revision]);

  useEffect(() => {
    const sha = pendingParent.current;
    if (!active || !sha || loading || error) return;
    pendingParent.current = null;
    const row = list.current?.querySelector<HTMLButtonElement>(`[data-commit="${sha}"]`);
    if (row) {
      setSelected(sha);
      row.focus({ preventScroll: true });
      row.scrollIntoView({ block: "nearest" });
    } else {
      setNotice("El padre está fuera del historial disponible.");
    }
  }, [active, history, loading, error]);

  const goToParent = (sha: string) => {
    const index = positions.get(sha);
    if (index !== undefined) {
      pendingParent.current = null;
      select(index, true);
    } else if (history?.hasMore && commits.length < HISTORY_LIMIT) {
      pendingParent.current = sha;
      setNotice("");
      setRequest({ limit: HISTORY_LIMIT });
    } else {
      setNotice("El padre está fuera del historial disponible.");
    }
  };
  return <section id={id} hidden={!active} className="git-history" aria-labelledby={`${id}-title`}>
    <header className="git-history-heading">
      <h3 id={`${id}-title`}>Historial</h3>
      <button type="button" className="icon-btn" aria-label="Actualizar historial" title="Actualizar historial" disabled={loading}
        onClick={() => setRequest({ ...request })}><RefreshIcon size={15} /></button>
    </header>
    {error && <div className="git-error git-banner" role="alert">{error}<button type="button" onClick={() => setRequest({ ...request })}>Reintentar</button></div>}
    <div className="git-history-scroll">
      {!history && !error && <p className="git-empty" role="status">Cargando historial…</p>}
      {history && !commits.length && !loading && !error && <p className="git-empty">El repositorio aún no tiene commits.</p>}
      {current && <div className="git-history-list" role="group" aria-label="Commits en orden topológico" ref={list}
        onKeyDown={event => {
          const target = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-commit]");
          const index = positions.get(target?.dataset.commit ?? "");
          if (index === undefined) return;
          const last = commits.length - 1;
          const next = { ArrowDown: Math.min(last, index + 1), ArrowUp: Math.max(0, index - 1), Home: 0, End: last }[event.key];
          if (next === undefined) return;
          event.preventDefault();
          select(next, true);
        }} style={{ paddingInlineStart: width }}>
        <svg className="git-history-graph" width={width} height={height} aria-hidden="true">
          {nodes.flatMap(node => node.edges.map(edge => {
            const start = x(edge.startLane), end = x(edge.endLane);
            const from = y(edge.from), to = y(edge.to), bend = Math.min(25, (to - from) / 2);
            const d = start === end ? `M${start} ${from} V${to}` : start < end
              ? `M${start} ${from} C${start} ${from + bend} ${end} ${from + bend} ${end} ${from + 2 * bend} V${to}`
              : `M${start} ${from} V${to - 2 * bend} C${start} ${to - bend} ${end} ${to - bend} ${end} ${to}`;
            return <path key={`${edge.from}-${edge.sha}`} d={d} fill="none" stroke={color(Math.max(edge.startLane, edge.endLane))}
              strokeWidth="1.4" strokeDasharray={edge.to === commits.length ? "3 3" : undefined} />;
          }))}
          {nodes.map((node, index) => {
            const merge = commits[index].parents.length > 1;
            return <g key={commits[index].sha}>
              <circle cx={x(node.lane)} cy={y(index)} r={merge ? 5 : 4} fill={index === selectedIndex ? "var(--accent)" : "var(--bg-surface)"} stroke={index === selectedIndex ? "var(--accent-strong)" : color(node.lane)} strokeWidth="1.5" />
              {merge && <circle cx={x(node.lane)} cy={y(index)} r="1.5" fill={color(node.lane)} />}
            </g>;
          })}
        </svg>
        {commits.map((commit, index) => <div key={commit.sha}>
          <button type="button" className="git-history-row" data-commit={commit.sha} title={commit.subject}
            style={{ minHeight: HISTORY_ROW_HEIGHT, height: index === selectedIndex ? undefined : HISTORY_ROW_HEIGHT }}
            tabIndex={index === selectedIndex ? 0 : -1} aria-pressed={index === selectedIndex}
            onClick={() => select(index)}>
            <strong>{commit.subject || "Sin asunto"}</strong>
            <span className="git-history-meta">{dateLabel(commit.date, shortDate)}</span>
          </button>
          {index === selectedIndex && <div ref={detail} className="git-history-detail" aria-label="Commit seleccionado">
            <div aria-live="polite">
              <p><code title={current.sha}>{current.sha.slice(0, 7)}</code> · {current.author} · {dateLabel(current.date, fullDate)}</p>
              {!!current.refs.length && <div className="git-history-detail-refs" aria-label="Referencias del commit">
                {current.refs.map(ref => <span key={`${ref.kind}-${ref.name}`} className={`git-history-ref ${ref.kind}`} title={ref.name}>{ref.name}</span>)}
              </div>}
            </div>
            <p className="git-history-parents">
              {current.parents.length > 1 ? "Padres del merge" : current.parents.length ? "Padre" : "Sin padres en este historial"}
              {current.parents.map(sha => {
                const parent = commits[positions.get(sha) ?? -1];
                return <button type="button" key={sha} disabled={loading && !parent} onClick={() => goToParent(sha)}
                  aria-label={`Ir al padre ${sha.slice(0, 7)}${parent?.subject ? `: ${parent.subject}` : ""}`}>{sha.slice(0, 7)}</button>;
              })}
            </p>
            {notice && <p role="status">{notice}</p>}
          </div>}
        </div>)}
      </div>}
      {history?.hasMore && <div className="git-history-more">{commits.length >= HISTORY_LIMIT
        ? <span>Se muestran hasta {HISTORY_LIMIT} commits.</span>
        : <button type="button" className="btn btn-small" disabled={loading}
          onClick={() => setRequest({ limit: Math.min(commits.length + HISTORY_PAGE, HISTORY_LIMIT) })}>Cargar más commits</button>}</div>}
    </div>
    {history && loading && <p className="git-history-progress" role="status">Actualizando historial…</p>}

  </section>;
}
