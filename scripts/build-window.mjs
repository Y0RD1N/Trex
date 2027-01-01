// Compila la ventana en Rust (`desktop/`) y hace su instalador, con el servidor y Trex CLI dentro:
//
//   node scripts/build-window.mjs            compila y empaqueta
//   node scripts/build-window.mjs --ready    empaqueta con el servidor y Trex CLI que ya haya en `payload`
//
// La ventana no usa Tauri: de él solo sirve la herramienta que hace los instaladores, para que el de Windows
// actualice en su sitio al de siempre. Las demás opciones pasan a esa herramienta. El resultado queda en
// `desktop/target/release/bundle/`.
import { spawnSync } from "node:child_process";
import { copyFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const desktop = fileURLToPath(new URL("../desktop", import.meta.url));
const ready = process.argv.includes("--ready");
const rest = process.argv.slice(2).filter((option) => option !== "--ready");

// Con otra identidad es una copia de prueba, que no se instala: el instalador es siempre el de `com.trex.app`.
const env = { ...process.env };
delete env.TREX_APP_ID;
// Desde su carpeta: ahí está fijada la versión de Rust que necesita.
const built = spawnSync("cargo", ["build", "--release", "--locked"], { cwd: desktop, env, stdio: "inherit", shell: false });
if (built.error) throw built.error;
if (built.status !== 0) process.exit(built.status ?? 1);

const target = join(process.env.CARGO_TARGET_DIR ?? join(desktop, "target"), "release");
const end = process.platform === "win32" ? ".exe" : "";
// Se instala como `trex`, igual que siempre.
copyFileSync(join(target, `trex-desktop${end}`), join(target, `trex${end}`));

process.chdir(desktop);
process.argv.splice(2, process.argv.length, "bundle", ...(ready ? ["--config", JSON.stringify({ build: { beforeBundleCommand: "" } })] : []), ...rest);
await import("./tauri.mjs");
