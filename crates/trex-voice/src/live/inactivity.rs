//! Reloj local de la llamada. Las pausas protegidas y el audio detectado en
//! el equipo cuentan incluso si Gemini todavía no ha enviado la transcripción.
use std::time::{Duration, Instant};

const WARNING: u64 = 15;

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    None,
    /// Cero retira un aviso anterior.
    Warning(u64),
    End,
}

pub(super) struct Timer {
    limit: Option<Duration>,
    last: Instant,
    warned: u64,
}

impl Timer {
    pub(super) fn new(minutes: Option<u64>, now: Instant) -> Self {
        let limit = minutes
            .filter(|m| matches!(m, 1 | 5 | 10 | 15))
            .map(|m| Duration::from_secs(m * 60));
        Self {
            limit,
            last: now,
            warned: 0,
        }
    }

    pub(super) fn poll(&mut self, now: Instant, activity: Instant, protected: bool) -> Action {
        let Some(limit) = self.limit else {
            return Action::None;
        };
        self.last = self.last.max(if protected { now } else { activity });
        let elapsed = now.saturating_duration_since(self.last);
        if elapsed >= limit {
            return Action::End;
        }
        let remaining = limit.as_secs() - elapsed.as_secs();
        let seconds = if remaining <= WARNING { remaining } else { 0 };
        if seconds == self.warned {
            return Action::None;
        }
        self.warned = seconds;
        Action::Warning(seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_by_default_even_after_hours() {
        let start = Instant::now();
        for minutes in [None, Some(0), Some(30), Some(u64::MAX)] {
            let mut timer = Timer::new(minutes, start);
            assert_eq!(
                timer.poll(start + Duration::from_secs(86400), start, false),
                Action::None
            );
        }
    }

    #[test]
    fn local_speech_cancels_warning_and_restarts_the_full_interval() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut timer = Timer::new(Some(1), start);
        for s in 1..600 {
            assert_eq!(timer.poll(at(s), at(s), false), Action::None);
        }
        assert_eq!(timer.poll(at(644), at(599), false), Action::Warning(15));
        assert_eq!(timer.poll(at(644), at(599), false), Action::None);
        assert_eq!(timer.poll(at(658), at(599), false), Action::Warning(1));
        assert_eq!(timer.poll(at(659), at(659), false), Action::Warning(0));
        assert_eq!(timer.poll(at(718), at(659), false), Action::Warning(1));
        assert_eq!(timer.poll(at(719), at(659), false), Action::End);
    }

    #[test]
    fn no_instant_hangup_after_sharing_or_waiting_for_a_tool() {
        let start = Instant::now();
        for minutes in [1, 5, 10, 15] {
            let mut timer = Timer::new(Some(minutes), start);
            let limit = Duration::from_secs(minutes * 60);
            let finished = start + limit * 3;
            assert_eq!(
                timer.poll(start + limit - Duration::from_secs(4), start, false),
                Action::Warning(4)
            );
            assert_eq!(timer.poll(finished, start, true), Action::Warning(0));
            assert_eq!(
                timer.poll(finished + Duration::from_secs(30), start, false),
                Action::None
            );
            assert_eq!(timer.poll(finished + limit, start, false), Action::End);
        }
    }
}
