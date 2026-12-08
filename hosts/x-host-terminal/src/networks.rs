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
//! The file is checked whole when it is read: one wrong network, or one whose name hides a
//! built-in network or another of the file, refuses the file.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use x_core::Network;

/// The name of the file of networks in the configuration directory.
pub const NETWORKS_FILE: &str = "networks.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NetworksFile {
    #[serde(default)]
    network: Vec<Network>,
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
    let mut networks = Network::built_in_networks();

    let Some(path) = configuration_directory.map(|directory| directory.join(NETWORKS_FILE)) else {
        return Ok(networks);
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(networks),
        Err(error) => return Err(format!("{} cannot be read: {error}", path.display())),
    };

    let from_file = networks_of_file(&text, &networks)
        .map_err(|problem| format!("{}: {problem}", path.display()))?;
    networks.extend(from_file);

    Ok(networks)
}

/// The networks of a file's `text`, checked against `known` ones.
pub fn networks_of_file(text: &str, known: &[Network]) -> Result<Vec<Network>, String> {
    let file: NetworksFile = toml::from_str(text).map_err(|error| error.to_string())?;
    let mut taken: Vec<String> = known.iter().map(|network| network.name.clone()).collect();

    for network in &file.network {
        network.check()?;

        if taken.contains(&network.name) {
            return Err(format!(
                "the network `{}` is named twice, or hides a built-in network",
                network.name
            ));
        }
        taken.push(network.name.clone());
    }

    Ok(file.network)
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
        let networks = networks_of_file(DEVNET, &Network::built_in_networks()).unwrap();

        assert_eq!(networks[0].name, "devnet");
    }

    #[test]
    fn a_network_that_hides_a_built_in_one_refuses_the_file() {
        let hiding = DEVNET.replace("devnet", "localnet");

        let refused = networks_of_file(&hiding, &Network::built_in_networks()).unwrap_err();

        assert!(refused.contains("localnet"), "{refused}");
    }

    #[test]
    fn a_wrong_field_refuses_the_file() {
        let wrong = DEVNET.replace("0.025", "cheap");

        assert!(networks_of_file(&wrong, &[]).is_err());
        assert!(networks_of_file("[[network]]\nname = \"a\"\n", &[]).is_err());
    }
}
