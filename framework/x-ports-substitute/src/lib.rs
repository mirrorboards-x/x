//! The substitute ports of `x` (x-spec, "Porty zastępcze"): what a test runs a router on
//! instead of the real network, clock, files, randomness and signer. A test of a router touches
//! no real network, disk or clock (decision X-19), no real file (decision X-34) and no real
//! randomness (decision X-35).
//!
//! - [`SubstituteNetwork`]: answers by script, through the servers a test places at addresses,
//!   and records every call;
//! - [`SubstituteNode`]: a substitute CometBFT node on the substitute network, with `status`,
//!   `abci_query` by path, `broadcast_tx_sync` and `tx`, and state the test sets;
//! - [`SubstituteAura`]: the identity and service modules of Aura on that node, in memory;
//! - [`FakeKeyService`]: the key service of a network, signing with a test key;
//! - [`SubstituteBme`]: the swap of `bme` between `uakt` and `uact`, the hosting account's way to
//!   pay what a replica reserves;
//! - [`SubstituteXs3`]: the buckets of the `xs3` module with their keys, as far as Ł4a's messages
//!   and queries go;
//! - [`SubstituteMarket`]: the deployments, bids and leases of the replicas, with scripted
//!   providers that bid;
//! - [`SteeredClock`]: a clock the test moves, which the network's pauses move too;
//! - [`SubstituteFiles`]: files kept in memory, read and written in chunks as the port says;
//! - [`SeededRandomness`]: a generator whose bytes the test's seed fixes;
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
pub mod bme;
pub mod chain_node;
pub mod clock;
pub mod connection;
pub mod escrow;
pub mod example_world;
pub mod files;
pub mod hosting;
pub mod key_service;
pub mod market;
pub mod network;
pub mod randomness;
pub mod signer;
pub mod xs3;

pub use aura::SubstituteAura;
pub use bme::SubstituteBme;
pub use chain_node::SubstituteNode;
pub use clock::SteeredClock;
pub use connection::SubstituteConnection;
pub use example_world::ExampleWorld;
pub use files::SubstituteFiles;
pub use key_service::FakeKeyService;
pub use market::SubstituteMarket;
pub use network::{SubstituteNetwork, SubstituteServer};
pub use randomness::SeededRandomness;
pub use signer::SubstituteSigner;
pub use xs3::SubstituteXs3;
