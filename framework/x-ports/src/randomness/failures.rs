//! The failures of the randomness port, on every host.

use x_core::{ErrorCode, ErrorKind};

pub const RANDOMNESS_FAILED: ErrorCode = ErrorCode {
    code: "randomness_failed",
    kind: ErrorKind::Unavailable,
    description: "The host's cryptographic generator gave no bytes; nothing is made up in its place.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[RANDOMNESS_FAILED];
