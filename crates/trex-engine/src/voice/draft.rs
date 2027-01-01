//! Lo que se dicta, mezclado con lo que se escribe. De `src/dictationDraft.ts`.
//!
//! El reconocedor corrige lo que ya dijo mientras la persona puede estar editando ese mismo texto: manda siempre lo que escribió
//! ella, y solo siguen cambiando las palabras que vienen después.
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::text::{is_space, trim};

/// El tramo del texto que ocupa la frase que se está dictando.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Live {
    pub start: usize,
    pub end: usize,
    segment: Option<u64>,
    hypothesis: String,
    /// Lo que ya está representado por palabras que la persona aceptó o corrigió.
    accepted: String,
    pub preview: bool,
    caret: Option<usize>,
    /// Lo que había seleccionado donde ahora se ve la frase provisional.
    replaced: String,
}

impl Live {
    pub fn at(point: Range<usize>) -> Self { Self { start: point.start, end: point.end, ..Self::default() } }
}

/// Pone una frase en lugar de lo seleccionado, separada de lo que la rodea, y deja el cursor detrás.
pub fn insert(draft: &str, point: Range<usize>, text: &str) -> (String, Range<usize>) {
    let start = draft.floor_char_boundary(point.start);
    let end = draft.floor_char_boundary(point.end).max(start);
    let (before, after, phrase) = (&draft[..start], &draft[end..], trim(text));
    if phrase.is_empty() { return (draft.into(), start..end); }
    let lead = if before.is_empty() || before.ends_with(is_space) { "" } else { " " };
    let tail = if after.is_empty() || after.starts_with(|next| is_space(next) || ".,;:!?)".contains(next)) { "" } else { " " };
    let caret = before.len() + lead.len() + phrase.len();
    (format!("{before}{lead}{phrase}{tail}{after}"), caret..caret)
}

/// Lo que cambió entre dos textos: de dónde a dónde iba, hasta dónde llega ahora.
struct Edit { start: usize, end: usize, new_end: usize }

impl Edit {
    fn between(before: &str, after: &str) -> Self {
        let same = |pairs: &mut dyn Iterator<Item = (char, char)>| pairs.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum::<usize>();
        let start = same(&mut before.chars().zip(after.chars()));
        let tail = same(&mut before[start..].chars().rev().zip(after[start..].chars().rev()));
        Self { start, end: before.len() - tail, new_end: after.len() - tail }
    }
    fn shift(&self, at: usize) -> usize { at + self.new_end - self.end }
}

/// Mantiene el tramo en su sitio cuando la persona edita alrededor. Si corrige dentro, vale lo que se ve.
pub fn edited(live: Live, before: &str, after: &str) -> Live {
    if before == after { return live; }
    let edit = Edit::between(before, after);
    if edit.end <= live.start && !(edit.start == live.start && live.start == live.end) {
        return Live { start: edit.shift(live.start), end: edit.shift(live.end), caret: live.caret.map(|caret| edit.shift(caret)), ..live };
    }
    if edit.start > live.end || edit.start == live.end && edit.end > live.end && live.start != live.end { return live; }
    let end = if edit.end <= live.end { edit.shift(live.end) } else { edit.new_end };
    Live { start: end, end, preview: false, caret: None, replaced: String::new(), accepted: if live.hypothesis.is_empty() { live.accepted } else { live.hypothesis.clone() }, ..live }
}

struct Word { text: Vec<char>, start: usize }

fn words(text: &str) -> Vec<Word> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_]+").expect("expresión fija"));
    WORD.find_iter(text).map(|word| Word { text: word.as_str().to_lowercase().chars().collect(), start: word.start() }).collect()
}

/// Iguales salvo por una letra, si son largas.
fn close(first: &[char], second: &[char]) -> bool {
    if first == second { return true; }
    if first.len().min(second.len()) < 5 || first.len().abs_diff(second.len()) > 1 { return false; }
    let left = first.iter().zip(second).take_while(|(a, b)| a == b).count();
    first[left + usize::from(first.len() >= second.len())..] == second[left + usize::from(second.len() >= first.len())..]
}

/// Lo nuevo de una frase de la que ya se aceptó el principio. El reconocedor puede corregir o juntar palabras anteriores («Git Hub»):
/// se empareja lo aceptado con el comienzo de lo nuevo y se queda lo que sigue.
fn continuation<'a>(accepted: &str, text: &'a str) -> &'a str {
    let (old, new) = (words(accepted), words(text));
    if old.is_empty() { return text; }
    if new.is_empty() { return ""; }
    let joined = |a: &Word, b: &Word| [&a.text[..], &b.text[..]].concat();
    let mut cost: Vec<Vec<usize>> = vec![(0..=new.len()).map(|column| column * 3).collect()];
    for row in 1..=old.len() {
        let (word, mut line) = (&old[row - 1], vec![row * 3]);
        for column in 1..=new.len() {
            let candidate = &new[column - 1];
            let mut distance = (cost[row - 1][column] + 3).min(line[column - 1] + 3).min(cost[row - 1][column - 1] + if word.text == candidate.text { 0 } else { 2 });
            if row > 1 && close(&joined(&old[row - 2], word), &candidate.text) { distance = distance.min(cost[row - 2][column - 1] + 1); }
            if column > 1 && close(&joined(&new[column - 2], candidate), &word.text) { distance = distance.min(cost[row - 1][column - 2] + 1); }
            line.push(distance);
        }
        cost.push(line);
    }
    let last = &cost[old.len()];
    let usual = old.len().min(new.len());
    let consumed = (0..last.len()).fold(usual, |best, at| if last[at] < last[best] { at } else { best });
    let Some(start) = new.get(consumed).map(|word| word.start) else { return "" };
    &text[text[..start].trim_end_matches(['¿', '¡', '(', '«', '“']).len()..]
}

/// Lo que dice el reconocedor de una frase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard<'a> {
    pub segment: u64,
    pub text: &'a str,
    /// Ya no la va a cambiar.
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft { pub text: String, pub live: Option<Live>, pub selection: Range<usize> }

/// Pone en el texto lo que se acaba de oír. El cursor solo se mueve si seguía al dictado.
pub fn hear(Draft { text: draft, live, selection: point }: Draft, heard: Heard) -> Draft {
    if live.as_ref().and_then(|live| live.segment).is_some_and(|segment| heard.segment < segment) { return Draft { text: draft, live, selection: point }; }
    let same = live.filter(|live| live.segment.is_none_or(|segment| segment == heard.segment));
    if let Some(live) = same.as_ref().filter(|live| !heard.done && live.hypothesis == heard.text) { return Draft { text: draft, live: Some(live.clone()), selection: point }; }
    let range = same.unwrap_or_else(|| Live::at(point.clone()));
    let next_segment = |at: Range<usize>| Live { segment: Some(heard.segment + 1), ..Live::at(at) };
    let spoken = trim(continuation(&range.accepted, heard.text));
    if spoken.is_empty() && !range.preview {
        let live = if heard.done { next_segment(range.start..range.end) } else { Live { segment: Some(heard.segment), hypothesis: heard.text.into(), ..range } };
        return Draft { text: draft, live: Some(live), selection: point };
    }
    let replaced = if range.preview { range.replaced.clone() } else { draft[range.start..range.end].to_string() };
    let (text, caret) = if spoken.is_empty() {
        (format!("{}{replaced}{}", &draft[..range.start], &draft[range.end..]), range.start..range.start + replaced.len())
    } else { insert(&draft, range.start..range.end, spoken) };
    let end = text.len() - (draft.len() - range.end);
    let follows = match range.caret { Some(caret) => point == (caret..caret), None => point == (range.start..range.end) };
    let selection = if follows { caret.clone() } else {
        let edit = Edit::between(&draft, &text);
        let moved = |at: usize| if at <= edit.start { at } else if at >= edit.end { edit.shift(at) } else { text.floor_char_boundary(at.min(edit.new_end)) };
        moved(point.start)..moved(point.end)
    };
    let live = if heard.done { next_segment(caret) } else {
        Live { start: range.start, end, accepted: range.accepted, segment: Some(heard.segment), hypothesis: heard.text.into(), preview: !spoken.is_empty(), caret: Some(caret.start), replaced }
    };
    Draft { text, live: Some(live), selection }
}
