//! The router `key`: the keys the host's signer port holds (decision X-11).
//!
//! - `key list` gives each key's label, public key and address; it never reaches a network.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XKeyRouter,
    context: x_core::CallContext,
    ports: ports::KeyPortsRead,
    namespace: "key",
    description: "List the keys this host signs with: their labels, public keys and addresses.",
    groups: {},
}
