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
const NETWORK_LIST_FIELDS: [&str; 8] = [
    "name",
    "chain_id",
    "kind",
    "rpc",
    "fee_denom",
    "gas_price",
    "gas_adjustment",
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
