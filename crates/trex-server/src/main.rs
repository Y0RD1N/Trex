//! El servidor de Trex: el motor de los chats en segundo plano, sin ventana.
mod args;
mod cli;
mod control;
mod demo;
mod paths;
mod service;

// El servidor de verdad. Sin la característica `motor` quedan las órdenes, la interfaz y `demo`.
#[cfg(feature = "motor")]
mod assistants;
#[cfg(feature = "motor")]
mod daemon;
#[cfg(feature = "motor")]
mod history;
#[cfg(feature = "motor")]
mod host;
#[cfg(feature = "motor")]
mod log;
#[cfg(feature = "motor")]
mod relay;
#[cfg(feature = "motor")]
mod system;
#[cfg(feature = "motor")]
mod terminals;
#[cfg(feature = "motor")]
mod web;
#[cfg(feature = "motor")]
mod window;

fn main() -> std::process::ExitCode {
    // Los asistentes lanzan este mismo programa como servidor MCP. Va antes de mirar los argumentos y
    // el usuario: no es una persona quien lo llama.
    #[cfg(feature = "motor")]
    if trex_core::run_stdio_if_requested() { return std::process::ExitCode::SUCCESS; }
    cli::main()
}
