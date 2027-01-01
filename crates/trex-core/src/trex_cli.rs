//! Management bridge for the optional CLI. Never resolve it through PATH, and
//! never put credentials in command arguments, diagnostics or returned errors.
use crate::{command, Core};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const NOT_INSTALLED: &str =
    "Trex CLI no está instalado. Activa «Instalar Trex CLI» al ejecutar el instalador de Trex.";
const OUTPUT_LIMIT: usize = 1024 * 1024;
const INPUT_LIMIT: usize = 64 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const COMMAND_FAILED: &str =
    "No se pudo completar la operación de Trex CLI. Comprueba el perfil y la instalación.";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliStatus {
    pub installed: bool,
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    name: String,
    provider: String,
    base_url: String,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    has_api_key: bool,
}

// Deliberately no Debug implementation: this request can contain credentials.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProfileRequest {
    name: String,
    provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
}

// A fresh key is transient stdin input; a saved key is resolved only by the CLI.
// Do not add Debug or return this request to the window.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
    #[serde(default, skip_serializing)]
    config_dir: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    efforts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_modalities: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize)]
pub struct ModelCatalog {
    models: Vec<CatalogModel>,
    source: String,
}

struct CliOutput {
    success: bool,
    bytes: Vec<u8>,
}

fn sibling_cli(executable: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "trex-agent.exe"
    } else {
        "trex-agent"
    };
    executable.parent().map(|directory| directory.join(name))
}

pub(crate) fn is_trex_command(command: &str) -> bool {
    matches!(command, "trex-agent" | "trex-agent.exe")
}

/// Production accepts only the installed sibling, next to the app or to the server's
/// own executable. Development can additionally use this checkout's debug CLI; an
/// unrelated PATH binary is never accepted.
pub fn installed_cli_path() -> Result<PathBuf, String> {
    if let Some(path) = crate::executable::path().ok().and_then(sibling_cli) {
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
    }
    #[cfg(debug_assertions)]
    {
        let name = if cfg!(windows) {
            "trex-agent.exe"
        } else {
            "trex-agent"
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../trex-cli/target/debug")
            .join(name);
        if path.is_file() {
            return path.canonicalize().map_err(|_| NOT_INSTALLED.to_string());
        }
    }
    Err(NOT_INSTALLED.to_string())
}

fn read_output(mut output: impl Read) -> Result<Vec<u8>, ()> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut overflow = false;
    loop {
        let read = output.read(&mut buffer).map_err(|_| ())?;
        if read == 0 {
            break;
        }
        if bytes.len() + read <= OUTPUT_LIMIT {
            bytes.extend_from_slice(&buffer[..read]);
        } else {
            // Keep draining so a full pipe cannot deadlock the child.
            overflow = true;
        }
    }
    if overflow {
        Err(())
    } else {
        Ok(bytes)
    }
}

fn cli_command(path: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn invoke_cli_at(path: &Path, args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    run_cli_command(cli_command(path), args, input)
}

fn run_cli_command(
    command: Command,
    args: &[&str],
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let result = run_cli_command_output(command, args, input)?;
    if result.success {
        Ok(result.bytes)
    } else {
        Err(COMMAND_FAILED.into())
    }
}

fn run_cli_command_output(
    mut command: Command,
    args: &[&str],
    input: Option<Vec<u8>>,
) -> Result<CliOutput, String> {
    let failure = COMMAND_FAILED;
    if input
        .as_ref()
        .is_some_and(|bytes| bytes.len() > INPUT_LIMIT)
    {
        return Err("El perfil supera el tamaño permitido.".into());
    }
    command
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        // The CLI could echo an invalid key in a diagnostic. Never return it.
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(|_| failure.to_string())?;
    let stdout = child.stdout.take().ok_or_else(|| failure.to_string())?;
    let (output_tx, output_rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = output_tx.send(read_output(stdout));
    });
    let input_rx = input.map(|bytes| {
        let stdin = child.stdin.take();
        let (input_tx, input_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let result = stdin
                .ok_or(())
                .and_then(|mut stdin| stdin.write_all(&bytes).map_err(|_| ()));
            // Dropping stdin signals EOF; no secret is written to a file.
            let _ = input_tx.send(result);
        });
        input_rx
    });
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(failure.to_string());
            }
        }
    };
    let status = status?;
    // Bound pipe completion too: an unexpected descendant retaining a handle
    // must not leave the caller waiting forever after the CLI exits.
    if let Some(input_rx) = input_rx {
        input_rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| failure.to_string())?
            .map_err(|_| failure.to_string())?;
    }
    let output = output_rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| failure.to_string())?
        .map_err(|_| failure.to_string())?;
    Ok(CliOutput {
        success: status.success(),
        bytes: output,
    })
}

fn invoke_cli(args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    invoke_cli_at(&installed_cli_path()?, args, input)
}

fn parse_json<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|_| "Trex CLI devolvió una respuesta no válida.".into())
}

/// La restauración solo necesita saber si puede usar los perfiles de Trex.
/// La consulta de versión lanza otro proceso y se reserva para Ajustes.
#[command]
pub async fn trex_cli_installed() -> Result<bool, String> {
    crate::runtime::blocking(|| Ok(installed_cli_path().is_ok())).await
}

#[command]
pub async fn trex_cli_status() -> Result<CliStatus, String> {
    crate::runtime::blocking(|| {
        let Ok(path) = installed_cli_path() else {
            return Ok(CliStatus {
                installed: false,
                path: None,
                version: None,
            });
        };
        let version = invoke_cli_at(&path, &["--version"], None)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|value| value.trim().to_string())
            .filter(|value| {
                !value.is_empty() && value.len() <= 200 && !value.contains(['\r', '\n'])
            });
        Ok(CliStatus {
            installed: true,
            path: Some(path.to_string_lossy().into_owned()),
            version,
        })
    })
    .await
}

#[command]
pub async fn trex_cli_profiles() -> Result<Vec<ProfileSummary>, String> {
    crate::runtime::blocking(|| parse_json(&invoke_cli(&["profiles", "list", "--json"], None)?)).await
}

fn catalog_output(output: CliOutput) -> Result<ModelCatalog, String> {
    const INVALID: &str = "Trex CLI devolvió un catálogo de modelos no válido.";
    if !output.success {
        #[derive(Deserialize)]
        struct Failure {
            error: FailureCode,
        }
        #[derive(Deserialize)]
        struct FailureCode {
            code: String,
        }
        let failure: Failure =
            serde_json::from_slice(&output.bytes).map_err(|_| COMMAND_FAILED.to_string())?;
        let message = match failure.error.code.as_str() {
            "unauthorized" => "La credencial no es válida o ha caducado. Comprueba la clave del proveedor.",
            "forbidden" => "La credencial no tiene acceso al catálogo de modelos. Puedes indicar un modelo manualmente.",
            "unsupported" => "El proveedor no ofrece un catálogo compatible. Puedes indicar un modelo manualmente.",
            "unavailable" => "No se pudo conectar con el catálogo del proveedor. Vuelve a intentarlo.",
            "invalid_request" => "Revisa el proveedor, la dirección y la credencial. Pega la clave sin el prefijo Bearer.",
            "invalid_response" => INVALID,
            _ => COMMAND_FAILED,
        };
        return Err(message.into());
    }
    let catalog: ModelCatalog =
        serde_json::from_slice(&output.bytes).map_err(|_| INVALID.to_string())?;
    let valid_text = |value: &str, limit: usize| {
        !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
    };
    if catalog.source != "remote"
        || catalog.models.len() > 4096
        || catalog.models.iter().any(|model| {
            !valid_text(&model.id, 1024)
                || model.id.trim() != model.id
                || !valid_text(&model.name, 2048)
                || model
                    .context_window
                    .is_some_and(|value| value == 0 || value > 9_007_199_254_740_991)
                || [&model.efforts, &model.input_modalities]
                    .into_iter()
                    .any(|values| {
                        values.as_ref().is_some_and(|values| {
                            values.len() > 64 || values.iter().any(|value| !valid_text(value, 128))
                        })
                    })
        })
    {
        return Err(INVALID.into());
    }
    Ok(catalog)
}

#[command]
pub async fn trex_cli_models(request: ModelCatalogRequest) -> Result<ModelCatalog, String> {
    crate::runtime::blocking(move || {
        if !matches!(
            request.provider.as_str(),
            "minimax" | "deepseek" | "openrouter" | "anthropic" | "custom"
        ) || request.name.as_ref().is_some_and(|name| {
            name.trim().is_empty()
                || name.starts_with('-')
                || name.len() > 128
                || name.chars().any(char::is_control)
        }) || request
            .config_dir
            .as_ref()
            .is_some_and(|directory| directory.contains(['\r', '\n', '\0']))
        {
            return Err("La conexión elegida no es válida.".into());
        }
        let mut command = cli_command(&installed_cli_path()?);
        if let Some(directory) = request
            .config_dir
            .as_ref()
            .filter(|directory| !directory.trim().is_empty())
        {
            command.env("TREX_HOME", crate::pty::expand_config_dir(directory));
        }
        let input = serde_json::to_vec(&request)
            .map_err(|_| "No se pudo preparar la consulta de modelos.".to_string())?;
        catalog_output(run_cli_command_output(
            command,
            &["models", "list", "--json", "--stdin-json"],
            Some(input),
        )?)
    })
    .await
}

#[command]
pub async fn trex_cli_save_profile(request: SaveProfileRequest) -> Result<ProfileSummary, String> {
    crate::runtime::blocking(move || {
        let input = serde_json::to_vec(&request)
            .map_err(|_| "No se pudo preparar el perfil.".to_string())?;
        parse_json(&invoke_cli(
            &["profiles", "save", "--stdin-json"],
            Some(input),
        )?)
    })
    .await
}

#[command]
pub async fn trex_cli_remove_profile(name: String) -> Result<(), String> {
    crate::runtime::blocking(move || {
        // Names are arguments, never shell text. Reject option-like names too.
        if name.is_empty()
            || name.starts_with('-')
            || name.len() > 128
            || name.contains(['\r', '\n', '\0'])
        {
            return Err("El nombre del perfil no es válido.".into());
        }
        invoke_cli(&["profiles", "remove", &name], None)?;
        Ok(())
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionMetadata {
    id: String,
    provider: String,
    title: String,
    cwd: String,
    updated_at: u64,
}

fn same_cwd(one: &str, two: &str, windows: bool) -> bool {
    if one.is_empty() || two.is_empty() {
        return false;
    }
    let normalize = |path: &str| {
        let slashes = path.replace('\\', "/");
        let path = slashes.trim_end_matches('/');
        let path = if path.is_empty() { "/" } else { path };
        if windows {
            path.to_lowercase()
        } else {
            path.to_string()
        }
    };
    normalize(one) == normalize(two)
}

fn filter_sessions(
    bytes: &[u8],
    cwd: &str,
    windows: bool,
) -> Result<Vec<crate::conversations::Conversation>, String> {
    let metadata: Vec<SessionMetadata> = parse_json(bytes)?;
    let mut conversations: Vec<_> = metadata
        .into_iter()
        .filter(|item| {
            item.provider == "trex"
                && crate::conversations::valid_id(&item.id)
                && same_cwd(&item.cwd, cwd, windows)
        })
        .map(|item| {
            let title: String = item
                .title
                .chars()
                .filter(|character| !character.is_control())
                .take(160)
                .collect();
            // Sin «[Imagen 1]» delante; si no queda nada más, mejor esa marca que una fila vacía.
            let typed = crate::conversations::prompt_title(&title);
            crate::conversations::Conversation {
                id: item.id,
                provider: "trex".into(),
                title: if typed.is_empty() { title } else { typed },
                cwd: item.cwd,
                updated_at: item.updated_at,
            }
        })
        .collect();
    conversations.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
    Ok(conversations)
}

#[command]
pub async fn trex_cli_conversations(
    name: String,
    config_dir: String,
    cwd: String,
) -> Result<Vec<crate::conversations::Conversation>, String> {
    crate::runtime::blocking(move || {
        if name.is_empty()
            || name.starts_with('-')
            || name.len() > 128
            || name.contains(['\r', '\n', '\0'])
        {
            return Err("El nombre del perfil no es válido.".into());
        }
        if cwd.trim().is_empty() || cwd.contains('\0') || config_dir.contains(['\r', '\n', '\0']) {
            return Err("La carpeta de las conversaciones no es válida.".into());
        }
        let mut command = cli_command(&installed_cli_path()?);
        if !config_dir.trim().is_empty() {
            command.env("TREX_HOME", crate::pty::expand_config_dir(&config_dir));
        }
        let bytes = run_cli_command(
            command,
            &["--profile", &name, "sessions", "list", "--json"],
            None,
        )?;
        filter_sessions(&bytes, &cwd, cfg!(windows))
    })
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_application_list_is_validated_and_normalised() {
        let list = |items: &[&str]| super::app_list(&items.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(list(&["blender"]).unwrap(), "blender");
        assert_eq!(list(&["hyperframes", "blender"]).unwrap(), "blender,hyperframes", "always in Trex's order");
        assert_eq!(list(&["github", "hyperframes", "blender"]).unwrap(), "blender,hyperframes,github");
        for bad in [&[][..], &["gimp"][..], &["blender", "blender"][..], &["blender", ""][..]] {
            assert!(list(bad).is_err(), "{bad:?}");
        }
    }
    #[test]
    fn the_cli_error_line_is_the_last_non_empty_line_without_its_prefix() {
        assert_eq!(super::cli_error_line(b"noise\ntrex-agent: PermissionError: add-ons folder is read-only\n\n"), "PermissionError: add-ons folder is read-only");
        assert_eq!(super::cli_error_line(b""), "");
        assert!(super::cli_error_line(&vec![b'x'; 5000]).chars().count() <= 300);
    }
    use super::*;

    #[test]
    fn only_exact_reserved_names_use_the_bundled_cli() {
        assert!(is_trex_command("trex-agent"));
        assert!(is_trex_command("trex-agent.exe"));
        for command in [
            "trex-agent --profile TREX1",
            "trex-agent-alias",
            "TREX-AGENT",
            "./trex-agent",
        ] {
            assert!(!is_trex_command(command));
        }
    }

    #[test]
    fn resolution_uses_the_application_directory() {
        let executable = Path::new(if cfg!(windows) {
            r"C:\Program Files\trex\trex.exe"
        } else {
            "/opt/trex/trex"
        });
        assert_eq!(
            sibling_cli(executable).unwrap(),
            executable.parent().unwrap().join(if cfg!(windows) {
                "trex-agent.exe"
            } else {
                "trex-agent"
            })
        );
    }

    #[test]
    fn returned_summaries_cannot_expose_a_cli_credential_field() {
        let summary: ProfileSummary = parse_json(br#"{"name":"TREX1","provider":"openai","baseUrl":"https://api.example.test","model":"test","hasApiKey":true,"apiKey":"do-not-return"}"#).unwrap();
        let json = serde_json::to_string(&summary).unwrap();
        assert!(!json.contains("do-not-return"));
        assert!(!json.contains("apiKey"));
        assert!(json.contains("hasApiKey"));
        assert_eq!(
            parse_json::<ProfileSummary>(b"secret invalid response")
                .err()
                .unwrap(),
            "Trex CLI devolvió una respuesta no válida."
        );
    }

    #[test]
    fn catalog_bridge_returns_only_model_metadata_and_allows_empty_remote_results() {
        let catalog = catalog_output(CliOutput {
            success: true,
            bytes: br#"{
          "source":"remote","apiKey":"never-return-this",
          "models":[{"id":"vendor/model","name":"A model","contextWindow":32768,
          "efforts":["low","high"],"inputModalities":["text","image"],"apiKey":"never-return-this"}]
        }"#
            .to_vec(),
        })
        .unwrap();
        let serialized = serde_json::to_string(&catalog).unwrap();
        assert!(!serialized.contains("never-return-this"));
        assert!(!serialized.contains("apiKey"));
        assert_eq!(catalog.models[0].id, "vendor/model");
        assert_eq!(catalog.models[0].context_window, Some(32768));
        assert!(catalog_output(CliOutput {
            success: true,
            bytes: br#"{"source":"remote","models":[]}"#.to_vec()
        })
        .unwrap()
        .models
        .is_empty());
        for payload in [
            br#"{"source":"fallback","models":[]}"#.as_slice(),
            br#"{"source":"remote","models":[{"id":" bad ","name":"bad"}]}"#.as_slice(),
            br#"{"source":"remote","models":[{"id":"bad\nmodel","name":"bad"}]}"#.as_slice(),
            br#"{"source":"remote","models":[{"id":"bad","name":"bad","contextWindow":0}]}"#
                .as_slice(),
        ] {
            assert!(catalog_output(CliOutput {
                success: true,
                bytes: payload.to_vec()
            })
            .is_err());
        }
    }

    #[test]
    fn catalog_errors_use_fixed_messages_without_echoing_upstream_diagnostics() {
        for code in [
            "unauthorized",
            "forbidden",
            "unsupported",
            "unavailable",
            "invalid_request",
            "invalid_response",
            "fake-secret",
        ] {
            let bytes = serde_json::to_vec(&serde_json::json!({"error":{"code":code,
                "message":"api_key=fake-secret","apiKey":"fake-secret"}}))
            .unwrap();
            let error = catalog_output(CliOutput {
                success: false,
                bytes,
            })
            .err()
            .unwrap();
            assert!(!error.contains("fake-secret"));
            assert!(!error.contains("api_key"));
            assert!(!error.contains("apiKey"));
        }
        assert_eq!(
            catalog_output(CliOutput {
                success: false,
                bytes: b"fake-secret".to_vec()
            })
            .err()
            .unwrap(),
            COMMAND_FAILED
        );
    }

    #[test]
    fn catalog_request_keeps_the_home_override_out_of_stdin() {
        let request: ModelCatalogRequest = serde_json::from_value(serde_json::json!({
            "name":"TREX2","provider":"minimax","baseUrl":"https://api.minimax.io/v1",
            "apiKey":"fake-transient-key","configDir":"test-private-home"
        }))
        .unwrap();
        assert_eq!(request.config_dir.as_deref(), Some("test-private-home"));
        let serialized = serde_json::to_value(&request).unwrap();
        assert_eq!(serialized["name"], "TREX2");
        assert_eq!(serialized["apiKey"], "fake-transient-key");
        assert!(serialized.get("configDir").is_none());
        assert!(
            serialized.get("model").is_none(),
            "catalog discovery must not require a model ID"
        );
    }

    #[test]
    fn output_limit_is_enforced_after_draining() {
        assert!(read_output(std::io::repeat(b'x').take((OUTPUT_LIMIT + 1) as u64)).is_err());
    }

    #[test]
    fn conversations_are_uuid_checked_and_confined_to_the_requested_directory() {
        let bytes = br#"[
          {"id":"a0a0a0a0-1111-4111-8111-a0a0a0a0a0a0","provider":"trex","title":"keep\nthis","cwd":"C:\\Work\\Project\\","updatedAt":10,"apiKey":"ignored"},
          {"id":"b0b0b0b0-1111-4111-8111-b0b0b0b0b0b0","provider":"trex","title":"other project","cwd":"C:/Work/Project-other","updatedAt":20},
          {"id":"../invalid","provider":"trex","title":"bad id","cwd":"c:/work/project","updatedAt":30},
          {"id":"c0c0c0c0-1111-4111-8111-c0c0c0c0c0c0","provider":"codex","title":"other provider","cwd":"c:/work/project","updatedAt":40}
        ]"#;
        let sessions = filter_sessions(bytes, "c:/work/project", true).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "keepthis");
        assert!(!serde_json::to_string(&sessions).unwrap().contains("apiKey"));
        assert!(filter_sessions(bytes, "c:/work/project", false)
            .unwrap()
            .is_empty());
        assert!(!same_cwd("/", "", false));
        assert!(!same_cwd("/Work/Project", "/work/project", false));
    }

    #[test]
    #[ignore = "requires TREX_TEST_CLI pointing to a built standalone CLI; management commands only"]
    fn management_roundtrip_uses_an_isolated_cli_home() {
        let binary = PathBuf::from(std::env::var_os("TREX_TEST_CLI").expect("set TREX_TEST_CLI"));
        assert!(binary.is_absolute() && binary.is_file());
        let home = std::env::temp_dir().join(format!(
            "trex-bridge-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        // The CLI creates its own private home instead of trusting inherited
        // access permissions on an already-created shared temporary directory.
        assert!(!home.exists());
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(home.clone());
        let invoke = |args: &[&str], input: Option<Vec<u8>>| {
            let mut command = cli_command(&binary);
            command.env("TREX_HOME", &home);
            run_cli_command(command, args, input)
        };
        let desktop: DesktopStatus = parse_json(&invoke(&["desktop-doctor", "--json"], None).unwrap()).unwrap();
        assert_eq!(desktop.coordinate_space, "physicalPixels");
        assert!(matches!(desktop.backend.as_str(), "windows" | "x11" | "unsupported"));
        let before: Vec<ProfileSummary> =
            parse_json(&invoke(&["profiles", "list", "--json"], None).unwrap()).unwrap();
        assert!(before.is_empty());
        let input = br#"{"name":"TREX1","provider":"custom","baseUrl":"https://example.test/v1","model":"mock-model","apiKey":"trex-fake-test-key"}"#.to_vec();
        let saved: ProfileSummary =
            parse_json(&invoke(&["profiles", "save", "--stdin-json"], Some(input)).unwrap())
                .unwrap();
        assert_eq!(saved.name, "TREX1");
        assert!(saved.has_api_key);
        assert!(!serde_json::to_string(&saved)
            .unwrap()
            .contains("trex-fake-test-key"));
        let profiles: Vec<ProfileSummary> =
            parse_json(&invoke(&["profiles", "list", "--json"], None).unwrap()).unwrap();
        assert_eq!(profiles.len(), 1);
        let sessions: Vec<SessionMetadata> = parse_json(
            &invoke(&["--profile", "TREX1", "sessions", "list", "--json"], None).unwrap(),
        )
        .unwrap();
        assert!(sessions.is_empty());
        let invalid = br#"{"name":"TREX2","provider":"invalid-provider","model":"mock","apiKey":"never-echo-this-key"}"#.to_vec();
        let error = invoke(&["profiles", "save", "--stdin-json"], Some(invalid)).unwrap_err();
        assert!(!error.contains("never-echo-this-key"));
        invoke(&["profiles", "remove", "TREX1"], None).unwrap();
        let after: Vec<ProfileSummary> =
            parse_json(&invoke(&["profiles", "list", "--json"], None).unwrap()).unwrap();
        assert!(after.is_empty());
    }
}

/// Bind desktop access to a fresh MCP process. The mode cannot be changed by a tool call.
#[command]
pub async fn trex_desktop_mcp_config(core: Core, mode: String, fast: Option<bool>, assist: Option<bool>) -> Result<serde_json::Value, String> {
    let fixed_mode = match mode.as_str() {
        "observe" => "plan",
        "qa" | "full" => "full",
        _ => return Err("Modo de escritorio no válido.".into()),
    };
    let binary = installed_cli_path()?;
    let command = binary.to_str().ok_or("La ruta del agente no es UTF-8 válida.")?;
    let mut args = vec!["desktop-mcp".to_owned(), "--mode".into(), fixed_mode.into()];
    if cfg!(windows) && fast == Some(true) {
        args.push("--fast".into());
        if assist==Some(true) {args.push("--assist".into());}
    }
    args.extend(aura_accent(&crate::config::load_settings(&core).window.theme).into_iter().flatten());
    Ok(serde_json::json!({"command":command,"args":args}))
}

/// El acento de Ajustes para el aura que se ve mientras Trex controla el equipo
/// (`--accent #rrggbb`), si es un color válido.
fn aura_accent(theme: &str) -> Option<[String; 2]> {
    let hex = theme.trim();
    let valid = hex.len() == 7 && hex.starts_with('#') && hex[1..].bytes().all(|byte| byte.is_ascii_hexdigit());
    valid.then(|| ["--accent".to_owned(), hex.to_owned()])
}

/// The applications a session may be given, in the order Trex lists them.
const APPS: [&str; 3] = ["blender", "hyperframes", "github"];

/// Validate and normalise the requested applications: known names only, no repeats, at least one.
fn app_list(requested: &[String]) -> Result<String, String> {
    let chosen: Vec<&str> = APPS.iter().copied().filter(|app| requested.iter().any(|r| r == app)).collect();
    if chosen.is_empty() || requested.iter().any(|r| !APPS.contains(&r.as_str())) || chosen.len() != requested.len() {
        return Err("Lista de aplicaciones no válida.".into());
    }
    Ok(chosen.join(","))
}

/// Bind application control (Blender, HyperFrames) to a fresh MCP process. The permission mode, the
/// project folder and the applications are fixed here: a tool call cannot change them.
#[command]
pub async fn trex_apps_mcp_config(mode: String, cwd: String, apps: Vec<String>) -> Result<serde_json::Value, String> {
    let fixed_mode = match mode.as_str() {
        "observe" => "plan",
        "qa" | "full" => "full",
        _ => return Err("Modo de aplicaciones no válido.".into()),
    };
    let list = app_list(&apps)?;
    let folder = Path::new(&cwd);
    if !folder.is_absolute() || !folder.is_dir() {
        return Err("La carpeta del proyecto no es válida.".into());
    }
    // A Trex CLI without this subcommand, or without --apps, would fail the whole session at start:
    // leave the applications out and say why.
    let help = crate::runtime::blocking(|| invoke_cli(&["apps-mcp", "--help"], None))
        .await
        .map_err(|_| "Actualiza Trex CLI para controlar aplicaciones.".to_string())?;
    if !String::from_utf8_lossy(&help).contains("--apps") {
        return Err("Actualiza Trex CLI para controlar aplicaciones.".into());
    }
    let binary = installed_cli_path()?;
    let command = binary.to_str().ok_or("La ruta del agente no es UTF-8 válida.")?;
    Ok(serde_json::json!({"command":command,"args":["apps-mcp","--mode",fixed_mode,"--cwd",cwd,"--apps",list]}))
}

/// Blender needs room to start (up to a minute); the other commands here stop at 15 s.
const BLENDER_TIMEOUT: Duration = Duration::from_secs(150);

/// The CLI prints its failure as one line on stderr (`trex-agent: <reason>`): keep that line so
/// Settings can say why, without echoing anything else.
fn cli_error_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let line = line.strip_prefix("trex-agent: ").unwrap_or(line);
    line.chars().take(300).collect()
}

/// Run `trex-agent <args>` with room for slow work (Blender starting, a skills download) and keep the
/// CLI's one-line error so Settings can say why it failed.
fn run_long_cli(binary: &Path, cli_args: &[&str], limit: Duration) -> Result<serde_json::Value, String> {
    let mut command = cli_command(binary);
    command.args(cli_args);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|_| "No se pudo iniciar Trex CLI.".to_string())?;
    let (out_tx, out_rx) = mpsc::sync_channel(1);
    let (err_tx, err_rx) = mpsc::sync_channel(1);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    thread::spawn(move || { let _ = out_tx.send(stdout.map(read_output).unwrap_or(Err(()))); });
    thread::spawn(move || { let _ = err_tx.send(stderr.map(read_output).unwrap_or(Err(()))); });
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("La acción tardó demasiado en responder.".into());
            }
        }
    };
    let wait = || deadline.saturating_duration_since(Instant::now()).max(Duration::from_secs(2));
    let stdout = out_rx.recv_timeout(wait()).ok().and_then(Result::ok).unwrap_or_default();
    let stderr = err_rx.recv_timeout(wait()).ok().and_then(Result::ok).unwrap_or_default();
    if !status.success() {
        let reason = cli_error_line(&stderr);
        return Err(if reason.is_empty() { "No se pudo completar la acción.".into() } else { reason });
    }
    parse_json(&stdout).map_err(|_| "Trex CLI devolvió una respuesta ilegible.".to_string())
}

fn run_blender_bridge(binary: &Path, verb: &str, file: Option<&str>) -> Result<serde_json::Value, String> {
    let mut cli_args = vec!["blender-bridge", verb];
    if let Some(file) = file {
        cli_args.extend(["--file", file]);
    }
    run_long_cli(binary, &cli_args, BLENDER_TIMEOUT)
}

/// Status, install, uninstall and open for Trex's Blender bridge (Settings → Integrations).
#[command]
pub async fn blender_bridge(action: String, file: Option<String>) -> Result<serde_json::Value, String> {
    let verb = match action.as_str() {
        "status" | "install" | "uninstall" | "open" => action,
        _ => return Err("Acción de Blender no válida.".into()),
    };
    if file.is_some() && verb != "open" {
        return Err("Solo se puede indicar un archivo al abrir Blender.".into());
    }
    let binary = installed_cli_path()?;
    crate::runtime::blocking(move || run_blender_bridge(&binary, &verb, file.as_deref())).await
}

/// HyperFrames status for Settings, and installing or updating its skills (explicit button only).
#[command]
pub async fn hyperframes_admin(action: String, cwd: String) -> Result<serde_json::Value, String> {
    let verb = match action.as_str() {
        "status" => "status",
        "skillsUpdate" => "skills-update",
        _ => return Err("Acción de HyperFrames no válida.".into()),
    };
    if !Path::new(&cwd).is_absolute() || !Path::new(&cwd).is_dir() {
        return Err("La carpeta del proyecto no es válida.".into());
    }
    let binary = installed_cli_path()?;
    crate::runtime::blocking(move || run_long_cli(&binary, &["hyperframes", verb, "--cwd", &cwd], Duration::from_secs(300))).await
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopStatus {
    available: bool,
    backend: String,
    monitors: Vec<DesktopMonitor>,
    coordinate_space: String,
    reason: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DesktopMonitor {
    id: u32,
    name: String,
    primary: bool,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale_factor: f64,
}

/// Read-only preflight. Does not capture the desktop, send input or open a model session.
#[command]
pub async fn trex_desktop_status() -> Result<DesktopStatus, String> {
    crate::runtime::blocking(|| parse_json(&invoke_cli(&["desktop-doctor", "--json"], None)?)).await
}

/// Control por accesibilidad (experimental): si el motor propio existe en esta
/// plataforma. No abre ni lee aplicaciones.
#[command]
pub async fn trex_a11y_status() -> Result<serde_json::Value, String> {
    crate::runtime::blocking(|| parse_json(&invoke_cli(&["a11y-doctor", "--json"], None)?)).await
}

/// Servidor de accesibilidad de una sesión (motor propio), con el modo fijado al
/// arrancar. Antes comprueba que se pueda usar, para avisar en el chat en vez de
/// arrancar un servidor que fallaría.
#[command]
pub async fn trex_a11y_mcp_config(core: Core, mode: String, session_id: Option<String>) -> Result<serde_json::Value, String> {
    let fixed_mode = match mode.as_str() {
        "observe" => "plan",
        "qa" | "full" => "full",
        _ => return Err("Modo de control por accesibilidad no válido.".into()),
    };
    let settings = crate::config::load_settings(&core);
    let status: serde_json::Value = crate::runtime::blocking(|| parse_json(&invoke_cli(&["a11y-doctor", "--json"], None)?)).await
        .map_err(|_| "Actualiza Trex CLI para usar el control por accesibilidad.".to_string())?;
    a11y_ready(&status)?;
    let binary = installed_cli_path()?;
    let command = binary.to_str().ok_or("La ruta del agente no es UTF-8 válida.")?;
    let mut args = vec!["a11y-mcp".to_owned(), "--mode".into(), fixed_mode.into()];
    if settings.engine.a11y_fast && status["fast"] == true {
        args.push("--fast".into());
    }
    // Atajos de teclado solo con el permiso de Ajustes (y nunca al planificar: el motor lo impide).
    if settings.engine.a11y_keyboard {
        args.push("--keyboard".into());
    }
    if settings.engine.a11y_window_capture && status["windowCapture"] == true {
        args.push("--window-capture".into());
    }
    if let Some(session_id) = session_id {
        let path = accessibility_scope_path(&core, &session_id)?;
        if status["windowScope"] == true {
            args.extend(["--window-scope".into(), path.to_str().ok_or("Ruta de ventanas compartidas no válida.")?.to_owned()]);
        } else if path.try_exists().map_err(|error| error.to_string())? {
            return Err("Actualiza Trex CLI para aplicar la selección de ventanas de este chat.".into());
        }
    }
    args.extend(aura_accent(&settings.window.theme).into_iter().flatten());
    Ok(serde_json::json!({"command":command,"args":args}))
}

fn accessibility_scope_path(core: &Core, session_id: &str) -> Result<std::path::PathBuf, String> {
    use sha2::{Digest, Sha256};
    if session_id.is_empty() || session_id.len() > 512 {
        return Err("Identificador de chat no válido.".into());
    }
    let key = format!("{:x}", Sha256::digest(session_id.as_bytes()));
    Ok(crate::config::config_path(core)?.with_file_name(format!("a11y-windows-{key}.json")))
}

/// Window inventory is for the local picker. The agent has its own scoped list.
#[command]
pub async fn trex_a11y_windows(core: Core, session_id: String) -> Result<serde_json::Value, String> {
    let path = accessibility_scope_path(&core, &session_id)?;
    crate::runtime::blocking(move || {
        let selected: Option<Vec<String>> = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        };
        let windows: serde_json::Value = parse_json(&invoke_cli(&["a11y-windows"], None)?)?;
        Ok(serde_json::json!({"windows": windows, "selected": selected}))
    }).await
}

#[command]
pub async fn trex_a11y_save_scope(core: Core, session_id: String, selected: Option<Vec<String>>) -> Result<(), String> {
    let path = accessibility_scope_path(&core, &session_id)?;
    if selected.as_ref().is_some_and(|tokens| tokens.len() > 100 || tokens.iter().any(|token| {
        token.is_empty() || token.len() > 128 || !token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b':')
    })) {
        return Err("La selección de ventanas no es válida.".into());
    }
    crate::runtime::blocking(move || {
        let json = serde_json::to_vec(&selected).map_err(|error| error.to_string())?;
        crate::config::write_atomic(&path, &json).map_err(|error| error.to_string())
    }).await
}

/// Si el motor propio se puede usar aquí, o por qué no.
fn a11y_ready(status: &serde_json::Value) -> Result<(), String> {
    if status["available"] == true {
        return Ok(());
    }
    Err(match status["reason"].as_str() {
        Some("a11yBusUnavailable") | Some("sessionBusUnavailable") => {
            "El bus de accesibilidad (AT-SPI) no responde: instala at-spi2-core e inicia sesión en un escritorio gráfico.".into()
        }
        Some("a11yPermissionMissing") => {
            "macOS aún no le ha dado a trex el permiso de Accesibilidad. Concédelo en Ajustes → Control del equipo → Accesibilidad y abre un chat nuevo.".into()
        }
        _ => "El control por accesibilidad no está disponible en este sistema.".into(),
    })
}

#[cfg(test)]
mod a11y_engine_tests {
    use super::{a11y_ready, aura_accent};
    use serde_json::json;

    #[test]
    fn only_a_hex_accent_reaches_the_aura() {
        assert_eq!(aura_accent(" #dcaa4a "), Some(["--accent".to_owned(), "#dcaa4a".to_owned()]));
        for wrong in ["dcaa4a", "#dca", "#zzzzzz", "", "#dcaa4a; rm"] {
            assert_eq!(aura_accent(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_builtin_engine_is_used_where_it_exists() {
        assert_eq!(a11y_ready(&json!({"available": true, "engine": "trex"})), Ok(()));
        assert!(a11y_ready(&json!({"available": false, "engine": "trex", "reason": "unsupportedPlatform"})).unwrap_err().contains("no está disponible en este sistema"));
        assert!(a11y_ready(&json!({"available": false, "engine": "trex", "platform": "macos", "reason": "a11yPermissionMissing"})).unwrap_err().contains("permiso de Accesibilidad"));
        assert!(a11y_ready(&json!({"available": false, "engine": "trex", "platform": "linux", "reason": "a11yBusUnavailable"})).unwrap_err().contains("AT-SPI"));
        // Un Trex CLI anterior respondía con otro formato: no se da por disponible.
        assert!(a11y_ready(&json!({"native": {"available": true}})).is_err());
    }
}
