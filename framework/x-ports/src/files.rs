//! The files port: a stream of bytes out of a file and into a file, a chunk at a time, so a whole
//! file never sits in memory (decisions X-34 and XS-44 of `xs3-spec`).
//!
//! It comes in two interfaces (decision X-7). [`FilesRead`] reads a file in chunks, from an
//! offset too, and tells what a path is ([`FilesRead::stat`]) and what a directory holds
//! ([`FilesRead::list`]); queries get it. [`Files`] extends it with writing a file from chunks and
//! with the part file of a download or an upload that is resumed; only a command gets it.
//!
//! A path is a plain string, given to the host's file system as it is and never interpreted by
//! the port: no `~`, no glob, no environment variable. Which paths it may name, and what the host
//! does with a link, are the host's file system's: the terminal and Flutter hand it to the
//! operating system, relative to the working directory, with `..`, absolute paths and the links
//! of the directories above the file as the operating system reads them. The path is no more than
//! a name the person gave the command; the port is not a sandbox. An empty path, one with a NUL
//! and one the file system cannot take (too long, a loop of links, a file where a directory
//! should be) are `file_path_invalid` on every host.
//!
//! - A read ends with the file: a file of no bytes gives no chunk, any other gives chunks in
//!   order, every one but the last of exactly [`CHUNK_BYTES`] bytes and the last of 1 to
//!   [`CHUNK_BYTES`], and the bytes of all chunks are the file's. The host reads a chunk when the
//!   stream is polled, so what is not asked for is not read. Only a regular file is read, through
//!   links; a directory, a FIFO, a socket or a device is `file_not_regular`, without a wait.
//! - A write is all or nothing: the host writes the chunks to a temporary file beside the target
//!   and puts it in the target's place once it is whole, so a write that fails, is cancelled or
//!   is dropped half way leaves the target as it was (or absent) and no temporary behind, and a
//!   write that succeeds leaves the target with exactly the chunks' bytes, in place of whatever
//!   it held. The host asks for the next chunk only after it has written the one before, so it
//!   holds a chunk, never the file. A link at the path is replaced by the new file, never written
//!   through; a target that is a directory, a FIFO, a socket or a device is `file_not_regular`,
//!   and a read-only file is `file_access_denied`. Replacing is not writing in place: the
//!   directory must be writable, and the target loses its hard links, its owner and its extended
//!   attributes (the terminal's implementation says what it keeps).
//! - A write reports its effect ([`effects`]) once the target changed, never before. `bytes` is
//!   a JSON number, so a file of 2^53 bytes or more is out of what an effect says exactly.
//! - A read from an offset gives the tail of the file in the same chunks as a read: every one but
//!   the last of exactly [`CHUNK_BYTES`] bytes, counted from the offset. An offset past the end
//!   is `file_offset_invalid` before the stream; the end itself gives no chunk.
//! - A stat looks at the path and does not follow a link: it tells the kind ([`FileKind`]), the
//!   size of a file (0 for anything else) and the time of its last change. A list tells the same
//!   of each entry of a directory, one level, sorted bytewise by name; what lies deeper is the
//!   router's to list.
//! - A part file is the way to a file that arrives in pieces over many calls. It is named
//!   `<target>.x-part` in the target's directory ([`part_of`]); `write_from` and `promote` take
//!   no other path, and never the target itself. `write_from` cuts the part to an offset (no
//!   further than its end), appends the chunks and makes each one durable before it asks for the
//!   next, so after a break the part is a whole prefix of what the call was handed. `promote`
//!   renames the part onto the target in one step. Which part is left, and from where to go on,
//!   is the router's to know; the port keeps no state between calls.
//! - Modes, on a host whose files have them (Unix; elsewhere a part and a temporary have the
//!   permissions of the regular file they will replace, if there is one). **A file that is not
//!   whole is owner-only (0600)** from the moment it exists, so an interrupted write or download
//!   that nobody resumes leaves no partial copy readable by others. That is the temporary of a
//!   write and a part file made or opened by `write_from`, whatever the offset and whatever the
//!   target is; a part that is there with another mode is made 0600 when `write_from` opens it
//!   to cut or to append, before anything is cut or written. **A whole file takes the mode of the
//!   regular file it replaces**, when there is one (the file as the call finds it when it looks
//!   at the target: at the start of a `write`, just before the rename of a `promote`), and one
//!   that replaces nothing (no target, or a link) stays 0600. The mode is set on the file before
//!   the rename (a `write` makes its bytes durable first), so no moment shows its content with
//!   another mode, and it is exact: the process's umask neither widens nor narrows it.
//!
//! - A removal takes away one file, or one link and not what it points at ([`Files::remove`]): a
//!   directory or a special file is `file_not_regular`, a path with nothing `file_not_found`. It
//!   reports its own effect, [`effects::FILE_REMOVED`], and not a write of a file of no bytes. It
//!   does not wait for a write in flight on the file, so it is for a file no call is writing, such
//!   as the state beside a part file, which a promotion has put in place.
//!
//! A router never gets the host's port. It gets the files port of its call, [`CallFilesRead`]
//! and [`CallFiles`], which the port set builds for the call
//! ([`PortSet::for_call`](crate::port_set::PortSet::for_call)): a call to it takes no context
//! and goes to the host's port with the call's own, so a stream ends with `cancelled` as soon as
//! the call is cancelled, and a write reports its effect to the call. Once the call has ended,
//! it is `call_ended` before anything is read or written.
//!
//! A host without the port, such as the browser until a page gives it file handles (decision
//! O-9), puts [`unavailable_files::UnavailableFiles`] in its place. The port's failures are in
//! [`failures`].

pub mod effects;
pub mod failures;
mod parts;
pub mod unavailable_files;

pub use parts::{PART_SUFFIX, checked_part, checked_promotion, part_of};

use std::pin::Pin;
use std::rc::Rc;

use async_trait::async_trait;
use futures::Stream;
use futures::stream::{self, StreamExt as _};
use x_core::{CallContext, Failure};

use crate::clock::UnixTime;
use crate::port_set::BoundCall;

/// The largest chunk a read gives, in bytes: 64 KiB, the fragment of XS3's encryption (XS-44).
pub const CHUNK_BYTES: usize = 64 * 1024;

/// The bytes of a file as a stream of chunks; the first failure ends it. Not `Send`, as every
/// future of a port.
pub type FileChunks = Pin<Box<dyn Stream<Item = Result<Vec<u8>, Failure>>>>;

/// A file written whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileWritten {
    /// The size of the target after the write: the bytes of all chunks.
    pub bytes: u64,
}

/// What a path is, as a stat finds it without following a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A regular file.
    File,
    /// A directory.
    Directory,
    /// Anything else: a link, a FIFO, a socket, a device.
    Other,
}

/// What a stat tells of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStat {
    pub kind: FileKind,
    /// The bytes of a file; 0 for a directory and for anything else, whatever the host's file
    /// system says of their own size.
    pub size: u64,
    /// The time of the last change of the file's content (or of the directory's entries), in
    /// the file system's own resolution.
    pub modified: UnixTime,
}

/// An entry of a directory listing: its name there, and what a stat of it tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// The name alone, no path; never `.` or `..`.
    pub name: String,
    pub stat: FileStat,
}

#[async_trait(?Send)]
pub trait FilesRead {
    /// Opens `path` and gives its bytes in chunks. A missing file is `file_not_found` and one
    /// that is no regular file `file_not_regular`, both before the stream starts; a failure
    /// while it runs ends the stream with `file_read_failed`. A link is followed. The stream
    /// holds the file until it is dropped.
    async fn read(&self, path: &str) -> Result<FileChunks, Failure>;

    /// The tail of a file from `offset`, in chunks as [`FilesRead::read`] gives them, counted
    /// from the offset: all of exactly [`CHUNK_BYTES`] bytes but the last. The same refusals
    /// before the stream, and an `offset` past the end of the file is `file_offset_invalid`; at
    /// the end it gives no chunk. The size is taken from the open file, so what is refused is
    /// what the file held when it was opened.
    async fn read_from(&self, path: &str, offset: u64) -> Result<FileChunks, Failure>;

    /// What `path` is, a link not followed: `file_not_found` for a path with nothing, and for a
    /// link its own kind, [`FileKind::Other`], whatever it points at or if it points at nothing.
    async fn stat(&self, path: &str) -> Result<FileStat, Failure>;

    /// The entries of the directory `directory`, one level and sorted bytewise by name, each as
    /// a stat of it tells (a link is itself). `file_not_found` for a missing directory and
    /// `file_path_invalid` for a path that is a file; an entry whose name is no UTF-8 is
    /// `file_read_failed`, as a name no path of this port can give.
    async fn list(&self, directory: &str) -> Result<Vec<FileEntry>, Failure>;
}

#[async_trait(?Send)]
pub trait Files: FilesRead {
    /// Writes the bytes of `chunks` to `path`, all or nothing (see the module). Checks the
    /// cancellation of `context` before it pulls a chunk and while it waits for one: a call
    /// cancelled by then writes nothing, reports nothing and ends with `cancelled`. A failure of
    /// `chunks` ends the write with that failure. A link at `path` is replaced, never written
    /// through. The temporary is owner-only (0600) from the moment it is created, before a byte
    /// is written; the file put in place takes the mode the regular file at `path` has
    /// when the write starts, set after the `fsync` and before the rename, and is 0600 when
    /// there is none to replace (see the module).
    /// Reports [`effects::FILE_WRITTEN`] to `context` once the target is in place.
    async fn write(
        &self,
        context: &CallContext,
        path: &str,
        chunks: FileChunks,
    ) -> Result<FileWritten, Failure>;

    /// Cuts the part file `part` to `offset` bytes and appends the bytes of `chunks`; a part
    /// that is not there is made when `offset` is 0, owner-only (0600) whatever the target is,
    /// and one that is there with another mode is made 0600 when it is opened to cut or append,
    /// before anything is cut or written (see the module). `part` is
    /// `<target>.x-part` ([`part_of`]) and no other path, else `file_path_invalid`; an `offset`
    /// past the end of the part is `file_offset_invalid`, and a part that is no regular file
    /// (a link, a file with another hard link) `file_not_regular`, both before a chunk is asked
    /// for. Each chunk is stored before the next is asked for; the port makes what it stored
    /// durable (`fsync`) at least every 8 MiB and at the end of the call, also one that ends in a
    /// failure or a cancellation, and after a cut; a chunk that crosses a multiple of that bound
    /// is stored in pieces, so no more than the bound is ever not durable. A target that is a
    /// regular file without the owner's write permission is `file_access_denied` before the part
    /// is made. A source that fails and a cancellation leave
    /// the chunks stored so far. A drop leaves the chunk being stored whole or not at all, and
    /// a later call on the same part, by whatever spelling of its path, waits for it, so nothing
    /// lands after that call has begun.
    /// After a crash without `fsync` the tail of the part may hold zeros or old blocks: only a
    /// read of the whole file tells that it is right. Reports [`effects::FILE_WRITTEN`] for
    /// `part` with its size when the part changed (made, cut, appended to), also when the write
    /// ended early, and nothing when it changed nothing. A call dropped while the part is being
    /// opened or a chunk stored reports the most the part may hold. `bytes` is the size of the
    /// part after.
    async fn write_from(
        &self,
        context: &CallContext,
        part: &str,
        offset: u64,
        chunks: FileChunks,
    ) -> Result<FileWritten, Failure>;

    /// Puts the part file `part` in the place of `target` in one step: the part is opened
    /// without following a link and looked at on the handle, takes the mode of the target if
    /// that is a regular file (so what was private stays private; with no target, or a link, it
    /// is 0600), set on the handle before the rename, is made durable (`fsync`)
    /// and then renamed, so after a crash the target is its old file or the part whole, and the
    /// part may still be there. `part` is `<target>.x-part` exactly ([`part_of`]), else
    /// `file_path_invalid`; so is a target named like a part, in any case. A missing part is
    /// `file_not_found`, a part that is no regular file, and a target that is a directory or a
    /// special file, `file_not_regular`, a target without the owner's write permission
    /// `file_access_denied`; a link as target is replaced. The target is the part's own file
    /// (the same inode). Waits for a store in flight on the part. Reports
    /// [`effects::FILE_WRITTEN`] for `target` once it is in place; `bytes` is its size.
    async fn promote(
        &self,
        context: &CallContext,
        part: &str,
        target: &str,
    ) -> Result<FileWritten, Failure>;

    /// Removes the regular file at `path`, or the link at it and not what it points at (the
    /// decision of X-7: a change, so only a command gets it). A directory, a FIFO, a socket or a
    /// device is `file_not_regular`, a path with nothing `file_not_found`, an empty path or one
    /// with a NUL `file_path_invalid`, and a file the system will not let go
    /// `file_access_denied`; nothing is changed and nothing is reported then. A call cancelled
    /// before it removes nothing, `cancelled`. Reports [`effects::FILE_REMOVED`] once the file is
    /// gone.
    async fn remove(&self, context: &CallContext, path: &str) -> Result<(), Failure>;
}

/// The files port of a call, reading: the host's port with the call's context.
pub struct CallFilesRead {
    files: Rc<dyn FilesRead>,
    call: Rc<BoundCall>,
}

impl CallFilesRead {
    /// The port of the call `call`; only the port set builds one.
    pub(crate) fn bound(files: Rc<dyn FilesRead>, call: Rc<BoundCall>) -> Self {
        Self { files, call }
    }

    /// The chunks of a file ([`FilesRead::read`]): `call_ended` once the call ended, and
    /// `cancelled` as soon as the call is cancelled, for the opening and for every chunk. Each
    /// chunk is checked first, so a stream that outlives its call gives `call_ended` and no
    /// more bytes.
    pub async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
        self.call.refuse_an_ended_call()?;

        let chunks = self
            .call
            .context()
            .until_cancelled(self.files.read(path))
            .await?;

        Ok(self.ending_with_the_call(chunks))
    }

    /// The chunks of a file from `offset` ([`FilesRead::read_from`]), ending with the call as
    /// those of [`CallFilesRead::read`] do.
    pub async fn read_from(&self, path: &str, offset: u64) -> Result<FileChunks, Failure> {
        self.call.refuse_an_ended_call()?;

        let chunks = self
            .call
            .context()
            .until_cancelled(self.files.read_from(path, offset))
            .await?;

        Ok(self.ending_with_the_call(chunks))
    }

    /// What `path` is ([`FilesRead::stat`]): `call_ended` once the call ended and `cancelled` as
    /// soon as it is cancelled.
    pub async fn stat(&self, path: &str) -> Result<FileStat, Failure> {
        self.call.refuse_an_ended_call()?;

        self.call
            .context()
            .until_cancelled(self.files.stat(path))
            .await
    }

    /// The entries of a directory ([`FilesRead::list`]): `call_ended` once the call ended and
    /// `cancelled` as soon as it is cancelled.
    pub async fn list(&self, directory: &str) -> Result<Vec<FileEntry>, Failure> {
        self.call.refuse_an_ended_call()?;

        self.call
            .context()
            .until_cancelled(self.files.list(directory))
            .await
    }

    /// `chunks` as a stream that ends with the call: each chunk is checked first, so a stream
    /// that outlives its call gives `call_ended` and no more bytes.
    fn ending_with_the_call(&self, chunks: FileChunks) -> FileChunks {
        let call = self.call.clone();

        let ending_with_the_call = stream::unfold(Some(chunks), move |chunks| {
            let call = call.clone();
            async move {
                let mut chunks = chunks?;
                if let Err(ended) = call.refuse_an_ended_call() {
                    return Some((Err(ended), None));
                }

                let next = call
                    .context()
                    .until_cancelled(async { chunks.next().await.transpose() })
                    .await;
                match next {
                    Ok(Some(chunk)) => Some((Ok(chunk), Some(chunks))),
                    Ok(None) => None,
                    Err(failure) => Some((Err(failure), None)),
                }
            }
        });

        Box::pin(ending_with_the_call)
    }
}

/// The files port of a call, full: the reading port and the host's writing call, with the
/// call's context.
pub struct CallFiles {
    read: Rc<CallFilesRead>,
    files: Rc<dyn Files>,
}

impl CallFiles {
    /// The port on the reading port `read`, whose call it shares; only the port set builds one.
    pub(crate) fn bound(read: Rc<CallFilesRead>, files: Rc<dyn Files>) -> Self {
        Self { read, files }
    }

    /// The reading port this one is built on.
    pub fn reading(&self) -> Rc<CallFilesRead> {
        self.read.clone()
    }

    /// Writes a file ([`Files::write`]) with the call's context, which gets its effect and
    /// whose cancellation the host's port checks: `call_ended` once the call ended, before
    /// anything is read from `chunks` or written.
    pub async fn write(&self, path: &str, chunks: FileChunks) -> Result<FileWritten, Failure> {
        let call = &self.read.call;
        call.refuse_an_ended_call()?;

        self.files.write(call.context(), path, chunks).await
    }

    /// Writes into a part file from an offset ([`Files::write_from`]) with the call's context,
    /// which gets its effect: `call_ended` once the call ended, before anything is read from
    /// `chunks` or written.
    pub async fn write_from(
        &self,
        part: &str,
        offset: u64,
        chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        let call = &self.read.call;
        call.refuse_an_ended_call()?;

        self.files
            .write_from(call.context(), part, offset, chunks)
            .await
    }

    /// Puts a part file in its target's place ([`Files::promote`]) with the call's context,
    /// which gets its effect: `call_ended` once the call ended, before anything changes.
    pub async fn promote(&self, part: &str, target: &str) -> Result<FileWritten, Failure> {
        let call = &self.read.call;
        call.refuse_an_ended_call()?;

        self.files.promote(call.context(), part, target).await
    }

    /// Removes a file or a link ([`Files::remove`]) with the call's context, which gets its
    /// effect: `call_ended` once the call ended, before anything changes.
    pub async fn remove(&self, path: &str) -> Result<(), Failure> {
        let call = &self.read.call;
        call.refuse_an_ended_call()?;

        self.files.remove(call.context(), path).await
    }
}
