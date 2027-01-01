//! Modelos, esfuerzo, velocidad y ventana de contexto. De `src/chatState.ts`.
use std::sync::LazyLock;

use regex::Regex;

use super::format::format_tokens;
use super::state::{ChatState, ContextUsage, FastSpeed, ModelInfo};
use crate::text::script_regex;

// --- Modelos ------------------------------------------------------------------------

/// Las familias de Claude y para qué sirve cada una.
const FAMILIES: [(&str, &str, &str); 4] = [
    ("fable", "Fable", "Para los retos más difíciles"),
    ("opus", "Opus", "Para trabajo complejo y del día a día"),
    ("sonnet", "Sonnet", "El más eficiente para tareas sencillas"),
    ("haiku", "Haiku", "El más rápido para respuestas breves"),
];

/// La familia que se nombra antes: cómo se escribe y para qué sirve.
fn family(text: &str) -> Option<(&'static str, &'static str)> {
    let text = text.to_ascii_lowercase();
    FAMILIES.iter().filter_map(|(id, name, use_for)| Some((text.find(id)?, (*name, *use_for)))).min().map(|(_, family)| family)
}

/// Los modelos destacados y, aparte, las versiones concretas.
pub fn split_models(models: &[ModelInfo]) -> (Vec<&ModelInfo>, Vec<&ModelInfo>) { models.iter().partition(|model| model.featured) }

/// El modelo del catálogo que corresponde a lo que está en uso.
pub fn current_model<'a>(models: &'a [ModelInfo], resolved: Option<&str>, choice: Option<&str>) -> Option<&'a ModelInfo> {
    let in_use = |model: &&ModelInfo| resolved == Some(model.resolved_model.as_str());
    models.iter().find(|model| choice == Some(model.value.as_str()))
        .or_else(|| models.iter().find(|model| model.value != "default" && in_use(model)))
        .or_else(|| models.iter().find(in_use))
}

pub fn model_name(model: &ModelInfo) -> String {
    if model.value == "default" { "Predeterminado".into() } else { model.display_name.clone() }
}

/// Para qué sirve. El predeterminado dice cuál es, si está entre `models`.
pub fn model_description(model: &ModelInfo, models: &[ModelInfo]) -> String {
    if model.value != "default" {
        return family(&format!("{} {}", model.value, model.display_name)).map_or_else(|| model.description.clone(), |(_, use_for)| use_for.into());
    }
    let target = models.iter().find(|other| other.value != "default" && other.resolved_model == model.resolved_model);
    let name = target.map_or_else(|| model.description.split(" · ").next().unwrap_or_default(), |target| &target.display_name);
    let text = format!("Recomendado · {name}");
    text.strip_suffix(" · ").unwrap_or(&text).to_string()
}

/// Nombre corto del modelo para el selector.
pub fn model_label(model: Option<&str>) -> &str {
    match model { None | Some("") => "Modelo", Some(model) => family(model).map_or(model, |(name, _)| name) }
}

// --- Esfuerzo y velocidad -------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffortLevel { pub value: &'static str, pub label: &'static str, pub short: &'static str, pub hint: &'static str, pub bars: u8 }

const fn level(value: &'static str, label: &'static str, short: &'static str, bars: u8, hint: &'static str) -> EffortLevel {
    EffortLevel { value, label, short, hint, bars }
}

/// Los niveles de esfuerzo que se conocen, de menos a más.
pub const EFFORT_LEVELS: [EffortLevel; 8] = [
    level("none", "Sin razonamiento", "Ninguno", 0, "Responde directamente, sin pensar antes."),
    level("minimal", "Mínimo", "Mínimo", 1, "Apenas razona; el más rápido."),
    level("low", "Bajo", "Bajo", 1, "Responde rápido, con poco razonamiento."),
    level("medium", "Medio", "Medio", 2, "Equilibrio entre rapidez y calidad."),
    level("high", "Alto", "Alto", 3, "Razona a fondo antes de actuar."),
    level("xhigh", "Muy alto", "Muy alto", 4, "Para problemas difíciles; tarda más."),
    level("max", "Máximo", "Máx.", 5, "Todo el razonamiento posible; el más lento."),
    level("ultra", "Ultra", "Ultra", 5, "Razona al máximo y reparte el trabajo entre varios agentes."),
];

pub fn effort_level(value: &str) -> Option<&'static EffortLevel> { EFFORT_LEVELS.iter().find(|level| level.value == value) }

/// Cómo se llama un nivel; si no se conoce, tal como lo escribe el asistente.
pub fn effort_label(effort: &str) -> &str { effort_level(effort).map_or(effort, |level| level.label) }

/// Los niveles de esfuerzo que admite el modelo en uso.
pub fn supported_efforts<'a>(models: &'a [ModelInfo], model: Option<&str>, choice: Option<&str>) -> Vec<&'a str> {
    let efforts = current_model(models, model, choice).map_or(&[][..], |model| &model.efforts);
    efforts.iter().map(String::as_str).filter(|level| effort_level(level).is_some()).collect()
}

/// La velocidad rápida del modelo en uso, si la admite.
pub fn fast_speed<'a>(models: &'a [ModelInfo], model: Option<&str>, choice: Option<&str>) -> Option<&'a FastSpeed> {
    current_model(models, model, choice)?.fast.as_ref()
}

/// La velocidad rápida explicada en español: «2x speed, increased usage» → «2× más rápido; gasta más uso del plan.».
pub fn speed_hint(description: &str) -> String {
    static FACTOR: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?i)([0-9]+(?:\.[0-9]+)?)\s*x\s+speed"));
    static COSTLY: LazyLock<Regex> = LazyLock::new(|| script_regex("(?i)increased usage|more usage|higher (cost|usage)"));
    let Some(factor) = FACTOR.captures(description) else { return "Respuestas más rápidas.".into() };
    let costly = if COSTLY.is_match(description) { "; gasta más uso del plan" } else { "" };
    format!("{}× más rápido{costly}.", factor[1].replace('.', ","))
}

// --- Ventana de contexto --------------------------------------------------------------

/// El contexto que se muestra: el medido o, antes del primer mensaje, una conversación vacía en la ventana del modelo.
pub fn shown_usage(state: &ChatState) -> Option<ContextUsage> {
    let model = current_model(&state.models, state.model.as_deref(), state.model_choice.as_deref());
    let size = model.and_then(|model| model.context_window).filter(|size| *size > 0);
    let usage = state.usage.clone().or_else(|| size.map(|_| ContextUsage::default()))?;
    Some(ContextUsage { window: usage.window.filter(|window| *window > 0).or(size).or(usage.window), ..usage })
}

/// La parte de la ventana de contexto en uso (de 0 a 100), si se conocen las dos cosas.
pub fn context_percent(usage: Option<&ContextUsage>) -> Option<f64> {
    let usage = usage.filter(|usage| usage.measured != Some(false))?;
    let window = usage.window.filter(|window| *window > 0)?;
    Some((usage.used as f64 / window as f64 * 100.0).min(100.0))
}

pub fn context_tokens_label(usage: &ContextUsage) -> String {
    let window = usage.window.filter(|window| *window > 0).map(format_tokens);
    match (usage.measured, window) {
        (Some(false), Some(window)) => format!("Límite: {window} tokens"),
        (Some(false), None) => "Límite de contexto no disponible".into(),
        (_, Some(window)) => format!("{} de {window} tokens", format_tokens(usage.used)),
        (_, None) => format!("{} tokens", format_tokens(usage.used)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::EFFORTS;

    fn model(value: &str, resolved: &str, name: &str, description: &str) -> ModelInfo {
        ModelInfo { value: value.into(), resolved_model: resolved.into(), display_name: name.into(), description: description.into(), featured: !value.contains("-4-5"), ..ModelInfo::default() }
    }

    fn claude() -> Vec<ModelInfo> {
        vec![
            model("default", "claude-opus-5-5", "Default (recommended)", "Opus 5.5 · Best for everyday, complex tasks"),
            ModelInfo { fast: Some(FastSpeed { tier: "fast".into(), hint: String::new() }), ..model("opus", "claude-opus-5-5", "Opus 5.5", "For complex work") },
            model("sonnet", "claude-sonnet-5-5", "Sonnet 5.5", "Efficient"),
            model("claude-haiku-4-5-20251001", "claude-haiku-4-5-20251001", "Haiku 4.5", "Fastest for quick answers"),
        ]
    }

    #[test]
    fn the_model_in_use_is_the_chosen_one_or_the_most_concrete_that_answers() {
        let models = claude();
        let (main, others) = split_models(&models);
        assert_eq!((main.iter().map(|model| model.value.as_str()).collect::<Vec<_>>(), others[0].display_name.as_str()), (vec!["default", "opus", "sonnet"], "Haiku 4.5"));
        let current = |resolved, choice| current_model(&models, resolved, choice).map(|model| model.value.as_str());
        assert_eq!(current(Some("claude-opus-5-5"), None), Some("opus"), "el alias concreto gana al predeterminado");
        assert_eq!(current(Some("claude-opus-5-5"), Some("default")), Some("default"), "lo elegido en el chat se respeta");
        assert_eq!(current(Some("claude-sonnet-5-5"), Some("retirado")), Some("sonnet"));
        assert_eq!(current_model(&models[..1], Some("claude-opus-5-5"), None).map(model_name).as_deref(), Some("Predeterminado"));
        assert_eq!((current(None, None), current(Some("otro"), None)), (None, None));
    }

    #[test]
    fn models_say_what_they_are_for() {
        let models = claude();
        assert_eq!((model_name(&models[0]), model_name(&models[1])), ("Predeterminado".into(), "Opus 5.5".into()));
        assert_eq!(model_description(&models[0], &models), "Recomendado · Opus 5.5");
        assert_eq!(model_description(&models[0], &[]), "Recomendado · Opus 5.5", "sin catálogo, por su propia descripción");
        assert_eq!(model_description(&model("default", "x", "", ""), &[]), "Recomendado");
        assert_eq!(model_description(&models[2], &[]), "El más eficiente para tareas sencillas");
        assert_eq!(model_description(&models[3], &[]), "El más rápido para respuestas breves");
        assert_eq!(model_description(&model("gpt-6.1-sol", "gpt-6.1-sol", "GPT-6.1-Sol", "Latest workhorse"), &[]), "Latest workhorse");
        assert_eq!((model_label(Some("claude-opus-5-5[1m]")), model_label(Some("gpt-6")), model_label(None), model_label(Some(""))), ("Opus", "gpt-6", "Modelo", "Modelo"));
        assert_eq!(model_label(Some("Sonnet o Opus")), "Sonnet");
    }

    #[test]
    fn effort_levels_are_the_ones_of_the_protocol() {
        assert_eq!(EFFORT_LEVELS.map(|level| level.value), EFFORTS);
        assert_eq!((effort_label("xhigh"), effort_label("ultra"), effort_label("turbo")), ("Muy alto", "Ultra", "turbo"));
        let models = [ModelInfo { efforts: vec!["low".into(), "turbo".into(), "ultra".into()], ..model("sol", "sol", "Sol", "") }];
        assert_eq!(supported_efforts(&models, Some("sol"), None), ["low", "ultra"]);
        assert!(supported_efforts(&models, Some("luna"), None).is_empty());
    }

    #[test]
    fn fast_speed_belongs_to_the_model_in_use_and_reads_in_spanish() {
        let models = claude();
        assert_eq!(fast_speed(&models, Some("claude-opus-5-5"), None).map(|fast| fast.tier.as_str()), Some("fast"));
        assert_eq!(fast_speed(&models, Some("claude-sonnet-5-5"), None), None);
        assert_eq!(speed_hint("2x speed, increased usage"), "2× más rápido; gasta más uso del plan.");
        assert_eq!((speed_hint("1.5x speed"), speed_hint("Priority processing")), ("1,5× más rápido.".into(), "Respuestas más rápidas.".into()));
    }

    #[test]
    fn context_shows_what_was_measured_or_the_empty_window_of_the_model() {
        let models = vec![ModelInfo { context_window: Some(1_000_000), ..model("sol", "sol", "Sol", "") }];
        let mut state = ChatState { models, model: Some("sol".into()), ..ChatState::new(None, None, None, None) };
        assert_eq!(shown_usage(&state), Some(ContextUsage { window: Some(1_000_000), ..ContextUsage::default() }));
        state.usage = Some(ContextUsage { used: 1_500, ..ContextUsage::default() });
        let shown = shown_usage(&state).unwrap();
        assert_eq!((shown.window, context_percent(Some(&shown)), context_tokens_label(&shown)), (Some(1_000_000), Some(0.15), "1,5 k de 1 M tokens".into()));
        assert_eq!(context_tokens_label(state.usage.as_ref().unwrap()), "1,5 k tokens");
        // La ventana medida manda sobre la del catálogo, y sin ninguna de las dos no se inventa nada.
        state.usage = Some(ContextUsage { used: 600_000, window: Some(500_000), ..ContextUsage::default() });
        assert_eq!((shown_usage(&state).unwrap().window, context_percent(state.usage.as_ref())), (Some(500_000), Some(100.0)));
        (state.usage, state.model) = (None, Some("otro".into()));
        assert_eq!((shown_usage(&state), context_percent(None)), (None, None));
        let limit = ContextUsage { window: Some(1_000_000), measured: Some(false), ..ContextUsage::default() };
        assert_eq!((context_percent(Some(&limit)), context_tokens_label(&limit)), (None, "Límite: 1 M tokens".into()));
        assert_eq!(context_tokens_label(&ContextUsage { window: None, ..limit }), "Límite de contexto no disponible");
    }
}
