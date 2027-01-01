//! Los guiones de `tests/reference/claude` por la sesión de Claude Code de Rust.
#![cfg(feature = "claude")]
mod support;

use trex_engine::claude::ClaudeSession;
use trex_engine::launch::Launcher;
use trex_engine::Provider;

#[test]
fn matches_the_reference() {
    support::run_all(Provider::Claude, |backend, options| ClaudeSession::new(Launcher::new(backend), options, support::events()));
}
