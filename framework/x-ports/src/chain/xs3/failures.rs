//! The failures of the XS3 helpers of the chain port: a bucket that is not on the chain, and the
//! two texts of XS-5 and XS-68, an address and a ref, that x refuses before it asks the chain.
//! A router lists the codes it can end with in its own contract.

use x_core::{ErrorCode, ErrorKind};

/// x's failure when a bucket it cannot go on without is not on the chain; the chain's own error
/// is [`BUCKET_NOT_FOUND`](super::BUCKET_NOT_FOUND).
pub const BUCKET_MISSING: ErrorCode = ErrorCode {
    code: "bucket_not_found",
    kind: ErrorKind::NotFound,
    description: "The chain has no bucket of this address, ref, identifier or lease.",
};

pub const BUCKET_ADDRESS_INVALID: ErrorCode = ErrorCode {
    code: "bucket_address_invalid",
    kind: ErrorKind::BadRequest,
    description: "The text is no bucket address `<name>.<organization>` (XS-5): the name is no label, or the organization is no top-level name.",
};

pub const BUCKET_ADDRESS_TOO_LONG: ErrorCode = ErrorCode {
    code: "bucket_address_too_long",
    kind: ErrorKind::BadRequest,
    description: "The bucket address has more than 63 characters, which S3 does not allow (XS-5); nothing was sent to the chain.",
};

pub const BUCKET_REF_INVALID: ErrorCode = ErrorCode {
    code: "bucket_ref_invalid",
    kind: ErrorKind::BadRequest,
    description: "The text is no bucket ref: the letter b and 24 characters a-z and 2-7 (XS-68).",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    BUCKET_MISSING,
    BUCKET_ADDRESS_INVALID,
    BUCKET_ADDRESS_TOO_LONG,
    BUCKET_REF_INVALID,
];
