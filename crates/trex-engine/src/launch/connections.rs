//! Las conexiones de Trex CLI con un proveedor de API: cuáles ofrece Trex, qué se acepta y cómo se enlaza una con un perfil.
//! De `src/components/TrexCliProfiles.tsx` y `src/profiles.ts`.
use crate::session::Provider;

/// Un proveedor conocido: su nombre, el que se propone para la conexión y su dirección.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset { pub id: &'static str, pub label: &'static str, pub name: &'static str, pub url: &'static str }

pub const PRESETS: [Preset; 5] = [
    Preset { id: "deepseek", label: "DeepSeek", name: "TREX1", url: "https://api.deepseek.com" },
    Preset { id: "minimax", label: "MiniMax", name: "TREX2", url: "https://api.minimax.io/v1" },
    Preset { id: "openrouter", label: "OpenRouter", name: "TREX3", url: "https://openrouter.ai/api/v1" },
    Preset { id: "anthropic", label: "Anthropic", name: "TREX5", url: "https://api.anthropic.com/v1" },
    Preset { id: "custom", label: "Personalizada", name: "TREX4", url: "" },
];

/// El de ese id; uno que no se conoce es una API compatible cualquiera.
pub fn preset(id: &str) -> &'static Preset { PRESETS.iter().find(|preset| preset.id == id).unwrap_or(&PRESETS[4]) }

/// Las conexiones no distinguen mayúsculas.
pub fn same_name(one: &str, two: &str) -> bool { one.trim().to_lowercase() == two.trim().to_lowercase() }

pub fn valid_name(name: &str) -> bool {
    name.len() <= 64 && name.starts_with(|letter: char| letter.is_ascii_alphanumeric()) && name.chars().all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-'))
}

/// El primero libre: `TREX1`, `TREX1_2`…
pub fn free_name<'a>(base: &str, taken: impl Iterator<Item = &'a str> + Clone) -> String {
    let free = |name: &str| !taken.clone().any(|used| same_name(used, name));
    if free(base) { return base.into(); }
    (2..).map(|at| format!("{base}_{at}")).find(|name| free(name)).unwrap_or_default()
}

/// La dirección sin lo que no la distingue.
pub fn endpoint(url: &str) -> &str { url.trim().trim_end_matches('/') }

/// Una dirección a la que se puede mandar una clave: HTTPS, o HTTP solo hacia este equipo, y sin usuario, parámetros ni fragmento.
pub fn valid_endpoint(url: &str) -> bool {
    if url.contains(|letter: char| letter.is_whitespace() || letter.is_control() || matches!(letter, '@' | '?' | '#' | '\\')) { return false; }
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let place = rest.split('/').next().unwrap_or_default();
    // Una IPv6 va entre corchetes: sus dos puntos no son los del puerto.
    let (host, port) = match place.rfind(']') { Some(end) => place.split_at(end + 1), None => place.find(':').map_or((place, ""), |at| place.split_at(at)) };
    if !port.is_empty() && port.strip_prefix(':').is_none_or(|port| port.parse::<u16>().is_err()) { return false; }
    let bracketed = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')).is_some_and(|host| host.parse::<std::net::Ipv6Addr>().is_ok());
    if !bracketed && (host.is_empty() || !host.chars().all(|letter| letter.is_alphanumeric() || matches!(letter, '.' | '-' | '_'))) { return false; }
    let local = host.eq_ignore_ascii_case("localhost") || host == "[::1]" || host.parse::<std::net::Ipv4Addr>().is_ok_and(|address| address.is_loopback());
    scheme.eq_ignore_ascii_case("https") || (scheme.eq_ignore_ascii_case("http") && local)
}

/// Una credencial pegada tal cual, sin el prefijo de la cabecera ni saltos de línea.
pub fn valid_key(key: &str) -> bool {
    let prefixed = key.get(..6).is_some_and(|start| start.eq_ignore_ascii_case("bearer")) && key[6..].starts_with(char::is_whitespace);
    !prefixed && !key.contains(['\r', '\n', '\0'])
}

/// Lo que se puede enseñar de un fallo al consultar los modelos: solo estos mensajes fijos. Lo que diga el proveedor podría llevar la clave.
pub fn catalog_error(why: &str) -> &'static str {
    const KNOWN: [&str; 6] = [
        "La credencial no es válida o ha caducado. Comprueba la clave del proveedor.",
        "La credencial no tiene acceso al catálogo de modelos. Puedes indicar un modelo manualmente.",
        "El proveedor no ofrece un catálogo compatible. Puedes indicar un modelo manualmente.",
        "No se pudo conectar con el catálogo del proveedor. Vuelve a intentarlo.",
        "Revisa el proveedor, la dirección y la credencial. Pega la clave sin el prefijo Bearer.",
        "Trex CLI devolvió un catálogo de modelos no válido.",
    ];
    KNOWN.into_iter().find(|known| *known == why).unwrap_or("No se pudieron consultar los modelos. Revisa la credencial y la dirección de la API, reintenta o usa un ID manual.")
}

/// Los argumentos con los que un perfil usa una conexión. Entre comillas valen igual en Windows y en Unix.
pub fn profile_args(name: &str) -> String { format!("--profile {}", name.split('\'').map(|part| format!("'{part}'")).collect::<Vec<_>>().join("\"'\"")) }

/// Si un perfil usa la conexión de ese nombre. Los que tienen su propia carpeta usan otras.
pub fn uses(profile: &crate::config::LauncherProfile, name: &str) -> bool {
    profile.provider == Provider::Trex && profile.config_dir.trim().is_empty() && same_name(&super::profiles::trex_profile_name(profile), name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LaunchMode, LauncherProfile};

    #[test]
    fn a_key_only_travels_to_a_safe_address() {
        for good in ["https://api.deepseek.com", "HTTPS://api.minimax.io/v1/", "https://ejemplo.com:8443/v1", "http://localhost:11434/v1", "http://127.0.0.1:8080", "http://127.9.9.9/", "http://[::1]:80/v1", "https://[2001:db8::1]/v1"] { assert!(valid_endpoint(good), "{good}"); }
        for bad in ["", "ejemplo.com", "http://ejemplo.com", "http://192.168.1.4/v1", "http://127.0.0.1.ejemplo.com", "https://", "https:///v1", "https://ana:clave@ejemplo.com", "https://ejemplo.com?clave=1", "https://ejemplo.com/#a", "https://ejemplo .com",
            "ftp://ejemplo.com", "https://ejemplo.com:puerto", "https://ejemplo.com:99999", "https://ejemplo.com\\@otro.com", "https://[::1", "http://localhost.ejemplo.com"] { assert!(!valid_endpoint(bad), "{bad}"); }
        assert_eq!(endpoint(" https://api.minimax.io/v1// "), "https://api.minimax.io/v1");
    }

    #[test]
    fn names_and_keys_are_checked_before_they_leave() {
        for (name, good) in [("TREX1", true), ("TREX_trabajo-2", true), ("_TREX", false), ("", false), ("TREX 1", false), ("ñu", false), (&"a".repeat(65), false)] { assert_eq!(valid_name(name), good, "{name}"); }
        for (key, good) in [("sk-abc", true), ("Bearer sk-abc", false), ("bearer\tsk", false), ("Bearerista", true), ("sk\nabc", false), ("ñandú-clave", true)] { assert_eq!(valid_key(key), good, "{key}"); }
        assert_eq!(free_name("TREX1", ["trex1", "TREX1_2"].into_iter()), "TREX1_3");
    }

    #[test]
    fn what_a_provider_says_is_never_shown() {
        let known = "La credencial no es válida o ha caducado. Comprueba la clave del proveedor.";
        assert_eq!(catalog_error(known), known);
        assert!(!catalog_error("401 sk-secreta no vale").contains("secreta"));
    }

    #[test]
    fn a_profile_finds_the_connection_it_was_written_with() {
        for name in ["TREX1", "la de Ana's", "'"] {
            let mut profile = LauncherProfile { id: "a".into(), name: "Otro".into(), provider: Provider::Trex, command: "trex-agent".into(), args: profile_args(name), shell: String::new(), launch_mode: LaunchMode::Arg, config_dir: String::new() };
            assert!(uses(&profile, name) && uses(&profile, &name.to_lowercase()), "{name}");
            profile.config_dir = "~/.trex-trabajo".into();
            assert!(!uses(&profile, name));
        }
    }
}
