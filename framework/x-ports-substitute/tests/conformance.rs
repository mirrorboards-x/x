//! The substitute ports pass the conformance suites of their ports (decision X-18), natively and
//! as WASM from this one source: `bin/test-scenarios.sh framework/x-ports-substitute conformance`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use x_core::KeyLabel;
use x_ports::clock::Clock;
use x_ports::network::{HttpAnswer, Network};
use x_ports::signer::{Signer, SignsFor};
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::network::{NetworkUnderTest, ReceivedCall, TestEndpoint, check_network};
use x_ports_conformance::signer::{SignerUnderTest, check_signer};
use x_ports_substitute::network::ServerAnswer;
use x_ports_substitute::{SteeredClock, SubstituteNetwork, SubstituteSigner};
use x_scenario::scenario;

struct SteeredClockUnderTest {
    clock: SteeredClock,
}

impl ClockUnderTest for SteeredClockUnderTest {
    fn clock(&mut self) -> Arc<dyn Clock> {
        self.clock = SteeredClock::new();

        Arc::new(self.clock.clone())
    }

    fn advance(&mut self, _clock: &dyn Clock, duration: Duration) {
        self.clock.advance(duration);
    }
}

#[scenario]
fn the_steered_clock_conforms() {
    let mut under_test = SteeredClockUnderTest {
        clock: SteeredClock::new(),
    };

    check_clock(&mut under_test).unwrap();
}

struct SubstituteNetworkUnderTest {
    clock: SteeredClock,
    network: Rc<SubstituteNetwork>,
    endpoints: usize,
}

#[async_trait(?Send)]
impl NetworkUnderTest for SubstituteNetworkUnderTest {
    fn network(&mut self) -> Rc<dyn Network> {
        self.network = Rc::new(SubstituteNetwork::with_clock(self.clock.clone()));

        self.network.clone()
    }

    async fn endpoint(&mut self, endpoint: TestEndpoint) -> String {
        self.endpoints += 1;
        let address = format!("http://substitute.test/endpoint-{}", self.endpoints);

        let answers = match endpoint {
            TestEndpoint::Answer { status, body } => {
                vec![ServerAnswer::Answer(HttpAnswer { status, body })]
            }
            TestEndpoint::ClosesFirstThenAnswers { body } => vec![
                ServerAnswer::ClosesWithoutAnswer,
                ServerAnswer::Answer(HttpAnswer { status: 200, body }),
            ],
            TestEndpoint::Silent => vec![ServerAnswer::Silent],
        };
        self.network.script(&address, answers);

        address
    }

    async fn unreachable_address(&mut self) -> String {
        "http://nobody.test/".to_owned()
    }

    async fn received(&mut self, address: &str) -> Vec<ReceivedCall> {
        self.network
            .calls_to(address)
            .into_iter()
            .map(|call| {
                let mut headers = call.headers;
                if !call.content_type.is_empty() {
                    headers.push(("content-type".to_owned(), call.content_type));
                }

                ReceivedCall {
                    method: call.method,
                    headers,
                    body: call.body,
                }
            })
            .collect()
    }

    fn monotonic(&self) -> Duration {
        self.clock.monotonic()
    }
}

fn substitute_network_under_test() -> SubstituteNetworkUnderTest {
    let clock = SteeredClock::new();

    SubstituteNetworkUnderTest {
        network: Rc::new(SubstituteNetwork::with_clock(clock.clone())),
        clock,
        endpoints: 0,
    }
}

#[scenario]
async fn the_substitute_network_conforms() {
    check_network(&mut substitute_network_under_test())
        .await
        .unwrap();
}

/// The substitute signer whose key `alice` signs for `signs_for`.
struct SubstituteSignerUnderTest {
    signs_for: SignsFor,
}

#[async_trait(?Send)]
impl SignerUnderTest for SubstituteSignerUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(
            SubstituteSigner::with_keys(&["alice", "bob"])
                .signing_for("alice", self.signs_for.clone()),
        )
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse("alice").unwrap()
    }

    fn chain_id(&self) -> String {
        "aura-local-1".to_owned()
    }
}

/// The suite runs on a key of every binding: for every chain, for local networks only and for
/// one chain only.
#[scenario]
async fn the_substitute_signer_conforms() {
    for signs_for in [
        SignsFor::EveryChain,
        SignsFor::LocalNetworks,
        SignsFor::Chain("aura-local-1".to_owned()),
    ] {
        check_signer(&mut SubstituteSignerUnderTest { signs_for })
            .await
            .unwrap();
    }
}
