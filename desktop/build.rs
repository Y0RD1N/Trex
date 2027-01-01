//! Lo que necesita el programa en Windows: su icono, su versión y que las bibliotecas de la voz se carguen al usarlas.
use std::env::var;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let target = |name: &str| var(format!("CARGO_CFG_TARGET_{name}"));
    if target("OS").as_deref() != Ok("windows") { return; }
    // sherpa-onnx y onnxruntime no van con la app, se descargan con los modelos: si se buscaran al arrancar, Trex no se abriría
    // en un equipo que no las tenga. Lo mismo hace `src-tauri/build.rs`.
    if target("ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:sherpa-onnx-c-api.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
    let (version, here) = (var("CARGO_PKG_VERSION").expect("Cargo da la versión"), PathBuf::from(var("CARGO_MANIFEST_DIR").expect("Cargo da la carpeta")));
    let numbers = version.split(['.', '-']).take(3).chain(["0"]).collect::<Vec<_>>().join(",");
    let icon = here.join("assets/icon.ico").display().to_string().replace('\\', "/");
    // GPUI pone a la ventana el icono número 1.
    let resources = format!(r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "0C0A04B0"
    BEGIN
      VALUE "FileDescription", "trex"
      VALUE "ProductName", "trex"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "trex.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0C0A, 0x04B0
  END
END
"#);
    let file = PathBuf::from(var("OUT_DIR").expect("Cargo da OUT_DIR")).join("trex.rc");
    std::fs::write(&file, resources).expect("no se pudo escribir el icono y la versión");
    embed_resource::compile(&file, embed_resource::NONE).manifest_optional().expect("no se pudo poner el icono y la versión");
}
