//! The failures of the files port, on every host. The host's own wording of an I/O error is
//! in the message, never in the code.

use x_core::{ErrorCode, ErrorKind};

pub const FILE_PATH_INVALID: ErrorCode = ErrorCode {
    code: "file_path_invalid",
    kind: ErrorKind::BadRequest,
    description: "The path is empty, holds a NUL, or is one the file system cannot take: too long, \
                  a loop of links, or a part of it that is a file, not a directory.",
};

pub const FILE_NOT_FOUND: ErrorCode = ErrorCode {
    code: "file_not_found",
    kind: ErrorKind::NotFound,
    description: "No file lies at the path, or a directory above it is missing.",
};

pub const FILE_NOT_REGULAR: ErrorCode = ErrorCode {
    code: "file_not_regular",
    kind: ErrorKind::BadRequest,
    description: "The path names a directory or a special file (a FIFO, a socket, a device), not a \
                  file of bytes; a write never replaces one.",
};

pub const FILE_ACCESS_DENIED: ErrorCode = ErrorCode {
    code: "file_access_denied",
    kind: ErrorKind::Forbidden,
    description: "The operating system refuses the person's access to the file or its directory, \
                  or the file to be replaced is read-only.",
};

pub const FILE_READ_FAILED: ErrorCode = ErrorCode {
    code: "file_read_failed",
    kind: ErrorKind::Internal,
    description: "Reading the file failed, in the opening or while it was read; the bytes read \
                  so far are not the file.",
};

pub const FILE_WRITE_FAILED: ErrorCode = ErrorCode {
    code: "file_write_failed",
    kind: ErrorKind::Internal,
    description: "Writing the file failed; the target is as it was and no temporary file is left.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    FILE_PATH_INVALID,
    FILE_NOT_FOUND,
    FILE_NOT_REGULAR,
    FILE_ACCESS_DENIED,
    FILE_READ_FAILED,
    FILE_WRITE_FAILED,
];
