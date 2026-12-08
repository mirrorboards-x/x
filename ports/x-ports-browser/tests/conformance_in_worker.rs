//! The browser's ports pass the conformance suites in a dedicated worker, where the engine of a
//! page runs, in headless Chrome (decision X-18, T-4): `bin/test-browser-conformance.sh`.
#![cfg(target_arch = "wasm32")]

mod conformance;

use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_dedicated_worker);

#[wasm_bindgen_test]
fn the_browser_clock_conforms_in_a_worker() {
    conformance::the_browser_clock_conforms();
}

#[wasm_bindgen_test]
async fn the_browser_network_conforms_in_a_worker() {
    conformance::the_browser_network_conforms().await;
}

#[wasm_bindgen_test]
async fn the_browser_network_follows_no_redirect_in_a_worker() {
    conformance::the_browser_network_follows_no_redirect().await;
}
