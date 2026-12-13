// `npm run tauri …`: la CLI de Tauri. En macOS, además, firma trex.app con una identidad
// que no cambia entre versiones (ver scripts/macos/codesign); Tauri no tiene opción para eso.
import path from "node:path";
import { fileURLToPath } from "node:url";

if (process.platform === "darwin") {
  const signing = fileURLToPath(new URL("./macos", import.meta.url));
  process.env.PATH = [signing, process.env.PATH].filter(Boolean).join(path.delimiter);
}
await import("@tauri-apps/cli/tauri.js");
