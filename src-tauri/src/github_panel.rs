//! Read-only GitHub queries for the Git sidebar, using the existing gh login.
use crate::{git_panel, integrations::find_github};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::process::Command;

fn repository(value: &str) -> Option<&str> {
    let (owner, repo) = value.split_once('/')?;
    let valid = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    };
    (valid(owner) && valid(repo)).then_some(value)
}

fn remote_repository(remote: &str) -> Option<String> {
    let path = if let Some((host, path)) = remote.split_once(':') {
        if host.eq_ignore_ascii_case("git@github.com") {
            Some(path.to_owned())
        } else {
            None
        }
    } else {
        None
    }
    .or_else(|| {
        let url = reqwest::Url::parse(remote).ok()?;
        if !matches!(url.scheme(), "https" | "ssh" | "git")
            || url.host_str() != Some("github.com")
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        Some(url.path().trim_start_matches('/').to_owned())
    })?;
    let path = path.trim_end_matches('/');
    repository(path.strip_suffix(".git").unwrap_or(path)).map(str::to_owned)
}

/// A squash/rebase may leave no ancestry relationship. GitHub can confirm the
/// exact final head, source repository and target branch of a merged PR.
pub(crate) fn merged_worktree(
    cwd: &str,
    remote: &str,
    branch: &str,
    base: &str,
    head: &str,
) -> bool {
    let Ok(address) = git_panel::text(cwd, &["remote", "get-url", "--", remote]) else {
        return false;
    };
    let Some(repo) = remote_repository(&address) else {
        return false;
    };
    let target = format!("github.com/{repo}");
    let pulls: Result<Vec<serde_json::Value>, _> = query(&[
        "pr",
        "list",
        "--repo",
        &target,
        "--state",
        "merged",
        &format!("--head={branch}"),
        &format!("--base={base}"),
        "--limit",
        "10",
        "--json",
        "state,baseRefName,headRefName,headRefOid,headRepository,headRepositoryOwner,mergedAt",
    ]);
    pulls.is_ok_and(|entries| {
        entries
            .iter()
            .any(|pr| confirms_worktree_merge(pr, &repo, branch, base, head))
    })
}

fn confirms_worktree_merge(
    pr: &serde_json::Value,
    repo: &str,
    branch: &str,
    base: &str,
    head: &str,
) -> bool {
    let owner = pr["headRepositoryOwner"]["login"].as_str().unwrap_or("");
    let source = pr["headRepository"]["name"].as_str().unwrap_or("");
    pr["state"] == "MERGED"
        && pr["baseRefName"] == base
        && pr["headRefName"] == branch
        && pr["headRefOid"] == head
        && pr["mergedAt"].as_str().is_some_and(|date| !date.is_empty())
        && format!("{owner}/{source}").eq_ignore_ascii_case(repo)
}

fn query<T: DeserializeOwned>(args: &[&str]) -> Result<T, String> {
    let binary = find_github().ok_or("GitHub CLI (gh) no está disponible.")?;
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1");
    let (output, truncated) =
        git_panel::capture_process(cmd, "GitHub", 512 * 1024, 15).map_err(|cause| {
            let cause = cause.to_ascii_lowercase();
            if ["gh auth login", "authentication", "bad credentials", "401"]
                .iter()
                .any(|entry| cause.contains(entry))
            {
                "Conecta GitHub con gh auth login para consultar las PR."
            } else if cause.contains("rate limit") || cause.contains("http 429") {
                "GitHub limitó las consultas temporalmente."
            } else if cause.contains("tardó demasiado") {
                "GitHub tardó demasiado en responder."
            } else {
                "No se pudo consultar GitHub. Comprueba la conexión y el acceso al repositorio."
            }
            .to_owned()
        })?;
    if truncated {
        return Err("La respuesta de GitHub superó el límite de tamaño.".into());
    }
    serde_json::from_slice(&output).map_err(|_| "GitHub devolvió una respuesta inesperada.".into())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    conclusion: Option<String>,
    state: Option<String>,
}

#[derive(Default, Serialize)]
struct Checks {
    passing: usize,
    failing: usize,
    pending: usize,
}

impl Checks {
    fn from_checks(checks: Vec<Check>) -> Self {
        let mut counts = Self::default();
        for check in checks {
            match check
                .conclusion
                .as_deref()
                .filter(|value| !value.is_empty())
                .or(check.state.as_deref())
            {
                Some("SUCCESS" | "NEUTRAL" | "SKIPPED") => counts.passing += 1,
                Some(
                    "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
                    | "ERROR" | "STALE",
                ) => counts.failing += 1,
                _ => counts.pending += 1,
            }
        }
        counts
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PullRequest {
    number: u64,
    title: String,
    state: String,
    is_draft: bool,
    head_ref_name: String,
    base_ref_name: String,
    review_decision: Option<String>,
    merged_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestDetail {
    #[serde(flatten)]
    summary: PullRequest,
    mergeable: Option<String>,
    #[serde(default)]
    status_check_rollup: Option<Vec<Check>>,
}

#[derive(Serialize)]
pub struct PullRequestSnapshot {
    #[serde(flatten)]
    summary: PullRequest,
    mergeable: Option<String>,
    checks: Checks,
}

const SUMMARY_FIELDS: &str =
    "number,title,state,isDraft,headRefName,baseRefName,reviewDecision,mergedAt";

#[tauri::command]
pub async fn github_pull_request(repo: String, number: u64) -> Result<PullRequestSnapshot, String> {
    let repo = repository(&repo).ok_or("Repositorio de GitHub inválido.")?;
    if number == 0 || number > i32::MAX as u64 {
        return Err("Número de PR inválido.".into());
    }
    let target = format!("github.com/{repo}");
    tauri::async_runtime::spawn_blocking(move || {
        let fields = format!("{SUMMARY_FIELDS},mergeable,statusCheckRollup");
        let result: PullRequestDetail = query(&[
            "pr",
            "view",
            &number.to_string(),
            "--repo",
            &target,
            "--json",
            &fields,
        ])?;
        if result.summary.number != number {
            return Err("GitHub devolvió otra PR.".into());
        }
        Ok(PullRequestSnapshot {
            summary: result.summary,
            mergeable: result.mergeable,
            checks: Checks::from_checks(result.status_check_rollup.unwrap_or_default()),
        })
    })
    .await
    .map_err(|_| "No se pudo consultar GitHub.".to_owned())?
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

#[derive(Deserialize)]
struct Owner {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BranchPullRequest {
    #[serde(flatten)]
    summary: PullRequest,
    head_repository: Option<Name>,
    head_repository_owner: Option<Owner>,
}

#[derive(Serialize)]
pub struct BranchPullRequests {
    repo: String,
    pulls: Vec<PullRequest>,
}

#[tauri::command]
pub async fn github_branch_pull_requests(
    cwd: String,
    remote: String,
    branch: String,
) -> Result<Option<BranchPullRequests>, String> {
    if remote.is_empty()
        || remote.starts_with('-')
        || branch.is_empty()
        || branch.len() > 512
        || branch.chars().any(char::is_control)
    {
        return Err("Rama o remoto inválido.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let address = git_panel::text(&cwd, &["remote", "get-url", "--", &remote])
            .map_err(|_| "No se pudo consultar el remoto seleccionado.".to_owned())?;
        let Some(repo) = remote_repository(&address) else {
            return Ok(None);
        };
        let target = format!("github.com/{repo}");
        let fields = format!("{SUMMARY_FIELDS},headRepository,headRepositoryOwner");
        let matches: Vec<BranchPullRequest> = query(&[
            "pr",
            "list",
            "--repo",
            &target,
            &format!("--head={branch}"),
            "--state",
            "open",
            "--limit",
            "10",
            "--json",
            &fields,
        ])?;
        let pulls = matches
            .into_iter()
            .filter_map(|entry| {
                let source = format!(
                    "{}/{}",
                    entry.head_repository_owner?.login, entry.head_repository?.name
                );
                (source.eq_ignore_ascii_case(&repo) && entry.summary.head_ref_name == branch)
                    .then_some(entry.summary)
            })
            .collect();
        Ok(Some(BranchPullRequests { repo, pulls }))
    })
    .await
    .map_err(|_| "No se pudo consultar GitHub.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_the_exact_head_and_default_target_for_pr_based_cleanup() {
        let mut pr = serde_json::json!({
            "state":"MERGED", "baseRefName":"trunk", "headRefName":"trex/chat-ff", "headRefOid":"abcdef",
            "mergedAt":"2026-12-06T10:00:00Z", "headRepositoryOwner":{"login":"Owner"}, "headRepository":{"name":"app"}
        });
        assert!(confirms_worktree_merge(
            &pr,
            "owner/app",
            "trex/chat-ff",
            "trunk",
            "abcdef"
        ));
        assert!(!confirms_worktree_merge(
            &pr,
            "owner/app",
            "trex/chat-ff",
            "main",
            "abcdef"
        ));
        assert!(!confirms_worktree_merge(
            &pr,
            "owner/app",
            "trex/chat-ff",
            "trunk",
            "abcdef-new"
        ));
        assert!(!confirms_worktree_merge(
            &pr,
            "fork/app",
            "trex/chat-ff",
            "trunk",
            "abcdef"
        ));
        pr["state"] = serde_json::json!("CLOSED");
        assert!(!confirms_worktree_merge(
            &pr,
            "owner/app",
            "trex/chat-ff",
            "trunk",
            "abcdef"
        ));
    }

    #[test]
    fn accepts_github_remotes_without_leaking_userinfo() {
        for remote in [
            "https://github.com/Owner/Repo.git",
            "git@github.com:Owner/Repo.git",
            "ssh://git@github.com/Owner/Repo",
            "https://user:example@github.com/Owner/Repo.git",
        ] {
            assert_eq!(remote_repository(remote).as_deref(), Some("Owner/Repo"));
        }
        for remote in [
            "https://github.com.example/Owner/Repo",
            "https://github.com/Owner/Repo/more",
            "https://github.com@other.example/Owner/Repo",
            "../repo",
            "git@github.com:--test/-?",
        ] {
            assert_eq!(remote_repository(remote), None);
        }
    }

    #[test]
    fn counts_checks_without_counting_an_in_progress_job_as_passed() {
        let entries = serde_json::from_value(serde_json::json!([
            {"conclusion":"SUCCESS","status":"COMPLETED"}, {"state":"FAILURE"},
            {"conclusion":"","status":"IN_PROGRESS"}, {"state":"PENDING"}, {"conclusion":"SKIPPED"}
        ]))
        .unwrap();
        let counts = Checks::from_checks(entries);
        assert_eq!((counts.passing, counts.failing, counts.pending), (2, 1, 2));
    }
}
