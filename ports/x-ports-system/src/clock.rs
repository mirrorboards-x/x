//! The system's clock.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use x_ports::clock::{Clock, UnixTime};

/// The wall-clock time of the system and a monotonic time since the clock was made.
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> UnixTime {
        let since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();

        UnixTime {
            seconds: i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX),
            nanoseconds: since_epoch.subsec_nanos(),
        }
    }

    fn monotonic(&self) -> Duration {
        self.start.elapsed()
    }
}
