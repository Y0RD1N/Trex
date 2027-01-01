//! El motor de los chats.
//!
//! Lanza los asistentes, habla su protocolo y lleva el estado de cada conversación: mensajes,
//! herramientas, permisos, cola y uso. No sabe nada de ventanas ni de dónde se ejecuta: pide lo que
//! necesita a un [`Backend`]. Es la versión en Rust de lo que hacía la ventana (`src/hooks` y los
//! módulos de `src/` que la acompañan), y su estado se escribe en JSON igual que allí, así que la
//! interfaz actual, el móvil y la nativa leen lo mismo.
#[cfg(feature = "antigravity")]
pub mod antigravity;
pub mod backend;
pub mod chat;
pub mod chats;
#[cfg(feature = "claude")]
pub mod claude;
#[cfg(feature = "codex")]
pub mod codex;
pub mod config;
pub mod coordination;
pub mod group;
pub mod handoff;
pub mod json;
pub mod launch;
pub mod process;
pub mod queue;
pub mod requests;
pub mod room;
pub mod session;
pub mod team;
pub mod text;
#[cfg(feature = "trex")]
pub mod trex;
pub mod voice;

pub use backend::{AgentEvent, Backend, Failure};
pub use session::{ChatSession, Provider, SessionEvent, SessionOptions};
