//! The substitute ports pass the conformance suites of their ports (decision X-18), natively and
//! as WASM from this one source: `bin/test-scenarios.sh framework/x-ports-substitute conformance`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use x_core::{Failure, KeyLabel};
use x_ports::clock::Clock;
use x_ports::network::{HttpAnswer, Network};
use x_ports::randomness::Randomness;
use x_ports::randomness::failures::RANDOMNESS_FAILED;
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead, SignsFor};
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::network::{NetworkUnderTest, ReceivedCall, TestEndpoint, check_network};
use x_ports_conformance::randomness::{RandomnessUnderTest, check_randomness};
use x_ports_conformance::signer::{SignerUnderTest, check_signer};
use x_ports_substitute::network::ServerAnswer;
use x_ports_substitute::{SeededRandomness, SteeredClock, SubstituteNetwork, SubstituteSigner};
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

struct SeededRandomnessUnderTest;

impl RandomnessUnderTest for SeededRandomnessUnderTest {
    fn randomness(&mut self) -> Arc<dyn Randomness> {
        Arc::new(SeededRandomness::new(1))
    }

    fn seeded(&mut self, seed: u64) -> Option<Arc<dyn Randomness>> {
        Some(Arc::new(SeededRandomness::new(seed)))
    }
}

#[scenario]
fn the_seeded_randomness_conforms() {
    check_randomness(&mut SeededRandomnessUnderTest).unwrap();
}

/// The seeded stream does not depend on how it is cut into draws.
#[scenario]
fn the_seeded_stream_is_the_same_however_it_is_drawn() {
    let whole = SeededRandomness::new(7).bytes(100).unwrap();
    let cut = SeededRandomness::new(7);
    let mut pieces = cut.bytes(31).unwrap();
    pieces.extend(cut.bytes(0).unwrap());
    pieces.extend(cut.bytes(33).unwrap());
    pieces.extend(cut.bytes(36).unwrap());

    assert_eq!(whole, pieces);
}

/// How a broken generator breaks its promises.
#[derive(Clone, Copy)]
enum Fault {
    /// A byte short of what is asked for.
    ShortByOne,
    /// Zeros of the right length.
    OnlyZeros,
    /// Real bytes for the first 64 KiB of a draw and zeros after them.
    ZeroTail,
    /// No bytes: the generator fails.
    Fails,
    /// The same bytes in every generator, as a seeded one gives, posing as a real generator.
    FixedSeedPosingAsReal,
}

struct FaultyGenerator {
    fault: Fault,
    inner: SeededRandomness,
}

impl Randomness for FaultyGenerator {
    fn bytes(&self, length: usize) -> Result<Vec<u8>, Failure> {
        if matches!(self.fault, Fault::Fails) {
            return Err(RANDOMNESS_FAILED.failure("the generator is broken"));
        }
        let mut bytes = self.inner.bytes(length)?;
        match self.fault {
            Fault::ShortByOne => bytes.truncate(length.saturating_sub(1)),
            Fault::OnlyZeros => bytes.fill(0),
            Fault::ZeroTail => bytes.iter_mut().skip(65_536).for_each(|byte| *byte = 0),
            Fault::Fails | Fault::FixedSeedPosingAsReal => {}
        }

        Ok(bytes)
    }
}

/// Opens faulty generators; each is fresh and unlike the others, except that of a fixed seed.
struct FaultyUnderTest {
    fault: Fault,
    opened: u64,
}

impl RandomnessUnderTest for FaultyUnderTest {
    fn randomness(&mut self) -> Arc<dyn Randomness> {
        self.opened += 1;
        let seed = match self.fault {
            Fault::FixedSeedPosingAsReal => 1,
            _ => self.opened,
        };

        Arc::new(FaultyGenerator {
            fault: self.fault,
            inner: SeededRandomness::new(seed),
        })
    }

    fn seeded(&mut self, _seed: u64) -> Option<Arc<dyn Randomness>> {
        None
    }
}

/// A generator that breaks a promise fails the suite, and names the promises it broke.
#[scenario]
fn a_generator_that_breaks_a_promise_fails_the_suite() {
    for (fault, promises) in [
        (
            Fault::ShortByOne,
            &["the_length_asked_for_is_the_length_given"][..],
        ),
        (
            Fault::OnlyZeros,
            &[
                "two_draws_differ",
                "no_block_of_a_large_draw_is_all_zeros",
                "two_fresh_generators_differ",
            ][..],
        ),
        (
            Fault::Fails,
            &[
                "the_length_asked_for_is_the_length_given",
                "two_draws_differ",
                "no_block_of_a_large_draw_is_all_zeros",
                "two_fresh_generators_differ",
            ][..],
        ),
        (
            Fault::ZeroTail,
            &["no_block_of_a_large_draw_is_all_zeros"][..],
        ),
        (
            Fault::FixedSeedPosingAsReal,
            &["two_fresh_generators_differ"][..],
        ),
    ] {
        let broken = check_randomness(&mut FaultyUnderTest { fault, opened: 0 })
            .expect_err("the suite passed a broken generator");
        let named: Vec<&str> = broken
            .broken
            .iter()
            .map(|promise| promise.promise)
            .collect();

        assert_eq!(named, promises, "{broken:?}");
    }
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

    fn second_label(&self) -> Option<KeyLabel> {
        Some(KeyLabel::parse("bob").unwrap())
    }

    fn chain_id(&self) -> String {
        "aura-local-1".to_owned()
    }

    fn another_chain_id(&self) -> String {
        "aura-other-1".to_owned()
    }

    /// The substitute signer's local networks are the built-in ones of the kind `local`.
    fn local_chain_ids(&self) -> Vec<String> {
        vec!["aura-local-1".to_owned()]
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

/// A signer that lists its keys as signing for `listed` and approves as the substitute signer
/// whose key `alice` signs for `approves`: a listing that says another thing than the approval.
struct ListsOtherwise {
    inner: SubstituteSigner,
    listed: SignsFor,
}

#[async_trait(?Send)]
impl SignerRead for ListsOtherwise {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        let keys = self.inner.keys().await?;

        Ok(keys
            .into_iter()
            .map(|key| KeyInfo {
                signs_for: self.listed.clone(),
                ..key
            })
            .collect())
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        Ok(KeyInfo {
            signs_for: self.listed.clone(),
            ..self.inner.key(label).await?
        })
    }
}

#[async_trait(?Send)]
impl Signer for ListsOtherwise {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        self.inner.approve(approval).await
    }
}

/// The substitute signer whose key `alice` approves for `approves` and is listed as signing for
/// `listed`.
struct ListsOtherwiseUnderTest {
    approves: SignsFor,
    listed: SignsFor,
}

#[async_trait(?Send)]
impl SignerUnderTest for ListsOtherwiseUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(ListsOtherwise {
            inner: SubstituteSigner::with_keys(&["bob"])
                .signing_for("alice", self.approves.clone()),
            listed: self.listed.clone(),
        })
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse("alice").unwrap()
    }

    fn second_label(&self) -> Option<KeyLabel> {
        Some(KeyLabel::parse("bob").unwrap())
    }

    fn chain_id(&self) -> String {
        "aura-local-1".to_owned()
    }

    fn another_chain_id(&self) -> String {
        "aura-other-1".to_owned()
    }

    fn local_chain_ids(&self) -> Vec<String> {
        vec!["aura-local-1".to_owned()]
    }
}

/// A listing that says the key signs where its approval refuses, or refuses where it approves,
/// fails the suite: a signer bound to one chain that lists every chain, and one that signs for
/// every chain and lists one.
#[scenario]
async fn a_listing_that_differs_from_the_approval_fails_the_suite() {
    let bound = || SignsFor::Chain("aura-local-1".to_owned());
    for (approves, listed) in [
        (bound(), SignsFor::EveryChain),
        (SignsFor::EveryChain, bound()),
    ] {
        let outcome = check_signer(&mut ListsOtherwiseUnderTest {
            approves: approves.clone(),
            listed: listed.clone(),
        })
        .await;

        let broken = outcome.expect_err("the suite passed a listing that differs");
        let promises: Vec<&str> = broken
            .broken
            .iter()
            .map(|promise| promise.promise)
            .collect();
        assert_eq!(
            promises,
            ["an_approval_succeeds_exactly_for_a_chain_the_listing_admits"],
            "approves {approves:?}, listed {listed:?}: {broken:?}"
        );
    }
}
