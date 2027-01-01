//! Los casos grabados de Trex CLI, repetidos con la sesión de Rust. Cómo se leen los fallos: `support/mod.rs`.
#![cfg(feature = "trex")]
mod support;

use trex_engine::launch::Launcher;
use trex_engine::trex::TrexSession;
use trex_engine::Provider;

#[test]
fn matches_the_reference() {
    support::run_all(Provider::Trex, |backend, options| TrexSession::new(Launcher::new(backend), options, support::events()));
}
