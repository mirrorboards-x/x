//! The simple ports of the operating system (x-spec, chapter "Porty"): [`SystemNetwork`], the
//! network over reqwest with rustls on Tokio, and [`SystemClock`], the system's clock. Both pass
//! the conformance suites of their ports (decision X-18).

#![forbid(unsafe_code)]

mod clock;
mod network;

pub use clock::SystemClock;
pub use network::{SystemNetwork, SystemNetworkOptions};
