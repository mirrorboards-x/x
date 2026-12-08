use x_ports_conformance::check_clock;
use x_ports_substitute::SteeredClock;

#[test]
fn the_steered_clock_conforms() {
    assert!(check_clock(&SteeredClock));
}
