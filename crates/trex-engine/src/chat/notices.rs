//! Cómo se juntan los avisos del hilo: las ediciones que se pisan, las conexiones que fallan y los que se repiten.
//! Es solo para verlos: ni el historial ni lo que recibe el asistente cambian.
use std::collections::{HashMap, HashSet};

use crate::chat::state::{ChatItem, Tone, ToolStatus};
use crate::chat::tasks::ChatAttribution;
use crate::coordination::{peer_notice, peer_note_parts, peer_turn_notes, PeerNoticeView};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeRow {
    /// Lo que avisan otras sesiones.
    Peer { notes: Vec<String>, at: Option<u64> },
    Connections { names: Vec<String>, originals: Vec<String> },
    Standard { count: usize },
}

/// Los avisos de un archivo en el que se pisan dos sesiones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNotice { pub path: String, pub notes: Vec<(String, PeerNoticeView)> }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerFiles { pub label: String, pub files: Vec<FileNotice>, pub reserved: usize }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerSections {
    /// Quién escribe, cuándo y qué.
    pub messages: Vec<(String, String, String)>,
    pub peers: Vec<PeerFiles>,
    pub other: Vec<String>,
}

/// Lo que dicen los avisos, por sesión. Se comparan rutas enteras: dos archivos pueden llamarse igual.
pub fn peer_sections(notes: &[String]) -> PeerSections {
    let mut found = PeerSections::default();
    for raw in notes {
        let view = match peer_notice(raw) {
            None => { found.other.push(raw.clone()); continue; }
            Some(PeerNoticeView::Message { age, from, text }) => { found.messages.push((from, age, text)); continue; }
            Some(view) => view,
        };
        let PeerNoticeView::Conflict { label, path, claimed, .. } = &view else { continue };
        let peer = found.peers.iter().position(|peer| peer.label == *label).unwrap_or_else(|| { found.peers.push(PeerFiles { label: label.clone(), files: Vec::new(), reserved: 0 }); found.peers.len() - 1 });
        let peer = &mut found.peers[peer];
        let file = peer.files.iter().position(|file| file.path == *path).unwrap_or_else(|| { peer.files.push(FileNotice { path: path.clone(), notes: Vec::new() }); peer.files.len() - 1 });
        let file = &mut peer.files[file];
        if *claimed && !file.notes.iter().any(|(_, note)| matches!(note, PeerNoticeView::Conflict { claimed: true, .. })) { peer.reserved += 1; }
        file.notes.push((raw.clone(), view));
    }
    found
}

/// Los archivos juntos por carpeta; los que están solos van sueltos, al final.
pub fn file_groups(peer: &PeerFiles) -> Vec<(String, Vec<&FileNotice>)> {
    let mut groups: Vec<(String, Vec<&FileNotice>)> = Vec::new();
    for file in &peer.files {
        let folder = &file.path[..file.path.rfind(['/', '\\']).map_or(0, |at| at + 1)];
        match groups.iter_mut().find(|(name, _)| !folder.is_empty() && name == folder) { Some((_, files)) => files.push(file), None => groups.push((folder.into(), vec![file])) }
    }
    let (mut rows, singles): (Vec<_>, Vec<_>) = groups.into_iter().partition(|(_, files)| files.len() > 1);
    rows.sort_by_key(|(_, files)| std::cmp::Reverse(files.len()));
    rows.extend(singles.into_iter().map(|(_, files)| (String::new(), files)));
    rows
}

fn connection_names(text: &str) -> Option<Vec<String>> {
    if let Some(list) = text.strip_prefix("No se pudieron conectar algunos servidores MCP: ").and_then(|rest| rest.strip_suffix('.')) {
        return Some(list.split(", ").map(|name| match name {
            "trex_apps" => "Aplicaciones", "trex_a11y" => "Accesibilidad", "trex_images" => "Imágenes con Codex",
            "trex_chrome" => "Navegador", "trex_coordination" => "Coordinación", "trex_desktop" => "Escritorio", other => other,
        }.into()).collect());
    }
    let starts = |options: &[&str]| options.iter().any(|option| text.starts_with(option));
    let name = if starts(&["El control por accesibilidad (experimental) no se activó", "El control por accesibilidad (experimental) no pudo conectarse"]) { "Accesibilidad" }
        else if text.starts_with("Las aplicaciones (") && text.contains(") no se activaron en este chat") { "Aplicaciones" }
        else if starts(&["La coordinación con las otras sesiones del proyecto no está disponible", "No se pudo conectar la coordinación con las otras sesiones"]) { "Coordinación" }
        else { return None };
    Some(vec![name.into()])
}

/// Qué se ve en el sitio de cada aviso. `None`: ya lo cuenta uno anterior. Los que no salen no son avisos.
pub fn notice_layout(items: &[ChatItem], labels: &HashMap<String, ChatAttribution>, target: Option<&str>) -> HashMap<usize, Option<NoticeRow>> {
    let mut slots: HashMap<usize, Option<NoticeRow>> = HashMap::new();
    let mut live: HashSet<String> = HashSet::new();
    let mut previous: Option<usize> = None;
    let mut author: Option<&ChatAttribution> = None;
    for (index, item) in items.iter().enumerate() {
        let current = labels.get(item.id());
        let who = |author: Option<&ChatAttribution>| author.map(|author| (author.member_id.clone(), author.label.clone()));
        if who(current) != who(author) || Some(item.id()) == target { previous = None; live.clear(); }
        author = current;
        let earlier = |slots: &HashMap<usize, Option<NoticeRow>>, previous: Option<usize>| previous.and_then(|at| slots.get(&at)).cloned().flatten();
        let (wake, single, at) = match item {
            ChatItem::User(user) => match peer_turn_notes(&user.text) {
                Some(notes) => (Some(notes), None, user.at),
                None => { live.clear(); previous = None; continue; }
            },
            ChatItem::Notice(notice) => (None, (notice.tone != Tone::Error).then(|| peer_notice(&notice.text)).flatten(), None),
            other => {
                // Lo que hace una herramienta puede ir entre dos avisos de la misma edición.
                let quiet = matches!(other, ChatItem::Thinking(_)) || other.as_tool().is_some_and(|tool| tool.status != ToolStatus::Error);
                if !quiet || !matches!(earlier(&slots, previous), Some(NoticeRow::Peer { .. })) { previous = None; }
                continue;
            }
        };
        if wake.is_some() || single.is_some() {
            let waking = wake.is_some();
            let raws = wake.unwrap_or_else(|| if let ChatItem::Notice(notice) = item { vec![notice.text.clone()] } else { Vec::new() });
            let mut notes = Vec::new();
            for raw in raws {
                if matches!(peer_notice(&raw), Some(PeerNoticeView::Conflict { .. })) {
                    // La antigüedad cambia entre el aviso en directo y el turno que despierta al asistente.
                    let key = peer_note_parts(&raw).text;
                    if waking { if live.contains(&key) { continue; } } else { live.insert(key); }
                }
                notes.push(raw);
            }
            if waking { live.clear(); }
            let joins = !waking && matches!(single, Some(PeerNoticeView::Conflict { .. }));
            let into = previous.filter(|_| joins).and_then(|at| slots.get_mut(&at)).and_then(Option::as_mut);
            if let Some(NoticeRow::Peer { notes: before, .. }) = into { before.extend(notes); slots.insert(index, None); }
            else if notes.is_empty() { slots.insert(index, None); }
            else { slots.insert(index, Some(NoticeRow::Peer { notes, at })); previous = Some(index); }
            if waking || matches!(single, Some(PeerNoticeView::Message { .. })) { previous = None; }
        } else if let ChatItem::Notice(notice) = item {
            let names = if notice.tone == Tone::Warn { connection_names(&notice.text) } else { None };
            let same = previous.is_some_and(|at| matches!(&items[at], ChatItem::Notice(before) if before.tone == notice.tone && before.text == notice.text));
            let into = previous.and_then(|at| slots.get_mut(&at)).and_then(Option::as_mut);
            match (names, into) {
                (Some(found), Some(NoticeRow::Connections { names, originals })) => {
                    for name in found { if !names.contains(&name) { names.push(name); } }
                    if !originals.contains(&notice.text) { originals.push(notice.text.clone()); }
                    slots.insert(index, None);
                }
                (Some(names), _) => { slots.insert(index, Some(NoticeRow::Connections { names, originals: vec![notice.text.clone()] })); previous = Some(index); }
                (None, Some(NoticeRow::Standard { count })) if same => { *count += 1; slots.insert(index, None); }
                (None, _) => { slots.insert(index, Some(NoticeRow::Standard { count: 1 })); previous = Some(index); }
            }
        }
        if Some(item.id()) == target { previous = None; }
    }
    slots
}

/// La primera frase de un aviso, para verlo en una línea.
pub fn headline(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    let sentence = line.split_once(". ").map_or(line, |(first, _)| first);
    let summary = if sentence.chars().count() >= 14 { sentence } else { line };
    if summary.chars().count() <= 130 { return summary.into(); }
    let cut: String = summary.chars().take(125).collect();
    format!("{}…", cut.rfind(char::is_whitespace).map_or(cut.as_str(), |at| cut[..at].trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn conflict_by(path: &str, peer: &str) -> String { format!("Hace un momento · «{peer}» editó {path}, que tú también cambiaste hace poco. Vuelve a leerlo antes de seguir editándolo.") }
    fn conflict(path: &str) -> String { conflict_by(path, "Codex · Imágenes") }
    const MESSAGE: &str = "Hace 2 min · mensaje de «Claude Code · Ayuda»: He terminado.\n- Guía\n- Pruebas";
    fn item(value: Value) -> ChatItem { serde_json::from_value(value).unwrap() }
    fn notice(id: &str, text: &str, tone: &str) -> ChatItem { item(json!({ "kind": "notice", "id": id, "tone": tone, "text": text })) }
    fn tool(id: &str, status: &str) -> ChatItem { item(json!({ "kind": "tool", "id": id, "name": "Bash", "input": {}, "status": status })) }
    fn wake(notes: &[&str]) -> ChatItem {
        let notes: Vec<_> = notes.iter().map(|text| crate::coordination::PeerNote { id: String::new(), to: String::new(), from: String::new(), from_label: String::new(), kind: crate::coordination::NoteKind::Message, path: None, text: text.to_string(), at: 0, can_delegate: false }).collect();
        item(json!({ "kind": "user", "id": "w", "at": 123, "images": 0, "previews": [], "text": crate::coordination::notes_block(&notes) }))
    }
    fn layout(items: &[ChatItem]) -> HashMap<usize, Option<NoticeRow>> { notice_layout(items, &HashMap::new(), None) }
    fn notes(row: &Option<NoticeRow>) -> &[String] { if let Some(NoticeRow::Peer { notes, .. }) = row { notes } else { &[] } }

    #[test]
    fn fifteen_files_in_conflict_are_one_row() {
        let mut items: Vec<_> = (0..15).map(|at| notice(&at.to_string(), &conflict(&format!("src/{at}.ts")), "warn")).collect();
        items.insert(7, tool("git", "done"));
        let rows = layout(&items);
        assert_eq!((rows.len(), rows.values().flatten().count(), rows.contains_key(&7)), (15, 1, false));
        let peers = peer_sections(notes(&rows[&0])).peers;
        assert_eq!((peers[0].files.len(), file_groups(&peers[0])[0].1.len()), (15, 15));
    }

    #[test]
    fn a_file_keeps_every_notice_and_people_stay_apart() {
        let reserved = "Hace 1 min · Editaste src/a.ts, que «Codex · Imágenes» tiene reservado (Cola). Comprueba su versión.".to_string();
        let all = [conflict("src/a.ts"), reserved.clone(), reserved, conflict("lib/a.ts"), conflict_by("src/a.ts", "Claude"), MESSAGE.into(), "desconocido".into()];
        let found = peer_sections(&all);
        assert_eq!((found.peers.len(), found.peers[0].reserved, found.peers[0].files.len(), found.peers[0].files[0].notes.len()), (2, 1, 2, 3));
        assert_eq!((found.messages[0].2.as_str(), found.other[0].as_str()), ("He terminado.\n- Guía\n- Pruebas", "desconocido"));
        let windows = peer_sections(&[conflict("C:\\app\\a.ts"), conflict("C:\\app\\b.ts")]);
        assert_eq!(file_groups(&windows.peers[0])[0].0, "C:\\app\\");
    }

    #[test]
    fn a_turn_that_wakes_the_agent_does_not_repeat_the_live_warning() {
        let (first, other) = (conflict("lib/a.ts"), conflict("lib/b.ts"));
        let same = first.replace("Hace un momento", "Hace 2 min");
        let turn = wake(&[&same, MESSAGE, &other]);
        let rows = layout(&[notice("a", &first, "warn"), item(json!({ "kind": "turn", "id": "t", "durationMs": 1 })), turn.clone()]);
        assert_eq!(rows[&2], Some(NoticeRow::Peer { notes: vec![MESSAGE.into(), other.clone()], at: Some(123) }));
        assert_eq!(notes(&layout(std::slice::from_ref(&turn))[&0]).len(), 3);
        let said = item(json!({ "kind": "user", "id": "u", "text": "Hola", "images": 0, "previews": [] }));
        assert_eq!(notes(&layout(&[notice("a", &first, "warn"), said, turn])[&2]).len(), 3);
    }

    #[test]
    fn what_is_looked_for_and_real_failures_stay_apart() {
        let items = ["one", "two", "three"].map(|path| notice(path, &conflict(path), "warn"));
        assert_eq!(notice_layout(&items, &HashMap::new(), Some("two")).values().flatten().count(), 3);
        let error = notice("x", &conflict("one"), "error");
        assert_eq!(layout(&[error.clone(), error])[&0], Some(NoticeRow::Standard { count: 2 }));
        let split = layout(&[items[0].clone(), tool("t", "error"), items[1].clone()]);
        assert_eq!((notes(&split[&0]).len(), notes(&split[&2]).len()), (1, 1));
    }

    #[test]
    fn failed_connections_share_a_summary_with_their_details() {
        let first = "No se pudieron conectar algunos servidores MCP: trex_apps, trex_images.";
        let second = "El control por accesibilidad (experimental) no se activó en este chat: no disponible";
        let rows = layout(&[notice("a", first, "warn"), notice("b", second, "warn"), notice("c", first, "error")]);
        assert_eq!(rows[&0], Some(NoticeRow::Connections { names: ["Aplicaciones", "Imágenes con Codex", "Accesibilidad"].map(Into::into).into(), originals: vec![first.into(), second.into()] }));
        assert_eq!((&rows[&1], &rows[&2]), (&None, &Some(NoticeRow::Standard { count: 1 })));
    }

    #[test]
    fn a_long_notice_reads_in_one_line() {
        assert_eq!(headline("La sesión no se pudo guardar. Comprueba el disco."), "La sesión no se pudo guardar");
        assert_eq!(headline("Aviso. Con su detalle"), "Aviso. Con su detalle");
        assert!(headline(&"palabra ".repeat(40)).ends_with("palabra…"));
    }
}
