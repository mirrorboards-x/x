//! The failures of the signer port, every implementation's.

use x_core::{ErrorCode, ErrorKind};

pub const KEY_NOT_FOUND: ErrorCode = ErrorCode {
    code: "key_not_found",
    kind: ErrorKind::NotFound,
    description: "The signer holds no key with this label or public key.",
};

pub const KEY_UNREADABLE: ErrorCode = ErrorCode {
    code: "key_unreadable",
    kind: ErrorKind::Internal,
    description: "The signer cannot read a key it holds.",
};

/// The approval's `SignDoc` does not name its key alone in `SIGN_MODE_DIRECT`.
pub const APPROVAL_INVALID: ErrorCode = ErrorCode {
    code: "approval_invalid",
    kind: ErrorKind::BadRequest,
    description: "The approval's SignDoc does not name the approving key as its one signer in SIGN_MODE_DIRECT; nothing was signed.",
};

/// The localnet keys sign only for a network of the kind `local` (decision X-13).
pub const LOCALNET_KEY_ELSEWHERE: ErrorCode = ErrorCode {
    code: "localnet_key_elsewhere",
    kind: ErrorKind::Forbidden,
    description: "A localnet key signs only for a chain of a network of the kind `local`.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    KEY_NOT_FOUND,
    KEY_UNREADABLE,
    APPROVAL_INVALID,
    LOCALNET_KEY_ELSEWHERE,
];
