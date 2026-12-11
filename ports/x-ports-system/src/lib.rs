//! The simple ports of the operating system (x-spec, chapter "Porty"): [`SystemNetwork`], the
//! network over reqwest with rustls on Tokio, [`SystemClock`], the system's clock, and
//! [`SystemRandomness`], the system's cryptographic generator. All pass the conformance suites
//! of their ports (decision X-18).

#![forbid(unsafe_code)]

mod clock;
mod network;
mod randomness;

pub use clock::SystemClock;
pub use network::{SystemNetwork, SystemNetworkOptions};
pub use randomness::SystemRandomness;
