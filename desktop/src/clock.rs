//! La hora de este equipo.
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_millis() as u64) }
