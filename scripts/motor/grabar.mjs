/**
 * Graba lo que hace el motor de TypeScript en cada caso: `node scripts/motor/grabar.mjs [filtro]`.
 * Escribe `expected` en el archivo del caso; el resto del archivo es el guion y no se toca.
 */
import { listCases, listGroupCases, readCase, readDefaults, readGroupDefaults, writeCase } from "./casos.mjs";
import { createGroupRunner } from "./grupo.mjs";
import { createRunner } from "./guion.mjs";

const cases = await listCases(process.argv[2]), groups = await listGroupCases(process.argv[2]);
const defaults = await readDefaults(), run = await createRunner(), runGroup = await createGroupRunner();
const totals = { nuevo: 0, cambiado: 0, igual: 0, fallido: 0 };
for (const entry of [...cases, ...groups]) {
  const { expected: before, ...spec } = await readCase(entry);
  let outcome, detail = "";
  try {
    const expected = entry.kind ? await runGroup(entry.kind, await readGroupDefaults(entry.kind), spec) : await run(entry.provider, defaults[entry.provider], spec);
    // Lo que solo pide el motor de Rust está escrito a mano.
    for (const [index, step] of (before ?? []).entries()) if (step.rust && expected[index]) expected[index].rust = step.rust;
    outcome = !before ? "nuevo" : JSON.stringify(before) === JSON.stringify(expected) ? "igual" : "cambiado";
    await writeCase(entry, { ...spec, expected });
  } catch (error) { outcome = "fallido"; detail = `: ${error.message}`; process.exitCode = 1; }
  totals[outcome]++;
  if (outcome !== "igual") console.log(`${outcome.padEnd(8)} ${entry.id}${detail}`);
}
const plural = (count, name) => `${count} ${name}${count === 1 ? "" : name.endsWith("l") ? "es" : "s"}`;
console.log(Object.entries(totals).filter(([, count]) => count).map(([name, count]) => plural(count, name)).join(", ") || "Ningún caso coincide.");
