// Compila los programas que viajan con Trex de escritorio y los deja en `src-tauri/installer/payload/`:
//
//   node scripts/build-components.mjs                los dos
//   node scripts/build-components.mjs trex-agent     solo Trex CLI
//   node scripts/build-components.mjs trex-server    solo el servidor, con la página del móvil dentro
//
// La página se prepara antes (`crates/trex-web`, con `rustup target add wasm32-unknown-unknown`), salvo que TREX_WEB_DIR
// diga dónde hay una. Con --debug, sin optimizar. Tauri dice para qué sistema con TAURI_ENV_TARGET_TRIPLE.
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdirSync, renameSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const COMPONENTS = { 'trex-agent': 'trex-cli', 'trex-server': 'crates' };

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const chosen = process.argv.slice(2).filter((name) => name !== '--debug');
const unknown = chosen.find((name) => !Object.hasOwn(COMPONENTS, name));
if (unknown) throw new Error(`Unknown component: ${unknown}. Use ${Object.keys(COMPONENTS).join(' or ')}.`);

const debug = process.argv.includes('--debug') || process.env.TAURI_ENV_DEBUG === 'true';
const profile = debug ? 'debug' : 'release';
const target = process.env.TAURI_ENV_TARGET_TRIPLE;
let explicitTarget = target;
if (target) {
  const rustc = spawnSync('rustc', ['-vV'], { cwd: root, encoding: 'utf8', shell: false });
  if (rustc.error) throw rustc.error;
  if (rustc.status !== 0) throw new Error('Cannot determine the Rust host target.');
  // An explicit host target would duplicate every dependency artifact. The
  // native layout is also the checkout-local path used by the debug resolver.
  const host = /^host: (.+)$/m.exec(rustc.stdout)?.[1]?.trim();
  if (target === host) explicitTarget = undefined;
}
const windows = target ? target.includes('windows') : process.platform === 'win32';

for (const name of chosen.length ? chosen : Object.keys(COMPONENTS)) build(name);

function build(name) {
  const workspace = join(root, COMPONENTS[name]);
  if (name === 'trex-server' && !process.env.TREX_WEB_DIR) {
    run('cargo', ['run', '--locked', '--manifest-path', join(workspace, 'Cargo.toml'), '--package', 'trex-web', '--target-dir', join(workspace, 'target')]);
  }
  const args = ['build', '--locked', '--manifest-path', join(workspace, 'Cargo.toml'), '--package', name,
    '--target-dir', join(workspace, 'target')];
  if (!debug) args.push('--release');
  if (explicitTarget) args.push('--target', explicitTarget);
  run('cargo', args);

  const file = windows ? `${name}.exe` : name;
  const binary = join(workspace, 'target', ...(explicitTarget ? [explicitTarget] : []), profile, file);
  // Keep the single documented development fallback aligned for cross-target
  // debug builds too; production never consults this checkout-local location.
  if (debug && explicitTarget) place(binary, join(workspace, 'target', 'debug', file));
  // The Windows resource map renames these sources to *.payload in the installer.
  // Keeping the .exe source extension lets Tauri's configured signing sign them.
  // The NSIS hooks turn the installed payload into a program.
  place(binary, join(root, 'src-tauri', 'installer', 'payload', file), (staged) => {
    if (!windows) chmodSync(staged, 0o755);
    // codesign only accepts the app if everything inside is already signed. The Apple
    // Silicon linker signs what it builds; the Intel one does not.
    if (process.platform === 'darwin') run('/usr/bin/codesign', ['--force', '--sign', '-', '--identifier', name, staged]);
  });
  console.log(`${name} ${profile} payload refreshed.`);
}

function place(from, to, prepare = () => {}) {
  mkdirSync(dirname(to), { recursive: true });
  copyFileSync(from, `${to}.tmp`);
  prepare(`${to}.tmp`);
  renameSync(`${to}.tmp`, to);
}

function run(command, args) {
  const result = spawnSync(command, args, { cwd: root, stdio: 'inherit', shell: false });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
