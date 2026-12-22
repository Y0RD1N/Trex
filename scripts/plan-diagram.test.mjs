import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { parseVisualPlan, mermaidPlan, planDestinations } = await load("planDiagram");
const { planMap } = await load("planMap");
const { diagramFence } = await load("chatMarkdown");
const doc = await readFile(new URL("../docs/planes-visuales.md", import.meta.url), "utf8");
const source = doc.split("```trex-map")[1].split("```")[0];
const example = parseVisualPlan(source);
const steps = [{ label: "Fuentes" }, { label: "Aprobar" }, { label: "Publicar en la web" }];
const from = data => parseVisualPlan(JSON.stringify(data));

test("el ejemplo de la guía mantiene las cinco etapas, la aprobación y la vuelta a edición", () => {
  assert.equal(example.steps.length, 5);
  assert.equal(example.steps[example.focus].owner, "Tú");
  assert.equal(example.steps[2].color, "gold");
  assert.equal(example.steps[2].icon, "review");
  assert.equal(example.headline, "De la fuente a la portada");
  assert.deepEqual(example.links.slice(2), [
    { from: 2, to: 1, label: "Pides cambios" },
    { from: 2, to: 3, label: "Apruebas" },
    { from: 2, to: 4, label: "Apruebas" },
  ]);
});

test("orden por defecto, iconos inferidos y texto plano sin estilos del agente", () => {
  const plan = from({ steps, focus: 0 });
  assert.deepEqual(plan.steps.map(s => s.icon), ["sources", "review", "web"]);
  assert.deepEqual(plan.links.map(l => [l.from, l.to]), [[0, 1], [1, 2]]);
  assert.equal(plan.focus, 0);
  const label = "<img src=x onerror=alert(1)>";
  const styled = from({ steps: [{ label, color: "red;opacity:0", icon: "constructor" }, steps[1]] });
  assert.equal(styled.steps[0].label, label);
  assert.equal(styled.steps[0].color, "mint");
  assert.equal(styled.steps[0].icon, "idea");
});

test("no inventa enlaces si los datos son incompletos o superan los límites", () => {
  for (const bad of [null, [], {}, { steps: [steps[0]] }, { steps: [null, "x"] },
    { steps: Array(17).fill(steps[0]) }, { steps: [{ label: " " }, steps[1]] },
    { steps, title: "x".repeat(20_001) }]) assert.equal(from(bad), null);
  for (const links of [[], [[0, 2]], [[1, -1]], [[1, 4]], [[1, 2.1]], [[1, 1]], [["1", 2]], [[1, 2, {}]],
    [[1, 2, "dato", 4]], [null], Array(33).fill([1, 2])]) assert.equal(from({ steps, links }), null);
  assert.equal(parseVisualPlan('{"steps":['), null);
});

test("un plan parcial no se dibuja hasta recibir el cierre completo", () => {
  const check = (last, kind = "trex-map") => {
    const text = "~~~~" + kind + "\n" + source + "\n" + last;
    const block = { position: { start: { offset: 0 }, end: { offset: text.length } },
      children: [{ tagName: "code", properties: { className: ["language-" + kind] }, children: [{ type: "text", value: source }] }] };
    return diagramFence(text, block);
  };
  assert.equal(check("~~~").closed, false);
  assert.equal(check("~~~~ otro").closed, false);
  assert.deepEqual(check("~~~~", "Trex-Map"), { closed: true, text: source, mermaid: false });
  assert.equal(check("~~~~", "json"), null);
});

test("recupera flujos de Mermaid sin perder las etiquetas ni las ramas", () => {
  const plan = mermaidPlan('flowchart TD\n A["Redactar<br/>en español"] --> B{¿Listo?}\n B -->|Sí| C(Publicar)\n B -- No --> A;');
  assert.deepEqual(plan.steps.map(s => s.label), ["Redactar en español", "¿Listo?", "Publicar"]);
  assert.equal(plan.steps[1].icon, "decision");
  assert.deepEqual(plan.links.map(e => e.label), ["", "Sí", "No"]);
  assert.equal(mermaidPlan("graph LR;\nA-->B-->C").steps.length, 3);
  for (const text of ["sequenceDiagram\nA->>B: Hello", "flowchart LR\nA-->B\nclassDef blue fill:#ccc",
    "flowchart LR\nsubgraph abc\nA-->B\nend", "flowchart LR\nA --> B\nC", "graph LR\nA --> B\nclick B callback",
    "graph LR\nA[<b>Otro</b>] --> B", "graph LR\nA -->"]) assert.equal(mermaidPlan(text), null, text);
});

test("el mapa de voz conserva las siete ramas del coordinador y el regreso desde cada agente", () => {
  const plan = mermaidPlan(`flowchart TD
    User["Tú"] <--> Live["Gemini Live 1 · HIGH"]
    Live <--> Trex["Coordinador de Trex"]
    Trex <--> Memory["Memoria y contexto"]
    Trex <--> Projects["Proyectos y sesiones"]
    Trex <--> Tasks["Seguimiento de tareas"]
    Trex <--> Codex["Codex"]
    Trex <--> Claude["Claude Code"]
    Trex <--> Anti["Antigravity"]
    Trex <--> Cli["Trex CLI"]`);
  assert.equal(plan.steps.length, 10);
  assert.equal(plan.links.length, 9);
  assert.equal(plan.steps[2].label, "Coordinador de Trex");
  assert.deepEqual(planDestinations(plan, 2).map(l => l.to), [1, 3, 4, 5, 6, 7, 8, 9]);
  for (let i = 3; i < 10; i++) {
    assert.deepEqual(planDestinations(plan, i), [{ from: i, to: 2, label: "", bidirectional: true }]);
  }
  assert.equal(planMap(plan, 815), null, "la vista con fichas conserva los destinos de un grafo denso");
});

test("conexiones mixtas, etiquetas, comentarios, grupos y varias sentencias por línea", () => {
  const plan = mermaidPlan('%% Título\ngraph LR; A["Tú; yo"] <-->|Voz| B[Asistente]; B --> C & D; C & D --> E');
  assert.deepEqual(plan.steps.map(s => s.label), ["Tú; yo", "Asistente", "C", "D", "E"]);
  assert.deepEqual(planDestinations(plan, 1).map(l => [l.to, l.label]), [[0, "Voz"], [2, ""], [3, ""]]);
  assert.deepEqual(planDestinations(plan, 4), []);
  assert.deepEqual(planDestinations(plan, 3).map(l => l.to), [4]);
  const small = mermaidPlan('flowchart TD\nTú<-->B -- fin --> C');
  assert.equal(small.steps[0].label, "Tú");
  for (const width of [300, 815]) {
    const layout = planMap(small, width);
    assert.deepEqual(layout.routes.map(route => route.arrow.split("M").length - 1), [2, 1]);
    assert.equal(layout.routes[1].tag.label, "fin");
  }
});

test("no se muestra un mapa parcial ni se omiten los límites cuando hay conexiones dobles", () => {
  for (const body of ["A <--> A", "A <-->", "A <--> B &", "A --> B; C", "A --> B; click B callback",
    "A <--> B\n%%{init: {}}%%", "A[<script>] <--> B", "A <--> B\n".repeat(33),
    "A <--> " + Array.from({length: 16}, (_, i) => "N" + i).join(" & ")])
    assert.equal(mermaidPlan("flowchart TD\n" + body), null, body);
});

test("las flechas y sus etiquetas se ajustan al ancho, sin recortar ni solapar las etapas", () => {
  for (const plan of [example, from({ steps }), from({ steps: [...steps, { label: "Final" }], links: [[1,2],[1,3],[2,4],[3,4]] })]) {
    for (const width of [240, 280, 340, 470, 475, 510, 631, 632, 700, 790, 896, 1140]) {
      const layout = planMap(plan, width);
      assert.ok(layout);
      assert.equal(layout.routes.length, plan.links.length);
      assert.equal(layout.boxes.length, plan.steps.length);
      for (const [i, box] of layout.boxes.entries()) {
        assert.ok(box.x >= box.width / 2 && box.x + box.width / 2 <= width);
        assert.ok(box.y >= box.height / 2 && box.y + box.height / 2 <= layout.height);
        for (const other of layout.boxes.slice(i + 1)) {
          assert.ok(Math.abs(box.x - other.x) >= (box.width + other.width) / 2 ||
            Math.abs(box.y - other.y) >= (box.height + other.height) / 2);
        }
      }
      for (const route of layout.routes) {
        assert.doesNotMatch(route.path + route.arrow, /NaN|undefined|Infinity/);
        if (route.tag) assert.ok(route.tag.x - route.tag.width / 2 >= 0 && route.tag.x + route.tag.width / 2 <= width);
      }
    }
  }
  assert.equal(planMap(example, 320).vertical, true);
  assert.equal(planMap(example, 800).vertical, false);
  assert.equal(planMap(example, 800).routes.filter(r => r.back).length, 1);
  assert.equal(planMap(example, 800).routes.filter(r => r.tag?.label === "Apruebas").length, 1);
});

test("para grafos largos o con cruces conserva los destinos en las fichas", () => {
  assert.equal(planMap(from({ steps: Array(16).fill(steps[0]) }), 840), null);
  assert.equal(planMap(from({ steps, links: [[1,2],[1,3],[2,3]] }), 840), null);
  assert.equal(planMap(from({ steps, links: [[1,2],[2,1],[3,2]] }), 840), null);
});
