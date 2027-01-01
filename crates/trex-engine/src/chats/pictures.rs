//! Las imágenes de un chat que esperan el permiso de la persona.
//!
//! El trabajo lo lleva `images` (en `trex-core`) y la ventana enseña su propia tarjeta. Desde el móvil se ven y
//! se contestan como un permiso más del chat: así no se quedan esperando con Trex cerrado.
use std::sync::{Mutex, MutexGuard};

use serde_json::{json, Value};

use crate::chat::{ChatItem, ChatState, Decision, PermissionItem};

/// Con qué empieza el id de su tarjeta.
const CARD: &str = "image:";

#[derive(Default)]
pub(super) struct Pictures {
    waiting: Mutex<Vec<PermissionItem>>,
    /// Las lecturas van de una en una: la última que se guarda es la más nueva.
    pub reading: tokio::sync::Mutex<()>,
}

/// El trabajo del que habla una tarjeta, si es de una imagen.
pub(super) fn job(card: &str) -> Option<&str> { card.strip_prefix(CARD) }

impl Pictures {
    fn lock(&self) -> MutexGuard<'_, Vec<PermissionItem>> { self.waiting.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    /// Guarda las que esperan de `images_jobs`. `None` si siguen siendo las mismas; si no, si hay alguna nueva.
    /// `for_all`: permitir una vale para las siguientes de este chat.
    pub fn set(&self, jobs: &Value, for_all: bool) -> Option<bool> {
        let next: Vec<PermissionItem> = jobs.as_array().into_iter().flatten().filter(|job| job["status"] == "approval").filter_map(|job| card(job, for_all)).collect();
        let mut waiting = self.lock();
        if *waiting == next { return None; }
        let fresh = next.iter().any(|card| !waiting.iter().any(|known| known.id == card.id));
        *waiting = next;
        Some(fresh)
    }

    pub fn waits(&self, card: &str) -> bool { self.lock().iter().any(|waiting| waiting.id == card) }

    /// El hilo tal como lo ve el móvil: con esas tarjetas al final. Lo que ya pedía el asistente va antes.
    pub fn read<R>(&self, state: &ChatState, read: impl FnOnce(&ChatState) -> R) -> R {
        let waiting = self.lock().clone();
        if waiting.is_empty() { return read(state); }
        let mut state = state.clone();
        state.items.extend(waiting.into_iter().map(ChatItem::Permission));
        read(&state)
    }
}

fn card(job: &Value, for_all: bool) -> Option<PermissionItem> {
    let count = job["count"].as_u64().unwrap_or(1);
    let what = if count == 1 { "crear una imagen".into() } else { format!("crear {count} imágenes") };
    let reference = job["reference"].as_str().map(|path| format!("\nReferencia: {path}")).unwrap_or_default();
    let also = if for_all { " También autoriza las siguientes solicitudes de este chat." } else { "" };
    Some(PermissionItem {
        id: format!("{CARD}{}", job["id"].as_str()?),
        tool_name: format!("mcp__Codex__{what}"),
        tool_use_id: None,
        input: json!({}).as_object().cloned().unwrap_or_default(),
        description: format!("{}{reference}\nEnvía la solicitud a OpenAI y consume cuota o créditos de Codex.{also}", job["prompt"].as_str().unwrap_or_default()),
        suggestions: Vec::new(),
        state: Decision::Pending,
        patch: None,
        request: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_waits_for_the_person_is_a_card() {
        let pictures = Pictures::default();
        let job = |id: &str, status: &str| json!({ "id": id, "status": status, "prompt": "Un gato", "count": 2, "reference": null });
        assert_eq!(pictures.set(&json!([job("a", "running"), job("b", "completed")]), false), None);
        assert_eq!(pictures.set(&json!([job("a", "running"), job("b", "approval")]), false), Some(true));
        assert_eq!(pictures.set(&json!([job("a", "completed"), job("b", "approval")]), false), None, "lo demás no cambia nada");
        assert!(pictures.waits("image:b") && !pictures.waits("image:a"));
        pictures.read(&ChatState::new(None, None, None, None), |state| {
            let card = state.items[0].as_permission().unwrap();
            assert_eq!((job_of(card), card.tool_name.as_str()), (Some("b"), "mcp__Codex__crear 2 imágenes"));
            assert!(card.description.starts_with("Un gato\nEnvía"), "{}", card.description);
        });
        assert_eq!(pictures.set(&json!([job("b", "queued")]), false), Some(false));
        pictures.read(&ChatState::new(None, None, None, None), |state| assert!(state.items.is_empty()));
    }

    fn job_of(card: &PermissionItem) -> Option<&str> { job(&card.id) }
}
