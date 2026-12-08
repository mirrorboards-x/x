//! The substitute ports.

use x_ports::Clock;

pub struct SteeredClock;

impl Clock for SteeredClock {
    fn now(&self) -> u64 {
        1
    }
}
