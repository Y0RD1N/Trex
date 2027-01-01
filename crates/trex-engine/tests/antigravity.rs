//! Los casos grabados de Antigravity, repetidos con la sesión de Rust. Cómo se leen los fallos: `support/mod.rs`.
#![cfg(feature = "antigravity")]
mod support;

use trex_engine::antigravity::AntigravitySession;
use trex_engine::launch::Launcher;
use trex_engine::Provider;

#[test]
fn matches_the_reference() {
    support::run_all(Provider::Antigravity, |backend, options| AntigravitySession::new(Launcher::new(backend), options, support::events()));
}
