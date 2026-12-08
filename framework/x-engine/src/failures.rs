//! The codes the engine refuses with, before a call reaches the flow, or at its start.

use x_core::{ErrorCode, ErrorKind};

pub const MESSAGE_INVALID: ErrorCode = ErrorCode {
    code: "message_invalid",
    kind: ErrorKind::BadRequest,
    description: "The message is no call or cancel of the engine's protocol.",
};

pub const CALL_ID_IN_USE: ErrorCode = ErrorCode {
    code: "call_id_in_use",
    kind: ErrorKind::Conflict,
    description: "A call with this id is running; every running call has an id of its own.",
};

pub const ENGINE_STOPPED: ErrorCode = ErrorCode {
    code: "engine_stopped",
    kind: ErrorKind::Unavailable,
    description: "The engine stopped before the call ended; its host starts a new one.",
};

pub const NETWORKS_INVALID: ErrorCode = ErrorCode {
    code: "networks_invalid",
    kind: ErrorKind::BadRequest,
    description: "The network descriptions given at the engine's start are wrong.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    MESSAGE_INVALID,
    CALL_ID_IN_USE,
    ENGINE_STOPPED,
    NETWORKS_INVALID,
];
