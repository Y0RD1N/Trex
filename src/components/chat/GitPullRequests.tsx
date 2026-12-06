import { useEffect, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { formatError, githubBranchPullRequests, githubPullRequest } from "../../api";
import { parsePullRequestUrl, pullRequestKey, pullRequestState, pullRequestUrl, type BranchPullRequests,
  type PullRequestLink, type PullRequestRef, type PullRequestSnapshot } from "../../githubPullRequests";
import type { ChatPullRequests } from "../../hooks/useChatPullRequests";
import { useTimeFormat } from "../../hooks/useTimeFormat";
import { formatClock } from "../../timeFormat";
import { ExternalIcon, RefreshIcon } from "../Icons";

const REFRESH_MS = 45_000;
const requests = new Map<string, { started: number; promise: Promise<PullRequestSnapshot> }>();
function query(ref: PullRequestRef, after: number): Promise<PullRequestSnapshot> {
  const key = pullRequestKey(ref);
  const pending = requests.get(key);
  if (pending) {
    if (pending.started >= after) return pending.promise;
    return pending.promise.then(() => query(ref, after), () => query(ref, after));
  }
  const next = githubPullRequest(ref).finally(() => requests.delete(key));
  requests.set(key, { started: Date.now(), promise: next });
  return next;
}

const REVIEWS: Record<string, string> = { APPROVED: "Aprobada", REVIEW_REQUIRED: "Revisión pendiente", CHANGES_REQUESTED: "Cambios solicitados" };

function PullRequestCard({ link, error, checking }: { link: PullRequestLink; error?: string; checking: boolean }) {
  const timeFormat = useTimeFormat();
  const pr = link.snapshot;
  const state = pr ? pullRequestState(pr) : { label: checking ? "Consultando…" : "Estado sin confirmar", tone: "draft" };
  const review = pr?.reviewDecision && REVIEWS[pr.reviewDecision];
  const url = pullRequestUrl(link);
  return <li className="git-pr-card">
    <div className="git-pr-card-heading">
      <a href={url} title={`Abrir ${link.repo} #${link.number} en GitHub`} onClick={event => { event.preventDefault(); void openUrl(url).catch(() => undefined); }}>
        <span>#{link.number}</span><ExternalIcon size={12} />
      </a>
      <span className={`git-pr-state ${state.tone}`} title={state.label}>{state.label}</span>
    </div>
    <strong title={pr?.title ?? link.repo}>{pr?.title ?? link.repo}</strong>
    {pr && <small className="git-pr-branches" title={`${link.repo} · ${pr.headRefName} → ${pr.baseRefName}`}>
      {pr.headRefName} <span aria-label="a">→</span> {pr.baseRefName}
    </small>}
    <small>{link.source === "agent" ? "Creada en este chat" : "Vinculada al chat"}</small>
    {pr && <div className="git-pr-details">
      {review && <span>{review}</span>}
      {pr.state === "OPEN" && pr.mergeable === "CONFLICTING" && <span className="git-error">Conflictos</span>}
      {!!pr.checks.passing && <span className="git-pr-pass">{pr.checks.passing} {pr.checks.passing === 1 ? "check aprobado" : "checks aprobados"}</span>}
      {!!pr.checks.failing && <span className="git-error">{pr.checks.failing} {pr.checks.failing === 1 ? "check fallido" : "checks fallidos"}</span>}
      {!!pr.checks.pending && <span>{pr.checks.pending} {pr.checks.pending === 1 ? "check pendiente" : "checks pendientes"}</span>}
    </div>}
    {error && <p className="git-error" role="status">{error}{link.checkedAt ? ` Última consulta válida a las ${formatClock(link.checkedAt, timeFormat)}.` : ""}</p>}
  </li>;
}

export default function GitPullRequests({ scope, cwd, branch, remote, visible, selected, panelId, labelledBy }: {
  scope: ChatPullRequests; cwd: string; branch: string | null; remote: string | null; visible: boolean;
  selected: boolean; panelId: string; labelledBy: string;
}) {
  const [url, setUrl] = useState(""), [formOpen, setFormOpen] = useState(false), [formError, setFormError] = useState("");
  const [errors, setErrors] = useState<Record<string, string>>({}), [checking, setChecking] = useState(false);
  const [manualRefresh, setManualRefresh] = useState(0);
  const [discovery, setDiscovery] = useState<{ key: string; result: BranchPullRequests | null; error?: string } | null>(null);
  const source = useRef(scope); source.current = scope;
  const branchKey = JSON.stringify([cwd, remote, branch]);
  const linksKey = JSON.stringify(scope.links.map(pullRequestKey));
  const shownDiscovery = discovery?.key === branchKey ? discovery : null;

  useEffect(() => {
    if (!visible || !scope.enabled || linksKey === "[]") { setChecking(false); return; }
    let disposed = false, running = false;
    const refresh = async (force = false) => {
      if (disposed || running || document.visibilityState === "hidden") return;
      const targets = source.current.links.filter(link => force || link.snapshot?.state !== "MERGED");
      if (!targets.length) return;
      running = true; setChecking(true);
      const after = force ? Date.now() : 0;
      try {
        for (let i = 0; !disposed && i < targets.length; i += 4) {
          const tasks = targets.slice(i, i + 4);
          const results = await Promise.allSettled(tasks.map(link => query(link, after)));
          if (disposed) return;
          const success: PullRequestLink[] = [], failed: Record<string, string> = {};
          const checkedAt = Date.now();
          results.forEach((result, index) => {
            const link = tasks[index];
            if (result.status === "fulfilled") success.push({ ...link, snapshot: result.value, checkedAt });
            else failed[pullRequestKey(link)] = formatError(result.reason);
          });
          source.current.add(success);
          setErrors(previous => {
            const next = { ...previous, ...failed };
            for (const link of success) delete next[pullRequestKey(link)];
            return next;
          });
        }
      } finally { running = false; if (!disposed) setChecking(false); }
    };
    void refresh(true);
    const tick = () => void refresh();
    const timer = window.setInterval(tick, REFRESH_MS);
    document.addEventListener("visibilitychange", tick);
    return () => { disposed = true; window.clearInterval(timer); document.removeEventListener("visibilitychange", tick); };
  }, [scope.key, scope.enabled, scope.updated, linksKey, visible, manualRefresh]);

  useEffect(() => {
    if (!visible || !selected || !scope.enabled || !remote || !branch) return;
    let disposed = false, running = false;
    const discover = async () => {
      if (disposed || running || document.visibilityState === "hidden") return;
      running = true;
      try {
        const result = await githubBranchPullRequests(cwd, remote, branch);
        if (!disposed) setDiscovery({ key: branchKey, result });
      } catch (cause) {
        if (!disposed) setDiscovery({ key: branchKey, result: null, error: formatError(cause) });
      } finally { running = false; }
    };
    void discover();
    const timer = window.setInterval(() => void discover(), 60_000);
    return () => { disposed = true; window.clearInterval(timer); };
  }, [branch, branchKey, cwd, manualRefresh, remote, scope.enabled, scope.updated, selected, visible]);

  const keys = new Set(scope.links.map(pullRequestKey));
  const suggestions = shownDiscovery?.result?.pulls.flatMap(pr => {
    const ref = { repo: shownDiscovery.result!.repo, number: pr.number };
    return keys.has(pullRequestKey(ref)) ? [] : [{ ref, pr }];
  }) ?? [];
  const link = (ref: PullRequestRef) => scope.add([{ ...ref, source: "manual" }]);
  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    const ref = parsePullRequestUrl(url);
    if (!ref) { setFormError("Pega una URL de pull request de github.com."); return; }
    if (keys.has(pullRequestKey(ref))) { setFormError("Esta PR ya está vinculada a este chat."); return; }
    link(ref); setFormError(""); setUrl(""); setFormOpen(false);
  };

  return <section id={panelId} className="git-pr-panel" role="tabpanel" aria-labelledby={labelledBy} hidden={!selected}>
    <div className="git-pr-toolbar">
      <button type="button" className="btn btn-small" aria-expanded={formOpen} onClick={() => { setFormOpen(open => !open); setFormError(""); }}>Vincular PR</button>
      <button type="button" className="icon-btn" aria-label="Actualizar pull requests" title="Actualizar pull requests" disabled={checking || (!scope.links.length && (!remote || !branch))}
        onClick={() => setManualRefresh(value => value + 1)}>{checking ? <span className="chat-spinner" /> : <RefreshIcon size={14} />}</button>
    </div>
    {formOpen && <form className="git-pr-form" onSubmit={submit}>
      <label htmlFor={`${panelId}-url`}>URL de la pull request</label>
      <input id={`${panelId}-url`} type="text" inputMode="url" maxLength={2048} autoFocus value={url}
        placeholder="https://github.com/…/pull/42" onChange={event => { setUrl(event.target.value); setFormError(""); }} />
      {formError && <p className="git-error" role="alert">{formError}</p>}
      <button type="submit" className="btn btn-primary btn-small" disabled={!url.trim()}>Vincular al chat</button>
    </form>}
    {scope.links.length ? <ul className="git-pr-list" aria-label="Pull requests de este chat">
      {[...scope.links].reverse().map(entry => <PullRequestCard key={pullRequestKey(entry)} link={entry}
        error={errors[pullRequestKey(entry)]} checking={checking} />)}
    </ul> : <p className="git-empty">Este chat aún no tiene PR vinculadas.</p>}
    {suggestions.length > 0 && <div className="git-pr-suggestions">
      <h3>PR de la rama actual</h3>
      {suggestions.map(({ ref, pr }) => <div className="git-pr-suggestion" key={pullRequestKey(ref)}>
        <span title={pr.title}>#{ref.number} {pr.title}</span>
        <button type="button" className="btn btn-small" aria-label={`Vincular PR #${ref.number} al chat`} onClick={() => link(ref)}>Vincular</button>
      </div>)}
    </div>}
    {shownDiscovery?.error && !scope.links.length && <p className="git-error git-banner" role="status">{shownDiscovery.error}</p>}
  </section>;
}
