//! Los casos grabados de Codex, repetidos con la sesión de Rust. Cómo se leen los fallos: `support/mod.rs`.
#![cfg(feature = "codex")]
mod support;

use trex_engine::codex::CodexSession;
use trex_engine::launch::Launcher;
use trex_engine::Provider;

#[test]
fn matches_the_reference() {
    support::run_all(Provider::Codex, |backend, options| CodexSession::new(Launcher::new(backend), options, support::events()));
}
