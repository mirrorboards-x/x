//! The browser's ports under the conformance suites (decision X-18), shared by the tests in a
//! window, in a worker and in Node, and beside them the one promise of the browser's network
//! alone: no redirect is followed. The network's tests talk to the test server of
//! `x-ports-conformance`, which `bin/test-browser-conformance.sh` starts as a program before
//! the browser and whose address it gives this build in `X_PORTS_TEST_SERVER`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use x_ports::clock::Clock;
use x_ports::network::failures::REQUEST_FAILED;
use x_ports::network::{HttpMethod, HttpRead, Network, NetworkRead};
use x_ports_browser::{BrowserClock, BrowserNetwork, BrowserNetworkOptions};
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::network::{
    ANSWER_LIMIT_BYTES, NetworkUnderTest, ReceivedCall, TestEndpoint, check_network,
};
use x_ports_conformance::test_server_control::TestServerControl;

/// The test server's address, given at build time by `bin/test-browser-conformance.sh`.
const TEST_SERVER: Option<&str> = option_env!("X_PORTS_TEST_SERVER");

struct BrowserClockUnderTest;

impl ClockUnderTest for BrowserClockUnderTest {
    fn clock(&mut self) -> Arc<dyn Clock> {
        Arc::new(BrowserClock::new())
    }

    /// A browser cannot sleep, so the test waits busily, by clocks of its own: the wall clock
    /// and `performance.now` of a stopwatch.
    fn advance(&mut self, _clock: &dyn Clock, duration: Duration) {
        let stopwatch = BrowserClock::new();
        let start = js_sys::Date::now();
        let wall_milliseconds = duration.as_secs_f64() * 1_000.0 + 1.0;

        while js_sys::Date::now() - start < wall_milliseconds || stopwatch.monotonic() < duration {}
    }
}

pub fn the_browser_clock_conforms() {
    check_clock(&mut BrowserClockUnderTest).unwrap();
}

struct BrowserNetworkUnderTest {
    control: TestServerControl,
    stopwatch: BrowserClock,
}

#[async_trait(?Send)]
impl NetworkUnderTest for BrowserNetworkUnderTest {
    fn network(&mut self) -> Rc<dyn Network> {
        let options = BrowserNetworkOptions {
            request_timeout: Duration::from_secs(2),
            answer_limit_bytes: ANSWER_LIMIT_BYTES,
        };

        Rc::new(BrowserNetwork::new(options))
    }

    async fn endpoint(&mut self, endpoint: TestEndpoint) -> String {
        self.control.endpoint(&endpoint).await
    }

    async fn unreachable_address(&mut self) -> String {
        self.control.unreachable_address().await
    }

    async fn received(&mut self, address: &str) -> Vec<ReceivedCall> {
        self.control.received(address).await
    }

    fn monotonic(&self) -> Duration {
        self.stopwatch.monotonic()
    }
}

/// The control of the test server, through a port of its own, not the one under test.
fn test_server_control() -> TestServerControl {
    let server = TEST_SERVER
        .expect("X_PORTS_TEST_SERVER names the test server; run bin/test-browser-conformance.sh");
    let control_network = Rc::new(BrowserNetwork::new(BrowserNetworkOptions::default()));

    TestServerControl::new(server, control_network)
}

pub async fn the_browser_network_conforms() {
    let mut under_test = BrowserNetworkUnderTest {
        control: test_server_control(),
        stopwatch: BrowserClock::new(),
    };

    check_network(&mut under_test).await.unwrap();
}

/// Every answer with a redirect's status is `request_failed`: a browser shows one without a
/// `Location` as it is, and Node shows every one as it is.
pub async fn the_browser_network_follows_no_redirect() {
    let control = test_server_control();
    let network = BrowserNetwork::new(BrowserNetworkOptions::default());

    for status in [300, 301, 302, 303, 304, 307, 308, 399] {
        let endpoint = TestEndpoint::Answer {
            status,
            body: b"moved".to_vec(),
        };
        let address = control.endpoint(&endpoint).await;

        let outcome = network
            .read(HttpRead {
                method: HttpMethod::Get,
                address,
                content_type: String::new(),
                headers: Vec::new(),
                body: Vec::new(),
            })
            .await;

        let failure = outcome.expect_err(&format!("the status {status} is no answer"));
        assert_eq!(failure.code, REQUEST_FAILED.code, "{status}: {failure}");
    }
}
