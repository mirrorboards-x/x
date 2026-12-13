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

    /// Every network is checked, not the first only: an invalid one in any position is refused
    /// (a mutant that checked the first alone survived).
    #[test]
    fn a_network_with_a_wrong_field_is_refused_in_any_position() {
        let localnet = localnet_json();
        let other = localnet.replace("\"localnet\"", "\"other\"");
        let wrong = other.replace("http://localhost:26657", "localhost");

        for text in [
            format!("[{localnet}, {wrong}]"),
            format!("[{localnet}, {other}, {wrong}]"),
            format!("[{wrong}, {localnet}]"),
        ] {
            let refused = networks_of_json(&text).unwrap_err();

            assert_eq!(refused.code, NETWORKS_INVALID.code, "{text}");
            assert!(refused.message.contains("rpc"), "{refused}");
        }
    }

    #[test]
    fn a_network_with_a_wrong_field_is_refused() {
        let wrong = localnet_json().replace("http://localhost:26657", "localhost");

        let refused = networks_of_json(&format!("[{wrong}]")).unwrap_err();

        assert_eq!(refused.code, NETWORKS_INVALID.code);
        assert!(refused.message.contains("rpc"), "{refused}");
    }

    #[test]
    fn the_keys_of_a_network_are_carried_and_checked_whole() {
        let mut localnet = Network::built_in(LOCALNET).unwrap();
        localnet.keys = Some(x_core::network::Keys::new(
            "http://localhost:8443".to_owned(),
            "11".repeat(32),
            format!("02{}", "aa".repeat(32)),
        ));
        let json = serde_json::to_string(&localnet).unwrap();

        assert_eq!(
            networks_of_json(&format!("[{json}]")).unwrap(),
            vec![localnet]
        );

        let short = json.replace(&"11".repeat(32), "1111");
        let refused = networks_of_json(&format!("[{short}]")).unwrap_err();
        assert_eq!(refused.code, NETWORKS_INVALID.code);
        assert!(refused.message.contains("sealing_key"), "{refused}");

        let half = json.replace("\"public_key\"", "\"public_key_\"");
        let refused = networks_of_json(&format!("[{half}]")).unwrap_err();
        assert_eq!(refused.code, NETWORKS_INVALID.code);
    }

    #[test]
    fn keys_are_left_out_and_never_null() {
        let absent = networks_of_json(&format!("[{}]", localnet_json())).unwrap();
        assert_eq!(absent[0].keys, None);

        let null = localnet_json().replacen('{', "{\"keys\": null, ", 1);
        let refused = networks_of_json(&format!("[{null}]")).unwrap_err();

        assert_eq!(refused.code, NETWORKS_INVALID.code);
    }

    /// A CA's certificate, made once for the tests of `tls_roots`.
    const CA_PEM: &str = "\
    -----BEGIN CERTIFICATE-----\n\
    MIIBbTCCARKgAwIBAgIUGq4wLAjAYoCZQleu6t4vu6O/eBYwCgYIKoZIzj0EAwIw\n\
    FDESMBAGA1UEAwwJeCB0ZXN0IENBMB4XDTI2MTIxMzA0MjUyMloXDTM2MTIxMDA0\n\
    MjUyMlowFDESMBAGA1UEAwwJeCB0ZXN0IENBMFkwEwYHKoZIzj0CAQYIKoZIzj0D\n\
    AQcDQgAEb3dp929jTaVgENXpiGUtIzVIOsak9Jjc+w86sD+46ElXgBVSlM5+ob8W\n\
    gVE2wJYT9ne76uiWbIv/JlYp4890xqNCMEAwHQYDVR0OBBYEFEmfiidTyurDLcQK\n\
    fHMQ/DfFde1sMA8GA1UdEwEB/wQFMAMBAf8wDgYDVR0PAQH/BAQDAgEGMAoGCCqG\n\
    SM49BAMCA0kAMEYCIQDjL/T1YUo1L/SKAuy0kLwgHVqiCOLmSRo29u/P5R8lXQIh\n\
    AMY+V4J5H5/wh705U167X5DmYT29Q0Ag5euiplaDWRzE\n\
    -----END CERTIFICATE-----\n";

    #[test]
    fn the_tls_roots_of_a_network_are_carried_and_checked_whole() {
        let mut localnet = Network::built_in(LOCALNET).unwrap();
        localnet.tls_roots = Some(CA_PEM.to_owned());
        let json = serde_json::to_string(&localnet).unwrap();

        assert_eq!(
            networks_of_json(&format!("[{json}]")).unwrap(),
            vec![localnet]
        );

        let wrong = json.replace("BEGIN CERTIFICATE", "BEGIN GARBAGE");
        let refused = networks_of_json(&format!("[{wrong}]")).unwrap_err();
        assert_eq!(refused.code, NETWORKS_INVALID.code);
        assert!(refused.message.contains("tls_roots"), "{refused}");

        let null = localnet_json().replacen('{', "{\"tls_roots\": null, ", 1);
        let refused = networks_of_json(&format!("[{null}]")).unwrap_err();
        assert_eq!(refused.code, NETWORKS_INVALID.code);
    }
}
