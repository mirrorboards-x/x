//! The framework's own failure codes that the call context gives; the call flow's codes are in
//! `x_flow::failures`, each port's in its module of `x-ports`.

use crate::{ErrorCode, ErrorKind};

/// An operation that reaches a network was called without one (decision X-10): the flow refuses
/// it, and the chain port of a call bound to no network refuses every call to a node.
pub const NETWORK_REQUIRED: ErrorCode = ErrorCode {
    code: "network_required",
    kind: ErrorKind::BadRequest,
    description: "The operation reaches a network, and none was named; name one with --network.",
};

/// A key label is no label of [`crate::KeyLabel`], wherever it was given: the terminal's
/// `--key`, the engine's `key` of a call, or a field of a request of the type `KeyLabel`, which
/// the call flow checks before the request is read (decision X-11).
pub const KEY_LABEL_INVALID: ErrorCode = ErrorCode {
    code: "key_label_invalid",
    kind: ErrorKind::BadRequest,
    description: "A key label given with --key, as a call's key or in a field of the request is no key label: lower-case letters, digits, `-` and `_`, starting with a letter, at most 80 characters.",
};

/// An operation that signs was called without a key (decision X-11).
pub const KEY_REQUIRED: ErrorCode = ErrorCode {
    code: "key_required",
    kind: ErrorKind::BadRequest,
    description: "The operation acts with a key, and none was named; name one with --key.",
};

/// An operation asked for a key the call does not name (decision X-11): neither the acting key
/// nor a key a field of the request of the type `KeyLabel` points at. The context refuses it,
/// and so does the chain port of the call, which is bound to the keys the call names.
pub const KEY_NOT_NAMED: ErrorCode = ErrorCode {
    code: "key_not_named",
    kind: ErrorKind::Forbidden,
    description: "The operation asked for a key the call does not name, neither with --key nor in a field of its request; nothing was signed with it.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    NETWORK_REQUIRED,
    KEY_LABEL_INVALID,
    KEY_REQUIRED,
    KEY_NOT_NAMED,
];
