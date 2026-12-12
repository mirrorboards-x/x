//! The failures of the data keys' memory.

use x_core::{ErrorCode, ErrorKind};

pub const DATA_KEY_EPOCH_INVALID: ErrorCode = ErrorCode {
    code: "data_key_epoch_invalid",
    kind: ErrorKind::BadRequest,
    description: "A data key was asked for by epoch 0, which has no key: the epochs of a bucket start at 1.",
};

/// A bucket of `custody: owner` that has no key yet (XS-56, `BucketHasNoKey`): its epoch is 0.
pub const BUCKET_HAS_NO_KEY: ErrorCode = ErrorCode {
    code: "bucket_has_no_key",
    kind: ErrorKind::Conflict,
    description: "The bucket has no key yet: it is of custody owner and at epoch 0, and its first key comes with its first rotation (XS-56); nothing was asked of the signer.",
};

/// A bucket whose key is not an owner's to open: the vault opens the wrapped keys of owner
/// buckets only, and the key of a platform bucket comes from the key service (XS-72).
pub const BUCKET_CUSTODY_NOT_OWNER: ErrorCode = ErrorCode {
    code: "bucket_custody_not_owner",
    kind: ErrorKind::Conflict,
    description: "The bucket is not of custody owner, so it has no wrapped keys for a signer to open: the key of a platform bucket comes from the key service; nothing was asked of the signer.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    DATA_KEY_EPOCH_INVALID,
    BUCKET_HAS_NO_KEY,
    BUCKET_CUSTODY_NOT_OWNER,
];
