import { formatClock, formatClockRange } from "../../timeFormat";
import { useTimeFormat } from "../../hooks/useTimeFormat";
import { useEffect, useId, useState } from "react";
import { formatDuration } from "../../chatState";
import { TASK_STATES, type ChatTask } from "../../chatTasks";
import { CheckIcon, ChevronIcon, ExternalIcon, HistoryIcon, ExclamationIcon, ListIcon } from "../Icons";
import "./TaskPanel.css";

export default function TaskPanel({ tasks, author, paused, onReveal, panelId }: {
  tasks: ChatTask[]; author: string; paused?: boolean; onReveal: (task: ChatTask) => void; panelId?: string;
}) {
  const id = useId();
  const [selectedId, setSelected] = useState<string | null>(null);
  const done = tasks.filter(task => task.status === "completed").length;
  // Live clock only while something is running (and the flow is not paused).
  const running = !paused && tasks.some(task => task.status === "in_progress" && task.startedAt !== undefined);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [running]);
  const elapsed = (task: ChatTask): number | null => task.startedAt === undefined ? null
    : task.completedAt !== undefined ? task.completedAt - task.startedAt
    : task.status === "in_progress" ? Math.max(0, now - task.startedAt) : null;
  const starts = tasks.flatMap(task => task.startedAt ?? []), ends = tasks.flatMap(task => task.completedAt ?? []);
  const allDone = tasks.length > 0 && done === tasks.length;
  const totalMs = starts.length ? (allDone && ends.length ? Math.max(...ends) : running ? now : Math.max(...ends, ...starts)) - Math.min(...starts) : null;
  const timeFormat = useTimeFormat();
  const clock = (ms: number) => formatClock(ms, timeFormat);
  return <aside id={panelId} className="chat-task-panel" aria-labelledby={id}>
    <h2 className="sr-only" id={id}>Tareas</h2>
    {tasks.length > 0 ? <>
      <div className="chat-task-progress">
        <div className="chat-task-count"><strong>{done} / {tasks.length}<span className="sr-only"> completadas</span></strong><span title={author}>{author}</span></div>
        <div className="chat-task-track" aria-hidden="true">{tasks.map(task => <span key={task.id} data-status={task.status} />)}</div>
      </div>
      <ol className="chat-task-list">{tasks.map(task => {
        const expanded = selectedId === task.id;
        const duration = elapsed(task);
        const status = paused && task.status === "in_progress" ? "En pausa" : TASK_STATES[task.status];
        return <li key={task.id} data-status={task.status}>
          <button type="button" aria-expanded={expanded} aria-current={task.status === "in_progress" ? "step" : undefined}
            onClick={() => setSelected(expanded ? null : task.id)}>
            <span className="chat-task-mark" aria-hidden="true">{task.status === "in_progress" ? paused ? "Ⅱ" : <span className="activity-mark" />
              : task.status === "completed" ? <CheckIcon size={11} /> : ["failed", "uncertain"].includes(task.status) ? <ExclamationIcon size={12} /> : null}</span>
            <span className="chat-task-copy">{task.title}<span className="sr-only"> · {status}</span></span>
            {duration !== null && <span className="chat-task-duration">{formatDuration(duration)}</span>}
            <ChevronIcon size={12} />
          </button>
          {expanded && <section className="chat-task-detail">
            {(task.owner !== author || task.status === "failed" || task.status === "uncertain") &&
              <small>{status}{task.owner && task.owner !== author && ` · ${task.owner}`}</small>}
            {task.report && <p>{task.report}</p>}
            <div className="chat-task-timing">
              {task.startedAt !== undefined && <span className="chat-task-when">
                {task.approximate && "≈ "}{task.completedAt !== undefined
                  ? formatClockRange(task.startedAt, task.completedAt, timeFormat)
                  : `Desde ${clock(task.startedAt)}`}</span>}
              <button type="button" onClick={() => onReveal(task)}>Ver en chat <ExternalIcon size={12} /></button>
            </div>
          </section>}
        </li>;
      })}</ol>
    </> : <div className="chat-task-empty"><ListIcon size={21} /><p>Aún no hay tareas en este chat.</p></div>}
    {(paused || totalMs !== null) && <footer>
      <HistoryIcon size={14} />{paused ? "Flujo en pausa" : allDone ? "Tiempo total" : "Tiempo transcurrido"}
      {totalMs !== null && <span className="chat-task-total">{formatDuration(totalMs)}</span>}
    </footer>}
  </aside>;
}
