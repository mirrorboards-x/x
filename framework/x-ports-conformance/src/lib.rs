//! The conformance suites of the simple ports (x-spec, "Zgodność portów", decision X-18). A
//! suite is written once, against the port's interface, and every implementation of the port
//! passes it. An implementation that does not pass it does not go into a host.
//!
//! Every suite has the same shape:
//!
//! - a trait `<Port>UnderTest`, which the test of an implementation fills in: it opens fresh
//!   values of the port and does what the port cannot do itself, e.g. move a steered clock;
//! - one function per promise, named after the promise;
//! - one entry, `check_<port>(&mut under_test)`, which checks every promise and names the
//!   broken ones.
//!
//! A suite reaches nothing beyond the port. The network's suite talks to the local test server
//! [`test_server`], which an implementation's test starts natively in its own process or, for a
//! browser, as the program `x-ports-test-server` and steers through [`test_server_control`].

#![forbid(unsafe_code)]

pub mod clock;
pub mod connection;
#[cfg(not(target_arch = "wasm32"))]
pub mod connection_server;
pub mod files;
pub mod key_service;
pub mod network;
mod promises;
pub mod randomness;
pub mod signer;
#[cfg(not(target_arch = "wasm32"))]
pub mod test_server;
pub mod test_server_control;

pub use promises::{Broken, BrokenPromise, PortNotConforming};
