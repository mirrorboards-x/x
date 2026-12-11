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
//! What a replacement means, which a write in place would not: the directory of the target must
//! be writable (a file the person may write in a directory they may not is refused); the new
//! file has a new inode, so the target loses its hard links (they keep the old content), its
//! owner and group are the writer's and its extended attributes are gone. A regular target
//! keeps its permissions, and its temporary has them from the moment it is created, so what a
//! private file is replaced with is private while it is written. A link at the target is
//! replaced, never written through. A target that is neither a regular file nor a link (a FIFO,
//! a socket, a device, a directory) is `file_not_regular`, and a regular one without the owner's
//! write permission is `file_access_denied`.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use futures::StreamExt as _;
use futures::stream;
use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use x_core::{CallContext, ErrorCode, Failure};
use x_ports::files::effects::report_file_written;
use x_ports::files::failures::{
    FILE_ACCESS_DENIED, FILE_NOT_FOUND, FILE_NOT_REGULAR, FILE_PATH_INVALID, FILE_READ_FAILED,
    FILE_WRITE_FAILED,
};
use x_ports::files::{CHUNK_BYTES, FileChunks, FileWritten, Files, FilesRead};

/// The files of the operating system.
pub struct SystemFiles;

impl SystemFiles {
    pub fn new() -> Self {
        Self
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

fn not_regular(path: &str, what: &str) -> Failure {
    FILE_NOT_REGULAR.failure(format!("{path} is {what}, not a file of bytes"))
}

#[async_trait(?Send)]
impl FilesRead for SystemFiles {
    async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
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

        Ok(Box::pin(chunks))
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

fn write_failed(path: &str, error: &std::io::Error) -> Failure {
    FILE_WRITE_FAILED.failure(format!("{path}: {error}"))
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
        let permissions = match fs::symlink_metadata(target).await {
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

        // The temporary is made with the permissions of a target that was there, so no moment
        // of the write shows its content to anyone the target did not show it to; a new
        // target gets the file system's default. No wait lies between the creation and the guard.
        let temporary_path = temporary_beside(path, target)?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if let Some(permissions) = &permissions {
            use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
            options.mode(permissions.mode() & 0o777);
        }
        let created = options
            .open(&temporary_path)
            .map_err(|error| failure_before_open(path, &error, FILE_WRITE_FAILED))?;
        let mut temporary = Temporary {
            path: temporary_path,
            in_place: false,
        };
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
                if let Some(permissions) = permissions {
                    // The exact permissions, on the open handle: a mode given at creation
                    // passes through the umask.
                    file.set_permissions(permissions)
                        .await
                        .map_err(|error| write_failed(path, &error))?;
                }
                file.sync_all()
                    .await
                    .map_err(|error| write_failed(path, &error))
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
}
