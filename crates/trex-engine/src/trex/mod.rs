//! Trex CLI como chat: `trex-agent app-server`. De `src/trexChat.ts` y `src/hooks/useTrexChat.ts`.
//!
//! La API del modelo, las credenciales y las herramientas son cosa del CLI: aquí solo se habla su protocolo.
//! `protocol` son las líneas que se le mandan y la lectura de lo que ofrece; `reducer` aplica lo que cuenta al
//! estado del chat. [`TrexSession`] lo mueve todo, repartida por lo que hace: arrancar y abrir la conversación
//! (`startup`), mandar (`delivery`) y escuchar (`lines`).
mod delivery;
mod lines;
pub mod protocol;
mod reducer;
mod session;
mod startup;

pub use reducer::TrexAction;
pub use session::TrexSession;

#[cfg(test)]
mod tests;

