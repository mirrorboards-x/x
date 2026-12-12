//! The failures of the chain port. A router turns the refusals of its own module into its own
//! codes ([`crate::chain::ChainRefusal`]); what it does not know stays `chain_refused`.

use x_core::{ErrorCode, ErrorKind};

pub const CHAIN_ID_MISMATCH: ErrorCode = ErrorCode {
    code: "chain_id_mismatch",
    kind: ErrorKind::Conflict,
    description: "The node serves another chain than the network names; x neither reads from it nor signs for it.",
};

pub const ACCOUNT_NOT_FOUND: ErrorCode = ErrorCode {
    code: "account_not_found",
    kind: ErrorKind::NotFound,
    description: "The chain has no account of this address: it never received anything.",
};

pub const ACCOUNT_CANNOT_SIGN: ErrorCode = ErrorCode {
    code: "account_cannot_sign",
    kind: ErrorKind::Forbidden,
    description: "The signing key's address is the account of a module, which no key signs for.",
};

pub const CHAIN_REFUSED: ErrorCode = ErrorCode {
    code: "chain_refused",
    kind: ErrorKind::Conflict,
    description: "The chain refused: a query, the check of a transaction or its block answered with a code other than 0.",
};

pub const TX_NOT_INCLUDED: ErrorCode = ErrorCode {
    code: "tx_not_included",
    kind: ErrorKind::Conflict,
    description: "The transaction was sent, and no block took it within the host's limit; its hash is in the effect tx_broadcast.",
};

/// A swap of the `bme` module that a block took did not settle in the host's limit, or the
/// ledger has no such request (ID-71).
pub const SWAP_NOT_SETTLED: ErrorCode = ErrorCode {
    code: "swap_not_settled",
    kind: ErrorKind::Conflict,
    description: "A swap of AKT for ACT was taken by a block and did not settle within the host's limit; it settles at an epoch block of the bme module, and its coins are the module's until then.",
};

pub const NODE_CALL_FAILED: ErrorCode = ErrorCode {
    code: "node_call_failed",
    kind: ErrorKind::BadGateway,
    description: "The node answered a call with an HTTP or JSON-RPC error.",
};

pub const NODE_ANSWER_UNREADABLE: ErrorCode = ErrorCode {
    code: "node_answer_unreadable",
    kind: ErrorKind::BadGateway,
    description: "The node's answer is not what CometBFT RPC or the chain's protobuf says.",
};

pub const FEE_NOT_COMPUTABLE: ErrorCode = ErrorCode {
    code: "fee_not_computable",
    kind: ErrorKind::BadRequest,
    description: "The network's gas price or gas adjustment gives no fee.",
};

/// A router asked for a transaction without a signer or with one key twice (decision X-28):
/// a fault of x, not of the person.
pub const SIGNERS_INVALID: ErrorCode = ErrorCode {
    code: "signers_invalid",
    kind: ErrorKind::Internal,
    description: "The transaction names no signer, or one key twice, under one label or two; nothing was simulated or signed.",
};

/// The signer's answer to an approval does not hold one signature of each key asked, in the
/// approval's order (decision X-28).
pub const SIGNATURES_MISMATCHED: ErrorCode = ErrorCode {
    code: "signatures_mismatched",
    kind: ErrorKind::Internal,
    description: "The signer did not answer one signature of each signer, in their order; nothing was broadcast.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    CHAIN_ID_MISMATCH,
    ACCOUNT_NOT_FOUND,
    ACCOUNT_CANNOT_SIGN,
    CHAIN_REFUSED,
    TX_NOT_INCLUDED,
    SWAP_NOT_SETTLED,
    NODE_CALL_FAILED,
    NODE_ANSWER_UNREADABLE,
    FEE_NOT_COMPUTABLE,
    SIGNERS_INVALID,
    SIGNATURES_MISMATCHED,
];
