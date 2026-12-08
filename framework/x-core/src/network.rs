//! A network as data (decision X-10): what a call needs to talk to one chain. The terminal reads
//! more networks from its configuration; a browser and Flutter get them from their page or app.
//! The built-in network is `localnet`; testnet and mainnet join once they have a `chain_id`.

use std::net::{Ipv4Addr, Ipv6Addr};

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
    /// The chain's id, checked against the node before the first call to it, e.g.
    /// `aura-local-1`.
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

    /// Checks every field, so a network read from a file is refused whole when one is wrong:
    ///
    /// - `name`: lower-case letters, digits and `-`;
    /// - `chain_id`: not empty, no white space;
    /// - `rpc`: an `http://` or `https://` address with a host; for a network of the kind
    ///   `local`, a loopback host (`localhost`, `127.0.0.0/8`, `::1`), so the localnet keys never
    ///   sign for a chain reached elsewhere (decision X-13);
    /// - `fee_denom`: not empty;
    /// - `gas_price`: a decimal above 0; `gas_adjustment`: a decimal of at least 1.
    pub fn check(&self) -> Result<(), String> {
        let refuse = |problem: String| Err(format!("the network `{}`: {problem}", self.name));

        let has_a_good_name = !self.name.is_empty()
            && self.name.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
            });
        if !has_a_good_name {
            return refuse("its name has lower-case letters, digits and `-` only".to_owned());
        }
        if self.chain_id.is_empty() || self.chain_id.chars().any(char::is_whitespace) {
            return refuse(format!(
                "its chain_id {:?} is empty or has white space",
                self.chain_id
            ));
        }
        let host = match host_of(&self.rpc) {
            Ok(host) => host,
            Err(problem) => return refuse(format!("its rpc {:?} {problem}", self.rpc)),
        };
        if self.kind == NetworkKind::Local && !is_loopback(host) {
            return refuse(format!(
                "it is of the kind `local`, and its rpc {:?} is not on this computer \
                 (localhost, 127.0.0.0/8 or ::1)",
                self.rpc
            ));
        }
        if self.fee_denom.is_empty() {
            return refuse("its fee_denom is empty".to_owned());
        }
        match self.gas_price() {
            Err(problem) => return refuse(format!("its gas_price: {problem}")),
            Ok(price) if price.is_zero() => {
                return refuse("its gas_price is 0, and a fee is above 0".to_owned());
            }
            Ok(_) => {}
        }
        match self.gas_adjustment() {
            Err(problem) => return refuse(format!("its gas_adjustment: {problem}")),
            Ok(adjustment) if !adjustment.is_at_least_one() => {
                return refuse(format!(
                    "its gas_adjustment {} is below 1, and a transaction asks for at least the \
                     gas its simulation used",
                    self.gas_adjustment
                ));
            }
            Ok(_) => {}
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

/// The host of an `http://` or `https://` address: the part between the scheme and the port,
/// path, query or fragment; an IPv6 host without its brackets.
fn host_of(address: &str) -> Result<&str, String> {
    let rest = address
        .strip_prefix("http://")
        .or_else(|| address.strip_prefix("https://"))
        .ok_or_else(|| "is no http:// or https:// address".to_owned())?;
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .expect("a split has a first part");
    if authority.contains('@') {
        return Err("names a user, and a node's address names none".to_owned());
    }

    let (host, port) = match authority.strip_prefix('[') {
        Some(bracketed) => {
            let (host, after) = bracketed
                .split_once(']')
                .ok_or_else(|| "has an IPv6 host without its `]`".to_owned())?;
            let port = match after {
                "" => None,
                after => Some(
                    after
                        .strip_prefix(':')
                        .ok_or_else(|| "has text after its IPv6 host".to_owned())?,
                ),
            };
            if host.parse::<Ipv6Addr>().is_err() {
                return Err(format!("has the host [{host}], which is no IPv6 address"));
            }

            (host, port)
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };

    if host.is_empty() {
        return Err("has no host".to_owned());
    }
    if let Some(port) = port {
        let is_a_port = !port.is_empty()
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|port| port > 0);
        if !is_a_port {
            return Err(format!(
                "has the port {port:?}, which is no port 1 to 65535"
            ));
        }
    }

    Ok(host)
}

/// Whether `host` is this computer: `localhost`, an address of `127.0.0.0/8` or `::1`.
fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<Ipv4Addr>()
            .is_ok_and(|address| address.is_loopback())
        || host
            .parse::<Ipv6Addr>()
            .is_ok_and(|address| address.is_loopback())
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

    fn checked(change: impl Fn(&mut Network)) -> Result<(), String> {
        let mut network = Network::built_in(LOCALNET).unwrap();
        change(&mut network);

        network.check()
    }

    #[test]
    fn the_rpc_is_an_http_address_with_a_host() {
        for rpc in [
            "http://localhost",
            "http://LOCALHOST:26657/",
            "http://127.0.0.1:26657",
            "http://127.1.2.3",
            "https://[::1]:443/rpc",
        ] {
            assert_eq!(
                checked(|network| network.rpc = rpc.to_owned()),
                Ok(()),
                "{rpc}"
            );
        }
        for rpc in [
            "localhost:26657",
            "ftp://localhost",
            "http://",
            "http://:26657",
            "http://localhost:0",
            "http://localhost:70000",
            "http://localhost:port",
            "http://user@localhost",
            "http://[::1",
            "http://[nohost]",
        ] {
            let refused = checked(|network| network.rpc = rpc.to_owned()).unwrap_err();
            assert!(refused.contains("rpc"), "{rpc}: {refused}");
        }
    }

    #[test]
    fn a_local_network_is_reached_on_this_computer_only() {
        for rpc in [
            "http://10.0.0.1:26657",
            "https://rpc.example",
            "http://[::2]",
        ] {
            let refused = checked(|network| network.rpc = rpc.to_owned()).unwrap_err();
            assert!(refused.contains("kind `local`"), "{rpc}: {refused}");

            let elsewhere = checked(|network| {
                network.rpc = rpc.to_owned();
                network.kind = NetworkKind::Test;
            });
            assert_eq!(elsewhere, Ok(()), "{rpc}");
        }
    }

    #[test]
    fn the_chain_id_and_the_fee_are_sensible() {
        for chain_id in ["", "aura local", "aura-local-1\n"] {
            let refused = checked(|network| network.chain_id = chain_id.to_owned()).unwrap_err();
            assert!(refused.contains("chain_id"), "{chain_id:?}: {refused}");
        }
        let refused = checked(|network| network.gas_price = "0.000".to_owned()).unwrap_err();
        assert!(refused.contains("gas_price is 0"), "{refused}");
        let refused = checked(|network| network.gas_adjustment = "0.99".to_owned()).unwrap_err();
        assert!(refused.contains("below 1"), "{refused}");
        assert_eq!(
            checked(|network| network.gas_adjustment = "1".to_owned()),
            Ok(())
        );
    }
}
