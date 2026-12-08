//! The networks a page or an app gives at the engine's start (x-spec, "Sieci"): a JSON array of
//! network descriptions, the fields of [`Network`]. The engine adds none of its own: no network
//! is a default, the built-in `localnet` included.

use x_core::{Failure, Network};

use crate::failures::NETWORKS_INVALID;

/// The networks of `text`, each checked whole, their names distinct.
pub fn networks_of_json(text: &str) -> Result<Vec<Network>, Failure> {
    let networks: Vec<Network> = serde_json::from_str(text).map_err(|error| {
        NETWORKS_INVALID.failure(format!(
            "the networks are no JSON array of network descriptions: {error}"
        ))
    })?;

    for (position, network) in networks.iter().enumerate() {
        network
            .check()
            .map_err(|problem| NETWORKS_INVALID.failure(problem))?;

        let is_named_before = networks[..position]
            .iter()
            .any(|earlier| earlier.name == network.name);
        if is_named_before {
            return Err(
                NETWORKS_INVALID.failure(format!("two networks are named `{}`", network.name))
            );
        }
    }

    Ok(networks)
}

#[cfg(test)]
mod tests {
    use x_core::network::LOCALNET;

    use super::*;

    fn localnet_json() -> String {
        serde_json::to_string(&Network::built_in(LOCALNET).unwrap()).unwrap()
    }

    #[test]
    fn the_networks_of_a_page_are_read_whole() {
        let networks = networks_of_json(&format!("[{}]", localnet_json())).unwrap();

        assert_eq!(networks, Network::built_in_networks());
    }

    #[test]
    fn two_networks_of_one_name_are_refused() {
        let localnet = localnet_json();

        let refused = networks_of_json(&format!("[{localnet}, {localnet}]")).unwrap_err();

        assert_eq!(refused.code, NETWORKS_INVALID.code);
        assert!(refused.message.contains("two networks"), "{refused}");
    }

    #[test]
    fn a_network_with_a_wrong_field_is_refused() {
        let wrong = localnet_json().replace("http://localhost:26657", "localhost");

        let refused = networks_of_json(&format!("[{wrong}]")).unwrap_err();

        assert_eq!(refused.code, NETWORKS_INVALID.code);
        assert!(refused.message.contains("rpc"), "{refused}");
    }
}
