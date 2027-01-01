//! Lo que un equipo de asistentes da a cada sesión: el nombre de sus herramientas y la política de quien solo lee.
//! De `src/agentTeam.ts`. El servidor de herramientas lo da `api::agent_team_mcp_config`.

pub const TEAM_SERVER: &str = "trex_team";
pub const TEAM_TOOLS: [&str; 4] = ["trex_team_members", "trex_delegate_task", "trex_task_status", "trex_team_plan"];

/// Política de un coordinador que solo lee. Cómo se delega lo cuentan una sola vez las descripciones de sus herramientas.
pub const TEAM_COORDINATOR_POLICY: &str = "You coordinate the user's configured Trex team; your own workspace access is read-only. Delegate only through the trex_team tools, following their descriptions; do not spawn native or provider subagents, change the configured models, implement directly or request permission to leave plan mode. Collaborators may implement, fix, review or research under their own permissions. Do not emit trex_plan markers or wait for an automatic two-stage handoff.";
pub const TEAM_READER_POLICY: &str = "You are a read-only collaborator in a Trex team. Carry out the delegated inspection, review or research without modifying files, executing implementations or requesting write permissions. Write your findings, evidence and limitations as your final message, not as a plan-mode exit or a trex_plan handoff. Do not create or delegate to other collaborators.";
