//! El puente con los móviles. De `src/remoteBridge.ts` y del manejador de peticiones de `src/App.tsx`.
//!
//! `remote.rs` (en `trex-core`) escucha en la red, autentica y valida; aquí se le da qué enseñar y se
//! hace lo que piden. Sin ningún móvil conectado no se calcula nada: avisa con `remote://active` y,
//! solo entonces, se publican la lista y el detalle de los chats que alguien mira (`remote://watch`).
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::Notify;

use super::{Chats, NewChat};
use crate::chat::models::{effort_level, model_description, model_name};
use crate::chat::permissions::{agent_permission_options, default_agent_permission, valid_agent_permission};
use crate::chat::remote::{parse_remote_command, parse_remote_request, RemoteRequestAction};
use crate::chat::{normalize_model_choice, ModelInfo};
use crate::config::Conversation;
use crate::launch::profiles::{can_resume, launch_for_profile, valid_conversation};

/// Los cambios se agrupan antes de mandarlos.
const PUBLISH: Duration = Duration::from_millis(250);
/// Lo que se espera a que un chat recién abierto acepte su primer mensaje.
const FIRST_MESSAGE: Duration = Duration::from_secs(20);
/// Conversaciones guardadas que se ofrecen al móvil.
const MAX_CONVERSATIONS: usize = 60;

#[derive(Default)]
pub struct Phone {
    inner: Mutex<Inner>,
    kick: Notify,
}

#[derive(Default)]
struct Inner {
    /// Hay algún móvil conectado.
    active: bool,
    watching: HashSet<String>,
    list: bool,
    details: HashSet<String>,
    /// Proyectos y perfiles con los que se abre un chat, y lo último que se mandó de ellos.
    catalog: Option<Value>,
    published: Option<Value>,
}

impl Phone {
    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    /// Algo visible cambió en un chat.
    pub(super) fn changed(&self, chat: &str) {
        let mut inner = self.lock();
        if !inner.active { return; }
        inner.list = true;
        if inner.watching.contains(chat) { inner.details.insert(chat.into()); }
        self.kick.notify_one();
    }

    pub(super) fn list_changed(&self) {
        let mut inner = self.lock();
        if !inner.active { return; }
        inner.list = true;
        self.kick.notify_one();
    }

    fn set_catalog(&self, catalog: Value) {
        let mut inner = self.lock();
        if inner.catalog.as_ref() == Some(&catalog) { return; }
        inner.catalog = Some(catalog);
        if inner.active { self.kick.notify_one(); }
    }

    fn set_active(&self, active: bool) {
        let mut inner = self.lock();
        if active == inner.active { return; }
        inner.active = active;
        if !active {
            // El servidor olvida el catálogo al reiniciarse: al volver un móvil se manda otra vez.
            inner.published = None;
            return;
        }
        inner.list = true;
        inner.details = inner.watching.clone();
        self.kick.notify_one();
    }

    /// Los chats que mira algún móvil. Devuelve los que antes no miraba nadie.
    fn set_watching(&self, ids: Vec<String>) -> Vec<String> {
        let mut inner = self.lock();
        let next: HashSet<String> = ids.into_iter().collect();
        let fresh: Vec<String> = next.difference(&inner.watching).cloned().collect();
        inner.details.extend(fresh.iter().cloned());
        inner.watching = next;
        if inner.active { self.kick.notify_one(); }
        fresh
    }
}

impl Chats {
    pub(super) fn phone_event(self: &Arc<Self>, name: &str, payload: Value) {
        match name {
            "remote://active" => self.phone.set_active(payload["active"].as_bool().unwrap_or(false)),
            "remote://watch" => {
                let ids = payload["ids"].as_array().map(|ids| ids.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
                // Mirarlo es abrirlo: carga su historial, y el asistente queda listo para responder.
                for id in self.phone.set_watching(ids) { if let Some(chat) = self.get(&id) { chat.session().clone().show(); } }
            }
            "remote://command" => { let chats = self.clone(); tokio::spawn(async move { chats.phone_command(payload).await }); }
            "remote://request" => { let chats = self.clone(); tokio::spawn(async move { chats.phone_request(payload).await }); }
            _ => {}
        }
    }

    pub(super) async fn publish_loop(self: Arc<Self>) {
        loop {
            self.phone.kick.notified().await;
            tokio::time::sleep(PUBLISH).await;
            self.publish().await;
            if self.lock().closed { return; }
        }
    }

    async fn publish(&self) {
        let (list, details, catalog) = {
            let mut inner = self.phone.lock();
            if !inner.active { inner.list = false; inner.details.clear(); return; }
            let catalog = if inner.catalog == inner.published { None } else { inner.catalog.clone() };
            if catalog.is_some() { inner.published.clone_from(&catalog); }
            let watched: Vec<String> = { let details = std::mem::take(&mut inner.details); details.into_iter().filter(|id| inner.watching.contains(id)).collect() };
            (std::mem::take(&mut inner.list), watched, catalog)
        };
        if list {
            let sessions: Vec<_> = self.all().iter().map(|chat| chat.summary()).collect();
            let _ = self.backend.call("remote_publish", json!({ "sessions": sessions })).await;
        }
        if let Some(catalog) = catalog {
            if self.backend.call("remote_publish_catalog", json!({ "catalog": catalog })).await.is_err() { self.phone.lock().published = None; }
        }
        for id in details {
            let Some(chat) = self.get(&id) else { continue };
            let _ = self.backend.call("remote_publish_detail", json!({ "id": id, "detail": chat.detail() })).await;
        }
    }

    /// Todos los proyectos, no solo los que tienen chats, y los perfiles con los que se abre uno.
    pub(super) fn phone_catalog(&self) {
        let preferred = self.default_profile_id();
        let modes = self.lock().config.ui.chat_modes.clone();
        let projects: Vec<Value> = self.projects().iter().enumerate()
            .map(|(order, project)| json!({ "id": project.id, "name": project.name, "path": project.path, "favorite": project.favorite, "order": order })).collect();
        let profiles: Vec<Value> = self.profiles().iter().map(|profile| {
            let mode = modes.get(profile.provider.name()).and_then(Value::as_str).or_else(|| default_agent_permission(profile.provider));
            let options: Vec<Value> = agent_permission_options(profile.provider).iter().filter(|option| !option.value.is_empty())
                .map(|option| json!({ "value": option.value, "label": option.label, "description": option.description })).collect();
            json!({ "id": profile.id, "name": profile.name, "provider": profile.provider, "isDefault": profile.id == preferred, "modes": options, "mode": mode })
        }).collect();
        self.phone.set_catalog(json!({ "projects": projects, "profiles": profiles }));
    }

    async fn phone_command(self: Arc<Self>, payload: Value) {
        let Some(command) = parse_remote_command(&payload) else { return };
        let result = match self.get(&command.session) {
            Some(chat) => chat.run(command.action).await,
            None => Err("Esa sesión ya no está abierta.".into()),
        };
        let _ = self.backend.call("remote_command_result", json!({ "command": command.command, "ok": result.is_ok(), "error": result.err() })).await;
    }

    async fn phone_request(self: Arc<Self>, payload: Value) {
        let Some(request) = parse_remote_request(&payload) else { return };
        let (ok, error, data) = match self.answer_request(request.action).await {
            Ok(data) => (true, None, data),
            Err(error) => (false, Some(error), Value::Null),
        };
        let _ = self.backend.call("remote_command_result", json!({ "command": request.command, "ok": ok, "error": error, "data": data })).await;
    }

    /// Las conversaciones que un perfil guarda de un proyecto y se pueden retomar, de la más reciente a la más antigua.
    pub async fn past(&self, project: &str, profile: &str, most: usize) -> Result<Vec<Conversation>, String> {
        let project = self.project(project).ok_or("Ese proyecto ya no existe en el servidor.")?;
        let profile = self.profiles().into_iter().find(|known| known.id == profile).ok_or("Ese asistente ya no está configurado en el servidor.")?;
        let settings = self.settings();
        if !can_resume(&launch_for_profile(&settings, Some(&profile)), profile.provider) {
            return Err("Este perfil ya contiene opciones de recuperación o un modo especial. Elige un perfil sin esas opciones.".into());
        }
        let mut list = self.launcher.list_profile_conversations(&profile, &settings, &project.path).await?;
        list.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
        list.truncate(most);
        Ok(list)
    }

    async fn answer_request(self: &Arc<Self>, action: RemoteRequestAction) -> Result<Value, String> {
        let project = |id: &str| self.project(id).ok_or_else(|| "Ese proyecto ya no existe en el servidor.".to_string());
        let profile = |id: &str| self.profiles().into_iter().find(|profile| profile.id == id).ok_or_else(|| "Ese asistente ya no está configurado en el servidor.".to_string());
        match action {
            RemoteRequestAction::Open { project: project_id, profile: profile_id, model, effort, fast, mode, conversation, text } => {
                project(&project_id)?;
                // Se comprueba antes de abrir nada: un modo que el asistente no tiene no abre el chat.
                let provider = profile(&profile_id)?.provider;
                if mode.as_deref().is_some_and(|mode| !valid_agent_permission(provider, mode)) { return Err("Ese modo de permisos no existe para este asistente.".into()); }
                if conversation.as_ref().is_some_and(|conversation| !valid_conversation(provider, &conversation.id)) { return Err("Esa conversación no es válida.".into()); }
                let conversation = conversation.map(|conversation| (conversation.id, conversation.title));
                let chat = self.open(NewChat { project: project_id, profile: profile_id, conversation, model, effort, fast, mode })?;
                let text = text.trim();
                let warning = if text.is_empty() { None } else { first_message(&chat, text).await };
                Ok(match warning {
                    Some(warning) => json!({ "session": chat.id(), "warning": warning }),
                    None => json!({ "session": chat.id() }),
                })
            }
            RemoteRequestAction::Close { session } => self.close(&session).await.map(|()| Value::Null),
            RemoteRequestAction::Favorite { project: id, favorite } => self.set_favorite(&id, favorite).map(|()| Value::Null),
            RemoteRequestAction::Conversations { project, profile } => {
                let list: Vec<Value> = self.past(&project, &profile, MAX_CONVERSATIONS).await?.iter().map(|item| json!({ "id": item.id, "title": item.title, "updatedAt": item.updated_at })).collect();
                Ok(json!({ "conversations": list }))
            }
            RemoteRequestAction::Models { project: project_id, profile: profile_id } => {
                let (project, profile, settings) = (project(&project_id)?, profile(&profile_id)?, self.settings());
                let models: Vec<ModelInfo> = self.launcher.load_profile_models(&profile, &settings, &project.path).await?
                    .into_iter().filter(|model| normalize_model_choice(Some(&model.value)).is_some()).collect();
                let list: Vec<Value> = models.iter().map(|model| phone_model(model, &models)).collect();
                Ok(json!({ "models": list }))
            }
        }
    }
}

/// Lo mismo que ofrece el selector del chat: niveles reconocidos y la velocidad rápida si la hay.
fn phone_model(model: &ModelInfo, all: &[ModelInfo]) -> Value {
    let efforts: Vec<Value> = model.efforts.iter().filter_map(|value| effort_level(value))
        .map(|level| json!({ "value": level.value, "label": level.label, "hint": level.hint })).collect();
    json!({
        "value": model.value,
        "label": if model.value == "default" { "Recomendado por el asistente".to_string() } else { model_name(model) },
        "description": model_description(model, all),
        "featured": model.featured,
        "efforts": efforts,
        "defaultEffort": model.default_effort.as_deref().filter(|value| effort_level(value).is_some()),
        "fast": model.fast.as_ref().map(|fast| json!({ "hint": fast.hint })),
    })
}

/// Primer mensaje de un chat recién abierto: espera a que su cola esté lista. Devuelve un aviso si no
/// se pudo; el chat queda abierto igualmente.
async fn first_message(chat: &Arc<super::Chat>, text: &str) -> Option<String> {
    let queue = chat.session().queue();
    let mut changes = queue.changes();
    let ready = tokio::time::timeout(FIRST_MESSAGE, async { while !queue.ready() { if changes.changed().await.is_err() { return; } } }).await;
    let reason = if ready.is_err() || !queue.ready() { "la sesión tardó demasiado en arrancar".to_string() } else {
        match chat.send(text, Vec::new()).await {
            Ok(_) => return None,
            Err(error) => error,
        }
    };
    Some(format!("El chat se abrió, pero no se pudo enviar el primer mensaje ({reason}). Escríbelo desde el chat."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_published_until_a_phone_connects() {
        let phone = Phone::default();
        phone.changed("a");
        phone.list_changed();
        assert!(!phone.lock().list);
        phone.set_active(true);
        phone.lock().list = false;
        phone.changed("a");
        assert!(phone.lock().list);
        assert!(phone.lock().details.is_empty(), "nadie mira ese chat");
    }

    #[test]
    fn only_watched_chats_send_their_detail() {
        let phone = Phone::default();
        phone.set_active(true);
        assert_eq!(phone.set_watching(vec!["a".into()]), ["a"]);
        assert!(phone.set_watching(vec!["a".into()]).is_empty());
        phone.lock().details.clear();
        phone.changed("a");
        phone.changed("b");
        assert_eq!(phone.lock().details, HashSet::from(["a".to_string()]));
    }

    #[test]
    fn a_phone_that_returns_gets_the_catalog_again() {
        let phone = Phone::default();
        phone.set_catalog(json!({ "projects": [] }));
        phone.set_active(true);
        phone.lock().published = Some(json!({ "projects": [] }));
        phone.set_active(false);
        assert_eq!(phone.lock().published, None);
    }
}
