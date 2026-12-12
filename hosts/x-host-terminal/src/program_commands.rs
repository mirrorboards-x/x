//! The commands of the program itself, which are no operations (x-spec, "Terminal"): a closed
//! list, `x version`, `x completion <SHELL>` and `x network list`. No contract has them.

use clap::Command;
use clap_complete::Shell;
use serde_json::{Value, json};
use x_core::Network;

use crate::contract::ResponseShape;

pub const VERSION_WORD: &str = "version";
pub const VERSION_SENTENCE: &str = "Print the version of x";

pub const COMPLETION_WORD: &str = "completion";
pub const COMPLETION_SENTENCE: &str = "Print the completion script of a shell for x";

pub const NETWORK_WORD: &str = "network";
pub const NETWORK_SENTENCE: &str = "The networks x knows";
pub const NETWORK_LIST_SENTENCE: &str =
    "List the built-in networks and those of $XDG_CONFIG_HOME/x/networks.toml";

/// What `x version` prints: the version and the signer this x was built with.
pub fn version_text() -> String {
    let signer = if cfg!(feature = "localnet-keys") {
        " (localnet-keys)"
    } else {
        ""
    };

    format!("x {}{signer}\n", env!("CARGO_PKG_VERSION"))
}

/// The completion script of `shell` for the command line `parser`.
pub fn completion_script(parser: &Command, shell: Shell) -> Vec<u8> {
    let mut parser = parser.clone();
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut parser, "x", &mut script);

    script
}

/// The fields of a network in `x network list`, in their order.
const NETWORK_LIST_FIELDS: [&str; 9] = [
    "name",
    "chain_id",
    "kind",
    "rpc",
    "fee_denom",
    "gas_price",
    "gas_adjustment",
    "key_service",
    "source",
];

/// The answer of `x network list`, shown as a response with a main list.
pub fn network_list(networks: &[Network]) -> (Value, ResponseShape) {
    let built_in: Vec<String> = Network::built_in_networks()
        .into_iter()
        .map(|network| network.name)
        .collect();
    let listed: Vec<Value> = networks
        .iter()
        .map(|network| {
            let source = if built_in.contains(&network.name) {
                "built-in"
            } else {
                "networks.toml"
            };

            json!({
                "name": network.name,
                "chain_id": network.chain_id,
                "kind": network.kind.name(),
                "rpc": network.rpc,
                "fee_denom": network.fee_denom,
                "gas_price": network.gas_price,
                "gas_adjustment": network.gas_adjustment,
                "key_service": network.keys.as_ref().map(|keys| keys.url.as_str()),
                "source": source,
            })
        })
        .collect();

    let shape = ResponseShape {
        main_list: Some("networks".to_owned()),
        name_field: Some("name".to_owned()),
        main_list_fields: NETWORK_LIST_FIELDS
            .iter()
            .map(|field| (*field).to_owned())
            .collect(),
    };

    (json!({"networks": listed}), shape)
}

#[cfg(test)]
mod tests {
    use x_core::network::Keys;
    use x_core::network::LOCALNET;

    use super::*;

    #[test]
    fn the_list_of_networks_names_the_key_service_of_each() {
        let mut localnet = Network::built_in(LOCALNET).unwrap();
        let without = localnet.clone();
        localnet.keys = Some(Keys::new(
            "http://localhost:8443".to_owned(),
            "11".repeat(32),
            format!("02{}", "aa".repeat(32)),
        ));
        let other = Network {
            name: "other".to_owned(),
            ..without
        };

        let (response, shape) = network_list(&[localnet, other]);

        let listed = &response["networks"];
        assert_eq!(listed[0]["key_service"], "http://localhost:8443");
        assert_eq!(listed[1]["key_service"], Value::Null);
        assert!(shape.main_list_fields.contains(&"key_service".to_owned()));
        for network in listed.as_array().unwrap() {
            let mut fields: Vec<&str> = network
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            let mut expected = NETWORK_LIST_FIELDS.to_vec();
            fields.sort_unstable();
            expected.sort_unstable();
            assert_eq!(
                fields, expected,
                "no key is printed, and no field is missing"
            );
        }
    }
}
