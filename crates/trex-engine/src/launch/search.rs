//! Buscar en lo hablado. Lo de los chats de Trex se apunta en un índice al acabar cada respuesta; lo anterior a Trex, o hecho fuera,
//! se busca en el historial que guardan Claude Code y Codex. De `src/chatWorkspace.ts`.
use std::collections::HashSet;

use serde_json::{json, Value};

use super::api::call;
use super::Launcher;
use crate::config::{LauncherProfile, Project, Settings};
use crate::Provider;

/// Lo más que se enseña de una búsqueda.
const MOST_FOUND: usize = 100;

/// La misma frase de la misma conversación, venga del índice o del historial. El perfil no cuenta: dos pueden usar la misma cuenta.
fn same(found: &Value) -> (String, String) {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    (text(&found["location"]["conversationId"]), text(&found["snippet"]))
}

impl Launcher {
    /// Guarda en el índice lo último de un chat. Si falla, la próxima respuesta lo vuelve a intentar: no merece un aviso.
    pub(crate) async fn index_chat(&self, chat: Value) { let _ = self.backend.call("chat_workspace_index", json!({ "chat": chat })).await; }

    /// Los mensajes que contienen un texto, primero los de los chats de Trex.
    pub(crate) async fn find_text(&self, query: &str, profiles: &[LauncherProfile], settings: &Settings, projects: &[Project]) -> Result<Vec<Value>, String> {
        let mut found: Vec<Value> = call(&*self.backend, "chat_workspace_search", json!({ "query": query })).await.map_err(|error| error.to_string())?;
        let (mut accounts, mut folders) = (Vec::new(), HashSet::new());
        for profile in profiles.iter().filter(|profile| matches!(profile.provider, Provider::Claude | Provider::Codex)) {
            let folder = self.profile_account_dir(profile, &settings.shell).await;
            // Perfiles con la misma cuenta comparten historial: se mira una vez.
            if folders.insert((profile.provider == Provider::Claude, folder.clone())) { accounts.push(json!({ "id": profile.id, "provider": profile.provider, "configDir": folder })); }
        }
        if !accounts.is_empty() {
            let projects: Vec<Value> = projects.iter().map(|project| json!({ "id": project.id, "name": project.name, "path": project.path })).collect();
            // Un historial que no se puede leer no quita lo que sí se encontró.
            let past: Vec<Value> = call(&*self.backend, "chat_workspace_history", json!({ "query": query, "profiles": accounts, "projects": projects })).await.unwrap_or_default();
            let known: HashSet<_> = found.iter().map(same).collect();
            found.extend(past.into_iter().filter(|one| !known.contains(&same(one))));
        }
        found.truncate(MOST_FOUND);
        Ok(found)
    }

    /// Los archivos que se han entregado en los chats de un proyecto, los últimos primero.
    pub(crate) async fn find_files(&self, project: &str) -> Result<Vec<Value>, String> { call(&*self.backend, "chat_workspace_files", json!({ "projectId": project })).await.map_err(|error| error.to_string()) }
}
