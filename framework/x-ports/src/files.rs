//! The files port: a stream of bytes out of a file and into a file, a chunk at a time, so a whole
//! file never sits in memory (decisions X-34 and XS-44 of `xs3-spec`).
//!
//! It comes in two interfaces (decision X-7). [`FilesRead`] reads a file in chunks; queries get
//! it. [`Files`] extends it with writing a file from chunks, which only a command gets.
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
pub mod unavailable_files;

use std::pin::Pin;
use std::rc::Rc;

use async_trait::async_trait;
use futures::Stream;
use futures::stream::{self, StreamExt as _};
use x_core::{CallContext, Failure};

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

#[async_trait(?Send)]
pub trait FilesRead {
    /// Opens `path` and gives its bytes in chunks. A missing file is `file_not_found` and one
    /// that is no regular file `file_not_regular`, both before the stream starts; a failure
    /// while it runs ends the stream with `file_read_failed`. A link is followed. The stream
    /// holds the file until it is dropped.
    async fn read(&self, path: &str) -> Result<FileChunks, Failure>;
}

#[async_trait(?Send)]
pub trait Files: FilesRead {
    /// Writes the bytes of `chunks` to `path`, all or nothing (see the module). Checks the
    /// cancellation of `context` before it pulls a chunk and while it waits for one: a call
    /// cancelled by then writes nothing, reports nothing and ends with `cancelled`. A failure of
    /// `chunks` ends the write with that failure. A link at `path` is replaced, never written
    /// through. Reports [`effects::FILE_WRITTEN`] to `context` once the target is in place.
    async fn write(
        &self,
        context: &CallContext,
        path: &str,
        chunks: FileChunks,
    ) -> Result<FileWritten, Failure>;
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

        Ok(Box::pin(ending_with_the_call))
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
}
