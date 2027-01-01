//! El repositorio de un proyecto tal como lo enseña el panel Git: cambios, historial, espacios de trabajo y los choques
//! de un parche. Solo lee lo que contesta el motor de Git; no ejecuta nada.
use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chat::{DiffKind, DiffLine};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineChanges { pub added: u64, pub removed: u64 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFile {
    pub path: String, pub original_path: Option<String>, pub status: String,
    pub staged: bool, pub untracked: bool, pub conflicted: bool,
    #[serde(default)] pub lines: Option<LineChanges>,
}

impl GitFile {
    pub fn label(&self) -> &'static str {
        if self.conflicted { "Conflicto" } else if self.untracked { "Nuevo" }
        else if self.status.contains('R') { "Renombrado" } else if self.status.contains('D') { "Eliminado" }
        else if self.status.contains('A') { "Añadido" } else { "Modificado" }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub root: String, pub branch: Option<String>, pub head: Option<String>, pub detached: bool, pub upstream: Option<String>,
    pub remote: Option<String>, pub remotes: Vec<String>, pub ahead: u64, pub behind: u64,
    pub files: Vec<GitFile>, pub total_files: usize, pub token: String,
    pub operation: Option<String>, pub remote_error: Option<String>, pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiff { pub files: Vec<GitFile>, pub patch: String, pub truncated: bool }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranch { pub name: String, pub reference: String, pub remote: bool, pub current: bool, pub upstream: Option<String> }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranches { pub current: Option<String>, pub detached: bool, pub branches: Vec<GitBranch> }

/// Las líneas de un parche, con la cabecera de cada bloque y sin las del archivo.
pub fn git_diff_rows(patch: &str) -> Vec<DiffLine> {
    let patch = patch.replace("\r\n", "\n");
    let mut rows: Vec<&str> = patch.split('\n').collect();
    if rows.last() == Some(&"") { rows.pop(); }
    let unified = rows.iter().any(|row| row.starts_with("@@"));
    let mut hunk = false;
    rows.into_iter().filter_map(|row| {
        if row.starts_with("diff --git") { hunk = false; return None; }
        if row.starts_with("@@") { hunk = true; return Some(DiffLine::new(DiffKind::Gap, row)); }
        if unified && !hunk { return None; }
        let kind = match row.as_bytes().first() { Some(b'+') => DiffKind::Add, Some(b'-') => DiffKind::Del, _ => DiffKind::Ctx };
        Some(DiffLine::new(kind, row.strip_prefix(['+', '-', ' ']).unwrap_or(row)))
    }).collect()
}

/// El nombre de cada archivo en una lista: solo el suyo, o la ruta entera cuando otro se llama igual.
pub fn short_names(paths: &[&str]) -> Vec<String> {
    let name = |path: &str| path.trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_string();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for path in paths { *seen.entry(name(path)).or_default() += 1; }
    paths.iter().map(|path| { let short = name(path); if seen[&short] > 1 { path.to_string() } else { short } }).collect()
}

// --- Historial --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GitRefKind { Head, Local, Remote }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRef { pub name: String, pub kind: GitRefKind }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommit { pub sha: String, pub parents: Vec<String>, pub author: String, pub date: String, pub subject: String, pub refs: Vec<GitRef> }

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHistory { pub commits: Vec<GitCommit>, pub has_more: bool }

pub const HISTORY_PAGE: usize = 100;
pub const HISTORY_LIMIT: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEdge { pub sha: String, pub from: usize, pub to: usize, pub start: usize, pub end: usize }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryNode { pub lane: usize, pub edges: Vec<HistoryEdge> }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryLayout { pub nodes: Vec<HistoryNode>, pub lanes: usize, pub positions: HashMap<String, usize> }

/// El carril de cada commit y las líneas hacia sus padres; un padre sin cargar llega hasta el final de la lista.
pub fn layout_git_history(commits: &[GitCommit]) -> HistoryLayout {
    #[derive(Default)]
    struct Lanes { pending: HashMap<String, usize>, taken: BTreeSet<usize>, count: usize }
    impl Lanes {
        fn reserve(&mut self, sha: &str) -> usize {
            let lane = (0..).find(|lane| !self.taken.contains(lane)).unwrap_or(0);
            self.hold(sha, lane);
            self.count = self.count.max(lane + 1);
            lane
        }
        fn hold(&mut self, sha: &str, lane: usize) { self.taken.insert(lane); self.pending.insert(sha.into(), lane); }
    }
    let positions: HashMap<String, usize> = commits.iter().enumerate().map(|(at, commit)| (commit.sha.clone(), at)).collect();
    let mut lanes = Lanes::default();
    let nodes = commits.iter().enumerate().map(|(from, commit)| {
        let lane = lanes.pending.get(&commit.sha).copied().unwrap_or_else(|| lanes.reserve(&commit.sha));
        lanes.pending.remove(&commit.sha);
        lanes.taken.remove(&lane);
        let edges = commit.parents.iter().enumerate().map(|(at, sha)| {
            let end = match lanes.pending.get(sha) {
                Some(end) => *end,
                None if at == 0 => { lanes.hold(sha, lane); lane }
                None => lanes.reserve(sha),
            };
            HistoryEdge { sha: sha.clone(), from, to: positions.get(sha).copied().unwrap_or(commits.len()), start: lane, end }
        }).collect();
        HistoryNode { lane, edges }
    }).collect();
    HistoryLayout { nodes, lanes: lanes.count, positions }
}

// --- Espacios de trabajo ----------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedWorktree { pub id: String, pub path: String, pub branch: Option<String>, pub base: Option<String>, pub status: String }

impl ManagedWorktree {
    pub fn label(&self) -> &'static str {
        match self.status.as_str() {
            "active" => "En uso", "locked" => "Protegido en Git", "branchChanged" => "Rama cambiada",
            "operation" => "Operación Git en curso", "ignored" => "Archivos ignorados en disco", "dirty" => "Cambios locales",
            "integrated" => "Listo para limpiar", "pending" => "Pendiente de integrar",
            "unknownBase" => "Rama principal sin identificar", _ => "No se pudo comprobar",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCleanup { pub removed: Vec<String>, pub warnings: Vec<String> }

// --- Parches que no encajan --------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditConflict { pub path: String, pub preview: String, pub truncated: bool }

/// Los archivos que un parche no pudo cambiar porque el disco ya no era el que esperaba.
pub fn parse_edit_conflict(output: Option<&str>) -> Vec<EditConflict> {
    // Casi ninguna herramienta falla así: no se interpreta su salida si no lo menciona.
    let Some(output) = output.filter(|output| output.contains("editConflict")) else { return Vec::new() };
    let Ok(output) = serde_json::from_str::<Value>(output) else { return Vec::new() };
    output["editConflict"].as_array().into_iter().flatten().take(32).filter_map(|row| Some(EditConflict {
        path: row["path"].as_str().filter(|path| !path.is_empty())?.into(),
        preview: row["preview"].as_str()?.into(),
        truncated: row["truncated"] == true,
    })).collect()
}

/// Los tres lados de un choque, con su nombre en lugar de las marcas de Git.
pub fn conflict_preview(value: &str) -> String {
    let lines: Vec<&str> = value.split('\n').map(|line| {
        if line.starts_with("<<<<<<<<<<< ") { "── Versión en disco ──" }
        else if line.starts_with("||||||||||| ") { "── Versión base ──" }
        else if line.trim_end() == "===========" { "── Parche propuesto ──" }
        else if line.starts_with(">>>>>>>>>>> ") { "" }
        else { line }
    }).collect();
    lines.join("\n").trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn commit(sha: &str, parents: &[&str]) -> GitCommit {
        GitCommit { sha: sha.into(), parents: parents.iter().map(|sha| sha.to_string()).collect(), author: String::new(), date: String::new(), subject: String::new(), refs: vec![] }
    }

    #[test]
    fn a_merge_draws_its_diverging_and_converging_lines() {
        let drawn = layout_git_history(&[commit("merge", &["main", "feature"]), commit("feature", &["root"]), commit("main", &["root"]), commit("root", &[])]);
        assert_eq!(drawn.lanes, 2);
        assert_eq!(drawn.nodes.iter().map(|node| node.lane).collect::<Vec<_>>(), [0, 1, 0, 1]);
        assert_eq!(drawn.nodes[0].edges, [
            HistoryEdge { sha: "main".into(), from: 0, to: 2, start: 0, end: 0 },
            HistoryEdge { sha: "feature".into(), from: 0, to: 1, start: 0, end: 1 },
        ]);
        assert_eq!(drawn.nodes[2].edges[0].end, drawn.nodes[3].lane);
        assert_eq!(drawn.positions["feature"], 1);
    }

    #[test]
    fn a_parent_beyond_the_loaded_rows_keeps_its_lane() {
        let drawn = layout_git_history(&[commit("left", &["outside"]), commit("right", &["outside"])]);
        assert_eq!(drawn.nodes[0].edges[0].to, 2);
        assert_eq!(drawn.nodes[1].edges[0].end, drawn.nodes[0].edges[0].end);
        assert_ne!(drawn.nodes[1].lane, drawn.nodes[0].lane);
    }

    #[test]
    fn a_patch_keeps_its_hunks_and_drops_the_file_headers() {
        let rows = git_diff_rows("diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ fn a()\n uno\r\n-dos\n+tres\n\\ No newline at end of file\n");
        let seen: Vec<_> = rows.iter().map(|row| (row.kind, row.text.as_str())).collect();
        assert_eq!(seen, [(DiffKind::Gap, "@@ -1,2 +1,2 @@ fn a()"), (DiffKind::Ctx, "uno"), (DiffKind::Del, "dos"), (DiffKind::Add, "tres"), (DiffKind::Ctx, "\\ No newline at end of file")]);
        assert_eq!(git_diff_rows("+nuevo\n").len(), 1);
    }

    #[test]
    fn files_are_named_by_what_happened_to_them() {
        let file = |status: &str| GitFile { path: "a".into(), original_path: None, status: status.into(), staged: false, untracked: status == "??", conflicted: status == "UU", lines: None };
        assert_eq!(["UU", "??", "R ", " D", "A ", " M"].map(|status| file(status).label()), ["Conflicto", "Nuevo", "Renombrado", "Eliminado", "Añadido", "Modificado"]);
        assert_eq!(short_names(&["src/a.rs", "docs/a.rs", "src/b.rs"]), ["src/a.rs", "docs/a.rs", "b.rs"]);
    }

    #[test]
    fn a_patch_that_does_not_fit_tells_both_versions() {
        let output = json!({ "editConflict": [{ "path": "a.rs", "preview": "<<<<<<<<<<< disk\nuno\n===========\ndos\n>>>>>>>>>>> patch\n", "truncated": true }, { "path": "" }, 3] }).to_string();
        let found = parse_edit_conflict(Some(&output));
        assert_eq!(found.len(), 1);
        assert!(found[0].truncated);
        assert_eq!(conflict_preview(&found[0].preview), "── Versión en disco ──\nuno\n── Parche propuesto ──\ndos");
        assert!(parse_edit_conflict(Some("editConflict: no es JSON")).is_empty());
        assert!(parse_edit_conflict(None).is_empty());
    }
}
