//! The browser's ports under the conformance suites (decision X-18), shared by the tests in a
//! window, in a worker and in Node. The network's tests talk to the test server of
//! `x-ports-conformance`, which `bin/test-browser-conformance.sh` starts as a program before
//! the browser and whose address it gives this build in `X_PORTS_TEST_SERVER`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use wasm_bindgen::{JsCast as _, JsValue};
use x_ports::clock::Clock;
use x_ports::network::Network;
use x_ports::randomness::Randomness;
use x_ports_browser::{BrowserClock, BrowserNetwork, BrowserNetworkOptions, BrowserRandomness};
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::network::{
    ANSWER_LIMIT_BYTES, NetworkUnderTest, ReceivedCall, TestEndpoint, check_network,
};
use x_ports_conformance::randomness::{RandomnessUnderTest, check_randomness};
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

struct BrowserRandomnessUnderTest;

impl RandomnessUnderTest for BrowserRandomnessUnderTest {
    fn randomness(&mut self) -> Arc<dyn Randomness> {
        Arc::new(BrowserRandomness::new())
    }

    fn seeded(&mut self, _seed: u64) -> Option<Arc<dyn Randomness>> {
        None
    }
}

pub fn the_browser_randomness_conforms() {
    check_randomness(&mut BrowserRandomnessUnderTest).unwrap();
}

/// `draw` with the global `crypto` replaced by `crypto` (`undefined` hides it), and put back as it
/// was.
fn with_global_crypto<T>(crypto: &JsValue, draw: impl FnOnce() -> T) -> T {
    let global = js_sys::global();
    let key = JsValue::from_str("crypto");
    let own = js_sys::Object::get_own_property_descriptor(&global, &key);

    let replaced = js_sys::Object::new();
    js_sys::Reflect::set(&replaced, &"value".into(), crypto).unwrap();
    js_sys::Reflect::set(&replaced, &"configurable".into(), &JsValue::TRUE).unwrap();
    js_sys::Object::define_property(&global, &key, &replaced);

    let outcome = draw();

    if own.is_undefined() {
        js_sys::Reflect::delete_property(&global, &key).unwrap();
    } else {
        js_sys::Object::define_property(&global, &key, &own.unchecked_into());
    }

    outcome
}

/// A scope without `crypto` is a failure, `randomness_failed`, never a crash: the global
/// `crypto` is hidden for the draw and put back as it was.
pub fn a_scope_without_crypto_gives_randomness_failed() {
    let outcome = with_global_crypto(&JsValue::UNDEFINED, || BrowserRandomness::new().bytes(32));

    let failure = outcome.expect_err("a scope without crypto gives bytes");
    assert_eq!(failure.code, "randomness_failed", "{failure}");
}

/// A `getRandomValues` that throws is `randomness_failed` too, not a crash. The failure does not
/// carry the thrown error: `getrandom` gives none of it.
pub fn a_getrandomvalues_that_throws_gives_randomness_failed() {
    let crypto = js_sys::Object::new();
    let throws = js_sys::Function::new_no_args("throw new Error('the generator is broken')");
    js_sys::Reflect::set(&crypto, &"getRandomValues".into(), &throws).unwrap();

    let outcome = with_global_crypto(&crypto, || BrowserRandomness::new().bytes(32));

    let failure = outcome.expect_err("a generator that throws gives bytes");
    assert_eq!(failure.code, "randomness_failed", "{failure}");
}

/// A draw of no bytes is no draw (x-spec: none for 0): it gives none and asks nothing of
/// `crypto`, so it succeeds in a scope without it.
pub fn a_draw_of_no_bytes_gives_none_without_asking_crypto() {
    let outcome = with_global_crypto(&JsValue::UNDEFINED, || BrowserRandomness::new().bytes(0));

    assert_eq!(
        outcome.expect("a draw of 0 bytes succeeds"),
        Vec::<u8>::new()
    );
}
