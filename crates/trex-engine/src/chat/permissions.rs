//! Modos de permisos de cada asistente. De `src/agentPermissions.ts`.
//!
//! Son los modos propios de cada uno. «Solo lectura» lleva además las instrucciones y los límites de quien planifica.
use std::sync::LazyLock;

use regex::Regex;

use crate::session::Provider;
use crate::text::script_regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionOption { pub value: &'static str, pub label: &'static str, pub description: &'static str }

const fn mode(value: &'static str, label: &'static str, description: &'static str) -> PermissionOption { PermissionOption { value, label, description } }

const READ: PermissionOption = mode("plan", "Solo lectura", "Investiga sin modificar archivos ni conceder permisos de escritura.");
const CLAUDE: [PermissionOption; 4] = [READ,
    mode("default", "Preguntar", "Solicita permiso para editar archivos y ejecutar comandos."),
    mode("acceptEdits", "Aceptar ediciones", "Permite editar archivos; los comandos conservan sus aprobaciones."),
    mode("bypassPermissions", "Acceso total", "Edita y ejecuta sin pedir permiso.")];
const CODEX: [PermissionOption; 4] = [READ,
    mode("read-only", "Preguntar para modificar", "Empieza en un sandbox de lectura y solicita permisos adicionales."),
    mode("auto", "Editar el proyecto", "Edita y ejecuta dentro del proyecto; pregunta para ampliar el acceso."),
    mode("full", "Acceso total", "Sin sandbox ni aprobaciones para editar y ejecutar.")];
const TREX: [PermissionOption; 3] = [READ,
    mode("ask", "Preguntar", "Solicita permiso para modificar archivos y ejecutar acciones."),
    mode("full", "Acceso total", "Edita y ejecuta sin pedir permiso.")];
const ANTIGRAVITY: [PermissionOption; 1] =
    [mode("", "Predeterminado de Antigravity", "Los modos disponibles se consultan al conectar. Puedes elegirlos desde el chat.")];

pub fn agent_permission_options(provider: Provider) -> &'static [PermissionOption] {
    match provider {
        Provider::Claude => &CLAUDE,
        Provider::Codex => &CODEX,
        Provider::Trex => &TREX,
        Provider::Antigravity => &ANTIGRAVITY,
    }
}

/// El modo con el que empieza un chat si no se elige otro. Antigravity decide el suyo.
pub fn default_agent_permission(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Claude => Some("default"),
        Provider::Codex => Some("auto"),
        Provider::Trex => Some("ask"),
        Provider::Antigravity => None,
    }
}

/// Si el asistente admite ese modo. Los de Antigravity se conocen al conectar: aquí se descartan los que no son un
/// identificador y los de solo lectura, que tienen su propio camino.
pub fn valid_agent_permission(provider: Provider, mode: &str) -> bool {
    static READ_ONLY: LazyLock<Regex> = LazyLock::new(|| script_regex("(?i)plan|architect|read.?only"));
    if provider == Provider::Antigravity {
        let identifier = (1..=128).contains(&mode.len()) && mode.bytes().all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, b'_' | b'-'));
        return identifier && !READ_ONLY.is_match(mode);
    }
    agent_permission_options(provider).iter().any(|option| option.value == mode) || provider == Provider::Trex && mode == "auto"
}

/// Cómo se llama el modo en uso, o el que tendrá el chat si no se eligió ninguno.
pub fn agent_permission_label(provider: Provider, mode: Option<&str>) -> &str {
    let Some(selected) = mode.or(default_agent_permission(provider)) else { return "Permisos del asistente" };
    match agent_permission_options(provider).iter().find(|option| option.value == selected) {
        Some(option) => option.label,
        None if provider == Provider::Trex && selected == "auto" => "Preguntar",
        None => selected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_assistant_offers_its_own_modes() {
        let values = |provider| agent_permission_options(provider).iter().map(|option| option.value).collect::<Vec<_>>();
        assert_eq!(values(Provider::Claude), ["plan", "default", "acceptEdits", "bypassPermissions"]);
        assert_eq!(values(Provider::Codex), ["plan", "read-only", "auto", "full"]);
        assert_eq!(values(Provider::Trex), ["plan", "ask", "full"]);
        for provider in [Provider::Claude, Provider::Codex, Provider::Trex] {
            assert!(values(provider).iter().all(|mode| valid_agent_permission(provider, mode)));
            assert!(default_agent_permission(provider).is_some_and(|mode| values(provider).contains(&mode)));
            assert!(!valid_agent_permission(provider, "not-supported") && !valid_agent_permission(provider, ""));
        }
        assert!(!valid_agent_permission(Provider::Trex, "acceptEdits") && valid_agent_permission(Provider::Trex, "auto"));
        assert_eq!(default_agent_permission(Provider::Antigravity), None);
    }

    #[test]
    fn antigravity_modes_must_be_identifiers_that_allow_writing() {
        let valid = |mode: &str| valid_agent_permission(Provider::Antigravity, mode);
        assert!(valid("agent") && valid("auto_edit-2") && valid(&"a".repeat(128)));
        assert!(!valid("") && !valid(&"a".repeat(129)) && !valid("dos modos") && !valid("año"));
        assert!(!valid("Planning") && !valid("architect") && !valid("READ_ONLY") && !valid("readonly"));
    }

    #[test]
    fn labels_name_the_mode_in_use_or_the_one_it_will_have() {
        assert_eq!(agent_permission_label(Provider::Claude, Some("acceptEdits")), "Aceptar ediciones");
        assert_eq!(agent_permission_label(Provider::Codex, None), "Editar el proyecto");
        assert_eq!(agent_permission_label(Provider::Trex, Some("auto")), "Preguntar");
        assert_eq!((agent_permission_label(Provider::Antigravity, Some("yolo")), agent_permission_label(Provider::Antigravity, None)), ("yolo", "Permisos del asistente"));
    }
}
