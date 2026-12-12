//! The failures of the XS3 helpers of the chain port: a bucket that is not on the chain. The
//! texts of an address and a ref are read by the router `s3`, which owns their codes. A router
//! lists the codes it can end with in its own contract.

use x_core::{ErrorCode, ErrorKind};

/// x's failure when a bucket it cannot go on without is not on the chain; the chain's own error
/// is [`BUCKET_NOT_FOUND`](super::BUCKET_NOT_FOUND).
pub const BUCKET_MISSING: ErrorCode = ErrorCode {
    code: "bucket_not_found",
    kind: ErrorKind::NotFound,
    description: "The chain has no bucket of this address, ref, identifier or lease.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[BUCKET_MISSING];
