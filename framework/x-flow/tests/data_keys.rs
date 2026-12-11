//! The call flow hands a host the sweep of the data keys (x-spec, decision X-6): the host's port
//! set sweeps when the flow's method is called, which shows as the sweep reading the clock.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use x_flow::CallFlow;
use x_ports::clock::{Clock, UnixTime};
use x_ports::port_set::SimplePorts;
use x_ports_substitute::ExampleWorld;

/// A clock that counts how many times it was read.
struct CountingClock {
    reads: Arc<AtomicUsize>,
}

impl Clock for CountingClock {
    fn now(&self) -> UnixTime {
        self.reads.fetch_add(1, Ordering::SeqCst);

        UnixTime {
            seconds: 0,
            nanoseconds: 0,
        }
    }

    fn monotonic(&self) -> Duration {
        self.reads.fetch_add(1, Ordering::SeqCst);

        Duration::ZERO
    }
}

#[test]
fn the_flow_sweeps_the_data_keys_of_its_port_set() {
    let reads = Arc::new(AtomicUsize::new(0));
    let world = ExampleWorld::new();
    let flow = CallFlow::new(
        SimplePorts {
            clock: Arc::new(CountingClock {
                reads: reads.clone(),
            }),
            ..world.simple_ports()
        },
        world.networks(),
    );
    assert_eq!(
        reads.load(Ordering::SeqCst),
        0,
        "building the flow reads no time"
    );

    flow.sweep_data_keys();

    assert!(
        reads.load(Ordering::SeqCst) > 0,
        "the sweep of the port set reads the clock"
    );
}
