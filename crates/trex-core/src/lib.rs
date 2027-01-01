//! El núcleo de Trex: todo lo que hace la app y no necesita una ventana.
//!
//! Lo alojan el escritorio (`src-tauri`) y el servidor (`trex-server`). Cada uno pone su
//! [`Host`]: dónde están las carpetas y a quién se avisa de las novedades. Las funciones que se
//! piden desde fuera llevan `#[command]` y están en la tabla de [`commands`], así que la ventana,
//! el servidor y las pruebas las llaman igual: por su nombre y con argumentos en JSON.
// El atributo `#[command]` escribe rutas `::trex_core::…`, también dentro de este crate.
extern crate self as trex_core;

pub mod commands;
mod core;
pub mod runtime;

// Lo que quien aloja el núcleo usa directamente, además de los comandos.
pub mod agent;
pub mod antigravity;
pub mod attachments;
pub mod browser_bridge;
pub mod config;
pub mod git;
pub mod pty;
pub mod remote;
pub mod shared_files;
pub mod trex_cli;

mod accounts;
mod agent_team;
mod agent_terminal;
mod app_info;
mod browser_bridge_stdio;
mod chat_workspace;
mod cli_updates;
mod codex_models;
mod conversations;
mod coordination;
mod executable;
mod files;
mod general;
mod git_history;
mod git_panel;
mod github_panel;
mod handoff;
mod images;
mod integrations;
mod lab;
mod memory;
mod message_queue;
mod output_batch;
mod output_flow;
mod process_lifetime;
mod project_folders;
mod project_icon;
mod project_requests;
mod push;
mod queue_mcp;
mod terminal_env;
mod voice_brain;
mod worktrees;

pub use crate::core::{Asset, Core, Host};
pub use trex_macros::command;

/// El mismo ejecutable hace también de servidor MCP: los asistentes lo lanzan con una opción propia
/// para hablar con el Trex que ya está abierto. Va lo primero en `main`; si devuelve `true`, ya atendió
/// la petición y el programa debe salir.
pub fn run_stdio_if_requested() -> bool {
    let _ = executable::path();
    images::run_if_requested() || agent_team::run_if_requested() || queue_mcp::run_if_requested() || browser_bridge_stdio::run_if_requested()
}
