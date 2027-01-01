import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (file) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8");

test("la app, su núcleo, la ventana nueva y el servidor llevan la misma versión", () => {
  const { version } = JSON.parse(read("package.json"));
  assert.equal(JSON.parse(read("src-tauri/tauri.conf.json")).version, version);
  for (const file of ["src-tauri/Cargo.toml", "crates/Cargo.toml", "desktop/Cargo.toml"]) assert.equal(/^version = "([^"]+)"/m.exec(read(file))[1], version, file);
});
