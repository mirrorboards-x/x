//! The substitute ports pass the conformance suites of their ports (decision X-18), natively and
//! as WASM from this one source: `bin/test-scenarios.sh framework/x-ports-substitute conformance`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt as _;
use x_core::{CallContext, CallContextOptions, Cancellation, Failure, KeyLabel};
use x_ports::clock::Clock;
use x_ports::files::failures::FILE_NOT_FOUND;
use x_ports::files::{FileChunks, FileWritten, Files, FilesRead};
use x_ports::network::{HttpAnswer, Network};
use x_ports::randomness::Randomness;
use x_ports::randomness::failures::RANDOMNESS_FAILED;
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead, SignsFor};
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::files::{FilesUnderTest, Storage, check_files};
use x_ports_conformance::network::{NetworkUnderTest, ReceivedCall, TestEndpoint, check_network};
use x_ports_conformance::randomness::{RandomnessUnderTest, check_randomness};
use x_ports_conformance::signer::{SignerUnderTest, check_signer};
use x_ports_substitute::network::ServerAnswer;
use x_ports_substitute::{
    SeededRandomness, SteeredClock, SubstituteFiles, SubstituteNetwork, SubstituteSigner,
};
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

struct SubstituteFilesUnderTest {
    files: SubstituteFiles,
}

impl FilesUnderTest for SubstituteFilesUnderTest {
    fn files(&mut self) -> Rc<dyn Files> {
        self.files = SubstituteFiles::new();

        Rc::new(self.files.clone())
    }

    fn path(&mut self, name: &str) -> String {
        name.to_owned()
    }

    fn storage(&mut self) -> Storage {
        let files = self.files.clone();

        Rc::new(move || files.stored())
    }
}

#[scenario]
async fn the_substitute_files_conform() {
    check_files(&mut SubstituteFilesUnderTest {
        files: SubstituteFiles::new(),
    })
    .await
    .unwrap();
}

/// How a broken files port breaks its promises.
#[derive(Clone, Copy)]
enum FilesFault {
    /// A read that leaves out its last chunk.
    DropsTheLastChunkOfARead,
    /// A read that gives the whole file as one chunk, past the bound.
    OneChunkForAWholeRead,
    /// A read of a file that is not there that gives an empty file.
    ReadsAMissingFileAsEmpty,
    /// A write that takes all the chunks into memory and stores them at the end.
    HoldsTheWholeWriteInMemory,
    /// A write that puts its bytes in the target as they come, and fails with them in place.
    WritesInPlace,
    /// A write that fails and leaves its temporary file behind.
    LeavesItsTemporaryBehind,
    /// A write that does not look at the call's cancellation.
    IgnoresTheCancellation,
    /// A write that looks at the cancellation before it asks for a chunk, but not while it waits.
    WaitsForAChunkWithoutWatchingTheCancellation,
    /// A write that does not report its effect.
    ForgetsTheEffect,
    /// A read that gives chunks of a thousand bytes, as a short read of the system would.
    GivesShortChunks,
    /// A write that makes a new target appear as the chunks come, and takes it away on failure.
    WritesANewTargetInPlace,
    /// A write that puts the old target aside under another name until it is done.
    MovesTheOldTargetAside,
}

struct FaultyFiles {
    fault: FilesFault,
    inner: SubstituteFiles,
}

#[async_trait(?Send)]
impl FilesRead for FaultyFiles {
    async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
        let chunks = match self.inner.read(path).await {
            Err(failure)
                if failure.code == FILE_NOT_FOUND.code
                    && matches!(self.fault, FilesFault::ReadsAMissingFileAsEmpty) =>
            {
                return Ok(Box::pin(futures::stream::empty()));
            }
            outcome => outcome?,
        };

        match self.fault {
            FilesFault::DropsTheLastChunkOfARead => {
                let mut all: Vec<_> = chunks.collect().await;
                all.pop();

                Ok(Box::pin(futures::stream::iter(all)))
            }
            FilesFault::OneChunkForAWholeRead => {
                let whole: Vec<u8> = chunks
                    .collect::<Vec<_>>()
                    .await
                    .into_iter()
                    .flat_map(|chunk| chunk.unwrap())
                    .collect();

                Ok(Box::pin(futures::stream::iter(
                    (!whole.is_empty()).then_some(Ok(whole)),
                )))
            }
            FilesFault::GivesShortChunks => {
                let whole: Vec<u8> = chunks
                    .collect::<Vec<_>>()
                    .await
                    .into_iter()
                    .flat_map(|chunk| chunk.unwrap())
                    .collect();
                let pieces: Vec<_> = whole.chunks(1000).map(|piece| Ok(piece.to_vec())).collect();

                Ok(Box::pin(futures::stream::iter(pieces)))
            }
            _ => Ok(chunks),
        }
    }
}

#[async_trait(?Send)]
impl Files for FaultyFiles {
    async fn write(
        &self,
        context: &CallContext,
        path: &str,
        mut chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        match self.fault {
            FilesFault::HoldsTheWholeWriteInMemory => {
                let mut held = Vec::new();
                while let Some(chunk) = chunks.next().await {
                    held.extend(chunk?);
                }

                self.inner
                    .write(context, path, Box::pin(futures::stream::iter([Ok(held)])))
                    .await
            }
            FilesFault::WritesInPlace | FilesFault::LeavesItsTemporaryBehind => {
                let mut written = Vec::new();
                while let Some(chunk) = chunks.next().await {
                    match chunk {
                        Ok(chunk) => written.extend(chunk),
                        Err(failure) => {
                            match self.fault {
                                FilesFault::WritesInPlace => self.inner.put(path, written),
                                _ => self.inner.put(&format!(".{path}.partial"), written),
                            }

                            return Err(failure);
                        }
                    }
                }

                self.inner
                    .write(
                        context,
                        path,
                        Box::pin(futures::stream::iter([Ok(written)])),
                    )
                    .await
            }
            FilesFault::IgnoresTheCancellation => {
                // The inner port gets a context that is never cancelled; the effect is kept.
                let own = context_of(Cancellation::new());
                let written = self.inner.write(&own, path, chunks).await?;
                x_ports::files::effects::report_file_written(context, path, written.bytes);

                Ok(written)
            }
            FilesFault::ForgetsTheEffect => {
                let own = context_of(context.cancellation().clone());

                self.inner.write(&own, path, chunks).await
            }
            FilesFault::WaitsForAChunkWithoutWatchingTheCancellation => {
                let cancellation = context.cancellation().clone();
                let watching_before_asking: FileChunks =
                    Box::pin(futures::stream::unfold(chunks, move |mut chunks| {
                        let cancellation = cancellation.clone();
                        async move {
                            if cancellation.is_cancelled() {
                                return Some((Err(Failure::cancelled()), chunks));
                            }

                            // The wait itself is not watched.
                            chunks.next().await.map(|chunk| (chunk, chunks))
                        }
                    }));
                let own = context_of(Cancellation::new());
                let written = self.inner.write(&own, path, watching_before_asking).await?;
                x_ports::files::effects::report_file_written(context, path, written.bytes);

                Ok(written)
            }
            FilesFault::WritesANewTargetInPlace => {
                // Only a target that is not there is written in place; the rest is the port's.
                if self.inner.get(path).is_some() || path.is_empty() || path.contains('\0') {
                    return self.inner.write(context, path, chunks).await;
                }

                let mut written = Vec::new();
                loop {
                    if context.cancellation().is_cancelled() {
                        self.inner.remove(path);

                        return Err(Failure::cancelled());
                    }
                    let chunk = context
                        .until_cancelled(async { chunks.next().await.transpose() })
                        .await;
                    match chunk {
                        Ok(Some(chunk)) => {
                            written.extend(chunk);
                            self.inner.put(path, written.clone());
                        }
                        Ok(None) => break,
                        Err(failure) => {
                            self.inner.remove(path);

                            return Err(failure);
                        }
                    }
                }
                self.inner.put(path, written.clone());
                let bytes = written.len() as u64;
                x_ports::files::effects::report_file_written(context, path, bytes);

                Ok(FileWritten { bytes })
            }
            FilesFault::MovesTheOldTargetAside => {
                let old = self.inner.get(path);
                if let Some(old) = &old {
                    self.inner.put(&format!("{path}.old"), old.clone());
                    self.inner.remove(path);
                }
                let outcome = self.inner.write(context, path, chunks).await;
                if let Some(old) = old {
                    self.inner.remove(&format!("{path}.old"));
                    if outcome.is_err() {
                        self.inner.put(path, old);
                    }
                }

                outcome
            }
            _ => self.inner.write(context, path, chunks).await,
        }
    }
}

fn context_of(cancellation: Cancellation) -> CallContext {
    CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation,
    })
}

struct FaultyFilesUnderTest {
    fault: FilesFault,
    files: SubstituteFiles,
}

impl FilesUnderTest for FaultyFilesUnderTest {
    fn files(&mut self) -> Rc<dyn Files> {
        self.files = SubstituteFiles::new();

        Rc::new(FaultyFiles {
            fault: self.fault,
            inner: self.files.clone(),
        })
    }

    fn path(&mut self, name: &str) -> String {
        name.to_owned()
    }

    fn storage(&mut self) -> Storage {
        let files = self.files.clone();

        Rc::new(move || files.stored())
    }
}

/// A files port that breaks a promise fails the suite, and names the promises it broke.
#[scenario]
async fn a_files_port_that_breaks_a_promise_fails_the_suite() {
    for (fault, promises) in [
        (
            FilesFault::DropsTheLastChunkOfARead,
            &[
                "every_byte_value_is_written_and_read_back_exactly",
                "chunks_of_any_size_are_read_back_in_chunks_of_at_most_the_bound",
                "every_chunk_of_a_read_but_the_last_is_a_full_chunk",
                "a_large_file_is_read_back_exactly_in_chunks",
                "a_write_replaces_the_target_whole",
                "a_failed_write_leaves_the_target_as_it_was",
                "a_cancelled_write_leaves_the_target_as_it_was",
            ][..],
        ),
        (
            FilesFault::OneChunkForAWholeRead,
            &[
                "chunks_of_any_size_are_read_back_in_chunks_of_at_most_the_bound",
                "every_chunk_of_a_read_but_the_last_is_a_full_chunk",
                "a_large_file_is_read_back_exactly_in_chunks",
                "a_failed_write_leaves_the_target_as_it_was",
            ][..],
        ),
        (
            FilesFault::ReadsAMissingFileAsEmpty,
            &["a_missing_file_is_file_not_found"][..],
        ),
        (
            FilesFault::HoldsTheWholeWriteInMemory,
            &[
                "a_large_write_reaches_storage_as_it_is_pulled",
                "a_cancelled_write_leaves_the_target_as_it_was",
                "an_invalid_path_is_refused",
            ][..],
        ),
        (
            FilesFault::WritesInPlace,
            &[
                "a_large_write_reaches_storage_as_it_is_pulled",
                "a_failed_write_leaves_the_target_as_it_was",
                "a_cancelled_write_leaves_the_target_as_it_was",
                "an_invalid_path_is_refused",
            ][..],
        ),
        (
            FilesFault::LeavesItsTemporaryBehind,
            &[
                "a_large_write_reaches_storage_as_it_is_pulled",
                "a_failed_write_leaves_the_target_as_it_was",
                "a_cancelled_write_leaves_the_target_as_it_was",
                "an_invalid_path_is_refused",
            ][..],
        ),
        (
            FilesFault::IgnoresTheCancellation,
            &["a_cancelled_write_leaves_the_target_as_it_was"][..],
        ),
        (
            FilesFault::ForgetsTheEffect,
            &["a_write_reports_its_effect_once"][..],
        ),
        (
            FilesFault::WaitsForAChunkWithoutWatchingTheCancellation,
            &["a_cancelled_write_leaves_the_target_as_it_was"][..],
        ),
        (
            FilesFault::GivesShortChunks,
            &["every_chunk_of_a_read_but_the_last_is_a_full_chunk"][..],
        ),
        (
            FilesFault::WritesANewTargetInPlace,
            &["a_write_leaves_the_target_as_it_was_until_it_is_whole"][..],
        ),
        (
            FilesFault::MovesTheOldTargetAside,
            &["a_write_leaves_the_target_as_it_was_until_it_is_whole"][..],
        ),
    ] {
        let broken = check_files(&mut FaultyFilesUnderTest {
            fault,
            files: SubstituteFiles::new(),
        })
        .await
        .expect_err("the suite passed a broken files port");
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
