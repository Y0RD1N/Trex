use crate::git_panel::capture_process;
use serde::Serialize;
use std::{collections::HashMap, process::Command};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHistory {
    commits: Vec<Commit>,
    has_more: bool,
}

#[derive(Debug, Serialize)]
struct Commit {
    sha: String,
    parents: Vec<String>,
    author: String,
    date: String,
    subject: String,
    refs: Vec<Reference>,
}

#[derive(Debug, Serialize)]
struct Reference {
    name: String,
    kind: &'static str,
}

fn read_git(cwd: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(["--no-pager", "-C", cwd])
        .args(args)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0");
    let (bytes, clipped) = capture_process(cmd, "Git", 8 * 1024 * 1024, 10)?;
    if clipped {
        return Err("La respuesta del historial de Git es demasiado grande.".into());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn history(cwd: &str, limit: usize) -> Result<GitHistory, String> {
    let refs = read_git(
        cwd,
        &[
            "for-each-ref",
            "--format=%(objectname)%00%(refname)%00%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let head = read_git(cwd, &["rev-parse", "--revs-only", "HEAD"])?;
    let head = head.trim();
    let mut references: HashMap<&str, Vec<Reference>> = HashMap::new();
    for line in refs.lines() {
        let mut fields = line.split('\0');
        let (Some(sha), Some(name), Some("")) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (name, kind) = if let Some(local) = name.strip_prefix("refs/heads/") {
            (local, "local")
        } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
            (remote, "remote")
        } else {
            continue;
        };
        references.entry(sha).or_default().push(Reference {
            name: name.into(),
            kind,
        });
    }
    if !head.is_empty() {
        // rev-parse emits only resolved revisions, so an unborn HEAD leaves this empty.
        let branch = read_git(cwd, &["rev-parse", "--symbolic-full-name", "HEAD"])?;
        let name = branch
            .trim()
            .strip_prefix("refs/heads/")
            .map_or_else(|| "HEAD".into(), |branch| format!("HEAD → {branch}"));
        let at_head = references.entry(head).or_default();
        at_head.retain(|reference| {
            reference.kind != "local"
                || branch.trim().strip_prefix("refs/heads/") != Some(reference.name.as_str())
        });
        at_head.insert(0, Reference { name, kind: "head" });
    }
    let count = format!("--max-count={}", limit + 1);
    let mut args = vec![
        "log",
        "--topo-order",
        "--no-decorate",
        "--no-notes",
        "--no-show-signature",
        "--no-patch",
        "--encoding=UTF-8",
        "-z",
        "--format=%H%x00%P%x00%an%x00%aI%x00%s",
        &count,
        "--branches",
        "--remotes",
    ];
    if !head.is_empty() {
        args.push(head);
    }
    args.push("--");
    let log = read_git(cwd, &args)?;
    let fields: Vec<_> = log.split_terminator('\0').collect();
    let mut rows = fields.chunks_exact(5);
    let commits = rows
        .by_ref()
        .take(limit)
        .map(|row| Commit {
            sha: row[0].into(),
            parents: row[1].split_whitespace().map(str::to_owned).collect(),
            author: row[2].into(),
            date: row[3].into(),
            subject: row[4].into(),
            refs: references.remove(row[0]).unwrap_or_default(),
        })
        .collect();
    if !rows.remainder().is_empty() {
        return Err("No se pudo interpretar el historial de Git.".into());
    }
    Ok(GitHistory {
        commits,
        has_more: rows.len() > 0,
    })
}

#[tauri::command]
pub async fn git_project_history(cwd: String, limit: usize) -> Result<GitHistory, String> {
    tauri::async_runtime::spawn_blocking(move || history(&cwd, limit.clamp(1, 2000)))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Repo(PathBuf);

    impl Repo {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("history-fixture-{}-{nonce}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            let repo = Self(path);
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["config", "user.name", "Trex"]);
            repo.git(&["config", "user.email", "trex@example.test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.hooksPath", "empty-hooks"]);
            repo
        }

        fn cwd(&self) -> &str {
            self.0.to_str().unwrap()
        }

        fn git(&self, args: &[&str]) -> String {
            read_git(self.cwd(), args).unwrap().trim().to_owned()
        }

        fn commit(&self, subject: &str) -> String {
            self.git(&["commit", "-q", "--allow-empty", "-m", subject]);
            self.git(&["rev-parse", "HEAD"])
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn git_history_reads_merges_and_local_tracking_refs() {
        let repo = Repo::new();
        assert!(history(repo.cwd(), 100).unwrap().commits.is_empty());
        let root = repo.commit("Inicio");
        repo.git(&["switch", "-qc", "feature,uno"]);
        let feature = repo.commit("Rama lateral");
        repo.git(&["switch", "-q", "main"]);
        let main = repo.commit("Cambio principal");
        repo.git(&["merge", "-q", "--no-ff", "-m", "Integración", "feature,uno"]);
        let merge = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["switch", "-q", "--detach", &root]);
        let tracked = repo.commit("Solo en seguimiento");
        repo.git(&["update-ref", "refs/remotes/upstream/main", &tracked]);
        repo.git(&[
            "symbolic-ref",
            "refs/remotes/upstream/HEAD",
            "refs/remotes/upstream/main",
        ]);
        repo.git(&["switch", "-q", "main"]);

        let result = history(repo.cwd(), 100).unwrap();
        assert!(!result.has_more);
        let position = |sha: &str| result.commits.iter().position(|c| c.sha == sha).unwrap();
        let merged = &result.commits[position(&merge)];
        assert_eq!(merged.subject, "Integración");
        assert_eq!(merged.author, "Trex");
        assert_eq!(merged.parents, [main.clone(), feature.clone()]);
        assert!(position(&merge) < position(&main));
        assert!(position(&merge) < position(&feature));
        assert!(position(&tracked) < position(&root));
        assert_eq!(merged.refs[0].name, "HEAD → main");
        assert_eq!(
            result.commits[position(&feature)].refs[0].name,
            "feature,uno"
        );
        let remote = &result.commits[position(&tracked)].refs;
        assert_eq!(remote.len(), 1);
        assert_eq!(remote[0].kind, "remote");
        assert_eq!(remote[0].name, "upstream/main");
        let limited = history(repo.cwd(), 1).unwrap();
        assert_eq!(limited.commits.len(), 1);
        assert!(limited.has_more);

        repo.git(&["switch", "-q", "--detach", &root]);
        let detached = repo.commit("HEAD separado");
        let history = history(repo.cwd(), 100).unwrap();
        let commit = history.commits.iter().find(|c| c.sha == detached).unwrap();
        assert_eq!(commit.refs[0].name, "HEAD");
    }
}
