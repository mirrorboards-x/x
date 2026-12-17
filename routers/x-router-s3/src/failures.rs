//! The failures of the objects of a bucket, and the one place that gives each answer of
//! `xs3-client` its code (decision X-48). The client returns a closed list of failures
//! ([`ClientError`], [`TransportFailure`], the server's [`Refusal`]), and each of them ends as one
//! of the codes below through an exhaustive `match`, so a case the client adds has no code until
//! this file gives it one.
//!
//! The codes name what a person can do. A refusal of the server keeps the server's own code in
//! its message, so nothing it said is lost, and the cases that call for the same step share a code.

use x_core::{ErrorCode, ErrorKind, Failure};
use x_ports::randomness::failures::RANDOMNESS_FAILED;
use xs3_client::{
    ClientError, ErrorCode as ServerCode, Refusal, ServerError, TransportFailure, TransportKind,
};

/// The shipped binary has no channel to a bucket yet: the mesh tunnel comes in a later step.
pub const TUNNEL_NOT_AVAILABLE: ErrorCode = ErrorCode {
    code: "tunnel_not_available",
    kind: ErrorKind::Unavailable,
    description: "The objects of a bucket are reached through the mesh tunnel (MS-44, XS-61), which \
                  a later step brings; this build has no other channel to a bucket and tries none.",
};

/// The channel was closed before an answer came.
pub const TUNNEL_CLOSED: ErrorCode = ErrorCode {
    code: "tunnel_closed",
    kind: ErrorKind::Unavailable,
    description: "The channel to the bucket was closed, or could not be made, before an answer \
                  came; a read was tried again, and a change was sent once.",
};

/// A body stopped before its end.
pub const TUNNEL_CUT: ErrorCode = ErrorCode {
    code: "tunnel_cut",
    kind: ErrorKind::BadGateway,
    description: "The answer of the bucket stopped before its end.",
};

/// The bytes that came are no answer of XS3.
pub const TUNNEL_ANSWER_MALFORMED: ErrorCode = ErrorCode {
    code: "tunnel_answer_malformed",
    kind: ErrorKind::BadGateway,
    description: "The bytes that came from the bucket are no response of the contract of XS3.",
};

/// A failure of the host's own channel that is none of x's.
pub const TUNNEL_FAILED: ErrorCode = ErrorCode {
    code: "tunnel_failed",
    kind: ErrorKind::BadGateway,
    description: "The host's channel to the bucket failed in a way of its own, and gave no failure \
                  of x.",
};

/// A query sent a request that changes: the method decides read or change (X-7), and the channel
/// of a query takes GET and HEAD only.
pub const CHANNEL_NOT_READ: ErrorCode = ErrorCode {
    code: "channel_not_read",
    kind: ErrorKind::Internal,
    description: "A query asked its channel to send a request that is not GET or HEAD; nothing was \
                  sent. This is a defect of x.",
};

/// The listing has more pages than x reads in one call.
pub const LISTING_TOO_LONG: ErrorCode = ErrorCode {
    code: "listing_too_long",
    kind: ErrorKind::PayloadTooLarge,
    description: "A listing of the bucket has more pages than x reads in one call; narrow it with \
                  a longer prefix.",
};

/// The server has no such bucket, key, version, upload or stream.
pub const XS3_NOT_FOUND: ErrorCode = ErrorCode {
    code: "xs3_not_found",
    kind: ErrorKind::NotFound,
    description: "The bucket's server has no such bucket, key, version, upload or stream.",
};

/// The server refused the call.
pub const XS3_ACCESS_DENIED: ErrorCode = ErrorCode {
    code: "xs3_access_denied",
    kind: ErrorKind::Forbidden,
    description: "The bucket's server refused the call: it is outside the actions or the scope of \
                  the tunnel, or it writes where only the server writes.",
};

/// The envelope of the key service is missing, unknown or expired.
pub const XS3_ENVELOPE_EXPIRED: ErrorCode = ErrorCode {
    code: "xs3_envelope_expired",
    kind: ErrorKind::Unauthorized,
    description: "The guard of the bucket refused the call: the envelope is missing, unknown or \
                  expired (MS-75).",
};

/// The bucket takes no write now.
pub const XS3_BUCKET_NOT_WRITABLE: ErrorCode = ErrorCode {
    code: "xs3_bucket_not_writable",
    kind: ErrorKind::Forbidden,
    description: "The bucket takes no write: it is read-only, it has no key yet, or the write \
                  would pass its quota or its limit of objects.",
};

/// The key of the epoch the call used is no longer the current one.
pub const XS3_KEY_EPOCH_STALE: ErrorCode = ErrorCode {
    code: "xs3_key_epoch_stale",
    kind: ErrorKind::Conflict,
    description: "The bucket's key moved to a later epoch than the one the call used (XS-31).",
};

/// The call holds no key of the epoch of a version.
pub const XS3_KEY_MISSING: ErrorCode = ErrorCode {
    code: "xs3_key_missing",
    kind: ErrorKind::Conflict,
    description: "The call holds no key of the epoch the version was written in, also after the \
                  bucket's keys were opened again once (X-6): the chain has no record of it yet, or \
                  the vault did not give it.",
};

/// The version asked for is a delete marker.
pub const XS3_DELETE_MARKER: ErrorCode = ErrorCode {
    code: "xs3_delete_marker",
    kind: ErrorKind::NotFound,
    description: "The version asked for is a delete marker (XS-35), which has no content to \
                  download.",
};

/// The file made of the pieces of two tries is not the version.
pub const XS3_DOWNLOAD_MISMATCH: ErrorCode = ErrorCode {
    code: "xs3_download_mismatch",
    kind: ErrorKind::BadGateway,
    description: "A download that went on from a part file did not pass the check of the whole \
                  file (X-34): the XS3 hash or a CRC sum is not the version's. The part was cut to \
                  zero, so the next try starts over.",
};

/// The state of the bucket does not allow the call.
pub const XS3_CONFLICT: ErrorCode = ErrorCode {
    code: "xs3_conflict",
    kind: ErrorKind::Conflict,
    description: "The state of the bucket does not allow the call: a condition failed, a nonce was \
                  used, a stream exists, or the versioning forbids it.",
};

/// The server reached is not the leader.
pub const XS3_NOT_LEADER: ErrorCode = ErrorCode {
    code: "xs3_not_leader",
    kind: ErrorKind::Unavailable,
    description: "The replica reached is not the leader of the bucket, and the call must go to \
                  the leader (XS-25); the channel is to be opened again.",
};

/// The bucket cannot answer now.
pub const XS3_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "xs3_unavailable",
    kind: ErrorKind::Unavailable,
    description: "The bucket cannot answer now: its copy of the chain is stale, its replica does \
                  not serve, it is slowed down or its backend failed; try again later.",
};

/// The call is larger than the replica takes.
pub const XS3_TOO_LARGE: ErrorCode = ErrorCode {
    code: "xs3_too_large",
    kind: ErrorKind::PayloadTooLarge,
    description: "A segment, an open part or an entry is larger than the replica takes (XS-65).",
};

/// The call is no request of the contract.
pub const XS3_REQUEST_REFUSED: ErrorCode = ErrorCode {
    code: "xs3_request_refused",
    kind: ErrorKind::BadRequest,
    description: "The bucket's server refused the request as malformed, out of range or breaking \
                  the format of XS3.",
};

/// The server does not do what was asked.
pub const XS3_NOT_IMPLEMENTED: ErrorCode = ErrorCode {
    code: "xs3_not_implemented",
    kind: ErrorKind::BadRequest,
    description: "The bucket's server does not do what the call asked (XS-20).",
};

/// The server broke the contract or the format.
pub const XS3_ANSWER_INVALID: ErrorCode = ErrorCode {
    code: "xs3_answer_invalid",
    kind: ErrorKind::BadGateway,
    description: "The bucket's server answered what the contract or the format of XS3 does not \
                  allow: a code outside the table, a listing outside the bounds of a key, an \
                  answer that repeats itself.",
};

/// The client refused what the call asked, before anything was sent.
pub const XS3_CLIENT_REFUSED: ErrorCode = ErrorCode {
    code: "xs3_client_refused",
    kind: ErrorKind::BadRequest,
    description: "The client library refused what the call asked, or failed on the caller's side \
                  (a source, a ticket, a key it does not hold); nothing was sent for it.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    TUNNEL_NOT_AVAILABLE,
    TUNNEL_CLOSED,
    TUNNEL_CUT,
    TUNNEL_ANSWER_MALFORMED,
    TUNNEL_FAILED,
    CHANNEL_NOT_READ,
    LISTING_TOO_LONG,
    XS3_NOT_FOUND,
    XS3_ACCESS_DENIED,
    XS3_ENVELOPE_EXPIRED,
    XS3_BUCKET_NOT_WRITABLE,
    XS3_KEY_EPOCH_STALE,
    XS3_KEY_MISSING,
    XS3_DELETE_MARKER,
    XS3_DOWNLOAD_MISMATCH,
    XS3_CONFLICT,
    XS3_NOT_LEADER,
    XS3_UNAVAILABLE,
    XS3_TOO_LARGE,
    XS3_REQUEST_REFUSED,
    XS3_NOT_IMPLEMENTED,
    XS3_ANSWER_INVALID,
    XS3_CLIENT_REFUSED,
];

/// The failure of a call of the client: one `match` over every case of [`ClientError`]. A failure
/// of the transport and a refusal of the server go to their own functions, each one exhaustive too.
pub fn failure_of_client(error: ClientError) -> Failure {
    match error {
        ClientError::Server(error) => failure_of_server(&error),
        ClientError::Transport(failure) => failure_of_transport(failure),
        ClientError::Random(_) => {
            RANDOMNESS_FAILED.failure("the host's generator of randomness failed")
        }
        ClientError::Format(reason) => XS3_ANSWER_INVALID.failure(format!(
            "the bucket's data break the format of XS3: {reason:?}"
        )),
        ClientError::Protocol(violation) => XS3_ANSWER_INVALID.failure(format!(
            "the bucket's server broke the contract: {violation:?}"
        )),
        ClientError::Stream(reason) => XS3_ANSWER_INVALID.failure(format!(
            "an entry of a stream breaks the format of XS3: {reason:?}"
        )),
        ClientError::KeyMissing { epoch } => XS3_KEY_MISSING.failure(format!(
            "the call holds no key of the epoch {epoch} of the bucket, in which the version was written"
        )),
        ClientError::DeleteMarker { version } => XS3_DELETE_MARKER.failure(format!(
            "the version {version} is a delete marker (XS-35): it has no content"
        )),
        refused @ (ClientError::Source(_)
        | ClientError::SourceSize { .. }
        | ClientError::SourceChanged
        | ClientError::VersionChanged
        | ClientError::Ticket(_)
        | ClientError::EntryTooLarge { .. }
        | ClientError::Usage(_)) => {
            XS3_CLIENT_REFUSED.failure(format!("the client library refused the call: {refused:?}"))
        }
    }
}

/// The failure of a transport, by its kind. A failure of the host's own that carries one of x's
/// failures is that failure, unchanged: the host says `cancelled`, `call_ended` or
/// `tunnel_not_available` in its own words (xs3's answer to x, 2026-12-15).
pub fn failure_of_transport(failure: TransportFailure) -> Failure {
    match failure.kind {
        TransportKind::Closed => TUNNEL_CLOSED.failure(failure.message),
        TransportKind::Cut => TUNNEL_CUT.failure(failure.message),
        TransportKind::Cancelled => Failure::cancelled(),
        TransportKind::Malformed => TUNNEL_ANSWER_MALFORMED.failure(failure.message),
        TransportKind::Host => failure
            .source
            .as_deref()
            .and_then(|source| source.downcast_ref::<Failure>())
            .cloned()
            .unwrap_or_else(|| TUNNEL_FAILED.failure(failure.message)),
    }
}

/// The failure of a refusal of the server, by its code of XS-66 (the table of the contract).
pub fn failure_of_server(error: &ServerError) -> Failure {
    let code = error.refusal.code();
    let text = |ours: ErrorCode| {
        ours.failure(format!(
            "the bucket's server refused with {code:?}: {}{}",
            error.message,
            detail(&error.refusal)
        ))
    };

    match code {
        ServerCode::NoSuchBucket
        | ServerCode::NoSuchKey
        | ServerCode::NoSuchVersion
        | ServerCode::NoSuchUpload
        | ServerCode::NoSuchStream
        | ServerCode::StreamTrimmed => text(XS3_NOT_FOUND),
        ServerCode::AccessDenied => text(XS3_ACCESS_DENIED),
        ServerCode::ExpiredToken => text(XS3_ENVELOPE_EXPIRED),
        ServerCode::BucketReadOnly
        | ServerCode::BucketHasNoKey
        | ServerCode::QuotaExceeded
        | ServerCode::ObjectLimitExceeded => text(XS3_BUCKET_NOT_WRITABLE),
        ServerCode::KeyEpochStale => text(XS3_KEY_EPOCH_STALE),
        ServerCode::NonceReused
        | ServerCode::StreamExists
        | ServerCode::PreconditionFailed
        | ServerCode::InvalidBucketState => text(XS3_CONFLICT),
        ServerCode::NotLeader => text(XS3_NOT_LEADER),
        ServerCode::ChainStale
        | ServerCode::ReplicaNotServing
        | ServerCode::SlowDown
        | ServerCode::ServiceUnavailable => text(XS3_UNAVAILABLE),
        ServerCode::EntityTooLarge | ServerCode::EntryTooLarge => text(XS3_TOO_LARGE),
        ServerCode::InvalidXs3Format
        | ServerCode::InvalidPart
        | ServerCode::InvalidRange
        | ServerCode::InvalidPartOrder
        | ServerCode::InvalidArgument
        | ServerCode::MalformedXml
        | ServerCode::MissingContentLength => text(XS3_REQUEST_REFUSED),
        ServerCode::NotImplemented => text(XS3_NOT_IMPLEMENTED),
        ServerCode::Protocol => text(XS3_ANSWER_INVALID),
    }
}

/// What the header of a refusal says, for a person: the epoch, the term, the first number or the
/// seconds to wait.
fn detail(refusal: &Refusal) -> String {
    match refusal {
        Refusal::KeyEpochStale { epoch } => format!(" (the current epoch is {epoch})"),
        Refusal::NotLeader { term } => format!(" (the term is {term})"),
        Refusal::StreamTrimmed { first } => format!(" (the first number available is {first})"),
        Refusal::ChainStale { retry_after_secs } => {
            format!(" (try again in {retry_after_secs} s)")
        }
        Refusal::Plain(_) => String::new(),
        Refusal::Protocol(unknown) => {
            format!(" (the code {:?} is no code of the table)", unknown.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// `ALL` lists each code once, each in `snake_case`.
    #[test]
    fn all_lists_each_code_once_in_snake_case() {
        let names: Vec<&str> = ALL.iter().map(|code| code.code).collect();
        let distinct: BTreeSet<&str> = names.iter().copied().collect();

        assert_eq!(names.len(), distinct.len(), "{names:?}");
        assert!(names.iter().all(|name| {
            name.chars().all(|letter| {
                letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '_'
            })
        }));
    }
}
