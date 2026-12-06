import type { ChatItem } from "./chatState";

export type PullRequestRef = { repo: string; number: number };
export type PullRequestSummary = {
  number: number; title: string; state: string; isDraft: boolean;
  headRefName: string; baseRefName: string; reviewDecision: string | null; mergedAt: string | null;
};
export type PullRequestSnapshot = PullRequestSummary & {
  mergeable: string | null; checks: { passing: number; failing: number; pending: number };
};
export type BranchPullRequests = { repo: string; pulls: PullRequestSummary[] };
export type PullRequestLink = PullRequestRef & {
  source: "agent" | "manual";
  snapshot?: PullRequestSnapshot;
  checkedAt?: number;
};

const REPO_PART = /^(?!\.{1,2}$)[A-Za-z0-9_.-]{1,100}$/;
function reference(repo: unknown, number: unknown): PullRequestRef | null {
  if (typeof repo !== "string" || typeof number !== "number" || !Number.isInteger(number) || number < 1 || number > 0x7fffffff) return null;
  const parts = repo.split("/");
  return parts.length === 2 && parts.every(part => REPO_PART.test(part)) ? { repo, number } : null;
}

export const pullRequestKey = ({ repo, number }: PullRequestRef): string => `${repo.toLowerCase()}#${number}`;
export const pullRequestUrl = ({ repo, number }: PullRequestRef): string => `https://github.com/${repo}/pull/${number}`;

export function parsePullRequestUrl(value: unknown): PullRequestRef | null {
  if (typeof value !== "string") return null;
  const match = /^https:\/\/github\.com\/([^/?#]+\/[^/?#]+)\/pull\/([1-9]\d*)(?:\/(?:files|commits|checks|changes))?\/?(?:[?#][^\s]*)?$/i.exec(value.trim());
  return match ? reference(match[1], Number(match[2])) : null;
}

const object = (value: unknown): Record<string, unknown> | null => value !== null && typeof value === "object" && !Array.isArray(value)
  ? value as Record<string, unknown> : null;
function jsonObject(output: string): Record<string, unknown> | null {
  if (!output.startsWith("{")) return null;
  try { return object(JSON.parse(output)); } catch { return null; }
}

type PullRequestActivity = { create: PullRequestRef[]; updated: string };
const EMPTY_ACTIVITY: PullRequestActivity = { create: [], updated: "" };
const GITHUB_TOOL = /^(?:(?:mcp__trex_apps__|mcp_trex_apps_|trex_apps[/:.]))?github_pr_(create|merge)$/;

function ghPrActions(command: unknown): string[] {
  if (typeof command !== "string" || !/\bgh(?:\.exe)?\b/i.test(command)) return [];
  const tokens = command.match(/"(?:\\.|`.|[^"\\`])*"|'(?:''|[^'])*'|#[^\r\n]*|&&|\|\||[;|\r\n]|[^\s"';|]+/g) ?? [];
  const actions: string[] = [];
  let start = 0;
  for (let end = 0; end <= tokens.length; end++) {
    if (end < tokens.length && !/^(?:&&|\|\||[;|\r\n])$/.test(tokens[end])) continue;
    const segment = tokens.slice(start, end);
    start = end + 1;
    if (segment[0] === "&") segment.shift();
    const executable = segment[0]?.replace(/^['"]|['"]$/g, "");
    if (executable && /(?:^|[/\\])gh(?:\.exe)?$/i.test(executable) && segment[1] === "pr" && segment[2]) {
      if (segment[2] !== "create" || !segment.includes("--dry-run")) actions.push(segment[2]);
    }
  }
  return actions;
}

export function pullRequestActivity(items: readonly ChatItem[]): PullRequestActivity {
  const created = new Map<string, PullRequestRef>();
  let updated = "";
  for (const item of items) {
    if (item.kind !== "tool" || item.status !== "done" || !item.output) continue;
    const github = GITHUB_TOOL.exec(item.name)?.[1];
    if (github === "merge") { updated = item.id; continue; }
    let ref: PullRequestRef | null = null;
    if (github === "create") {
      const raw = jsonObject(item.output);
      if (raw?.isError === true) continue;
      const summary = /^Pull request created: (https:\/\/\S+)\s*$/m.exec(item.output)?.[1];
      ref = parsePullRequestUrl(object(raw?.structuredContent)?.url ?? raw?.url ?? summary);
      if (ref && (typeof item.input.repository !== "string" || ref.repo.toLowerCase() !== item.input.repository.toLowerCase())) continue;
    } else if (item.name === "Bash") {
      const actions = ghPrActions(item.input.command);
      if (actions.some(action => ["merge", "close", "reopen", "ready", "edit"].includes(action))) updated = item.id;
      if (actions.length !== 1 || actions[0] !== "create") continue;
      const raw = jsonObject(item.output);
      if (raw && (raw.isError === true || raw.success === false || typeof raw.exitCode === "number" && raw.exitCode !== 0)) continue;
      const stdout = typeof raw?.stdout === "string" ? raw.stdout : item.output;
      const urls = new Map(stdout.split(/\r?\n/).flatMap(line => {
        const ref = parsePullRequestUrl(line);
        return ref ? [[pullRequestKey(ref), ref] as const] : [];
      }));
      if (urls.size === 1) ref = urls.values().next().value ?? null;
    }
    if (ref) { created.set(pullRequestKey(ref), ref); updated = item.id; }
  }
  return created.size || updated ? { create: [...created.values()], updated } : EMPTY_ACTIVITY;
}

export function mergePullRequestLinks(current: PullRequestLink[], additions: readonly PullRequestLink[]): PullRequestLink[] {
  const merged = new Map(current.map(link => [pullRequestKey(link), link]));
  let changed = false;
  for (const link of additions) {
    const key = pullRequestKey(link), before = merged.get(key);
    if (!before) { changed = true; merged.set(key, link); continue; }
    const newer = !!link.snapshot && (link.checkedAt ?? 0) > (before.checkedAt ?? 0);
    const source = before.source === "agent" || link.source === "agent" ? "agent" : "manual";
    if (source !== before.source || newer) { changed = true; merged.set(key, { ...(newer ? link : before), source }); }
  }
  return changed ? [...merged.values()] : current;
}

export const pullRequestStorageKey = (scope: string, id: string, provisional = false): string =>
  `trex.git.pullRequests:${JSON.stringify([scope, provisional ? "tab" : "chat", id])}`;

export function readPullRequestLinks(storage: Storage | undefined, key: string): PullRequestLink[] {
  try {
    const value: unknown = JSON.parse(storage?.getItem(key) ?? "[]");
    if (!Array.isArray(value)) return [];
    return mergePullRequestLinks([], value.flatMap(raw => {
      const entry = object(raw), ref = reference(entry?.repo, entry?.number);
      if (!entry || !ref || (entry.source !== "manual" && entry.source !== "agent")) return [];
      const snapshot = object(entry.snapshot), checks = object(snapshot?.checks);
      const hasSnapshot = snapshot && checks && snapshot.number === ref.number && typeof snapshot.state === "string"
        && typeof snapshot.title === "string" && typeof snapshot.headRefName === "string" && typeof snapshot.baseRefName === "string"
        && [checks.failing, checks.pending, checks.passing].every(count => typeof count === "number")
        && typeof entry.checkedAt === "number" && Number.isFinite(entry.checkedAt);
      return [{ ...ref, source: entry.source, ...(hasSnapshot ? { snapshot: entry.snapshot as PullRequestSnapshot, checkedAt: entry.checkedAt as number } : {}) } satisfies PullRequestLink];
    }));
  } catch { return []; }
}

export function pullRequestState(pr: PullRequestSummary): { label: string; tone: string } {
  if (pr.state === "MERGED") return { label: `Fusionada en ${pr.baseRefName}`, tone: "merged" };
  if (pr.state === "CLOSED") return { label: "Cerrada sin fusionar", tone: "closed" };
  if (pr.state === "OPEN") return pr.isDraft ? { label: "Borrador", tone: "draft" } : { label: "Abierta", tone: "open" };
  return { label: "Estado sin confirmar", tone: "draft" };
}
