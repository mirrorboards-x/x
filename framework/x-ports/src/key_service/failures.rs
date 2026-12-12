//! The failures of the key service port (decision X-39), the same on every host. A service's
//! own refusal of an upload is [`KEY_SERVICE_REFUSED`] with the service's code, never an answer
//! the port trusts without its signature.

use x_core::{ErrorCode, ErrorKind};

/// The network has no table `keys` (decision X-10), so no call of the port has a service to
/// reach: the call is refused before anything is sent.
pub const KEY_SERVICE_UNKNOWN: ErrorCode = ErrorCode {
    code: "key_service_unknown",
    kind: ErrorKind::BadRequest,
    description: "The network has no key service: its table `keys` is missing, so nothing was sent.",
};

/// An answer of the service without a valid signature of the network's key: wrong key, wrong
/// domain, wrong message, high s, a signature missing or not 64 bytes, an answer that does not
/// read. Nothing of it reaches the operation.
pub const KEY_SERVICE_SIGNATURE_INVALID: ErrorCode = ErrorCode {
    code: "key_service_signature_invalid",
    kind: ErrorKind::BadGateway,
    description: "The key service's answer has no valid signature of the network's key (secp256k1, over the SHA-256 of its domain and the message), or is no message of its domain at all; x uses nothing of it.",
};

/// The service refused in a receipt whose signature checked and which names the upload sent:
/// the message names the service's code (HS-79, SE-14).
pub const KEY_SERVICE_REFUSED: ErrorCode = ErrorCode {
    code: "key_service_refused",
    kind: ErrorKind::Conflict,
    description: "The key service refused: its signed receipt, which names the upload sent, has a result other than `accepted`; the service's code is in the message.",
};

/// A signed receipt, a refusal too, names something other than the upload that was sent. For a
/// service's keys a refusal names the chain or the service wrongly, and an `accepted` one also
/// the key hash or the service id; for a secret every receipt must name all six fields, so any
/// of them wrong or empty is a mismatch.
pub const KEY_SERVICE_RECEIPT_MISMATCH: ErrorCode = ErrorCode {
    code: "key_service_receipt_mismatch",
    kind: ErrorKind::BadGateway,
    description: "The key service's signed receipt has a field other than the upload sent (for a service's keys the chain or the service, and in `accepted` also the key hash or the service id; for a secret any of the six fields: chain, service id, name, incarnation, version, content hash); x takes it for no answer to this upload.",
};

/// An answer that is no signed receipt: any status other than 200 without a signature that
/// checks, whatever code its body names. An unsigned answer refuses nothing: anyone on the
/// way can forge it.
pub const KEY_SERVICE_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "key_service_unavailable",
    kind: ErrorKind::Unavailable,
    description: "The key service gave no signed answer: its HTTP entry answered with a status other than 200, which proves nothing; the status is in the message, and the upload may or may not have reached the service.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    KEY_SERVICE_UNKNOWN,
    KEY_SERVICE_SIGNATURE_INVALID,
    KEY_SERVICE_REFUSED,
    KEY_SERVICE_RECEIPT_MISMATCH,
    KEY_SERVICE_UNAVAILABLE,
];
