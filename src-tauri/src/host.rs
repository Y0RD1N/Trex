//! El escritorio como anfitrión del núcleo (`trex-core`): le dice dónde están sus carpetas, lleva sus
//! avisos a la ventana y le pasa los comandos que son suyos.
use std::path::PathBuf;

use serde_json::Value;
use tauri::ipc::{Invoke, InvokeBody, InvokeError};
use tauri::{AppHandle, Emitter, Manager};
use trex_core::{commands, config::Settings, Asset, Core, Host};

struct Desktop(AppHandle);

impl Host for Desktop {
    fn data_dir(&self) -> Result<PathBuf, String> { self.0.path().app_data_dir().map_err(|error| error.to_string()) }

    fn config_dir(&self) -> Result<PathBuf, String> { self.0.path().app_config_dir().map_err(|error| error.to_string()) }

    fn local_data_dir(&self) -> Result<PathBuf, String> { self.0.path().app_local_data_dir().map_err(|error| error.to_string()) }

    fn resource_dir(&self) -> Option<PathBuf> { self.0.path().resource_dir().ok() }

    fn emit(&self, event: &str, payload: Value) {
        if event == "browser-bridge://status" { crate::engine::browser_changed(&self.0); }
        if event == "voice://thinking" { crate::voice::thinking(&self.0, &payload); }
        let _ = self.0.emit(event, payload);
    }

    fn settings_saved(&self, settings: &Settings) {
        crate::tray::apply(&self.0, settings.window.close_to_tray);
        crate::engine::saved(&self.0, settings.window.local_server);
    }

    fn in_front(&self) -> bool { self.0.webview_windows().values().any(|window| window.is_focused().unwrap_or(false)) }

    fn asset(&self, path: &str) -> Option<Asset> {
        self.0.asset_resolver().get(path.to_owned()).map(|asset| Asset { bytes: asset.bytes, mime: asset.mime_type })
    }

    fn version(&self) -> String { self.0.package_info().version.to_string() }
}

/// Crea el núcleo y lo deja en el estado de la app.
pub fn install(app: &AppHandle) { app.manage(Core::new(Desktop(app.clone()))); }

/// El núcleo de esta app.
pub fn core(app: &AppHandle) -> Core { app.state::<Core>().inner().clone() }

/// Atiende lo que pide la ventana con `invoke`: primero la tabla del núcleo y, lo que no esté en ella, `window`.
pub fn answer(invoke: Invoke, window: impl Fn(Invoke) -> bool) -> bool {
    let name = invoke.message.command();
    if name == crate::engine::CALL { crate::engine::answer(invoke); return true; }
    if commands::find(name).is_none() { return window(invoke); }
    let args = match invoke.message.payload() {
        InvokeBody::Json(args) => args.clone(),
        InvokeBody::Raw(_) => Value::Null,
    };
    // Un comando que no es `async` ya terminó al volver de `call`: en el hilo principal y en el orden en
    // que la ventana lo pidió. Solo se espera a los demás.
    let answer = invoke.message.webview_ref().state::<Core>().call(name, args);
    invoke.resolver.respond_async(async move { answer.await.map_err(InvokeError) });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// Los de `window_commands`, leídos del código: la macro de Tauri no deja enumerarlos.
    fn window_commands() -> BTreeSet<&'static str> {
        let (_, list) = include_str!("lib.rs").split_once("tauri::generate_handler![").unwrap();
        let (list, _) = list.split_once(']').unwrap();
        list.split(',').filter_map(|entry| entry.trim().rsplit("::").next()).filter(|name| !name.is_empty()).collect()
    }

    fn sources(folder: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(folder).unwrap().flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() { return sources(&path); }
            let source = path.extension().is_some_and(|extension| extension == "ts" || extension == "tsx");
            source.then_some(path).into_iter().collect()
        }).collect()
    }

    /// El primer argumento de cada llamada a `function`, tal como está escrito: `invoke("…")`, `invoke<T>("…")`.
    fn first_arguments<'a>(source: &'a str, function: &str) -> Vec<&'a str> {
        source.match_indices(function).filter_map(|(at, _)| {
            let part_of_another_name = source[..at].ends_with(|before: char| before.is_alphanumeric() || before == '_' || before == '.');
            let rest = &source[at + function.len()..];
            let open = if rest.starts_with('<') { rest.find(">(")? + 1 } else { 0 };
            rest[open..].strip_prefix('(').filter(|_| !part_of_another_name).map(str::trim_start)
        }).collect()
    }

    fn literal(argument: &str) -> Option<&str> { argument.strip_prefix('"')?.split_once('"').map(|(name, _)| name) }

    /// Los comandos que pide un archivo de la ventana.
    fn requested(source: &str) -> Vec<String> {
        first_arguments(source, "invoke").into_iter().flat_map(|argument| {
            if let Some(name) = literal(argument) { return vec![name.to_owned()]; }
            // El nombre viene de los `call("…")` del mismo archivo, a veces tras un prefijo: `message_queue_${command}`.
            let prefix = argument.strip_prefix('`').and_then(|text| text.split_once("${")).map_or("", |(prefix, _)| prefix);
            let names: Vec<_> = first_arguments(source, "call").into_iter().filter_map(literal).map(|name| format!("{prefix}{name}")).collect();
            assert!(!names.is_empty(), "no se sabe qué comando pide invoke({}", argument.lines().next().unwrap_or_default());
            names
        }).collect()
    }

    #[test]
    fn every_command_the_window_asks_for_exists() {
        let window = window_commands();
        let mut asked = BTreeSet::new();
        for path in sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../src")) {
            for name in requested(&std::fs::read_to_string(&path).unwrap()) {
                assert!(commands::find(&name).is_some() || window.contains(name.as_str()) || name == crate::engine::CALL, "{} pide «{name}» y nadie lo atiende", path.display());
                asked.insert(name);
            }
        }
        assert!(asked.len() > 180 && asked.contains("message_queue_claim_direct") && asked.contains("app_quit"), "{asked:?}");
    }

    #[test]
    fn a_command_belongs_either_to_the_core_or_to_the_window() {
        let window = window_commands();
        assert!(window.contains("pty_spawn") && window.contains("app_quit"), "{window:?}");
        let repeated: Vec<_> = window.into_iter().filter(|name| commands::find(name).is_some()).collect();
        assert!(repeated.is_empty(), "el núcleo contestaría siempre por la ventana: {repeated:?}");
    }

    #[test]
    fn the_core_is_released_with_the_version_of_the_app() {
        let version = concat!("\nversion = \"", env!("CARGO_PKG_VERSION"), "\"");
        assert!(include_str!("../../crates/Cargo.toml").replace('\r', "").contains(version), "crates/Cargo.toml lleva otra versión");
    }
}
