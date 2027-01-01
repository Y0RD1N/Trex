//! Mete en el programa la página del móvil ya preparada (`cargo run -p trex-web` la deja en `crates/trex-web/dist/`).
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=TREX_WEB_DIR");
    if env::var_os("CARGO_FEATURE_MOTOR").is_none() { return; }
    let dist = env::var_os("TREX_WEB_DIR").map_or_else(|| PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo siempre da CARGO_MANIFEST_DIR")).join("../trex-web/dist"), PathBuf::from);
    // Los demás archivos llevan su contenido en el nombre: si uno cambia, `remote.html` también.
    println!("cargo:rerun-if-changed={}", dist.join("remote.html").display());

    let files = files(&dist);
    if files.is_empty() {
        println!("cargo:warning=La página del móvil no está preparada: este servidor no podrá mostrarla. Ejecuta «cargo run -p trex-web» y compila otra vez.");
    }
    let entries: String = files.iter().filter_map(|name| {
        let path = dist.join(name).canonicalize().ok()?;
        Some(format!("    ({name:?}, include_bytes!({:?})),\n", path.display().to_string().trim_start_matches(r"\\?\")))
    }).collect();
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo siempre da OUT_DIR")).join("web.rs");
    fs::write(out, format!("static FILES: &[(&str, &[u8])] = &[\n{entries}];\n")).expect("no se pudo escribir la lista de archivos de la página del móvil");
}

/// Todo lo de la carpeta y de su `assets/`.
fn files(dist: &Path) -> Vec<String> {
    let names = |folder: &str| -> Vec<String> {
        fs::read_dir(dist.join(folder)).into_iter().flatten().flatten().filter(|entry| entry.path().is_file()).filter_map(|entry| entry.file_name().into_string().ok()).map(|name| format!("{folder}{name}")).collect()
    };
    if !dist.join("remote.html").is_file() { return Vec::new(); }
    let mut files = names("");
    files.extend(names("assets/"));
    files.sort();
    files
}
