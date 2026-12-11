//! The ports of `x` (x-spec, chapter "Porty"): the interfaces of the simple ports a host
//! implements, [`network`], [`clock`], [`randomness`] and [`signer`], and the composed port
//! [`chain`], which the framework builds from them for each call, bound to the call's network
//! and keys ([`port_set`]). The list is closed (decision X-6).
//!
//! A port with changing calls comes in two interfaces (decision X-7): the reading one, `…Read`,
//! and the full one that extends it. A query gets only reading ports, so a query written on the
//! full ones does not compile.
//!
//! Futures are not `Send`: the flow and the operations run on one thread on every host.

#![forbid(unsafe_code)]

pub mod chain;
pub mod clock;
pub mod network;
pub mod port_set;
pub mod randomness;
pub mod signer;
