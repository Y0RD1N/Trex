//! Qué modelo y qué esfuerzo se sugieren para cada función de un equipo. No hay precios en los catálogos: se adivina por las
//! palabras del nombre, y solo rellena lo que la persona no eligió. De `src/modelTiers.ts`.
use trex_engine::chat::models::supported_efforts;
use trex_engine::chat::state::{ModelInfo, EFFORTS};
use trex_engine::team::model::TeamRole;

const CHEAP: [&str; 10] = ["haiku", "mini", "flash", "lite", "nano", "small", "fast", "tiny", "micro", "instant"];
const STRONG: [&str; 12] = ["opus", "pro", "max", "ultra", "fable", "large", "xl", "xlarge", "o1", "o3", "heavy", "reasoner"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tier { Cheap, Mid, Strong }

/// Lo económico gana a lo potente: «o4-mini», «codex-mini».
fn tier(model: &ModelInfo) -> Tier {
    let name = format!("{} {}", model.value, model.display_name).to_lowercase();
    let has = |known: &[&str]| name.split(|letter: char| !letter.is_ascii_alphanumeric()).any(|word| known.contains(&word));
    if has(&CHEAP) { Tier::Cheap } else if has(&STRONG) { Tier::Strong } else { Tier::Mid }
}

enum Aim { Profile, Tier(Tier) }

fn aims(role: TeamRole) -> Option<(Aim, &'static str)> {
    match role {
        TeamRole::Coordinator => Some((Aim::Tier(Tier::Strong), "high")),
        TeamRole::Implementation => Some((Aim::Profile, "medium")),
        TeamRole::Review | TeamRole::Fix => Some((Aim::Tier(Tier::Mid), "medium")),
        TeamRole::Validation => Some((Aim::Tier(Tier::Mid), "low")),
        TeamRole::Research => Some((Aim::Tier(Tier::Cheap), "low")),
        TeamRole::Custom => None,
    }
}

/// El modelo para una función; vacío es el del perfil.
pub fn model(models: &[ModelInfo], role: TeamRole) -> &str {
    // Los catálogos de API largos no se recorren a ciegas: solo los destacados.
    let pick = |wanted: Tier| models.iter().find(|model| model.featured && model.value != "default" && tier(model) == wanted).map(|model| &*model.value);
    match aims(role) {
        None => None,
        Some((Aim::Profile, _)) => models.iter().find(|model| model.value == "default" && !model.efforts.is_empty()).map(|model| &*model.value),
        Some((Aim::Tier(tier), _)) => pick(tier).or_else(|| pick(Tier::Mid)),
    }.unwrap_or_default()
}

/// Los niveles de un modelo elegido; sin elegir, manda el perfil.
pub fn efforts<'a>(models: &'a [ModelInfo], model: &str) -> Vec<&'a str> {
    if models.iter().any(|known| known.value == model) { supported_efforts(models, None, Some(model)) } else { Vec::new() }
}

/// El esfuerzo para una función: de los que admite el modelo, el más cercano; a igual distancia, el menor.
pub fn effort<'a>(models: &'a [ModelInfo], model: &str, role: TeamRole) -> Option<&'a str> {
    let place = |level: &str| EFFORTS.iter().position(|known| *known == level);
    let goal = place(aims(role)?.1)?;
    efforts(models, model).into_iter().filter(|level| *level != "none").min_by_key(|level| { let at = place(level).unwrap_or(usize::MAX); (at.abs_diff(goal), at) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(value: &str, efforts: &[&str], featured: bool) -> ModelInfo {
        ModelInfo { value: value.into(), display_name: value.into(), efforts: efforts.iter().map(|level| level.to_string()).collect(), featured, ..ModelInfo::default() }
    }

    #[test]
    fn each_role_gets_the_tier_it_needs() {
        let models = [known("default", &["low", "high"], true), known("sonnet", &["low", "medium", "high"], true), known("opus", &["medium", "high", "max"], true), known("haiku", &[], true)];
        assert_eq!([TeamRole::Coordinator, TeamRole::Implementation, TeamRole::Review, TeamRole::Validation, TeamRole::Research, TeamRole::Custom].map(|role| model(&models, role)), ["opus", "default", "sonnet", "sonnet", "haiku", ""]);
        assert_eq!(effort(&models, "opus", TeamRole::Coordinator), Some("high"));
        assert_eq!(effort(&models, "haiku", TeamRole::Research), None, "no tiene niveles");
        assert_eq!(effort(&models, "", TeamRole::Coordinator), None, "sin modelo manda el perfil");
    }

    #[test]
    fn cheap_words_win_and_long_catalogs_are_not_guessed() {
        assert_eq!(tier(&known("gpt-5-codex-mini-max", &[], true)), Tier::Cheap);
        assert_eq!(tier(&known("promax", &[], true)), Tier::Mid, "cuentan las palabras enteras");
        assert_eq!(model(&[known("vendor/opus", &[], false)], TeamRole::Coordinator), "");
        assert_eq!(model(&[known("sonnet", &[], true)], TeamRole::Research), "sonnet", "sin uno barato, el medio");
        assert_eq!(model(&[known("default", &[], true)], TeamRole::Implementation), "", "el recomendado sin niveles no aporta nada");
    }

    #[test]
    fn the_closest_effort_is_the_lower_one_on_a_tie() {
        let models = [known("uno", &["none", "low", "high"], true), known("dos", &["none"], true)];
        assert_eq!(effort(&models, "uno", TeamRole::Review), Some("low"));
        assert_eq!(effort(&models, "dos", TeamRole::Validation), None, "sin razonar no es una sugerencia");
    }
}
