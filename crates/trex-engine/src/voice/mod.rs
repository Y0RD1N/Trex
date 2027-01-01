//! Lo que hace la voz con los proyectos y los chats. De `src/voice*.ts` y `src/dictationDraft.ts`.
//!
//! Aquí no hay micrófono ni ventana: qué se le cuenta al modelo de una orden hablada, qué puede pedir, cómo se reparte
//! entre los agentes y qué se recuerda. Oír y hablar es de `trex-voice`. Lo que hay que hacer de verdad (abrir un chat,
//! escribirle, leerlo) se le pide a un [`Desk`], que lo lleva el servidor esté en este equipo o en otro.
pub mod brain;
pub mod context;
pub mod coordinator;
pub mod draft;
pub mod memory;
pub mod tools;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::future::Future;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chats::Sent;
use crate::handoff::sanitize_handoff_text;
use crate::session::Provider;
use crate::text::{one_line, shorten};
pub use context::{Detail, Focus, Snapshot};

/// Con qué nombre se le piden al servidor las cosas de [`context`].
pub const COMMAND: &str = "voice_chats";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project { pub id: String, pub name: String, #[serde(default)] pub path: String }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status { Needs, Working, Idle, Exited }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need { pub kind: String, pub label: String }

/// Un chat abierto, con la forma en que se publica para los móviles (`RemoteSession`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub title: String,
    pub project: Project,
    pub provider: Provider,
    pub agent: String,
    pub model: Option<String>,
    pub status: Status,
    pub need: Option<Need>,
    pub updated_at: u64,
    /// Sus agentes, si es un equipo.
    #[serde(default)]
    pub team: Option<context::TeamView>,
}

/// Un asistente con el que se puede abrir un chat, y en qué equipo, si no es este.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile { pub id: String, pub name: String, pub provider: Provider, pub place: Option<String> }

/// Los nombres cortos de los chats durante una conversación. «s2» sigue siendo el mismo chat aunque cambie el orden de la lista.
#[derive(Debug, Clone, Default)]
pub struct Refs(Vec<String>);

impl Refs {
    pub fn of(&mut self, id: &str) -> String {
        let at = self.0.iter().position(|known| known == id).unwrap_or_else(|| { self.0.push(id.into()); self.0.len() - 1 });
        format!("s{}", at + 1)
    }
    pub fn id(&self, name: &str) -> Option<&str> { self.0.get(name.trim().to_lowercase().strip_prefix('s')?.parse::<usize>().ok()?.checked_sub(1)?).map(String::as_str) }
}

/// Lo que hay ahora mismo y lo que mira la persona.
#[derive(Debug, Clone, Default)]
pub struct World {
    /// Milisegundos desde 1970.
    pub now: u64,
    pub projects: Vec<Project>,
    /// El equipo de los proyectos que no están en este, por su id.
    pub places: HashMap<String, String>,
    pub profiles: Vec<Profile>,
    pub sessions: Vec<Session>,
    pub project: Option<String>,
    pub session: Option<String>,
}

impl World {
    pub fn session(&self, id: &str) -> Option<&Session> { self.sessions.iter().find(|session| session.id == id) }
    /// El nombre del proyecto que se mira.
    pub fn in_sight(&self) -> Option<&str> { let id = self.project.as_ref()?; self.projects.iter().find(|project| project.id == *id).map(|project| &*project.name) }
    /// El chat que se mira, si sigue abierto.
    pub fn chat_in_sight(&self) -> Option<&str> { self.session.as_deref().filter(|id| self.session(id).is_some()) }
}

/// Quien hace lo que se pide de viva voz.
pub trait Desk {
    /// Se pregunta cada vez: entre dos frases pueden abrirse y cerrarse chats.
    fn world(&self) -> impl Future<Output = Result<World, String>>;
    fn select(&self, project: &str);
    /// Abre un chat y contesta su id. Sin perfil, con el asistente predeterminado.
    fn open(&self, project: &str, profile: Option<&str>) -> impl Future<Output = Result<String, String>>;
    /// Espera a que el chat recién abierto pueda recibir mensajes.
    fn ready(&self, chat: &str) -> impl Future<Output = bool>;
    fn send(&self, chat: &str, text: &str) -> impl Future<Output = Result<Sent, String>>;
    fn interrupt(&self, chat: &str) -> impl Future<Output = Result<(), String>>;
    fn commits(&self, project: &Project, hours: u32) -> impl Future<Output = Vec<String>>;
    /// Qué pasa en unos chats. Faltan los que nadie ha abierto todavía.
    fn details(&self, chats: &[String]) -> impl Future<Output = HashMap<String, Detail>>;
    /// Cómo van unos chats, para seguir un encargo. Faltan los que ya no están.
    fn snapshots(&self, chats: &[String]) -> impl Future<Output = HashMap<String, Snapshot>>;
    fn page(&self, chat: &str, view: context::View, cursor: usize) -> impl Future<Output = Value>;
    fn search(&self, project: &Project, query: &str) -> impl Future<Output = Result<Vec<context::Match>, String>>;
}

/// Sin tildes ni mayúsculas.
fn fold(value: &str) -> String {
    value.to_lowercase().chars().filter_map(|letter| match letter {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => Some('a'),
        'é' | 'è' | 'ë' | 'ê' => Some('e'),
        'í' | 'ì' | 'ï' | 'î' => Some('i'),
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => Some('o'),
        'ú' | 'ù' | 'ü' | 'û' => Some('u'),
        'ñ' => Some('n'),
        'ç' => Some('c'),
        '\u{300}'..='\u{36f}' => None,
        letter => Some(letter),
    }).collect()
}

/// Solo letras y cifras, para comparar nombres dichos en voz alta.
fn plain(value: &str) -> String {
    fold(value).split(|letter: char| !letter.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Una línea corta sin secretos.
fn excerpt(value: &str, limit: usize) -> String { shorten(&one_line(&sanitize_handoff_text(value)), limit) }
