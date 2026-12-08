//! The substitute ports of `x` (x-spec, "Porty zastępcze"): what a test runs a router on
//! instead of the real network, clock and signer. A test of a router touches no real network,
//! disk or clock (decision X-19).
//!
//! - [`SubstituteNetwork`]: answers by script, through the servers a test places at addresses,
//!   and records every call;
//! - [`SubstituteNode`]: a substitute CometBFT node on the substitute network, with `status`,
//!   `abci_query` by path, `broadcast_tx_sync` and `tx`, and state the test sets;
//! - [`SubstituteAura`]: the identity and service modules of Aura on that node, in memory;
//! - [`SteeredClock`]: a clock the test moves, which the network's pauses move too;
//! - [`SubstituteSigner`]: a signer with fixed test keys.
//!
//! [`ExampleWorld`] puts them together into the one state every example of the routers
//! describes, so a router's scenarios and the terminal's tests run the examples on the same
//! world.
//!
//! There is no substitute chain port: tests run the real chain port on these simple ports, so
//! a scenario checks the assembly of transactions too.

#![forbid(unsafe_code)]

pub mod aura;
pub mod chain_node;
pub mod clock;
pub mod example_world;
pub mod network;
pub mod signer;

pub use aura::SubstituteAura;
pub use chain_node::SubstituteNode;
pub use clock::SteeredClock;
pub use example_world::ExampleWorld;
pub use network::{SubstituteNetwork, SubstituteServer};
pub use signer::SubstituteSigner;
