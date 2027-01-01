//! Claude Code como chat: `claude -p` con stream-json. De `src/claudeChat.ts` y `src/hooks/useClaudeChat.ts`.
mod delivery;
mod items;
mod lines;
mod permissions;
pub mod protocol;
pub mod reducer;
mod session;
mod startup;
#[cfg(test)]
mod tests;

pub use session::ClaudeSession;
