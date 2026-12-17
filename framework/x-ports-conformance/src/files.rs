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
//! The ranges of a file (`read_from`, `stat`, `list`) and its part file (`write_from`, `promote`)
//! are checked on every implementation too. A directory, a link and the clock of the storage come
//! through [`FilesUnderTest`], since no path of the port makes them. `write_from` is checked for
//! what it has stored at each ask for a chunk: each chunk is durable before the next is asked
//! for. `promote` is looked at from outside while it runs, so a copy in place shows.
//!
//! The modes are checked where the implementation has them: [`FilesUnderTest::set_mode`] says
//! whether it does, and the rows about modes end quietly where it does not. A file that is not
//! whole is owner-only (0600) from the moment it exists, a whole one takes the mode of the regular
//! file it replaces, and one that replaces nothing is 0600; a temporary of a write is looked at
//! from inside a write that pauses for a chunk.
//!
//! A removal takes away a file, or a link and not what it points at, and reports `file_removed`;
//! a directory, a path with nothing and a path that is none are refused with the files and the
//! effects as they were, and a call cancelled before it removes nothing.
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
use x_ports::clock::UnixTime;
use x_ports::files::effects::{FILE_REMOVED, FILE_WRITTEN};
use x_ports::files::failures::{
    FILE_NOT_FOUND, FILE_NOT_REGULAR, FILE_OFFSET_INVALID, FILE_PATH_INVALID,
};
use x_ports::files::{
    CHUNK_BYTES, FileChunks, FileEntry, FileKind, FileWritten, Files, PART_SUFFIX, part_of,
};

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

/// The permission bits of the entry of the storage called so, as it holds them now.
pub type Modes = Rc<dyn Fn(&str) -> Option<u32>>;

/// What the suite needs of a files implementation.
pub trait FilesUnderTest {
    /// A fresh port over fresh, empty storage; the other methods are about the latest one.
    fn files(&mut self) -> Rc<dyn Files>;

    /// The path, as the port takes it, of the file called `name` in the storage; `name` is one
    /// plain word.
    fn path(&mut self, name: &str) -> String;

    /// What the storage of the latest port holds now.
    fn storage(&mut self) -> Storage;

    /// The path of the file `name` in the directory `directory`, a path of this storage.
    fn path_in(&mut self, directory: &str, name: &str) -> String;

    /// Makes an empty directory at `path`, a path of this storage whose directory is there.
    fn make_directory(&mut self, path: &str);

    /// Makes a link at `path`, a path of this storage whose directory is there, to the path
    /// `target`, which need not name anything.
    fn make_link(&mut self, path: &str, target: &str);

    /// The time of the storage's own clock now, as a file's `modified` is told by it.
    fn now(&mut self) -> UnixTime;

    /// Gives the file at `path`, a path of this storage, the permission bits `mode` (such as
    /// 0o644), whatever the process's umask. Tells whether the storage has modes at all: a
    /// storage without them returns `false` and changes nothing, and the rows about modes pass
    /// without looking.
    fn set_mode(&mut self, path: &str, mode: u32) -> bool;

    /// What the storage of the latest port holds of the modes now, as a function of the name of
    /// an entry as [`FilesUnderTest::storage`] lists it: the permission bits of that file;
    /// `None` for a storage without modes or a name with no file. The suite calls it while a
    /// write runs, as it calls [`Storage`].
    fn modes(&mut self) -> Modes;

    /// Lets the storage's clock go on by so much that a file written after and a file written
    /// before differ in their `modified`.
    fn pass_time(&mut self);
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
    suite.record(
        "a_read_from_an_offset_is_the_tail_of_a_full_read_in_full_chunks",
        a_read_from_an_offset_is_the_tail_of_a_full_read_in_full_chunks(under_test).await,
    );
    suite.record(
        "an_offset_past_the_end_of_a_read_is_refused",
        an_offset_past_the_end_of_a_read_is_refused(under_test).await,
    );
    suite.record(
        "a_stat_tells_the_kind_the_size_and_the_time_and_follows_no_link",
        a_stat_tells_the_kind_the_size_and_the_time_and_follows_no_link(under_test).await,
    );
    suite.record(
        "a_list_is_sorted_bytewise_and_not_recursive_with_kind_size_and_time",
        a_list_is_sorted_bytewise_and_not_recursive_with_kind_size_and_time(under_test).await,
    );
    suite.record(
        "a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled",
        a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled(under_test)
            .await,
    );
    suite.record(
        "a_write_from_past_the_end_of_the_part_is_refused",
        a_write_from_past_the_end_of_the_part_is_refused(under_test).await,
    );
    suite.record(
        "a_write_from_that_ends_early_keeps_the_chunks_it_stored",
        a_write_from_that_ends_early_keeps_the_chunks_it_stored(under_test).await,
    );
    suite.record(
        "write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target",
        write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target(under_test).await,
    );
    suite.record(
        "a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all",
        a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all(under_test).await,
    );

    suite.record(
        "an_incomplete_file_is_owner_only",
        an_incomplete_file_is_owner_only(under_test).await,
    );
    suite.record(
        "a_complete_file_takes_the_mode_it_replaces_and_otherwise_is_owner_only",
        a_complete_file_takes_the_mode_it_replaces_and_otherwise_is_owner_only(under_test).await,
    );
    suite.record(
        "the_temporary_of_a_write_is_owner_only_while_it_is_written",
        the_temporary_of_a_write_is_owner_only_while_it_is_written(under_test).await,
    );

    suite.record(
        "a_remove_takes_a_file_away_and_reports_its_effect",
        a_remove_takes_a_file_away_and_reports_its_effect(under_test).await,
    );
    suite.record(
        "a_remove_takes_a_link_away_and_not_what_it_points_at",
        a_remove_takes_a_link_away_and_not_what_it_points_at(under_test).await,
    );
    suite.record(
        "a_remove_refuses_a_directory_a_missing_path_and_a_path_that_is_none",
        a_remove_refuses_a_directory_a_missing_path_and_a_path_that_is_none(under_test).await,
    );
    suite.record(
        "a_remove_of_a_cancelled_call_removes_nothing",
        a_remove_of_a_cancelled_call_removes_nothing(under_test).await,
    );

    suite.record(
        "a_write_and_a_promote_over_a_link_replace_it_and_never_write_through_it",
        a_write_and_a_promote_over_a_link_replace_it_and_never_write_through_it(under_test).await,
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

    for path in ["", "with\0a nul"] {
        expect_code(
            &format!("a stat of {path:?}"),
            files.stat(path).await,
            FILE_PATH_INVALID.code,
        )?;
        expect_code(
            &format!("a list of {path:?}"),
            files.list(path).await,
            FILE_PATH_INVALID.code,
        )?;
        expect_code(
            &format!("a read from an offset of {path:?}"),
            files.read_from(path, 0).await.map(|_| ()),
            FILE_PATH_INVALID.code,
        )?;

        let (context, _) = new_context();
        let (chunks, pulled) = source_of(b"bytes".to_vec(), 5);
        expect_code(
            &format!("a write from an offset to {path:?}"),
            files.write_from(&context, path, 0, chunks).await,
            FILE_PATH_INVALID.code,
        )?;
        expect_equal("the chunks asked for", pulled.get(), 0)?;
        expect_code(
            &format!("a promotion of {path:?}"),
            files.promote(&context, path, path).await,
            FILE_PATH_INVALID.code,
        )?;
        expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    }

    expect_equal("the files in storage", under_test.storage()(), Vec::new())
}

/// Writes `bytes` to `part` from `offset`, in chunks of `chunk_bytes`, with what it reported.
async fn write_part(
    files: &dyn Files,
    part: &str,
    offset: u64,
    bytes: Vec<u8>,
    chunk_bytes: usize,
) -> Result<(FileWritten, Vec<serde_json::Value>), Failure> {
    let (context, _) = new_context();
    let (chunks, _) = source_of(bytes, chunk_bytes);
    let written = files.write_from(&context, part, offset, chunks).await?;

    Ok((written, context.effects_as_json()))
}

/// An empty directory called `name` in the storage, and its path.
fn directory_called(under_test: &mut dyn FilesUnderTest, name: &str) -> String {
    let path = under_test.path(name);
    under_test.make_directory(&path);

    path
}

/// A link called `name` in the storage to `target`, and its path.
fn link_called(under_test: &mut dyn FilesUnderTest, name: &str, target: &str) -> String {
    let path = under_test.path(name);
    under_test.make_link(&path, target);

    path
}

/// The size of the entry called `name` in storage, if there is one.
fn size_in(storage: &Storage, name: &str) -> Option<u64> {
    storage()
        .into_iter()
        .find(|(stored, _)| stored == name)
        .map(|(_, size)| size)
}

/// The effect `file_written` of `path`, now `bytes` long.
fn file_written(path: &str, bytes: u64) -> serde_json::Value {
    serde_json::json!({"kind": FILE_WRITTEN.kind, "path": path, "bytes": bytes})
}

/// The lengths of the chunks a stream gives, and its bytes.
async fn lengths_and_bytes(mut chunks: FileChunks) -> Result<(Vec<usize>, Vec<u8>), Broken> {
    let mut lengths = Vec::new();
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk?;
        lengths.push(chunk.len());
        bytes.extend_from_slice(&chunk);
    }

    Ok((lengths, bytes))
}

/// A read from an offset is the tail of a full read, cut in full chunks from the offset on, not
/// from the start of the file.
pub async fn a_read_from_an_offset_is_the_tail_of_a_full_read_in_full_chunks(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("tail");
    let total = 3 * CHUNK_BYTES + 17;
    let whole = pattern_chunk(0, total);
    write_bytes(&*files, &path, whole.clone()).await?;

    for offset in [
        0,
        1,
        CHUNK_BYTES - 1,
        CHUNK_BYTES,
        CHUNK_BYTES + 5,
        2 * CHUNK_BYTES + 100,
        total - 1,
        total,
    ] {
        let (lengths, bytes) =
            lengths_and_bytes(files.read_from(&path, offset as u64).await?).await?;
        let left = total - offset;
        let mut expected = vec![CHUNK_BYTES; left / CHUNK_BYTES];
        if !left.is_multiple_of(CHUNK_BYTES) {
            expected.push(left % CHUNK_BYTES);
        }

        expect_equal(&format!("the chunks from {offset}"), lengths, expected)?;
        expect_bytes(
            &format!("the bytes from {offset}"),
            &bytes,
            &whole[offset..],
        )?;
    }

    // The offset 0 is the whole file, as `read` gives it.
    let (from_zero, _) = lengths_and_bytes(files.read_from(&path, 0).await?).await?;
    let (full, _) = lengths_and_bytes(files.read(&path).await?).await?;
    expect_equal("the chunks of a read from 0 and of a read", from_zero, full)
}

/// An offset past the end is refused with `file_offset_invalid` before the stream, for a file of
/// bytes and for an empty one; the end itself is no refusal.
pub async fn an_offset_past_the_end_of_a_read_is_refused(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("short");
    let empty = under_test.path("none");
    write_bytes(&*files, &path, b"seven b".to_vec()).await?;
    write_bytes(&*files, &empty, Vec::new()).await?;

    for offset in [8, 1_000_000, u64::MAX] {
        expect_code(
            &format!("a read of 7 bytes from {offset}"),
            files.read_from(&path, offset).await.map(|_| ()),
            FILE_OFFSET_INVALID.code,
        )?;
    }
    expect_code(
        "a read of an empty file from 1",
        files.read_from(&empty, 1).await.map(|_| ()),
        FILE_OFFSET_INVALID.code,
    )?;
    expect_code(
        "a read of a file that is not there",
        files
            .read_from(&under_test.path("missing"), 0)
            .await
            .map(|_| ()),
        FILE_NOT_FOUND.code,
    )?;

    let (lengths, _) = lengths_and_bytes(files.read_from(&path, 7).await?).await?;
    expect_equal("the chunks from the very end", lengths, Vec::new())?;
    let (lengths, _) = lengths_and_bytes(files.read_from(&empty, 0).await?).await?;
    expect_equal("the chunks of an empty file", lengths, Vec::new())
}

/// A stat gives the kind (file, directory, other), the size of a file and a time of change that
/// moves when the file is written again. A link is not followed: it is `other`, also when it
/// points at a file or a directory or at nothing, and a read of it still reads what it points at.
pub async fn a_stat_tells_the_kind_the_size_and_the_time_and_follows_no_link(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let path = under_test.path("stated");
    let directory = directory_called(under_test, "stated-directory");
    let bytes = pattern_chunk(5, 1234);

    let before = under_test.now();
    write_bytes(&*files, &path, bytes.clone()).await?;
    let after = under_test.now();
    let stat = files.stat(&path).await?;

    expect_equal("the kind of a file", stat.kind, FileKind::File)?;
    expect_equal("the size of a file", stat.size, 1234)?;
    expect(
        within_seconds(stat.modified, before, after, 2),
        &format!(
            "the time of change of a file just written, {}, lies between {before} and {after}",
            stat.modified
        ),
    )?;

    under_test.pass_time();
    write_bytes(&*files, &path, pattern_chunk(9, 1234)).await?;
    let rewritten = files.stat(&path).await?;
    expect(
        rewritten.modified > stat.modified,
        &format!(
            "the time of change of a file written again, {}, is later than {}",
            rewritten.modified, stat.modified
        ),
    )?;

    let stat = files.stat(&directory).await?;
    expect_equal("the kind of a directory", stat.kind, FileKind::Directory)?;
    expect_equal("the size of a directory", stat.size, 0)?;

    let to_file = link_called(under_test, "to-file", &path);
    let to_directory = link_called(under_test, "to-directory", &directory);
    let to_nothing = {
        let nothing = under_test.path("nothing-there");

        link_called(under_test, "to-nothing", &nothing)
    };
    for (name, link) in [
        ("a link to a file", &to_file),
        ("a link to a directory", &to_directory),
        ("a link to nothing", &to_nothing),
    ] {
        let stat = files.stat(link).await?;

        expect_equal(&format!("the kind of {name}"), stat.kind, FileKind::Other)?;
        expect_equal(&format!("the size of {name}"), stat.size, 0)?;
    }
    // A path that ends in a separator is what the link points at, as the file system reads it;
    // a link to a directory lists as the directory does.
    let inside = under_test.path_in(&directory, "inside");
    write_bytes(&*files, &inside, b"in".to_vec()).await?;
    expect_equal(
        "the kind of a link to a directory, with a separator after it",
        files.stat(&format!("{to_directory}/")).await?.kind,
        FileKind::Directory,
    )?;
    expect_equal(
        "the names a link to a directory lists",
        names_of(&files.list(&to_directory).await?),
        vec!["inside"],
    )?;
    expect_bytes(
        "the bytes read through a link",
        &read_all(&*files, &to_file).await?,
        &pattern_chunk(9, 1234),
    )?;

    expect_code(
        "a stat of a path with nothing",
        files.stat(&under_test.path("nothing-there")).await,
        FILE_NOT_FOUND.code,
    )
}

/// Whether `time` lies in `from` to `to`, `slack` seconds either side: a file system stamps a
/// file with a coarser clock than the one the suite reads.
fn within_seconds(time: UnixTime, from: UnixTime, to: UnixTime, slack: i64) -> bool {
    let (from, to) = (from.seconds - slack, to.seconds + slack);

    from <= time.seconds && time.seconds <= to
}

/// A list gives the entries of one directory, sorted bytewise by name, without what lies deeper;
/// a directory is `directory`, a link `other`, and a file has its size and the time a stat of it
/// gives.
pub async fn a_list_is_sorted_bytewise_and_not_recursive_with_kind_size_and_time(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let directory = directory_called(under_test, "listed");
    let deeper = directory_called(under_test, "deeper");
    let empty = directory_called(under_test, "hollow");
    let inner = under_test.path_in(&deeper, "inner");
    write_bytes(&*files, &inner, b"deep".to_vec()).await?;

    // Not in order, and in cases a sort by letters, or by case, would put elsewhere.
    let names = ["apple", "Zebra", "a.b", "10", "_under", "Mango", "9", "a-b"];
    for (index, name) in names.iter().enumerate() {
        let path = under_test.path_in(&directory, name);
        write_bytes(&*files, &path, vec![b'x'; index]).await?;
    }
    let listed_directory = under_test.path_in(&directory, "sub");
    under_test.make_directory(&listed_directory);
    let listed_inner = under_test.path_in(&listed_directory, "inner-too");
    write_bytes(&*files, &listed_inner, b"deeper".to_vec()).await?;

    let entries = files.list(&directory).await?;
    let seen: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    let mut expected: Vec<&str> = names.to_vec();
    expected.push("sub");
    expected.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));

    expect_equal("the names listed, in order", seen, expected)?;
    for entry in &entries {
        if entry.name == "sub" {
            expect_equal(
                "the kind of the directory",
                entry.stat.kind,
                FileKind::Directory,
            )?;
            expect_equal("the size of the directory", entry.stat.size, 0)?;
            continue;
        }
        let index = names
            .iter()
            .position(|name| *name == entry.name)
            .expect("a name the suite made");
        expect_equal(
            &format!("the kind of {}", entry.name),
            entry.stat.kind,
            FileKind::File,
        )?;
        expect_equal(
            &format!("the size of {}", entry.name),
            entry.stat.size,
            index as u64,
        )?;
        let path = under_test.path_in(&directory, &entry.name);
        expect_equal(
            &format!("the entry of {} and its stat", entry.name),
            entry.stat,
            files.stat(&path).await?,
        )?;
    }

    // What lies deeper is listed by listing it.
    expect_equal(
        "the names of the directory below",
        names_of(&files.list(&listed_directory).await?),
        vec!["inner-too"],
    )?;
    expect_equal(
        "the names of a directory with nothing",
        names_of(&files.list(&empty).await?),
        Vec::<&str>::new(),
    )?;

    // A link is listed as itself.
    let link = under_test.path_in(&directory, "zz-link");
    under_test.make_link(&link, &inner);
    let listed = files.list(&directory).await?;
    let entry: Option<&FileEntry> = listed.iter().find(|entry| entry.name == "zz-link");
    expect(entry.is_some(), "a link is listed")?;
    expect_equal(
        "the kind of a link",
        entry.map(|entry| entry.stat.kind),
        Some(FileKind::Other),
    )?;
    expect_equal(
        "the last name, a link after every file",
        listed.last().map(|entry| entry.name.as_str()),
        Some("zz-link"),
    )?;

    expect_code(
        "a list of a directory that is not there",
        files.list(&under_test.path("not-there")).await,
        FILE_NOT_FOUND.code,
    )?;
    expect_code(
        "a list of a file",
        files.list(&inner).await,
        FILE_PATH_INVALID.code,
    )
}

fn names_of(entries: &[FileEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.name.as_str()).collect()
}

/// A write from an offset cuts the part file at the offset, then appends the chunks, each stored
/// before the next is asked for; what it stored is there when the part is read again, and it
/// reports the part's size, whatever the target does.
pub async fn a_write_from_truncates_to_the_offset_and_appends_the_chunks_as_they_are_pulled(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let target = under_test.path("download");
    let part = part_of(&target);
    let part_name = "download.x-part";
    let storage = under_test.storage();
    let first = pattern_chunk(0, 150_000);

    // The first write creates the part file; at each ask for a chunk the part holds every byte
    // handed over before it: a chunk is stored before the next is asked for.
    let (context, _) = new_context();
    let lag: Rc<RefCell<Option<String>>> = Rc::default();
    let seen_lag = lag.clone();
    let looking = storage.clone();
    let handed = first.clone();
    let chunks = source(Rc::new(Cell::new(0)), move |index| {
        let offset = index * 40_000;
        let stored = size_in(&looking, part_name).unwrap_or(0);
        if stored != offset.min(150_000) as u64 && seen_lag.borrow().is_none() {
            *seen_lag.borrow_mut() = Some(format!(
                "at the ask for chunk {index} the part holds {stored} bytes, not {offset}"
            ));
        }

        match handed.chunks(40_000).nth(index) {
            Some(chunk) => Step::Chunk(chunk.to_vec()),
            None => Step::End,
        }
    });
    let written = files.write_from(&context, &part, 0, chunks).await?;
    if let Some(seen) = lag.borrow().as_ref() {
        return Err(Broken::new(seen.clone()));
    }

    expect_equal("the size written", written.bytes, 150_000)?;
    expect_equal(
        "the effects of the write",
        context.effects_as_json(),
        vec![file_written(&part, 150_000)],
    )?;
    expect_bytes(
        "the part read back",
        &read_all(&*files, &part).await?,
        &first,
    )?;

    // Opened again, it is cut at 100 000 and appended to: the 50 000 bytes after are gone.
    let second = pattern_chunk(500_000, 70_000);
    let (written, effects) = write_part(&*files, &part, 100_000, second.clone(), 30_000).await?;
    let mut expected = first[..100_000].to_vec();
    expected.extend_from_slice(&second);

    expect_equal("the size after the second write", written.bytes, 170_000)?;
    expect_equal("the effects", effects, vec![file_written(&part, 170_000)])?;
    expect_bytes(
        "the part after the second write",
        &read_all(&*files, &part).await?,
        &expected,
    )?;

    // At the end of the part it appends, with nothing cut.
    let third = pattern_chunk(900_000, 3);
    let (written, _) = write_part(&*files, &part, 170_000, third.clone(), 3).await?;
    expected.extend_from_slice(&third);
    expect_equal("the size after the append", written.bytes, 170_003)?;
    expect_bytes(
        "the part after the append",
        &read_all(&*files, &part).await?,
        &expected,
    )?;

    // At the end with nothing to write it changes nothing, and reports nothing.
    let (written, effects) = write_part(&*files, &part, 170_003, Vec::new(), CHUNK_BYTES).await?;
    expect_equal(
        "the size after an append of nothing",
        written.bytes,
        170_003,
    )?;
    expect_equal("the effects of an append of nothing", effects, Vec::new())?;

    // From 0 with nothing to write it cuts the part to nothing, which is a change.
    let (written, effects) = write_part(&*files, &part, 0, Vec::new(), CHUNK_BYTES).await?;
    expect_equal("the size after the cut", written.bytes, 0)?;
    expect_equal(
        "the effects of a cut",
        effects,
        vec![file_written(&part, 0)],
    )?;
    expect_equal(
        "the files in storage",
        storage(),
        vec![(part_name.to_owned(), 0)],
    )
}

/// An offset past the end of the part is refused with `file_offset_invalid`, before a chunk is
/// asked for; the part is as it was, one that was not there is not made, and nothing is reported.
pub async fn a_write_from_past_the_end_of_the_part_is_refused(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let part = part_of(&under_test.path("download"));
    let missing = part_of(&under_test.path("fresh"));
    let before = pattern_chunk(3, 1000);
    write_part(&*files, &part, 0, before.clone(), CHUNK_BYTES).await?;
    let storage = under_test.storage();
    let stored_before = storage();

    for (path, offset) in [(&part, 1001), (&part, u64::MAX), (&missing, 1)] {
        let (context, _) = new_context();
        let (chunks, pulled) = source_of(b"more".to_vec(), 4);

        expect_code(
            &format!("a write to {path} from {offset}"),
            files.write_from(&context, path, offset, chunks).await,
            FILE_OFFSET_INVALID.code,
        )?;
        expect_equal("the chunks asked for", pulled.get(), 0)?;
        expect_equal("the effects", context.effects_as_json(), Vec::new())?;
        expect_equal("the files in storage", storage(), stored_before.clone())?;
    }

    expect_bytes("the part", &read_all(&*files, &part).await?, &before)
}

/// A write from an offset that fails, or is cancelled, keeps the chunks it stored before: the
/// part is a whole prefix of what was handed over, never a cut chunk, and the effect says its
/// size, since it changed. A call cancelled before it starts changes and reports nothing.
pub async fn a_write_from_that_ends_early_keeps_the_chunks_it_stored(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let part = part_of(&under_test.path("download"));
    let part_name = "download.x-part";
    let before = pattern_chunk(0, 5 * CHUNK_BYTES);
    write_part(&*files, &part, 0, before.clone(), CHUNK_BYTES).await?;
    let storage = under_test.storage();
    let at = (2 * CHUNK_BYTES) as u64;

    // A source that fails after three chunks.
    let (context, _) = new_context();
    let chunks = source(Rc::new(Cell::new(0)), |index| match index {
        0..=2 => Step::Chunk(pattern_chunk(1_000_000 + index * 10, 10)),
        _ => Step::Fail(SOURCE_FAILED),
    });
    expect_code(
        "a write whose source fails after three chunks",
        files.write_from(&context, &part, at, chunks).await,
        SOURCE_FAILED,
    )?;
    let mut expected = before[..2 * CHUNK_BYTES].to_vec();
    expected.extend(pattern_chunk(1_000_000, 10));
    expected.extend(pattern_chunk(1_000_010, 10));
    expected.extend(pattern_chunk(1_000_020, 10));
    expect_bytes(
        "the part after the failure",
        &read_all(&*files, &part).await?,
        &expected,
    )?;
    expect_equal(
        "the effects of the failed write",
        context.effects_as_json(),
        vec![file_written(&part, expected.len() as u64)],
    )?;

    // Cancelled before the write: nothing is asked for, nothing changes.
    let (context, cancellation) = new_context();
    cancellation.cancel();
    let (chunks, pulled) = source_of(pattern_chunk(0, 10), 5);
    expect_code(
        "a write of a call cancelled before it",
        files.write_from(&context, &part, 0, chunks).await,
        "cancelled",
    )?;
    expect_equal("the chunks asked for", pulled.get(), 0)?;
    expect_equal(
        "the part's size",
        size_in(&storage, part_name),
        Some(expected.len() as u64),
    )?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;

    // Cancelled while the third chunk is given: it stops at the next, and the part is a prefix.
    let (context, cancellation) = new_context();
    let pulled = Rc::new(Cell::new(0));
    let chunks = source(pulled.clone(), move |index| {
        if index == 2 {
            cancellation.cancel();
        }

        match index {
            0..16 => Step::Chunk(pattern_chunk(2_000_000 + index * 100, 100)),
            _ => Step::Fail(WAITED_PAST_THE_CANCELLATION),
        }
    });
    expect_code(
        "a write cancelled half way",
        files.write_from(&context, &part, 0, chunks).await,
        "cancelled",
    )?;
    expect(
        pulled.get() <= 3 + CANCELLED_WRITE_LOOKAHEAD,
        &format!(
            "a write asks for at most one chunk after the cancellation, not {}",
            pulled.get().saturating_sub(3)
        ),
    )?;
    let kept = read_all(&*files, &part).await?;
    expect(
        kept.len().is_multiple_of(100) && kept.len() >= 200 && kept.len() <= 400,
        &format!(
            "the part holds the chunks stored before the stop, not {}",
            kept.len()
        ),
    )?;
    expect_bytes(
        "the part after the cancellation",
        &kept,
        &(0..kept.len() / 100)
            .flat_map(|index| pattern_chunk(2_000_000 + index * 100, 100))
            .collect::<Vec<u8>>(),
    )?;
    expect_equal(
        "the effects of the cancelled write",
        context.effects_as_json(),
        vec![file_written(&part, kept.len() as u64)],
    )
}

/// `write_from` takes only a part file, `<target>.x-part`, and `promote` only that part with its
/// target: never the target itself, a name that only looks like a part, a part of another target
/// or of another directory. A refusal is `file_path_invalid`, before a chunk is asked for, and
/// changes and reports nothing.
pub async fn write_from_and_promote_refuse_any_path_that_is_not_a_part_of_its_target(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let target = under_test.path("target");
    let other = under_test.path("other");
    let directory = directory_called(under_test, "elsewhere");
    let part = part_of(&target);
    let kept = pattern_chunk(1, 300);
    write_bytes(&*files, &other, b"other's own".to_vec()).await?;
    write_part(&*files, &part, 0, kept.clone(), CHUNK_BYTES).await?;
    let storage = under_test.storage();
    let stored_before = storage();

    let not_parts = [
        target.clone(),
        format!("{target}.part"),
        format!("{target}{PART_SUFFIX}.old"),
        format!("{target}{PART_SUFFIX}x"),
        under_test.path(PART_SUFFIX),
        under_test.path_in(&directory, PART_SUFFIX),
    ];
    for path in &not_parts {
        let (context, _) = new_context();
        let (chunks, pulled) = source_of(b"bytes".to_vec(), 5);

        expect_code(
            &format!("a write from an offset to {path}"),
            files.write_from(&context, path, 0, chunks).await,
            FILE_PATH_INVALID.code,
        )?;
        expect_equal("the chunks asked for", pulled.get(), 0)?;
        expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    }

    let in_another_directory = part_of(&under_test.path_in(&directory, "target"));
    let pairs = [
        (target.clone(), target.clone()),
        (other.clone(), other.clone()),
        (part.clone(), other.clone()),
        (part_of(&other), target.clone()),
        (format!("{target}.part"), target.clone()),
        (in_another_directory, target.clone()),
        (part.clone(), under_test.path_in(&directory, "target")),
        (part.clone(), String::new()),
        (PART_SUFFIX.to_owned(), String::new()),
        // The same name in another case is another path, whether the file system tells or not.
        (part_of(&under_test.path("TARGET")), target.clone()),
        (
            part_of(&under_test.path("Target")),
            under_test.path("target"),
        ),
        // A part of a part is no target to promote to.
        (part_of(&part), part.clone()),
        (
            part_of(&format!("{target}.X-PART")),
            format!("{target}.X-PART"),
        ),
    ];
    for (part_path, target_path) in &pairs {
        let (context, _) = new_context();

        let outcome = files.promote(&context, part_path, target_path).await;
        expect_code(
            &format!("a promotion of {part_path} to {target_path}"),
            outcome,
            FILE_PATH_INVALID.code,
        )?;
        expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    }

    expect_equal("the files in storage", storage(), stored_before)?;
    expect_bytes("the part", &read_all(&*files, &part).await?, &kept)?;
    expect_code(
        "a read of the target, which no refusal made",
        files.read(&target).await.map(|_| ()),
        FILE_NOT_FOUND.code,
    )
}

/// A promote renames the part file onto the target in one step: the target is its old file, or
/// the part's bytes whole, at every moment a bystander looks, never a half; the part is gone and
/// the effect `file_written` says the target and its size, once. A missing part, and a directory
/// as target, are refused with the target as it was.
pub async fn a_promote_puts_the_part_in_the_place_of_the_target_whole_or_not_at_all(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let storage = under_test.storage();
    let old = pattern_chunk(11, 3 * CHUNK_BYTES + 5);
    let new = pattern_chunk(77, 2 * CHUNK_BYTES + 700_007);

    for (name, was) in [("replaced", Some(old.len() as u64)), ("fresh", None)] {
        let target = under_test.path(name);
        let part = part_of(&target);
        if was.is_some() {
            write_bytes(&*files, &target, old.clone()).await?;
        }
        write_part(&*files, &part, 0, new.clone(), CHUNK_BYTES).await?;

        let (context, _) = new_context();
        let done = Cell::new(false);
        let seen: RefCell<Vec<Option<u64>>> = RefCell::default();
        let promoting = async {
            let outcome = files.promote(&context, &part, &target).await;
            done.set(true);

            outcome
        };
        let watching = async {
            while !done.get() {
                seen.borrow_mut().push(size_in(&storage, name));
                yield_once().await;
            }
        };
        let (outcome, ()) = join(promoting, watching).await;
        let written = outcome?;

        expect_equal("the size promoted", written.bytes, new.len() as u64)?;
        for size in seen.borrow().iter() {
            expect(
                *size == was || *size == Some(new.len() as u64),
                &format!(
                    "`{name}` is {was:?} bytes or {} while a promotion runs, not {size:?}",
                    new.len()
                ),
            )?;
        }
        expect_bytes(
            "the target after the promotion",
            &read_all(&*files, &target).await?,
            &new,
        )?;
        expect_equal(
            "the files in storage after the promotion",
            storage()
                .into_iter()
                .filter(|(stored, _)| stored.starts_with(name))
                .collect::<Vec<_>>(),
            vec![(name.to_owned(), new.len() as u64)],
        )?;
        expect_equal(
            "the effects of the promotion",
            context.effects_as_json(),
            vec![file_written(&target, new.len() as u64)],
        )?;
    }

    // A part that is not there: refused, the target as it was.
    let target = under_test.path("kept");
    write_bytes(&*files, &target, old.clone()).await?;
    let (context, _) = new_context();
    expect_code(
        "a promotion of a part that is not there",
        files.promote(&context, &part_of(&target), &target).await,
        FILE_NOT_FOUND.code,
    )?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    expect_bytes("the target", &read_all(&*files, &target).await?, &old)?;

    // A directory is no target to replace.
    let directory = directory_called(under_test, "directory");
    let part = part_of(&directory);
    write_part(&*files, &part, 0, b"part".to_vec(), CHUNK_BYTES).await?;
    let (context, _) = new_context();
    expect_code(
        "a promotion onto a directory",
        files.promote(&context, &part, &directory).await,
        FILE_NOT_REGULAR.code,
    )?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    expect_bytes(
        "the part after the refusal",
        &read_all(&*files, &part).await?,
        b"part",
    )
}

/// A mode seen at an ask for a chunk: the ask's index, the entry's name and its mode.
type ModeSeen = (usize, String, Option<u32>);

/// The mode of a file that is not whole, and of a whole one that replaces nothing.
const OWNER_ONLY: u32 = 0o600;

/// The mode of a file the rows make to be replaced: open to the group and to others, which
/// nothing that is not whole may be.
const OPEN_MODE: u32 = 0o644;

/// The entry called `name` is held with the permission bits `expected`.
fn expect_mode(modes: &Modes, what: &str, name: &str, expected: u32) -> Result<(), Broken> {
    let seen = modes(name).map(|mode| format!("{:04o}", mode & 0o7777));

    expect_equal(what, seen, Some(format!("{expected:04o}")))
}

/// Writes a file at `path` and gives it `mode`; `false` when the storage has no modes.
async fn written_with_mode(
    under_test: &mut dyn FilesUnderTest,
    files: &dyn Files,
    path: &str,
    mode: u32,
) -> Result<bool, Broken> {
    write_bytes(files, path, pattern_chunk(5, 1000)).await?;

    Ok(under_test.set_mode(path, mode))
}

/// A file that is not whole is owner-only (0600): a part made by `write_from` at offset 0, with a
/// target open to others or with none; and a part that is there with an open mode, which
/// `write_from` closes when it opens it to cut or to append, whatever the offset and even when it
/// has nothing to append.
pub async fn an_incomplete_file_is_owner_only(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let modes = under_test.modes();

    // A new part with no target.
    let target = under_test.path("alone");
    let part = part_of(&target);
    let probe = under_test.path("probe");
    if !written_with_mode(under_test, &*files, &probe, OPEN_MODE).await? {
        return Ok(());
    }
    write_part(&*files, &part, 0, pattern_chunk(0, 150_000), 40_000).await?;
    expect_mode(
        &modes,
        "a new part with no target",
        "alone.x-part",
        OWNER_ONLY,
    )?;

    // A new part of a target that is open to others: the part is not.
    let target = under_test.path("wide");
    let part = part_of(&target);
    written_with_mode(under_test, &*files, &target, OPEN_MODE).await?;
    write_part(&*files, &part, 0, pattern_chunk(0, 150_000), 40_000).await?;
    expect_mode(
        &modes,
        "a new part of an open target",
        "wide.x-part",
        OWNER_ONLY,
    )?;
    expect_mode(&modes, "the open target", "wide", OPEN_MODE)?;

    // A part that is there with an open mode: closed by an append, by a cut and by a call that
    // appends nothing.
    for (name, offset, bytes) in [
        ("appended", 100_000, 50),
        ("cut", 30_000, 50),
        ("cut_to_nothing", 0, 0),
        ("touched", 100_000, 0),
    ] {
        let target = under_test.path(name);
        let part = part_of(&target);
        let part_name = format!("{name}{PART_SUFFIX}");
        write_part(&*files, &part, 0, pattern_chunk(0, 100_000), 40_000).await?;
        under_test.set_mode(&part, OPEN_MODE);
        expect_mode(&modes, "the part made open", &part_name, OPEN_MODE)?;
        write_part(&*files, &part, offset, pattern_chunk(7, bytes), 40_000).await?;
        expect_mode(
            &modes,
            &format!("the part `{name}` after a write from {offset}"),
            &part_name,
            OWNER_ONLY,
        )?;
    }

    Ok(())
}

/// A complete file takes the mode of the regular file it replaces, and one that replaces nothing
/// is owner-only: no target, a part that was open and a link included (a link is replaced, and
/// its own bits, which a link has all of, are no mode to take). That the mode is set before the
/// rename is looked at in the system's own tests, which can see the part before it moves; here
/// the target is sampled while a promotion runs, which shows only that its mode never changes
/// from the old file's to another.
pub async fn a_complete_file_takes_the_mode_it_replaces_and_otherwise_is_owner_only(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let modes = under_test.modes();

    // A promotion onto nothing: owner-only, also of a part that was left open.
    let target = under_test.path("promoted_new");
    let part = part_of(&target);
    let probe = under_test.path("probe");
    if !written_with_mode(under_test, &*files, &probe, OPEN_MODE).await? {
        return Ok(());
    }
    write_part(&*files, &part, 0, pattern_chunk(0, 5000), CHUNK_BYTES).await?;
    under_test.set_mode(&part, OPEN_MODE);
    let (context, _) = new_context();
    files.promote(&context, &part, &target).await?;
    expect_mode(
        &modes,
        "a promotion onto nothing",
        "promoted_new",
        OWNER_ONLY,
    )?;

    // A promotion onto an open target: its mode, there at every look while it runs.
    let target = under_test.path("promoted_over");
    let part = part_of(&target);
    written_with_mode(under_test, &*files, &target, OPEN_MODE).await?;
    write_part(
        &*files,
        &part,
        0,
        pattern_chunk(0, 3 * CHUNK_BYTES),
        CHUNK_BYTES,
    )
    .await?;
    expect_mode(
        &modes,
        "the part of an open target",
        "promoted_over.x-part",
        OWNER_ONLY,
    )?;
    let (context, _) = new_context();
    let done = Cell::new(false);
    let seen: RefCell<Vec<Option<u32>>> = RefCell::default();
    let promoting = async {
        let outcome = files.promote(&context, &part, &target).await;
        done.set(true);

        outcome
    };
    let watching = async {
        while !done.get() {
            seen.borrow_mut().push(modes("promoted_over"));
            yield_once().await;
        }
    };
    let (outcome, ()) = join(promoting, watching).await;
    outcome?;
    for mode in seen.borrow().iter() {
        expect_equal(
            "the mode of the target while it is promoted onto",
            *mode,
            Some(OPEN_MODE),
        )?;
    }
    expect_mode(
        &modes,
        "a promotion onto an open target",
        "promoted_over",
        OPEN_MODE,
    )?;

    // A write of a new file.
    let path = under_test.path("written_new");
    write_bytes(&*files, &path, pattern_chunk(0, 5000)).await?;
    expect_mode(&modes, "a write of a new file", "written_new", OWNER_ONLY)?;

    // A write over an open file, and over one that is closed.
    for mode in [OPEN_MODE, 0o640, OWNER_ONLY] {
        let name = format!("written_over_{mode:o}");
        let path = under_test.path(&name);
        written_with_mode(under_test, &*files, &path, mode).await?;
        write_bytes(&*files, &path, pattern_chunk(0, 5000)).await?;
        expect_mode(
            &modes,
            &format!("a write over a file of {mode:04o}"),
            &name,
            mode,
        )?;
    }

    // A link is replaced by a file that is owner-only, by a write and by a promotion, whatever
    // the file it points at is.
    let goal = under_test.path("link_goal");
    written_with_mode(under_test, &*files, &goal, OPEN_MODE).await?;
    let path = under_test.path("written_over_a_link");
    under_test.make_link(&path, &goal);
    write_bytes(&*files, &path, pattern_chunk(0, 5000)).await?;
    expect_mode(
        &modes,
        "a write over a link",
        "written_over_a_link",
        OWNER_ONLY,
    )?;
    expect_mode(
        &modes,
        "the file the link pointed at",
        "link_goal",
        OPEN_MODE,
    )?;

    let path = under_test.path("promoted_over_a_link");
    let part = part_of(&path);
    under_test.make_link(&path, &goal);
    write_part(&*files, &part, 0, pattern_chunk(0, 5000), CHUNK_BYTES).await?;
    under_test.set_mode(&part, OPEN_MODE);
    let (context, _) = new_context();
    files.promote(&context, &part, &path).await?;
    expect_mode(
        &modes,
        "a promotion onto a link",
        "promoted_over_a_link",
        OWNER_ONLY,
    )?;
    expect_mode(
        &modes,
        "the file the link pointed at",
        "link_goal",
        OPEN_MODE,
    )?;

    Ok(())
}

/// The temporary of a write is owner-only from the moment it is created: at every ask for a
/// chunk, the write over an open file has a temporary beside it, and it is 0600.
pub async fn the_temporary_of_a_write_is_owner_only_while_it_is_written(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    const CHUNKS: usize = 6;

    let files = under_test.files();
    let target = under_test.path("replaced");
    if !written_with_mode(under_test, &*files, &target, OPEN_MODE).await? {
        return Ok(());
    }
    let storage = under_test.storage();
    let modes = under_test.modes();
    let seen: Rc<RefCell<Vec<ModeSeen>>> = Rc::default();
    let looking = seen.clone();
    let (context, _) = new_context();
    let chunks = source(Rc::new(Cell::new(0)), move |index| {
        // At the ask, the write has stored every chunk before and waits for this one.
        for (name, _) in storage().into_iter().filter(|(name, _)| name != "replaced") {
            let mode = modes(&name);
            looking.borrow_mut().push((index, name, mode));
        }

        match index < CHUNKS {
            true => Step::Chunk(pattern_chunk(index * CHUNK_BYTES, CHUNK_BYTES)),
            false => Step::End,
        }
    });

    files.write(&context, &target, chunks).await?;

    let seen = seen.borrow();
    expect(
        seen.iter().any(|(index, ..)| *index > 0),
        "a write over a file has a temporary beside the target while the chunks come",
    )?;
    for (index, name, mode) in seen.iter() {
        expect_equal(
            &format!("the mode of `{name}` at the ask for chunk {index}"),
            mode.map(|mode| format!("{mode:04o}")),
            Some(format!("{OWNER_ONLY:04o}")),
        )?;
    }

    Ok(())
}

/// The effect `file_removed` of `path`.
fn file_removed(path: &str) -> serde_json::Value {
    serde_json::json!({"kind": FILE_REMOVED.kind, "path": path})
}

/// A removal of `path` by a call of its own, with the effects it reported.
async fn removed(files: &dyn Files, path: &str) -> Result<Vec<serde_json::Value>, Failure> {
    let (context, _) = new_context();
    files.remove(&context, path).await?;

    Ok(context.effects_as_json())
}

/// A removal takes a regular file away, whatever its size, and leaves the other files; it reports
/// `file_removed` with the path as it was given, once; and the path can be written again.
pub async fn a_remove_takes_a_file_away_and_reports_its_effect(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let storage = under_test.storage();
    let kept = under_test.path("kept");
    write_bytes(&*files, &kept, b"kept".to_vec()).await?;

    for (name, bytes) in [
        ("empty", Vec::new()),
        ("small", b"small".to_vec()),
        ("large", pattern_chunk(3, 3 * CHUNK_BYTES + 1)),
    ] {
        let path = under_test.path(name);
        write_bytes(&*files, &path, bytes).await?;

        expect_equal(
            &format!("the effects of the removal of the {name} file"),
            removed(&*files, &path).await?,
            vec![file_removed(&path)],
        )?;
        expect_code(
            &format!("a read of the {name} file after its removal"),
            files.read(&path).await.map(|_| ()),
            FILE_NOT_FOUND.code,
        )?;
        expect_code(
            &format!("a stat of the {name} file after its removal"),
            files.stat(&path).await.map(|_| ()),
            FILE_NOT_FOUND.code,
        )?;
        expect_equal(
            "the files in storage after the removal",
            storage(),
            vec![("kept".to_owned(), 4)],
        )?;
    }

    // A path that was removed is a path like any other: a write makes a file there again.
    let again = under_test.path("again");
    write_bytes(&*files, &again, b"one".to_vec()).await?;
    removed(&*files, &again).await?;
    write_bytes(&*files, &again, b"two".to_vec()).await?;
    expect_bytes(
        "the file written again",
        &read_all(&*files, &again).await?,
        b"two",
    )?;

    // Removing the same path twice: the second finds nothing, and reports nothing.
    removed(&*files, &again).await?;
    let (context, _) = new_context();
    expect_code(
        "a second removal of the same path",
        files.remove(&context, &again).await,
        FILE_NOT_FOUND.code,
    )?;
    expect_equal(
        "the effects of the second removal",
        context.effects_as_json(),
        Vec::new(),
    )
}

/// A removal of a link takes the link away and not what it points at: the file is still there
/// with its bytes; a link to nothing is removed too.
pub async fn a_remove_takes_a_link_away_and_not_what_it_points_at(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let storage = under_test.storage();
    let pointed_at = under_test.path("pointed-at");
    write_bytes(&*files, &pointed_at, b"still here".to_vec()).await?;
    let link = link_called(under_test, "link", &pointed_at);

    expect_equal(
        "the effects of the removal of a link",
        removed(&*files, &link).await?,
        vec![file_removed(&link)],
    )?;
    expect_code(
        "a stat of the link after its removal",
        files.stat(&link).await.map(|_| ()),
        FILE_NOT_FOUND.code,
    )?;
    expect_bytes(
        "the file the link pointed at",
        &read_all(&*files, &pointed_at).await?,
        b"still here",
    )?;
    expect_equal(
        "the files in storage after the removal of the link",
        storage(),
        vec![("pointed-at".to_owned(), 10)],
    )?;

    let nothing = under_test.path("nothing-there");
    let dangling = link_called(under_test, "dangling", &nothing);
    expect_equal(
        "the effects of the removal of a link to nothing",
        removed(&*files, &dangling).await?,
        vec![file_removed(&dangling)],
    )?;
    expect_code(
        "a stat of the link to nothing after its removal",
        files.stat(&dangling).await.map(|_| ()),
        FILE_NOT_FOUND.code,
    )
}

/// A directory is `file_not_regular` and stays; a path with nothing is `file_not_found`; an empty
/// path and one with a NUL are `file_path_invalid`; none of them reports an effect or changes
/// what the storage holds.
pub async fn a_remove_refuses_a_directory_a_missing_path_and_a_path_that_is_none(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let storage = under_test.storage();
    let directory = directory_called(under_test, "a-directory");
    let inside = under_test.path_in(&directory, "inside");
    write_bytes(&*files, &inside, b"inside".to_vec()).await?;
    let stored_before = storage();

    for (what, path, code) in [
        ("a directory", directory.clone(), FILE_NOT_REGULAR.code),
        (
            "a path with nothing",
            under_test.path("nothing-there"),
            FILE_NOT_FOUND.code,
        ),
        ("an empty path", String::new(), FILE_PATH_INVALID.code),
        (
            "a path with a NUL",
            format!("{}\0", under_test.path("nul")),
            FILE_PATH_INVALID.code,
        ),
    ] {
        let (context, _) = new_context();
        expect_code(
            &format!("the removal of {what}"),
            files.remove(&context, &path).await,
            code,
        )?;
        expect_equal(
            &format!("the effects of the removal of {what}"),
            context.effects_as_json(),
            Vec::new(),
        )?;
        expect_equal(
            &format!("the files in storage after the removal of {what}"),
            storage(),
            stored_before.clone(),
        )?;
    }

    expect_equal(
        "the kind of the directory after its refused removal",
        files.stat(&directory).await?.kind,
        FileKind::Directory,
    )?;
    expect_bytes(
        "the file inside the directory",
        &read_all(&*files, &inside).await?,
        b"inside",
    )
}

/// A call cancelled before the removal ends with `cancelled`, removes nothing and reports
/// nothing.
pub async fn a_remove_of_a_cancelled_call_removes_nothing(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let storage = under_test.storage();
    let path = under_test.path("kept-by-the-cancel");
    write_bytes(&*files, &path, b"kept".to_vec()).await?;
    let stored_before = storage();

    let (context, cancellation) = new_context();
    cancellation.cancel();
    expect_code(
        "a removal of a call cancelled before it",
        files.remove(&context, &path).await,
        "cancelled",
    )?;

    expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    expect_equal("the files in storage", storage(), stored_before)?;
    expect_bytes("the file", &read_all(&*files, &path).await?, b"kept")
}

/// A write over a link and a promotion onto a link replace the link itself and never write
/// through it: the target is a regular file with the new bytes, and the file the link pointed at
/// keeps its bytes. A link in the place of a part file is `file_not_regular` for `write_from` and
/// for `promote`, and what it points at is untouched. A link planted at a path must never
/// redirect what a call writes onto another file.
pub async fn a_write_and_a_promote_over_a_link_replace_it_and_never_write_through_it(
    under_test: &mut dyn FilesUnderTest,
) -> Result<(), Broken> {
    let files = under_test.files();
    let goal = under_test.path("link-goal");
    let goal_bytes = pattern_chunk(1, 777);
    write_bytes(&*files, &goal, goal_bytes.clone()).await?;
    let new = pattern_chunk(50, 3000);

    let written_over = link_called(under_test, "written-over-a-link", &goal);
    write_bytes(&*files, &written_over, new.clone()).await?;
    expect_equal(
        "the kind of a link that was written over",
        files.stat(&written_over).await?.kind,
        FileKind::File,
    )?;
    expect_bytes(
        "the bytes of a link that was written over",
        &read_all(&*files, &written_over).await?,
        &new,
    )?;
    expect_bytes(
        "the file a link pointed at, after a write over the link",
        &read_all(&*files, &goal).await?,
        &goal_bytes,
    )?;

    let promoted_onto = link_called(under_test, "promoted-onto-a-link", &goal);
    let part = part_of(&promoted_onto);
    write_part(&*files, &part, 0, new.clone(), CHUNK_BYTES).await?;
    let (context, _) = new_context();
    files.promote(&context, &part, &promoted_onto).await?;
    expect_equal(
        "the kind of a link that was promoted onto",
        files.stat(&promoted_onto).await?.kind,
        FileKind::File,
    )?;
    expect_bytes(
        "the bytes of a link that was promoted onto",
        &read_all(&*files, &promoted_onto).await?,
        &new,
    )?;
    expect_bytes(
        "the file a link pointed at, after a promotion onto the link",
        &read_all(&*files, &goal).await?,
        &goal_bytes,
    )?;

    // A link where the part file should be is refused by both calls, and nothing is written
    // through it.
    let target = under_test.path("target-of-a-linked-part");
    let linked_part = part_of(&target);
    under_test.make_link(&linked_part, &goal);
    let (context, _) = new_context();
    let (chunks, pulled) = source_of(new.clone(), CHUNK_BYTES);
    expect_code(
        "a write from an offset into a part that is a link",
        files.write_from(&context, &linked_part, 0, chunks).await,
        FILE_NOT_REGULAR.code,
    )?;
    expect_equal("the chunks asked for", pulled.get(), 0)?;
    expect_code(
        "a promotion of a part that is a link",
        files.promote(&context, &linked_part, &target).await,
        FILE_NOT_REGULAR.code,
    )?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    expect_bytes(
        "the file a link in the place of a part pointed at",
        &read_all(&*files, &goal).await?,
        &goal_bytes,
    )?;
    expect_code(
        "a read of the target of the refused promotion",
        files.read(&target).await.map(|_| ()),
        FILE_NOT_FOUND.code,
    )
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
