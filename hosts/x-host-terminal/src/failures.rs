//! The codes the terminal refuses a call with before it reaches the flow. They are errors like
//! the flow's (decision X-15): exit code 1 and the error object in the chosen format. Exit code 2
//! is only for what the command line itself refuses.

use x_core::{ErrorCode, ErrorKind};

pub const FIELD_MISSING: ErrorCode = ErrorCode {
    code: "field_missing",
    kind: ErrorKind::BadRequest,
    description: "A required field of the request was not given and there is nobody to ask; give it as its word or flag.",
};

pub const KEY_LABEL_INVALID: ErrorCode = ErrorCode {
    code: "key_label_invalid",
    kind: ErrorKind::BadRequest,
    description: "The label given with --key is no key label: lower-case letters, digits, `-` and `_`, starting with a letter.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[FIELD_MISSING, KEY_LABEL_INVALID];
