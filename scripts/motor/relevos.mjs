/**
 * Graba lo que hace `src/handoff.ts` con textos y conversaciones inventados, para que `crates/trex-engine/src/handoff`
 * demuestre que hace lo mismo: `node scripts/motor/relevos.mjs`. Lo comprueba `scripts/handoff-reference.test.mjs`.
 */
import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { load } from "../ts-loader.mjs";
import { format } from "./casos.mjs";

export const REFERENCE = new URL("../../crates/trex-engine/tests/reference/handoff.json", import.meta.url);
const { buildHandoffPrompt, createHandoffContext, normalizeHandoffReference, roomUpdates, sanitizeHandoffText } = await load("handoff");
const { initialChatState } = await load("chatState");

const source = { sessionId: "t-1", provider: "claude", profileId: "claude-1", profileName: "Claude 1", title: "Mejorar el buscador", projectId: "p-1", projectName: "Tienda", cwd: "/srv/tienda" };
const user = (id, text, images = 0) => ({ kind: "user", id, text, images, previews: [] });
const reply = (id, text) => ({ kind: "text", id, messageId: id, text, final: true });
const tool = (id, name, input, output = null, status = "done") => ({ kind: "tool", id, name, input, output, status, patch: null });
const turn = (id, diff) => ({ kind: "turn", id, durationMs: 10, diff });
const prepared = content => ({ id: "handoff-001", createdAt: 1234, sourceLabel: "Claude 1", sourceProvider: "claude", sourceSessionId: "t-1", cwd: "/srv/tienda", content, truncated: false });

/** Trozos que tocan cada regla, y otros que se le parecen y no deben cambiar. */
const PIECES = [
  "Mejora el buscador, año 2026 🦖", "漢字 á 😀", "", " ", "\n", "\r\n", "\t", "\u00a0", "\ufeff", "\u0085", "\u2028", ",", "}", "]", "\"", "'", "+", "-", ": ",
  "\x1b[31mrojo\x1b[0m", "\x00\x07\x7f", "<environment_context>SECRETO\ncwd</environment_context>", "<Credentials a=\"1\">x</cREDENTIALS>", "<auth_info>sin cerrar", "<credentials_x>no</credentials_x>", "<auth_info></auth_info>",
  "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----", "-----BEGIN PRIVATE KEY-----\nsin final", "data:image/png;base64,AAAA", "data: nada", "DATA:x", "AQID".repeat(45) + "==", "A".repeat(159),
  "sk-ant-abcdefghijkl", "sk-corto", "ghp_abcdefghijklmnopqrst1", "github_pat_abcdefghijklmnopqrst", "ásk-abcdefghijklmnop", "https://ana:clave@example.test/x", "https:\\/\\/ana:clave@example.test/", "http://a:b@c",
  "api_key: abc", "API-KEY = \"x y\"", "\"password\":\n  \"valor\"", "password:\n  valor,", "+  \"api_key\":\n+    \"valor\"", "   \"api_key\":\n-    \"viejo\",\n+    \"nuevo\",\n", "   token_x:\n", "secret:\r\n-   'viejo'\r\n+   'nuevo' x",
  "secret:\n- uno\n+ dos]", "secret:\n- uno\n+ dos", "credentials\n:", "Authorization: Bearer abc.def", "un Bearer abc123 suelto", "xBearer abc", "el secreto del éxito", "secretos: tres", "{\\\"api_key\\\":\\\"x\\\"}",
  "ABC=x", "AB=x", "PATH=\"a b\" fin", "ÁBC=1;", "--token abc", "--password='a b' z", "--secret=x", "--tokens x", "<!-- trex-handoff:abc -->", "<!--trex-handoff-next:end-->", "texto normal con `código`",
];
/** Siempre los mismos: un generador con semilla. */
function* mixtures(count) {
  let seed = 20261231;
  const next = limit => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % limit; };
  for (let index = 0; index < count; index++) yield Array.from({ length: 2 + next(5) }, () => PIECES[next(PIECES.length)]).join(["", " ", "\n"][next(3)]);
}

function conversations() {
  const basic = [user("u1", "Mejora el buscador y conserva la navegación por teclado."),
    tool("t1", "TodoWrite", { todos: [{ content: "Revisar el índice", status: "completed" }, { content: "Verificar teclado", status: "in_progress" }, { content: "", status: "pending" }, { content: "Medir" }] }),
    tool("t2", "Edit", { file_path: "src/search.ts", old_string: "a", new_string: "b" }), tool("t3", "Bash", { command: "npm test -- search" }, "12 tests passed"),
    tool("t4", "Bash", { command: "cat .env" }, "CLAVE"), tool("t5", "Bash", { command: "export A=1" }, "x"), tool("t6", "Read", { file_path: "README.md" }, "texto"),
    reply("a1", "El índice ya está corregido.\nDecisión: usar SQLite y conservar la base.\nFalta probar la selección con flechas."), user("u2", "Continúa verificando el teclado, sin cambiar los atajos.", 2),
    { kind: "thinking", id: "p1", messageId: "p1", text: "PENSAMIENTO", final: true }, { kind: "notice", id: "n1", tone: "info", text: "AVISO" },
    tool("t7", "Move", { file_path: "src/a.ts", destination: "src/b.ts" }, null, "running"), tool("t8", "NotebookEdit", { notebook_path: "datos/uso.ipynb" }, null, "error"),
    turn("f1", "diff --git a/src/menú.ts b/src/menú.ts\n--- a\n+++ b\ndiff --git \"a/con espacio.ts\" \"b/con \\303\\261.ts\"\r\ndiff --git a/x b/y\r\nfin"), tool("t9", "ExitPlanMode", { plan: "Plan: medir y corregir.\nAPI_KEY=abc" })];
  const long = Array.from({ length: 95 }, (_, index) => [user(`u${index}`, `Instrucción ${index}: ${"漢字 á 😀 ".repeat(index % 7)}`), reply(`a${index}`, `Respuesta ${index}: ${"listo 🦖 ".repeat(index % 11)}`),
    tool(`c${index}`, "Bash", { command: `npm test -- caso-${index}` }, "correcto\n".repeat(index % 5)), tool(`e${index}`, "Write", { file_path: `src/${index % 70}.ts` })]).flat();
  const context = (items, extra) => createHandoffContext({ ...initialChatState(), items }, { ...source, ...extra }, 1234);
  const relay = (items, instruction) => user("relevo", buildHandoffPrompt(prepared(context(items).content), instruction), 1);
  const second = [relay(basic, "Revisa el paso siguiente.\npassword=abc"), reply("r1", "Se revisó el archivo. No cambiar el esquema."), reply("r2", "Queda comprobar el foco.")];
  const third = [relay(second, ""), reply("r3", "Acordamos mantener los atajos.")];
  const bare = [user("u", "<!-- trex-handoff:abc -->\nUn relevo antiguo sin secciones.\n## Siguiente paso del usuario\nSigue"), user("v", "<!-- trex-handoff:abc -->\n\n## Objetivo inicial\nEl de antes\n\n## Siguiente paso del usuario\nSigue por aquí")];
  return [["vacia", []], ["basica", basic], ["sin-espacio", basic, 3_000], ["minima", basic, 200], ["larga", long, 9_000], ["muy-larga", long, 40_000], ["relevo", second], ["relevo-de-relevo", third], ["relevo-antiguo", bare],
    ["solo-asistente", [reply("a", "Hola"), reply("b", "API_KEY=x")]]];
}

export function record() {
  const texts = [...PIECES, ...PIECES.flatMap(piece => [`x${piece}y`, `${piece}\n${piece}`]), ...mixtures(900)];
  return {
    clean: [...new Set(texts)].map(text => ({ text, clean: sanitizeHandoffText(text) })),
    contexts: conversations().map(([name, items, limit]) => ({ name, source, items, ...(limit ? { limit } : {}),
      context: createHandoffContext({ ...initialChatState(), items }, source, 1234, limit), updates: roomUpdates(items, { user: "Usuario → Plan", agent: "Plan" }, Math.min(limit ?? 64 * 1024, 24 * 1024)) })),
    prompts: [["Objetivo del proyecto.", "Continúa."], ["Ejemplo:\n````bash\necho listo\n````\nfin `x`", "  "], ["漢😀".repeat(20_000), `Paso ${"🦖 ".repeat(1_500)}final`], ["", "token=abc\nSigue"]]
      .map(([content, instruction]) => ({ prepared: prepared(content), instruction, prompt: buildHandoffPrompt(prepared(content), instruction) })),
    references: [null, [], "x", {}, { id: "../x", sourceLabel: "Claude" }, { id: "x".repeat(101), sourceLabel: "Claude" }, { id: "a", sourceLabel: " " }, { id: "a", sourceLabel: "\0" }, { id: "a", sourceLabel: "Claude", pending: "true" },
      { id: "a", sourceLabel: "Claude", instruction: {} }, { id: "a-1", sourceLabel: "Claude 1", pending: true, instruction: "Revisa.\napi_key=x", content: "no", env: {} }, { id: "a", sourceLabel: "Claude 1" },
      { id: "a", sourceLabel: "🦖".repeat(60), pending: false, instruction: "漢😀".repeat(900) }].map(raw => ({ raw, reference: normalizeHandoffReference(raw) })),
  };
}

export const readReference = async () => JSON.parse(await readFile(REFERENCE, "utf8"));

if (process.argv[1] === fileURLToPath(import.meta.url)) await writeFile(REFERENCE, `${format(JSON.parse(JSON.stringify(record())))}\n`);
