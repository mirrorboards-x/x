//! The system's files port (decision X-34): a file of the file system read in chunks and written
//! from chunks through Tokio's asynchronous file I/O, which runs a blocking call on the runtime's
//! pool, so nothing here blocks the thread of the flow.
//!
//! The path is given to the file system as it is (see [`x_ports::files`]): relative to the
//! working directory, `..` and absolute paths allowed, no `~`, no glob, and the file system's own
//! reading of links in the directories above the file.
//!
//! - A read opens the path with `O_NONBLOCK` (a link is followed), so that a FIFO never waits for
//!   its writer, and looks at the type of what it holds open, not of the path: a directory or
//!   a special file is `file_not_regular`, so there is no gap between the look and the open for
//!   the file to change in. It reads until a chunk is full or the file ends, so every chunk but
//!   the last has [`CHUNK_BYTES`] bytes.
//! - A write puts the chunks in a temporary file in the target's directory, created beside it
//!   with a name nothing else has (`create_new`, which never follows a link), flushes it and
//!   renames it over the target, which the file system does in one step: the target is the old
//!   file or the whole new one, never half of it. The temporary is removed on every other way
//!   out, also when the future is dropped. The opening of the temporary and, apart from it, the
//!   rename and the report of the effect are plain synchronous calls with no wait between them,
//!   so a dropped future cannot leave a file nobody guards or a rename nobody reports.
//!
//! - A read from an offset opens as a read does, takes the size from the open file, refuses an
//!   offset past it and seeks to it; a stat looks at the path with `lstat`, so a link is `other`;
//!   a list reads the directory and takes each entry's own `lstat`, and sorts by the bytes of the
//!   names.
//! - A write from an offset works in place on the part file (`<target>.x-part`): it opens it
//!   without following a link, cuts it to the offset, writes each chunk and `fsync`s the file
//!   before it asks for the next. A call that changed the part reports `file_written` for it, as
//!   a guard that reports when the call ends however it ends. A promotion looks at the part and
//!   the target as a write looks at its target, then renames the part onto the target.
//!
//! - A removal looks at the path with `lstat` and takes a regular file or a link away with
//!   `unlink`, which never follows the link; a directory or a special file is `file_not_regular`.
//!   It waits for no write in flight and reports `file_removed`.
//!
//! What a replacement means, which a write in place would not: the directory of the target must
//! be writable (a file the person may write in a directory they may not is refused); the new
//! file has a new inode, so the target loses its hard links (they keep the old content), its
//! owner and group are the writer's and its extended attributes are gone. A link at the target
//! is replaced, never written through. A target that is neither a regular file nor a link (a FIFO,
//! a socket, a device, a directory) is `file_not_regular`, and a regular one without the owner's
//! write permission is `file_access_denied`.
//!
//! Modes (Unix; the rule is the trait's, in [`x_ports::files::Files`]): a file that is not whole
//! is owner-only (0600) from the moment it exists, so the temporary of a write and a part made or
//! opened by a write from an offset are never readable by others; a part that is there with
//! another mode is made 0600 when the write opens it. A whole file takes the mode of the regular
//! file it replaces, set on the open handle before the rename, so no look sees the content with
//! another mode; one that replaces nothing (no target, or a link) stays 0600. Every mode is set
//! on the handle, as a mode given at creation passes through the umask. Elsewhere there are no
//! such bits: the part and the temporary take the permissions of the regular file they will
//! replace, if there is one.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use futures::StreamExt as _;
use futures::stream;
use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _};
use tokio::sync::OwnedMutexGuard;
use x_core::{CallContext, ErrorCode, Failure};
use x_ports::clock::UnixTime;
use x_ports::files::effects::{report_file_removed, report_file_written};
use x_ports::files::failures::{
    FILE_ACCESS_DENIED, FILE_NOT_FOUND, FILE_NOT_REGULAR, FILE_OFFSET_INVALID, FILE_PATH_INVALID,
    FILE_READ_FAILED, FILE_WRITE_FAILED,
};
use x_ports::files::{
    CHUNK_BYTES, FileChunks, FileEntry, FileKind, FileStat, FileWritten, Files, FilesRead,
    PART_SUFFIX, checked_part, checked_promotion,
};

/// How many bytes a write from an offset may have stored without making them durable: it
/// `fsync`s the part at least every 8 MiB and at the end of the call (decision X-34).
pub const SYNC_EVERY_BYTES: u64 = 8 * 1024 * 1024;

/// The mode of a file that is not whole, and of a whole one that replaces nothing.
#[cfg(unix)]
const OWNER_ONLY: u32 = 0o600;

#[doc(hidden)]
/// The seam around what a write of a part file does to the file system: the opening, the
/// storing of bytes and the making of them durable. The system's own is [`StdPartStore`]; a test
/// puts one that counts, or waits, around the same calls.
pub trait PartStore: Send + Sync {
    /// Opens `path` with `options`.
    fn open(&self, options: &std::fs::OpenOptions, path: &Path) -> std::io::Result<std::fs::File> {
        options.open(path)
    }

    /// Stores `bytes` in `file` from `at`.
    fn store(&self, file: &std::fs::File, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::{Seek as _, Write as _};

        let mut file = file;
        file.seek(SeekFrom::Start(at))?;
        file.write_all(bytes)
    }

    /// Makes what `file` holds durable: `fsync`.
    fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
        file.sync_all()
    }
}

/// The file system itself.
#[doc(hidden)]
pub struct StdPartStore;

impl PartStore for StdPartStore {}

/// The files of the operating system.
pub struct SystemFiles {
    store: Arc<dyn PartStore>,
}

impl SystemFiles {
    pub fn new() -> Self {
        Self::with_part_store(Arc::new(StdPartStore))
    }

    /// Files whose part files are opened, written and synced through `store`.
    #[doc(hidden)]
    pub fn with_part_store(store: Arc<dyn PartStore>) -> Self {
        Self { store }
    }
}

impl Default for SystemFiles {
    fn default() -> Self {
        Self::new()
    }
}

/// The path, or `file_path_invalid` for one that names nothing: empty, or with a NUL.
fn checked(path: &str) -> Result<&Path, Failure> {
    if path.is_empty() || path.contains('\0') {
        return Err(
            FILE_PATH_INVALID.failure(format!("{path:?} is no path: it is empty or holds a NUL"))
        );
    }

    Ok(Path::new(path))
}

/// The port's failure for an I/O error before the file is open (the path's own errors, the
/// opening, the look at what is there): the file system's refusal of the path is
/// `file_path_invalid`, a socket or a device that cannot be opened `file_not_regular`, a missing file or directory `file_not_found`, a refused access
/// `file_access_denied`, any other error `otherwise`.
fn failure_before_open(path: &str, error: &std::io::Error, otherwise: ErrorCode) -> Failure {
    #[cfg(unix)]
    if let Some(number) = error.raw_os_error() {
        if [libc::ENOTDIR, libc::ELOOP, libc::ENAMETOOLONG].contains(&number) {
            return FILE_PATH_INVALID.failure(format!("{path}: {error}"));
        }
        // Opening a socket: `EOPNOTSUPP` on macOS, `ENXIO` on Linux.
        if [libc::EOPNOTSUPP, libc::ENXIO].contains(&number) {
            return not_regular(path, "a socket or a device");
        }
    }

    let code = match error.kind() {
        std::io::ErrorKind::NotFound => FILE_NOT_FOUND,
        std::io::ErrorKind::PermissionDenied => FILE_ACCESS_DENIED,
        _ => otherwise,
    };

    code.failure(format!("{path}: {error}"))
}

/// Whether the owner may not write the file: no owner's write bit on a Unix system, where
/// `readonly()` is the stricter "nobody may"; the read-only attribute elsewhere.
fn is_read_only(metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        metadata.permissions().mode() & 0o200 == 0
    }
    #[cfg(not(unix))]
    {
        metadata.permissions().readonly()
    }
}

/// The permissions a file has while it is not whole: owner-only (0600) on Unix, whatever the
/// process's umask and whatever the target is. Elsewhere there are no such bits, and the file has
/// the permissions of the regular file it will replace, if there is one.
fn incomplete_permissions(target: Option<std::fs::Permissions>) -> Option<std::fs::Permissions> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let _ = target;

        Some(std::fs::Permissions::from_mode(OWNER_ONLY))
    }
    #[cfg(not(unix))]
    {
        target
    }
}

/// The permissions a file gets when it is put in place: those of the regular file it replaces;
/// a file that replaces nothing is owner-only (0600) on Unix, and elsewhere is left as it is.
fn complete_permissions(replaced: Option<std::fs::Permissions>) -> Option<std::fs::Permissions> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        replaced.or_else(|| Some(std::fs::Permissions::from_mode(OWNER_ONLY)))
    }
    #[cfg(not(unix))]
    {
        replaced
    }
}

fn not_regular(path: &str, what: &str) -> Failure {
    FILE_NOT_REGULAR.failure(format!("{path} is {what}, not a file of bytes"))
}

/// The file at `path` open for reading, and what it is, looked at on the open handle, not the
/// path: a directory or a special file is `file_not_regular`.
async fn open_regular(path: &str) -> Result<(File, std::fs::Metadata), Failure> {
    let target = checked(path)?;

    let mut options = OpenOptions::new();
    options.read(true);
    // A FIFO opened for reading waits for a writer, unless the open does not wait.
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK);
    let file = options
        .open(target)
        .await
        .map_err(|error| failure_before_open(path, &error, FILE_READ_FAILED))?;
    let metadata = file
        .metadata()
        .await
        .map_err(|error| failure_before_open(path, &error, FILE_READ_FAILED))?;
    if !metadata.is_file() {
        return Err(not_regular(path, "a directory or a special file"));
    }

    Ok((file, metadata))
}

/// The chunks of `file`, read to its end from where it is: until a chunk is full or the file
/// ends, so every chunk but the last has [`CHUNK_BYTES`] bytes.
fn chunks_of(file: File, path: &str) -> FileChunks {
    let path = path.to_owned();
    let chunks = stream::unfold(Some((file, path)), |state| async move {
        let (mut file, path) = state?;
        let mut chunk = vec![0; CHUNK_BYTES];
        let mut filled = 0;

        while filled < CHUNK_BYTES {
            match file.read(&mut chunk[filled..]).await {
                Ok(0) => break,
                Ok(read) => filled += read,
                Err(error) => {
                    let failure = FILE_READ_FAILED.failure(format!("{path}: {error}"));

                    return Some((Err(failure), None));
                }
            }
        }
        if filled == 0 {
            return None;
        }
        chunk.truncate(filled);

        Some((Ok(chunk), Some((file, path))))
    });

    Box::pin(chunks)
}

/// A time of the file system as the port tells it.
fn unix_time(time: SystemTime) -> UnixTime {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => UnixTime {
            seconds: since.as_secs() as i64,
            nanoseconds: since.subsec_nanos(),
        },
        // Before 1970 the seconds count down and the nanoseconds stay below one second.
        Err(before) => {
            let before = before.duration();
            let (seconds, nanoseconds) = (before.as_secs() as i64, before.subsec_nanos());

            match nanoseconds {
                0 => UnixTime {
                    seconds: -seconds,
                    nanoseconds: 0,
                },
                _ => UnixTime {
                    seconds: -seconds - 1,
                    nanoseconds: 1_000_000_000 - nanoseconds,
                },
            }
        }
    }
}

/// What the metadata of a path, not followed through a link, tells.
fn stat_of(path: &str, metadata: &std::fs::Metadata) -> Result<FileStat, Failure> {
    let kind = if metadata.is_file() {
        FileKind::File
    } else if metadata.is_dir() {
        FileKind::Directory
    } else {
        FileKind::Other
    };
    let modified = metadata.modified().map_err(|error| {
        FILE_READ_FAILED.failure(format!(
            "{path}: the time of its change is unknown: {error}"
        ))
    })?;

    Ok(FileStat {
        kind,
        size: if kind == FileKind::File {
            metadata.len()
        } else {
            0
        },
        modified: unix_time(modified),
    })
}

#[async_trait(?Send)]
impl FilesRead for SystemFiles {
    async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
        let (file, _) = open_regular(path).await?;

        Ok(chunks_of(file, path))
    }

    async fn read_from(&self, path: &str, offset: u64) -> Result<FileChunks, Failure> {
        let (mut file, metadata) = open_regular(path).await?;
        if offset > metadata.len() {
            return Err(FILE_OFFSET_INVALID.failure(format!(
                "{path} has {} bytes, which an offset of {offset} lies past",
                metadata.len()
            )));
        }
        file.seek(SeekFrom::Start(offset))
            .await
            .map_err(|error| FILE_READ_FAILED.failure(format!("{path}: {error}")))?;

        Ok(chunks_of(file, path))
    }

    async fn stat(&self, path: &str) -> Result<FileStat, Failure> {
        let target = checked(path)?;
        let metadata = fs::symlink_metadata(target)
            .await
            .map_err(|error| failure_before_open(path, &error, FILE_READ_FAILED))?;

        stat_of(path, &metadata)
    }

    async fn list(&self, directory: &str) -> Result<Vec<FileEntry>, Failure> {
        let target = checked(directory)?;
        let mut reading = fs::read_dir(target)
            .await
            .map_err(|error| failure_before_open(directory, &error, FILE_READ_FAILED))?;
        let mut entries = Vec::new();

        while let Some(entry) = reading
            .next_entry()
            .await
            .map_err(|error| FILE_READ_FAILED.failure(format!("{directory}: {error}")))?
        {
            let name = entry.file_name().into_string().map_err(|name| {
                FILE_READ_FAILED.failure(format!(
                    "{directory} holds the name {name:?}, which is no UTF-8 and no path of this port"
                ))
            })?;
            // The entry's own look: a link is not followed. An entry that went in the meantime is
            // not listed.
            let metadata = match entry.metadata().await {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(FILE_READ_FAILED.failure(format!("{directory}/{name}: {error}")));
                }
            };
            let stat = stat_of(&format!("{directory}/{name}"), &metadata)?;

            entries.push(FileEntry { name, stat });
        }
        entries.sort_by(|left, right| left.name.as_bytes().cmp(right.name.as_bytes()));

        Ok(entries)
    }
}

/// The temporary file of a write: removed unless the write took it to the target's place. It is
/// made, armed, right after the file it names was created, and never before.
struct Temporary {
    path: PathBuf,
    in_place: bool,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.in_place {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The most bytes of the target's name the temporary borrows: the rest of the 255 bytes a name
/// may have is the dot, the dot before the random part, its 16 characters and `.tmp`.
const BORROWED_NAME_BYTES: usize = 255 - 1 - 1 - 16 - 4;

/// The name of the temporary beside `target`: hidden, named after the target (the first
/// [`BORROWED_NAME_BYTES`] bytes of its name), with a random part, so it neither clashes nor
/// looks like a result.
fn temporary_beside(path: &str, target: &Path) -> Result<PathBuf, Failure> {
    let Some(name) = target.file_name() else {
        return Err(not_regular(
            path,
            "no name of a file (it ends in `..`, or is a root)",
        ));
    };

    let mut random = [0_u8; 8];
    getrandom::fill(&mut random).map_err(|error| {
        FILE_WRITE_FAILED.failure(format!(
            "{path}: no name for a temporary file, the system's generator failed: {error}"
        ))
    })?;
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();

    let name = name.to_string_lossy();
    let mut borrowed = BORROWED_NAME_BYTES.min(name.len());
    while !name.is_char_boundary(borrowed) {
        borrowed -= 1;
    }

    Ok(target.with_file_name(format!(".{}.{suffix}.tmp", &name[..borrowed])))
}

fn offset_past_the_end(path: &str, length: u64, offset: u64) -> Failure {
    FILE_OFFSET_INVALID.failure(format!(
        "{path} has {length} bytes, which an offset of {offset} lies past"
    ))
}

fn write_failed(path: &str, error: &std::io::Error) -> Failure {
    FILE_WRITE_FAILED.failure(format!("{path}: {error}"))
}

/// What one `write_from` has done to its part file, for the effect it reports.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PartState {
    /// Nothing yet, or the call has seen that it changed nothing.
    Untouched,
    /// The file system is opening the part, or cutting it: it may have made it.
    Opening,
    /// The part changed, or a chunk is being stored: `size` is the most it may hold.
    Changed,
}

/// The change one `write_from` made to its part file: it reports the effect when the call ends,
/// however it ends (an answer, a failure, a cancellation, a drop), if the part changed or may
/// have, with the most the part can hold then. It is armed before the part is opened, so no
/// change goes unreported.
struct PartChange<'a> {
    context: &'a CallContext,
    path: &'a str,
    state: Cell<PartState>,
    size: Cell<u64>,
}

impl Drop for PartChange<'_> {
    fn drop(&mut self) {
        match self.state.get() {
            PartState::Untouched => {}
            PartState::Opening => {
                // The most the part can hold: what it held, which is the file system's to say.
                let held =
                    std::fs::symlink_metadata(self.path).map_or(0, |metadata| metadata.len());
                report_file_written(self.context, self.path, held.max(self.size.get()));
            }
            PartState::Changed => report_file_written(self.context, self.path, self.size.get()),
        }
    }
}

/// What names a file for the lock: its device and inode, so every spelling of a path, and every
/// case of it on a file system that ignores case, is the same lock. Where there are no inodes the
/// path as given stands in.
type FileKey = (u64, u64);

fn key_of(file: &std::fs::File, path: &str) -> std::io::Result<FileKey> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;

        let _ = path;
        let metadata = file.metadata()?;

        Ok((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        use std::hash::{DefaultHasher, Hash as _, Hasher as _};

        let _ = file;
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);

        Ok((0, hasher.finish()))
    }
}

/// The locks of the files a write has under way: a store in flight holds its file's lock until it
/// is done, also when the call that began it was dropped, so a later call on the same file waits
/// for it. A lock nobody holds is dropped from the list when the next one is looked up.
fn lock_of(key: FileKey) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<FileKey, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();

    let mut locks = LOCKS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);

    locks.entry(key).or_default().clone()
}

/// One call's way to the blocking pool: a job that was begun is never left half done by a drop,
/// and a job still waiting for its turn when the call is dropped does not run at all. Jobs that
/// change the part run under the part's lock, which is known once the part is open.
struct Blocking {
    lock: Option<Arc<tokio::sync::Mutex<()>>>,
    abandoned: Arc<AtomicBool>,
}

impl Blocking {
    fn new() -> Self {
        Self {
            lock: None,
            abandoned: Arc::new(AtomicBool::new(false)),
        }
    }

    /// From now on jobs run under the lock of the file `key`.
    fn lock_on(&mut self, key: FileKey) {
        self.lock = Some(lock_of(key));
    }

    /// Runs `job` with no lock: the opening, which does not change what a store has under way.
    async fn run_unlocked<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> Result<T, Failure> + Send + 'static,
    ) -> Result<T, Failure> {
        let abandoned = self.abandoned.clone();

        tokio::task::spawn_blocking(move || {
            if abandoned.load(Ordering::SeqCst) {
                return Err(Failure::cancelled());
            }

            job()
        })
        .await
        .map_err(|error| {
            FILE_WRITE_FAILED.failure(format!("the file system's task ended: {error}"))
        })?
    }

    /// Runs `job` with the lock held; the lock is given back with its answer, for a caller that
    /// has more to do under it, and is let go with the job when the call is dropped.
    async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> Result<T, Failure> + Send + 'static,
    ) -> Result<(T, OwnedMutexGuard<()>), Failure> {
        let lock = self
            .lock
            .clone()
            .expect("the part is open before a locked job");
        let guard = lock.lock_owned().await;
        let abandoned = self.abandoned.clone();

        let (outcome, guard) = tokio::task::spawn_blocking(move || {
            if abandoned.load(Ordering::SeqCst) {
                return (Err(Failure::cancelled()), guard);
            }

            (job(), guard)
        })
        .await
        .map_err(|error| {
            FILE_WRITE_FAILED.failure(format!("the file system's task ended: {error}"))
        })?;

        Ok((outcome?, guard))
    }
}

impl Drop for Blocking {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::SeqCst);
    }
}

/// What the target of the part `part` is, if that is a regular file: the write refuses one the
/// owner may not write.
fn regular_target_of(part: &str) -> Option<std::fs::Metadata> {
    let target = part.strip_suffix(PART_SUFFIX)?;

    std::fs::symlink_metadata(target)
        .ok()
        .filter(std::fs::Metadata::is_file)
}

/// The failure of the opening of a part: a link met there is a link, not a path the file system
/// cannot take.
fn part_open_failure(path: &str, error: &std::io::Error) -> Failure {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ELOOP) {
        return not_regular(path, "a link, no file of bytes for a part");
    }

    failure_before_open(path, error, FILE_WRITE_FAILED)
}

/// A failure of the opening of a part, and whether the part may have changed before it: only a
/// refusal that comes before the part is touched says it did not.
struct Refusal {
    failure: Failure,
    touched: bool,
}

impl Refusal {
    fn before(failure: Failure) -> Self {
        Self {
            failure,
            touched: false,
        }
    }

    fn after(failure: Failure, touched: bool) -> Self {
        Self { failure, touched }
    }
}

/// A part file opened for writing, not yet cut.
#[derive(Clone)]
struct OpenedPart {
    file: Arc<std::fs::File>,
    key: FileKey,
    /// Whether it was not there before.
    made: bool,
    /// The permissions of a part that is not whole: owner-only (0600) on Unix; elsewhere those of
    /// its target, if that is a regular file.
    permissions: Option<std::fs::Permissions>,
}

/// Looks at the part, refuses what is refused before anything is touched (a link or a special
/// file, an offset past its end, a target the owner may not write), and opens it without
/// following a link and without waiting for a FIFO's reader, owner-only if it makes it. Checks
/// what it is on the open handle. Runs in a job, with no lock.
fn open_part(store: &dyn PartStore, part: &str, offset: u64) -> Result<OpenedPart, Refusal> {
    let path = Path::new(part);

    // What the part is, looked at without following a link: a link is no part file.
    let existing = match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Some(metadata.len()),
        Ok(metadata) if metadata.is_dir() => {
            return Err(Refusal::before(not_regular(part, "a directory")));
        }
        Ok(_) => {
            return Err(Refusal::before(not_regular(
                part,
                "a link or a special file, no file of bytes for a part",
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(Refusal::before(failure_before_open(
                part,
                &error,
                FILE_WRITE_FAILED,
            )));
        }
    };
    if offset > existing.unwrap_or(0) {
        return Err(Refusal::before(offset_past_the_end(
            part,
            existing.unwrap_or(0),
            offset,
        )));
    }

    // A promotion would refuse a target the owner may not write, after the whole download.
    let target = regular_target_of(part);
    if target.as_ref().is_some_and(is_read_only) {
        return Err(Refusal::before(FILE_ACCESS_DENIED.failure(format!(
            "{} is a file without the owner's write permission",
            part.strip_suffix(PART_SUFFIX).unwrap_or(part)
        ))));
    }
    let permissions = incomplete_permissions(target.map(|target| target.permissions()));

    // A part that is not there is made only for offset 0, owner-only; the handle gets the exact
    // mode when it is cut, as a mode given at creation passes the umask.
    let made = existing.is_none();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(offset == 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        options.mode(OWNER_ONLY);
    }
    let file = store
        .open(&options, path)
        .map_err(|error| Refusal::before(part_open_failure(part, &error)))?;
    let metadata = file
        .metadata()
        .map_err(|error| Refusal::after(write_failed(part, &error), made))?;
    if !metadata.is_file() {
        return Err(Refusal::after(not_regular(part, "no file of bytes"), made));
    }
    // Another name for the same file would let a write here change a file that is no part.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;

        if metadata.nlink() > 1 {
            return Err(Refusal::after(
                not_regular(part, "a file with another hard link"),
                made,
            ));
        }
    }
    let key =
        key_of(&file, part).map_err(|error| Refusal::after(write_failed(part, &error), made))?;

    Ok(OpenedPart {
        file: Arc::new(file),
        key,
        made,
        permissions,
    })
}

/// What the cut found and did.
struct Cut {
    /// What the part held when it was cut.
    length: u64,
    cut: bool,
}

/// Under the part's lock, once a store in flight is done: gives the part the exact mode of a file
/// that is not whole (owner-only), also one that was there with another, and cuts it to
/// `offset`, durably.
fn cut_part(
    store: &dyn PartStore,
    opened: &OpenedPart,
    part: &str,
    offset: u64,
) -> Result<Cut, Refusal> {
    let file = &opened.file;
    let made = opened.made;
    let length = file
        .metadata()
        .map_err(|error| Refusal::after(write_failed(part, &error), made))?
        .len();
    if offset > length {
        return Err(Refusal::after(
            offset_past_the_end(part, length, offset),
            made,
        ));
    }
    if let Some(permissions) = &opened.permissions {
        file.set_permissions(permissions.clone())
            .map_err(|error| Refusal::after(write_failed(part, &error), made))?;
    }
    if offset < length {
        file.set_len(offset)
            .map_err(|error| Refusal::after(write_failed(part, &error), true))?;
        store
            .sync(file)
            .map_err(|error| Refusal::after(write_failed(part, &error), true))?;
    }

    Ok(Cut {
        length,
        cut: offset < length,
    })
}

#[async_trait(?Send)]
impl Files for SystemFiles {
    async fn write(
        &self,
        context: &CallContext,
        path: &str,
        mut chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        let target = checked(path)?;
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        // What the target is, looked at without following a link: a link is replaced, a regular
        // file hands its permissions to its replacement, anything else is refused.
        let replaced = match fs::symlink_metadata(target).await {
            Ok(metadata) if metadata.file_type().is_symlink() => None,
            Ok(metadata) if metadata.is_file() => {
                if is_read_only(&metadata) {
                    return Err(FILE_ACCESS_DENIED.failure(format!(
                        "{path} is a file without the owner's write permission"
                    )));
                }

                Some(metadata.permissions())
            }
            Ok(metadata) if metadata.is_dir() => return Err(not_regular(path, "a directory")),
            Ok(_) => {
                return Err(not_regular(
                    path,
                    "neither a regular file nor a link (a FIFO, a socket or a device)",
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(failure_before_open(path, &error, FILE_WRITE_FAILED)),
        };

        // The temporary is owner-only from the moment it is made, and the handle gets the exact
        // mode before any byte is written (a mode given at creation passes through the umask),
        // so no moment of the write shows its content to anyone. The target's mode comes when
        // the file is whole, after the `fsync` and before the rename. No wait lies between the
        // creation and the guard.
        let temporary_path = temporary_beside(path, target)?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(OWNER_ONLY);
        }
        let created = self
            .store
            .open(&options, &temporary_path)
            .map_err(|error| failure_before_open(path, &error, FILE_WRITE_FAILED))?;
        let mut temporary = Temporary {
            path: temporary_path,
            in_place: false,
        };
        if let Some(permissions) = incomplete_permissions(replaced.clone()) {
            created
                .set_permissions(permissions)
                .map_err(|error| write_failed(path, &error))?;
        }
        let mut file = File::from_std(created);
        // The file takes no more than a chunk into its own buffer before it writes it out.
        file.set_max_buf_size(CHUNK_BYTES);

        let mut bytes = 0_u64;
        loop {
            if context.cancellation().is_cancelled() {
                return Err(Failure::cancelled());
            }

            let Some(chunk) = context
                .until_cancelled(async { chunks.next().await.transpose() })
                .await?
            else {
                break;
            };

            context
                .until_cancelled(async {
                    file.write_all(&chunk)
                        .await
                        .map_err(|error| write_failed(path, &error))
                })
                .await?;
            bytes += chunk.len() as u64;
        }

        // The last look at the cancellation, before the target changes.
        context
            .until_cancelled(async {
                file.flush()
                    .await
                    .map_err(|error| write_failed(path, &error))?;
                // Made durable while it is still owner-only: a temporary a power cut leaves
                // never holds an unsynced tail under the wider mode.
                file.sync_all()
                    .await
                    .map_err(|error| write_failed(path, &error))?;
                if let Some(permissions) = complete_permissions(replaced) {
                    // The exact permissions, on the open handle, the last thing before the
                    // rename: a mode given at creation passes through the umask.
                    file.set_permissions(permissions)
                        .await
                        .map_err(|error| write_failed(path, &error))?;
                }

                Ok(())
            })
            .await?;
        // Closed here, not when the runtime gets to it: a rename of an open file fails on Windows.
        drop(file.into_std().await);

        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        // No wait from here to the end: the rename and its report are not split by a drop.
        std::fs::rename(&temporary.path, target).map_err(|error| write_failed(path, &error))?;
        temporary.in_place = true;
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
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        // Armed before the part is opened: a part made by an opening that a drop leaves running
        // is reported.
        let change = PartChange {
            context,
            path: part,
            state: Cell::new(PartState::Opening),
            size: Cell::new(offset),
        };
        let mut blocking = Blocking::new();
        let (store, owned_part) = (self.store.clone(), part.to_owned());
        let opened = blocking
            .run_unlocked(move || Ok(open_part(&*store, &owned_part, offset)))
            .await?;
        let opened = match opened {
            Ok(opened) => opened,
            Err(refusal) => {
                if !refusal.touched {
                    change.state.set(PartState::Untouched);
                }

                return Err(refusal.failure);
            }
        };
        // From here the part is held by its file, whatever it is called: a store in flight on it
        // is waited for, and then the part is cut.
        blocking.lock_on(opened.key);
        let (store, owned_part) = (self.store.clone(), part.to_owned());
        let to_cut = opened.clone();
        let (cut, guard) = blocking
            .run(move || Ok(cut_part(&*store, &to_cut, &owned_part, offset)))
            .await?;
        drop(guard);
        let cut = match cut {
            Ok(cut) => cut,
            Err(refusal) => {
                if !refusal.touched {
                    change.state.set(PartState::Untouched);
                }

                return Err(refusal.failure);
            }
        };
        change.size.set(if cut.cut { offset } else { cut.length });
        change.state.set(if opened.made || cut.cut {
            PartState::Changed
        } else {
            PartState::Untouched
        });

        // The chunks are stored one at a time; what is not yet durable is made so every
        // `SYNC_EVERY_BYTES` and at the end, whatever the end is.
        let mut position = offset;
        let mut unsynced = 0_u64;
        let stored: Result<(), Failure> = async {
            loop {
                if context.cancellation().is_cancelled() {
                    return Err(Failure::cancelled());
                }

                let Some(chunk) = context
                    .until_cancelled(async { chunks.next().await.transpose() })
                    .await?
                else {
                    return Ok(());
                };
                if chunk.is_empty() {
                    continue;
                }

                // The most the part can hold once the store ends, before the store begins.
                let length = chunk.len() as u64;
                change.state.set(PartState::Changed);
                change.size.set(position + length);
                // A chunk that crosses a multiple of the bound is stored in pieces, so that what is
                // not durable is never more than the bound: the piece that fills it is synced.
                let mut pieces = Vec::new();
                let mut carried = unsynced;
                let mut from = 0_u64;
                while from < length {
                    let to = length.min(from + (SYNC_EVERY_BYTES - carried));
                    let sync = carried + (to - from) == SYNC_EVERY_BYTES;
                    pieces.push((from as usize, to as usize, sync));
                    carried = if sync { 0 } else { carried + (to - from) };
                    from = to;
                }
                let (store, file, at) = (self.store.clone(), opened.file.clone(), position);
                let part_path = part.to_owned();
                let outcome = blocking
                    .run(move || {
                        for (from, to, sync) in pieces {
                            store
                                .store(&file, at + from as u64, &chunk[from..to])
                                .map_err(|error| write_failed(&part_path, &error))?;
                            if sync {
                                store
                                    .sync(&file)
                                    .map_err(|error| write_failed(&part_path, &error))?;
                            }
                        }

                        Ok(())
                    })
                    .await;
                if let Err(failure) = outcome {
                    // What the part holds now is the file system's to say.
                    if let Ok(metadata) = std::fs::symlink_metadata(part) {
                        change.size.set(metadata.len());
                    }

                    return Err(failure);
                }
                position += length;
                unsynced = carried;
            }
        }
        .await;

        // The end of the call, a failure or a cancellation too: what was stored is made durable.
        let synced = match unsynced {
            0 => Ok(()),
            _ => {
                let (store, file) = (self.store.clone(), opened.file.clone());
                blocking
                    .run(move || {
                        store.sync(&file).map_err(|error| {
                            FILE_WRITE_FAILED
                                .failure(format!("the part could not be made durable: {error}"))
                        })
                    })
                    .await
                    .map(|_| ())
            }
        };
        stored?;
        synced?;

        Ok(FileWritten {
            bytes: change.size.get(),
        })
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

        // The part is opened without following a link and its kind is looked at on the handle, so
        // nothing can change between the look and the rename; then, under the lock of that file,
        // so a store in flight is done first: the target is looked at as a write looks at its
        // target, the part takes the target's mode (0600 if it replaces nothing), and it is made
        // durable. The rename follows
        // under the same lock, with no wait between it and the report of its effect.
        let mut blocking = Blocking::new();
        let (store, owned_part) = (self.store.clone(), part.to_owned());
        let (file, key) = blocking
            .run_unlocked(move || open_for_promotion(&*store, &owned_part))
            .await?;
        blocking.lock_on(key);
        let (store, owned_part, owned_target) =
            (self.store.clone(), part.to_owned(), target.to_owned());
        let (bytes, guard) = blocking
            .run(move || prepare_promotion(&*store, &file, &owned_part, &owned_target))
            .await?;
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        std::fs::rename(part, target).map_err(|error| write_failed(target, &error))?;
        report_file_written(context, target, bytes);
        drop(guard);

        Ok(FileWritten { bytes })
    }

    async fn remove(&self, context: &CallContext, path: &str) -> Result<(), Failure> {
        let target = checked(path)?;
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        // No wait from the look at the path to the report: a drop cannot split them.
        remove_what_is_there(path, target)?;
        report_file_removed(context, path);

        Ok(())
    }
}

/// Removes `path` with no wait between the look at what it is and the removal, so what is looked at
/// is what goes: a link by `unlink`, never what it points at.
fn remove_what_is_there(path: &str, target: &Path) -> Result<(), Failure> {
    let metadata = std::fs::symlink_metadata(target)
        .map_err(|error| failure_before_open(path, &error, FILE_WRITE_FAILED))?;
    if metadata.is_dir() {
        return Err(not_regular(path, "a directory"));
    }
    if !metadata.is_file() && !metadata.file_type().is_symlink() {
        return Err(not_regular(
            path,
            "neither a regular file nor a link (a FIFO, a socket or a device)",
        ));
    }

    std::fs::remove_file(target)
        .map_err(|error| failure_before_open(path, &error, FILE_WRITE_FAILED))
}

/// Opens the part of a promotion without following a link and looks at its kind on the handle.
fn open_for_promotion(
    store: &dyn PartStore,
    part: &str,
) -> Result<(Arc<std::fs::File>, FileKey), Failure> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = store
        .open(&options, Path::new(part))
        .map_err(|error| part_open_failure(part, &error))?;
    let metadata = file
        .metadata()
        .map_err(|error| write_failed(part, &error))?;
    if !metadata.is_file() {
        return Err(not_regular(
            part,
            "no file of bytes (a directory or a special file)",
        ));
    }
    let key = key_of(&file, part).map_err(|error| write_failed(part, &error))?;

    Ok((Arc::new(file), key))
}

/// The checks and the `fsync` that come before the rename of a promotion; the size of the part.
fn prepare_promotion(
    store: &dyn PartStore,
    file: &std::fs::File,
    part: &str,
    target: &str,
) -> Result<u64, Failure> {
    let length = file
        .metadata()
        .map_err(|error| write_failed(part, &error))?
        .len();

    // The target as a write looks at it: a link is replaced, a regular file must be writable,
    // anything else is refused.
    let replaced = match std::fs::symlink_metadata(target) {
        Ok(metadata) if metadata.file_type().is_symlink() => None,
        Ok(metadata) if metadata.is_file() && is_read_only(&metadata) => {
            return Err(FILE_ACCESS_DENIED.failure(format!(
                "{target} is a file without the owner's write permission"
            )));
        }
        Ok(metadata) if metadata.is_file() => Some(metadata.permissions()),
        Ok(metadata) if metadata.is_dir() => return Err(not_regular(target, "a directory")),
        Ok(_) => {
            return Err(not_regular(
                target,
                "neither a regular file nor a link (a FIFO, a socket or a device)",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(failure_before_open(target, &error, FILE_WRITE_FAILED)),
    };
    if let Some(permissions) = complete_permissions(replaced) {
        file.set_permissions(permissions)
            .map_err(|error| write_failed(part, &error))?;
    }
    store
        .sync(file)
        .map_err(|error| write_failed(part, &error))?;

    Ok(length)
}
