//! The conformance suites.

use x_ports::Clock;

pub fn check_clock(clock: &dyn Clock) -> bool {
    clock.now() > 0
}
