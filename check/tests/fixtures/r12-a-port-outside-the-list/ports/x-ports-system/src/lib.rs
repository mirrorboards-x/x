//! The system's ports.

use x_ports::Clock;

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        2
    }
}

pub struct SystemPrinter;

impl x_ports::Printer for SystemPrinter {
    fn print(&self, _text: &str) {}
}
