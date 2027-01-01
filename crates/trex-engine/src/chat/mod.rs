//! El estado de una conversación y lo que se deduce de él, igual para todos los asistentes.
//!
//! Cada asistente traduce su protocolo a estos elementos (mensajes, herramientas, permisos y avisos)
//! y quien los pinta solo conoce este modelo. Las herramientas usan los nombres de Claude Code (Bash,
//! Edit, Read…) para que todas las conversaciones se vean igual.
pub mod commands;
pub mod content;
pub mod describe;
pub mod format;
pub mod messages;
pub mod models;
pub mod notices;
pub mod permissions;
pub mod plan_diagram;
pub mod plan_map;
pub mod plan_usage;
pub mod preview;
pub mod pulls;
pub mod questions;
pub mod references;
pub mod remote;
pub mod repository;
pub mod state;
pub mod strata;
pub mod subagents;
pub mod tasks;
pub mod terminals;
pub mod times;
pub mod token_usage;
pub mod work;

pub use content::*;
pub use state::*;
