//! Abrir, enseñar en su carpeta y guardar los archivos de un chat. Los de un servidor de otro equipo se traen antes a este, y lo que se
//! adjunta allí se le manda.
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use gpui_kit::{App, Task};
use serde_json::{json, Value};

use crate::far;
use crate::link::{run, Link, CUT as LOST};
use crate::over::say;

/// Lo más grande que se puede mandar a otro equipo, como desde el móvil.
const HEAVIEST: u64 = 100 * 1024 * 1024;
/// Lo que se manda en cada viaje.
const PART: usize = 4 * 1024 * 1024;

/// Tipos que el sistema ejecuta (o instala) al «abrirlos» en vez de mostrarlos.
const RUNNABLE: &[&str] = &[
    // Windows: programas, instaladores, guiones del sistema y accesos directos.
    "exe", "com", "scr", "pif", "cpl", "msi", "msp", "mst", "bat", "cmd", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta",
    "lnk", "url", "scf", "reg", "msc", "jar", "chm", "appref-ms", "application", "diagcab", "settingcontent-ms", "library-ms",
    // Intérpretes que suelen quedar asociados al doble clic.
    "py", "pyw", "rb", "pl",
    // macOS y Linux.
    "app", "command", "pkg", "dmg", "workflow", "action", "desktop", "appimage", "run", "sh",
];

/// La ruta la propone el asistente: «abrir» nunca debe poner en marcha un programa.
fn runs_when_opened(path: &Path) -> bool {
    // Windows ignora puntos y espacios finales: «factura.pdf.exe.» es un .exe.
    let name = path.file_name().map(|name| name.to_string_lossy().trim_end_matches(['.', ' ']).to_ascii_lowercase()).unwrap_or_default();
    if name.rsplit_once('.').is_some_and(|(_, ending)| RUNNABLE.contains(&ending)) { return true; }
    // En Unix un archivo sin extensión con permiso de ejecución también es un programa.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !name.contains('.') && std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0) { return true; }
    }
    false
}

pub fn expand(path: &str) -> PathBuf {
    let home = || std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match (path.strip_prefix("~/"), home()) { (Some(rest), Some(home)) => PathBuf::from(home).join(rest), _ => path.into() }
}

/// Donde se deja lo que se trae de otros equipos. Es de paso: [`sweep`] lo vacía.
fn brought() -> PathBuf { std::env::temp_dir().join("trex-de-otros-equipos") }

/// Borra lo que se trajo hace más de un día.
pub fn sweep() {
    for entry in std::fs::read_dir(brought()).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|meta| meta.modified()).is_ok_and(|when| when.elapsed().is_ok_and(|age| age.as_secs() > 86_400));
        if old { let _ = std::fs::remove_dir_all(entry.path()); }
    }
}

/// El nombre con el que se deja aquí: uno de otro sistema puede llevar letras que este no admite.
fn safe(path: &str) -> String {
    let name: String = far::bare(path).rsplit('/').next().unwrap_or_default().chars().map(|letter| if letter.is_control() || "<>:\"|?*\\".contains(letter) { '_' } else { letter }).collect();
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() { "archivo".into() } else { name.into() }
}

/// Trae de otro equipo los primeros `most` bytes de un archivo. Contesta dónde quedó y cuánto mide el original.
pub fn bring(path: &str, most: u64, cx: &App) -> Task<Result<(PathBuf, u64), String>> {
    use std::hash::{BuildHasher, RandomState};
    let (link, path) = (cx.global::<Link>().clone(), path.to_string());
    cx.background_executor().spawn(async move {
        // Cada vez en una carpeta nueva: el de antes puede estar abierto en un programa.
        let folder = brought().join(format!("{:016x}", RandomState::new().hash_one(&path)));
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        let to = folder.join(safe(&path));
        let mut file = std::fs::File::create(&to).map_err(|error| error.to_string())?;
        let mut read = 0;
        loop {
            let part = link.ask("desk.run", json!({ "command": "read_file_part", "args": { "path": path, "from": read } })).await.map_err(|_| LOST)??;
            let (bytes, size) = (STANDARD.decode(part["data"].as_str().unwrap_or_default()).map_err(|error| error.to_string())?, part["size"].as_u64().unwrap_or(0));
            file.write_all(&bytes).map_err(|error| error.to_string())?;
            read += bytes.len() as u64;
            if bytes.is_empty() || read >= size.min(most) { return Ok((to, size)); }
        }
    })
}

/// Manda un archivo de este equipo al servidor de `near`. Contesta dónde lo dejó.
pub fn send(path: PathBuf, near: &str, cx: &App) -> Task<Result<String, String>> {
    let (link, near) = (cx.global::<Link>().clone(), near.to_string());
    cx.background_executor().spawn(async move {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let fail = |error: std::io::Error| format!("No se pudo leer «{name}»: {error}");
        let mut file = std::fs::File::open(&path).map_err(fail)?;
        if file.metadata().map_err(fail)?.len() > HEAVIEST { return Err(format!("«{name}» pesa más de 100 MB: cópialo tú a ese equipo.")); }
        let mut to = Value::Null;
        loop {
            let mut part = Vec::new();
            (&mut file).take(PART as u64).read_to_end(&mut part).map_err(fail)?;
            if part.is_empty() && !to.is_null() { break; }
            to = link.ask_to(far::server_of(&near), "desk.run", json!({ "command": "attach_file_part", "args": { "name": name, "data": STANDARD.encode(&part), "to": to } })).await.map_err(|_| LOST)??;
            if part.len() < PART { break; }
        }
        to.as_str().map(String::from).ok_or_else(|| LOST.into())
    })
}

/// Copia un archivo de un chat a donde eligió la persona en este equipo.
pub fn copy_to(path: &str, to: PathBuf, cx: &App) -> Task<Result<(), String>> {
    if far::server_of(path).is_none() { let answer = run("save_file_copy", json!({ "from": path, "to": to }), cx); return cx.background_executor().spawn(async move { answer.await.map_err(|_| "El servidor no contestó.")?.map(|_| ()) }); }
    let brought = bring(path, u64::MAX, cx);
    cx.background_executor().spawn(async move { let (from, _) = brought.await?; std::fs::copy(from, &to).map(|_| ()).map_err(|error| format!("No se pudo guardar en «{}»: {error}", to.display())) })
}

/// Abre un archivo con su programa. Un programa o un guion se enseña en su carpeta: ejecutarlo lo decide la persona desde allí.
pub fn open(path: &str, cx: &mut App) {
    if far::server_of(path).is_some() {
        let brought = bring(path, u64::MAX, cx);
        cx.spawn(async move |cx| match brought.await { Ok((file, _)) => cx.update(|cx| open(&file.to_string_lossy(), cx)), Err(why) => cx.update(|cx| say(format!("No se pudo abrir el archivo: {why}"), cx)) }).detach();
        return;
    }
    let path = expand(path);
    if !path.exists() { return; }
    if !path.is_dir() && runs_when_opened(&path) { cx.reveal_path(&path); } else { cx.open_with_system(&path); }
}

pub fn reveal(path: &str, cx: &mut App) { cx.reveal_path(&expand(path)); }

/// Donde se propone guardar.
pub fn downloads() -> PathBuf { std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|home| PathBuf::from(home).join("Downloads")).unwrap_or_default() }

/// Guarda una copia donde elija la persona.
pub fn save(path: &str, cx: &mut App) {
    let name = Some(safe(&path.replace('\\', "/")));
    let (chosen, from) = (cx.prompt_for_new_path(&downloads(), name.as_deref()), path.to_string());
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(to))) = chosen.await else { return };
        if let Err(why) = cx.update(|cx| copy_to(&from, to, cx)).await { cx.update(|cx| say(why, cx)); }
    }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_comes_from_another_computer_gets_a_name_this_one_accepts() {
        for (path, name) in [("trex://0a1b2c3d//home/pi/informe: final?.pdf", "informe_ final_.pdf"), ("C:/a/b.txt", "b.txt"), ("trex://0a1b2c3d//home/pi/", "archivo"), ("trex://0a1b2c3d//x/..", "archivo")] { assert_eq!(safe(path), name); }
    }

    #[test]
    fn opening_never_launches_a_program_or_script() {
        for name in ["instalar.exe", "Factura.PDF.EXE", "arreglo.bat", "tarea.cmd", "macro.vbs", "pagina.hta", "acceso.lnk", "sitio.url",
            "ajuste.reg", "paquete.msi", "guion.py", "build.sh", "Herramienta.app", "lanzador.desktop", "programa.AppImage", "truco.exe.", "truco.exe  "] {
            assert!(runs_when_opened(Path::new(name)), "{name} would run");
        }
        for name in ["informe.pdf", "notas.md", "datos.csv", "foto.png", "index.html", "main.rs", "App.tsx", "config.json", "script.ps1", "LEEME", "archivo.exe.txt", ".gitignore"] {
            assert!(!runs_when_opened(Path::new(name)), "{name} is only shown");
        }
    }
}
