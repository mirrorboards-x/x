//! The conformance suite of the clock port ([`x_ports::clock::Clock`]).

use std::sync::Arc;
use std::time::Duration;

use x_ports::clock::Clock;

use crate::promises::{Broken, PortNotConforming, Suite, expect};

/// 2025-01-01T00:00:00Z: every clock of `x` is past it.
const EARLIEST_SECONDS: i64 = 1_735_689_600;

/// How far the suite moves a clock.
const STEP: Duration = Duration::from_millis(20);

/// What the suite needs of a clock implementation.
pub trait ClockUnderTest {
    /// A fresh clock.
    fn clock(&mut self) -> Arc<dyn Clock>;

    /// Lets `duration` pass for `clock`: a steered clock moves, the system's waits.
    fn advance(&mut self, clock: &dyn Clock, duration: Duration);
}

/// Checks every promise of the clock port.
pub fn check_clock(under_test: &mut dyn ClockUnderTest) -> Result<(), PortNotConforming> {
    let mut suite = Suite::new("clock");

    suite.record("the_time_is_after_2025", the_time_is_after_2025(under_test));
    suite.record(
        "the_monotonic_time_never_goes_back",
        the_monotonic_time_never_goes_back(under_test),
    );
    suite.record(
        "both_times_follow_the_time_that_passed",
        both_times_follow_the_time_that_passed(under_test),
    );

    suite.end()
}

pub fn the_time_is_after_2025(under_test: &mut dyn ClockUnderTest) -> Result<(), Broken> {
    let now = under_test.clock().now();

    expect(
        now.seconds >= EARLIEST_SECONDS,
        "the time is after 2025-01-01",
    )?;
    expect(
        now.nanoseconds < 1_000_000_000,
        "the nanoseconds are below one second",
    )
}

pub fn the_monotonic_time_never_goes_back(
    under_test: &mut dyn ClockUnderTest,
) -> Result<(), Broken> {
    let clock = under_test.clock();

    let first = clock.monotonic();
    let second = clock.monotonic();
    under_test.advance(clock.as_ref(), STEP);
    let third = clock.monotonic();

    expect(
        first <= second && second <= third,
        "the monotonic time never goes back",
    )
}

pub fn both_times_follow_the_time_that_passed(
    under_test: &mut dyn ClockUnderTest,
) -> Result<(), Broken> {
    let clock = under_test.clock();

    let monotonic_before = clock.monotonic();
    let now_before = clock.now();
    under_test.advance(clock.as_ref(), STEP);
    let monotonic_after = clock.monotonic();
    let now_after = clock.now();

    let wall_before = Duration::new(now_before.seconds as u64, now_before.nanoseconds);
    let wall_after = Duration::new(now_after.seconds as u64, now_after.nanoseconds);

    expect(
        monotonic_after - monotonic_before >= STEP,
        "the monotonic time grew by the step",
    )?;
    expect(
        wall_after.saturating_sub(wall_before) >= STEP,
        "the time grew by the step",
    )
}
