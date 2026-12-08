//! A clock the test steers: it stands still until moved.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use x_ports::clock::{Clock, UnixTime};

/// The moment a steered clock starts at: 2026-12-08T12:00:00Z.
pub const START_SECONDS: i64 = 1_796_731_200;

/// A clock that stands still until [`SteeredClock::advance`] moves it; clones share it.
#[derive(Clone, Default)]
pub struct SteeredClock {
    since_start: Arc<Mutex<Duration>>,
}

impl SteeredClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Moves the clock forward by `duration`.
    pub fn advance(&self, duration: Duration) {
        let mut since_start = self
            .since_start
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *since_start += duration;
    }

    fn since_start(&self) -> Duration {
        *self
            .since_start
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Clock for SteeredClock {
    fn now(&self) -> UnixTime {
        let since_start = self.since_start();
        let seconds = i64::try_from(since_start.as_secs()).unwrap_or(i64::MAX);

        UnixTime {
            seconds: START_SECONDS.saturating_add(seconds),
            nanoseconds: since_start.subsec_nanos(),
        }
    }

    fn monotonic(&self) -> Duration {
        self.since_start()
    }
}
