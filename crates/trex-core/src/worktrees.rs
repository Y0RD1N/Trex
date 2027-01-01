//! Lifecycle of Trex-managed Git worktrees. Git remains the source of truth for
//! their paths, current commits, and registration.
use crate::{agent::AgentState, command, git::run_git, git_panel::with_repo_lock, project_requests, Core};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::Duration,
};

const DIRECTORY: &str = ".trex-worktrees";
const MARKER: &str = "trex-worktree";
const RETIRING: &str = "refs/trex/worktree-cleanup/";
static WORKSPACE_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn workspace_lock() -> Result<MutexGuard<'static, ()>, String> {
    WORKSPACE_LOCK
        .lock()
        .map_err(|_| "No se pudo comprobar el uso del espacio de trabajo.".into())
}

fn git(cwd: &str, args: &[&str]) -> Result<String, String> {
    run_git(cwd, args, Duration::from_secs(10))
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize().map_err(|e| e.to_string())
}

/// `--path-format=absolute` lo haría Git, pero solo desde la 2.31 y Debian 11 trae la 2.30.
pub(crate) fn common_dir(cwd: &str) -> Result<PathBuf, String> {
    let path = git(cwd, &["rev-parse", "--git-common-dir"])?;
    canonical(&Path::new(cwd).join(path))
}

fn key(id: &str) -> Option<&str> {
    id.strip_prefix("q-").filter(|part| {
        !part.is_empty()
            && part.len() <= 80
            && part.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
    })
}

fn branch(id: &str) -> Option<String> {
    Some(format!("trex/chat-{}", key(id)?))
}

struct Worktree {
    path: String,
    head: String,
    branch: Option<String>,
    locked: bool,
    prunable: bool,
}

fn registered(cwd: &str) -> Result<Vec<Worktree>, String> {
    // `-z` llegó con Git 2.36; Ubuntu 22.04 y Debian 11 traen uno anterior, que separa por líneas.
    let raw = git(cwd, &["worktree", "list", "--porcelain", "-z"])
        .or_else(|_| git(cwd, &["worktree", "list", "--porcelain"]).map(|lines| lines.replace('\n', "\0")))?;
    Ok(raw
        .split("\0\0")
        .filter_map(|entry| {
            let mut attrs = entry.split('\0');
            let path = attrs.next()?.strip_prefix("worktree ")?.to_owned();
            let mut tree = Worktree {
                path,
                head: String::new(),
                branch: None,
                locked: false,
                prunable: false,
            };
            for attr in attrs {
                if let Some(value) = attr.strip_prefix("HEAD ") {
                    tree.head = value.into();
                }
                if let Some(value) = attr.strip_prefix("branch refs/heads/") {
                    tree.branch = Some(value.into());
                }
                tree.locked |= attr == "locked" || attr.starts_with("locked ");
                tree.prunable |= attr == "prunable" || attr.starts_with("prunable ");
            }
            Some(tree)
        })
        .collect())
}

fn admin_dir(path: &str, common: &Path) -> Result<PathBuf, String> {
    let output = git(path, &["rev-parse", "--absolute-git-dir"])?;
    let admin = canonical(Path::new(&output))?;
    if admin.parent() != Some(common.join("worktrees").as_path()) {
        return Err("El espacio no pertenece al repositorio de Trex.".into());
    }
    Ok(admin)
}

fn managed_id(tree: &Worktree, main: &Path, common: &Path) -> Option<String> {
    if tree.prunable {
        return None;
    }
    let path = Path::new(&tree.path);
    let id = format!("q-{}", path.file_name()?.to_str()?);
    key(&id)?;
    let admin = admin_dir(&tree.path, common).ok()?;
    let marker = admin.join(MARKER);
    if marker.is_file() {
        return (fs::read_to_string(marker).ok()?.trim() == id).then_some(id);
    }
    // Earlier Trex versions put the key directly under the sibling directory.
    let legacy = main.parent()?.join(DIRECTORY).join(key(&id)?);
    let current = canonical(path).ok()?;
    let safe_legacy_parent = canonical(main.parent()?).ok()?.join(DIRECTORY);
    (current == safe_legacy_parent.join(key(&id)?)
        && canonical(&legacy).ok()? == current
        && tree.branch == branch(&id))
    .then_some(id)
}

pub(crate) fn require_configured_root(path: &Path, configured: &str) -> Result<(), String> {
    if !configured.is_empty() {
        let root = Path::new(configured);
        if !root.is_absolute() {
            return Err("La ubicación de worktrees debe ser absoluta.".into());
        }
        let root = canonical(root)?;
        let path = canonical(path)?;
        if path == root || !path.starts_with(&root) {
            return Err("El espacio existente está fuera de la carpeta configurada para los worktrees.".into());
        }
    }
    Ok(())
}

pub(crate) fn location(
    cwd: &str,
    top: &Path,
    id: &str,
    preferred: Option<&str>,
) -> Result<PathBuf, String> {
    let leaf = key(id).ok_or("Identificador de encargo no válido.")?;
    let preferred = preferred.map(str::trim).filter(|value| !value.is_empty());
    let common = common_dir(cwd)?;
    let trees = registered(cwd)?;
    let main = trees
        .first()
        .map(|tree| Path::new(&tree.path))
        .unwrap_or(top);
    if let Some(tree) = trees
        .iter()
        .skip(1)
        .find(|tree| managed_id(tree, main, &common).as_deref() == Some(id))
    {
        let path = PathBuf::from(&tree.path);
        require_configured_root(&path, preferred.unwrap_or_default())?;
        return Ok(path);
    }
    let main_parent = main
        .parent()
        .ok_or("El repositorio necesita una carpeta superior para el espacio Git.")?;
    let chosen = preferred
        .map(PathBuf::from)
        .unwrap_or_else(|| main_parent.join(DIRECTORY));
    if !chosen.is_absolute() {
        return Err("La ubicación de worktrees debe ser absoluta.".into());
    }
    // Resolve existing ancestors first so a configured path cannot place the
    // worktree inside its own checkout, even through a link.
    let existing = chosen
        .ancestors()
        .find(|path| path.exists())
        .ok_or("No se encontró la unidad de los worktrees.")?;
    let predicted =
        canonical(existing)?.join(chosen.strip_prefix(existing).map_err(|e| e.to_string())?);
    if preferred.is_none() && predicted != canonical(main_parent)?.join(DIRECTORY) {
        return Err("La ubicación predeterminada apunta fuera de su carpeta Git.".into());
    }
    if chosen
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
        || trees.iter().any(|tree| {
            canonical(Path::new(&tree.path)).is_ok_and(|path| predicted.starts_with(path))
        })
    {
        return Err(
            "Elige una carpeta de worktrees fuera de las carpetas de trabajo del repositorio."
                .into(),
        );
    }
    fs::create_dir_all(&chosen).map_err(|e| e.to_string())?;
    let root = canonical(&chosen)?;
    if root != predicted {
        return Err("La ubicación del worktree cambió mientras se preparaba.".into());
    }
    let name = main
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("proyecto");
    let slug: String = name
        .chars()
        .take(42)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let digest = format!("{:x}", Sha256::digest(common.to_string_lossy().as_bytes()));
    let group = chosen.join(format!("{slug}-{}", &digest[..12]));
    fs::create_dir_all(&group).map_err(|e| e.to_string())?;
    if canonical(&group)?
        != root.join(
            group
                .file_name()
                .ok_or("Carpeta de repositorio inválida.")?,
        )
    {
        return Err("La carpeta de trabajo apunta fuera de su ubicación prevista.".into());
    }
    let path = group.join(leaf);
    match fs::symlink_metadata(&path) {
        Ok(_) if canonical(&path)? != canonical(&group)?.join(leaf) => {
            return Err("El espacio Git apunta fuera de su carpeta reservada.".into());
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
        _ => {}
    }
    Ok(path)
}

pub(crate) fn register(cwd: &str, path: &str, id: &str) -> Result<(), String> {
    let admin = admin_dir(path, &common_dir(cwd)?)?;
    let marker = admin.join(MARKER);
    match fs::read_to_string(&marker) {
        Ok(existing) if existing.trim() == id => Ok(()),
        Ok(_) => Err("Ese espacio ya está asignado a otro encargo.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            use std::io::Write;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(marker)
                .and_then(|mut file| file.write_all(id.as_bytes()))
                .map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

struct Primary {
    name: String,
    remote: Option<String>,
}

fn exists_ref(cwd: &str, reference: &str) -> bool {
    git(cwd, &["show-ref", "--verify", "--quiet", reference]).is_ok()
}

fn primary(cwd: &str, discover: bool) -> Option<Primary> {
    let remotes = git(cwd, &["remote"]).ok()?;
    let names: Vec<_> = remotes
        .lines()
        .filter(|name| !name.is_empty() && !name.starts_with('-'))
        .collect();
    let remote = names
        .iter()
        .copied()
        .find(|name| *name == "origin")
        .or_else(|| (names.len() == 1).then(|| names[0]));
    if let Some(remote) = remote {
        let prefix = format!("refs/remotes/{remote}/");
        if let Ok(reference) = git(cwd, &["symbolic-ref", "--quiet", &format!("{prefix}HEAD")]) {
            return reference
                .strip_prefix(&prefix)
                .filter(|name| *name != "HEAD")
                .map(|name| Primary {
                    name: name.into(),
                    remote: Some(remote.into()),
                });
        }
        if !discover {
            return None;
        }
        let info = run_git(
            cwd,
            &[
                "-c",
                "credential.interactive=never",
                "ls-remote",
                "--symref",
                "--",
                remote,
                "HEAD",
            ],
            Duration::from_secs(10),
        )
        .ok()?;
        let reference = info.lines().find_map(|line| {
            line.strip_prefix("ref: ")?
                .split_once('\t')
                .and_then(|(reference, name)| (name == "HEAD").then_some(reference))
        })?;
        git(cwd, &["check-ref-format", reference]).ok()?;
        return Some(Primary {
            name: reference.strip_prefix("refs/heads/")?.into(),
            remote: Some(remote.into()),
        });
    }
    for name in ["main", "master"] {
        if names.is_empty() && exists_ref(cwd, &format!("refs/heads/{name}")) {
            return Some(Primary {
                name: name.into(),
                remote: None,
            });
        }
    }
    None
}

fn integrated(cwd: &str, head: &str, target: &Primary) -> bool {
    let ancestor =
        |reference: &str| git(cwd, &["merge-base", "--is-ancestor", head, reference]).is_ok();
    ancestor(&format!("refs/heads/{}", target.name))
        || target
            .remote
            .as_ref()
            .is_some_and(|r| ancestor(&format!("refs/remotes/{r}/{}", target.name)))
}

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Only disposable directories backed by committed package manifests are
/// eligible. An ignored environment file, local DB, or custom build stays put.
fn generated_directory(cwd: &str, path: &str) -> bool {
    let Some(folder) = path.strip_suffix('/') else {
        return false;
    };
    let (prefix, name) = folder
        .rsplit_once('/')
        .map(|(dir, name)| (format!("{dir}/"), name))
        .unwrap_or((String::new(), folder));
    let (manifest, locks): (&str, &[&str]) = match name {
        "node_modules" => (
            "package.json",
            &[
                "package-lock.json",
                "pnpm-lock.yaml",
                "yarn.lock",
                "bun.lock",
                "bun.lockb",
            ],
        ),
        "target" => ("Cargo.toml", &["Cargo.lock"]),
        _ => return false,
    };
    let location = Path::new(cwd).join(folder);
    let Ok(metadata) = fs::symlink_metadata(location) else {
        return false;
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    let tracked = |file: &str| {
        git(
            cwd,
            &[
                "--literal-pathspecs",
                "ls-files",
                "--error-unmatch",
                "--",
                &format!("{prefix}{file}"),
            ],
        )
        .is_ok()
    };
    tracked(manifest) && locks.iter().any(|name| tracked(name))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedWorktree {
    id: String,
    path: String,
    branch: Option<String>,
    base: Option<String>,
    status: &'static str,
}

struct Candidate {
    tree: Worktree,
    view: ManagedWorktree,
}

fn status(
    tree: &Worktree,
    id: &str,
    common: &Path,
    open: &[PathBuf],
    requested: &HashSet<String>,
    agents: &AgentState,
) -> Result<&'static str, String> {
    let root = canonical(Path::new(&tree.path))?;
    if requested.contains(id)
        || open.iter().any(|path| path.starts_with(&root))
        || agents.uses_worktree(&root)?
    {
        return Ok("active");
    }
    if tree.locked {
        return Ok("locked");
    }
    if tree.branch != branch(id) || !valid_oid(&tree.head) {
        return Ok("branchChanged");
    }
    let admin = admin_dir(&tree.path, common)?;
    if [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-apply",
        "rebase-merge",
        "sequencer",
        "BISECT_LOG",
    ]
    .iter()
    .any(|entry| admin.join(entry).exists())
    {
        return Ok("operation");
    }
    let changes = crate::git_panel::text(
        &tree.path,
        &[
            "-c",
            "core.fsmonitor=false",
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
            "--ignored=matching",
            "--ignore-submodules=none",
        ],
    )?;
    if changes.is_empty() {
        return Ok("clean");
    }
    let mut entries = changes.split('\0').filter(|entry| !entry.is_empty());
    if entries.clone().all(|entry| entry.starts_with("!! ")) {
        return Ok(
            if entries.all(|entry| {
                entry
                    .strip_prefix("!! ")
                    .is_some_and(|path| generated_directory(&tree.path, path))
            }) {
                "clean"
            } else {
                "ignored"
            },
        );
    }
    Ok("dirty")
}

fn candidates(
    project: &str,
    trees: Vec<Worktree>,
    common: &Path,
    target: Option<&Primary>,
    open: &[PathBuf],
    requested: &HashSet<String>,
    agents: &AgentState,
) -> Vec<Candidate> {
    let Some(main) = trees.first().map(|tree| PathBuf::from(&tree.path)) else {
        return Vec::new();
    };
    trees
        .into_iter()
        .skip(1)
        .filter_map(|tree| {
            let id = managed_id(&tree, &main, common)?;
            let state = match status(&tree, &id, common, open, requested, agents) {
                Ok("clean") => match target {
                    Some(target) if integrated(project, &tree.head, target) => "integrated",
                    Some(_) => "pending",
                    None => "unknownBase",
                },
                Ok(state) => state,
                Err(_) => "unavailable",
            };
            let view = ManagedWorktree {
                id,
                path: tree.path.clone(),
                branch: tree.branch.clone(),
                base: target.map(|t| t.name.clone()),
                status: state,
            };
            Some(Candidate { tree, view })
        })
        .collect()
}

fn normalize_open(paths: Vec<String>) -> Vec<PathBuf> {
    paths
        .iter()
        .filter_map(|path| canonical(Path::new(path)).ok())
        .collect()
}

#[command]
pub async fn worktree_list(
    core: Core,
    project: String,
    open_paths: Vec<String>,
) -> Result<Vec<ManagedWorktree>, String> {
    let root = core.data_dir()?;
    let agents = core.agents().clone();
    crate::runtime::spawn_blocking(move || {
        let open = normalize_open(open_paths);
        let requested = project_requests::active_worktree_requests(&root)?;
        with_repo_lock(&project, || {
            let trees = registered(&project)?;
            if trees.len() <= 1 {
                return Ok(Vec::new());
            }
            Ok(candidates(
                &project,
                trees,
                &common_dir(&project)?,
                primary(&project, false).as_ref(),
                &open,
                &requested,
                &agents,
            )
            .into_iter()
            .map(|candidate| candidate.view)
            .collect())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Default, Serialize)]
pub struct WorktreeCleanup {
    removed: Vec<String>,
    warnings: Vec<String>,
}

fn retire_branch(project: &str, id: &str, head: &str) -> Result<(), String> {
    let branch = branch(id).ok_or("No se identificó la rama administrada.")?;
    let reference = format!("refs/heads/{branch}");
    let marker = format!("{RETIRING}{id}");
    if registered(project)?
        .iter()
        .any(|tree| tree.branch.as_deref() == Some(&branch))
    {
        return Ok(());
    }
    if git(project, &["rev-parse", "--verify", &reference])
        .ok()
        .as_deref()
        == Some(head)
    {
        git(project, &["update-ref", "-d", &reference, head])?;
    }
    git(project, &["update-ref", "-d", &marker, head]).map(|_| ())
}

fn remove(project: &str, common: &Path, candidate: &Candidate) -> Result<(), String> {
    let tree = &candidate.tree;
    let path = Path::new(&tree.path);
    let head = git(&tree.path, &["rev-parse", "--verify", "HEAD"])?;
    let current = git(&tree.path, &["symbolic-ref", "--quiet", "HEAD"])?;
    if head != tree.head
        || Some(&current)
            != tree
                .branch
                .as_ref()
                .map(|name| format!("refs/heads/{name}"))
                .as_ref()
    {
        return Err("El commit o la rama del espacio cambió durante la comprobación.".into());
    }
    admin_dir(&tree.path, common)?;
    let marker = format!("{RETIRING}{}", candidate.view.id);
    git(project, &["update-ref", &marker, &head])?;
    if let Err(error) = git(project, &["worktree", "remove", "--", &tree.path]) {
        let _ = git(project, &["update-ref", "-d", &marker, &head]);
        return Err(error);
    }
    let deleted = retire_branch(project, &candidate.view.id, &head);
    if let Some(parent) = path.parent() {
        let grouped = parent
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.rsplit_once('-'))
            .is_some_and(|(_, hash)| {
                hash.len() == 12 && hash.bytes().all(|b| b.is_ascii_hexdigit())
            });
        if grouped {
            let _ = fs::remove_dir(parent);
        }
        let store = if grouped {
            parent.parent()
        } else {
            Some(parent)
        };
        if let (Some(store), Some(parent)) = (store, Path::new(project).parent()) {
            if let (Ok(store_path), Ok(parent)) = (canonical(store), canonical(parent)) {
                if store_path == parent.join(DIRECTORY) {
                    let _ = fs::remove_dir(store);
                }
            }
        }
    }
    deleted.map_err(|e| format!("Espacio liberado. No se pudo retirar su rama local: {e}"))
}

fn cleanup_project(
    project: &str,
    root: &Path,
    open: &[PathBuf],
    agents: &AgentState,
    github: bool,
    result: &mut WorktreeCleanup,
) -> Result<(), String> {
    with_repo_lock(project, || {
        let trees = registered(project)?;
        let project = trees
            .first()
            .map(|entry| entry.path.as_str())
            .unwrap_or(project)
            .to_owned();
        let project = project.as_str();
        let retired = git(
            project,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                RETIRING,
            ],
        )?;
        for entry in retired
            .lines()
            .filter_map(|line| line.strip_prefix(RETIRING)?.split_once(' '))
        {
            if key(entry.0).is_some() && valid_oid(entry.1) {
                if let Err(error) = retire_branch(project, entry.0, entry.1) {
                    result.warnings.push(error);
                }
            }
        }
        if trees.len() <= 1 {
            return Ok(());
        }
        let common = common_dir(project)?;
        let requested = project_requests::active_worktree_requests(root)?;
        let cached = primary(project, false);
        let mut candidates = candidates(
            project,
            trees,
            &common,
            cached.as_ref(),
            open,
            &requested,
            agents,
        );
        if !candidates
            .iter()
            .any(|item| matches!(item.view.status, "pending" | "integrated" | "unknownBase"))
        {
            return Ok(());
        }
        let discovered = cached.is_none();
        let Some(target) = cached.or_else(|| primary(project, true)) else {
            return Ok(());
        };
        for entry in candidates
            .iter_mut()
            .filter(|entry| entry.view.status == "unknownBase")
        {
            entry.view.status = if integrated(project, &entry.tree.head, &target) {
                "integrated"
            } else {
                "pending"
            };
        }
        if candidates.iter().any(|item| item.view.status == "pending") {
            if let Some(remote) = &target.remote {
                let refspec = format!(
                    "+refs/heads/{}:refs/remotes/{remote}/{}",
                    target.name, target.name
                );
                let fetched = run_git(
                    project,
                    &[
                        "-c",
                        "credential.interactive=never",
                        "fetch",
                        "--no-tags",
                        "--no-recurse-submodules",
                        "--",
                        remote,
                        &refspec,
                    ],
                    Duration::from_secs(12),
                );
                if discovered && fetched.is_ok() {
                    let _ = git(
                        project,
                        &[
                            "symbolic-ref",
                            &format!("refs/remotes/{remote}/HEAD"),
                            &format!("refs/remotes/{remote}/{}", target.name),
                        ],
                    );
                }
            }
        }
        for candidate in candidates
            .into_iter()
            .filter(|item| matches!(item.view.status, "pending" | "integrated"))
        {
            let tree = &candidate.tree;
            let confirmed = integrated(project, &tree.head, &target)
                || github
                    && target.remote.as_ref().is_some_and(|remote| {
                        crate::github_panel::merged_worktree(
                            project,
                            remote,
                            tree.branch.as_deref().unwrap_or(""),
                            &target.name,
                            &tree.head,
                        )
                    });
            if !confirmed {
                continue;
            }
            let _guard = workspace_lock()?;
            let current = project_requests::active_worktree_requests(root)?;
            if status(tree, &candidate.view.id, &common, open, &current, agents).ok()
                != Some("clean")
            {
                continue;
            }
            let removed = remove(project, &common, &candidate);
            if !Path::new(&tree.path).exists() {
                result.removed.push(candidate.view.id);
            }
            if let Err(error) = removed {
                result.warnings.push(error);
            }
        }
        Ok(())
    })
}

#[command]
pub async fn worktree_cleanup(
    core: Core,
    projects: Vec<String>,
    open_paths: Vec<String>,
    github: bool,
) -> Result<WorktreeCleanup, String> {
    let root = core.data_dir()?;
    let agents = core.agents().clone();
    crate::runtime::spawn_blocking(move || {
        let open = normalize_open(open_paths);
        let mut result = WorktreeCleanup::default();
        let mut repos = HashSet::new();
        for project in projects {
            let Ok(common) = common_dir(&project) else {
                continue;
            };
            if repos.insert(common) {
                if let Err(error) =
                    cleanup_project(&project, &root, &open, &agents, github, &mut result)
                {
                    result.warnings.push(error);
                }
            }
        }
        if !result.removed.is_empty() {
            if let Err(error) = project_requests::clear_worktree_paths(&root, &result.removed) {
                result.warnings.push(error);
            }
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[command]
pub async fn worktree_directory_available(path: String) -> bool {
    crate::runtime::spawn_blocking(move || {
        Path::new(&path).is_absolute() && Path::new(&path).is_dir()
    })
    .await
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        top: PathBuf,
        repo: String,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir();
            let key = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let top = dir.join(format!("trex-worktree-test-{}-{key}", std::process::id()));
            let repo = top.join("source");
            fs::create_dir_all(&repo).unwrap();
            let repo = repo.to_string_lossy().into_owned();
            git(&repo, &["init", "-q", "-b", "main"]).unwrap();
            git(&repo, &["config", "user.name", "Trex fixture"]).unwrap();
            git(&repo, &["config", "user.email", "trex@example.test"]).unwrap();
            fs::write(Path::new(&repo).join("base.txt"), "base\n").unwrap();
            git(&repo, &["add", "."]).unwrap();
            git(&repo, &["commit", "-qm", "base"]).unwrap();
            Self { top, repo }
        }

        fn clean(&self, open: &[PathBuf]) -> WorktreeCleanup {
            let mut result = WorktreeCleanup::default();
            cleanup_project(
                &self.repo,
                &self.top.join("state"),
                open,
                &AgentState::default(),
                false,
                &mut result,
            )
            .unwrap();
            assert!(result.warnings.is_empty(), "{:?}", result.warnings);
            result
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            if canonical(&self.top).is_ok_and(|path| {
                canonical(&std::env::temp_dir())
                    .is_ok_and(|temp| path.parent() == Some(temp.as_path()))
            }) {
                let _ = fs::remove_dir_all(&self.top);
            }
        }
    }

    #[test]
    fn closes_only_managed_clean_worktrees_integrated_into_primary() {
        let f = Fixture::new();
        let path = crate::git::chat_worktree(&f.repo, "q-0a", None).unwrap();
        let outside = f.top.join("unmanaged");
        git(
            &f.repo,
            &[
                "worktree",
                "add",
                "-qb",
                "user/wip",
                outside.to_str().unwrap(),
            ],
        )
        .unwrap();
        fs::write(Path::new(&path).join("done.txt"), "completed\n").unwrap();
        git(&path, &["add", "--", "done.txt"]).unwrap();
        git(&path, &["commit", "-qm", "change"]).unwrap();
        git(&f.repo, &["branch", "release", "trex/chat-0a"]).unwrap();
        assert!(f.clean(&[]).removed.is_empty());
        git(&f.repo, &["merge", "--ff-only", "trex/chat-0a"]).unwrap();
        assert!(f
            .clean(&[canonical(Path::new(&path)).unwrap()])
            .removed
            .is_empty());
        let draft = Path::new(&path).join("draft.txt");
        fs::write(&draft, "unfinished\n").unwrap();
        assert!(f.clean(&[]).removed.is_empty());
        assert!(draft.is_file());
        fs::remove_file(draft).unwrap();
        assert_eq!(f.clean(&[]).removed, ["q-0a"]);
        assert!(!Path::new(&path).exists());
        assert!(!exists_ref(&f.repo, "refs/heads/trex/chat-0a"));
        assert!(outside.is_dir());
        assert!(Path::new(&f.repo).join("done.txt").is_file());
        assert!(!f.top.join(DIRECTORY).exists());
    }

    #[test]
    fn reuses_the_registered_location_and_protects_ignored_local_data() {
        let f = Fixture::new();
        let repo = Path::new(&f.repo);
        fs::write(repo.join(".gitignore"), ".env\nnode_modules/\n").unwrap();
        fs::write(repo.join("package.json"), "{}\n").unwrap();
        fs::write(repo.join("package-lock.json"), "{}\n").unwrap();
        git(&f.repo, &["add", "."]).unwrap();
        git(&f.repo, &["commit", "-qm", "manifest"]).unwrap();
        let chosen = f.top.join("chosen");
        let path = crate::git::chat_worktree(&f.repo, "q-0b", chosen.to_str()).unwrap();
        assert!(canonical(Path::new(&path))
            .unwrap()
            .starts_with(canonical(&chosen).unwrap()));
        let unused = f.top.join("unused");
        assert_eq!(crate::git::chat_worktree(&f.repo, "q-0b", chosen.to_str()).unwrap(), path);
        fs::create_dir(&unused).unwrap();
        assert!(crate::git::chat_worktree(&f.repo, "q-0b", unused.to_str()).is_err());
        assert!(fs::read_dir(&unused).unwrap().next().is_none());
        assert!(Path::new(&path).is_dir());
        assert!(crate::git::chat_worktree(&f.repo, "q-0c", repo.join("inside").to_str()).is_err());
        assert!(!repo.join("inside").exists());
        let ignored = Path::new(&path).join(".env");
        fs::write(&ignored, "LOCAL=fixture\n").unwrap();
        let modules = Path::new(&path).join("node_modules");
        fs::create_dir(&modules).unwrap();
        fs::write(modules.join("fixture"), "generated\n").unwrap();
        assert!(f.clean(&[]).removed.is_empty());
        assert!(ignored.is_file());
        fs::remove_file(ignored).unwrap();
        assert_eq!(f.clean(&[]).removed, ["q-0b"]);
        assert!(fs::read_dir(&chosen).unwrap().next().is_none());
    }

    #[test]
    fn waits_for_the_actual_remote_default_branch_when_main_is_another_branch() {
        let f = Fixture::new();
        let origin = f.top.join("upstream");
        fs::create_dir(&origin).unwrap();
        git(
            origin.to_str().unwrap(),
            &["init", "--bare", "-q", "-b", "trunk"],
        )
        .unwrap();
        git(
            &f.repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        )
        .unwrap();
        git(&f.repo, &["push", "-q", "origin", "main:trunk"]).unwrap();
        let path = crate::git::chat_worktree(&f.repo, "q-0d", None).unwrap();
        fs::write(Path::new(&path).join("change.txt"), "new\n").unwrap();
        git(&path, &["add", "."]).unwrap();
        git(&path, &["commit", "-qm", "change"]).unwrap();
        git(&f.repo, &["merge", "--ff-only", "trex/chat-0d"]).unwrap();
        assert!(f.clean(&[]).removed.is_empty());
        assert!(Path::new(&path).is_dir());
        assert_eq!(primary(&f.repo, false).unwrap().name, "trunk");
        git(&f.repo, &["push", "-q", "origin", "main:trunk"]).unwrap();
        assert_eq!(f.clean(&[]).removed, ["q-0d"]);
    }

    #[test]
    fn retries_removing_a_managed_branch_after_its_worktree_is_gone() {
        let f = Fixture::new();
        let path = crate::git::chat_worktree(&f.repo, "q-0e", None).unwrap();
        let lock = Path::new(&f.repo).join(".git/refs/heads/trex/chat-0e.lock");
        fs::write(&lock, "fixture lock").unwrap();
        let mut result = WorktreeCleanup::default();
        cleanup_project(
            &f.repo,
            &f.top.join("state"),
            &[],
            &AgentState::default(),
            false,
            &mut result,
        )
        .unwrap();
        assert_eq!(result.removed, ["q-0e"]);
        assert_eq!(result.warnings.len(), 1);
        assert!(!Path::new(&path).exists());
        assert!(exists_ref(&f.repo, "refs/heads/trex/chat-0e"));
        assert!(exists_ref(&f.repo, "refs/trex/worktree-cleanup/q-0e"));
        fs::remove_file(lock).unwrap();
        assert!(f.clean(&[]).removed.is_empty());
        assert!(!exists_ref(&f.repo, "refs/heads/trex/chat-0e"));
        assert!(!exists_ref(&f.repo, "refs/trex/worktree-cleanup/q-0e"));
    }
}
