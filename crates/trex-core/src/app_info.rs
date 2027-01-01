//! Lo que la interfaz pregunta al arrancar: el sistema, la carpeta personal, los shells disponibles y la versión.
use serde::Serialize;

use crate::pty::{self, ClaudeInfo};
use crate::runtime::blocking;
use crate::{command, config, Core};

fn is_windows() -> bool {
    cfg!(windows)
}

/// Comprueba si un ejecutable existe en el PATH (con extensiones en Windows).
pub(crate) fn exists_in_path(program: &str) -> bool {
    let path = match std::env::var_os("PATH") {
        Some(p) => p,
        None => return false,
    };
    let exts: Vec<String> = if is_windows() {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .map(|s| s.trim().to_ascii_lowercase())
            .collect()
    } else {
        vec![]
    };
    for dir in std::env::split_paths(&path) {
        if dir.join(program).is_file() {
            return true;
        }
        if is_windows() {
            for ext in &exts {
                if dir.join(format!("{program}{ext}")).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

fn file_exists(p: &str) -> bool {
    std::path::Path::new(p).is_file()
}

fn home_dir() -> String {
    let var = if is_windows() { "USERPROFILE" } else { "HOME" };
    std::env::var(var)
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellOption {
    id: String,
    label: String,
    available: bool,
    program: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    platform: String,
    home_dir: String,
    config_path: String,
    default_shell_name: String,
    shell_options: Vec<ShellOption>,
    version: String,
}

fn shell_options() -> (String, Vec<ShellOption>) {
    let mut options: Vec<ShellOption> = Vec::new();

    if is_windows() {
        let pwsh7 = r"C:\Program Files\PowerShell\7\pwsh.exe";
        let has_pwsh = exists_in_path("pwsh") || file_exists(pwsh7);
        let git_bash = [r"C:\Program Files\Git\bin\bash.exe", r"C:\Program Files (x86)\Git\bin\bash.exe"]
            .iter()
            .find(|p| file_exists(p))
            .map(|p| p.to_string())
            .unwrap_or_default();
        let wsl = r"C:\Windows\System32\wsl.exe";

        let default_label = if has_pwsh {
            "Predeterminado (PowerShell 7)".to_string()
        } else {
            "Predeterminado (Windows PowerShell)".to_string()
        };
        options.push(ShellOption {
            id: "default".into(),
            label: default_label.clone(),
            available: true,
            program: if has_pwsh {
                "pwsh.exe".into()
            } else {
                "powershell.exe".into()
            },
        });
        options.push(ShellOption {
            id: "powershell".into(),
            label: "Windows PowerShell".into(),
            available: true,
            program: "powershell.exe".into(),
        });
        options.push(ShellOption {
            id: "pwsh".into(),
            label: "PowerShell 7".into(),
            available: has_pwsh,
            program: if has_pwsh { "pwsh.exe".into() } else { String::new() },
        });
        options.push(ShellOption {
            id: "cmd".into(),
            label: "Símbolo del sistema (cmd)".into(),
            available: true,
            program: "cmd.exe".into(),
        });
        options.push(ShellOption {
            id: "gitbash".into(),
            label: "Git Bash".into(),
            available: !git_bash.is_empty(),
            program: git_bash,
        });
        options.push(ShellOption {
            id: "wsl".into(),
            label: "WSL".into(),
            available: file_exists(wsl),
            program: if file_exists(wsl) { wsl.into() } else { String::new() },
        });

        (default_label, options)
    } else {
        let shell_env = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        let base = std::path::Path::new(&shell_env)
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| "shell".into());

        options.push(ShellOption {
            id: "default".into(),
            label: format!("Predeterminado ({base})"),
            available: true,
            program: shell_env.clone(),
        });
        for (id, label, program) in [
            ("bash", "Bash", "/bin/bash"),
            ("zsh", "Zsh", "/bin/zsh"),
            ("fish", "Fish", "/bin/fish"),
            ("sh", "sh", "/bin/sh"),
        ] {
            let available = file_exists(program) || exists_in_path(id);
            options.push(ShellOption {
                id: id.into(),
                label: label.into(),
                available,
                program: if available { program.into() } else { String::new() },
            });
        }

        (format!("Predeterminado ({base})"), options)
    }
}

#[command]
pub async fn app_info(core: Core) -> Result<AppInfo, String> {
    let (default_shell_name, options) = blocking(|| Ok(shell_options())).await?;
    Ok(AppInfo {
        platform: if is_windows() {
            "windows".into()
        } else if cfg!(target_os = "macos") {
            "macos".into()
        } else {
            "linux".into()
        },
        home_dir: home_dir(),
        config_path: config::config_path(&core)?.to_string_lossy().to_string(),
        default_shell_name,
        shell_options: options,
        version: core.host().version(),
    })
}

// Leer la versión de un CLI lanza un proceso y espera su respuesta.

#[command]
pub async fn detect_claude() -> Result<ClaudeInfo, String> { blocking(|| Ok(pty::detect_claude())).await }

#[command]
pub async fn detect_codex() -> Result<ClaudeInfo, String> { blocking(|| Ok(pty::detect_codex())).await }
