# Desarrollo y compilación

Cómo compilar trex desde el código, probarlo y generar los instaladores. Sirve
para compilarlo en tu equipo o para trabajar en tu propio fork (la
[licencia MIT](../LICENSE) lo permite). Para las contribuciones al repositorio
principal, mira [CONTRIBUTING.md](../CONTRIBUTING.md).

## Preparar el entorno

Necesitas Node 22.12+ (o 24+) y Rust estable.

- **Windows**: WebView2 y Visual Studio Build Tools con el componente de C++.
- **Linux**: las bibliotecas de Tauri. En Ubuntu 24.04:
  `sudo apt-get install libwebkit2gtk-4.1-dev build-essential libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.
  Para Fedora, mira [fedora.md](fedora.md).

```bash
git clone https://github.com/Y0RD1N/trex.git
cd trex
npm install
npm run tauri dev
```

La configuración de la app se guarda en el directorio de configuración del usuario
(`%APPDATA%\com.trex.app\config.json` en Windows).

## Cómo está organizado

| Carpeta | Qué contiene |
|---|---|
| `src/` | Interfaz en React + TypeScript: barra lateral, pestañas, terminal (xterm.js), chats, equipos y ajustes |
| `crates/trex-core/` | Núcleo en Rust, sin ventana: PTY (`pty.rs`), configuración (`config.rs`), integración con Claude Code, Codex y Antigravity, panel de Git, cola de mensajes, memoria y control remoto. Lo que se le puede pedir está en `commands.rs` |
| `crates/trex-web/` | La página del móvil, en Rust y WebAssembly. Va dentro del servidor |
| `crates/` (el resto) | El servidor sin ventana y el motor de los chats en Rust; ver [su arquitectura](servidor/arquitectura.md) y [su guía](servidor/guia.md) |
| `desktop/` | La ventana nueva, en Rust, que sustituirá a `src/` y `src-tauri/`; ver [cómo está hecha](ventana-rust.md) |
| `src-tauri/` | App de escritorio (Tauri v2) encima del núcleo: ventana, voz, bandeja, portapapeles e instaladores (`installer/`) |
| `trex-cli/` | Trex CLI (`trex-agent`): agente nativo con claves API y servidor JSON-RPC ([protocolo](../trex-cli/PROTOCOL.md)), más el motor de control por accesibilidad |
| `extension/` | Extensión «Tu navegador» para Chrome, Brave y Edge; su puente local es `crates/trex-core/src/browser_bridge.rs` |
| `scripts/` | Tests de la interfaz (`*.test.mjs`), scripts de compilación de los componentes y de los instaladores |
| `docs/` | Guía de uso, documentación de componentes, notas de versión y material de diseño |
| `.github/workflows/` | CI: comprobaciones en Windows, Ubuntu y Fedora, e instaladores |

## Comprobar los cambios

GitHub Actions ejecuta esto en cada push a `main` y en cada pull request:

```bash
rustup target add wasm32-unknown-unknown   # una vez: la página del móvil se compila para el navegador
npm test
npm run build
npm run build:components -- --debug
cargo test --locked --manifest-path crates/Cargo.toml --workspace
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
cargo test --locked --manifest-path trex-cli/Cargo.toml
```

`npm run build:components -- --debug` prepara los programas que viajan con la app, Trex CLI y el
servidor, que lleva dentro la página del móvil. `src-tauri` no compila sin ellos, tampoco con
`npm run tauri dev`.

## La página del móvil

`crates/trex-web` tiene dos partes. La biblioteca es la página, con los mismos tipos que el servidor
(`trex-engine`). El programa la prepara: la compila para el navegador y deja en `crates/trex-web/dist/` lo que el
servidor lleva dentro.

```bash
npm run build:page                                                 # la prepara
cargo test --locked --manifest-path crates/Cargo.toml -p trex-web   # sus pruebas, sin navegador
```

En el navegador un fallo no se puede atrapar y termina la página, así que nada de lo que llega de un chat debe
poder provocarlo. Por eso el Markdown se lee con `pulldown-cmark` y no con el lector de la ventana, y los
niveles que se dibujan tienen un límite.

## Compilar instaladores

```bash
npm run tauri build
```

El resultado queda en `src-tauri/target/release/bundle/`:

- **Windows**: instalador `.exe` (NSIS), con el servidor siempre y Trex CLI como componente opcional.
  Detalles y pruebas en [`src-tauri/installer/README.md`](../src-tauri/installer/README.md).
- **Fedora**: un RPM con la app, el servidor y Trex CLI; hay que compilar en Linux
  ([guía](fedora.md)).
- **macOS**: `.dmg` para Apple Silicon con las tres cosas y firma ad hoc. Usa `npm run tauri`, no
  `npx tauri`: pasa por `scripts/tauri.mjs`, que firma la app con una identidad
  que no cambia entre versiones para que conserve el permiso de Accesibilidad.

También puedes generarlos en GitHub Actions: pestaña **Actions → Installers → Run
workflow**. Al subir una etiqueta (`git tag v0.2.0 && git push origin v0.2.0`), los
instalables se adjuntan a un borrador de release.

El logo (el cráneo en pixel art) se dibuja en `scripts/make_logo.py`, que escribe
`public/trex.svg` y los trazos que usa la interfaz. Tras cambiarlo, ejecuta
`python scripts/make_logo.py` y después `python scripts/make_icon.py` para
regenerar los PNG, ICO e ICNS y los iconos de la app remota.

## Convenciones

- Los commits se escriben en inglés con el formato
  [Conventional Commits](https://www.conventionalcommits.org/): `feat(browser): …`,
  `fix(a11y): …`, `docs: …`.
- Si añades una dependencia, comprueba que su licencia es permisiva (MIT, Apache-2.0,
  BSD…) y regenera el inventario con `node scripts/third-party-licenses.mjs`.
