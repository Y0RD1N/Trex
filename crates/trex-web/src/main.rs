//! Prepara la página del móvil para el servidor: la compila para el navegador, junta los estilos y las letras y lo deja todo en
//! `crates/trex-web/dist/`, de donde lo coge `trex-server`.
//!
//!     cargo run -p trex-web
//!
//! Lo único que no es Rust es lo que los navegadores piden en otro lenguaje: el HTML, los estilos, el arranque que escribe
//! `wasm-bindgen` y `remote-sw.js`, que enseña los avisos con la app cerrada.
#[cfg(target_family = "wasm")]
fn main() {}

#[cfg(not(target_family = "wasm"))]
fn main() -> Result<(), Box<dyn std::error::Error>> { pack::run() }

#[cfg(not(target_family = "wasm"))]
mod pack {
    use std::error::Error;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::{env, fs};

    const TARGET: &str = "wasm32-unknown-unknown";

    /// Un nombre que cambia con el contenido: el navegador guarda cada archivo para siempre y pide los nuevos.
    fn stamped(name: &str, end: &str, bytes: &[u8]) -> String {
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3));
        format!("{name}-{hash:016x}.{end}")
    }

    /// Los archivos de la página. Los que se pueden encoger van comprimidos: el servidor los manda así.
    struct Out(PathBuf);

    impl Out {
        fn plain(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> { fs::write(self.0.join(name), bytes) }

        fn small(&self, name: &str, bytes: &[u8]) -> std::io::Result<usize> {
            let mut small = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            small.write_all(bytes)?;
            let small = small.finish()?;
            self.plain(&format!("{name}.gz"), &small)?;
            Ok(small.len())
        }
    }

    /// Sin comentarios ni sangrías. Dentro de las comillas no hay ni lo uno ni lo otro.
    fn lean(css: &str) -> String {
        let (mut out, mut rest) = (String::new(), css);
        while let Some((before, after)) = rest.split_once("/*") {
            out.push_str(before);
            rest = after.split_once("*/").map_or("", |(_, after)| after);
        }
        out.push_str(rest);
        out.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// La hoja de estilos, con las letras ya con su nombre definitivo.
    fn style(here: &Path, out: &Out) -> Result<String, Box<dyn Error>> {
        let read = |name: &str| fs::read_to_string(here.join(name));
        let mut fonts = read("fonts/fonts.css")?;
        for file in fs::read_dir(here.join("fonts"))? {
            let file = file?.path();
            let Some(name) = file.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_suffix(".woff2")) else { continue };
            let bytes = fs::read(&file)?;
            let stamped = stamped(name, "woff2", &bytes);
            fonts = fonts.replace(&format!("url({name}.woff2)"), &format!("url({stamped})"));
            out.plain(&format!("assets/{stamped}"), &bytes)?;
        }
        Ok(lean(&format!("@layer tokens, base;\n{fonts}\n{}\n{}\n{}", read("style/tokens.css")?, read("style/page.css")?, read("style/plan.css")?)))
    }

    pub fn run() -> Result<(), Box<dyn Error>> {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| here.join("../target"), PathBuf::from);
        let built = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into())).current_dir(here)
            .args(["build", "--locked", "--package", "trex-web", "--lib", "--profile", "page", "--target", TARGET, "--target-dir"]).arg(&target).status()?;
        if !built.success() { return Err(format!("La página no compila. Si falta el navegador como destino: rustup target add {TARGET}").into()); }

        let mut output = wasm_bindgen_cli_support::Bindgen::new().input_path(target.join(TARGET).join("page/trex_web.wasm")).web(true)?.typescript(false)
            .omit_default_module_path(true).remove_name_section(true).remove_producers_section(true).generate_output()?;
        let start = output.js().to_string();
        let program = output.wasm_mut().emit_wasm();

        let dist = here.join("dist");
        if dist.exists() { fs::remove_dir_all(&dist)?; }
        fs::create_dir_all(dist.join("assets"))?;
        let out = Out(dist);

        let style = style(here, &out)?;
        let names = [stamped("page", "css", style.as_bytes()), stamped("page", "wasm", &program)];
        // La última línea arranca la página; si el navegador no puede, lo dice en vez de quedarse abriendo.
        let start = format!("{start}\n__wbg_init({{ module_or_path: new URL({:?}, import.meta.url) }}).catch(error => {{ document.querySelector(\"#root [role=status]\").textContent = `Este navegador no puede abrir trex. ${{error}}`; }});\n", names[1]);
        let start_name = stamped("page", "js", start.as_bytes());
        let page = fs::read_to_string(here.join("page.html"))?.replace("{style}", &names[0]).replace("{program}", &names[1]).replace("{start}", &start_name);

        out.plain("remote.html", page.as_bytes())?;
        let sizes = [out.small(&format!("assets/{}", names[1]), &program)?, out.small(&format!("assets/{start_name}"), start.as_bytes())?, out.small(&format!("assets/{}", names[0]), style.as_bytes())?];
        for file in ["remote-sw.js", "remote.webmanifest", "trex.svg", "remote-icon-180.png", "remote-icon-192.png", "remote-icon-512.png", "remote-icon-maskable-512.png"] {
            out.plain(file, &fs::read(here.join("../../public").join(file))?)?;
        }
        println!("Página lista en {}: {} KB ({} KB comprimidos: {} de programa, {} de arranque y {} de estilos)", out.0.display(), (program.len() + start.len() + style.len()) / 1024,
            sizes.iter().sum::<usize>() / 1024, sizes[0] / 1024, sizes[1] / 1024, sizes[2] / 1024);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_style_loses_only_what_is_not_seen() {
            assert_eq!(lean("/* uno\n dos */\n.a { color: red; }\n\n  .b::after { content: \"\"; } /* tres */\n"), ".a { color: red; }\n.b::after { content: \"\"; }");
        }

        #[test]
        fn a_name_changes_with_its_content() {
            assert_ne!(stamped("page", "css", b"a"), stamped("page", "css", b"b"));
            assert!(stamped("page", "css", b"a").chars().all(|letter| letter.is_ascii_alphanumeric() || "-.".contains(letter)));
        }
    }
}
