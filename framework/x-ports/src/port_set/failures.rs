//! The failures of the ports of a call, whichever port gives them.

use x_core::{ErrorCode, ErrorKind, Failure};

/// An operation used a port of a call that has ended, e.g. ports it kept from an earlier call:
/// every operation of the call's chain and network ports refuses it before anything else. A read
/// of the data keys, which are no port, refuses so too, and also once the host's port set was
/// dropped.
pub const CALL_ENDED: ErrorCode = ErrorCode {
    code: "call_ended",
    kind: ErrorKind::Forbidden,
    description: "The operation used a port of a call that has ended, or read the data keys of a call whose port set was dropped; nothing was read, simulated, signed or sent.",
};

/// A host has no implementation of a port, and a call needs it (decision X-6): the host puts a
/// refusal in the port's place, and every call of it ends with this code, naming the port and
/// the host, before anything is read, written or sent. The same code says that a host installed
/// no key check (`PortSet::with_key_check`), which opening a bucket's keys needs.
pub const PORT_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "port_unavailable",
    kind: ErrorKind::BadRequest,
    description: "The host has no implementation of a port this call needs, or installed no key \
                  check for opening a bucket's keys; nothing was read, written or sent. Use a \
                  host that has it.",
};

/// The refusal of the port `port` on the host `host`, in one wording for every port.
pub fn port_unavailable(port: &str, host: &str) -> Failure {
    PORT_UNAVAILABLE.failure(format!(
        "the {port} port is not available on the {host} host; nothing was read, written or sent"
    ))
}

/// Every code above.
pub const ALL: &[ErrorCode] = &[CALL_ENDED, PORT_UNAVAILABLE];
