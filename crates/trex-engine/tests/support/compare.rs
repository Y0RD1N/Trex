//! Compara lo que hizo el motor de Rust con lo grabado del de TypeScript.
//!
//! Los identificadores generados cambian de un motor a otro: aquí cada uno del lado esperado se empareja
//! con el que aparece en su sitio, y desde entonces tienen que ir siempre juntos. Un `null` es lo mismo que
//! un campo ausente y `3`, lo mismo que `3.0`. El orden de las claves solo cuenta dentro de los textos.
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

/// Los que da el reloj y el contador del guion: `localId()`, `crypto.randomUUID()` y las consultas de terminales.
static GENERATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:trex-)?00000000-0000-4000-8000-[0-9a-f]{12}|trex-terminals-\d+-\d+|trex-[0-9a-z]{8}-[0-9a-z]+").unwrap()
});
/// La hora de «se restablece a las 14:30» depende de la zona del equipo.
static LOCAL_TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"a las \d{1,2}:\d{2}(\s?[ap]\.\s?m\.)?").unwrap());

/// El ejemplo de cómo se adjunta un archivo cambia en Windows. Lo grabado lleva el de Linux.
const FILE_EXAMPLES: [&str; 2] = ["Use [CV.pdf](<C:/My Files/CV.pdf>), never /C:/ or /c/.", "Use [CV.pdf](</home/me/My Files/CV.pdf>)."];

/// Lo que se le pide a un proceso va en orden; el resto de los comandos de un paso, no.
const ORDERED: [&str; 3] = ["agent_spawn", "agent_write", "agent_kill"];

pub type Call = (String, Value);

#[derive(Debug, Clone, PartialEq)]
pub struct Difference { pub path: String, pub expected: String, pub actual: String }

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "  {}\n    esperado: {}\n    obtenido: {}", self.path, self.expected, self.actual)
    }
}

type Outcome = Result<(), Difference>;

#[derive(Debug, Clone, Default)]
pub struct Comparison {
    /// Identificadores ya emparejados: del esperado al obtenido y al revés.
    pairs: HashMap<String, String>,
    back: HashMap<String, String>,
    /// Los procesos que el motor de Rust ya mandó cerrar, en este paso o en otro anterior.
    killed: HashSet<String>,
}

impl Comparison {
    pub fn calls(&mut self, expected: &[Call], actual: &[Call]) -> Outcome {
        let split = |calls: &[Call]| calls.iter().cloned().partition::<Vec<Call>, _>(|(name, _)| ORDERED.contains(&name.as_str()));
        let ((expected, loose), (actual, mut others)) = (split(expected), split(actual));
        let (mut expected, mut index) = (expected.iter(), 0);
        let mut wanted = expected.next();
        for call in &actual {
            // Un proceso que termina de lanzarse con el chat ya cerrado se quedaba vivo en la ventana: el cierre había
            // llegado antes de que existiera. El motor de Rust lo cierra otra vez, y es la única llamada de más que vale.
            if self.kills_again(call) && wanted != Some(call) { continue; }
            index += 1;
            let path = format!("llamada {index} al proceso");
            match wanted {
                Some((name, args)) if *name == call.0 => self.values(&format!("{path}: {name}"), args, &call.1, true)?,
                other => return Err(Difference { path, expected: show_call(other), actual: show_call(Some(call)) }),
            }
            wanted = expected.next();
        }
        if wanted.is_some() { return Err(Difference { path: format!("llamada {} al proceso", index + 1), expected: show_call(wanted), actual: "nada".into() }); }
        for call in &loose {
            let mut closest = None;
            let found = others.iter().position(|other| {
                if other.0 != call.0 { return false; }
                let mut trial = self.clone();
                match trial.values(&call.0, &call.1, &other.1, true) {
                    Ok(()) => { *self = trial; true }
                    Err(difference) => { closest.get_or_insert(difference); false }
                }
            });
            match (found, closest) {
                (Some(index), _) => { others.remove(index); }
                (None, Some(difference)) => return Err(difference),
                (None, None) => return Err(Difference { path: call.0.clone(), expected: show_call(Some(call)), actual: "no se pidió".into() }),
            }
        }
        match others.first() {
            Some(extra) => Err(Difference { path: extra.0.clone(), expected: "nada".into(), actual: show_call(Some(extra)) }),
            None => Ok(()),
        }
    }

    /// Es un `agent_kill` de un proceso que ya se había mandado cerrar. Si no, lo apunta.
    fn kills_again(&mut self, (name, args): &Call) -> bool {
        name == "agent_kill" && !self.killed.insert(args["id"].as_str().unwrap_or_default().into())
    }

    /// `written`: va dirigido al asistente, así que un texto con JSON se compara como JSON y no letra a letra.
    pub fn values(&mut self, path: &str, expected: &Value, actual: &Value, written: bool) -> Outcome {
        match (expected, actual) {
            (Value::Object(left), Value::Object(right)) => {
                let extra = right.keys().filter(|key| !left.contains_key(*key));
                for key in left.keys().chain(extra) {
                    self.values(&format!("{path}.{key}"), field(left, key), field(right, key), written)?;
                }
                Ok(())
            }
            (Value::Array(left), Value::Array(right)) => {
                for (index, (left, right)) in left.iter().zip(right).enumerate() { self.values(&format!("{path}[{index}]"), left, right, written)?; }
                if left.len() == right.len() { return Ok(()); }
                let index = left.len().min(right.len());
                let show_item = |list: &[Value]| list.get(index).map(show).unwrap_or_else(|| "nada".into());
                Err(Difference { path: format!("{path}[{index}]"), expected: show_item(left), actual: show_item(right) })
            }
            (Value::String(left), Value::String(right)) => self.texts(path, left, right, written),
            (Value::Number(left), Value::Number(right)) if left.as_f64() == right.as_f64() => Ok(()),
            (left, right) if left == right => Ok(()),
            (left, right) => Err(Difference { path: path.into(), expected: show(left), actual: show(right) }),
        }
    }

    fn texts(&mut self, path: &str, expected: &str, actual: &str, written: bool) -> Outcome {
        let (left, right) = (anywhere(expected), anywhere(actual));
        if self.same_text(&left, &right) { return Ok(()); }
        if let (true, Some(left), Some(right)) = (written, nested(&left), nested(&right)) {
            same_order(path, &left, &right)?;
            return self.values(path, &left, &right, true);
        }
        let (expected, actual) = around_difference(&left, &right);
        Err(Difference { path: path.into(), expected, actual })
    }

    /// Lo que rodea a los identificadores es igual y cada uno sigue con su pareja.
    fn same_text(&mut self, expected: &str, actual: &str) -> bool {
        let mut pairs = Vec::new();
        let (mut left, mut right) = (GENERATED.find_iter(expected), GENERATED.find_iter(actual));
        let (mut from, mut other_from) = (0, 0);
        loop {
            match (left.next(), right.next()) {
                (Some(id), Some(other)) if expected[from..id.start()] == actual[other_from..other.start()] => {
                    pairs.push((id.as_str(), other.as_str()));
                    (from, other_from) = (id.end(), other.end());
                }
                (None, None) if expected[from..] == actual[other_from..] => break,
                _ => return false,
            }
        }
        let agrees = |known: &HashMap<String, String>, key: &str, value: &str| known.get(key).map_or(true, |other| other == value);
        let mut next = self.clone();
        for (id, other) in pairs {
            if !agrees(&next.pairs, id, other) || !agrees(&next.back, other, id) { return false; }
            next.pairs.insert(id.into(), other.into());
            next.back.insert(other.into(), id.into());
        }
        *self = next;
        true
    }
}

static NULL: Value = Value::Null;
fn field<'a>(object: &'a Map<String, Value>, key: &str) -> &'a Value { object.get(key).unwrap_or(&NULL) }

/// El texto sin lo que depende del equipo en el que se ejecuta.
fn anywhere(text: &str) -> Cow<'_, str> {
    let [windows, linux] = FILE_EXAMPLES;
    let text = LOCAL_TIME.replace_all(text, "a las ··:··");
    if text.contains(windows) { text.replace(windows, linux).into() } else { text }
}

fn nested(text: &str) -> Option<Value> { serde_json::from_str(text).ok().filter(|value: &Value| value.is_object() || value.is_array()) }

/// Un asistente lee estas líneas tal cual: las claves tienen que ir en el mismo orden.
fn same_order(path: &str, expected: &Value, actual: &Value) -> Outcome {
    match (expected, actual) {
        (Value::Object(left), Value::Object(right)) => {
            let keys = |object: &Map<String, Value>, other: &Map<String, Value>| -> Vec<String> {
                object.iter().filter(|(key, value)| !value.is_null() && !field(other, key).is_null()).map(|(key, _)| key.clone()).collect()
            };
            let (before, after) = (keys(left, right), keys(right, left));
            if before != after {
                return Err(Difference { path: format!("{path} (orden de las claves)"), expected: before.join(", "), actual: after.join(", ") });
            }
            before.iter().try_for_each(|key| same_order(&format!("{path}.{key}"), field(left, key), field(right, key)))
        }
        (Value::Array(left), Value::Array(right)) => {
            left.iter().zip(right).enumerate().try_for_each(|(index, (left, right))| same_order(&format!("{path}[{index}]"), left, right))
        }
        _ => Ok(()),
    }
}

fn show_call(call: Option<&Call>) -> String { call.map_or_else(|| "nada".into(), |(name, args)| format!("{name} {}", show(args))) }

fn show(value: &Value) -> String { shorten(&value.to_string(), 0) }

const SHOWN: usize = 400;
fn shorten(text: &str, from: usize) -> String {
    let piece: String = text.chars().skip(from).take(SHOWN).collect();
    let rest = text.chars().count() > from + SHOWN;
    format!("{}{piece}{}", if from > 0 { "…" } else { "" }, if rest { "…" } else { "" })
}

/// De dos textos largos, el trozo donde dejan de ser iguales.
fn around_difference(expected: &str, actual: &str) -> (String, String) {
    let common = expected.chars().zip(actual.chars()).take_while(|(left, right)| left == right).count();
    let from = common.saturating_sub(60);
    (format!("{:?}", shorten(expected, from)), format!("{:?}", shorten(actual, from)))
}
