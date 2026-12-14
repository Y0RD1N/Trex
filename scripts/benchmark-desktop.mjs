// Windows, read-only. Measure actual JSON-RPC round trips without logging screen contents.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { performance } from "node:perf_hooks";
import assert from "node:assert/strict";

if (process.platform !== "win32") throw Error("Este benchmark necesita Windows.");
const binary = fileURLToPath(new URL("../trex-cli/target/release/trex-agent.exe", import.meta.url));
const samples = 11;

async function measure(fast, assist = false) {
  const child = spawn(binary, ["desktop-mcp", "--mode", "plan", ...(fast ? ["--fast"] : []), ...(assist ? ["--assist"] : [])],
    { windowsHide: true, stdio: ["pipe", "pipe", "inherit"] });
  const timer = setTimeout(() => child.kill(), 60000);
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  let id = 0;
  async function call(method, params) {
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }) + "\n");
    const { value, done } = await lines.next();
    assert(!done, "El servidor terminó antes de responder.");
    const response = JSON.parse(value);
    assert(response.id === id && response.result && !response.result.isError,
      `Falló la solicitud ${id}. Comprueba que el escritorio esté disponible y el foco no haya cambiado.`);
    return response.result;
  }
  try {
    await once(child, "spawn");
    await call("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "desktop-benchmark", version: "1" } });
    const status = await call("tools/call", { name: "desktop_status", arguments: {} });
    assert.equal(status.structuredContent.fast, fast);
    assert.equal(status.structuredContent.assist, assist);
    const region = { x: 0, y: 0, width: 320, height: 180 };
    for (const options of [{}, { region }]) {
      const times = [];
      const backends = new Set();
      for (let i = 0; i <= samples; i++) {
        const start = performance.now();
        const result = await call("tools/call", { name: "desktop_screenshot", arguments: options });
        backends.add(result.structuredContent.captureBackend);
        if (i > 0) times.push(performance.now() - start);
        assert(result.structuredContent.observation && result.content.some(item => item.mimeType === "image/png" && item.data));
        if (options.region) assert.deepEqual(result.structuredContent.region, region);
      }
      times.sort((a, b) => a - b);
      console.log(`${assist ? "Asistido" : fast ? "Rápido" : "Normal"} · ${[...backends]} · ${options.region ? "320 × 180" : "pantalla"} · mediana ${times[5].toFixed(1)} ms · máximo ${times.at(-1).toFixed(1)} ms`);
    }
  } finally {
    clearTimeout(timer);
    child.stdin.end();
    child.kill();
  }
}

await measure(false);
await measure(true);
await measure(true, true);
