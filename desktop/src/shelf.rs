//! Qué proyectos se ven y en qué orden, sin dibujar: el filtro, las secciones y la búsqueda.
//! De `src/{projectFilter,sidebarGroups,general}.ts`.
use std::collections::HashSet;

use serde_json::{json, Value};
use trex_engine::config::Project;
use trex_protocol::SessionStatus;

use crate::far;
use crate::home::{Home, Open};

/// El espacio de los chats que no son de ningún proyecto (`general::ID` en `crates/trex-core/src/general.rs`).
pub const GENERAL_ID: &str = "trex-general";

/// Sin mayúsculas ni tildes, para buscar.
pub fn fold(text: &str) -> String {
    text.to_lowercase().chars().filter(|letter| !('\u{300}'..='\u{36f}').contains(letter)).map(|letter| match letter {
        'á' | 'à' | 'â' | 'ä' | 'ã' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o', 'ú' | 'ù' | 'û' | 'ü' => 'u', 'ñ' => 'n', 'ç' => 'c', letter => letter,
    }).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode { #[default] All, Favorites, Selected }

/// Solo decide qué se enseña: los chats de lo que no se ve siguen abiertos.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter { pub mode: Mode, pub chosen: Vec<String> }

impl Filter {
    pub fn read(raw: Option<&Value>) -> Self {
        let raw = raw.unwrap_or(&Value::Null);
        let mode = match raw["mode"].as_str() { Some("favorites") => Mode::Favorites, Some("selected") => Mode::Selected, _ => Mode::All };
        Self { mode, chosen: raw["projectIds"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect() }
    }

    pub fn value(&self) -> Value { json!({ "mode": match self.mode { Mode::All => "all", Mode::Favorites => "favorites", Mode::Selected => "selected" }, "projectIds": self.chosen }) }

    pub fn shows(&self, project: &Project) -> bool {
        match self.mode { Mode::All => true, Mode::Favorites => project.favorite, Mode::Selected => self.chosen.contains(&project.id) }
    }

    /// Lo que se acaba de añadir se tiene que ver.
    pub fn include(&mut self, project: &str) {
        match self.mode {
            Mode::All => {}
            Mode::Favorites => self.mode = Mode::All,
            Mode::Selected => if !self.chosen.iter().any(|id| id == project) { self.chosen.push(project.into()); }
        }
    }

    /// Al pasar a «Elegir» sin nada elegido se empieza por el proyecto en el que se está.
    pub fn choose(&mut self, mode: Mode, projects: &[&Project], here: Option<&str>) {
        if mode == Mode::Selected && self.mode != mode && !projects.iter().any(|project| self.chosen.contains(&project.id)) {
            self.chosen = projects.iter().find(|project| Some(project.id.as_str()) == here).or(projects.first()).map(|project| vec![project.id.clone()]).unwrap_or_default();
        }
        self.mode = mode;
    }

    /// Cómo se llama la vista que deja.
    pub fn label<'a>(&self, shown: &[&'a Project]) -> &'a str {
        match self.mode { Mode::All => "Proyectos", Mode::Favorites => "Favoritos", Mode::Selected => match shown { [one] => one.name.as_str(), _ => "Mi selección" } }
    }
}

/// Si es el General de este equipo o el de otro: cada servidor tiene el suyo.
pub fn is_general(id: &str) -> bool { far::bare(id) == GENERAL_ID }

/// Los proyectos de la persona en este equipo, sin General.
pub fn own(home: &Home) -> Vec<&Project> { home.projects.iter().filter(|project| project.id != GENERAL_ID && far::server_of(&project.id).is_none()).collect() }

/// Los de un servidor de otro equipo, con su General si tiene algo abierto o si no hay nada más.
pub fn theirs<'a>(home: &'a Home, key: &str) -> Vec<&'a Project> {
    let all: Vec<&Project> = home.projects.iter().filter(|project| far::server_of(&project.id) == Some(key)).collect();
    let alone = all.len() < 2;
    all.into_iter().filter(|project| alone || !is_general(&project.id) || home.of_project(&project.id).next().is_some()).collect()
}

/// Primero los favoritos; dentro de cada grupo, en el orden que les dio la persona.
pub fn sections<'a>(projects: &[&'a Project]) -> Vec<(&'static str, Vec<&'a Project>)> {
    let (favorites, others): (Vec<_>, Vec<_>) = projects.iter().copied().partition(|project| project.favorite);
    [("Favoritos", favorites), ("Proyectos", others)].into_iter().filter(|(_, projects)| !projects.is_empty()).collect()
}

/// Los chats de un proyecto que encajan con lo buscado: todos si encaja el proyecto.
pub fn found<'a>(home: &'a Home, project: &'a Project, sought: &str) -> (bool, Vec<&'a Open>) {
    let named = fold(&project.name).contains(sought) || !is_general(&project.id) && fold(far::bare(&project.path)).contains(sought);
    (named, home.of_project(&project.id).filter(|chat| named || fold(&chat.title).contains(sought)).collect())
}

/// Lo que hacen los chats de un proyecto, para verlo con la carpeta cerrada. Trabajar va antes que esperar a la persona.
pub fn activity<'a>(chats: impl Iterator<Item = &'a Open>) -> SessionStatus {
    chats.fold(SessionStatus::Idle, |most, chat| match (most, chat.status) {
        (SessionStatus::Working, _) | (_, SessionStatus::Working) => SessionStatus::Working,
        (SessionStatus::Needs, _) | (_, SessionStatus::Needs) => SessionStatus::Needs,
        _ => SessionStatus::Idle,
    })
}

/// A dónde ir cuando el proyecto a la vista ya no está. General no se elige solo, salvo que tenga chats.
pub fn landing(home: &Home) -> Option<String> {
    own(home).first().map(|project| project.id.clone()).or_else(|| home.chats.iter().any(|chat| chat.tab.project_id == GENERAL_ID).then(|| GENERAL_ID.into()))
        .or_else(|| home.projects.iter().find(|project| !is_general(&project.id)).map(|project| project.id.clone()))
}

/// El perfil con el que se abre un chat en un proyecto si no se dice otro.
pub fn usual_profile<'a>(home: &'a Home, project: &str) -> Option<&'a str> {
    let id = home.settings_of(project).default_profile_id.as_str();
    home.agents_of(project).find(|profile| profile.id == id).or_else(|| home.agents_of(project).next()).map(|profile| profile.id.as_str())
}

/// Lo abierto que sigue existiendo. De un equipo que aún no ha contestado no se sabe.
pub fn still(open: &mut HashSet<String>, home: &Home) { open.retain(|id| exists(id, home)); }

pub fn exists(project: &str, home: &Home) -> bool { home.projects.iter().any(|known| known.id == project) || home.far_of(project).is_some_and(|far| !far.ready) }

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Home {
        let mut home = Home::default();
        let project = |id: &str, name: &str, favorite: bool| json!({ "id": id, "name": name, "path": format!("C:/obras/{id}"), "favorite": favorite, "createdAt": 1 });
        let chat = |id: &str, project: &str, status| trex_protocol::HomeChat { title: format!("Charla {id}"), provider: "claude".into(), tab: json!({ "id": id, "projectId": project, "kind": "claude" }), status, activity: None, waits: None, updated_at: 0, branches: Vec::new() };
        home.update(trex_protocol::Home {
            projects: vec![project("a", "Tienda", false), project("b", "Jardín", true), project("c", "Ñandú", false), project(GENERAL_ID, "General", false)],
            profiles: vec![], settings: json!({}), ui: json!({}),
            chats: vec![chat("1", "a", SessionStatus::Working), chat("2", "a", SessionStatus::Needs), chat("3", "c", SessionStatus::Idle)],
        });
        home
    }

    fn names(projects: &[&Project]) -> Vec<String> { projects.iter().map(|project| project.id.clone()).collect() }

    #[test]
    fn favorites_go_first_and_general_apart() {
        let home = home();
        let own = own(&home);
        assert_eq!(names(&own), ["a", "b", "c"]);
        assert_eq!(sections(&own).iter().map(|(label, projects)| (*label, names(projects))).collect::<Vec<_>>(), [("Favoritos", vec!["b".to_string()]), ("Proyectos", vec!["a".into(), "c".into()])]);
        assert_eq!(landing(&home).as_deref(), Some("a"));
    }

    #[test]
    fn the_filter_keeps_what_was_chosen_and_always_shows_what_is_new() {
        let home = home();
        let own = own(&home);
        let mut filter = Filter::default();
        filter.choose(Mode::Selected, &own, Some("c"));
        assert_eq!(filter.chosen, ["c"]);
        filter.include("a");
        assert_eq!(names(&own.iter().copied().filter(|project| filter.shows(project)).collect::<Vec<_>>()), ["a", "c"]);
        assert_eq!(Filter::read(Some(&filter.value())), filter);
        filter.choose(Mode::Favorites, &own, None);
        filter.include("a");
        assert_eq!((filter.mode, filter.label(&own)), (Mode::All, "Proyectos"));
        assert_eq!(Filter::read(None), Filter::default());
    }

    #[test]
    fn searching_ignores_accents_and_looks_into_the_chats() {
        let home = home();
        let find = |id: &str, sought: &str| { let (named, chats) = found(&home, home.projects.iter().find(|project| project.id == id).unwrap(), sought); (named, chats.len()) };
        assert_eq!([find("a", "charla 2"), find("a", "tien"), find("b", "jardin"), find("a", "nada")], [(false, 1), (true, 2), (true, 0), (false, 0)]);
        assert_eq!(fold("ÑANDÚ"), "nandu");
        assert_eq!([activity(home.of_project("a")), activity(home.of_project("c"))], [SessionStatus::Working, SessionStatus::Idle]);
    }
}
