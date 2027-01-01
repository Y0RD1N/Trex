/** Los casos guardados en `crates/trex-engine/tests/reference`, que también leen las pruebas de Rust. */
import { readdir, readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const FOLDER = new URL("../../crates/trex-engine/tests/reference/", import.meta.url);
const PROVIDERS = ["claude", "codex", "antigravity", "trex"];
/** Los chats con varias conversaciones dentro (`grupo.mjs`). Lo común a los de cada tipo está en su `defaults.json`. */
export const GROUPS = ["room", "team"];
const WIDTH = 150;

const readJson = async url => JSON.parse(await readFile(url, "utf8"));

/** Lo común a todos los casos de un asistente. Un caso cambia solo lo que nombra. */
export async function readDefaults() {
  const { clock, options, backend, ...providers } = await readJson(new URL("defaults.json", FOLDER));
  return Object.fromEntries(PROVIDERS.map(provider => [provider, {
    clock, options: { ...options, ...providers[provider]?.options }, backend: { ...backend, ...providers[provider]?.backend }, assistant: providers[provider]?.assistant,
  }]));
}

const files = async (folder, filter) => (await readdir(new URL(`${folder}/`, FOLDER)).catch(() => []))
  .filter(name => name.endsWith(".json") && name !== "defaults.json").sort().map(file => {
    const url = new URL(`${folder}/${file}`, FOLDER);
    return { id: `${folder}/${file.slice(0, -5)}`, url, path: fileURLToPath(url) };
  }).filter(entry => entry.id.includes(filter));

export async function listCases(filter = "") {
  return (await Promise.all(PROVIDERS.map(async provider => (await files(provider, filter)).map(entry => ({ ...entry, provider }))))).flat();
}

export async function listGroupCases(filter = "") {
  return (await Promise.all(GROUPS.map(async kind => (await files(kind, filter)).map(entry => ({ ...entry, kind }))))).flat();
}
export const readGroupDefaults = kind => readJson(new URL(`${kind}/defaults.json`, FOLDER));

export const readCase = ({ url }) => readJson(url);
export const writeCase = ({ url }, spec) => writeFile(url, `${format(spec)}\n`);

const inline = value => {
  if (Array.isArray(value)) return value.length ? `[${value.map(inline).join(", ")}]` : "[]";
  if (value && typeof value === "object") {
    const entries = Object.entries(value).filter(([, item]) => item !== undefined);
    return entries.length ? `{ ${entries.map(([key, item]) => `${JSON.stringify(key)}: ${inline(item)}`).join(", ")} }` : "{}";
  }
  return JSON.stringify(value);
};

/** JSON que se puede leer y comparar línea a línea: lo que cabe en una, en una. */
export function format(value, indent = "") {
  const flat = inline(value);
  if (!value || typeof value !== "object" || indent.length + flat.length <= WIDTH) return flat;
  const inner = `${indent}  `, isList = Array.isArray(value);
  const rows = isList ? value.map(item => inner + format(item, inner))
    : Object.entries(value).filter(([, item]) => item !== undefined).map(([key, item]) => `${inner}${JSON.stringify(key)}: ${format(item, inner)}`);
  return `${isList ? "[" : "{"}\n${rows.join(",\n")}\n${indent}${isList ? "]" : "}"}`;
}
