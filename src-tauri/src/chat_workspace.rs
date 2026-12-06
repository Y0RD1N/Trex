//! Índice local acotado de mensajes visibles y archivos entregados en los chats.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::{Path, PathBuf}, sync::Mutex};
use tauri::{AppHandle, Manager};

static WRITE_INDEX: Mutex<()> = Mutex::new(());
const MAX_CHATS: usize = 500;
const MAX_ITEMS: usize = 300;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatLocation {
    project_id: String,
    project_name: String,
    profile_id: String,
    conversation_id: String,
    session_id: String,
    cwd: String,
    title: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    path: String,
    label: String,
    capture: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexItem {
    id: String,
    text: String,
    role: String,
    files: Vec<Delivery>,
}

#[derive(Serialize, Deserialize)]
pub struct IndexChat {
    location: ChatLocation,
    items: Vec<IndexItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    location: ChatLocation,
    item_id: String,
    role: String,
    snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<Delivery>,
}

fn index_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map(|path| path.join("chat-index")).map_err(|err| err.to_string())
}

fn load(path: &Path) -> Option<IndexChat> {
    if fs::metadata(path).ok()?.len() > 12 * 1024 * 1024 { return None; }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

#[tauri::command]
pub async fn chat_workspace_index(app: AppHandle, mut chat: IndexChat) -> Result<(), String> {
    let directory = index_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        if chat.items.is_empty() || chat.location.conversation_id.is_empty() { return Ok(()); }
        let _guard = WRITE_INDEX.lock().map_err(|err| err.to_string())?;
        fs::create_dir_all(&directory).map_err(|err| err.to_string())?;
        let key = format!("{}\0{}\0{}", chat.location.project_id, chat.location.profile_id, chat.location.conversation_id);
        let hash = Sha256::digest(key.as_bytes());
        let target = directory.join(format!("{hash:x}.json"));
        for item in &mut chat.items {
            if item.text.len() > 8192 {
                let end = (0..=8192).rev().find(|end| item.text.is_char_boundary(*end)).unwrap_or(0);
                item.text.truncate(end);
            }
            item.files.truncate(30);
        }
        if chat.items.len() > MAX_ITEMS { chat.items.drain(..chat.items.len() - MAX_ITEMS); }
        if let Some(mut previous) = load(&target) {
            // El historial se carga por páginas. Conserva las entradas anteriores ausentes.
            let ids: std::collections::HashSet<_> = chat.items.iter().map(|item| item.id.as_str()).collect();
            previous.items.retain(|item| !ids.contains(item.id.as_str()));
            previous.items.append(&mut chat.items);
            if previous.items.len() > MAX_ITEMS { previous.items.drain(..previous.items.len() - MAX_ITEMS); }
            chat.items = previous.items;
        }
        let bytes = serde_json::to_vec(&chat).map_err(|err| err.to_string())?;
        crate::config::write_atomic(&target, &bytes).map_err(|err| err.to_string())
    }).await.map_err(|err| err.to_string())?
}

fn local_records(directory: &Path) -> impl Iterator<Item = IndexChat> {
    let mut files: Vec<_> = fs::read_dir(directory).into_iter().flatten().flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry.path().extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort_by_cached_key(|entry| std::cmp::Reverse(entry.metadata().ok().and_then(|info| info.modified().ok())));
    files.into_iter().take(MAX_CHATS).filter_map(|entry| load(&entry.path()))
}

pub(crate) fn snippet(text: &str, needle: &str) -> Option<String> {
    // Usa índices de caracteres del original incluso cuando la minúscula ocupa más bytes.
    let mut lowered = String::new();
    let mut offsets = Vec::new();
    for (offset, ch) in text.char_indices() {
        for lower in ch.to_lowercase() {
            offsets.extend(std::iter::repeat_n(offset, lower.len_utf8()));
            lowered.push(lower);
        }
    }
    let start = *offsets.get(lowered.find(needle)?)?;
    let prefix = text[..start].char_indices().rev().nth(48).map_or(0, |(offset, _)| offset);
    let result: String = text[prefix..].chars().take(220).collect();
    Some(format!("{}{}", if prefix > 0 { "…" } else { "" }, result))
}

#[tauri::command]
pub async fn chat_workspace_search(app: AppHandle, query: String) -> Result<Vec<Match>, String> {
    let dir = index_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let query = query.trim().to_lowercase();
        if query.chars().count() < 2 || query.len() > 400 { return Vec::new(); }
        let mut results = Vec::new();
        for chat in local_records(&dir) {
            for item in chat.items.into_iter().rev() {
                if let Some(excerpt) = snippet(&item.text, &query) {
                    results.push(Match { location: chat.location.clone(), item_id: item.id, role: item.role, snippet: excerpt, file: None });
                    if results.len() >= 80 { return results; }
                }
            }
        }
        results
    }).await.map_err(|err| err.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchProfile {
    id: String,
    provider: String,
    config_dir: String,
}
#[derive(Deserialize)]
pub struct SearchProject {
    id: String,
    name: String,
    path: String,
}

#[tauri::command]
pub async fn chat_workspace_history(query: String, profiles: Vec<SearchProfile>, projects: Vec<SearchProject>) -> Result<Vec<Match>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let query = query.trim().to_lowercase();
        if query.chars().count() < 2 || query.len() > 400 { return Vec::new(); }
        let roots: Vec<_> = projects.iter().map(|project| project.path.clone()).collect();
        let mut matches = Vec::new();
        for profile in profiles.into_iter().take(16) {
            let results = crate::conversations::search_messages(&profile.provider, &profile.config_dir, &roots, &query);
            for (conversation, item_id, role, snippet) in results {
                let Some(project) = projects.iter().find(|project| crate::conversations::same_path(&project.path, &conversation.cwd)) else { continue };
                matches.push(Match { location: ChatLocation { project_id: project.id.clone(), project_name: project.name.clone(),
                    profile_id: profile.id.clone(), conversation_id: conversation.id, session_id: String::new(),
                    cwd: project.path.clone(), title: conversation.title }, item_id, role, snippet, file: None });
                if matches.len() >= 80 { return matches; }
            }
        }
        matches
    }).await.map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn chat_workspace_files(app: AppHandle, project_id: String) -> Result<Vec<Match>, String> {
    let dir = index_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut results = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for chat in local_records(&dir).filter(|chat| chat.location.project_id == project_id) {
            for item in chat.items.into_iter().rev() {
                for file in item.files {
                    if !seen.insert(file.path.clone()) { continue; }
                    results.push(Match { location: chat.location.clone(), item_id: item.id.clone(),
                        role: item.role.clone(), snippet: file.label.clone(), file: Some(file) });
                    if results.len() == 160 { return results; }
                }
            }
        }
        results
    }).await.map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_keep_original_unicode_and_show_surrounding_words() {
        let text = format!("{} Diseño de la VENTANA", "🦖".repeat(200));
        let result = snippet(&text, "ventana").unwrap();
        assert!(result.starts_with('…') && result.ends_with("Diseño de la VENTANA"));
        assert_eq!(snippet("İNicio", "nicio"), Some("İNicio".into()));
    }
}
