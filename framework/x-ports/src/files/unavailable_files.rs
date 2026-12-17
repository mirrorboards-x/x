//! The files port of a host that has none (decision X-6): every call ends with
//! `port_unavailable`, naming the port and the host, before a path is looked at, a chunk is
//! pulled or a byte is written.

use async_trait::async_trait;
use x_core::{CallContext, Failure};

use super::{FileChunks, FileEntry, FileStat, FileWritten, Files, FilesRead};
use crate::port_set::failures::port_unavailable;

/// The name of the port in the refusal.
const PORT: &str = "files";

/// The refusal in the place of the files port, e.g. the browser's until a page hands it file
/// handles (decision O-9).
pub struct UnavailableFiles {
    host: &'static str,
}

impl UnavailableFiles {
    /// The refusal of the host `host`, as the person knows it: `browser`.
    pub fn new(host: &'static str) -> Self {
        Self { host }
    }

    fn refusal(&self) -> Failure {
        port_unavailable(PORT, self.host)
    }
}

#[async_trait(?Send)]
impl FilesRead for UnavailableFiles {
    async fn read(&self, _path: &str) -> Result<FileChunks, Failure> {
        Err(self.refusal())
    }

    async fn read_from(&self, _path: &str, _offset: u64) -> Result<FileChunks, Failure> {
        Err(self.refusal())
    }

    async fn stat(&self, _path: &str) -> Result<FileStat, Failure> {
        Err(self.refusal())
    }

    async fn list(&self, _directory: &str) -> Result<Vec<FileEntry>, Failure> {
        Err(self.refusal())
    }
}

#[async_trait(?Send)]
impl Files for UnavailableFiles {
    async fn write(
        &self,
        _context: &CallContext,
        _path: &str,
        _chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        Err(self.refusal())
    }

    async fn write_from(
        &self,
        _context: &CallContext,
        _part: &str,
        _offset: u64,
        _chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        Err(self.refusal())
    }

    async fn promote(
        &self,
        _context: &CallContext,
        _part: &str,
        _target: &str,
    ) -> Result<FileWritten, Failure> {
        Err(self.refusal())
    }

    async fn remove(&self, _context: &CallContext, _path: &str) -> Result<(), Failure> {
        Err(self.refusal())
    }
}
