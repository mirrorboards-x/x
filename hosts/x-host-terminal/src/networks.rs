//! The networks the terminal knows (decision X-10): the built-in ones and those of
//! `$XDG_CONFIG_HOME/x/networks.toml`, and the directories of its configuration and data.
//!
//! ```toml
//! [[network]]
//! name = "devnet"
//! chain_id = "aura-dev-1"
//! rpc = "https://rpc.devnet.example"
//! fee_denom = "uakt"
//! gas_price = "0.025"
//! gas_adjustment = "1.5"
//! kind = "test"
//! ```
//!
//! A `[[key_service]]` gives a network its table `keys`, also a built-in one, because the keys of
//! the localnet's key service change with every `ax up`. At most one per network, and not for a
//! network that has `keys` in its own `[[network]]`:
//!
//! ```toml
//! [[key_service]]
//! network = "localnet"
//! url = "http://localhost:8443"
//! sealing_key = "<32 bytes as hex>"
//! public_key = "<33 bytes as hex>"
//! ```
//!
//! `tls_roots` gives a network extra TLS trust roots, PEM text with at least one certificate,
//! besides the webpki roots (decision X-10); a multi-line string keeps the text readable:
//!
//! ```toml
//! tls_roots = """
//! -----BEGIN CERTIFICATE-----
//! …
//! -----END CERTIFICATE-----
//! """
//! ```
//!
//! The file is checked whole when it is read: one wrong network, or one whose name hides a
//! built-in network or another of the file, refuses the file.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use x_core::Network;
use x_core::network::Keys;

/// The name of the file of networks in the configuration directory.
pub const NETWORKS_FILE: &str = "networks.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NetworksFile {
    #[serde(default)]
    network: Vec<Network>,
    #[serde(default)]
    key_service: Vec<KeyService>,
}

/// One `[[key_service]]`: the table `keys` of the network it names.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyService {
    network: String,
    url: String,
    sealing_key: String,
    public_key: String,
}

/// `$XDG_CONFIG_HOME/x`, or `~/.config/x` without it.
pub fn configuration_directory() -> Option<PathBuf> {
    xdg_directory("XDG_CONFIG_HOME", &[".config"])
}

/// `$XDG_DATA_HOME/x`, or `~/.local/share/x` without it.
pub fn data_directory() -> Option<PathBuf> {
    xdg_directory("XDG_DATA_HOME", &[".local", "share"])
}

fn xdg_directory(variable: &str, under_home: &[&str]) -> Option<PathBuf> {
    let base = match std::env::var_os(variable).filter(|value| !value.is_empty()) {
        Some(directory) => PathBuf::from(directory),
        None => {
            let mut home = PathBuf::from(std::env::var_os("HOME")?);
            home.extend(under_home);
            home
        }
    };

    Some(base.join("x"))
}

/// The built-in networks and those of the file in `configuration_directory`, if it has one.
pub fn known_networks(configuration_directory: Option<&Path>) -> Result<Vec<Network>, String> {
    let networks = Network::built_in_networks();

    let Some(path) = configuration_directory.map(|directory| directory.join(NETWORKS_FILE)) else {
        return Ok(networks);
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(networks),
        Err(error) => return Err(format!("{} cannot be read: {error}", path.display())),
    };

    networks_of_file(&text, networks).map_err(|problem| format!("{}: {problem}", path.display()))
}

/// The `built_in` networks with the networks of a file's `text` after them, the key services of
/// the file given to the networks they name, all checked whole.
pub fn networks_of_file(text: &str, built_in: Vec<Network>) -> Result<Vec<Network>, String> {
    let file: NetworksFile = toml::from_str(text).map_err(|error| error.to_string())?;
    let mut networks = built_in;

    for network in file.network {
        network.check()?;

        if networks.iter().any(|known| known.name == network.name) {
            return Err(format!(
                "the network `{}` is named twice, or hides a built-in network",
                network.name
            ));
        }
        networks.push(network);
    }

    let mut given: Vec<&str> = Vec::new();
    for key_service in &file.key_service {
        let name = key_service.network.as_str();
        if given.contains(&name) {
            return Err(format!(
                "the network `{name}` has more than one [[key_service]]"
            ));
        }
        given.push(name);

        let network = networks
            .iter_mut()
            .find(|network| network.name == name)
            .ok_or_else(|| {
                format!("a [[key_service]] names the network `{name}`, which is unknown")
            })?;
        if network.keys.is_some() {
            return Err(format!(
                "the network `{name}` has `keys` of its own, and a [[key_service]] gives it more"
            ));
        }
        network.keys = Some(Keys::new(
            key_service.url.clone(),
            key_service.sealing_key.clone(),
            key_service.public_key.clone(),
        ));
        network.check()?;
    }

    Ok(networks)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVNET: &str = r#"
[[network]]
name = "devnet"
chain_id = "aura-dev-1"
rpc = "https://rpc.devnet.example"
fee_denom = "uakt"
gas_price = "0.025"
gas_adjustment = "1.5"
kind = "test"
"#;

    #[test]
    fn a_file_adds_its_networks() {
        let networks = networks_of_file(DEVNET, Network::built_in_networks()).unwrap();

        assert_eq!(networks[0].name, "localnet");
        assert_eq!(networks[1].name, "devnet");
        assert_eq!(networks[1].keys, None);
    }

    #[test]
    fn a_network_that_hides_a_built_in_one_refuses_the_file() {
        let hiding = DEVNET.replace("devnet", "localnet");

        let refused = networks_of_file(&hiding, Network::built_in_networks()).unwrap_err();

        assert!(refused.contains("localnet"), "{refused}");
    }

    #[test]
    fn a_wrong_field_refuses_the_file() {
        let wrong = DEVNET.replace("0.025", "cheap");

        assert!(networks_of_file(&wrong, vec![]).is_err());
        assert!(networks_of_file("[[network]]\nname = \"a\"\n", vec![]).is_err());
    }

    const KEY_SERVICE: &str = r#"
[[key_service]]
network = "localnet"
url = "http://localhost:8443"
sealing_key = "1111111111111111111111111111111111111111111111111111111111111111"
public_key = "02aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
"#;

    #[test]
    fn a_key_service_gives_the_built_in_localnet_its_keys() {
        let networks = networks_of_file(KEY_SERVICE, Network::built_in_networks()).unwrap();

        let keys = networks[0].keys.as_ref().expect("localnet has keys now");
        assert_eq!(keys.url, "http://localhost:8443");
        assert_eq!(keys.sealing_key_bytes().unwrap(), [0x11; 32]);
        assert_eq!(networks[0].name, "localnet");
        assert_eq!(networks.len(), 1);
    }

    #[test]
    fn a_key_service_gives_a_network_of_the_file_its_keys() {
        let text = format!(
            "{DEVNET}{}",
            KEY_SERVICE
                .replace("localnet", "devnet")
                .replace("http://localhost:8443", "https://keys.devnet.example")
        );

        let networks = networks_of_file(&text, Network::built_in_networks()).unwrap();

        assert_eq!(networks[0].keys, None);
        assert_eq!(
            networks[1].keys.as_ref().unwrap().url,
            "https://keys.devnet.example"
        );
    }

    #[test]
    fn a_key_service_that_breaks_a_rule_refuses_the_file() {
        let in_the_network_table = format!(
            "{}keys = {{ url = \"https://keys.example\", sealing_key = \"{}\", public_key = \"02{}\" }}\n",
            DEVNET,
            "11".repeat(32),
            "aa".repeat(32)
        );
        let devnet_key_service = |change: &dyn Fn(String) -> String| {
            format!(
                "{DEVNET}{}",
                change(
                    KEY_SERVICE
                        .replace("localnet", "devnet")
                        .replace("http://localhost:8443", "https://keys.devnet.example")
                )
            )
        };
        let cases = [
            (
                "a network nobody knows",
                KEY_SERVICE.replace("localnet", "nonet"),
                "unknown",
            ),
            (
                "a second table for one network",
                KEY_SERVICE.repeat(2),
                "more than one",
            ),
            (
                "a half table",
                KEY_SERVICE.replace("sealing_key = \"11", "sealing_key_ = \"11"),
                "sealing_key",
            ),
            (
                "a short sealing key",
                KEY_SERVICE.replace("1111", "11"),
                "sealing_key",
            ),
            (
                "a short sealing key of a network that is no local one",
                devnet_key_service(&|text| text.replace("1111", "11")),
                "sealing_key",
            ),
            (
                "a public key that is no compressed key",
                KEY_SERVICE.replace("= \"02aa", "= \"04aa"),
                "public_key",
            ),
            (
                "a public key that is no point of the curve",
                KEY_SERVICE.replace(&"aa".repeat(32), &format!("{}05", "00".repeat(31))),
                "not on the curve",
            ),
            (
                "a local network's key service elsewhere",
                KEY_SERVICE.replace("http://localhost:8443", "https://keys.example"),
                "kind `local`",
            ),
            (
                "a network that has its keys already",
                format!(
                    "{in_the_network_table}{}",
                    KEY_SERVICE.replace("localnet", "devnet")
                ),
                "of its own",
            ),
        ];
        for (what, text, word) in &cases {
            let refused = networks_of_file(text, Network::built_in_networks()).unwrap_err();
            assert!(refused.contains(word), "{what}: {refused}");
        }
    }

    #[test]
    fn the_hex_of_a_key_service_is_kept_in_lower_case() {
        let written = KEY_SERVICE.replace(&"11".repeat(32), &"AB".repeat(32));

        let networks = networks_of_file(&written, Network::built_in_networks()).unwrap();

        let keys = networks[0].keys.as_ref().unwrap();
        assert_eq!(keys.sealing_key, "ab".repeat(32));
    }

    #[test]
    fn keys_in_the_network_table_itself_are_read_and_checked() {
        let text = format!(
            "{DEVNET}keys = {{ url = \"https://keys.example\", sealing_key = \"{}\", public_key = \"02{}\" }}\n",
            "11".repeat(32),
            "aa".repeat(32)
        );

        let networks = networks_of_file(&text, vec![]).unwrap();

        assert_eq!(
            networks[0].keys.as_ref().unwrap().url,
            "https://keys.example"
        );
    }

    /// A CA's certificate as PEM text, made in the test.
    fn ca_pem() -> String {
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = rcgen::KeyPair::generate().unwrap();

        params.self_signed(&key).unwrap().pem()
    }

    #[test]
    fn tls_roots_of_the_network_table_are_read_as_a_multi_line_string_and_checked() {
        let pem = ca_pem();
        let text = format!("{DEVNET}tls_roots = \"\"\"\n{pem}\"\"\"\n");

        let networks = networks_of_file(&text, vec![]).unwrap();

        assert_eq!(networks[0].tls_roots.as_deref(), Some(pem.as_str()));
        assert_eq!(networks[0].tls_root_ders().unwrap().len(), 1);

        for wrong in ["", "not a certificate"] {
            let text = format!("{DEVNET}tls_roots = \"{wrong}\"\n");
            let refused = networks_of_file(&text, vec![]).unwrap_err();
            assert!(refused.contains("tls_roots"), "{wrong:?}: {refused}");
        }
        let unknown = format!("{DEVNET}tls_root = \"x\"\n");
        assert!(networks_of_file(&unknown, vec![]).is_err());
    }
}
