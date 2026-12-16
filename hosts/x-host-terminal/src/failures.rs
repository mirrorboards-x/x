//! The codes the terminal refuses a call with before it reaches the flow. They are errors like
//! the flow's (decision X-15): exit code 1 and the error object in the chosen format. Exit code 2
//! is only for what the command line itself refuses.

use x_core::{ErrorCode, ErrorKind};

pub const FIELD_MISSING: ErrorCode = ErrorCode {
    code: "field_missing",
    kind: ErrorKind::BadRequest,
    description: "A required field of the request was not given and there is nobody to ask; give it as its word or flag.",
};

/// Both variables of a delegated key's source are set, `X_DELEGATED_KEY_FILE` (decision X-32) and
/// `X_DELEGATED_KEY_LABEL` (decision X-41): x takes neither and sends nothing.
pub const DELEGATED_KEY_SOURCE_AMBIGUOUS: ErrorCode = ErrorCode {
    code: "delegated_key_source_ambiguous",
    kind: ErrorKind::BadRequest,
    description: "X_DELEGATED_KEY_FILE and X_DELEGATED_KEY_LABEL are both set, and x picks neither: unset one of them; nothing was signed and nothing was sent.",
};

/// Every code above. A wrong `--key` is x-core's `key_label_invalid`, the one code of a wrong
/// key label wherever it is given.
pub const ALL: &[ErrorCode] = &[FIELD_MISSING, DELEGATED_KEY_SOURCE_AMBIGUOUS];
