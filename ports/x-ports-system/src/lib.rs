//! The simple ports of the operating system (x-spec, chapter "Porty"): [`SystemNetwork`], the
//! network over reqwest with rustls on Tokio, [`SystemClock`], the system's clock,
//! [`SystemFiles`], files read and written in chunks, and [`SystemRandomness`], the system's
//! cryptographic generator. All pass the conformance suites of their ports (decision X-18).

#![forbid(unsafe_code)]

mod clock;
mod connection;
mod files;
mod network;
mod randomness;

pub use clock::SystemClock;
pub use connection::{SystemConnection, SystemConnectionOptions};
#[doc(hidden)]
pub use files::{PartStore, StdPartStore};
pub use files::{SYNC_EVERY_BYTES, SystemFiles};
pub use network::{SystemNetwork, SystemNetworkOptions};
pub use randomness::SystemRandomness;
