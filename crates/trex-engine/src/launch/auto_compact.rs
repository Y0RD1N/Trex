//! Resumen automático del contexto. De `src/autoCompact.ts`.
//!
//! Es una opción que la persona activa en Ajustes: apagada, cada asistente conserva su comportamiento. Encendida, Trex
//! no envía `/compact`: pasa el umbral al mecanismo de cada uno, que también actúa a mitad de un turno largo.
use std::collections::BTreeMap;

use serde_json::json;

use crate::json::Json;
use crate::session::{AutoCompactSettings, Provider};
use crate::text::is_space;

/// Umbral activo de un asistente; nada si la persona no lo activó o el asistente no lo admite.
pub fn auto_compact_tokens(settings: Option<&AutoCompactSettings>, provider: Provider) -> Option<u64> {
    let settings = settings?;
    // Valor propuesto y límites de cada uno. Los de Claude Code son los que acepta su CLI, que lo toma como tamaño de la
    // ventana y resume unos 33.000 tokens antes, para dejar sitio al resumen.
    let (rule, proposed, min, max) = match provider {
        Provider::Claude => (settings.claude, 400_000, 100_000, 1_000_000),
        Provider::Codex => (settings.codex, 300_000, 50_000, 1_000_000),
        Provider::Trex => (settings.trex, 128_000, 16_000, 1_000_000),
        Provider::Antigravity => return None,
    };
    rule.enabled.then(|| if rule.tokens == 0 { proposed } else { rule.tokens.clamp(min, max) })
}

/// Umbral que Trex aplica a Claude Code; un `--autocompact` escrito en el perfil manda.
pub fn claude_auto_compact(settings: Option<&AutoCompactSettings>, profile_args: Option<&str>) -> Option<u64> {
    let own = profile_args.unwrap_or("").split(is_space).any(|word| word.strip_prefix("--autocompact").is_some_and(|rest| rest.is_empty() || rest.starts_with('=')));
    if own { None } else { auto_compact_tokens(settings, Provider::Claude) }
}

/// Claude Code lee su ventana de resumen de esta variable; una versión que no la conozca la ignora.
pub fn claude_auto_compact_env(tokens: Option<u64>) -> BTreeMap<String, String> {
    tokens.map(|tokens| ("CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(), tokens.to_string())).into_iter().collect()
}

/// Umbral que Trex aplica a Codex; el que el perfil ya pase con `-c` manda.
pub fn codex_auto_compact(settings: Option<&AutoCompactSettings>, flags: &[String]) -> Option<u64> {
    let own = |flag: &String| flag.strip_prefix("model_auto_compact_token_limit").is_some_and(|rest| rest.trim_start_matches(is_space).starts_with('='));
    if flags.iter().any(own) { None } else { auto_compact_tokens(settings, Provider::Codex) }
}

/// Codex lo recibe como opción de configuración del proceso.
pub fn codex_auto_compact_flags(tokens: Option<u64>) -> Vec<String> {
    tokens.map(|tokens| vec!["-c".into(), format!("model_auto_compact_token_limit={tokens}")]).unwrap_or_default()
}

/// Trex CLI: ajustes de la sesión que se suman a los de su `settings.json`.
pub fn trex_auto_compact_settings(tokens: Option<u64>) -> Json {
    tokens.map(|tokens| ("context".into(), json!({ "autoCompact": true, "maxActiveTokens": tokens }))).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::AutoCompactRule;

    fn on(provider: Provider, tokens: u64) -> AutoCompactSettings {
        let (mut settings, rule) = (AutoCompactSettings::default(), AutoCompactRule { enabled: true, tokens });
        match provider { Provider::Claude => settings.claude = rule, Provider::Codex => settings.codex = rule, _ => settings.trex = rule }
        settings
    }
    fn flags(values: &[&str]) -> Vec<String> { values.iter().map(|value| value.to_string()).collect() }

    #[test]
    fn it_is_off_until_the_person_turns_it_on() {
        let mut settings = AutoCompactSettings::default();
        settings.claude.tokens = 250_000;
        for provider in Provider::ALL { assert_eq!(auto_compact_tokens(Some(&settings), provider), None, "un umbral guardado no la activa"); }
        assert_eq!(auto_compact_tokens(None, Provider::Claude), None);
        // Apagada, cada asistente arranca exactamente igual que antes.
        assert!(claude_auto_compact_env(claude_auto_compact(Some(&settings), None)).is_empty());
        assert!(codex_auto_compact_flags(codex_auto_compact(Some(&settings), &flags(&["app-server"]))).is_empty());
        assert!(trex_auto_compact_settings(auto_compact_tokens(Some(&settings), Provider::Trex)).is_empty());
    }

    #[test]
    fn odd_thresholds_fall_back_or_are_clamped() {
        for (provider, tokens, expected) in [(Provider::Codex, 10, 50_000), (Provider::Trex, 0, 128_000), (Provider::Claude, 0, 400_000), (Provider::Codex, 0, 300_000),
            (Provider::Claude, 5_000_000, 1_000_000), (Provider::Claude, 1, 100_000), (Provider::Trex, 1, 16_000), (Provider::Claude, 250_000, 250_000)] {
            assert_eq!(auto_compact_tokens(Some(&on(provider, tokens)), provider), Some(expected));
        }
    }

    #[test]
    fn each_assistant_receives_it_through_its_own_mechanism() {
        let claude = claude_auto_compact_env(claude_auto_compact(Some(&on(Provider::Claude, 400_000)), Some("--model opus")));
        assert_eq!(claude, BTreeMap::from([("CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(), "400000".into())]));
        let codex = codex_auto_compact_flags(codex_auto_compact(Some(&on(Provider::Codex, 250_000)), &flags(&["app-server"])));
        assert_eq!(codex, ["-c", "model_auto_compact_token_limit=250000"]);
        let trex = trex_auto_compact_settings(auto_compact_tokens(Some(&on(Provider::Trex, 200_000)), Provider::Trex));
        assert_eq!(json!(trex), json!({ "context": { "autoCompact": true, "maxActiveTokens": 200_000 } }));
        for other in [Provider::Codex, Provider::Antigravity] { assert_eq!(auto_compact_tokens(Some(&on(Provider::Claude, 400_000)), other), None); }
    }

    #[test]
    fn a_threshold_written_in_the_profile_wins() {
        let (claude, codex) = (on(Provider::Claude, 400_000), on(Provider::Codex, 250_000));
        for args in ["--autocompact 600k", "--model opus --autocompact=auto", "--autocompact"] { assert_eq!(claude_auto_compact(Some(&claude), Some(args)), None, "{args}"); }
        assert_eq!(claude_auto_compact(Some(&claude), Some("--append-system-prompt \"no --autocompactx here\"")), Some(400_000));
        for own in ["model_auto_compact_token_limit=120000", "model_auto_compact_token_limit = 1"] { assert_eq!(codex_auto_compact(Some(&codex), &flags(&["app-server", "-c", own])), None); }
        assert_eq!(codex_auto_compact(Some(&codex), &flags(&["app-server", "-c", "model=gpt-6-luna"])), Some(250_000));
    }
}
