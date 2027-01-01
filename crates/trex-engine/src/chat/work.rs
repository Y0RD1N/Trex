//! Archivos editados en una respuesta. Si el asistente da el diff neto del turno, manda ese.
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::chat::content::{diff_stats, input_diff_whole};
use crate::chat::describe::relative_path;
use crate::chat::format::compare_text;
use crate::chat::state::{ChangeStats, ChatItem, DiffKind, DiffLine, ToolItem, ToolStatus};
use crate::json::{record, Fields, Json};

const EDIT_TOOLS: [&str; 6] = ["Edit", "MultiEdit", "Write", "Delete", "Move", "NotebookEdit"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind { Modified, Added, Deleted, Renamed }

impl ChangeKind {
    pub fn label(self) -> &'static str { match self { Self::Modified => "Modificado", Self::Added => "Creado", Self::Deleted => "Eliminado", Self::Renamed => "Renombrado" } }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile { pub path: String, pub previous: Option<String>, pub kind: ChangeKind, pub added: usize, pub removed: usize, pub diff: Vec<DiffLine> }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkSummary { pub files: Vec<ChangedFile>, pub added: usize, pub removed: usize }

/// Una carpeta o un archivo del árbol de cambios. `file` es su sitio en [`WorkSummary::files`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeNode { pub name: String, pub path: String, pub added: usize, pub removed: usize, pub files: usize, pub file: Option<usize>, pub children: Vec<ChangeNode> }

fn normalize(path: &str, cwd: &str) -> String {
    let path = relative_path(&path.replace('\\', "/"), cwd);
    path.strip_prefix("./").map(str::to_string).unwrap_or(path)
}

fn windows(cwd: &str) -> bool { matches!(cwd.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic()) }

fn tool_file(tool: &ToolItem, name: &str, input: &Json, patch: Option<&Vec<DiffLine>>, stats: Option<ChangeStats>, cwd: &str) -> Option<ChangedFile> {
    if tool.status != ToolStatus::Done || !EDIT_TOOLS.contains(&name) { return None; }
    let original = [input.text("file_path"), input.text("notebook_path")].into_iter().find(|path| !path.is_empty())?;
    let destination = input.text("destination");
    let diff = patch.cloned().or_else(|| input_diff_whole(name, input)).unwrap_or_default();
    let stats = stats.unwrap_or_else(|| diff_stats(Some(&diff)));
    let renamed = !destination.is_empty();
    let kind = if renamed { ChangeKind::Renamed } else if input.text("changeKind") == "add" { ChangeKind::Added } else if name == "Delete" { ChangeKind::Deleted } else { ChangeKind::Modified };
    Some(ChangedFile { path: normalize(if renamed { destination } else { original }, cwd), previous: renamed.then(|| normalize(original, cwd)), kind, added: stats.added, removed: stats.removed, diff })
}

/// Rutas entrecomilladas por Git, incluidas sus secuencias octales UTF-8.
fn git_path(value: &str) -> String {
    let Some(inner) = value.strip_prefix('"') else { return value.into() };
    let inner = inner.strip_suffix('"').unwrap_or(inner).as_bytes();
    let (mut bytes, mut at) = (Vec::with_capacity(inner.len()), 0);
    while at < inner.len() {
        if inner[at] != b'\\' { bytes.push(inner[at]); at += 1; continue; }
        let octal = inner.get(at + 1..at + 4).filter(|digits| digits.iter().all(|digit| (b'0'..=b'7').contains(digit))).and_then(|digits| std::str::from_utf8(digits).ok()).and_then(|digits| u16::from_str_radix(digits, 8).ok());
        if let Some(byte) = octal { bytes.push(byte as u8); at += 4; continue; }
        if let Some(escaped) = inner.get(at + 1) { bytes.push(match escaped { b'n' => b'\n', b't' => b'\t', b'r' => b'\r', other => *other }); }
        at += 2;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// La segunda ruta de `a/uno b/dos`, con o sin comillas.
fn second_path(paths: &str) -> Option<String> {
    let quoted = |text: &str| { let mut escaped = false; text.char_indices().skip(1).find(|(_, letter)| { let end = *letter == '"' && !escaped; escaped = *letter == '\\' && !escaped; end }).map(|(at, _)| at + 1) };
    let rest = if paths.starts_with('"') { paths.get(quoted(paths)?..)?.strip_prefix(' ')? } else {
        if !paths.starts_with("a/") { return None; }
        [" \"", " b/"].iter().filter_map(|mark| paths.find(mark)).min().map(|at| &paths[at + 1..])?
    };
    let path = git_path(rest);
    Some(path.strip_prefix("b/").map(str::to_string).unwrap_or(path)).filter(|path| !path.is_empty())
}

/// El diff de Codex abarca el turno entero, sin sumar dos veces las ediciones de un archivo.
pub fn files_from_diff(raw: &str, cwd: &str) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = Vec::new();
    let (mut open, mut in_hunk) = (false, false);
    for line in raw.lines() {
        if let Some(paths) = line.strip_prefix("diff --git ") {
            let path = second_path(paths);
            (open, in_hunk) = (path.is_some(), false);
            files.extend(path.map(|path| ChangedFile { path: normalize(&path, cwd), previous: None, kind: ChangeKind::Modified, added: 0, removed: 0, diff: Vec::new() }));
            continue;
        }
        let Some(file) = files.last_mut().filter(|_| open) else { continue };
        if line.starts_with("new file mode") { file.kind = ChangeKind::Added; }
        else if line.starts_with("deleted file mode") { file.kind = ChangeKind::Deleted; }
        else if let Some(from) = line.strip_prefix("rename from ") { (file.kind, file.previous) = (ChangeKind::Renamed, Some(git_path(from))); }
        else if let Some(to) = line.strip_prefix("rename to ") { file.path = normalize(&git_path(to), cwd); }
        else if line.starts_with("@@") {
            if in_hunk { file.diff.push(DiffLine::new(DiffKind::Gap, "…")); }
            in_hunk = true;
        } else if in_hunk {
            let kind = match line.as_bytes().first() { Some(b'+') => DiffKind::Add, Some(b'-') => DiffKind::Del, Some(b' ') => DiffKind::Ctx, _ => continue };
            file.diff.push(DiffLine::new(kind, &line[1..]));
            match kind { DiffKind::Add => file.added += 1, DiffKind::Del => file.removed += 1, _ => {} }
        }
    }
    files
}

pub fn summarize_work(items: &[ChatItem], cwd: &str, raw: Option<&str>) -> WorkSummary {
    let net = raw.map(|raw| files_from_diff(raw, cwd)).unwrap_or_default();
    let mut files = if raw == Some("") { Vec::new() } else if !net.is_empty() { net } else { edited(items, cwd) };
    files.sort_by(|a, b| compare_natural(&a.path, &b.path));
    let (added, removed) = files.iter().fold((0, 0), |(added, removed), file| (added + file.added, removed + file.removed));
    WorkSummary { files, added, removed }
}

fn edited(items: &[ChatItem], cwd: &str) -> Vec<ChangedFile> {
    let (mut files, mut places): (Vec<ChangedFile>, HashMap<String, usize>) = Default::default();
    let mut add = |file: ChangedFile| {
        let key = if windows(cwd) { file.path.to_lowercase() } else { file.path.clone() };
        let Some(at) = places.get(&key) else { places.insert(key, files.len()); files.push(file); return };
        let before = &mut files[*at];
        let mut diff = std::mem::take(&mut before.diff);
        if !diff.is_empty() && !file.diff.is_empty() { diff.push(DiffLine::new(DiffKind::Gap, "…")); }
        diff.extend(file.diff);
        *before = ChangedFile { kind: if before.kind == ChangeKind::Added && file.kind != ChangeKind::Deleted { ChangeKind::Added } else { file.kind },
            added: before.added + file.added, removed: before.removed + file.removed, path: file.path, previous: file.previous, diff };
    };
    for tool in items.iter().filter_map(ChatItem::as_tool) {
        // Un parche de Trex CLI trae varios archivos.
        if tool.name == "TrexPatch" { for input in tool.input.list("files").iter().filter_map(record) { if let Some(file) = tool_file(tool, "Edit", input, None, tool.change_stats, cwd) { add(file); } } }
        else if let Some(file) = tool_file(tool, &tool.name, &tool.input, tool.patch.as_ref(), tool.change_stats, cwd) { add(file); }
    }
    files
}

/// Dónde empieza lo que resume cada cierre de respuesta: cada resumen es de su turno, también al recuperar el historial.
pub fn turn_starts(items: &[ChatItem], history: usize) -> HashMap<usize, usize> {
    let (mut starts, mut start) = (HashMap::new(), 0);
    for (index, item) in items.iter().enumerate() {
        if index == history { start = index; }
        if matches!(item, ChatItem::Turn(_)) { starts.insert(index, start); start = index + 1; }
    }
    starts
}

/// Los archivos en su árbol de carpetas; las carpetas van antes.
pub fn change_tree(files: &[ChangedFile]) -> Vec<ChangeNode> {
    let mut roots = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let parts: Vec<&str> = file.path.split('/').filter(|part| !part.is_empty()).collect();
        plant(&mut roots, &parts, "", index, file);
    }
    sort(&mut roots);
    roots
}

fn plant(nodes: &mut Vec<ChangeNode>, parts: &[&str], folder: &str, index: usize, file: &ChangedFile) {
    let Some((name, rest)) = parts.split_first() else { return };
    let path = if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
    let at = nodes.iter().position(|node| node.path == path).unwrap_or_else(|| { nodes.push(ChangeNode { name: name.to_string(), path: path.clone(), ..Default::default() }); nodes.len() - 1 });
    let node = &mut nodes[at];
    (node.added, node.removed, node.files) = (node.added + file.added, node.removed + file.removed, node.files + 1);
    if rest.is_empty() { node.file = Some(index); } else { plant(&mut node.children, rest, &path, index, file); }
}

fn sort(nodes: &mut [ChangeNode]) {
    nodes.sort_by(|a, b| a.file.is_some().cmp(&b.file.is_some()).then_with(|| compare_natural(&a.name, &b.name)));
    for node in nodes { sort(&mut node.children); }
}

/// Como [`compare_text`], pero `paso 9` va antes que `paso 10`.
pub fn compare_natural(a: &str, b: &str) -> Ordering {
    fn part(text: &str) -> (&str, &str) {
        let digit = text.starts_with(|letter: char| letter.is_ascii_digit());
        text.split_at(text.find(|letter: char| letter.is_ascii_digit() != digit).unwrap_or(text.len()))
    }
    let (mut left, mut right) = (a, b);
    while !left.is_empty() && !right.is_empty() {
        let ((one, more), (other, rest)) = (part(left), part(right));
        let number = |text: &str| text.trim_start_matches('0').to_string();
        let order = if one.as_bytes()[0].is_ascii_digit() && other.as_bytes()[0].is_ascii_digit() { let (one, other) = (number(one), number(other)); one.len().cmp(&other.len()).then_with(|| one.cmp(&other)) } else { compare_text(one, other) };
        if order != Ordering::Equal { return order; }
        (left, right) = (more, rest);
    }
    left.len().cmp(&right.len()).then_with(|| a.cmp(b))
}

/// Lo que Git vio cambiar y el asistente no contó.
pub fn observed_only<'a>(summary: &WorkSummary, observed: &'a [String]) -> Vec<&'a str> {
    let known: HashSet<&str> = summary.files.iter().map(|file| file.path.as_str()).collect();
    observed.iter().map(String::as_str).filter(|path| !known.contains(path)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn item(value: Value) -> ChatItem { serde_json::from_value(value).unwrap() }
    fn edit(id: &str, path: &str, before: &str, after: &str) -> ChatItem { item(json!({ "kind": "tool", "id": id, "name": "Edit", "input": { "file_path": path, "old_string": before, "new_string": after }, "status": "done" })) }
    fn turn(id: &str) -> ChatItem { item(json!({ "kind": "turn", "id": id, "durationMs": 5 })) }

    #[test]
    fn a_turn_adds_up_what_it_did_to_each_file() {
        let items = [edit("a", "C:\\app\\src\\uno.ts", "a", "b\nc"), edit("b", "C:/app/SRC/uno.ts", "x", "y"), edit("c", "C:/app/src/dos.ts", "q", "z")];
        let work = summarize_work(&items, "C:\\app", None);
        assert_eq!(work.files.iter().map(|file| (file.path.as_str(), file.added, file.removed)).collect::<Vec<_>>(), [("src/dos.ts", 1, 1), ("SRC/uno.ts", 3, 2)], "en Windows las mayúsculas no separan archivos");
        assert_eq!((work.added, work.removed), (4, 3));
        assert_eq!(work.files[1].diff[3].kind, DiffKind::Gap);
        assert!(summarize_work(&items, "C:\\app", Some("")).files.is_empty(), "un diff neto vacío no anuncia ediciones que se deshicieron");
    }

    #[test]
    fn a_net_diff_wins_over_the_edits() {
        let diff = "diff --git a/src/one.ts b/src/one.ts\n--- a/src/one.ts\n+++ b/src/one.ts\n@@ -1 +1 @@\n-a\n+b\n@@ -9 +9 @@\n c\ndiff --git a/viejo.ts b/nuevo.ts\nrename from viejo.ts\nrename to nuevo.ts\ndiff --git \"a/caf\\303\\251.ts\" \"b/caf\\303\\251.ts\"\nnew file mode 100644\n@@ -0,0 +1 @@\n+hola";
        let work = summarize_work(&[edit("a", "/app/src/one.ts", "a\nb\nc", "d\ne\nf")], "/app", Some(diff));
        assert_eq!(work.files.iter().map(|file| (file.path.as_str(), file.kind, file.added, file.removed)).collect::<Vec<_>>(),
            [("café.ts", ChangeKind::Added, 1, 0), ("nuevo.ts", ChangeKind::Renamed, 0, 0), ("src/one.ts", ChangeKind::Modified, 1, 1)]);
        assert_eq!(work.files[1].previous.as_deref(), Some("viejo.ts"));
        assert_eq!(work.files[2].diff.len(), 4);
    }

    #[test]
    fn a_patch_of_several_files_counts_each_one() {
        let patch = item(json!({ "kind": "tool", "id": "p", "name": "TrexPatch", "status": "done", "input": { "files": [{ "file_path": "a.ts", "old_string": "1", "new_string": "2" }, { "file_path": "b.ts", "new_string": "3" }] } }));
        assert_eq!(summarize_work(&[patch], "/app", None).files.len(), 2);
    }

    #[test]
    fn each_summary_belongs_to_its_turn() {
        let items = [edit("h", "/a", "", "1"), edit("x", "/b", "", "1"), turn("uno"), edit("y", "/c", "", "1"), turn("dos")];
        assert_eq!(turn_starts(&items, 0), HashMap::from([(2, 0), (4, 3)]));
        assert_eq!(turn_starts(&items, 1)[&2], 1, "lo del historial sin cierre no es de este turno");
    }

    #[test]
    fn the_tree_puts_folders_first_and_counts_by_number() {
        let file = |path: &str| ChangedFile { path: path.into(), previous: None, kind: ChangeKind::Modified, added: 1, removed: 0, diff: Vec::new() };
        let tree = change_tree(&["b.ts", "src/paso 10.ts", "src/paso 9.ts", "src/x/y.ts"].map(file));
        assert_eq!(tree.iter().map(|node| (node.name.as_str(), node.files, node.added)).collect::<Vec<_>>(), [("src", 3, 3), ("b.ts", 1, 1)]);
        assert_eq!(tree[0].children.iter().map(|node| node.name.as_str()).collect::<Vec<_>>(), ["x", "paso 9.ts", "paso 10.ts"]);
        assert_eq!(tree[1].file, Some(0));
    }
}
