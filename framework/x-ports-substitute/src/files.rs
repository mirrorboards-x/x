//! Files kept in memory, for a test: the files port of a test that touches no disk (decisions
//! X-19 and X-34). A path is a name in one flat list; a `/` in it makes the directories above it,
//! which exist as long as something lies in them (a test makes an empty one with
//! [`SubstituteFiles::make_directory`], and a link with [`SubstituteFiles::make_link`]); a read
//! gives chunks of at most [`CHUNK_BYTES`]; a write is all or nothing, as the real port's: its
//! chunks go to a temporary entry that is put in the target's place once it is whole, and goes
//! with a failure, a cancellation or a dropped write. The test puts files in and reads them out
//! beside the port.
//!
//! Every file has the time of its last change, told by the clock the files were made with (a
//! [`SteeredClock`], which stands still until the test moves it); a promotion keeps the part's
//! time, as a rename does. A write does not look at the directory above the target: it makes it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use async_trait::async_trait;
use futures::StreamExt as _;
use futures::stream;
use x_core::{CallContext, Failure};
use x_ports::clock::{Clock as _, UnixTime};
use x_ports::files::effects::{report_file_removed, report_file_written};
use x_ports::files::failures::{
    FILE_NOT_FOUND, FILE_NOT_REGULAR, FILE_OFFSET_INVALID, FILE_PATH_INVALID,
};
use x_ports::files::{
    CHUNK_BYTES, FileChunks, FileEntry, FileKind, FileStat, FileWritten, Files, FilesRead,
    checked_part, checked_promotion,
};

use crate::clock::SteeredClock;

/// How many links a path is followed through before it is `file_path_invalid`, as a file
/// system's loop of links is.
const MOST_LINKS: usize = 40;

/// A file: its bytes and the time of the last change.
#[derive(Clone)]
struct Held {
    bytes: Rc<Vec<u8>>,
    modified: UnixTime,
}

#[derive(Default)]
struct State {
    files: BTreeMap<String, Held>,
    /// The links, each to the path it names, which need not name anything.
    links: BTreeMap<String, (String, UnixTime)>,
    /// The directories a test made, with the time they were made at.
    directories: BTreeMap<String, UnixTime>,
    /// The writes in progress: what each holds so far, under the name `.<path>.<number>.tmp`.
    temporaries: BTreeMap<u64, (String, Vec<u8>)>,
    next_temporary: u64,
}

/// Files in memory. A clone shares them, so a test keeps one beside the port it hands out.
#[derive(Clone, Default)]
pub struct SubstituteFiles {
    state: Rc<RefCell<State>>,
    clock: SteeredClock,
}

/// A directory's path as the list of its entries names it: the root is `.` and no `/` ends it.
fn directory_key(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "" if path.starts_with('/') => "/",
        trimmed => trimmed,
    }
}

impl State {
    /// Whether `path` is a directory: the root, one a test made, or one with something in it.
    fn is_directory(&self, path: &str) -> bool {
        let key = directory_key(path);
        let prefix = format!("{}/", key.trim_end_matches('/'));
        let below = |name: &String| name.starts_with(&prefix);

        key == "."
            || key == "/"
            || self.directories.contains_key(key)
            || self.files.keys().any(below)
            || self.links.keys().any(below)
            || self.directories.keys().any(below)
    }

    /// The time of the last change of the directory: the latest of what lies in it, or when it
    /// was made.
    fn directory_modified(&self, path: &str, otherwise: UnixTime) -> UnixTime {
        let key = directory_key(path);
        let prefix = if key == "." {
            String::new()
        } else {
            format!("{}/", key.trim_end_matches('/'))
        };
        let inside = |name: &&String| name.starts_with(&prefix);

        self.files
            .iter()
            .filter(|(name, _)| inside(name))
            .map(|(_, held)| held.modified)
            .chain(
                self.links
                    .iter()
                    .filter(|(name, _)| inside(name))
                    .map(|(_, (_, modified))| *modified),
            )
            .chain(self.directories.get(key).copied())
            .max()
            .unwrap_or(otherwise)
    }

    /// The path a read ends at, once the links are followed.
    fn resolved(&self, path: &str) -> Result<String, Failure> {
        let mut path = path.to_owned();
        for _ in 0..MOST_LINKS {
            match self.links.get(&path) {
                Some((target, _)) => path = target.clone(),
                None => return Ok(path),
            }
        }

        Err(FILE_PATH_INVALID.failure(format!("{path}: too many links")))
    }
}

impl SubstituteFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Files whose times of change are told by `clock`.
    pub fn with_clock(clock: SteeredClock) -> Self {
        Self {
            state: Rc::default(),
            clock,
        }
    }

    /// The clock the times of change come from; a test moves it.
    pub fn clock(&self) -> SteeredClock {
        self.clock.clone()
    }

    /// Puts a file there, as the test's setup does, not as a port's write.
    pub fn put(&self, path: &str, bytes: Vec<u8>) {
        let mut state = self.state.borrow_mut();
        state.links.remove(path);
        state.files.insert(
            path.to_owned(),
            Held {
                bytes: Rc::new(bytes),
                modified: self.clock.now(),
            },
        );
    }

    /// Takes the file or the link at `path` away, as the test's setup does.
    pub fn take_away(&self, path: &str) {
        let mut state = self.state.borrow_mut();
        state.files.remove(path);
        state.links.remove(path);
    }

    /// Makes an empty directory at `path`, as the test's setup does.
    pub fn make_directory(&self, path: &str) {
        self.state
            .borrow_mut()
            .directories
            .insert(directory_key(path).to_owned(), self.clock.now());
    }

    /// Makes a link at `path` to `target`, which need not name anything, as the test's setup
    /// does.
    pub fn make_link(&self, path: &str, target: &str) {
        self.state
            .borrow_mut()
            .links
            .insert(path.to_owned(), (target.to_owned(), self.clock.now()));
    }

    /// The bytes of the file at `path`, if there is one.
    pub fn get(&self, path: &str) -> Option<Vec<u8>> {
        self.state
            .borrow()
            .files
            .get(path)
            .map(|held| held.bytes.as_ref().clone())
    }

    /// Everything stored, by name, with its size: the files, then the writes in progress under
    /// their temporary names, as a directory listing shows them.
    pub fn stored(&self) -> Vec<(String, u64)> {
        let state = self.state.borrow();
        let mut stored: Vec<(String, u64)> = state
            .files
            .iter()
            .map(|(path, held)| (path.clone(), held.bytes.len() as u64))
            .chain(state.temporaries.iter().map(|(number, (path, bytes))| {
                (format!(".{path}.{number}.tmp"), bytes.len() as u64)
            }))
            .collect();
        stored.sort();

        stored
    }

    fn check(path: &str) -> Result<(), Failure> {
        if path.is_empty() || path.contains('\0') {
            return Err(FILE_PATH_INVALID
                .failure(format!("{path:?} is no path: it is empty or holds a NUL")));
        }

        Ok(())
    }

    /// The file a read of `path` reads, links followed: a missing one is `file_not_found`, a
    /// directory `file_not_regular`.
    fn held_at(&self, path: &str) -> Result<Held, Failure> {
        Self::check(path)?;
        let state = self.state.borrow();
        let resolved = state.resolved(path)?;

        if let Some(held) = state.files.get(&resolved) {
            return Ok(held.clone());
        }
        if state.is_directory(&resolved) {
            return Err(
                FILE_NOT_REGULAR.failure(format!("{path} is a directory, not a file of bytes"))
            );
        }

        Err(FILE_NOT_FOUND.failure(format!("no file lies at {path:?}")))
    }

    /// The chunks of `held` from `offset`.
    fn chunks_from(held: Held, offset: u64) -> FileChunks {
        let chunks = stream::unfold(offset as usize, move |offset| {
            let bytes = held.bytes.clone();
            async move {
                let rest = bytes.get(offset..).filter(|rest| !rest.is_empty())?;
                let chunk = &rest[..rest.len().min(CHUNK_BYTES)];

                Some((Ok(chunk.to_vec()), offset + chunk.len()))
            }
        });

        Box::pin(chunks)
    }
}

/// A write in progress: its temporary entry goes when the write ends, however it ends.
struct Temporary {
    state: Rc<RefCell<State>>,
    number: u64,
}

impl Temporary {
    fn open(state: &Rc<RefCell<State>>, path: &str) -> Self {
        let mut inner = state.borrow_mut();
        let number = inner.next_temporary;
        inner.next_temporary += 1;
        inner
            .temporaries
            .insert(number, (path.to_owned(), Vec::new()));

        Self {
            state: state.clone(),
            number,
        }
    }

    fn append(&self, chunk: &[u8]) {
        if let Some((_, held)) = self.state.borrow_mut().temporaries.get_mut(&self.number) {
            held.extend_from_slice(chunk);
        }
    }

    /// Puts what the temporary holds in the target's place, with the time `modified`.
    fn put_in_place(&self, modified: UnixTime) -> u64 {
        let mut state = self.state.borrow_mut();
        let (path, bytes) = state
            .temporaries
            .remove(&self.number)
            .expect("the temporary of a write in progress is there");
        let size = bytes.len() as u64;
        state.links.remove(&path);
        state.files.insert(
            path,
            Held {
                bytes: Rc::new(bytes),
                modified,
            },
        );

        size
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        self.state.borrow_mut().temporaries.remove(&self.number);
    }
}

/// The change of a part file by one `write_from`: it reports the effect of what the call
/// changed when the call ends, however it ends, with the part's size then.
struct PartChange<'a> {
    context: &'a CallContext,
    path: &'a str,
    size: u64,
    changed: bool,
}

impl Drop for PartChange<'_> {
    fn drop(&mut self) {
        if self.changed {
            report_file_written(self.context, self.path, self.size);
        }
    }
}

#[async_trait(?Send)]
impl FilesRead for SubstituteFiles {
    async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
        Ok(Self::chunks_from(self.held_at(path)?, 0))
    }

    async fn read_from(&self, path: &str, offset: u64) -> Result<FileChunks, Failure> {
        let held = self.held_at(path)?;
        if offset > held.bytes.len() as u64 {
            return Err(FILE_OFFSET_INVALID.failure(format!(
                "{path} has {} bytes, which an offset of {offset} lies past",
                held.bytes.len()
            )));
        }

        Ok(Self::chunks_from(held, offset))
    }

    async fn stat(&self, path: &str) -> Result<FileStat, Failure> {
        Self::check(path)?;
        let state = self.state.borrow();

        // A path with a separator after it is what a link there points at, as a file system
        // reads it: a directory, or `file_path_invalid` for a file.
        if let Some(without) = path.strip_suffix('/').filter(|without| !without.is_empty()) {
            let resolved = state.resolved(without)?;
            if state.files.contains_key(&resolved) {
                return Err(FILE_PATH_INVALID.failure(format!("{path} is a file, not a directory")));
            }
            if state.is_directory(&resolved) {
                return Ok(FileStat {
                    kind: FileKind::Directory,
                    size: 0,
                    modified: state.directory_modified(&resolved, self.clock.now()),
                });
            }

            return Err(FILE_NOT_FOUND.failure(format!("nothing lies at {path:?}")));
        }

        if let Some((_, modified)) = state.links.get(path) {
            return Ok(FileStat {
                kind: FileKind::Other,
                size: 0,
                modified: *modified,
            });
        }
        if let Some(held) = state.files.get(path) {
            return Ok(FileStat {
                kind: FileKind::File,
                size: held.bytes.len() as u64,
                modified: held.modified,
            });
        }
        if state.is_directory(path) {
            return Ok(FileStat {
                kind: FileKind::Directory,
                size: 0,
                modified: state.directory_modified(path, self.clock.now()),
            });
        }

        Err(FILE_NOT_FOUND.failure(format!("nothing lies at {path:?}")))
    }

    async fn list(&self, directory: &str) -> Result<Vec<FileEntry>, Failure> {
        Self::check(directory)?;
        let state = self.state.borrow();
        let resolved = state.resolved(directory)?;

        if state.files.contains_key(&resolved) {
            return Err(
                FILE_PATH_INVALID.failure(format!("{directory} is a file, not a directory"))
            );
        }
        if !state.is_directory(&resolved) {
            return Err(FILE_NOT_FOUND.failure(format!("no directory lies at {directory:?}")));
        }

        let key = directory_key(&resolved);
        let prefix = if key == "." {
            String::new()
        } else {
            format!("{}/", key.trim_end_matches('/'))
        };
        let mut entries: BTreeMap<String, FileStat> = BTreeMap::new();
        let mut directories: BTreeSet<String> = BTreeSet::new();
        let paths = state
            .files
            .keys()
            .chain(state.links.keys())
            .chain(state.directories.keys());

        for path in paths {
            let Some(rest) = path.strip_prefix(&prefix).filter(|rest| !rest.is_empty()) else {
                continue;
            };
            match rest.split_once('/') {
                Some((name, _)) => {
                    directories.insert(name.to_owned());
                }
                None => {
                    let stat = if let Some((_, modified)) = state.links.get(path) {
                        FileStat {
                            kind: FileKind::Other,
                            size: 0,
                            modified: *modified,
                        }
                    } else if let Some(held) = state.files.get(path) {
                        FileStat {
                            kind: FileKind::File,
                            size: held.bytes.len() as u64,
                            modified: held.modified,
                        }
                    } else {
                        directories.insert(rest.to_owned());
                        continue;
                    };
                    entries.insert(rest.to_owned(), stat);
                }
            }
        }
        for name in directories {
            let path = format!("{prefix}{name}");
            entries.insert(
                name,
                FileStat {
                    kind: FileKind::Directory,
                    size: 0,
                    modified: state.directory_modified(&path, self.clock.now()),
                },
            );
        }

        Ok(entries
            .into_iter()
            .map(|(name, stat)| FileEntry { name, stat })
            .collect())
    }
}

#[async_trait(?Send)]
impl Files for SubstituteFiles {
    async fn write(
        &self,
        context: &CallContext,
        path: &str,
        mut chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        Self::check(path)?;
        if self.state.borrow().is_directory(path) && !self.state.borrow().links.contains_key(path) {
            return Err(FILE_NOT_REGULAR.failure(format!("{path} is a directory")));
        }

        let temporary = Temporary::open(&self.state, path);
        loop {
            if context.cancellation().is_cancelled() {
                return Err(Failure::cancelled());
            }

            let next = context
                .until_cancelled(async { chunks.next().await.transpose() })
                .await?;
            match next {
                Some(chunk) => temporary.append(&chunk),
                None => break,
            }
        }

        let bytes = temporary.put_in_place(self.clock.now());
        report_file_written(context, path, bytes);

        Ok(FileWritten { bytes })
    }

    async fn write_from(
        &self,
        context: &CallContext,
        part: &str,
        offset: u64,
        mut chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        checked_part(part)?;
        let held_before = {
            let state = self.state.borrow();
            if state.links.contains_key(part) {
                return Err(FILE_NOT_REGULAR.failure(format!("{part} is a link")));
            }
            if state.is_directory(part) && !state.files.contains_key(part) {
                return Err(FILE_NOT_REGULAR.failure(format!("{part} is a directory")));
            }

            state.files.get(part).cloned()
        };
        let length = held_before
            .as_ref()
            .map_or(0, |held| held.bytes.len() as u64);
        if offset > length {
            return Err(FILE_OFFSET_INVALID.failure(format!(
                "{part} has {length} bytes, which an offset of {offset} lies past"
            )));
        }
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        // The part is cut, or made, before the first chunk is asked for.
        let mut change = PartChange {
            context,
            path: part,
            size: offset,
            changed: held_before.is_none() || offset < length,
        };
        if change.changed {
            let mut kept = held_before.map_or_else(Vec::new, |held| held.bytes.as_ref().clone());
            kept.truncate(offset as usize);
            self.put(part, kept);
        }

        loop {
            if context.cancellation().is_cancelled() {
                return Err(Failure::cancelled());
            }

            let next = context
                .until_cancelled(async { chunks.next().await.transpose() })
                .await?;
            let Some(chunk) = next else {
                break;
            };
            if chunk.is_empty() {
                continue;
            }

            let mut kept = self.get(part).unwrap_or_default();
            kept.extend_from_slice(&chunk);
            change.size = kept.len() as u64;
            change.changed = true;
            self.put(part, kept);
        }

        Ok(FileWritten { bytes: change.size })
    }

    async fn promote(
        &self,
        context: &CallContext,
        part: &str,
        target: &str,
    ) -> Result<FileWritten, Failure> {
        checked_promotion(part, target)?;
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        let bytes = {
            let mut state = self.state.borrow_mut();
            if state.links.contains_key(part) {
                return Err(FILE_NOT_REGULAR.failure(format!("{part} is a link")));
            }
            let Some(held) = state.files.get(part).cloned() else {
                return Err(match state.is_directory(part) {
                    true => FILE_NOT_REGULAR.failure(format!("{part} is a directory")),
                    false => FILE_NOT_FOUND.failure(format!("no part file lies at {part:?}")),
                });
            };
            if state.is_directory(target) && !state.links.contains_key(target) {
                return Err(FILE_NOT_REGULAR.failure(format!("{target} is a directory")));
            }

            let bytes = held.bytes.len() as u64;
            state.files.remove(part);
            state.links.remove(target);
            state.files.insert(target.to_owned(), held);

            bytes
        };
        report_file_written(context, target, bytes);

        Ok(FileWritten { bytes })
    }

    async fn remove(&self, context: &CallContext, path: &str) -> Result<(), Failure> {
        Self::check(path)?;
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        {
            let mut state = self.state.borrow_mut();
            // A link goes by itself, whatever it points at.
            if state.links.remove(path).is_none() && state.files.remove(path).is_none() {
                return Err(match state.is_directory(path) {
                    true => FILE_NOT_REGULAR.failure(format!("{path} is a directory")),
                    false => FILE_NOT_FOUND.failure(format!("no file lies at {path:?}")),
                });
            }
        }
        report_file_removed(context, path);

        Ok(())
    }
}
