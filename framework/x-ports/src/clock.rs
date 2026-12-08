//! The clock port: time without reaching for the system. It is synchronous and waits for
//! nothing; only the chain port waits, through [`crate::network::NetworkRead::pause`]. Tests use
//! a steered clock, so a scenario gives the same result natively and in WASM.

use std::time::Duration;

/// A moment of wall-clock time: seconds and nanoseconds since 1970-01-01 UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnixTime {
    pub seconds: i64,
    /// Below one second: `0..1_000_000_000`.
    pub nanoseconds: u32,
}

pub trait Clock: Send + Sync {
    /// The wall-clock time now.
    fn now(&self) -> UnixTime;

    /// The time since an arbitrary start, which never goes back: for measuring durations.
    fn monotonic(&self) -> Duration;
}
