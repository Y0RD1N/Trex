//! Los mapas que dibuja un asistente (`trex-map`) y los diagramas de flujo de Mermaid que se entienden enteros.
//! El asistente aporta datos, nunca marcado, rutas ni acciones.
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::Value;

use crate::json::{record, Fields, Json};

const MAX_SOURCE: usize = 20_000;
const MAX_STEPS: usize = 16;
const MAX_LINKS: usize = 32;

pub const ICONS: [&str; 19] = ["sources", "write", "review", "web", "mail", "code", "build", "test", "launch", "data", "idea", "decision",
    "claude", "antigravity", "terminal", "chip", "browser", "panel", "result"];
pub const COLORS: [&str; 5] = ["mint", "gold", "blue", "rose", "violet"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep { pub label: String, pub detail: String, pub caption: String, pub owner: String, pub icon: &'static str, pub color: &'static str }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanLink { pub from: usize, pub to: usize, pub label: String, pub both_ways: bool }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualPlan { pub title: String, pub headline: String, pub steps: Vec<PlanStep>, pub links: Vec<PlanLink>, pub focus: usize }

/// Un trozo de texto y, si nombra otra etapa del mapa, cuál.
pub type Mention = (String, Option<usize>);

fn make_step(label: &str, asked: &Json, at: usize, count: usize) -> Option<PlanStep> {
    static HINTS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| [
        (r"^claude( code)?$", "claude"), (r"^antigravity$", "antigravity"), (r"^(trex cli|terminal)$", "terminal"),
        (r"^(controlador|coordinador|controller|procesador|cpu|rust)\b", "chip"), (r"^(memoria|memory)\b", "data"), (r"^(proyectos|projects)\b", "sources"),
        (r"^(tareas|seguimiento de tareas)\b", "test"), (r"^(chromium|chrome|navegador)\b", "browser"), (r"^panel\b", "panel"), (r"^(resultados?|results?)\b", "result"),
        (r"^skills?$", "launch"), (r"revis|valida|approv|aproba|aprueba|review|verific", "review"), (r"correo|boletín|mail|newsletter", "mail"), (r"publica|web|sitio|browser", "web"),
        (r"redact|escrib|borrador|document|draft|writ", "write"), (r"fuente|investig|source|research|anali", "sources"), (r"prueb|test|ensay", "test"), (r"implement|código|code|program", "code"),
        (r"dato|data|almacen|migr", "data"), (r"deploy|despl|lanz|launch|entreg", "launch"), (r"diseñ|idea|plan|defin", "idea"),
    ].into_iter().map(|(pattern, icon)| (Regex::new(pattern).unwrap(), icon)).collect());
    let label = label.trim();
    if label.is_empty() || label.encode_utf16().count() > 160 { return None; }
    let lower = label.to_lowercase();
    let icon = ICONS.into_iter().find(|icon| *icon == asked.text("icon")).or_else(|| HINTS.iter().find(|(hint, _)| hint.is_match(&lower)).map(|(_, icon)| *icon))
        .unwrap_or(if at == 0 { "idea" } else if at + 1 == count { "launch" } else { "build" });
    let color = COLORS.into_iter().find(|color| *color == asked.text("color")).unwrap_or(match icon {
        "decision" | "review" | "test" => "gold",
        _ if icon == "terminal" || matches!(lower.as_str(), "skill" | "skills") => "violet",
        "claude" => "rose",
        "web" | "browser" | "panel" | "antigravity" | "mail" | "launch" => "blue",
        _ if at + 1 == count => "blue",
        _ => "mint",
    });
    let text = |key: &str| asked.text(key).trim().to_string();
    Some(PlanStep { label: label.into(), icon, color, detail: text("detail"), caption: text("caption"), owner: text("owner") })
}

/// Un número de etapa, contado desde 1 como en la interfaz.
fn stage(value: &Value, count: usize) -> Option<usize> {
    value.as_f64().filter(|number| number.fract() == 0.0 && (1.0..=count as f64).contains(number)).map(|number| number as usize - 1)
}

pub fn parse_visual_plan(source: &str) -> Option<VisualPlan> {
    if source.encode_utf16().count() > MAX_SOURCE { return None; }
    let input: Value = serde_json::from_str(source).ok()?;
    let input = record(&input)?;
    let given = input.field("steps").as_array()?;
    let count = given.len();
    if !(2..=MAX_STEPS).contains(&count) { return None; }
    let steps = given.iter().enumerate().map(|(at, step)| record(step).and_then(|step| make_step(step.text("label"), step, at, count))).collect::<Option<Vec<_>>>()?;
    let links = match input.get("links") {
        None => (1..count).map(|to| PlanLink { from: to - 1, to, label: String::new(), both_ways: false }).collect(),
        Some(links) => {
            let links = links.as_array().filter(|links| (1..=MAX_LINKS).contains(&links.len()))?;
            links.iter().map(|link| {
                let link = link.as_array().filter(|link| matches!(link.len(), 2 | 3))?;
                let (from, to) = (stage(&link[0], count)?, stage(&link[1], count)?);
                let label = match link.get(2) { None => "", Some(label) => label.as_str()? };
                (from != to).then(|| PlanLink { from, to, label: label.trim().into(), both_ways: false })
            }).collect::<Option<Vec<_>>>()?
        }
    };
    let or = |text: &str, other: &str| if text.trim().is_empty() { other.to_string() } else { text.trim().to_string() };
    let title = or(input.text("title"), "Plan de trabajo");
    Some(VisualPlan { headline: or(input.text("headline"), &title), title, steps, links, focus: stage(input.field("focus"), count).unwrap_or(0) })
}

impl VisualPlan {
    /// A dónde se va desde una etapa: el destino y lo que dice la flecha.
    pub fn destinations(&self, at: usize) -> Vec<(usize, &str)> {
        self.links.iter().filter_map(|link| if link.from == at { Some((link.to, link.label.as_str())) } else if link.both_ways && link.to == at { Some((link.from, link.label.as_str())) } else { None }).collect()
    }

    /// Qué partes de un texto nombran a una vecina de esa etapa sin duda posible. Cada una, una vez.
    pub fn mentions(&self, active: usize, text: &str) -> Vec<Mention> {
        let mut names: HashMap<String, Option<usize>> = HashMap::new();
        for link in &self.links {
            let other = if link.from == active { link.to } else if link.to == active { link.from } else { continue };
            let name = self.steps[other].label.to_lowercase();
            if name.chars().count() > 1 { names.entry(name).and_modify(|found| if *found != Some(other) { *found = None; }).or_insert(Some(other)); }
        }
        let mut keys: Vec<_> = names.keys().map(|name| regex::escape(name)).collect();
        keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
        let whole = || vec![(text.to_string(), None)];
        if keys.is_empty() || text.is_empty() { return whole(); }
        let Ok(pattern) = RegexBuilder::new(&keys.join("|")).case_insensitive(true).build() else { return whole() };
        let word = |letter: Option<char>| letter.is_some_and(|letter| letter.is_alphanumeric() || letter == '_');
        let (mut parts, mut at) = (Vec::new(), 0);
        for found in pattern.find_iter(text) {
            if word(text[..found.start()].chars().next_back()) || word(text[found.end()..].chars().next()) { continue; }
            let Some(Some(stage)) = names.remove(&found.as_str().to_lowercase()) else { continue };
            if at < found.start() { parts.push((text[at..found.start()].to_string(), None)); }
            parts.push((found.as_str().to_string(), Some(stage)));
            at = found.end();
        }
        if at < text.len() { parts.push((text[at..].to_string(), None)); }
        parts
    }

    /// Las etapas por columnas. Los ciclos se abren por el orden del plan; un enlace a una etapa anterior también puede
    /// ser una entrada (A → B ← C).
    pub fn levels(&self) -> Vec<Vec<usize>> {
        let mut parents: Vec<Vec<usize>> = vec![Vec::new(); self.steps.len()];
        let add = |list: &mut Vec<usize>, one: usize| if !list.contains(&one) { list.push(one); };
        for link in self.links.iter().filter(|link| link.from < link.to) { add(&mut parents[link.to], link.from); }
        for link in self.links.iter().filter(|link| link.from >= link.to) {
            let (mut above, mut at) = (parents[link.from].clone(), 0);
            while at < above.len() { for parent in parents[above[at]].clone() { add(&mut above, parent); } at += 1; }
            if !above.contains(&link.to) { add(&mut parents[link.to], link.from); }
        }
        fn rank(at: usize, parents: &[Vec<usize>], depth: &mut Vec<Option<usize>>) -> usize {
            if let Some(known) = depth[at] { return known; }
            let deep = parents[at].iter().map(|parent| rank(*parent, parents, depth) + 1).max().unwrap_or(0);
            depth[at] = Some(deep);
            deep
        }
        let (mut depth, mut levels) = (vec![None; self.steps.len()], Vec::<Vec<usize>>::new());
        for at in 0..self.steps.len() {
            let deep = rank(at, &parents, &mut depth);
            if levels.len() <= deep { levels.resize(deep + 1, Vec::new()); }
            levels[deep].push(at);
        }
        levels
    }
}

/// Un diagrama de flujo de Mermaid, solo si se entiende entero. Los estilos, los subgrafos y los demás diagramas no.
pub fn mermaid_plan(source: &str) -> Option<VisualPlan> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:flowchart|graph)\s+(?:TD|TB|LR|RL|BT)\s*(?:;|$)").unwrap());
    static NODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^([\p{L}\p{N}_]+(?:-[\p{L}\p{N}_]+)*)\s*(?:\[("[^"]*"|[^\[\]]+)\]|\(("[^"]*"|[^()]+)\)|\{("[^"]*"|[^{}]+)\})?"#).unwrap());
    static ARROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^<?(?:-->\s*(?:\|([^|]+)\|)?|--\s+(\S(?:.*?\S)?)\s+-->)").unwrap());
    static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
    let unquote = |text: &str| -> String { let text = text.trim(); text.strip_prefix('"').and_then(|text| text.strip_suffix('"')).filter(|text| !text.contains('"')).unwrap_or(text).to_string() };
    if source.encode_utf16().count() > MAX_SOURCE { return None; }
    let mut lines = source.trim().lines().map(str::trim).filter(|line| !line.is_empty() && !(line.starts_with("%%") && !line.starts_with("%%{")));
    let first = lines.next()?;
    let first = first[HEAD.find(first)?.end()..].trim();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut nodes: Vec<(String, bool)> = Vec::new();
    let mut links: Vec<PlanLink> = Vec::new();
    for raw in std::iter::once(first).chain(lines) {
        let (mut line, mut label, mut both_ways, mut previous) = (raw, String::new(), false, Vec::<usize>::new());
        while !line.is_empty() {
            let mut group: Vec<usize> = Vec::new();
            loop {
                let found = NODE.captures(line)?;
                let choice = found.get(4);
                let named = found.get(2).or(found.get(3)).or(choice).map(|text| BREAK.replace_all(&unquote(text.as_str()), " ").trim().to_string());
                if named.as_ref().is_some_and(|name| name.is_empty() || name.contains(['<', '>', '`'])) { return None; }
                let id = &found[1];
                let at = ids.get(id).copied().unwrap_or(nodes.len());
                if at >= MAX_STEPS || group.contains(&at) { return None; }
                if named.is_some() || !ids.contains_key(id) {
                    let node = (named.unwrap_or_else(|| id.to_string()), choice.is_some());
                    if at < nodes.len() { nodes[at] = node; } else { nodes.push(node); }
                }
                ids.insert(id.to_string(), at);
                group.push(at);
                line = line[found.get(0)?.end()..].trim();
                let Some(rest) = line.strip_prefix('&') else { break };
                line = rest.trim();
            }
            for from in &previous { for to in &group {
                if from == to || links.len() >= MAX_LINKS { return None; }
                links.push(PlanLink { from: *from, to: *to, label: label.clone(), both_ways });
            } }
            if line.is_empty() || line.starts_with(';') { previous.clear(); line = line.get(1..).unwrap_or("").trim(); continue; }
            let arrow = ARROW.captures(line)?;
            label = unquote(arrow.get(1).or(arrow.get(2)).map_or("", |text| text.as_str()));
            both_ways = line.starts_with('<');
            previous = group;
            line = line[arrow.get(0)?.end()..].trim();
            if line.is_empty() { return None; }
        }
    }
    let count = nodes.len();
    let steps = nodes.iter().enumerate().map(|(at, (name, choice))| {
        let asked = if *choice { Json::from_iter([("icon".to_string(), "decision".into())]) } else { Json::new() };
        make_step(name, &asked, at, count).filter(|_| links.iter().any(|link| link.from == at || link.to == at))
    }).collect::<Option<Vec<_>>>()?;
    let title = "Diagrama de flujo".to_string();
    (!links.is_empty()).then(|| VisualPlan { headline: title.clone(), title, steps, links, focus: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn from(plan: Value) -> Option<VisualPlan> { parse_visual_plan(&plan.to_string()) }
    fn steps() -> Value { json!([{ "label": "Fuentes" }, { "label": "Aprobar" }, { "label": "Publicar en la web" }]) }

    #[test]
    fn an_order_an_icon_and_a_color_are_guessed_and_nothing_else_is_taken() {
        let plan = from(json!({ "steps": steps(), "focus": 0 })).unwrap();
        assert_eq!(plan.steps.iter().map(|step| (step.icon, step.color)).collect::<Vec<_>>(), [("sources", "mint"), ("review", "gold"), ("web", "blue")]);
        assert_eq!((plan.links.iter().map(|link| (link.from, link.to)).collect::<Vec<_>>(), plan.focus, plan.title.as_str()), (vec![(0, 1), (1, 2)], 0, "Plan de trabajo"));
        let styled = from(json!({ "steps": [{ "label": "<img src=x>", "color": "red;opacity:0", "icon": "constructor" }, { "label": "Aprobar" }] })).unwrap();
        assert_eq!((styled.steps[0].label.as_str(), styled.steps[0].icon, styled.steps[0].color), ("<img src=x>", "idea", "mint"));
    }

    #[test]
    fn incomplete_or_oversized_data_is_not_drawn() {
        for bad in [json!(null), json!([]), json!({}), json!({ "steps": [{ "label": "a" }] }), json!({ "steps": [null, "x"] }), json!({ "steps": vec![json!({ "label": "a" }); 17] }),
            json!({ "steps": [{ "label": " " }, { "label": "b" }] }), json!({ "steps": steps(), "title": "x".repeat(20_001) })] { assert_eq!(from(bad), None); }
        for links in [json!([]), json!([[0, 2]]), json!([[1, 4]]), json!([[1, 2.1]]), json!([[1, 1]]), json!([["1", 2]]), json!([[1, 2, {}]]), json!([[1, 2, "dato", 4]]), json!([null]), json!(vec![json!([1, 2]); 33])] {
            assert_eq!(from(json!({ "steps": steps(), "links": links })), None, "{links}");
        }
        assert_eq!(parse_visual_plan("{\"steps\":["), None);
    }

    #[test]
    fn a_text_links_only_the_neighbours_it_names_without_doubt() {
        let labels: Vec<_> = ["Origen", "C++", "Ruta", "Ruta", "web"].iter().map(|label| json!({ "label": label })).collect();
        let plan = from(json!({ "steps": labels, "links": [[1, 2], [1, 3], [1, 4], [1, 5]] })).unwrap();
        assert_eq!(plan.mentions(0, "Ruta a C++ en webmail"), [("Ruta a ".into(), None), ("C++".into(), Some(1)), (" en webmail".into(), None)]);
        assert_eq!(plan.mentions(0, "c++ y otra vez C++"), [("c++".into(), Some(1)), (" y otra vez C++".into(), None)]);
    }

    #[test]
    fn mermaid_flows_are_drawn_when_understood_whole() {
        let plan = mermaid_plan("flowchart TD\n A[\"Redactar<br/>en español\"] --> B{¿Listo?}\n B -->|Sí| C(Publicar)\n B -- No --> A;").unwrap();
        assert_eq!(plan.steps.iter().map(|step| step.label.as_str()).collect::<Vec<_>>(), ["Redactar en español", "¿Listo?", "Publicar"]);
        assert_eq!((plan.steps[1].icon, plan.links.iter().map(|link| link.label.as_str()).collect::<Vec<_>>()), ("decision", vec!["", "Sí", "No"]));
        assert_eq!(mermaid_plan("graph LR;\nA-->B-->C").unwrap().steps.len(), 3);
        let mixed = mermaid_plan("%% Título\ngraph LR; A[\"Tú; yo\"] <-->|Voz| B[Asistente]; B --> C & D; C & D --> E").unwrap();
        assert_eq!(mixed.destinations(1), [(0, "Voz"), (2, ""), (3, "")]);
        assert_eq!(mixed.destinations(4), []);
        for bad in ["sequenceDiagram\nA->>B: Hello", "flowchart LR\nA-->B\nclassDef blue fill:#ccc", "flowchart LR\nsubgraph abc\nA-->B\nend", "flowchart LR\nA --> B\nC", "graph LR\nA --> B\nclick B callback",
            "graph LR\nA[<b>Otro</b>] --> B", "graph LR\nA -->", "flowchart TD\nA <--> A", "flowchart TD\nA <--> B &", "flowchart TD\nA <--> B\n%%{init: {}}%%"] { assert_eq!(mermaid_plan(bad), None, "{bad}"); }
    }

    #[test]
    fn columns_follow_the_plan_even_with_cycles() {
        let labels: Vec<_> = (0..9).map(|at| json!({ "label": format!("n{at}") })).collect();
        let plan = from(json!({ "steps": labels, "links": [[1, 5], [2, 5], [3, 5], [4, 5], [5, 6], [6, 7], [6, 8], [7, 6], [8, 5], [8, 9]] })).unwrap();
        assert_eq!(plan.levels(), [vec![0, 1, 2, 3], vec![4], vec![5], vec![6, 7], vec![8]]);
    }
}
