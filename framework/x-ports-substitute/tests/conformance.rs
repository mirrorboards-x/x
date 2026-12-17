//! The substitute ports pass the conformance suites of their ports (decision X-18), natively and
//! as WASM from this one source: `bin/test-scenarios.sh framework/x-ports-substitute conformance`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use aura_chain_sdk::aura::keys::v1::{EpochKeyResponse, SecretUploadReceipt, ServiceKeysReceipt};
use futures::{Sink, Stream, StreamExt as _};
use x_core::{CallContext, CallContextOptions, Cancellation, Failure, KeyLabel};
use x_ports::clock::Clock;
use x_ports::clock::UnixTime;
use x_ports::connection::effects::report_connection_opened;
use x_ports::connection::{
    Connection, ConnectionChunks, ConnectionRead, ConnectionRequest, ConnectionSender,
    OpenConnection, OpeningAnswer,
};
use x_ports::data_keys::{BucketId, DataKeyId, Epoch};
use x_ports::files::failures::{FILE_NOT_FOUND, FILE_NOT_REGULAR, FILE_OFFSET_INVALID};
use x_ports::files::{
    FileChunks, FileEntry, FileKind, FileStat, FileWritten, Files, FilesRead, PART_SUFFIX, part_of,
};
use x_ports::network::{HttpAnswer, Network};
use x_ports::randomness::Randomness;
use x_ports::randomness::failures::RANDOMNESS_FAILED;
use x_ports::signer::bucket_keys::{EpochRecord, PREVIOUS_LENGTH, WrappedKey};
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyInfo, OpenedAnswer, Signer, SignerRead, SignsFor,
};
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::connection::{
    ANSWER_HEADER, ANSWER_LIMIT, ANSWER_VALUE, CONNECT_LIMIT, ConnectionUnderTest, IDLE_LIMIT,
    OPENING_HEADER, Observed, Pauses, TestEndpoint as ConnectionEndpoint, check_connection,
};
use x_ports_conformance::files::{FilesUnderTest, Modes, Storage, check_files};
use x_ports_conformance::key_service::{KeyServiceUnderTest, check_key_service};
use x_ports_conformance::network::{NetworkUnderTest, ReceivedCall, TestEndpoint, check_network};
use x_ports_conformance::randomness::{RandomnessUnderTest, check_randomness};
use x_ports_conformance::signer::{OpeningCase, SignerUnderTest, check_signer};
use x_ports_substitute::connection::{SubstituteGateway, SubstituteLimits};
use x_ports_substitute::key_service::{Behaviour, FakeKeyService, Route};
use x_ports_substitute::network::ServerAnswer;
use x_ports_substitute::signer::{ScriptedOpening, StubKeyCheck};
use x_ports_substitute::{
    SeededRandomness, SteeredClock, SubstituteConnection, SubstituteFiles, SubstituteNetwork,
    SubstituteSigner,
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

    fn path_in(&mut self, directory: &str, name: &str) -> String {
        format!("{directory}/{name}")
    }

    fn make_directory(&mut self, path: &str) {
        self.files.make_directory(path);
    }

    fn make_link(&mut self, path: &str, target: &str) {
        self.files.make_link(path, target);
    }

    /// The substitute keeps no modes: it holds bytes, kinds and times.
    fn set_mode(&mut self, _path: &str, _mode: u32) -> bool {
        false
    }

    fn modes(&mut self) -> Modes {
        Rc::new(|_| None)
    }

    fn now(&mut self) -> UnixTime {
        self.files.clock().now()
    }

    fn pass_time(&mut self) {
        self.files.clock().advance(Duration::from_secs(1));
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
    /// A read from an offset that cuts the chunks of the whole file, so the first is short and
    /// the rest are not the chunks from the offset.
    ReadFromKeepsTheChunksOfTheWholeFile,
    /// A read from an offset past the end that gives an empty file.
    ReadFromAcceptsAnOffsetPastTheEnd,
    /// A list that sorts the names by their letters, not by their bytes.
    ListsCaselessly,
    /// A list that goes down into the directories it lists.
    ListsRecursively,
    /// A list that gives no sizes.
    ListsNoSizes,
    /// A stat that follows a link and tells what it points at.
    StatFollowsLinks,
    /// A stat and a list that give no time of change.
    GivesNoTimeOfChange,
    /// A write from an offset that appends at the end of the part, cutting nothing.
    WriteFromCutsNothing,
    /// A write from an offset that keeps the chunks until it has all of them.
    WriteFromKeepsTheChunksInMemory,
    /// A write from an offset past the end that fills the gap with zeros.
    WriteFromFillsTheGap,
    /// A write from an offset to any path, the target included.
    WriteFromTakesAnyPath,
    /// A write from an offset that does not report its effect.
    WriteFromForgetsTheEffect,
    /// A write from an offset that reports an effect also when it changed nothing.
    WriteFromReportsAChangeOfNothing,
    /// A write from an offset that does not report a cut.
    WriteFromIsSilentOnACut,
    /// A promote of any file onto any target.
    PromoteTakesAnyPair,
    /// A promote that copies the part into the target, a piece at a time.
    PromoteCopiesInPlace,
    /// A promote that leaves the part file where it was.
    PromoteLeavesThePart,
    /// A promote that does not report its effect.
    PromoteForgetsTheEffect,
    /// A remove that leaves an empty file where the file was.
    RemoveLeavesAnEmptyFile,
    /// A remove that does not report its effect.
    RemoveForgetsTheEffect,
    /// A remove of a path with nothing that succeeds.
    RemoveOfAMissingPathSucceeds,
    /// A remove of a directory that succeeds and removes nothing.
    RemoveOfADirectorySucceeds,
    /// A remove that does not look at the call's cancellation.
    RemoveIgnoresTheCancellation,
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

    async fn read_from(&self, path: &str, offset: u64) -> Result<FileChunks, Failure> {
        match self.fault {
            FilesFault::ReadFromKeepsTheChunksOfTheWholeFile => {
                // The refusals are the port's own; the chunks are cut at the file's multiples.
                let _refusals_only = self.inner.read_from(path, offset).await?;
                let mut skipped = 0_u64;
                let mut pieces = Vec::new();
                let mut whole = self.inner.read(path).await?;
                while let Some(chunk) = whole.next().await {
                    let chunk = chunk?;
                    let cut = offset.saturating_sub(skipped).min(chunk.len() as u64) as usize;
                    skipped += chunk.len() as u64;
                    if cut < chunk.len() {
                        pieces.push(Ok(chunk[cut..].to_vec()));
                    }
                }

                Ok(Box::pin(futures::stream::iter(pieces)))
            }
            FilesFault::ReadFromAcceptsAnOffsetPastTheEnd => {
                match self.inner.read_from(path, offset).await {
                    Err(failure) if failure.code == FILE_OFFSET_INVALID.code => {
                        Ok(Box::pin(futures::stream::empty()))
                    }
                    outcome => outcome,
                }
            }
            _ => self.inner.read_from(path, offset).await,
        }
    }

    async fn stat(&self, path: &str) -> Result<FileStat, Failure> {
        let mut stat = self.inner.stat(path).await?;
        match self.fault {
            FilesFault::StatFollowsLinks if stat.kind == FileKind::Other => {
                let mut size = 0;
                let mut chunks = self.inner.read(path).await?;
                while let Some(chunk) = chunks.next().await {
                    size += chunk?.len() as u64;
                }

                stat.kind = FileKind::File;
                stat.size = size;
            }
            FilesFault::GivesNoTimeOfChange => {
                stat.modified = UnixTime {
                    seconds: 0,
                    nanoseconds: 0,
                }
            }
            _ => {}
        }

        Ok(stat)
    }

    async fn list(&self, directory: &str) -> Result<Vec<FileEntry>, Failure> {
        let mut entries = self.inner.list(directory).await?;
        match self.fault {
            FilesFault::ListsCaselessly => {
                entries.sort_by_key(|entry| entry.name.to_lowercase());
            }
            FilesFault::ListsRecursively => {
                let mut deeper = Vec::new();
                for entry in entries
                    .iter()
                    .filter(|e| e.stat.kind == FileKind::Directory)
                {
                    for inner in self
                        .inner
                        .list(&format!("{directory}/{}", entry.name))
                        .await?
                    {
                        deeper.push(FileEntry {
                            name: format!("{}/{}", entry.name, inner.name),
                            stat: inner.stat,
                        });
                    }
                }
                entries.extend(deeper);
                entries.sort_by(|left, right| left.name.cmp(&right.name));
            }
            FilesFault::ListsNoSizes => {
                for entry in &mut entries {
                    entry.stat.size = 0;
                }
            }
            FilesFault::GivesNoTimeOfChange => {
                for entry in &mut entries {
                    entry.stat.modified = UnixTime {
                        seconds: 0,
                        nanoseconds: 0,
                    };
                }
            }
            _ => {}
        }

        Ok(entries)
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
                        self.inner.take_away(path);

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
                            self.inner.take_away(path);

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
                    self.inner.take_away(path);
                }
                let outcome = self.inner.write(context, path, chunks).await;
                if let Some(old) = old {
                    self.inner.take_away(&format!("{path}.old"));
                    if outcome.is_err() {
                        self.inner.put(path, old);
                    }
                }

                outcome
            }
            _ => self.inner.write(context, path, chunks).await,
        }
    }

    async fn write_from(
        &self,
        context: &CallContext,
        part: &str,
        offset: u64,
        mut chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        match self.fault {
            FilesFault::WriteFromCutsNothing => {
                let length = match self.inner.stat(part).await {
                    Ok(stat) => stat.size,
                    Err(_) => 0,
                };

                self.inner
                    .write_from(context, part, length.max(offset.min(length)), chunks)
                    .await
            }
            FilesFault::WriteFromKeepsTheChunksInMemory => {
                let mut held = Vec::new();
                while let Some(chunk) = chunks.next().await {
                    held.extend(chunk?);
                }

                self.inner
                    .write_from(
                        context,
                        part,
                        offset,
                        Box::pin(futures::stream::iter([Ok(held)])),
                    )
                    .await
            }
            FilesFault::WriteFromFillsTheGap => {
                let length = self.inner.get(part).map_or(0, |held| held.len() as u64);
                if offset > length && !part.is_empty() && part.ends_with(PART_SUFFIX) {
                    self.inner.put(part, vec![0; offset as usize]);
                }

                self.inner.write_from(context, part, offset, chunks).await
            }
            FilesFault::WriteFromTakesAnyPath => {
                if part.ends_with(PART_SUFFIX) && part.len() > PART_SUFFIX.len() {
                    return self.inner.write_from(context, part, offset, chunks).await;
                }

                let mut held = Vec::new();
                while let Some(chunk) = chunks.next().await {
                    held.extend(chunk?);
                }
                let bytes = held.len() as u64;
                self.inner.put(part, held);
                x_ports::files::effects::report_file_written(context, part, bytes);

                Ok(FileWritten { bytes })
            }
            FilesFault::WriteFromReportsAChangeOfNothing => {
                let reported = context.effects().len();
                let written = self.inner.write_from(context, part, offset, chunks).await?;
                if context.effects().len() == reported {
                    x_ports::files::effects::report_file_written(context, part, written.bytes);
                }

                Ok(written)
            }
            FilesFault::WriteFromIsSilentOnACut => {
                let cuts = self
                    .inner
                    .get(part)
                    .is_some_and(|held| held.len() as u64 > offset);
                let own = context_of(context.cancellation().clone());

                match cuts {
                    true => self.inner.write_from(&own, part, offset, chunks).await,
                    false => self.inner.write_from(context, part, offset, chunks).await,
                }
            }
            FilesFault::WriteFromForgetsTheEffect => {
                let own = context_of(context.cancellation().clone());

                self.inner.write_from(&own, part, offset, chunks).await
            }
            _ => self.inner.write_from(context, part, offset, chunks).await,
        }
    }

    async fn promote(
        &self,
        context: &CallContext,
        part: &str,
        target: &str,
    ) -> Result<FileWritten, Failure> {
        match self.fault {
            FilesFault::PromoteTakesAnyPair => {
                if part == part_of(target) || part.is_empty() || target.is_empty() {
                    return self.inner.promote(context, part, target).await;
                }
                let Some(held) = self.inner.get(part) else {
                    return self.inner.promote(context, part, target).await;
                };
                let bytes = held.len() as u64;
                self.inner.put(target, held);
                self.inner.take_away(part);
                x_ports::files::effects::report_file_written(context, target, bytes);

                Ok(FileWritten { bytes })
            }
            FilesFault::PromoteCopiesInPlace => {
                x_ports::files::checked_promotion(part, target)?;
                let held = self.inner.get(part).ok_or_else(|| {
                    FILE_NOT_FOUND.failure(format!("no part file lies at {part:?}"))
                })?;
                self.inner.put(target, Vec::new());
                yield_now().await;
                self.inner.put(target, held[..held.len() / 2].to_vec());
                yield_now().await;
                self.inner.put(target, held.clone());
                self.inner.take_away(part);
                let bytes = held.len() as u64;
                x_ports::files::effects::report_file_written(context, target, bytes);

                Ok(FileWritten { bytes })
            }
            FilesFault::PromoteLeavesThePart => {
                let held = self.inner.get(part);
                let written = self.inner.promote(context, part, target).await?;
                if let Some(held) = held {
                    self.inner.put(part, held);
                }

                Ok(written)
            }
            FilesFault::PromoteForgetsTheEffect => {
                let own = context_of(context.cancellation().clone());

                self.inner.promote(&own, part, target).await
            }
            _ => self.inner.promote(context, part, target).await,
        }
    }

    async fn remove(&self, context: &CallContext, path: &str) -> Result<(), Failure> {
        match self.fault {
            FilesFault::RemoveLeavesAnEmptyFile => {
                self.inner.remove(context, path).await?;
                self.inner.put(path, Vec::new());

                Ok(())
            }
            FilesFault::RemoveForgetsTheEffect => {
                let own = context_of(context.cancellation().clone());

                self.inner.remove(&own, path).await
            }
            FilesFault::RemoveOfAMissingPathSucceeds => {
                match self.inner.remove(context, path).await {
                    Err(failure) if failure.code == FILE_NOT_FOUND.code => Ok(()),
                    outcome => outcome,
                }
            }
            FilesFault::RemoveOfADirectorySucceeds => {
                match self.inner.remove(context, path).await {
                    Err(failure) if failure.code == FILE_NOT_REGULAR.code => Ok(()),
                    outcome => outcome,
                }
            }
            FilesFault::RemoveIgnoresTheCancellation => {
                // The inner port gets a context that is never cancelled; the effect is kept.
                let own = context_of(Cancellation::new());
                self.inner.remove(&own, path).await?;
                x_ports::files::effects::report_file_removed(context, path);

                Ok(())
            }
            _ => self.inner.remove(context, path).await,
        }
    }
}

/// Gives the other future of a join its turn once.
async fn yield_now() {
    let mut yielded = false;
    futures::future::poll_fn(|task| {
        if yielded {
            return std::task::Poll::Ready(());
        }
        yielded = true;
        task.waker().wake_by_ref();

        std::task::Poll::Pending
    })
    .await;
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

    fn path_in(&mut self, directory: &str, name: &str) -> String {
        format!("{directory}/{name}")
    }

    fn make_directory(&mut self, path: &str) {
        self.files.make_directory(path);
    }

    fn make_link(&mut self, path: &str, target: &str) {
        self.files.make_link(path, target);
    }

    fn set_mode(&mut self, _path: &str, _mode: u32) -> bool {
        false
    }

    fn modes(&mut self) -> Modes {
        Rc::new(|_| None)
    }

    fn now(&mut self) -> UnixTime {
        self.files.clock().now()
    }

    fn pass_time(&mut self) {
        self.files.clock().advance(Duration::from_secs(1));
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
                "a_read_from_an_offset_is_the_tail_of_a_full_read_in_full_chunks",
                "a_stat_tells_the_kind_the_size_and_the_time_and_follows_no_link",
                "a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled",
                "a_write_from_past_the_end_of_the_part_is_refused",
                "a_write_from_that_ends_early_keeps_the_chunks_it_stored",
                "write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target",
                "a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all",
                "a_remove_takes_a_file_away_and_reports_its_effect",
                "a_remove_takes_a_link_away_and_not_what_it_points_at",
                "a_remove_refuses_a_directory_a_missing_path_and_a_path_that_is_none",
                "a_remove_of_a_cancelled_call_removes_nothing",
                "a_write_and_a_promote_over_a_link_replace_it_and_never_write_through_it",
            ][..],
        ),
        (
            FilesFault::OneChunkForAWholeRead,
            &[
                "chunks_of_any_size_are_read_back_in_chunks_of_at_most_the_bound",
                "every_chunk_of_a_read_but_the_last_is_a_full_chunk",
                "a_large_file_is_read_back_exactly_in_chunks",
                "a_failed_write_leaves_the_target_as_it_was",
                "a_read_from_an_offset_is_the_tail_of_a_full_read_in_full_chunks",
                "a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled",
                "a_write_from_that_ends_early_keeps_the_chunks_it_stored",
                "a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all",
            ][..],
        ),
        (
            FilesFault::ReadsAMissingFileAsEmpty,
            &[
                "a_missing_file_is_file_not_found",
                "write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target",
                "a_remove_takes_a_file_away_and_reports_its_effect",
                "a_write_and_a_promote_over_a_link_replace_it_and_never_write_through_it",
            ][..],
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
            &[
                "every_chunk_of_a_read_but_the_last_is_a_full_chunk",
                "a_read_from_an_offset_is_the_tail_of_a_full_read_in_full_chunks",
            ][..],
        ),
        (
            FilesFault::WritesANewTargetInPlace,
            &["a_write_leaves_the_target_as_it_was_until_it_is_whole"][..],
        ),
        (
            FilesFault::MovesTheOldTargetAside,
            &["a_write_leaves_the_target_as_it_was_until_it_is_whole"][..],
        ),
        (
            FilesFault::ReadFromKeepsTheChunksOfTheWholeFile,
            &["a_read_from_an_offset_is_the_tail_of_a_full_read_in_full_chunks"][..],
        ),
        (
            FilesFault::ReadFromAcceptsAnOffsetPastTheEnd,
            &["an_offset_past_the_end_of_a_read_is_refused"][..],
        ),
        (
            FilesFault::ListsCaselessly,
            &["a_list_is_sorted_bytewise_and_not_recursive_with_kind_size_and_time"][..],
        ),
        (
            FilesFault::ListsRecursively,
            &["a_list_is_sorted_bytewise_and_not_recursive_with_kind_size_and_time"][..],
        ),
        (
            FilesFault::ListsNoSizes,
            &["a_list_is_sorted_bytewise_and_not_recursive_with_kind_size_and_time"][..],
        ),
        (
            FilesFault::StatFollowsLinks,
            &["a_stat_tells_the_kind_the_size_and_the_time_and_follows_no_link"][..],
        ),
        (
            FilesFault::GivesNoTimeOfChange,
            &["a_stat_tells_the_kind_the_size_and_the_time_and_follows_no_link"][..],
        ),
        (
            FilesFault::WriteFromCutsNothing,
            &[
                "a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled",
                "a_write_from_past_the_end_of_the_part_is_refused",
                "a_write_from_that_ends_early_keeps_the_chunks_it_stored",
            ][..],
        ),
        (
            FilesFault::WriteFromKeepsTheChunksInMemory,
            &[
                "an_invalid_path_is_refused",
                "a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled",
                "a_write_from_past_the_end_of_the_part_is_refused",
                "a_write_from_that_ends_early_keeps_the_chunks_it_stored",
                "write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target",
                "a_write_and_a_promote_over_a_link_replace_it_and_never_write_through_it",
            ][..],
        ),
        (
            FilesFault::WriteFromFillsTheGap,
            &["a_write_from_past_the_end_of_the_part_is_refused"][..],
        ),
        (
            FilesFault::WriteFromTakesAnyPath,
            &[
                "an_invalid_path_is_refused",
                "write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target",
            ][..],
        ),
        (
            FilesFault::WriteFromForgetsTheEffect,
            &[
                "a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled",
                "a_write_from_that_ends_early_keeps_the_chunks_it_stored",
            ][..],
        ),
        (
            FilesFault::WriteFromReportsAChangeOfNothing,
            &["a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled"][..],
        ),
        (
            FilesFault::WriteFromIsSilentOnACut,
            &[
                "a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled",
                "a_write_from_that_ends_early_keeps_the_chunks_it_stored",
            ][..],
        ),
        (
            FilesFault::PromoteTakesAnyPair,
            &["write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target"][..],
        ),
        (
            FilesFault::PromoteCopiesInPlace,
            &[
                "a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all",
                "a_write_and_a_promote_over_a_link_replace_it_and_never_write_through_it",
            ][..],
        ),
        (
            FilesFault::PromoteLeavesThePart,
            &["a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all"][..],
        ),
        (
            FilesFault::PromoteForgetsTheEffect,
            &["a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all"][..],
        ),
        (
            FilesFault::RemoveLeavesAnEmptyFile,
            &[
                "a_remove_takes_a_file_away_and_reports_its_effect",
                "a_remove_takes_a_link_away_and_not_what_it_points_at",
            ][..],
        ),
        (
            FilesFault::RemoveForgetsTheEffect,
            &[
                "a_remove_takes_a_file_away_and_reports_its_effect",
                "a_remove_takes_a_link_away_and_not_what_it_points_at",
            ][..],
        ),
        (
            FilesFault::RemoveOfAMissingPathSucceeds,
            &[
                "a_remove_takes_a_file_away_and_reports_its_effect",
                "a_remove_refuses_a_directory_a_missing_path_and_a_path_that_is_none",
            ][..],
        ),
        (
            FilesFault::RemoveOfADirectorySucceeds,
            &["a_remove_refuses_a_directory_a_missing_path_and_a_path_that_is_none"][..],
        ),
        (
            FilesFault::RemoveIgnoresTheCancellation,
            &["a_remove_of_a_cancelled_call_removes_nothing"][..],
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

/// The bucket of the substitute signer's scripted opening.
const OPENED_BUCKET: u64 = 42;

/// The keys the substitute signer's script gives for the bucket, the current epoch first.
const SCRIPTED_KEYS: [(u64, [u8; 32]); 2] = [(2, [0x22; 32]), (1, [0x11; 32])];

/// The opening the substitute signer opens on `chain_id`, with the keys of [`SCRIPTED_KEYS`] and
/// records whose key checks are the substitute's.
fn scripted_case(chain_id: &str) -> OpeningCase {
    let bucket = BucketId::new(OPENED_BUCKET);
    let record = |epoch: u64, key: [u8; 32]| EpochRecord {
        epoch,
        key_check: StubKeyCheck::of(
            chain_id,
            DataKeyId::new(bucket, Epoch::new(epoch).unwrap()),
            &key,
        )
        .expect("a valid chain id"),
        previous_epoch: epoch - 1,
        previous: if epoch == 1 {
            Vec::new()
        } else {
            vec![7; PREVIOUS_LENGTH]
        },
    };

    OpeningCase {
        opening: BucketOpening {
            chain_id: chain_id.to_owned(),
            bucket,
            records: vec![record(1, [0x11; 32]), record(2, [0x22; 32])],
            wrapped_keys: vec![WrappedKey {
                enc: [3; 32],
                ciphertext: [4; 48],
                tag: [5; 16],
            }],
        },
        check: Rc::new(StubKeyCheck),
        epochs: vec![2, 1],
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
                .signing_for("alice", self.signs_for.clone())
                .opening(
                    BucketId::new(OPENED_BUCKET),
                    ScriptedOpening {
                        chain_id: self.chain_id(),
                        keys: SCRIPTED_KEYS.to_vec(),
                    },
                ),
        )
    }

    fn opening(&mut self) -> Option<OpeningCase> {
        Some(scripted_case(&self.chain_id()))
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

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        self.inner.open_bucket_keys(opening).await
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

/// The substitute connection under the connection suite: its servers are placed at made-up
/// addresses, and its time is a clock of its own that every pause steps forward.
struct SubstituteConnectionUnderTest {
    connection: SubstituteConnection,
    endpoints: usize,
    idle: Duration,
    certificates: Certificates,
}

impl SubstituteConnectionUnderTest {
    fn new() -> Self {
        Self {
            connection: Self::fresh(IDLE_LIMIT),
            endpoints: 0,
            idle: IDLE_LIMIT,
            certificates: Certificates::default(),
        }
    }

    fn fresh(idle: Duration) -> SubstituteConnection {
        SubstituteConnection::with_limits(SubstituteLimits {
            connect_timeout: CONNECT_LIMIT,
            answer_timeout: ANSWER_LIMIT,
            idle_timeout: idle,
        })
    }

    fn place(&mut self, gateway: SubstituteGateway) -> ConnectionRequest {
        let number = self.endpoints;
        self.endpoints += 1;
        let address = format!("https://gateway-{number}.test:15010/aura/mesh/v1/client-tunnels");
        let certificate = format!("the certificate of gateway {number}").into_bytes();
        self.connection.place(&address, &certificate, gateway);
        self.certificates
            .borrow_mut()
            .insert(address.clone(), certificate.clone());
        self.connection.answer_with(
            &address,
            vec![(ANSWER_HEADER.to_owned(), ANSWER_VALUE.to_owned())],
        );

        ConnectionRequest {
            address,
            headers: vec![(OPENING_HEADER.to_owned(), "the suite".to_owned())],
            pinned_certificate: certificate,
        }
    }
}

#[async_trait(?Send)]
impl ConnectionUnderTest for SubstituteConnectionUnderTest {
    fn connection(&mut self) -> Rc<dyn Connection> {
        self.connection = Self::fresh(self.idle);

        Rc::new(self.connection.clone())
    }

    async fn endpoint(&mut self, endpoint: ConnectionEndpoint) -> ConnectionRequest {
        self.place(match endpoint {
            ConnectionEndpoint::Echoes => SubstituteGateway::Echoes,
            ConnectionEndpoint::SendsThenCloses { bytes } => {
                SubstituteGateway::SendsThenCloses(bytes)
            }
            ConnectionEndpoint::SendsThenBreaks { bytes }
            | ConnectionEndpoint::SendsThenCutsShort { bytes } => {
                SubstituteGateway::SendsThenBreaks(bytes)
            }
            ConnectionEndpoint::Silent => SubstituteGateway::Silent,
            ConnectionEndpoint::Floods => SubstituteGateway::Floods,
            ConnectionEndpoint::Refuses {
                status,
                headers,
                body,
            } => SubstituteGateway::Refuses {
                status,
                headers,
                body,
            },
            ConnectionEndpoint::NeverAnswers => SubstituteGateway::NeverAnswers,
        })
    }

    async fn unreachable(&mut self) -> ConnectionRequest {
        ConnectionRequest {
            address: "https://nobody.test:15010/aura/mesh/v1/client-tunnels".to_owned(),
            headers: Vec::new(),
            pinned_certificate: b"nobody's certificate".to_vec(),
        }
    }

    async fn blackhole(&mut self) -> ConnectionRequest {
        self.place(SubstituteGateway::ConnectHangs)
    }

    async fn observed(&mut self, request: &ConnectionRequest) -> Observed {
        let seen = self.connection.observed(&request.address);

        Observed {
            openings: seen.openings,
            opening_headers: seen.opening_headers,
            sent_bytes: seen.sent_bytes,
            closed_by_client: seen.closed_by_client,
            closed_cleanly: seen.closed_cleanly,
            received_bytes: seen.received_bytes,
            method: seen.method,
        }
    }

    fn pauses(&mut self) -> Pauses {
        let connection = self.connection.clone();

        Rc::new(move |duration| {
            let connection = connection.clone();

            Box::pin(async move { connection.pass(duration).await })
        })
    }
}

#[scenario]
async fn the_substitute_connection_conforms() {
    check_connection(&mut SubstituteConnectionUnderTest::new())
        .await
        .unwrap();
}

/// How a broken connection port breaks its promises.
#[derive(Clone, Copy)]
enum ConnectionFault {
    /// Gives two chunks that are both ready in the other order.
    ReordersChunks,
    /// Holds each chunk back until the next, so the last one never comes.
    DropsTheLastChunk,
    /// Glues the chunks of a stream into one past the bound.
    GluesChunksPastTheBound,
    /// A connection that does not look at the call's cancellation.
    IgnoresTheCancellation,
    /// A sender that takes everything and holds it, whatever the server takes.
    BuffersWithoutBound,
    /// A changing connection that reports no effect.
    ForgetsTheEffect,
    /// A changing connection that reports its effect twice.
    ReportsTheEffectTwice,
    /// A changing opening that reports its effect when the server refused it.
    ReportsTheEffectOfARefusal,
    /// A connection that opens whatever certificate the server presents.
    IgnoresThePin,
    /// A stream that reads ahead of its reader without bound.
    ReadsAheadWithoutBound,
    /// A connection that never idles out.
    IgnoresIdle,
    /// A connection that stays open when the caller drops it.
    DoesNotCloseWhenDropped,
    /// A sender that keeps each chunk back until the next, and loses the last on a close.
    LosesTheLastChunkOnClose,
    /// A connection that says a refused connection timed out and a timeout is a refusal.
    SwapsUnreachableAndTimedOut,
    /// A connection that sends no headers with the opening and gives none of the answer's.
    DropsTheHeaders,
    /// A stream that ends as soon as a send met the server's close.
    EndsTheReaderWhenSendingEnds,
    /// An opening that gives the server's refusal as a failure, not as data.
    TurnsARefusalIntoAFailure,
    /// A refusal that comes without its headers.
    DropsTheRefusalHeaders,
}

struct FaultyConnection {
    fault: ConnectionFault,
    inner: SubstituteConnection,
    /// The certificate each placed server presents, by address: what a port that ignores the pin
    /// uses in place of the one it was given.
    certificates: Certificates,
}

type Certificates = Rc<std::cell::RefCell<std::collections::BTreeMap<String, Vec<u8>>>>;

/// Keeps what it holds alive when dropped: a connection nobody closes.
struct Leaks<T>(Option<T>);

impl<T> Drop for Leaks<T> {
    fn drop(&mut self) {
        std::mem::forget(self.0.take());
    }
}

impl<T: Stream + Unpin> Stream for Leaks<T> {
    type Item = T::Item;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<T::Item>> {
        match self.0.as_mut() {
            Some(inner) => inner.poll_next_unpin(task),
            None => std::task::Poll::Ready(None),
        }
    }
}

impl<T: Sink<Vec<u8>, Error = Failure> + Unpin> Sink<Vec<u8>> for Leaks<T> {
    type Error = Failure;

    fn poll_ready(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        Sink::poll_ready(std::pin::Pin::new(self.0.as_mut().expect("held")), task)
    }

    fn start_send(mut self: std::pin::Pin<&mut Self>, chunk: Vec<u8>) -> Result<(), Failure> {
        Sink::start_send(std::pin::Pin::new(self.0.as_mut().expect("held")), chunk)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        Sink::poll_flush(std::pin::Pin::new(self.0.as_mut().expect("held")), task)
    }

    fn poll_close(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        Sink::poll_close(std::pin::Pin::new(self.0.as_mut().expect("held")), task)
    }
}

/// A sender that tells, when a send fails, to the stream that goes with it.
struct Tells {
    inner: ConnectionSender,
    failed: Rc<std::cell::Cell<bool>>,
}

impl Sink<Vec<u8>> for Tells {
    type Error = Failure;

    fn poll_ready(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        let polled = Sink::poll_ready(self.inner.as_mut(), task);
        if matches!(polled, std::task::Poll::Ready(Err(_))) {
            self.failed.set(true);
        }

        polled
    }

    fn start_send(mut self: std::pin::Pin<&mut Self>, chunk: Vec<u8>) -> Result<(), Failure> {
        Sink::start_send(self.inner.as_mut(), chunk)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        Sink::poll_flush(self.inner.as_mut(), task)
    }

    fn poll_close(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        Sink::poll_close(self.inner.as_mut(), task)
    }
}

/// A stream that ends once `failed` says a send failed.
fn ending_when(failed: Rc<std::cell::Cell<bool>>, chunks: ConnectionChunks) -> ConnectionChunks {
    let mut chunks = chunks;

    Box::pin(futures::stream::poll_fn(move |task| {
        if failed.get() {
            return std::task::Poll::Ready(None);
        }

        chunks.poll_next_unpin(task)
    }))
}

/// A sender that holds each chunk until the next one comes, and drops the last on a close.
struct OneBehindSender {
    inner: ConnectionSender,
    held: Option<Vec<u8>>,
}

impl Sink<Vec<u8>> for OneBehindSender {
    type Error = Failure;

    fn poll_ready(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        Sink::poll_ready(self.inner.as_mut(), task)
    }

    fn start_send(mut self: std::pin::Pin<&mut Self>, chunk: Vec<u8>) -> Result<(), Failure> {
        if let Some(earlier) = self.held.replace(chunk) {
            Sink::start_send(self.inner.as_mut(), earlier)?;
        }

        Ok(())
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        Sink::poll_flush(self.inner.as_mut(), task)
    }

    fn poll_close(
        mut self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        self.held = None;

        Sink::poll_close(self.inner.as_mut(), task)
    }
}

/// A stream that has already read, at the opening, as much as the server gives.
fn reading_ahead(chunks: ConnectionChunks) -> ConnectionChunks {
    let mut chunks = chunks;
    let mut ahead = std::collections::VecDeque::new();
    let mut task = std::task::Context::from_waker(futures::task::noop_waker_ref());
    for _ in 0..200 {
        match chunks.poll_next_unpin(&mut task) {
            std::task::Poll::Ready(Some(chunk)) => ahead.push_back(chunk),
            _ => break,
        }
    }

    Box::pin(futures::stream::poll_fn(move |task| {
        match ahead.pop_front() {
            Some(chunk) => std::task::Poll::Ready(Some(chunk)),
            None => chunks.poll_next_unpin(task),
        }
    }))
}

/// A stream that gives two chunks that are both ready in the other order.
fn swapping(chunks: ConnectionChunks) -> ConnectionChunks {
    let mut chunks = chunks;
    let mut held: Option<Vec<u8>> = None;

    Box::pin(futures::stream::poll_fn(move |task| {
        use std::task::Poll;

        if let Some(held) = held.take() {
            return Poll::Ready(Some(Ok(held)));
        }
        let first = match chunks.poll_next_unpin(task) {
            Poll::Ready(Some(Ok(first))) => first,
            other => return other,
        };
        match chunks.poll_next_unpin(task) {
            Poll::Ready(Some(Ok(second))) => {
                held = Some(first);

                Poll::Ready(Some(Ok(second)))
            }
            _ => Poll::Ready(Some(Ok(first))),
        }
    }))
}

/// A stream that gives each chunk only when the next has come.
fn one_behind(chunks: ConnectionChunks) -> ConnectionChunks {
    let mut chunks = chunks;
    let mut held: Option<Vec<u8>> = None;

    Box::pin(futures::stream::poll_fn(move |task| {
        use std::task::Poll;

        loop {
            match chunks.poll_next_unpin(task) {
                Poll::Ready(Some(Ok(chunk))) => {
                    if let Some(earlier) = held.replace(chunk) {
                        return Poll::Ready(Some(Ok(earlier)));
                    }
                }
                Poll::Ready(Some(Err(failure))) => return Poll::Ready(Some(Err(failure))),
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
    }))
}

/// A stream whose chunks are glued together as far as they have come.
fn glued(chunks: ConnectionChunks) -> ConnectionChunks {
    let mut chunks = chunks;

    Box::pin(futures::stream::poll_fn(move |task| {
        use std::task::Poll;

        let mut gathered = match chunks.poll_next_unpin(task) {
            Poll::Ready(Some(Ok(first))) => first,
            other => return other,
        };
        // A few chunks at most: a server that never stops sending has no end to glue to.
        for _ in 0..3 {
            match chunks.poll_next_unpin(task) {
                Poll::Ready(Some(Ok(more))) => gathered.extend_from_slice(&more),
                _ => break,
            }
        }

        Poll::Ready(Some(Ok(gathered)))
    }))
}

/// What a sender that takes everything holds: the real sender, and the chunks the server has
/// not taken.
struct Held {
    inner: ConnectionSender,
    queue: std::collections::VecDeque<Vec<u8>>,
}

impl Held {
    /// Gives the server what it takes of the queue.
    fn forward(&mut self, task: &mut std::task::Context<'_>) {
        while let Some(chunk) = self.queue.pop_front() {
            if Sink::poll_ready(self.inner.as_mut(), task).is_pending() {
                self.queue.push_front(chunk);
                return;
            }
            let _ = Sink::start_send(self.inner.as_mut(), chunk);
        }
    }
}

/// A sender that is always ready, and keeps what the server has not taken in a queue.
struct Unbounded {
    held: Rc<std::cell::RefCell<Held>>,
}

impl Sink<Vec<u8>> for Unbounded {
    type Error = Failure;

    fn poll_ready(
        self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        self.held.borrow_mut().forward(task);

        std::task::Poll::Ready(Ok(()))
    }

    fn start_send(self: std::pin::Pin<&mut Self>, chunk: Vec<u8>) -> Result<(), Failure> {
        self.held.borrow_mut().queue.push_back(chunk);

        Ok(())
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        self.held.borrow_mut().forward(task);

        std::task::Poll::Ready(Ok(()))
    }

    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        task: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Failure>> {
        let mut held = self.held.borrow_mut();
        held.forward(task);

        Sink::poll_close(held.inner.as_mut(), task)
    }
}

/// The chunks of a connection whose sender holds without bound: the server's queue empties as
/// they are read, so the held chunks go on to it as it takes them.
fn forwarding_while_read(
    held: Rc<std::cell::RefCell<Held>>,
    chunks: ConnectionChunks,
) -> ConnectionChunks {
    let mut chunks = chunks;

    Box::pin(futures::stream::poll_fn(move |task| {
        held.borrow_mut().forward(task);

        chunks.poll_next_unpin(task)
    }))
}

impl FaultyConnection {
    fn through_the_fault(&self, answer: OpeningAnswer) -> Result<OpeningAnswer, Failure> {
        let open = match (self.fault, answer) {
            (ConnectionFault::TurnsARefusalIntoAFailure, OpeningAnswer::Refused(refusal)) => {
                return Err(Failure::new(
                    x_core::ErrorKind::BadGateway,
                    "connection_refused",
                    format!("the server answered the opening with {}", refusal.status),
                ));
            }
            (ConnectionFault::DropsTheRefusalHeaders, OpeningAnswer::Refused(mut refusal)) => {
                refusal.headers.clear();

                return Ok(OpeningAnswer::Refused(refusal));
            }
            (_, OpeningAnswer::Opened(open)) => open,
            (_, refused) => return Ok(refused),
        };
        let OpenConnection {
            answer_headers,
            sender,
            chunks,
        } = open;

        Ok(OpeningAnswer::Opened(match self.fault {
            ConnectionFault::ReordersChunks => OpenConnection {
                answer_headers,
                sender,
                chunks: swapping(chunks),
            },
            ConnectionFault::DropsTheLastChunk => OpenConnection {
                answer_headers,
                sender,
                chunks: one_behind(chunks),
            },
            ConnectionFault::GluesChunksPastTheBound => OpenConnection {
                answer_headers,
                sender,
                chunks: glued(chunks),
            },
            ConnectionFault::ReadsAheadWithoutBound => OpenConnection {
                answer_headers,
                sender,
                chunks: reading_ahead(chunks),
            },
            ConnectionFault::LosesTheLastChunkOnClose => OpenConnection {
                answer_headers,
                sender: Box::pin(OneBehindSender {
                    inner: sender,
                    held: None,
                }),
                chunks,
            },
            ConnectionFault::DropsTheHeaders => OpenConnection {
                answer_headers: Vec::new(),
                sender,
                chunks,
            },
            ConnectionFault::EndsTheReaderWhenSendingEnds => {
                let failed = Rc::new(std::cell::Cell::new(false));

                OpenConnection {
                    answer_headers,
                    sender: Box::pin(Tells {
                        inner: sender,
                        failed: failed.clone(),
                    }),
                    chunks: ending_when(failed, chunks),
                }
            }
            ConnectionFault::DoesNotCloseWhenDropped => OpenConnection {
                answer_headers,
                sender: Box::pin(Leaks(Some(sender))),
                chunks: Box::pin(Leaks(Some(chunks))),
            },
            ConnectionFault::BuffersWithoutBound => {
                let held = Rc::new(std::cell::RefCell::new(Held {
                    inner: sender,
                    queue: std::collections::VecDeque::new(),
                }));

                OpenConnection {
                    answer_headers,
                    sender: Box::pin(Unbounded { held: held.clone() }),
                    chunks: forwarding_while_read(held, chunks),
                }
            }
            _ => OpenConnection {
                answer_headers,
                sender,
                chunks,
            },
        }))
    }

    /// The request as the port under the fault sends it: with the pin it was given, or with the
    /// server's own certificate when it ignores the pin.
    fn request_under_the_fault(&self, mut request: ConnectionRequest) -> ConnectionRequest {
        if matches!(self.fault, ConnectionFault::DropsTheHeaders) {
            request.headers.clear();
        }
        let ignores_the_pin = matches!(self.fault, ConnectionFault::IgnoresThePin);
        if let Some(certificate) = self
            .certificates
            .borrow()
            .get(&request.address)
            .filter(|_| ignores_the_pin)
        {
            request.pinned_certificate = certificate.clone();
        }

        request
    }

    /// The answer as the port under the fault gives it: its failures, then its connection.
    fn answer_under_the_fault(
        &self,
        answer: Result<OpeningAnswer, Failure>,
    ) -> Result<OpeningAnswer, Failure> {
        let answer = match (self.fault, answer) {
            (ConnectionFault::SwapsUnreachableAndTimedOut, Err(failure)) => {
                let code = if failure.code == "connection_unreachable" {
                    "connection_timed_out"
                } else if failure.code == "connection_timed_out" {
                    "connection_unreachable"
                } else {
                    return Err(failure);
                };

                return Err(Failure::new(failure.kind, code, failure.message));
            }
            (_, answer) => answer?,
        };

        self.through_the_fault(answer)
    }

    /// Opens on the inner connection with a call of its own that nothing cancels, and hands the
    /// effects it reported on to `context`, so the fault is only the cancellation.
    async fn open_deaf(
        &self,
        context: &CallContext,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        let deaf = context_of(Cancellation::new());
        let answer = self.inner.open_changing(&deaf, request).await;
        for effect in deaf.effects() {
            context.report_effect(effect);
        }

        answer
    }
}

#[async_trait(?Send)]
impl ConnectionRead for FaultyConnection {
    async fn open_reading(
        &self,
        cancellation: &Cancellation,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        let request = self.request_under_the_fault(request);
        let answer = match self.fault {
            ConnectionFault::IgnoresTheCancellation => {
                self.inner.open_reading(&Cancellation::new(), request).await
            }
            _ => self.inner.open_reading(cancellation, request).await,
        };

        self.answer_under_the_fault(answer)
    }
}

#[async_trait(?Send)]
impl Connection for FaultyConnection {
    async fn open_changing(
        &self,
        context: &CallContext,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        let request = self.request_under_the_fault(request);
        let answer = match self.fault {
            ConnectionFault::IgnoresTheCancellation => self.open_deaf(context, request).await,
            ConnectionFault::ForgetsTheEffect => {
                self.inner
                    .open_reading(context.cancellation(), request)
                    .await
            }
            ConnectionFault::ReportsTheEffectTwice => {
                let answer = self.inner.open_changing(context, request.clone()).await;
                report_connection_opened(context, &request.address);

                answer
            }
            ConnectionFault::ReportsTheEffectOfARefusal => {
                let answer = self.inner.open_changing(context, request.clone()).await;
                if matches!(answer, Ok(OpeningAnswer::Refused(_))) {
                    report_connection_opened(context, &request.address);
                }

                answer
            }
            _ => self.inner.open_changing(context, request).await,
        };

        self.answer_under_the_fault(answer)
    }
}

struct FaultyConnectionUnderTest {
    fault: ConnectionFault,
    healthy: SubstituteConnectionUnderTest,
}

#[async_trait(?Send)]
impl ConnectionUnderTest for FaultyConnectionUnderTest {
    fn connection(&mut self) -> Rc<dyn Connection> {
        if matches!(self.fault, ConnectionFault::IgnoresIdle) {
            self.healthy.idle = Duration::from_secs(3600);
        }
        let _ = self.healthy.connection();

        Rc::new(FaultyConnection {
            fault: self.fault,
            inner: self.healthy.connection.clone(),
            certificates: self.healthy.certificates.clone(),
        })
    }

    async fn endpoint(&mut self, endpoint: ConnectionEndpoint) -> ConnectionRequest {
        self.healthy.endpoint(endpoint).await
    }

    async fn unreachable(&mut self) -> ConnectionRequest {
        self.healthy.unreachable().await
    }

    async fn blackhole(&mut self) -> ConnectionRequest {
        self.healthy.blackhole().await
    }

    async fn observed(&mut self, request: &ConnectionRequest) -> Observed {
        self.healthy.observed(request).await
    }

    fn pauses(&mut self) -> Pauses {
        self.healthy.pauses()
    }
}

/// A connection port that breaks a promise fails the suite, and names the promises it broke.
#[scenario]
async fn a_connection_port_that_breaks_a_promise_fails_the_suite() {
    for (fault, promises) in [
        (
            ConnectionFault::ReordersChunks,
            &[
                "bytes_arrive_in_order_both_ways",
                "a_large_transfer_arrives_whole_in_bounded_chunks",
                "the_servers_last_bytes_arrive_before_its_close_ends_the_stream",
                "a_connection_the_server_breaks_ends_the_stream_with_connection_broken",
                "an_answer_cut_short_without_its_end_is_connection_broken",
                "the_servers_bytes_survive_a_send_after_its_close_and_the_stream_ends_with_none",
            ][..],
        ),
        (
            ConnectionFault::DropsTheLastChunk,
            &[
                "bytes_arrive_in_order_both_ways",
                "a_large_transfer_arrives_whole_in_bounded_chunks",
                "the_servers_last_bytes_arrive_before_its_close_ends_the_stream",
                "a_connection_the_server_breaks_ends_the_stream_with_connection_broken",
                "an_answer_cut_short_without_its_end_is_connection_broken",
                "the_servers_bytes_survive_a_send_after_its_close_and_the_stream_ends_with_none",
                "closing_the_sender_closes_both_directions",
                "cancelling_the_call_aborts_the_request_body_it_does_not_end_it_cleanly",
                "a_chunk_of_no_bytes_is_refused_and_nothing_is_sent",
                "a_chunk_over_the_bound_is_refused_and_nothing_is_sent",
                "bytes_keep_a_connection_from_idling",
                "a_changing_connection_reports_its_effect_once_and_a_reading_one_none",
            ][..],
        ),
        (
            ConnectionFault::GluesChunksPastTheBound,
            &["a_large_transfer_arrives_whole_in_bounded_chunks"][..],
        ),
        (
            ConnectionFault::IgnoresTheCancellation,
            &[
                "cancelling_an_opening_the_server_never_answers_reports_its_effect_once",
                "cancelling_the_call_ends_an_opening_that_waits",
            ][..],
        ),
        (
            ConnectionFault::BuffersWithoutBound,
            &[
                "the_servers_bytes_survive_a_send_after_its_close_and_the_stream_ends_with_none",
                "cancelling_the_call_ends_a_send_that_waits",
                "a_sender_waits_for_a_server_that_reads_nothing",
                "a_send_that_waits_for_a_server_that_reads_nothing_ends_connection_idle",
            ][..],
        ),
        (
            ConnectionFault::ForgetsTheEffect,
            &[
                "cancelling_an_opening_the_server_never_answers_reports_its_effect_once",
                "an_opening_that_is_never_answered_times_out_and_may_have_changed_something",
                "a_changing_connection_reports_its_effect_once_and_a_reading_one_none",
            ][..],
        ),
        (
            ConnectionFault::ReportsTheEffectTwice,
            &[
                "cancelling_an_opening_the_server_never_answers_reports_its_effect_once",
                "cancelling_the_call_ends_an_opening_that_waits",
                "an_opening_that_is_never_answered_times_out_and_may_have_changed_something",
                "an_answer_other_than_200_is_a_refusal_with_its_status_headers_and_body",
                "another_certificate_than_the_pinned_one_is_refused_before_anything_is_sent",
                "a_request_no_host_takes_is_refused_before_anything_is_sent",
                "a_changing_connection_reports_its_effect_once_and_a_reading_one_none",
                "a_connection_that_failed_to_open_reports_no_effect",
            ][..],
        ),
        (
            ConnectionFault::ReportsTheEffectOfARefusal,
            &[
                "an_answer_other_than_200_is_a_refusal_with_its_status_headers_and_body",
                "a_connection_that_failed_to_open_reports_no_effect",
            ][..],
        ),
        (
            ConnectionFault::IgnoresThePin,
            &[
                "another_certificate_than_the_pinned_one_is_refused_before_anything_is_sent",
                "a_request_no_host_takes_is_refused_before_anything_is_sent",
            ][..],
        ),
        (
            ConnectionFault::ReadsAheadWithoutBound,
            &[
                "a_server_is_held_back_by_a_reader_that_reads_nothing",
                "a_reader_that_reads_a_little_still_holds_the_server_back",
            ][..],
        ),
        (
            ConnectionFault::IgnoresIdle,
            &[
                "a_connection_nobody_writes_to_or_reads_from_is_closed_as_idle",
                "a_send_that_waits_for_a_server_that_reads_nothing_ends_connection_idle",
            ][..],
        ),
        (
            ConnectionFault::DoesNotCloseWhenDropped,
            &[
                "dropping_the_sender_alone_closes_the_connection",
                "dropping_the_connection_closes_it_for_the_server",
                "cancelling_the_call_closes_the_connection_while_it_waits_for_bytes",
                "cancelling_the_call_aborts_the_request_body_it_does_not_end_it_cleanly",
                "cancelling_the_call_ends_a_send_that_waits",
                "a_connection_nobody_writes_to_or_reads_from_is_closed_as_idle",
                "a_send_that_waits_for_a_server_that_reads_nothing_ends_connection_idle",
            ][..],
        ),
        (
            ConnectionFault::LosesTheLastChunkOnClose,
            &[
                "bytes_arrive_in_order_both_ways",
                "a_large_transfer_arrives_whole_in_bounded_chunks",
                "bytes_sent_just_before_a_close_reach_the_server",
                "closing_the_sender_closes_both_directions",
                "cancelling_the_call_aborts_the_request_body_it_does_not_end_it_cleanly",
                "a_chunk_of_no_bytes_is_refused_and_nothing_is_sent",
                "a_chunk_over_the_bound_is_refused_and_nothing_is_sent",
                "bytes_keep_a_connection_from_idling",
                "a_changing_connection_reports_its_effect_once_and_a_reading_one_none",
            ][..],
        ),
        (
            ConnectionFault::SwapsUnreachableAndTimedOut,
            &[
                "a_refused_connection_is_connection_unreachable",
                "a_server_that_never_sets_up_the_channel_is_a_connect_timeout",
                "an_opening_that_is_never_answered_times_out_and_may_have_changed_something",
            ][..],
        ),
        (
            ConnectionFault::DropsTheHeaders,
            &[
                "a_request_no_host_takes_is_refused_before_anything_is_sent",
                "the_openings_headers_reach_the_server_and_its_answers_come_back",
            ][..],
        ),
        (
            ConnectionFault::EndsTheReaderWhenSendingEnds,
            &["the_servers_bytes_survive_a_send_after_its_close_and_the_stream_ends_with_none"][..],
        ),
        (
            ConnectionFault::TurnsARefusalIntoAFailure,
            &["an_answer_other_than_200_is_a_refusal_with_its_status_headers_and_body"][..],
        ),
        (
            ConnectionFault::DropsTheRefusalHeaders,
            &["an_answer_other_than_200_is_a_refusal_with_its_status_headers_and_body"][..],
        ),
    ] {
        let broken = check_connection(&mut FaultyConnectionUnderTest {
            fault,
            healthy: SubstituteConnectionUnderTest::new(),
        })
        .await
        .expect_err("the suite passed a broken connection port");
        let named: Vec<&str> = broken
            .broken
            .iter()
            .map(|promise| promise.promise)
            .collect();

        assert_eq!(named, promises, "{broken:?}");
    }
}

/// The fake key service as the suite sees it, optionally changed by one byte of its answers.
struct FakeKeyServiceUnderTest {
    service: Option<Rc<FakeKeyService>>,
    flips_a_byte: bool,
}

impl KeyServiceUnderTest for FakeKeyServiceUnderTest {
    fn start(&mut self, chain_id: &str, signing_key: [u8; 32]) {
        self.service = Some(FakeKeyService::with_signing_key(chain_id, signing_key));
    }

    fn script_service_keys_receipt(&mut self, receipt: ServiceKeysReceipt) {
        self.service().script_service_keys_receipt(receipt);
    }

    fn script_secret_upload_receipt(&mut self, receipt: SecretUploadReceipt) {
        self.service().script_secret_upload_receipt(receipt);
    }

    fn script_epoch_key_response(&mut self, response: EpochKeyResponse) {
        self.service().script_epoch_key_response(response);
    }

    fn refuse_service_keys(&mut self, result: &str, empty_fields: bool) {
        let behaviour = if empty_fields {
            Behaviour::RefuseEmpty(result.to_owned())
        } else {
            Behaviour::Refuse(result.to_owned())
        };
        self.service().behave(Route::ServiceKeys, behaviour);
    }

    fn post(&mut self, path: &str, body: Vec<u8>) -> HttpAnswer {
        let mut answer = self.service().post(path, &body);
        if self.flips_a_byte && answer.status == 200 {
            let last = answer.body.len() - 1;
            answer.body[last] ^= 1;
        }

        answer
    }
}

impl FakeKeyServiceUnderTest {
    fn service(&self) -> Rc<FakeKeyService> {
        self.service
            .clone()
            .expect("the suite starts a service first")
    }
}

#[scenario]
fn the_fake_key_service_conforms() {
    check_key_service(&mut FakeKeyServiceUnderTest {
        service: None,
        flips_a_byte: false,
    })
    .unwrap();
}

/// A service whose signed bytes differ from the vectors' by one bit is named by every promise
/// that replays them, and by no other.
#[scenario]
fn the_key_service_suite_names_a_service_that_changes_the_vectors_bytes() {
    let broken = check_key_service(&mut FakeKeyServiceUnderTest {
        service: None,
        flips_a_byte: true,
    })
    .expect_err("the suite passed a service that changes a byte");
    let named: Vec<&str> = broken
        .broken
        .iter()
        .map(|promise| promise.promise)
        .collect();

    assert_eq!(
        named,
        [
            "the_receipts_of_vk8_come_out_as_the_vectors_bytes",
            "the_sdk_vectors_of_a_secret_and_an_epoch_key_come_out_as_their_bytes",
            "an_unscripted_upload_is_accepted_in_a_receipt_that_names_it",
        ],
        "{broken:?}"
    );
}
