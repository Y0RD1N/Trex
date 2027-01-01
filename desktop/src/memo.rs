//! Lo que esta ventana recuerda de un día para otro y no es de ningún servidor: qué panel tenía abierto cada chat, los anchos,
//! lo que se plegó. Va en un archivo suyo, así que cada equipo tiene lo suyo aunque se conecten al mismo servidor.
use std::path::PathBuf;

use gpui_kit::{App, Global};
use serde_json::{json, Map, Value};

#[derive(Default)]
pub struct Memo { file: PathBuf, values: Map<String, Value> }

impl Global for Memo {}

impl Memo {
    /// Un archivo que falta o no se entiende es una ventana sin recuerdos: no impide abrirla.
    pub fn install(file: PathBuf, cx: &mut App) {
        let values = std::fs::read(&file).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
        cx.set_global(Self { file, values });
    }

    pub fn get(name: &str, cx: &App) -> Option<Value> { cx.try_global::<Self>()?.values.get(name).cloned() }

    pub fn set(name: &str, value: Value, cx: &mut App) {
        if !cx.has_global::<Self>() { return; }
        let memo = cx.global_mut::<Self>();
        if memo.values.get(name) == Some(&value) { return; }
        memo.values.insert(name.into(), value);
        if let Err(error) = memo.write() { eprintln!("No se guardó lo que recuerda la ventana: {error}"); }
    }

    /// Primero al lado y luego en su sitio: un corte a medias no estropea lo que había.
    fn write(&self) -> std::io::Result<()> {
        let beside = self.file.with_extension("nuevo");
        std::fs::write(&beside, serde_json::to_vec_pretty(&self.values)?)?;
        std::fs::rename(beside, &self.file)
    }
}

/// Apunta algo de un chat en una lista de parejas, con lo último al final y sin pasar de `most`.
pub fn note(list: Option<Value>, chat: &str, value: &str, most: usize) -> Value {
    let mut pairs = match list { Some(Value::Array(pairs)) => pairs, _ => Vec::new() };
    pairs.retain(|pair| pair[0] != chat);
    pairs.push(json!([chat, value]));
    pairs.drain(..pairs.len().saturating_sub(most));
    Value::Array(pairs)
}

/// Lo apuntado de un chat.
pub fn noted(list: Option<Value>, chat: &str) -> Option<String> { list?.as_array()?.iter().find(|pair| pair[0] == chat)?[1].as_str().map(String::from) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_choice_of_each_chat_stays_and_the_oldest_leave() {
        let list = ["a", "b", "a", "c"].iter().zip(["git", "tasks", "closed", "git"]).fold(None, |list, (chat, tab)| Some(note(list, chat, tab, 2)));
        assert_eq!(["a", "b", "c"].map(|chat| noted(list.clone(), chat)), [Some("closed".into()), None, Some("git".into())]);
        assert_eq!(noted(Some(json!("otra cosa")), "a"), None);
    }
}
