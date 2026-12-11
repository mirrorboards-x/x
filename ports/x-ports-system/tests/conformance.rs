//! The system's network, clock and randomness pass the conformance suites of their ports
//! (decision X-18). The network talks to the local test server of `x-ports-conformance`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use x_ports::clock::Clock;
use x_ports::network::Network;
use x_ports::randomness::Randomness;
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::network::{
    ANSWER_LIMIT_BYTES, NetworkUnderTest, ReceivedCall, TestEndpoint, check_network,
};
use x_ports_conformance::randomness::{RandomnessUnderTest, check_randomness};
use x_ports_conformance::test_server::TestServer;
use x_ports_system::{SystemClock, SystemNetwork, SystemNetworkOptions, SystemRandomness};

struct SystemClockUnderTest;

impl ClockUnderTest for SystemClockUnderTest {
    fn clock(&mut self) -> Arc<dyn Clock> {
        Arc::new(SystemClock::new())
    }

    fn advance(&mut self, _clock: &dyn Clock, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[test]
fn the_system_clock_conforms() {
    check_clock(&mut SystemClockUnderTest).unwrap();
}

struct SystemNetworkUnderTest {
    server: TestServer,
    start: Instant,
}

#[async_trait(?Send)]
impl NetworkUnderTest for SystemNetworkUnderTest {
    fn network(&mut self) -> Rc<dyn Network> {
        let options = SystemNetworkOptions {
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(2),
            answer_limit_bytes: ANSWER_LIMIT_BYTES,
        };

        Rc::new(SystemNetwork::new(options).unwrap())
    }

    async fn endpoint(&mut self, endpoint: TestEndpoint) -> String {
        self.server.endpoint(endpoint)
    }

    async fn unreachable_address(&mut self) -> String {
        TestServer::unreachable_address()
    }

    async fn received(&mut self, address: &str) -> Vec<ReceivedCall> {
        self.server.received(address)
    }

    fn monotonic(&self) -> Duration {
        self.start.elapsed()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_system_network_conforms() {
    let mut under_test = SystemNetworkUnderTest {
        server: TestServer::start(),
        start: Instant::now(),
    };

    check_network(&mut under_test).await.unwrap();
}

struct SystemRandomnessUnderTest;

impl RandomnessUnderTest for SystemRandomnessUnderTest {
    fn randomness(&mut self) -> Arc<dyn Randomness> {
        Arc::new(SystemRandomness::new())
    }

    fn seeded(&mut self, _seed: u64) -> Option<Arc<dyn Randomness>> {
        None
    }
}

#[test]
fn the_system_randomness_conforms() {
    check_randomness(&mut SystemRandomnessUnderTest).unwrap();
}
