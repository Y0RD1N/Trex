//! El lanzador de proyectos, sin dibujar: une los proyectos de Trex con las subcarpetas de las carpetas elegidas en Ajustes y las
//! ordena según lo escrito. De `src/projectLauncher.ts`.
use std::cmp::Reverse;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use trex_engine::chat::format::compare_text;
use trex_engine::config::Project;

pub const MOST_ROOTS: usize = 20;
/// Filas que se pintan a la vez; el resto aparece al afinar la búsqueda.
pub const SHOWN: usize = 150;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Launcher {
    /// Carpetas cuyas subcarpetas directas se ofrecen como proyectos.
    pub roots: Vec<String>,
    /// Con qué perfil se abre el chat; vacío, el predeterminado.
    pub profile_id: String,
    /// Si el proyecto ya tiene un chat de ese asistente, se vuelve a él en vez de abrir otro.
    pub reuse_chat: bool,
}

/// Una subcarpeta de una carpeta elegida, como la da `list_project_folders`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Folder { pub name: String, pub path: String, pub root: String, pub git: bool, pub modified: Option<u64> }

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// La ruta normalizada: distingue la fila y evita repetirla.
    pub key: String,
    pub name: String,
    pub path: String,
    /// La carpeta elegida de la que sale; `None` si es un proyecto añadido a mano.
    pub root: Option<String>,
    /// El proyecto, si ya está en Trex.
    pub project: Option<String>,
    pub git: bool,
    /// Cuándo se abrió en Trex o se tocó la carpeta por última vez (ms).
    pub recent: u64,
}

/// La misma carpeta escrita de otra forma da la misma clave.
pub fn key(path: &str) -> String { path.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase() }

impl Launcher {
    /// Lo guardado en `projectLauncher`, sin carpetas repetidas ni valores que no lo son.
    pub fn read(raw: &Value) -> Self {
        let mut all = Self { roots: Vec::new(), profile_id: raw["profileId"].as_str().unwrap_or_default().into(), reuse_chat: raw["reuseChat"].as_bool().unwrap_or(true) };
        for root in raw["roots"].as_array().into_iter().flatten().filter_map(Value::as_str) { all.add(root); }
        all
    }

    /// Añade una carpeta. `false` si ya estaba, aunque se escribiera de otra forma, o si no caben más.
    pub fn add(&mut self, root: &str) -> bool {
        let (root, new) = (root.trim(), key(root));
        if new.is_empty() || self.roots.len() >= MOST_ROOTS || self.roots.iter().any(|root| key(root) == new) { return false; }
        self.roots.push(root.into());
        true
    }

    /// El perfil con el que se abre: el elegido si sigue existiendo o el predeterminado.
    pub fn profile<'a>(&'a self, mut profiles: impl Iterator<Item = &'a str>, usual: &'a str) -> &'a str {
        if !self.profile_id.is_empty() && profiles.any(|id| id == self.profile_id) { &self.profile_id } else { usual }
    }
}

/// Los proyectos de Trex y las subcarpetas, sin repetir la misma ruta.
pub fn candidates(projects: &[Project], folders: &[Folder]) -> Vec<Candidate> {
    let mut all: Vec<Candidate> = Vec::new();
    let mut places = std::collections::HashMap::new();
    for project in projects {
        let key = key(&project.path);
        if key.is_empty() || places.contains_key(&key) { continue; }
        places.insert(key.clone(), all.len());
        all.push(Candidate { key, name: project.name.clone(), path: project.path.clone(), root: None, project: Some(project.id.clone()), git: false, recent: project.last_opened_at.unwrap_or(project.created_at) });
    }
    for folder in folders {
        let key = key(&folder.path);
        if key.is_empty() { continue; }
        // Ya está en Trex: conserva su nombre y cuenta la fecha más reciente de las dos.
        if let Some(at) = places.get(&key) {
            let known: &mut Candidate = &mut all[*at];
            known.root.get_or_insert_with(|| folder.root.clone());
            (known.git, known.recent) = (folder.git, known.recent.max(folder.modified.unwrap_or(0)));
            continue;
        }
        places.insert(key.clone(), all.len());
        all.push(Candidate { key, name: folder.name.clone(), path: folder.path.clone(), root: Some(folder.root.clone()), project: None, git: folder.git, recent: folder.modified.unwrap_or(0) });
    }
    all
}

/// Sin mayúsculas ni tildes, para comparar.
fn plain(text: &str) -> String {
    text.to_lowercase().chars().filter(|letter| !('\u{300}'..='\u{36f}').contains(letter)).map(|letter| match letter {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'í' | 'ì' | 'î' | 'ï' => 'i', 'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o', 'ú' | 'ù' | 'û' | 'ü' => 'u', 'ñ' => 'n', 'ç' => 'c', other => other,
    }).collect()
}

fn parts(letter: char) -> bool { letter.is_whitespace() || matches!(letter, '-' | '_' | '.') }

/// Cuánto se parece a lo escrito; menos es mejor y `None` es que no casa: 0 el nombre exacto, 1 empieza igual, 2 empieza una
/// palabra, 3 lo contiene, 4 las letras en orden («trx» → trex), 5 solo casa la ruta.
pub fn score(name: &str, path: &str, query: &str) -> Option<u8> {
    let query = plain(query);
    let query = query.trim();
    let name = plain(name);
    if query.is_empty() || name == query { return Some(0); }
    if name.starts_with(query) { return Some(1); }
    if name.match_indices(query).any(|(at, _)| name[..at].chars().next_back().is_some_and(parts)) { return Some(2); }
    let words: Vec<&str> = query.split_whitespace().collect();
    if name.contains(query) || (words.len() > 1 && words.iter().all(|word| name.contains(word))) { return Some(3); }
    let mut letters = name.chars();
    let wanted: Vec<char> = query.chars().filter(|letter| !parts(*letter)).collect();
    if wanted.len() >= 2 && wanted.iter().all(|letter| letters.any(|other| other == *letter)) { return Some(4); }
    let path = plain(path);
    words.iter().all(|word| path.contains(word)).then_some(5)
}

/// Por parecido y, a igual parecido o sin nada escrito, por lo más reciente.
pub fn rank<'a>(all: &'a [Candidate], query: &str) -> Vec<&'a Candidate> {
    let mut found: Vec<(u8, &Candidate)> = all.iter().filter_map(|candidate| Some((score(&candidate.name, &candidate.path, query)?, candidate))).collect();
    found.sort_by(|(a, one), (b, two)| (a, Reverse(one.recent)).cmp(&(b, Reverse(two.recent))).then_with(|| compare_text(&one.name, &two.name)));
    found.into_iter().map(|(_, candidate)| candidate).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn it_is_born_without_folders_and_drops_the_repeated_and_the_invalid() {
        let usual = Launcher { roots: vec![], profile_id: String::new(), reuse_chat: true };
        for raw in [json!(null), json!("D:\\projects"), json!([]), json!(4), json!({})] { assert_eq!(Launcher::read(&raw), usual); }
        let raw = json!({ "roots": [" D:\\projects ", "d:/projects/", 7, "", "E:\\clientes"], "profileId": "codex-default", "reuseChat": false });
        let read = Launcher::read(&raw);
        assert_eq!(json!(read), json!({ "roots": ["D:\\projects", "E:\\clientes"], "profileId": "codex-default", "reuseChat": false }));
        let mut full = Launcher::read(&json!({ "roots": (0..MOST_ROOTS + 5).map(|at| format!("C:\\r{at}")).collect::<Vec<_>>() }));
        assert_eq!((full.roots.len(), full.add("C:\\otra")), (MOST_ROOTS, false));
    }

    #[test]
    fn the_same_folder_written_otherwise_is_not_added_twice() {
        let mut all = Launcher::read(&json!({ "roots": ["D:\\projects"] }));
        assert_eq!([all.add("d:/PROJECTS/"), all.add("   "), all.add(" E:\\clientes")], [false, false, true]);
        assert_eq!(all.roots, ["D:\\projects", "E:\\clientes"]);
    }

    #[test]
    fn the_chosen_profile_is_used_while_it_exists() {
        let with = |id: &str| Launcher::read(&json!({ "profileId": id }));
        for (chosen, used) in [("codex-default", "codex-default"), ("borrado", "claude-default"), ("", "claude-default")] {
            assert_eq!(with(chosen).profile(["claude-default", "codex-default"].into_iter(), "claude-default"), used);
        }
    }

    #[test]
    fn projects_and_folders_join_without_repeating_a_path() {
        let projects: Vec<Project> = [json!({ "id": "p1", "name": "Trex (app)", "path": "D:\\projects\\trex", "createdAt": 10, "lastOpenedAt": 500 }), json!({ "id": "p2", "name": "Suelto", "path": "C:\\otros\\suelto", "createdAt": 20, "lastOpenedAt": null })].map(|raw| serde_json::from_value(raw).unwrap()).into();
        let folder = |name: &str, path: &str, git, modified| Folder { name: name.into(), path: path.into(), root: "D:\\projects".into(), git, modified: Some(modified) };
        let all = candidates(&projects, &[folder("trex", "d:/projects/trex/", true, 900), folder("mangi", "D:\\projects\\mangi", false, 300)]);
        let seen: Vec<_> = all.iter().map(|one| (one.name.as_str(), one.project.as_deref(), one.root.is_some(), one.git, one.recent)).collect();
        assert_eq!(seen, [("Trex (app)", Some("p1"), true, true, 900), ("Suelto", Some("p2"), false, false, 20), ("mangi", None, true, false, 300)]);
    }

    #[test]
    fn what_looks_most_like_what_was_written_comes_first() {
        let one = |name: &str, recent, path: &str| Candidate { key: key(path), name: name.into(), path: path.into(), root: None, project: None, git: false, recent };
        let all = [("mi-trex", 5), ("trex-cli", 1), ("trex", 0), ("tierra-roja-ex", 9), ("contrexto", 3)].map(|(name, recent)| one(name, recent, &format!("D:\\projects\\{name}")));
        let all = [all.as_slice(), &[one("otro", 50, "D:\\trex\\otro")]].concat();
        let names = |query| rank(&all, query).iter().map(|one| one.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("trex"), ["trex", "trex-cli", "mi-trex", "contrexto", "tierra-roja-ex", "otro"]);
        assert_eq!(names(""), ["otro", "tierra-roja-ex", "mi-trex", "contrexto", "trex-cli", "trex"]);
        for (name, query, expected) in [("Árbol", "arbol", Some(0)), ("trex", "trx", Some(4)), ("trex", "tx", Some(4)), ("trex", "xt", None), ("mangi", "zzz", None), ("cliente app web", "web cliente", Some(3))] {
            assert_eq!(score(name, "", query), expected, "{name} · {query}");
        }
    }
}
