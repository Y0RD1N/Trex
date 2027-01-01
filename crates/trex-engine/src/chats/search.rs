//! Lo que se apunta de cada chat para encontrarlo después, y las búsquedas. El índice y el historial los lleva [`crate::launch::Launcher`].
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{json, Value};

use super::{Chat, Chats};
use crate::chat::references::local_file_path;
use crate::chat::state::ChatItem;
use crate::handoff::sanitize_handoff_text;

/// Lo último de cada chat; lo de antes ya está apuntado.
const MOST_ITEMS: usize = 300;
const MOST_FILES: usize = 30;

/// Los archivos que se enlazan en una respuesta, con su nombre y su ruta completa.
pub(crate) fn delivered(text: &str, cwd: &str) -> Vec<Value> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!?\[([^\]\n]+)\]\((?:<([^>\n]+)>|([^\s)]+))\)").expect("un enlace"));
    static FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.[a-z0-9]{1,12}$").expect("una extensión"));
    let mut files: Vec<(String, String)> = Vec::new();
    for link in LINK.captures_iter(text) {
        let Some(path) = link.get(2).or(link.get(3)).and_then(|href| local_file_path(href.as_str(), cwd)).filter(|path| FILE.is_match(path)) else { continue };
        let label = link[1].to_string();
        match files.iter_mut().find(|(known, _)| *known == path) { Some((_, name)) => *name = label, None => files.push((path, label)) }
        if files.len() >= MOST_FILES { break; }
    }
    files.into_iter().map(|(path, label)| json!({ "path": path, "label": label, "capture": false })).collect()
}

/// Lo que se puede buscar de una conversación: lo que escribió la persona, las respuestas acabadas y las capturas.
fn searchable(items: &[ChatItem], cwd: &str) -> Vec<Value> {
    let mut found: Vec<Value> = items.iter().rev().filter_map(|item| match item {
        ChatItem::User(user) => Some(json!({ "id": user.id, "role": "user", "text": sanitize_handoff_text(&user.text), "files": [] })),
        ChatItem::Text(text) if text.done => Some(json!({ "id": text.id, "role": "text", "text": sanitize_handoff_text(&text.text), "files": delivered(&text.text, cwd) })),
        ChatItem::Tool(tool) => {
            let shots: Vec<Value> = tool.artifacts.iter().flatten().filter(|artifact| artifact["kind"] == "capture").map(|artifact| json!({ "path": artifact["id"], "label": "Captura de la sesión", "capture": true })).collect();
            (!shots.is_empty()).then(|| json!({ "id": tool.id, "role": "tool", "text": "", "files": shots }))
        }
        _ => None,
    }).take(MOST_ITEMS).collect();
    found.reverse();
    found
}

impl Chat {
    /// Apunta lo hablado para poder buscarlo. Un grupo no se apunta: cada conversación es de uno de sus agentes.
    pub(super) fn index(&self, chats: &Arc<Chats>) {
        let tab = self.tab();
        let (Some(project), Some(conversation), Some(profile)) = (chats.project(&tab.project_id), tab.conversation_id.as_ref(), tab.launch.profile_id.as_ref()) else { return };
        let items = self.session().read(|state| searchable(&state.items, self.cwd()));
        if items.is_empty() { return; }
        let chat = json!({ "items": items, "location": { "projectId": project.id, "projectName": project.name, "profileId": profile, "conversationId": conversation, "sessionId": tab.id, "cwd": self.cwd(), "title": tab.title } });
        let launcher = chats.launcher().clone();
        tokio::spawn(async move { launcher.index_chat(chat).await; });
    }
}

impl Chats {
    /// Los mensajes de cualquier proyecto que contienen un texto.
    pub async fn find_text(&self, query: &str) -> Result<Vec<Value>, String> {
        let query = query.trim();
        if query.chars().count() < 2 { return Ok(Vec::new()); }
        self.launcher.find_text(query, &self.profiles(), &self.settings(), &self.projects()).await
    }

    /// Los archivos que se han entregado en los chats de un proyecto.
    pub async fn find_files(&self, project: &str) -> Result<Vec<Value>, String> { self.launcher.find_files(project).await }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::state::{TextItem, UserItem};

    #[test]
    fn only_what_was_said_and_finished_is_kept_with_the_files_it_delivers() {
        let text = |id: &str, text: &str, done: bool| ChatItem::Text(TextItem { id: id.into(), message_id: id.into(), text: text.into(), done });
        let user: UserItem = serde_json::from_value(json!({ "id": "u", "text": "¿Y el informe?", "images": 0, "previews": [] })).unwrap();
        let items = [ChatItem::User(user), text("a", "Aquí: [Informe](<C:/mis cosas/informe final.pdf>), [web](https://trex.example/a.html), [notas](docs/notas.md) y [Informe 2](<C:/mis cosas/informe final.pdf>)", true), text("b", "a medi", false)];
        let found = searchable(&items, "C:/proyecto");
        assert_eq!(found.iter().map(|item| (item["id"].as_str().unwrap(), item["role"].as_str().unwrap())).collect::<Vec<_>>(), [("u", "user"), ("a", "text")]);
        let files: Vec<_> = found[1]["files"].as_array().unwrap().iter().map(|file| (file["path"].as_str().unwrap(), file["label"].as_str().unwrap())).collect();
        assert_eq!(files, [("C:/mis cosas/informe final.pdf", "Informe 2"), ("C:/proyecto/docs/notas.md", "notas")]);
    }
}
