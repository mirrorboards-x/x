//! The failures of the ports of a call, whichever port gives them.

use x_core::{ErrorCode, ErrorKind};

/// An operation used a port of a call that has ended, e.g. ports it kept from an earlier call:
/// every operation of the call's chain and network ports refuses it before anything else. A read
/// of the data keys, which are no port, refuses so too, and also once the host's port set was
/// dropped.
pub const CALL_ENDED: ErrorCode = ErrorCode {
    code: "call_ended",
    kind: ErrorKind::Forbidden,
    description: "The operation used a port of a call that has ended, or read the data keys of a call whose port set was dropped; nothing was read, simulated, signed or sent.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[CALL_ENDED];
