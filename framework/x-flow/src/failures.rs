//! The codes the call flow refuses with, before an operation runs. `network_required`,
//! `key_label_invalid` and `key_required` are x-core's ([`x_core::failures`]); `key_not_found`
//! and `key_for_another_chain` are the signer port's.

use x_core::{ErrorCode, ErrorKind};

pub const NETWORK_UNKNOWN: ErrorCode = ErrorCode {
    code: "network_unknown",
    kind: ErrorKind::NotFound,
    description: "The host knows no network of this name; `x network list` lists those it knows.",
};

pub const NETWORK_NOT_TAKEN: ErrorCode = ErrorCode {
    code: "network_not_taken",
    kind: ErrorKind::BadRequest,
    description: "The operation never reaches a network, and one was named.",
};

pub const KEY_NOT_TAKEN: ErrorCode = ErrorCode {
    code: "key_not_taken",
    kind: ErrorKind::BadRequest,
    description: "The operation acts with no key, and one was named.",
};

pub const CONSENT_REQUIRED: ErrorCode = ErrorCode {
    code: "consent_required",
    kind: ErrorKind::BadRequest,
    description: "The command's plan needs a person's consent, and there is nobody to ask; give it in advance (--yes).",
};

pub const CONSENT_REFUSED: ErrorCode = ErrorCode {
    code: "consent_refused",
    kind: ErrorKind::BadRequest,
    description: "The person did not consent to the plan; nothing was changed.",
};

pub const COMMAND_WITHOUT_PLAN: ErrorCode = ErrorCode {
    code: "command_without_plan",
    kind: ErrorKind::Internal,
    description: "The command has no plan whose type says whether it needs consent.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    NETWORK_UNKNOWN,
    NETWORK_NOT_TAKEN,
    KEY_NOT_TAKEN,
    CONSENT_REQUIRED,
    CONSENT_REFUSED,
    COMMAND_WITHOUT_PLAN,
];
