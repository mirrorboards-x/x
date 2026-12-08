//! A network as data (decision X-10): what a call needs to talk to one chain. The terminal reads
//! more networks from its configuration; a browser and Flutter get them from their page or app.
//! The built-in network is `localnet`; testnet and mainnet join once they have a `chain_id`.

use serde::{Deserialize, Serialize};

use crate::decimal::Decimal;

/// The kind of a network. The localnet keys sign only for a network of the kind `local`
/// (decision X-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkKind {
    Local,
    Test,
    Main,
}

impl NetworkKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Test => "test",
            Self::Main => "main",
        }
    }
}

/// One network: its name in a call, its chain and how fees are paid on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    /// The name a call gives, e.g. `localnet`.
    pub name: String,
    /// The chain's id, checked against the node before anything is signed, e.g. `aura-local-1`.
    pub chain_id: String,
    /// The address of the node's CometBFT RPC, e.g. `http://localhost:26657`.
    pub rpc: String,
    /// The denomination fees are paid in, e.g. `uakt`.
    pub fee_denom: String,
    /// The price of one unit of gas in `fee_denom`, a decimal as text, e.g. `0.025`.
    pub gas_price: String,
    /// What the gas a simulation used is multiplied by, a decimal as text, e.g. `1.5`.
    pub gas_adjustment: String,
    pub kind: NetworkKind,
}

/// The name of the built-in local network.
pub const LOCALNET: &str = "localnet";

impl Network {
    /// The networks built into `x`.
    pub fn built_in_networks() -> Vec<Self> {
        vec![Self {
            name: LOCALNET.to_owned(),
            chain_id: "aura-local-1".to_owned(),
            rpc: "http://localhost:26657".to_owned(),
            fee_denom: "uakt".to_owned(),
            gas_price: "0.025".to_owned(),
            gas_adjustment: "1.5".to_owned(),
            kind: NetworkKind::Local,
        }]
    }

    /// The built-in network named `name`.
    pub fn built_in(name: &str) -> Option<Self> {
        Self::built_in_networks()
            .into_iter()
            .find(|network| network.name == name)
    }

    /// Checks every field, so a network read from a file is refused whole when one is wrong.
    pub fn check(&self) -> Result<(), String> {
        let refuse = |problem: String| Err(format!("the network `{}`: {problem}", self.name));

        let has_a_good_name = !self.name.is_empty()
            && self.name.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
            });
        if !has_a_good_name {
            return refuse("its name has lower-case letters, digits and `-` only".to_owned());
        }
        if self.chain_id.is_empty() {
            return refuse("its chain_id is empty".to_owned());
        }
        let has_an_http_address =
            self.rpc.starts_with("http://") || self.rpc.starts_with("https://");
        if !has_an_http_address {
            return refuse(format!(
                "its rpc {:?} is no http:// or https:// address",
                self.rpc
            ));
        }
        if self.fee_denom.is_empty() {
            return refuse("its fee_denom is empty".to_owned());
        }
        if let Err(problem) = self.gas_price() {
            return refuse(format!("its gas_price: {problem}"));
        }
        if let Err(problem) = self.gas_adjustment() {
            return refuse(format!("its gas_adjustment: {problem}"));
        }

        Ok(())
    }

    pub fn gas_price(&self) -> Result<Decimal, String> {
        Decimal::parse(&self.gas_price)
    }

    pub fn gas_adjustment(&self) -> Result<Decimal, String> {
        Decimal::parse(&self.gas_adjustment)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_localnet_is_built_in_and_valid() {
        let localnet = Network::built_in(LOCALNET).unwrap();

        assert_eq!(localnet.chain_id, "aura-local-1");
        assert_eq!(localnet.kind, NetworkKind::Local);
        assert_eq!(localnet.check(), Ok(()));
        assert_eq!(Network::built_in("mainnet"), None);
    }

    #[test]
    fn a_network_with_a_wrong_field_is_refused() {
        let mut network = Network::built_in(LOCALNET).unwrap();
        network.gas_price = "cheap".to_owned();

        let refused = network.check().unwrap_err();

        assert!(refused.contains("gas_price"), "{refused}");
    }
}
