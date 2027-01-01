# Windows installer: Trex, its background server and the optional CLI

Windows bundles use NSIS. The base application has the version in `tauri.conf.json` (`0.21.1`) and
identifier `com.trex.app`; the Windows configuration adds the server, the CLI resource and the
installer customization for both. Claude Code and Codex work without the CLI component.

`npm run tauri build` builds the web interface, then `trex-server` (with the phone's page inside) and
`trex-agent` with Cargo (`scripts/build-components.mjs`), then the app, and refreshes both programs again before bundling.
`npm run build:components` can prepare them before running Cargo directly, with `-- --debug` for
development. The build script honors Tauri's target
triple and debug environment. The resource sources keep their `.exe` extension
so configured Tauri signing also applies to them, but the installed resource names
are `trex-server.payload` and `trex-agent.payload`. Only the selected installer hook copies it to the
application's sibling `trex-agent.exe`; the payload is then deleted in either
case. The installer never launches this executable.

The new window (`desktop/`) has the same installer: `npm run build:window` compiles it and bundles it with this
template, these hooks and the same identity, so it updates an installed Trex in place. The result is in
`desktop/target/release/bundle/nsis/`. Releases keep using the current window until the new one replaces it. To test
its installer, pass `-GeneratedInstaller desktop\target\release\nsis\x64\installer.nsi` to the script below.

The checkbox defaults to off. `HKCU\Software\com.trex.app\Installer`, DWORD
`InstallCli`, remembers an explicit choice. Silent and passive installs preserve
it; a missing preference means off. Unattended deployment can explicitly pass
`/TREXCLI=1` or `/TREXCLI=0`. Other values fail with exit code 2. Unchecking on
maintenance removes the executable. Updating/uninstalling removes only CLI
executables and staging payloads, preserving the CLI preference, profiles and
credentials. No PATH or shell configuration is modified. The application uses
the absolute sibling path; shell users can invoke that path directly.

The custom `installer.nsi` is vendored from the official
[Tauri CLI 2.12.0 template](https://github.com/tauri-apps/tauri/blob/447fa9f3f993fe77724189e355078b38ce20baea/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi)
under the included MIT license. Local changes move the hooks include below the
mode variables, insert the options page after the directory page, initialize
the choice before maintenance, stop the retired Trex Browser before an
older uninstaller runs, and tell that uninstaller to keep the background server
when another version follows (see below). Keep it aligned when upgrading the CLI. Tauri
documents [custom templates and hooks](https://v2.tauri.app/distribute/windows-installer/#customizing-the-nsis-installer).

After building a Windows installer, run
`pwsh -File scripts/test-trex-installer.ps1` with PowerShell 7+. The script compiles the complete
generated NSIS installer with unique product, binary, bundle and registry
identities in a GUID-specific temporary tree. The test copy disables WebView and
application launch callbacks. That synthetic tree is private to the current
Windows user, so the redirected CLI home does not inherit shared storage access.
It covers fresh default-off, explicit opt-in,
silent preservation, executable refresh, locked destinations, directory
collisions, explicit opt-out, invalid options, and update uninstallation, with
profile and credential sentinels at redirected `APPDATA`/`TREX_HOME` paths,
plus existing app settings. It also updates, upgrades and uninstalls with the isolated background server running.
It checks exact hashes and removes only
verified test paths and keys. It never executes the production installer, app,
CLI provider, or model. Silent tests compile the checkbox code but do not test
interactive checkbox behavior.

## Background server

`trex-server.exe` always travels with the app: there is no checkbox. The installer never starts it nor
registers it to start by itself; that is the person's choice (`docs/servidor/guia.md`).

It may be working while Trex is updated. Windows cannot overwrite a running program but can rename it, so
the hook renames it to `trex-server.old.exe` and puts the new one in its place. The running server keeps
its chats until someone restarts it, the scheduled task already points at the new program, and the old file
goes away on the next install once nobody uses it.

A real uninstall runs `trex-server.exe service retire`. It stops the server and removes its scheduled task
only when they come from this very file, so a separately installed server is left alone. `/UPDATE` skips it,
and so does `/KEEPSERVER`, which the installer adds when it runs the previous uninstaller before an upgrade.
The server's data in `%APPDATA%\trex-server` is never removed.

## Retired Trex Browser

Trex Browser is no longer built or installed. Versions up to 0.11.0 could leave
`trex-browser.exe`, `trex-browser-runtime\`, their inert `.payload` resources and
`.previous` backups beside the app, `Trex Browser.lnk` in the Start menu and on
the desktop, and the `InstallBrowser` DWORD beside `InstallCli`. The hook in
`trex-cli.nsh` removes them on install, update and uninstall. It first stops only
processes whose executable is inside `$INSTDIR\trex-browser-runtime\` or is
`$INSTDIR\trex-browser.exe`, checking the image path with the same handle that
terminates the process; never by name. Shortcuts are deleted only when they point
inside `$INSTDIR`, so a standalone installation keeps its own. A path that is a
reparse point, or a tree that contains one, is left alone. A locked file stays in
place with a warning in the details log; cleanup never aborts the installation.
An old `/TREXBROWSER=` option is ignored. Before the maintenance page runs an
older uninstaller, the template stops those processes as well, because the 0.11.0
uninstaller refuses to continue while its files are in use.

The Browser's private data (profiles with signed-in sessions, artifacts and broker
state in `%LOCALAPPDATA%\TrexBrowser`) lives outside `$INSTDIR` and the installer
never removes it. The app offers to delete it together with any leftovers beside
`trex.exe` (`src-tauri/src/legacy_browser.rs`), and can open the standalone
installation's `uninstall-trex-browser.exe`, registered at HKCU
`Software\com.trex.browser\Install`.
