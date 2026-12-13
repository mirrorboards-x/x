//! The browser owns TLS (decision X-10): a call that carries `tls_roots` is refused with
//! `tls_roots_unsupported`, never sent with the field dropped. WASM only, under Node:
//! `wasm-pack test --node ports/x-ports-browser --test tls_roots`, from `bin/check-all.sh`.
#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::wasm_bindgen_test;
use x_core::{CallContext, CallContextOptions, Cancellation};
use x_ports::network::{HttpCommand, HttpMethod, HttpRead, Network, NetworkRead};
use x_ports_browser::{BrowserNetwork, BrowserNetworkOptions};

const ROOTS: &str = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";

/// An address that nothing listens on: a refusal that came before `fetch` never reaches it, and a
/// call that was sent would be `connection_failed`.
const ADDRESS: &str = "http://127.0.0.1:9/";

fn network() -> BrowserNetwork {
    BrowserNetwork::new(BrowserNetworkOptions::default())
}

#[wasm_bindgen_test]
async fn a_read_that_carries_tls_roots_is_refused_and_not_sent() {
    let refused = network()
        .read(HttpRead {
            method: HttpMethod::Get,
            address: ADDRESS.to_owned(),
            content_type: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
            tls_roots: Some(ROOTS.to_owned()),
        })
        .await
        .unwrap_err();

    assert_eq!(refused.code, "tls_roots_unsupported", "{refused}");
}

#[wasm_bindgen_test]
async fn a_command_that_carries_tls_roots_is_refused_and_reports_no_command_sent() {
    let context = CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: Cancellation::new(),
    });

    let refused = network()
        .command(
            &context,
            HttpCommand {
                address: ADDRESS.to_owned(),
                content_type: "application/json".to_owned(),
                headers: Vec::new(),
                body: b"{}".to_vec(),
                tls_roots: Some(ROOTS.to_owned()),
            },
        )
        .await
        .unwrap_err();

    assert_eq!(refused.code, "tls_roots_unsupported", "{refused}");
    assert!(context.effects_as_json().is_empty());
}
