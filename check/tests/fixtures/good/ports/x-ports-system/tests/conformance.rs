use x_ports_conformance::check_clock;
use x_ports_system::SystemClock;

#[test]
fn the_system_clock_conforms() {
    assert!(check_clock(&SystemClock));
}
