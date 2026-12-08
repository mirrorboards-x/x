//! Who acts and where, which the flow tells the host once before the operation runs; the
//! terminal writes it on standard error (decision X-15).

use serde::Serialize;

/// The acting key and the network of a call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhoActs {
    pub label: String,
    pub address: String,
    /// The network's name and chain id; `None` for an operation without a network.
    pub network: Option<String>,
    pub chain_id: Option<String>,
}

impl WhoActs {
    /// `acting as <label> (<address>) on <network> (<chain_id>)`.
    pub fn line(&self) -> String {
        let acting = format!("acting as {} ({})", self.label, self.address);

        match (&self.network, &self.chain_id) {
            (Some(network), Some(chain_id)) => format!("{acting} on {network} ({chain_id})"),
            _ => acting,
        }
    }
}

/// What a host does with [`WhoActs`].
pub type ShowWhoActs = Box<dyn FnOnce(&WhoActs)>;
