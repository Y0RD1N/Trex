//! Una sala: un agente planifica y otro lo lleva a cabo, en un solo chat.
//!
//! De `src/agentRoom.ts`, `src/agentWorkflow.ts` y `src/components/AgentRoomView.tsx`. Lo que se guarda y sus reglas
//! están en [`model`]; el hilo conjunto, en [`thread`]; lo que pasa de un agente a otro, en [`workflow`], y la sala en
//! marcha, en [`session`].
pub mod model;
pub mod session;
pub mod thread;
pub mod workflow;

pub use model::{normalize_agent_room, restore_agent_room, AgentRoom, RoomPhase, RoomRole};
pub use session::{RoomRequest, RoomSession, RoomView};
pub use workflow::WorkflowAgent;

#[cfg(test)]
mod tests;
