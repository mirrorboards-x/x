//! The failures of the data keys' memory.

use x_core::{ErrorCode, ErrorKind};

pub const DATA_KEY_EPOCH_INVALID: ErrorCode = ErrorCode {
    code: "data_key_epoch_invalid",
    kind: ErrorKind::BadRequest,
    description: "A data key was asked for by epoch 0, which has no key: the epochs of a bucket start at 1.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[DATA_KEY_EPOCH_INVALID];
