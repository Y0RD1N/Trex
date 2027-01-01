//! Qué asistentes hay en este equipo y si parecen listos. Solo se mira si existe el archivo de la
//! cuenta: nunca se lee.
use std::path::PathBuf;

use trex_core::pty::{detect_claude, detect_codex};
use trex_core::{antigravity, trex_cli, Core};
use trex_engine::chats::native_providers;
use trex_engine::Provider;
use trex_protocol::Assistant;

const CLAUDE: &str = if cfg!(windows) { "irm https://claude.ai/install.ps1 | iex" } else { "curl -fsSL https://claude.ai/install.sh | bash" };
const GOOGLE: &str = "Falta el componente oficial de Google. Se instala desde la ventana de Trex, en Ajustes › Asistentes.";
const TREX: &str = "No está junto a este servidor. Viene con el instalador de Trex, en la casilla «Instalar Trex CLI».";

/// Los que este servidor sabe dirigir. Tarda lo que tarde en decir su versión el más lento.
pub async fn installed(core: &Core) -> Result<Vec<Assistant>, String> {
    let (claude, codex, google, trex) = tokio::join!(
        tokio::task::spawn_blocking(detect_claude), tokio::task::spawn_blocking(detect_codex),
        antigravity::antigravity_runtime(core.clone(), String::new(), String::new()), trex_cli::trex_cli_status(),
    );
    let (claude, codex, google, trex) = (claude.map_err(|error| error.to_string())?, codex.map_err(|error| error.to_string())?, google.ok(), trex.ok());
    Ok(native_providers().into_iter().map(|provider| match provider {
        Provider::Claude => command(provider, "Claude Code", claude.found, claude.version.clone(), CLAUDE, claude_account()),
        Provider::Codex => command(provider, "Codex", codex.found, codex.version.clone(), "npm install -g @openai/codex", codex_account()),
        Provider::Antigravity => part(provider, "Antigravity", google.as_ref().map(|google| (google.installed, google.version.clone())), GOOGLE),
        Provider::Trex => part(provider, "Trex CLI", trex.as_ref().map(|trex| (trex.installed, trex.version.clone())), TREX),
    }).collect())
}

/// Un asistente que la persona instala y usa también por su cuenta.
fn command(provider: Provider, name: &str, installed: bool, version: Option<String>, install: &str, account: Account) -> Assistant {
    let command = provider.name();
    let problem = match (installed, account) {
        (false, _) => Some(format!("No se encuentra «{command}» en este equipo. Se instala con: {install}")),
        (true, Account::Missing) => Some(format!("Parece que no tiene una cuenta iniciada. Ejecuta «{command}» una vez en este equipo.")),
        (true, Account::Present | Account::Unknown) => None,
    };
    Assistant { provider: command.into(), name: name.into(), installed, version, problem }
}

/// Un componente que pone Trex. Si no se pudo mirar, cuenta como que no está.
fn part(provider: Provider, name: &str, found: Option<(bool, Option<String>)>, missing: &str) -> Assistant {
    let (installed, version) = found.unwrap_or_default();
    Assistant { provider: provider.name().into(), name: name.into(), installed, version, problem: (!installed).then(|| missing.into()) }
}

enum Account { Present, Missing, Unknown }

/// Con la clave en una variable de entorno no hay archivo que buscar.
fn account(variables: &[&str], file: Option<PathBuf>) -> Account {
    if variables.iter().any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty())) { return Account::Present; }
    match file { Some(file) if file.is_file() => Account::Present, Some(_) => Account::Missing, None => Account::Unknown }
}

fn folder(variable: &str, usual: &str) -> Option<PathBuf> {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(variable).filter(|path| !path.is_empty()).map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os(home)?).join(usual)))
}

fn claude_account() -> Account {
    // En macOS la cuenta está en el llavero.
    if cfg!(target_os = "macos") { return Account::Unknown; }
    account(&["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"], folder("CLAUDE_CONFIG_DIR", ".claude").map(|folder| folder.join(".credentials.json")))
}

fn codex_account() -> Account {
    account(&["OPENAI_API_KEY", "CODEX_API_KEY"], folder("CODEX_HOME", ".codex").map(|folder| folder.join("auth.json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_one_speaks_only_for_itself() {
        let missing = part(Provider::Antigravity, "Antigravity", Some((false, None)), GOOGLE);
        assert_eq!((missing.provider.as_str(), missing.name.as_str(), missing.installed, missing.version), ("antigravity", "Antigravity", false, None));
        assert!(missing.problem.is_some_and(|problem| problem.contains("Google")));
        let there = part(Provider::Trex, "Trex CLI", Some((true, Some("trex-agent 1.0.0".into()))), TREX);
        assert_eq!((there.installed, there.version.as_deref(), there.problem), (true, Some("trex-agent 1.0.0"), None));
        assert!(!part(Provider::Trex, "Trex CLI", None, TREX).installed);
        let account = command(Provider::Codex, "Codex", true, Some("1".into()), "npm", Account::Missing);
        assert!(account.installed && account.problem.is_some_and(|problem| problem.contains("«codex»")));
    }
}
