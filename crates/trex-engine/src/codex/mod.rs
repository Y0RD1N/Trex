//! Codex como chat: `codex app-server`. De `src/codexChat.ts` y `src/hooks/useCodexChat.ts`.
//!
//! `protocol` son las líneas que se le mandan y la lectura de lo que ofrece; `reducer` e `items` aplican lo que
//! cuenta al estado del chat. [`CodexSession`] lo mueve todo, repartida por lo que hace: arrancar y abrir el hilo
//! (`startup`), comprobar sus permisos y herramientas (`gateways`), mandar (`delivery`) y escuchar (`lines`).
mod delivery;
mod gateways;
mod items;
mod lines;
pub mod protocol;
mod reducer;
mod session;
mod startup;

pub use protocol::codex_chat_supported;
pub use reducer::CodexAction;
pub use session::CodexSession;

#[cfg(test)]
mod tests;
