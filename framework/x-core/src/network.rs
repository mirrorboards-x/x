//! A network as data (decision X-10): what a call needs to talk to one chain. The terminal reads
//! more networks from its configuration; a browser and Flutter get them from their page or app.
//! The built-in network is `localnet`; testnet and mainnet join once they have a `chain_id`.

use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Deserializer, Serialize};

use crate::decimal::Decimal;
use crate::key::PublicKey;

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
    /// The key service of the network, whole or not at all (decisions X-10 and X-39). Absence is
    /// spelled by leaving the field out; `null` is refused.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_keys"
    )]
    pub keys: Option<Keys>,
}

/// The `keys` of a network when the field is there: a table, never `null`.
fn present_keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Keys>, D::Error> {
    Keys::deserialize(deserializer).map(Some)
}

/// The table `keys` of a network: where its key service is and the two public keys that tell
/// it from any other server (decision X-10). The three fields come together, and both keys are
/// kept in lower case, whichever case they were written in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "KeysText")]
pub struct Keys {
    /// The HTTP entry of the key service (`AURA_KEYS_URL`), an `http://` or `https://` address.
    pub url: String,
    /// The X25519 key values and service keys are sealed to (SE-6, VK-2): 32 bytes as hex.
    pub sealing_key: String,
    /// The secp256k1 key that signs the service's answers (`AURA_KEYS_PUBLIC_KEY`, SE-18),
    /// compressed: 33 bytes as hex.
    pub public_key: String,
}

/// The table as it is written, before its hex is put in lower case.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeysText {
    url: String,
    sealing_key: String,
    public_key: String,
}

impl From<KeysText> for Keys {
    fn from(text: KeysText) -> Self {
        Self::new(text.url, text.sealing_key, text.public_key)
    }
}

impl Keys {
    /// A table whose keys are put in lower case; `Network::check` judges the rest.
    pub fn new(url: String, sealing_key: String, public_key: String) -> Self {
        Self {
            url,
            sealing_key: sealing_key.to_ascii_lowercase(),
            public_key: public_key.to_ascii_lowercase(),
        }
    }

    /// The sealing key as bytes.
    pub fn sealing_key_bytes(&self) -> Result<[u8; 32], String> {
        let bytes = hex::decode(&self.sealing_key).map_err(|_| "is no hex".to_owned())?;

        bytes
            .try_into()
            .map_err(|_| "is no 32 bytes as 64 hex digits".to_owned())
    }

    /// The key that signs the service's answers.
    pub fn public_key_bytes(&self) -> Result<PublicKey, String> {
        PublicKey::parse_hex(&self.public_key)
    }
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
            keys: None,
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
    /// - `gas_price`: a decimal above 0; `gas_adjustment`: a decimal of at least 1;
    /// - `keys`, if there are any: all three fields, `url` as `rpc` is (and on this computer for
    ///   a network of the kind `local`), `sealing_key` 32 bytes of hex, `public_key` 33.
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
        if let Some(keys) = &self.keys {
            self.check_keys(keys)?;
        }

        Ok(())
    }

    fn check_keys(&self, keys: &Keys) -> Result<(), String> {
        let refuse =
            |problem: String| Err(format!("the network `{}`: its keys.{problem}", self.name));

        let host = match host_of(&keys.url) {
            Ok(host) => host,
            Err(problem) => return refuse(format!("url {:?} {problem}", keys.url)),
        };
        if self.kind == NetworkKind::Local && !is_loopback(host) {
            return refuse(format!(
                "url {:?} is not on this computer, and the network is of the kind `local` \
                 (localhost, 127.0.0.0/8 or ::1)",
                keys.url
            ));
        }
        if let Err(problem) = keys.sealing_key_bytes() {
            return refuse(format!("sealing_key {:?} {problem}", keys.sealing_key));
        }
        if let Err(problem) = keys.public_key_bytes() {
            return refuse(format!("public_key: {problem}"));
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

    const SEALING_KEY: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const PUBLIC_KEY: &str = "02aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn keys() -> Keys {
        Keys {
            url: "http://localhost:8443".to_owned(),
            sealing_key: SEALING_KEY.to_owned(),
            public_key: PUBLIC_KEY.to_owned(),
        }
    }

    fn with_keys(change: impl Fn(&mut Keys)) -> Result<(), String> {
        with_keys_on(NetworkKind::Local, change)
    }

    fn with_keys_on(kind: NetworkKind, change: impl Fn(&mut Keys)) -> Result<(), String> {
        checked(|network| {
            let mut keys = keys();
            change(&mut keys);
            network.kind = kind;
            network.keys = Some(keys);
        })
    }

    const KINDS: [NetworkKind; 3] = [NetworkKind::Local, NetworkKind::Test, NetworkKind::Main];

    #[test]
    fn a_network_with_whole_keys_is_valid_and_gives_them() {
        let mut network = Network::built_in(LOCALNET).unwrap();
        assert_eq!(network.keys, None);
        network.keys = Some(keys());

        assert_eq!(network.check(), Ok(()));
        let given = network.keys.as_ref().unwrap();
        assert_eq!(given.sealing_key_bytes().unwrap(), [0x11; 32]);
        assert_eq!(given.public_key_bytes().unwrap().as_bytes()[0], 0x02);
    }

    #[test]
    fn a_half_table_of_keys_is_refused() {
        for field in ["url", "sealing_key", "public_key"] {
            for kind in KINDS {
                let refused = with_keys_on(kind, |keys| match field {
                    "url" => keys.url.clear(),
                    "sealing_key" => keys.sealing_key.clear(),
                    _ => keys.public_key.clear(),
                })
                .unwrap_err();
                assert!(refused.contains(field), "{field}: {refused}");
            }
        }

        let half = r#"{"url": "http://localhost:8443", "sealing_key": "11"}"#;
        assert!(serde_json::from_str::<Keys>(half).is_err());
        let unknown = r#"{"url": "u", "sealing_key": "s", "public_key": "p", "extra": 1}"#;
        assert!(serde_json::from_str::<Keys>(unknown).is_err());
    }

    #[test]
    fn a_sealing_key_that_is_not_32_bytes_of_hex_is_refused() {
        for sealing_key in [
            "11".repeat(31),
            "11".repeat(33),
            format!("{}zz", "11".repeat(31)),
            format!("0x{}", "11".repeat(31)),
        ] {
            for kind in KINDS {
                let refused =
                    with_keys_on(kind, |keys| keys.sealing_key = sealing_key.clone()).unwrap_err();
                assert!(refused.contains("sealing_key"), "{sealing_key}: {refused}");
            }
        }
    }

    #[test]
    fn a_public_key_that_is_not_a_compressed_secp256k1_key_is_refused() {
        for public_key in [
            "02".to_owned() + &"aa".repeat(31),
            "02".to_owned() + &"aa".repeat(33),
            "04".to_owned() + &"aa".repeat(32),
            "02".to_owned() + &"zz".repeat(32),
        ] {
            for kind in KINDS {
                let refused =
                    with_keys_on(kind, |keys| keys.public_key = public_key.clone()).unwrap_err();
                assert!(refused.contains("public_key"), "{public_key}: {refused}");
            }
        }
    }

    #[test]
    fn the_url_of_the_key_service_is_an_http_address() {
        for url in [
            "localhost:8443",
            "ftp://localhost",
            "http://",
            "http://localhost:0",
        ] {
            let refused = with_keys(|keys| keys.url = url.to_owned()).unwrap_err();
            assert!(refused.contains("keys.url"), "{url}: {refused}");
        }
    }

    #[test]
    fn a_local_network_has_a_key_service_on_this_computer_only() {
        let refused = with_keys(|keys| keys.url = "https://keys.example".to_owned()).unwrap_err();
        assert!(refused.contains("kind `local`"), "{refused}");
        assert!(refused.contains("keys.url"), "{refused}");

        let elsewhere = checked(|network| {
            network.kind = NetworkKind::Test;
            network.keys = Some(Keys {
                url: "https://keys.example".to_owned(),
                ..keys()
            });
        });
        assert_eq!(elsewhere, Ok(()));
    }

    #[test]
    fn hex_is_taken_in_either_case_and_kept_in_lower_case() {
        let written = format!(
            r#"{{"url": "http://localhost:8443", "sealing_key": "{}", "public_key": "02{}"}}"#,
            "AB".repeat(32),
            "CD".repeat(32)
        );

        let read: Keys = serde_json::from_str(&written).unwrap();

        assert_eq!(read.sealing_key, "ab".repeat(32));
        assert_eq!(read.public_key, format!("02{}", "cd".repeat(32)));
        let made = Keys::new(
            read.url.clone(),
            "AB".repeat(32),
            "02".to_owned() + &"CD".repeat(32),
        );
        assert_eq!(made, read);
        assert_eq!(checked(|network| network.keys = Some(read.clone())), Ok(()));
    }

    #[test]
    fn keys_are_left_out_never_null() {
        let mut network = Network::built_in(LOCALNET).unwrap();
        let without = serde_json::to_value(&network).unwrap();
        assert!(without.get("keys").is_none());
        assert_eq!(
            serde_json::from_value::<Network>(without.clone()).unwrap(),
            network
        );

        let mut null = without;
        null["keys"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Network>(null).is_err());

        network.keys = Some(keys());
        let with = serde_json::to_value(&network).unwrap();
        assert_eq!(serde_json::from_value::<Network>(with).unwrap(), network);
    }
}
