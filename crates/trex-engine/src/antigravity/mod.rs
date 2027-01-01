//! Los chats de Antigravity: su servidor ACP oficial, con JSON-RPC 2.0 por líneas. De `src/hooks/useAntigravityChat.ts`,
//! `src/antigravityConnection.ts`, `src/antigravityChat.ts`, `src/antigravityUsage.ts` y `src/acpProtocol.ts`.
mod connection;
mod delivery;
mod items;
mod lines;
mod protocol;
mod queries;
mod reducer;
mod session;
mod startup;
mod usage;
#[cfg(test)]
mod tests;

pub use queries::{list_conversations, list_models, read_account_usage};
pub use reducer::AntigravityAction;
pub use session::AntigravitySession;
