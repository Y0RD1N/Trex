//! Un equipo: un agente principal reparte tareas entre los demás. De `src/agentTeam.ts`, `src/teamBudget.ts`, `src/teamUsage.ts` y
//! `src/components/AgentTeamView.tsx`.
//!
//! Lo que se guarda y sus reglas están en [`model`], [`budget`] y [`usage`]; el hilo conjunto, en [`thread`], y el equipo en
//! marcha, en [`session`], que reparte su trabajo entre [`schedule`], [`send`] y [`view`].
pub mod budget;
pub mod model;
mod schedule;
mod send;
mod session;
mod thread;
pub mod usage;
mod view;

pub use model::{normalize_agent_team, restore_agent_team};
pub use session::TeamSession;
pub use view::{TeamRequest, TeamView};
