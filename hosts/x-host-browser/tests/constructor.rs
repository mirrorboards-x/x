//! The page's constructor `new Engine(networks)` of the browser (decision X-10), as WASM only,
//! because a `JsError` exists only there: it refuses a network description with `tls_roots`
//! with `tls_roots_unsupported`, wherever in the array the network is, and takes the same
//! networks without them. `wasm-pack test --node hosts/x-host-browser --test constructor`, from
//! `bin/check-all.sh`.
#![cfg(target_arch = "wasm32")]

use wasm_bindgen::JsValue;
use wasm_bindgen_test::wasm_bindgen_test;
use x_core::Network;
use x_core::network::LOCALNET;
use x_host_browser::BrowserEngine;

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

fn networks(rooted_at: Option<usize>) -> String {
    let mut networks = Vec::new();
    for (index, name) in ["localnet", "second", "third"].into_iter().enumerate() {
        let mut network = Network::built_in(LOCALNET).unwrap();
        network.name = name.to_owned();
        if rooted_at == Some(index) {
            network.tls_roots = Some(CA_PEM.to_owned());
        }
        networks.push(network);
    }

    serde_json::to_string(&networks).unwrap()
}

#[wasm_bindgen_test]
fn the_constructor_refuses_a_network_with_tls_roots_wherever_it_is() {
    for position in 0..3 {
        let refused = BrowserEngine::new(&networks(Some(position)))
            .err()
            .unwrap_or_else(|| panic!("the network {position} has tls_roots and was taken"));

        let message = String::from(js_sys::Error::from(JsValue::from(refused)).message());
        assert!(message.contains("tls_roots_unsupported"), "{message}");
    }
}

#[wasm_bindgen_test]
fn the_constructor_takes_the_same_networks_without_tls_roots() {
    assert!(BrowserEngine::new(&networks(None)).is_ok());
}
