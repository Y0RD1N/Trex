/** Junta el motor de TypeScript en un solo script, sin React ni Tauri. No escribe nada en disco. */
import { fileURLToPath } from "node:url";
import { rolldown } from "rolldown";

const here = name => fileURLToPath(new URL(name, import.meta.url));
const TAURI = ["api/core", "api/event", "api/window", "api/webview", "plugin-dialog", "plugin-opener", "plugin-notification"];

export async function bundleEngine() {
  const bundle = await rolldown({
    input: here("entrada.mjs"),
    platform: "neutral",
    resolve: { alias: { react: here("mini-react.mjs"), ...Object.fromEntries(TAURI.map(name => [`@tauri-apps/${name}`, here("tauri.mjs")])) } },
  });
  try {
    const { output } = await bundle.generate({ format: "iife" });
    return output[0].code;
  } finally { await bundle.close(); }
}
