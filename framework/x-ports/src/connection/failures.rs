//! The failures of the connection port, on every host. The host's own wording of an error is in
//! the message, never in the code.

use x_core::{ErrorCode, ErrorKind};

pub const CONNECTION_CLIENT_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "connection_client_unavailable",
    kind: ErrorKind::Internal,
    description: "The client of the connection cannot be built.",
};

pub const CONNECTION_REQUEST_INVALID: ErrorCode = ErrorCode {
    code: "connection_request_invalid",
    kind: ErrorKind::BadRequest,
    description: "The address is no https://host[:port]/path address with a port from 1 to \
                  65535, or a header is one the opening may not carry, or the pinned certificate \
                  is empty; nothing was sent.",
};

pub const CONNECTION_UNREACHABLE: ErrorCode = ErrorCode {
    code: "connection_unreachable",
    kind: ErrorKind::Unavailable,
    description: "The server cannot be reached: the connection was refused, no route leads to it \
                  or the secure channel could not be set up.",
};

pub const CONNECTION_CERTIFICATE_NOT_PINNED: ErrorCode = ErrorCode {
    code: "connection_certificate_not_pinned",
    kind: ErrorKind::BadGateway,
    description: "The server presented a certificate other than the pinned one; nothing was \
                  sent.",
};

pub const CONNECTION_TIMED_OUT: ErrorCode = ErrorCode {
    code: "connection_timed_out",
    kind: ErrorKind::Unavailable,
    description: "The connection was not open in time: the server was not reached, or it did not \
                  answer the opening, within the host's limit.",
};

pub const CONNECTION_IDLE: ErrorCode = ErrorCode {
    code: "connection_idle",
    kind: ErrorKind::Unavailable,
    description: "No byte went either way for the host's idle limit, so the port closed the \
                  connection.",
};

pub const CONNECTION_BROKEN: ErrorCode = ErrorCode {
    code: "connection_broken",
    kind: ErrorKind::BadGateway,
    description: "The connection broke while it was open, not closed by either side: the server \
                  reset it or the network failed.",
};

pub const CONNECTION_CLOSED: ErrorCode = ErrorCode {
    code: "connection_closed",
    kind: ErrorKind::Conflict,
    description: "The connection is closed, by either side, and takes no more bytes.",
};

pub const CONNECTION_CHUNK_TOO_LARGE: ErrorCode = ErrorCode {
    code: "connection_chunk_too_large",
    kind: ErrorKind::PayloadTooLarge,
    description: "A chunk to send is larger than the port's bound; none of it was sent.",
};

pub const CONNECTION_CHUNK_EMPTY: ErrorCode = ErrorCode {
    code: "connection_chunk_empty",
    kind: ErrorKind::BadRequest,
    description: "A chunk to send has no bytes; nothing was sent.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    CONNECTION_CLIENT_UNAVAILABLE,
    CONNECTION_REQUEST_INVALID,
    CONNECTION_UNREACHABLE,
    CONNECTION_CERTIFICATE_NOT_PINNED,
    CONNECTION_TIMED_OUT,
    CONNECTION_IDLE,
    CONNECTION_BROKEN,
    CONNECTION_CLOSED,
    CONNECTION_CHUNK_TOO_LARGE,
    CONNECTION_CHUNK_EMPTY,
];
