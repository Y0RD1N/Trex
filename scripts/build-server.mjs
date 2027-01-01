// Compila y empaqueta trex-server.
//
//   node scripts/build-server.mjs                 para este equipo
//   node scripts/build-server.mjs --linux arm64   para una Raspberry Pi, desde cualquier equipo con Podman o Docker
//   node scripts/build-server.mjs --linux x64     para un servidor Linux de 64 bits
//
// Antes prepara la página del móvil, que va dentro (`crates/trex-web`); hace falta `rustup target add wasm32-unknown-unknown`.
// Opciones: --no-web usa la que ya esté preparada; --jobs N limita cuántas cosas compila a la vez.
// El paquete queda en `crates/target/package/`.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, rmSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const LINUX = { arm64: "aarch64-unknown-linux-gnu", x64: "x86_64-unknown-linux-gnu" };
const IMAGE = "localhost/trex-server-build";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const out = join(root, "crates", "target", "package");
const { values: options } = parseArgs({ options: { linux: { type: "string" }, jobs: { type: "string" }, "no-web": { type: "boolean" } } });

if (options.linux !== undefined && !Object.hasOwn(LINUX, options.linux)) fail(`No sé compilar para Linux «${options.linux}». Usa ${Object.keys(LINUX).join(" o ")}.`);
if (options.jobs !== undefined && !/^[1-9]\d*$/.test(options.jobs)) fail("--jobs necesita un número.");

if (!options["no-web"]) run("cargo", ["run", "--locked", "--manifest-path", join(root, "crates", "Cargo.toml"), "-p", "trex-web", ...jobs()]);
if (!existsSync(join(root, "crates", "trex-web", "dist", "remote.html"))) fail("Falta la página del móvil. Quita --no-web para prepararla.");
mkdirSync(out, { recursive: true });

const built = options.linux ? linux(options.linux) : native();
console.log(`${relative(root, built)} · ${(statSync(built).size / 1024 / 1024).toFixed(1)} MB`);

function native() {
  run("cargo", ["build", "--release", "--locked", "--manifest-path", join(root, "crates", "Cargo.toml"), "-p", "trex-server", ...jobs()]);
  const windows = process.platform === "win32";
  const program = windows ? "trex-server.exe" : "trex-server";
  const target = resolve(root, process.env.CARGO_TARGET_DIR ?? join("crates", "target"));
  const system = { win32: "windows", darwin: "macos" }[process.platform] ?? process.platform;
  const file = join(out, `trex-server-${system}-${process.arch}.${windows ? "zip" : "tar.gz"}`);
  copyFileSync(join(target, "release", program), join(out, program));
  rmSync(file, { force: true });
  // El tar de Windows también sabe hacer zip: lo decide por el nombre.
  run(windows ? join(process.env.SystemRoot, "System32", "tar.exe") : "tar", ["-a", "-c", "-f", file, "-C", out, program]);
  rmSync(join(out, program));
  return file;
}

/** En un contenedor con Debian 11, para que el programa sirva en cualquier Linux desde entonces. */
function linux(arch) {
  const engine = ["podman", "docker"].find((name) => spawnSync(name, ["--version"]).status === 0);
  if (!engine) fail("Para compilar para Linux hace falta Podman o Docker.");
  const recipe = join(root, "scripts", "server");
  run(engine, ["build", "--tag", IMAGE, "--file", join(recipe, "Containerfile"), recipe]);
  const file = `trex-server-linux-${arch}.tar.gz`;
  const target = LINUX[arch];
  run(engine, [
    "run", "--rm",
    // El proyecto entra en solo lectura. Lo compilado va a un volumen: en las carpetas de Windows sería lentísimo.
    "--volume", `${root}:/trex:ro`, "--volume", `${out}:/out`,
    "--volume", "trex-server-target:/target", "--volume", "trex-server-cargo:/usr/local/cargo/registry",
    IMAGE, "sh", "-ec",
    // El paquete se hace dentro: Windows no guarda el permiso de ejecución.
    `cargo build --release --locked --manifest-path crates/Cargo.toml -p trex-server --target ${target} ${jobs().join(" ")}
     tar -c -z -f /out/${file} --owner=0 --group=0 -C /target/${target}/release trex-server`,
  ]);
  return join(out, file);
}

function jobs() { return options.jobs ? ["--jobs", options.jobs] : []; }

function run(command, args, extra = {}) {
  const result = spawnSync(command, args, { cwd: root, stdio: "inherit", shell: false, ...extra });
  if (result.error) fail(`No se pudo ejecutar ${command}: ${result.error.message}`);
  if (result.status !== 0) process.exit(result.status ?? 1);
}

function fail(message) {
  console.error(message);
  process.exit(1);
}
