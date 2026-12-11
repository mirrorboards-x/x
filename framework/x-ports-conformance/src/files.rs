//! The conformance suite of the files port ([`x_ports::files::Files`], with
//! [`x_ports::files::FilesRead`]).
//!
//! The suite reaches only the port and, through [`FilesUnderTest`], the storage the port writes
//! to: the files and temporaries it holds, with their sizes. It writes with the port and reads
//! with the port, so it never needs to know where a file lies.
//!
//! Streaming is checked on both sides. A write
//! is fed by a source that gives its next chunk only when asked, and at every ask the suite looks
//! at the storage: the bytes handed over so far, less [`WRITE_WINDOW_BYTES`], must already have
//! reached it, so a port that keeps the file in memory until it has all of it is refused. The
//! chunks of a read are all of exactly [`CHUNK_BYTES`] bytes but the last.
//!
//! The refusal in the place of a port (decision X-6) is no implementation of this port to run it
//! on: its checks are in `x-ports`, in `tests/files.rs`.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use futures::future::join;
use futures::stream::{self, StreamExt as _};
use x_core::{CallContext, CallContextOptions, Cancellation, Failure};
use x_ports::files::effects::FILE_WRITTEN;
use x_ports::files::failures::{FILE_NOT_FOUND, FILE_PATH_INVALID};
use x_ports::files::{CHUNK_BYTES, FileChunks, FileWritten, Files};

use crate::promises::{Broken, PortNotConforming, Suite, expect, expect_equal};

/// How far storage may lag behind the bytes a write has taken: 512 KiB, eight chunks. Past it
/// the port holds more than it should.
pub const WRITE_WINDOW_BYTES: u64 = 8 * CHUNK_BYTES as u64;

/// The size of the large file: 8 MiB, sixteen times the window.
const LARGE_FILE_BYTES: usize = 8 * 1024 * 1024;

/// How many chunks past the one that cancelled a write the port may still ask for.
const CANCELLED_WRITE_LOOKAHEAD: usize = 1;

/// The code a source gives when the suite makes a write fail half way.
const SOURCE_FAILED: &str = "source_failed";

/// What storage holds now: every file and temporary of the port's directory, by name, with its
/// size in bytes. The suite calls it while a write runs.
pub type Storage = Rc<dyn Fn() -> Vec<(String, u64)>>;

/// What the suite needs of a files implementation.
pub trait FilesUnderTest {
    /// A fresh port over fresh, empty storage; the other methods are about the latest one.
    fn files(&mut self) -> Rc<dyn Files>;

    /// The path, as the port takes it, of the file called `name` in the storage; `name` is one
    /// plain word.
    fn path(&mut self, name: &str) -> String;

    /// What the storage of the latest port holds now.
    fn storage(&mut self) -> Storage;
}

/// Checks every promise of the files port.
pub async fn check_files(under_test: &mut dyn FilesUnderTest) -> Result<(), PortNotConforming> {
    let mut suite = Suite::new("files");

    suite.record(
        "an_empty_file_is_written_and_read_back_empty",
        an_empty_file_is_written_and_read_back_empty(under_test).await,
    );
    suite.record(
        "every_byte_value_is_written_and_read_back_exactly",
        every_byte_value_is_written_and_read_back_exactly(under_test).await,
    );
    suite.record(
        "chunks_of_any_size_are_read_back_in_chunks_of_at_most_the_bound",
        chunks_of_any_size_are_read_back_in_chunks_of_at_most_the_bound(under_test).await,
    );
    suite.record(
        "every_chunk_of_a_read_but_the_last_is_a_full_chunk",
        every_chunk_of_a_read_but_the_last_is_a_full_chunk(under_test).await,
    );
    suite.record(
        "a_large_file_is_read_back_exactly_in_chunks",
        a_large_file_is_read_back_exactly_in_chunks(under_test).await,
    );
    suite.record(
        "a_large_write_reaches_storage_as_it_is_pulled",
        a_large_write_reaches_storage_as_it_is_pulled(under_test).await,
    );
    suite.record(
        "a_write_leaves_the_target_as_it_was_until_it_is_whole",
        a_write_leaves_the_target_as_it_was_until_it_is_whole(under_test).await,
    );
    suite.record(
        "a_write_replaces_the_target_whole",
        a_write_replaces_the_target_whole(under_test).await,
    );
    suite.record(
        "a_write_reports_its_effect_once",
        a_write_reports_its_effect_once(under_test).await,
    );
    suite.record(
        "a_missing_file_is_file_not_found",
        a_missing_file_is_file_not_found(under_test).await,
    );
    suite.record(
        "a_failed_write_leaves_the_target_as_it_was",
        a_failed_write_leaves_the_target_as_it_was(under_test).await,
    );
    suite.record(
        "a_cancelled_write_leaves_the_target_as_it_was",
        a_cancelled_write_leaves_the_target_as_it_was(under_test).await,
    );
    suite.record(
        "an_invalid_path_is_refused",
        an_invalid_path_is_refused(under_test).await,
    );

    suite.end()
}

/// The code a source gives when a port kept asking it, or waiting for it, past the point where
/// the suite had cancelled the call: the port does not watch the cancellation.
pub const WAITED_PAST_THE_CANCELLATION: &str = "port_waited_past_the_cancellation";

/// How many turns the suite gives a port to take in a cancellation, in the places it must wait.
const TURNS_TO_REACT: usize = 64;

/// How many turns the suite waits for a port to come to a stall: a port that does its file I/O
/// on other threads needs real time to get there.
const TURNS_TO_REACH_THE_STALL: usize = 5_000_000;

/// One step of a source the suite writes from.
enum Step {
    Chunk(Vec<u8>),
    /// The source fails with the code.
    Fail(&'static str),
    /// A wait for a chunk that never ends by itself: see [`Stall`].
    Stall(Rc<Stall>),
    End,
}

/// A wait for a chunk that does not come. The call is cancelled from inside its first poll, so
/// the port is certainly waiting when the cancellation comes. It never resolves while the port
/// reacts to it; once the suite releases it, [`TURNS_TO_REACT`] turns later, it resolves with
/// [`WAITED_PAST_THE_CANCELLATION`], so a port that did not stop waiting ends with that code and
/// never hangs.
struct Stall {
    cancellation: Cancellation,
    polled: Cell<bool>,
    released: Cell<bool>,
    waker: RefCell<Option<Waker>>,
}

impl Stall {
    fn new(cancellation: Cancellation) -> Self {
        Self {
            cancellation,
            polled: Cell::new(false),
            released: Cell::new(false),
            waker: RefCell::new(None),
        }
    }

    fn release(&self) {
        self.released.set(true);
        if let Some(waker) = self.waker.borrow_mut().take() {
            waker.wake();
        }
    }
}

struct Stalled(Rc<Stall>);

impl Future for Stalled {
    type Output = Failure;

    fn poll(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Failure> {
        if !self.0.polled.replace(true) {
            self.0.cancellation.cancel();
        }
        if self.0.released.get() {
            return Poll::Ready(waited_past_the_cancellation());
        }
        *self.0.waker.borrow_mut() = Some(task.waker().clone());

        Poll::Pending
    }
}

fn waited_past_the_cancellation() -> Failure {
    Failure::new(
        x_core::ErrorKind::Internal,
        WAITED_PAST_THE_CANCELLATION,
        "the port went on waiting for a chunk after the call was cancelled",
    )
}

/// Releases `stall` some turns after the port came to it (and so after the cancellation, which
/// the stall gives on its first poll).
async fn release_when_the_port_has_reacted(stall: &Stall) {
    for _ in 0..TURNS_TO_REACH_THE_STALL {
        if stall.polled.get() {
            break;
        }
        yield_once().await;
    }
    for _ in 0..TURNS_TO_REACT {
        yield_once().await;
    }
    stall.release();
}

/// A source that gives chunk `index` when asked for it, as `produce` says, and counts the asks
/// in `pulled`.
fn source(pulled: Rc<Cell<usize>>, mut produce: impl FnMut(usize) -> Step + 'static) -> FileChunks {
    let mut released = false;

    Box::pin(stream::unfold(0_usize, move |index| {
        let step = if released { Step::End } else { produce(index) };
        pulled.set(pulled.get() + 1);
        let finished = matches!(step, Step::End | Step::Fail(_));
        released |= finished;

        async move {
            match step {
                Step::Chunk(chunk) => Some((Ok(chunk), index + 1)),
                Step::Fail(code) => Some((
                    Err(Failure::new(
                        x_core::ErrorKind::Internal,
                        code,
                        "the suite's source failed",
                    )),
                    index + 1,
                )),
                Step::Stall(stall) => Some((Err(Stalled(stall).await), index + 1)),
                Step::End => None,
            }
        }
    }))
}

/// A source of `bytes`, cut into chunks of `chunk_bytes`.
fn source_of(bytes: Vec<u8>, chunk_bytes: usize) -> (FileChunks, Rc<Cell<usize>>) {
    let pulled = Rc::new(Cell::new(0));
    let chunks = source(pulled.clone(), move |index| {
        match bytes.chunks(chunk_bytes).nth(index) {
            Some(chunk) => Step::Chunk(chunk.to_vec()),
            None => Step::End,
        }
    });

    (chunks, pulled)
}

/// The byte at `offset` of the large file: no run of equal bytes, and a different one at each
/// multiple of the bound.
fn pattern(offset: usize) -> u8 {
    (offset.wrapping_mul(2_654_435_761) >> 13) as u8 ^ (offset / CHUNK_BYTES) as u8
}

fn pattern_chunk(offset: usize, length: usize) -> Vec<u8> {
    (offset..offset + length).map(pattern).collect()
}

fn new_context() -> (CallContext, Cancellation) {
    let cancellation = Cancellation::new();
    let context = CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: cancellation.clone(),
    });

    (context, cancellation)
}

/// A write of `bytes` to `path` in chunks of the bound, with the effects it reported.
async fn write_bytes(
    files: &dyn Files,
    path: &str,
    bytes: Vec<u8>,
) -> Result<(FileWritten, Vec<serde_json::Value>), Failure> {
    let (context, _) = new_context();
    let (chunks, _) = source_of(bytes, CHUNK_BYTES);
    let written = files.write(&context, path, chunks).await?;

    Ok((written, context.effects_as_json()))
}

/// Everything a read gives, with the sizes of its chunks checked: none empty, none past the
/// bound.
async fn read_all(files: &dyn Files, path: &str) -> Result<Vec<u8>, Broken> {
    let mut chunks = files.read(path).await?;
    let mut bytes = Vec::new();

    while let Some(chunk) = chunks.next().await {
        let chunk = chunk?;
        expect(!chunk.is_empty(), "a read gives no empty chunk")?;
        expect(
            chunk.len() <= CHUNK_BYTES,
            &format!(
                "a chunk of a read is at most {CHUNK_BYTES} bytes, not {}",
                chunk.len()
            ),
        )?;
        bytes.extend_from_slice(&chunk);
    }

    Ok(bytes)
}

fn stored_bytes(storage: &Storage) -> u64 {
    storage().into_iter().map(|(_, bytes)| bytes).sum()
}

/// Broken unless `seen` is `expected`: said by the sizes and the first byte that differs, not by
/// the bytes, which are too many to print.
fn expect_bytes(what: &str, seen: &[u8], expected: &[u8]) -> Result<(), Broken> {
    if seen == expected {
        return Ok(());
    }

    let first_difference = seen
        .iter()
        .zip(expected)
        .position(|(seen, expected)| seen != expected);

    Err(Broken::new(format!(
        "{what}: expected {} bytes, seen {}; the first difference is at {first_difference:?}",
        expected.len(),
        seen.len()
    )))
}

/// `outcome` is a failure with `code`.
fn expect_code<T>(what: &str, outcome: Result<T, Failure>, code: &str) -> Result<(), Broken> {
    match outcome {
        Ok(_) => Err(Broken::new(format!(
            "{what}: expected the failure `{code}`, seen success"
        ))),
        Err(failure) => expect_equal(what, failure.code.as_str(), code),
    }
}

pub async fn an_empty_file_is_written_and_read_back_empty(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("empty");

    let (written, _) = write_bytes(&*files, &path, Vec::new()).await?;
    let mut chunks = files.read(&path).await?;

    expect_equal("the size written", written.bytes, 0)?;
    expect(
        chunks.next().await.is_none(),
        "an empty file gives no chunk at all",
    )?;
    expect_equal(
        "the files in storage",
        under_test.storage()(),
        vec![("empty".to_owned(), 0)],
    )
}

pub async fn every_byte_value_is_written_and_read_back_exactly(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("bytes");
    let every_byte: Vec<u8> = (0..=255).chain((0..=255).rev()).collect();

    let (written, _) = write_bytes(&*files, &path, every_byte.clone()).await?;

    expect_equal("the size written", written.bytes, 512)?;
    expect_bytes(
        "the bytes read back",
        &read_all(&*files, &path).await?,
        &every_byte,
    )
}

/// A write takes chunks of any size, empty ones and ones over the bound too; a read gives them
/// back in chunks of the port's own, none over the bound.
pub async fn chunks_of_any_size_are_read_back_in_chunks_of_at_most_the_bound(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("sizes");
    let sizes = [1, 0, 70_000, 3, CHUNK_BYTES, 2 * CHUNK_BYTES + 5, 0];
    let total: usize = sizes.iter().sum();
    let (context, _) = new_context();
    let pulled = Rc::new(Cell::new(0));
    let mut offset = 0;
    let chunks = source(pulled, move |index| match sizes.get(index) {
        Some(size) => {
            let chunk = pattern_chunk(offset, *size);
            offset += size;
            Step::Chunk(chunk)
        }
        None => Step::End,
    });

    let written = files.write(&context, &path, chunks).await?;

    expect_equal("the size written", written.bytes, total as u64)?;
    expect_bytes(
        "the bytes read back, however the chunks were cut",
        &read_all(&*files, &path).await?,
        &pattern_chunk(0, total),
    )
}

/// A read gives chunks of exactly [`CHUNK_BYTES`], the last one aside, however the file was
/// written: a port does not hand over what a single read of the system gave it.
pub async fn every_chunk_of_a_read_but_the_last_is_a_full_chunk(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("full");
    let total = 3 * CHUNK_BYTES + 17;
    let (context, _) = new_context();
    let (chunks, _) = source_of(pattern_chunk(0, total), 1000);
    let written = files.write(&context, &path, chunks).await?;
    expect_equal("the size written", written.bytes, total as u64)?;

    let mut chunks = files.read(&path).await?;
    let mut lengths = Vec::new();
    while let Some(chunk) = chunks.next().await {
        lengths.push(chunk?.len());
    }

    expect_equal(
        "the sizes of the chunks",
        lengths,
        vec![CHUNK_BYTES, CHUNK_BYTES, CHUNK_BYTES, 17],
    )
}

/// A large file is written and read back, chunk after chunk, never as one piece.
pub async fn a_large_file_is_read_back_exactly_in_chunks(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("large");
    let (context, _) = new_context();
    let pulled = Rc::new(Cell::new(0));
    let chunks = source(pulled, |index| {
        let offset = index * CHUNK_BYTES;
        match LARGE_FILE_BYTES.checked_sub(offset) {
            Some(left) if left > 0 => Step::Chunk(pattern_chunk(offset, left.min(CHUNK_BYTES))),
            _ => Step::End,
        }
    });

    let written = files.write(&context, &path, chunks).await?;
    expect_equal("the size written", written.bytes, LARGE_FILE_BYTES as u64)?;

    let mut chunks = files.read(&path).await?;
    let mut offset = 0;
    let mut count = 0;
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk?;
        expect(!chunk.is_empty(), "a read gives no empty chunk")?;
        expect(
            chunk.len() <= CHUNK_BYTES,
            &format!(
                "a chunk of a read is at most {CHUNK_BYTES} bytes, not {}",
                chunk.len()
            ),
        )?;
        let is_exact = chunk
            .iter()
            .enumerate()
            .all(|(place, byte)| *byte == pattern(offset + place));
        expect(
            is_exact,
            &format!("the chunk at byte {offset} is the file's"),
        )?;
        offset += chunk.len();
        count += 1;
    }

    expect_equal("the bytes read", offset, LARGE_FILE_BYTES)?;
    expect(
        count >= LARGE_FILE_BYTES / CHUNK_BYTES,
        "a large file is read in chunks of at most the bound",
    )
}

/// The write asks for each chunk only when it needs it, and has stored the chunks it has taken:
/// at every ask the storage holds all but a window of the bytes handed over.
pub async fn a_large_write_reaches_storage_as_it_is_pulled(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("streamed");
    let storage = under_test.storage();
    let (context, _) = new_context();
    let lag: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let seen_lag = lag.clone();
    let chunks = source(Rc::new(Cell::new(0)), move |index| {
        let offset = index * CHUNK_BYTES;
        let Some(left) = LARGE_FILE_BYTES
            .checked_sub(offset)
            .filter(|left| *left > 0)
        else {
            return Step::End;
        };

        let held = (offset as u64).saturating_sub(stored_bytes(&storage));
        if held > WRITE_WINDOW_BYTES && seen_lag.borrow().is_none() {
            *seen_lag.borrow_mut() = Some(format!(
                "asked for the chunk at byte {offset} while holding {held} bytes of those it took, \
                 more than the window of {WRITE_WINDOW_BYTES}"
            ));
        }

        Step::Chunk(pattern_chunk(offset, left.min(CHUNK_BYTES)))
    });

    files.write(&context, &path, chunks).await?;

    match lag.borrow().as_ref() {
        Some(seen) => Err(Broken::new(seen.clone())),
        None => Ok(()),
    }
}

/// While a write runs, at every ask for a chunk, a target that was there shows its old size under
/// its name and a target that was not there is not there: the old file is neither written in
/// place nor moved aside, and the new one does not appear before it is whole.
pub async fn a_write_leaves_the_target_as_it_was_until_it_is_whole(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    const CHUNKS: usize = 12;

    let files = under_test.files();
    let old_size = 3 * CHUNK_BYTES as u64 + 5;
    let existing = under_test.path("old");
    let fresh = under_test.path("new");
    write_bytes(&*files, &existing, pattern_chunk(3, old_size as usize)).await?;
    let storage = under_test.storage();

    for (path, name, was) in [(existing, "old", Some(old_size)), (fresh, "new", None)] {
        let seen: Rc<RefCell<Option<String>>> = Rc::default();
        let looking = seen.clone();
        let looked_at = storage.clone();
        let (context, _) = new_context();
        let chunks = source(Rc::new(Cell::new(0)), move |index| {
            let entry = looked_at()
                .into_iter()
                .find(|(stored, _)| stored == name)
                .map(|(_, size)| size);
            if entry != was && looking.borrow().is_none() {
                *looking.borrow_mut() = Some(format!(
                    "at the ask for chunk {index}, `{name}` is {entry:?} bytes in storage, \
                     not {was:?}"
                ));
            }

            match index < CHUNKS {
                true => Step::Chunk(pattern_chunk(index * CHUNK_BYTES, CHUNK_BYTES)),
                false => Step::End,
            }
        });

        files.write(&context, &path, chunks).await?;

        if let Some(seen) = seen.borrow().as_ref() {
            return Err(Broken::new(seen.clone()));
        }
        let now = storage()
            .into_iter()
            .find(|(stored, _)| stored == name)
            .map(|(_, size)| size);
        expect_equal(
            &format!("the size of `{name}` once the write ended"),
            now,
            Some((CHUNKS * CHUNK_BYTES) as u64),
        )?;
    }

    Ok(())
}

/// A write puts exactly its bytes in the target's place, whatever the target held, and leaves
/// nothing but the target.
pub async fn a_write_replaces_the_target_whole(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("replaced");
    let longer = pattern_chunk(0, 3 * CHUNK_BYTES + 9);
    let shorter = b"the second write".to_vec();

    write_bytes(&*files, &path, longer).await?;
    let (written, _) = write_bytes(&*files, &path, shorter.clone()).await?;

    expect_equal("the size written", written.bytes, shorter.len() as u64)?;
    expect_bytes(
        "the bytes read back",
        &read_all(&*files, &path).await?,
        &shorter,
    )?;
    expect_equal(
        "the files in storage",
        under_test.storage()(),
        vec![("replaced".to_owned(), shorter.len() as u64)],
    )
}

/// A write that put its target in place reports `file_written` with the path as given and the
/// size, once.
pub async fn a_write_reports_its_effect_once(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("effect");

    let (written, effects) = write_bytes(&*files, &path, b"three".to_vec()).await?;

    expect_equal("the size written", written.bytes, 5)?;
    expect_equal(
        "the effects of the write",
        effects,
        vec![serde_json::json!({"kind": FILE_WRITTEN.kind, "path": path, "bytes": 5})],
    )
}

pub async fn a_missing_file_is_file_not_found(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("missing");

    expect_code(
        "reading a file that is not there",
        files.read(&path).await.map(|_| ()),
        FILE_NOT_FOUND.code,
    )?;
    expect_equal("the files in storage", under_test.storage()(), Vec::new())
}

/// A source that fails after some chunks ends the write with its failure; the target holds what
/// it held, a file that was not there is still not there, and no temporary is left.
pub async fn a_failed_write_leaves_the_target_as_it_was(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let existing = under_test.path("existing");
    let fresh = under_test.path("fresh");
    let before = pattern_chunk(7, 2 * CHUNK_BYTES + 1);
    write_bytes(&*files, &existing, before.clone()).await?;
    let storage = under_test.storage();
    let stored_before = storage();

    for path in [&existing, &fresh] {
        let (context, _) = new_context();
        let chunks = source(Rc::new(Cell::new(0)), |index| match index {
            0..=4 => Step::Chunk(pattern_chunk(index * CHUNK_BYTES, CHUNK_BYTES)),
            _ => Step::Fail(SOURCE_FAILED),
        });

        expect_code(
            &format!("a write that fails half way to {path}"),
            files.write(&context, path, chunks).await,
            SOURCE_FAILED,
        )?;
        expect_equal("the files in storage", storage(), stored_before.clone())?;
        expect_equal(
            "the effects of the failed write",
            context.effects_as_json(),
            Vec::new(),
        )?;
    }

    expect_bytes(
        "the bytes of the target",
        &read_all(&*files, &existing).await?,
        &before,
    )
}

/// A call cancelled before the write, while a chunk is wanted and while the source is stalled,
/// ends with `cancelled`, takes at most the chunk after the one that was in flight, and leaves
/// the target and the storage as they were.
pub async fn a_cancelled_write_leaves_the_target_as_it_was(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("cancelled");
    let before = b"before the cancelled write".to_vec();
    write_bytes(&*files, &path, before.clone()).await?;
    let storage = under_test.storage();
    let stored_before = storage();

    // Cancelled before the write: nothing is asked for.
    let (context, cancellation) = new_context();
    cancellation.cancel();
    let (chunks, pulled) = source_of(pattern_chunk(0, 10), 5);
    expect_code(
        "a write of a call cancelled before it",
        files.write(&context, &path, chunks).await,
        "cancelled",
    )?;
    expect_equal("the chunks asked for", pulled.get(), 0)?;
    expect_equal("the files in storage", storage(), stored_before.clone())?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;

    // Cancelled while the third chunk is given: the port stops at the next.
    let (context, cancellation) = new_context();
    let pulled = Rc::new(Cell::new(0));
    let chunks = source(pulled.clone(), move |index| {
        if index == 2 {
            cancellation.cancel();
        }

        // A port that does not stop is stopped by the source, not left to write for ever.
        match index {
            0..16 => Step::Chunk(pattern_chunk(index * CHUNK_BYTES, CHUNK_BYTES)),
            _ => Step::Fail(WAITED_PAST_THE_CANCELLATION),
        }
    });
    expect_code(
        "a write cancelled half way",
        files.write(&context, &path, chunks).await,
        "cancelled",
    )?;
    expect(
        pulled.get() <= 3 + CANCELLED_WRITE_LOOKAHEAD,
        &format!(
            "a write asks for at most one chunk after the cancellation, not {}",
            pulled.get().saturating_sub(3)
        ),
    )?;
    expect_equal("the files in storage", storage(), stored_before.clone())?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;

    // Cancelled while the source gives nothing: the cancellation ends the wait.
    let (context, cancellation) = new_context();
    let stall = Rc::new(Stall::new(cancellation));
    let waiting_on = stall.clone();
    let chunks = source(Rc::new(Cell::new(0)), move |index| match index {
        0 => Step::Chunk(pattern_chunk(0, 10)),
        _ => Step::Stall(waiting_on.clone()),
    });
    let (outcome, ()) = join(
        files.write(&context, &path, chunks),
        release_when_the_port_has_reacted(&stall),
    )
    .await;
    expect(
        stall.polled.get(),
        "the write came to wait for a chunk the source did not give",
    )?;
    expect_code(
        "a write cancelled while its source gives nothing",
        outcome,
        "cancelled",
    )?;
    expect_equal("the files in storage", storage(), stored_before)?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;

    expect_bytes(
        "the bytes of the target",
        &read_all(&*files, &path).await?,
        &before,
    )
}

/// An empty path and a path with a NUL name no file, for a read and a write alike; nothing is
/// asked for and nothing is stored.
pub async fn an_invalid_path_is_refused(under_test: &mut dyn FilesUnderTest) -> Result<(), Broken> {
    let files = under_test.files();

    for path in ["", "with\0a nul"] {
        expect_code(
            &format!("reading {path:?}"),
            files.read(path).await.map(|_| ()),
            FILE_PATH_INVALID.code,
        )?;

        let (context, _) = new_context();
        let (chunks, pulled) = source_of(b"bytes".to_vec(), 5);
        expect_code(
            &format!("writing {path:?}"),
            files.write(&context, path, chunks).await,
            FILE_PATH_INVALID.code,
        )?;
        expect_equal("the chunks asked for", pulled.get(), 0)?;
        expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    }

    expect_equal("the files in storage", under_test.storage()(), Vec::new())
}

/// Gives the other future of a join its turn once.
async fn yield_once() {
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
