//! The effect of the chain port's changing call.

use serde::Serialize;
use x_core::{EffectKind, PortName};

pub const TX_BROADCAST: EffectKind = EffectKind {
    port: PortName::Chain,
    kind: "tx_broadcast",
    description: "A transaction reached the node, or may have: it may wait for a block or be in one, and its hash finds it.",
};

/// Every kind above.
pub const ALL: &[EffectKind] = &[TX_BROADCAST];

/// The facts of [`TX_BROADCAST`].
#[derive(Debug, Serialize)]
pub struct TxBroadcast<'a> {
    /// The network's name.
    pub network: &'a str,
    /// The transaction's hash, upper-case hex.
    pub hash: &'a str,
}
