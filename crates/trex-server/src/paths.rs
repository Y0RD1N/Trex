//! Dónde guarda sus cosas el servidor.
//!
//! Por su cuenta no usa las carpetas del escritorio (`com.trex.app`): los dos pueden estar en marcha en el
//! mismo equipo sin pisarse. Si la persona activó «Los chats siguen al cerrar trex», los dos son uno: el
//! servidor trabaja con los datos del escritorio y solo tiene aparte su socket, su registro y sus ajustes.
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use trex_protocol::local::private_dir;

const NAME: &str = "trex-server";
pub const VARIABLE: &str = "TREX_DATA_DIR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System { Linux, MacOs, Windows }

impl System {
    pub const HERE: Self = if cfg!(windows) { Self::Windows } else if cfg!(target_os = "macos") { Self::MacOs } else { Self::Linux };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Donde está su socket y apunta lo que pasa.
    pub home: PathBuf,
    /// Todo lo que va guardando.
    pub data: PathBuf,
    /// Lo que pesa y no sigue a la persona a otro equipo: adjuntos y programas descargados.
    pub local: PathBuf,
    /// Los ajustes.
    pub config: PathBuf,
    /// `config.json` del escritorio, si este servidor es el suyo.
    pub desktop: Option<PathBuf>,
}

/// El escritorio que usa la persona. Los de prueba tienen otro.
const DESKTOP: &str = "com.trex.app";

/// Las carpetas que se eligieron, si se eligió algo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    Folder(PathBuf),
    /// Las del escritorio con este identificador.
    Desktop(String),
}

/// `--desktop` y `--data-dir` mandan sobre `TREX_DATA_DIR`.
pub fn chosen(folder: Option<PathBuf>, desktop: Option<String>) -> Option<Chosen> {
    if let Some(desktop) = desktop { return Some(Chosen::Desktop(desktop)); }
    folder.or_else(|| std::env::var_os(VARIABLE).map(PathBuf::from)).filter(|path| !path.as_os_str().is_empty()).map(Chosen::Folder)
}

impl Paths {
    /// Con una carpeta elegida, los ajustes van también dentro: así se puede tener un segundo
    /// servidor, o probar, sin tocar nada del primero.
    pub fn resolve(chosen: Option<Chosen>) -> Result<Self, String> {
        let env = |name: &str| std::env::var_os(name);
        match chosen {
            Some(Chosen::Folder(chosen)) => {
                let data = std::path::absolute(&chosen).map_err(|error| format!("No vale la carpeta «{}»: {error}", chosen.display()))?;
                Ok(Self::alone(data.clone(), data))
            }
            Some(Chosen::Desktop(desktop)) => {
                let plain = !desktop.is_empty() && desktop.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')) && !desktop.contains("..");
                if plain { Self::of_desktop(System::HERE, env, &desktop) } else { Err(format!("«{desktop}» no es el identificador de Trex.")) }
            }
            None => match Self::of_desktop(System::HERE, env, DESKTOP) {
                // Un servidor por equipo: el que ya usa la ventana.
                Ok(paths) if paths.desktop.as_deref().is_some_and(uses_server) => Ok(paths),
                _ => Self::standard(),
            },
        }
    }

    /// Dónde puede haber un servidor de esta persona: el que iría ahora, el que va por su cuenta y el de la ventana.
    pub fn homes(chosen: Option<Chosen>) -> Result<Vec<PathBuf>, String> {
        let mut homes = vec![Self::resolve(chosen.clone())?.home];
        if chosen.is_none() {
            for other in [Self::standard()?.home, Self::resolve(Some(Chosen::Desktop(DESKTOP.into())))?.home] { if !homes.contains(&other) { homes.push(other); } }
        }
        Ok(homes)
    }

    /// Las del servidor por su cuenta.
    pub fn standard() -> Result<Self, String> { Self::of(System::HERE, |name| std::env::var_os(name)) }

    fn alone(data: PathBuf, config: PathBuf) -> Self { Self { home: data.clone(), local: data.clone(), data, config, desktop: None } }

    /// Las que Tauri da al escritorio, y dentro una para lo que es solo del servidor.
    fn of_desktop(system: System, env: impl Fn(&str) -> Option<OsString>, name: &str) -> Result<Self, String> {
        let sibling = |paths: PathBuf| paths.parent().unwrap_or(&paths).join(name);
        let local = match system {
            System::Windows => Some(env("LOCALAPPDATA").map(PathBuf::from).filter(|path| path.is_absolute()).ok_or("Falta la variable LOCALAPPDATA.")?.join(name)),
            _ => None,
        };
        let usual = Self::of(system, env)?;
        let data = sibling(usual.data);
        let home = data.join("server");
        Ok(Self { local: local.unwrap_or_else(|| data.clone()), desktop: Some(sibling(usual.config).join("config.json")), config: home.clone(), home, data })
    }

    /// Las de cada sistema.
    fn of(system: System, env: impl Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        // Una ruta relativa en estas variables no vale: lo dice la especificación de XDG.
        let folder = |name: &str| env(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let home = |name: &str| {
            folder(name).ok_or_else(|| format!("No se sabe cuál es tu carpeta personal: falta la variable {name}. Elige una con --data-dir."))
        };
        let both = |path: PathBuf| Self::alone(path.clone(), path);
        Ok(match system {
            System::Linux => {
                let base = |name: &str, usual: &str| folder(name).map_or_else(|| home("HOME").map(|home| home.join(usual)), Ok);
                Self::alone(base("XDG_DATA_HOME", ".local/share")?.join(NAME), base("XDG_CONFIG_HOME", ".config")?.join(NAME))
            }
            System::MacOs => both(home("HOME")?.join("Library/Application Support").join(NAME)),
            System::Windows => both(home("APPDATA")?.join(NAME)),
        })
    }

    /// Las mismas, cuando quien guarda es el servidor y la ventana solo enseña: sus ajustes son los del escritorio, sin una copia aparte.
    pub fn owned(self) -> Self {
        let Some(config) = self.desktop.as_ref().and_then(|config| config.parent()).map(Path::to_path_buf) else { return self };
        Self { config, desktop: None, ..self }
    }

    /// Las crea si faltan, cerradas a los demás usuarios del equipo.
    pub fn create(&self) -> Result<(), String> {
        // Las del escritorio las crea él, con los permisos que él decide.
        let own = if self.desktop.is_some() { vec![&self.home] } else { vec![&self.data, &self.config, &self.home] };
        for dir in own {
            private_dir(dir).map_err(|error| format!("No se puede usar la carpeta {}: {error}", dir.display()))?;
        }
        Ok(())
    }
}

/// Si en ese escritorio está activado el servidor de este equipo.
fn uses_server(config: &Path) -> bool {
    std::fs::read(config).ok().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok()).is_some_and(|config| config["settings"]["localServer"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Absoluta en el sistema en el que corre la prueba.
    const ROOT: &str = if cfg!(windows) { r"C:\casa" } else { "/casa" };

    fn of(system: System, set: &[(&str, &str)]) -> Result<Paths, String> {
        Paths::of(system, |name| set.iter().find(|(key, _)| *key == name).map(|(_, value)| value.into()))
    }

    #[test]
    fn each_system_keeps_things_where_its_programs_do() {
        let home = PathBuf::from(ROOT);
        let linux = of(System::Linux, &[("HOME", ROOT)]).unwrap();
        assert_eq!((linux.data, linux.config), (home.join(".local/share/trex-server"), home.join(".config/trex-server")));
        let mac = of(System::MacOs, &[("HOME", ROOT)]).unwrap();
        assert_eq!((&mac.data, &mac.config), (&home.join("Library/Application Support/trex-server"), &mac.data));
        let windows = of(System::Windows, &[("APPDATA", ROOT)]).unwrap();
        assert_eq!((&windows.data, &windows.config), (&home.join("trex-server"), &windows.data));
    }

    #[test]
    fn xdg_wins_when_it_is_absolute() {
        let other = PathBuf::from(ROOT).join("otra");
        let set = [("HOME", ROOT), ("XDG_DATA_HOME", other.to_str().unwrap()), ("XDG_CONFIG_HOME", "relativa")];
        let paths = of(System::Linux, &set).unwrap();
        assert_eq!((paths.data, paths.config), (other.join("trex-server"), PathBuf::from(ROOT).join(".config/trex-server")));
    }

    #[test]
    fn without_a_home_the_way_out_is_explained() {
        let error = of(System::Linux, &[]).unwrap_err();
        assert!(error.contains("HOME") && error.contains("--data-dir"), "{error}");
    }

    #[test]
    fn a_chosen_folder_holds_everything_and_becomes_absolute() {
        let paths = Paths::resolve(Some(Chosen::Folder("datos de prueba".into()))).unwrap();
        assert_eq!((&paths.data, &paths.config), (&std::env::current_dir().unwrap().join("datos de prueba"), &paths.data));
        assert_eq!(chosen(Some("".into()), None), None);
    }

    #[test]
    fn the_server_of_the_desktop_shares_its_data_and_keeps_its_own_corner() {
        let (home, other) = (PathBuf::from(ROOT), PathBuf::from(ROOT).join("local"));
        let desktop = |system, set: &[(&str, &str)]| Paths::of_desktop(system, |name| set.iter().find(|(key, _)| *key == name).map(|(_, value)| value.into()), "com.trex.app").unwrap();
        let windows = desktop(System::Windows, &[("APPDATA", ROOT), ("LOCALAPPDATA", other.to_str().unwrap())]);
        let data = home.join("com.trex.app");
        assert_eq!(windows, Paths { home: data.join("server"), config: data.join("server"), local: other.join("com.trex.app"), desktop: Some(data.join("config.json")), data });
        let linux = desktop(System::Linux, &[("HOME", ROOT)]);
        let data = home.join(".local/share/com.trex.app");
        assert_eq!((&linux.local, linux.desktop.as_ref()), (&data, Some(&home.join(".config/com.trex.app/config.json"))));
        assert_eq!((&linux.home, &linux.data), (&data.join("server"), &data));
        // Sin la ventana de antes, los ajustes de verdad los lleva él.
        let owned = linux.owned();
        assert_eq!((owned.home, owned.data, owned.config, owned.desktop), (data.join("server"), data, home.join(".config/com.trex.app"), None));
        assert_eq!(Paths::homes(Some(Chosen::Desktop("com.trex.otra".into()))).unwrap().len(), 1, "si se eligió uno, solo ese");
        assert_eq!(Paths::homes(None).unwrap().len(), 2);
        for wrong in ["", "../otra", "a/b", "a\\b", ".."] { assert!(Paths::resolve(Some(Chosen::Desktop(wrong.into()))).is_err(), "{wrong}"); }
    }

    #[test]
    fn it_is_used_only_when_the_person_turned_it_on() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.json");
        assert!(!uses_server(&config));
        for (text, on) in [("{", false), (r#"{"settings":{}}"#, false), (r#"{"settings":{"localServer":"true"}}"#, false), (r#"{"settings":{"localServer":true}}"#, true)] {
            std::fs::write(&config, text).unwrap();
            assert_eq!(uses_server(&config), on, "{text}");
        }
    }

    #[test]
    fn the_folders_are_created_for_their_owner_only() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::alone(root.path().join("a/datos"), root.path().join("a/ajustes"));
        paths.create().unwrap();
        paths.create().unwrap();
        assert!(paths.data.is_dir() && paths.config.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&paths.data).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
}
