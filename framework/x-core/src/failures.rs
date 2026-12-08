//! The framework's own failure codes that the call context gives; the call flow's codes are in
//! `x_flow::failures`, each port's in its module of `x-ports`.

use crate::{ErrorCode, ErrorKind};

/// An operation that reaches a network was called without one (decision X-10).
pub const NETWORK_REQUIRED: ErrorCode = ErrorCode {
    code: "network_required",
    kind: ErrorKind::BadRequest,
    description: "The operation reaches a network, and none was named; name one with --network.",
};

/// An operation that signs was called without a key (decision X-11).
pub const KEY_REQUIRED: ErrorCode = ErrorCode {
    code: "key_required",
    kind: ErrorKind::BadRequest,
    description: "The operation acts with a key, and none was named; name one with --key.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[NETWORK_REQUIRED, KEY_REQUIRED];
