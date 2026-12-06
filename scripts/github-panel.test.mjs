import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { mergePullRequestLinks, parsePullRequestUrl, pullRequestActivity, pullRequestKey,
  pullRequestState, pullRequestStorageKey, readPullRequestLinks } = await load("githubPullRequests");

const repo = "Owner/Trex", url = `https://github.com/${repo}/pull/42`, ref = { repo, number: 42 };
const tool = (name, input, output, status = "done", id = "tool-1") => ({ kind: "tool", id, name, input, status, output, patch: null });
const pr = { title: "Actualizar el panel", number: 42, state: "OPEN", isDraft: false, headRefName: "fix", baseRefName: "main",
  mergedAt: null, reviewDecision: "REVIEW_REQUIRED", mergeable: "MERGEABLE", checks: { passing: 2, failing: 0, pending: 1 } };

test("links successful GitHub integrations by exact repo and number across persisted result formats", () => {
  const input = { repository: "owner/trex" };
  for (const [name, output] of [
    ["mcp__trex_apps__github_pr_create", `Pull request created: ${url}`],
    ["github_pr_create", JSON.stringify({ content: [{ type: "text", text: `Pull request created: ${url}` }], structuredContent: { url }, isError: false })],
    ["trex_apps/github_pr_create", JSON.stringify({ url })],
  ]) {
    assert.deepEqual(pullRequestActivity([tool(name, input, output)]), { create: [ref], updated: "tool-1" });
  }
  assert.equal(pullRequestActivity([tool("mcp__other__github_pr_create", input, `Pull request created: ${url}`)]).create.length, 0);
  assert.equal(pullRequestActivity([tool("github_pr_create", { repository: "other/trex" }, `Pull request created: ${url}`)]).create.length, 0);
  assert.equal(pullRequestActivity([tool("github_pr_create", input, `Pull request created: ${url}`, "error")]).create.length, 0);
  assert.equal(pullRequestActivity([tool("github_pr_create", input, `Pull request created: ${url}`, "running")]).create.length, 0);
  assert.equal(pullRequestActivity([tool("github_pr_create", input, `Check GitHub before retrying: ${url}`)]).create.length, 0);
  assert.equal(pullRequestActivity([{ kind: "text", text: `Pull request created: ${url}` }]).create.length, 0);
});

test("uses gh pr create success and ignores reads, quoted commands, failures and compare links", () => {
  for (const command of ["gh pr create --title 'Fix it'", 'git push && gh pr create --body "Two; changes"', '& "X:\\Tools\\GitHub CLI\\gh.exe" pr create']) {
    assert.deepEqual(pullRequestActivity([tool("Bash", { command }, `\n${url}\r\n`)]).create, [ref]);
  }
  assert.deepEqual(pullRequestActivity([tool("Bash", { command: "gh pr create" }, JSON.stringify({ exitCode: 0, success: true, stdout: `${url}\n` }))]).create, [ref]);
  for (const command of ["gh pr view", 'echo "gh pr create"', `echo ${url} # ; gh pr create`, "gh pr create --dry-run", "gh pr create && gh pr view"]) {
    assert.equal(pullRequestActivity([tool("Bash", { command }, url)]).create.length, 0);
  }
  assert.equal(pullRequestActivity([tool("Bash", { command: "gh pr create" }, JSON.stringify({ exitCode: 1, stdout: url }))]).create.length, 0);
  assert.equal(pullRequestActivity([tool("Bash", { command: "gh pr create" }, `https://github.com/${repo}/compare/main...fix?expand=1`)]).create.length, 0);
  assert.deepEqual(pullRequestActivity([tool("Bash", { command: "gh pr merge 42" }, "queued")]), { create: [], updated: "tool-1" });
});

test("persists links by provider profile and conversation and preserves the newest confirmed snapshot", () => {
  const key = pullRequestStorageKey("codex-profile-a", "chat-a");
  const manual = { ...ref, source: "manual", snapshot: { ...pr, state: "MERGED", baseRefName: "release" }, checkedAt: 3 };
  const observed = { ...ref, repo: "owner/trex", source: "agent", snapshot: pr, checkedAt: 1 };
  const links = mergePullRequestLinks([manual], [observed]);
  assert.equal(links.length, 1);
  assert.equal(links[0].source, "agent");
  assert.equal(links[0].snapshot.state, "MERGED");
  assert.equal(pullRequestKey(links[0]), "owner/trex#42");
  const storage = { getItem: id => id === key ? JSON.stringify(links) : null };
  assert.deepEqual(readPullRequestLinks(storage, key), links);
  assert.deepEqual(readPullRequestLinks(storage, pullRequestStorageKey("codex-profile-a", "chat-b")), []);
  assert.deepEqual(readPullRequestLinks(storage, pullRequestStorageKey("codex-profile-b", "chat-a")), []);
  assert.deepEqual(readPullRequestLinks(storage, pullRequestStorageKey("codex-profile-a", "chat-a", true)), []);
  assert.equal(mergePullRequestLinks(links, [{ ...ref, source: "manual" }]), links);
});

test("validates manual links and labels a merge with the actual base branch", () => {
  assert.deepEqual(parsePullRequestUrl(` ${url}/files#diff-123 `), ref);
  for (const input of ["https://github.com.evil.test/owner/repo/pull/42", "https://github.com@evil.test/owner/repo/pull/42",
    "https://github.com/../repo/pull/42", "https://github.com/owner/repo/issues/42", "https://github.com/owner/repo/pull/0"]) {
    assert.equal(parsePullRequestUrl(input), null);
  }
  assert.equal(pullRequestState(pr).label, "Abierta");
  assert.equal(pullRequestState({ ...pr, isDraft: true }).label, "Borrador");
  assert.equal(pullRequestState({ ...pr, state: "CLOSED", isDraft: true }).label, "Cerrada sin fusionar");
  assert.equal(pullRequestState({ ...pr, state: "MERGED" }).label, "Fusionada en main");
  assert.equal(pullRequestState({ ...pr, state: "MERGED", baseRefName: "release" }).label, "Fusionada en release");
});
