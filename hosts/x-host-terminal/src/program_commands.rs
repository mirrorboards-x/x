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
const NETWORK_LIST_FIELDS: [&str; 10] = [
    "name",
    "chain_id",
    "kind",
    "rpc",
    "fee_denom",
    "gas_price",
    "gas_adjustment",
    "key_service",
    "tls_roots",
    "source",
];

/// The answer of `x network list`, shown as a response with a main list. `tls_roots` is the list
/// of the extra roots of a network, or `[]`: each is `{fingerprint, name_constraints}`, the SHA-256
/// of its DER as lower-case hex and its name constraints, `{permitted, excluded}` as lists of
/// `{type, value}`, or `null` for a root without them. The certificates are never printed. The
/// networks are the checked ones the terminal knows.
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
                "tls_roots": network
                    .tls_root_summaries()
                    .expect("a network of the terminal is checked, and so are its tls_roots"),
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
        assert!(shape.main_list_fields.contains(&"tls_roots".to_owned()));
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

    /// A CA's certificate as PEM text, with name constraints that permit only `10.0.0.1/32` and
    /// exclude every DNS name when `constrained` is set.
    fn ca_pem(constrained: bool) -> String {
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        if constrained {
            params.name_constraints = Some(rcgen::NameConstraints {
                permitted_subtrees: vec![rcgen::GeneralSubtree::IpAddress(
                    rcgen::CidrSubnet::from_v4_prefix([10, 0, 0, 1], 32),
                )],
                excluded_subtrees: vec![rcgen::GeneralSubtree::DnsName(String::new())],
            });
        }
        let key = rcgen::KeyPair::generate().unwrap();

        params.self_signed(&key).unwrap().pem()
    }

    #[test]
    fn the_list_of_networks_shows_tls_roots_with_their_name_constraints_never_the_certificates() {
        let constrained = ca_pem(true);
        let plain_root = ca_pem(false);
        let mut rooted = Network::built_in(LOCALNET).unwrap();
        rooted.tls_roots = Some(format!("{constrained}\n{plain_root}"));
        let plain = Network {
            name: "plain".to_owned(),
            tls_roots: None,
            ..rooted.clone()
        };

        let (response, shape) = network_list(&[rooted.clone(), plain]);

        let fingerprints = rooted.tls_root_fingerprints().unwrap();
        assert_eq!(fingerprints.len(), 2);
        assert_eq!(
            response["networks"][0]["tls_roots"],
            json!([
                {
                    "fingerprint": fingerprints[0],
                    "name_constraints": {
                        "permitted": [{"type": "ip_address", "value": "10.0.0.1/32"}],
                        "excluded": [{"type": "dns_name", "value": ""}],
                    },
                },
                {"fingerprint": fingerprints[1], "name_constraints": null},
            ])
        );
        assert_eq!(response["networks"][1]["tls_roots"], json!([]));
        assert!(shape.main_list_fields.contains(&"tls_roots".to_owned()));
        let printed = response.to_string();
        assert!(!printed.contains("BEGIN CERTIFICATE"), "{printed}");
    }

    /// The default text of `x network list` shows the roots of a network: one line for each, with
    /// its fingerprint and its constraints, or `no name constraints`; a network without roots
    /// shows none.
    #[test]
    fn the_text_of_the_list_shows_each_root_on_a_line_with_its_constraints() {
        use crate::show::{OutputFormat, write_response};

        let constrained = ca_pem(true);
        let plain_root = ca_pem(false);
        let mut rooted = Network::built_in(LOCALNET).unwrap();
        rooted.tls_roots = Some(format!("{constrained}\n{plain_root}"));
        let plain = Network {
            name: "plain".to_owned(),
            tls_roots: None,
            ..rooted.clone()
        };
        let fingerprints = rooted.tls_root_fingerprints().unwrap();
        let (response, shape) = network_list(&[rooted, plain]);

        let mut out = Vec::new();
        write_response(&mut out, &response, &shape, OutputFormat::Text).unwrap();
        let text = String::from_utf8(out).unwrap();

        let line_of = |fingerprint: &str| {
            let lines: Vec<&str> = text
                .lines()
                .filter(|line| line.contains(fingerprint))
                .collect();
            assert_eq!(
                lines.len(),
                1,
                "one line for the root {fingerprint}: {text}"
            );
            lines[0]
        };
        let constrained_line = line_of(&fingerprints[0]);
        assert!(
            constrained_line.contains("permitted: [\"ip_address\" \"10.0.0.1/32\"]"),
            "{text}"
        );
        assert!(
            constrained_line.contains("excluded: [\"dns_name\" \"\"]"),
            "{text}"
        );
        assert!(
            line_of(&fingerprints[1]).contains("no name constraints"),
            "{text}"
        );
        assert_eq!(text.matches("tls_roots:").count(), 1, "{text}");
        assert!(!text.contains("BEGIN CERTIFICATE"), "{text}");
    }

    /// A root whose constraints only exclude shows `excluded` and no empty `permitted`, and the
    /// text of a constraint is shown quoted and escaped, so what looks like a separator in it
    /// is part of the text.
    #[test]
    fn a_root_that_only_excludes_shows_only_what_it_excludes_and_its_text_quoted() {
        use crate::show::{OutputFormat, write_response};

        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.name_constraints = Some(rcgen::NameConstraints {
            permitted_subtrees: vec![],
            excluded_subtrees: vec![rcgen::GeneralSubtree::DnsName(
                "]; permitted: [\"x\\".to_owned(),
            )],
        });
        let key = rcgen::KeyPair::generate().unwrap();
        let mut rooted = Network::built_in(LOCALNET).unwrap();
        rooted.tls_roots = Some(params.self_signed(&key).unwrap().pem());
        let (response, shape) = network_list(&[rooted]);

        let mut out = Vec::new();
        write_response(&mut out, &response, &shape, OutputFormat::Text).unwrap();
        let text = String::from_utf8(out).unwrap();

        let line = text.lines().find(|line| line.contains("excluded")).unwrap();
        assert!(
            line.ends_with("excluded: [\"dns_name\" \"]; permitted: [\\\"x\\\\\"]"),
            "{text}"
        );
        assert!(!line.contains("permitted: []"), "{text}");
        assert_eq!(text.matches("permitted").count(), 1, "{text}");
    }
}
