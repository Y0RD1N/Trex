//! Lectura de datos sin tipo. Los asistentes cambian su protocolo sin avisar: un campo que falta o
//! llega con otra forma cuenta como vacío, nunca como un error.
use std::io;

use serde::Serialize;
use serde_json::ser::{Formatter, Serializer};
use serde_json::{Map, Value};

pub type Json = Map<String, Value>;

/// El valor, si es un objeto.
pub fn record(value: &Value) -> Option<&Json> { value.as_object() }

/// El texto, o vacío.
pub fn text(value: &Value) -> &str { value.as_str().unwrap_or("") }

/// La lista, o vacía.
pub fn list(value: &Value) -> &[Value] { value.as_array().map(Vec::as_slice).unwrap_or(&[]) }

/// Lo que JavaScript da por cierto en un `if`: todo menos `null`, `false`, `0` y el texto vacío.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `String(value)` de un número: `5`, `0.25`, `1e+21`, `1e-7`.
pub fn number_text(value: f64) -> String {
    let size = value.abs();
    if value.is_nan() { return "NaN".into(); }
    if value.is_infinite() { return if value > 0.0 { "Infinity" } else { "-Infinity" }.into(); }
    if size == 0.0 { return "0".into(); }
    if (1e-6..1e21).contains(&size) { return value.to_string(); }
    let text = format!("{value:e}");
    if size < 1.0 { text } else { text.replacen('e', "e+", 1) }
}

/// Escribe los números como JavaScript; lo demás ya sale igual.
struct ScriptNumbers;

impl Formatter for ScriptNumbers {
    fn write_f64<W: ?Sized + io::Write>(&mut self, out: &mut W, value: f64) -> io::Result<()> { out.write_all(number_text(value).as_bytes()) }
    fn write_u64<W: ?Sized + io::Write>(&mut self, out: &mut W, value: u64) -> io::Result<()> {
        // A partir de aquí JavaScript ya no distingue un entero del siguiente.
        if value > 1 << 53 { self.write_f64(out, value as f64) } else { write!(out, "{value}") }
    }
    fn write_i64<W: ?Sized + io::Write>(&mut self, out: &mut W, value: i64) -> io::Result<()> {
        if value.unsigned_abs() > 1 << 53 { self.write_f64(out, value as f64) } else { write!(out, "{value}") }
    }
}

/// `JSON.stringify(value)`: como `to_string`, pero `3.0` se escribe `3`. Para el JSON que se enseña o se compara.
pub fn stringify(value: &impl Serialize) -> String {
    let mut text = Vec::new();
    match value.serialize(&mut Serializer::with_formatter(&mut text, ScriptNumbers)) {
        Ok(()) => String::from_utf8(text).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// Lee una línea de un asistente. Al recortar una salida por en medio de un emoji queda media pareja UTF-16
/// («\ud83d» sola), que JavaScript acepta y Rust no: se cambia por «�» en vez de perder la línea entera.
pub fn parse(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok().or_else(|| serde_json::from_str(&mend_surrogates(line)?).ok())
}

fn mend_surrogates(line: &str) -> Option<String> {
    let unit = |at: usize| line.get(at..at + 6)?.strip_prefix("\\u").and_then(|digits| u16::from_str_radix(digits, 16).ok());
    let (mut mended, mut copied, mut at) = (String::new(), 0, 0);
    while let Some(step) = line.get(at..).and_then(|rest| rest.find('\\')) {
        at += step;
        match unit(at) {
            Some(0xd800..=0xdbff) if matches!(unit(at + 6), Some(0xdc00..=0xdfff)) => at += 12,
            Some(0xd800..=0xdfff) => {
                mended.push_str(&line[copied..at]);
                mended.push_str("\\ufffd");
                at += 6;
                copied = at;
            }
            Some(_) => at += 6,
            None => at += 2,
        }
    }
    (copied > 0).then(|| mended + &line[copied..])
}

static NULL: Value = Value::Null;

/// Lee campos de un objeto sin comprobar antes si están: el que falta es `null`.
pub trait Fields {
    fn field(&self, key: &str) -> &Value;
    fn text(&self, key: &str) -> &str { text(self.field(key)) }
    fn list(&self, key: &str) -> &[Value] { list(self.field(key)) }
    fn record(&self, key: &str) -> Option<&Json> { record(self.field(key)) }
    fn flag(&self, key: &str) -> bool { self.field(key) == &Value::Bool(true) }
    /// El número, si es finito.
    fn number(&self, key: &str) -> Option<f64> { self.field(key).as_f64() }
}

impl Fields for Json { fn field(&self, key: &str) -> &Value { self.get(key).unwrap_or(&NULL) } }
impl Fields for Value { fn field(&self, key: &str) -> &Value { self.get(key).unwrap_or(&NULL) } }

/// Números que en JavaScript pueden llevar decimales. Se escriben como allí (`3`, no `3.0`): hay
/// clientes que esperan un entero. Uso: `#[serde(with = "crate::json::number")]`.
pub mod number {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 { (*value as i64).serialize(serializer) } else { value.serialize(serializer) }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> { f64::deserialize(deserializer) }

    /// Lo mismo para `Option<f64>`.
    pub mod option {
        use super::*;

        pub fn serialize<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
            match value { Some(value) => super::serialize(value, serializer), None => serializer.serialize_none() }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> { Option::deserialize(deserializer) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_conditions_read_as_in_javascript() {
        let texts = [0.0, -0.0, 5.0, -1.5, 0.1 + 0.2, 1e20, 1e21, 1.25e22, 1e-6, 1.5e-7, 123456789012345680.0].map(number_text);
        assert_eq!(texts, ["0", "0", "5", "-1.5", "0.30000000000000004", "100000000000000000000", "1e+21", "1.25e+22", "0.000001", "1.5e-7", "123456789012345680"]);
        let values = serde_json::json!([null, false, 0, -0.0, "", true, 1, 0.5, "0", [], {}]);
        assert_eq!(list(&values).iter().map(truthy).collect::<Vec<_>>(), [false, false, false, false, false, true, true, true, true, true, true]);
    }

    #[test]
    fn json_is_written_as_in_javascript() {
        let value: Value = serde_json::from_str(r#"{"z":1.0,"a":[0.5,-0.0,1e21,-3,12345678901234567890,-9007199254740993],"t":"é\u001b\n\u2028\"\\/"}"#).unwrap();
        assert_eq!(stringify(&value), "{\"z\":1,\"a\":[0.5,0,1e+21,-3,12345678901234567000,-9007199254740992],\"t\":\"é\\u001b\\n\u{2028}\\\"\\\\/\"}");
    }

    #[test]
    fn a_line_with_half_an_emoji_is_still_read() {
        let read = |line: &str| parse(line).map(|value| value.text("a").to_string());
        assert_eq!(read(r#"{"a":"x\ud83d"}"#).as_deref(), Some("x\u{fffd}"));
        assert_eq!(read(r#"{"a":"\ude00 \ud83d\ude00 \ud83d\n"}"#).as_deref(), Some("\u{fffd} \u{1f600} \u{fffd}\n"), "las parejas enteras no se tocan");
        assert_eq!(read(r#"{"a":"\\ud83d \ud83d"}"#).as_deref(), Some("\\ud83d \u{fffd}"), "una barra escrita no es un escape");
        assert_eq!(read("ruido del shell \\"), None);
    }
}
