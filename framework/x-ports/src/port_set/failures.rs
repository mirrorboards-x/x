//! The failures of the ports of a call, whichever port gives them.

use x_core::{ErrorCode, ErrorKind};

/// An operation used a port of a call that has ended, e.g. ports it kept from an earlier call:
/// every operation of the call's chain and network ports refuses it before anything else.
pub const CALL_ENDED: ErrorCode = ErrorCode {
    code: "call_ended",
    kind: ErrorKind::Forbidden,
    description: "The operation used a port of a call that has ended; nothing was read, simulated, signed or sent.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[CALL_ENDED];
