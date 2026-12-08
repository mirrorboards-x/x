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

/// The key signs only for another chain than the approval's `SignDoc` names: a localnet key
/// for the chain of a network of the kind `local` (decision X-13), a vault's key for the chain
/// it was made for.
pub const KEY_FOR_ANOTHER_CHAIN: ErrorCode = ErrorCode {
    code: "key_for_another_chain",
    kind: ErrorKind::Forbidden,
    description: "The key signs only for another chain than the SignDoc names: a localnet key for a chain of a network of the kind `local`, a vault's key for the chain it was made for; nothing was signed.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    KEY_NOT_FOUND,
    KEY_UNREADABLE,
    APPROVAL_INVALID,
    KEY_FOR_ANOTHER_CHAIN,
];
