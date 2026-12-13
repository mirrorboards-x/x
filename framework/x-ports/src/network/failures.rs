//! The failures of the network port, on every host. A server's refusal is no failure of this
//! port: it is an answer with its status.

use x_core::{ErrorCode, ErrorKind};

pub const HTTP_CLIENT_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "http_client_unavailable",
    kind: ErrorKind::Internal,
    description: "The HTTP client cannot be built.",
};

pub const TLS_ROOTS_UNSUPPORTED: ErrorCode = ErrorCode {
    code: "tls_roots_unsupported",
    kind: ErrorKind::BadRequest,
    description: "A network description or a call has `tls_roots`, and the browser owns TLS: it \
                  trusts the roots of the browser and takes no others.",
};

pub const ADDRESS_INVALID: ErrorCode = ErrorCode {
    code: "address_invalid",
    kind: ErrorKind::BadRequest,
    description: "The address is no http:// or https:// address.",
};

pub const CONNECTION_FAILED: ErrorCode = ErrorCode {
    code: "connection_failed",
    kind: ErrorKind::Unavailable,
    description: "The server cannot be reached.",
};

pub const REQUEST_TIMED_OUT: ErrorCode = ErrorCode {
    code: "request_timed_out",
    kind: ErrorKind::Unavailable,
    description: "The server did not answer in time.",
};

pub const REQUEST_FAILED: ErrorCode = ErrorCode {
    code: "request_failed",
    kind: ErrorKind::BadGateway,
    description: "The call failed after it reached the server, before its answer came whole.",
};

pub const REDIRECT_NOT_FOLLOWED: ErrorCode = ErrorCode {
    code: "redirect_not_followed",
    kind: ErrorKind::BadGateway,
    description: "The server answered with a redirect (300–399), which x never follows.",
};

pub const ANSWER_TOO_LARGE: ErrorCode = ErrorCode {
    code: "answer_too_large",
    kind: ErrorKind::PayloadTooLarge,
    description: "The answer is larger than the host's limit.",
};

/// Every code above.
pub const ALL: &[ErrorCode] = &[
    HTTP_CLIENT_UNAVAILABLE,
    TLS_ROOTS_UNSUPPORTED,
    ADDRESS_INVALID,
    CONNECTION_FAILED,
    REQUEST_TIMED_OUT,
    REQUEST_FAILED,
    REDIRECT_NOT_FOLLOWED,
    ANSWER_TOO_LARGE,
];

#[cfg(test)]
mod tests {
    use super::*;

    /// `ALL` lists the codes in the order in which this file defines them.
    #[test]
    fn all_follows_the_order_in_which_the_codes_are_defined() {
        let defined: Vec<&str> = include_str!("failures.rs")
            .lines()
            .filter_map(|line| line.trim().strip_prefix("code: \""))
            .filter_map(|rest| rest.strip_suffix("\","))
            .collect();

        let listed: Vec<&str> = ALL.iter().map(|code| code.code).collect();

        assert_eq!(listed, defined);
    }
}
