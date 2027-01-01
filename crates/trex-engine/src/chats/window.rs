//! El relevo entre la ventana de Trex y el servidor de su equipo.
//!
//! Los chats viven siempre aquí. Mientras hay una ventana abierta, ella los muestra (`mirror.rs`), decide lo que
//! decidía cuando los llevaba ella sola y atiende al móvil y al navegador. Si se cierra, o falla, el servidor
//! sigue con todo: los chats que trabajan terminan y los que no hacían nada sueltan su asistente hasta que
//! alguien les escriba.
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::tab::group;
use super::{is_general, normalize, short_id, Chat, Chats, Tab};
use crate::config::{Config, PersistedTab, Project};

/// Dónde se guarda [`Away`] entre dos arranques, junto a lo de la interfaz.
pub(super) const AWAY: &str = "away";

/// Lo que hicieron los móviles sin la ventana delante.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Away {
    /// Chats que se cerraron.
    pub closed: Vec<String>,
    /// Proyectos marcados o desmarcados como favoritos.
    pub favorites: BTreeMap<String, bool>,
    /// Proyectos que se añadieron.
    pub projects: Vec<Project>,
}

impl Chats {
    pub fn attended(&self) -> bool { *self.attended.borrow() }

    /// Este servidor trabaja para una ventana: desde ahora apunta lo que ella tendrá que saber al abrirse.
    pub fn expect_window(&self) { self.lock().away.get_or_insert_default(); }

    /// Usa los proyectos, los perfiles y los ajustes de la ventana. Los chats abiertos siguen siendo los de aquí.
    pub fn absorb(&self, config: Value) -> Result<(), String> {
        let mut config: Config = serde_json::from_value(config).map_err(|error| format!("La configuración de Trex no se entiende: {error}"))?;
        normalize(&mut config);
        config.ui.last_tabs.clear();
        config.ui.rest.shift_remove(AWAY);
        let settings = {
            let mut inner = self.lock();
            // Los que se añadieron sin ella todavía no los conoce: sus chats siguen teniendo proyecto.
            let mine = inner.config.projects.iter().filter(|project| is_general(&project.id)).chain(inner.away.iter().flat_map(|away| &away.projects));
            let mine: Vec<Project> = mine.filter(|project| !config.projects.iter().any(|known| known.id == project.id)).cloned().collect();
            config.projects.extend(mine);
            if inner.config == config { return Ok(()); }
            inner.config = config;
            inner.config.settings.clone()
        };
        for chat in self.all() { chat.apply_settings(&settings); }
        self.changed(None);
        self.phone_catalog();
        Ok(())
    }

    /// La ventana se pone a cargo.
    pub fn attend(&self, config: Value) -> Result<(), String> {
        self.absorb(config)?;
        self.attended.send_replace(true);
        let settings = self.settings();
        for chat in self.all() { chat.apply_settings(&settings); }
        Ok(())
    }

    /// Ya no hay ventana: el servidor vuelve a llevarlo todo.
    pub fn release(self: &Arc<Self>) {
        if !self.attended.send_replace(false) { return; }
        self.expect_window();
        for chat in self.all().into_iter().filter(|chat| chat.rests()) { self.put_to_sleep(&chat); }
        self.changed(None);
    }

    /// Cierra el asistente de un chat que no hace nada. El chat sigue en la lista y arranca otro al mirarlo.
    fn put_to_sleep(self: &Arc<Self>, chat: &Arc<Chat>) {
        let mut tab = chat.tab();
        (tab.exited, tab.exit_code) = (false, None);
        self.swap(chat, tab);
    }

    /// Lo que encuentra la ventana al volver: los chats de ahora, con lo que cambió en ellos, y lo que pasó sin ella.
    pub fn review(&self) -> (Vec<PersistedTab>, Away) {
        let tabs = self.all().iter().map(|chat| chat.tab().for_window()).collect();
        let away = self.lock().away.as_mut().map(std::mem::take).unwrap_or_default();
        self.changed(None);
        (tabs, away)
    }

    /// Abre un chat con lo que la ventana guarda de él, o vuelve al que ya está en marcha. `project` es el suyo,
    /// que puede ser más nuevo que la última configuración que llegó.
    pub fn open_tab(self: &Arc<Self>, saved: &PersistedTab, project: Option<Project>, fast: Option<bool>) -> Result<Arc<Chat>, String> {
        let open = saved.id.as_deref().and_then(|id| self.get(id));
        let which = |rest: &serde_json::Map<String, Value>| group(rest).and_then(|(_, saved)| saved["id"].as_str().map(String::from));
        if let Some(chat) = open.as_ref().filter(|chat| which(&chat.tab().rest) == which(&saved.rest)) {
            if !saved.subtitle.trim().is_empty() { chat.rename(&saved.subtitle); }
            return Ok(chat.clone());
        }
        if let Some(project) = project.filter(|project| self.project(&project.id).is_none()) { self.lock().config.projects.push(project); }
        let settings = self.settings();
        let now = self.backend().now();
        let mut tab = Tab::restored(saved, &settings, || format!("t-{now}-{}", short_id(&self.backend().uuid())), now)
            .ok_or("Este chat no se puede abrir en el servidor.")?;
        if saved.id.as_deref() != Some(&*tab.id) { return Err("El identificador del chat no es válido.".into()); }
        // La persona convirtió el chat en una sala o en un equipo: es otro, en la misma pestaña.
        if let Some(chat) = open {
            self.lock().open.retain(|entry| entry.chat().is_none_or(|other| !Arc::ptr_eq(other, &chat)));
            chat.close();
        }
        tab.fast = fast;
        let chat = self.start(tab).ok_or("El servidor todavía no puede abrir este chat.")?;
        self.changed(None);
        Ok(chat)
    }
}
