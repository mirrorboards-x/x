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
fn the_browser_randomness_conforms_in_a_worker() {
    conformance::the_browser_randomness_conforms();
}

#[wasm_bindgen_test]
fn a_scope_without_crypto_gives_randomness_failed_in_a_worker() {
    conformance::a_scope_without_crypto_gives_randomness_failed();
}

#[wasm_bindgen_test]
fn a_getrandomvalues_that_throws_gives_randomness_failed_in_a_worker() {
    conformance::a_getrandomvalues_that_throws_gives_randomness_failed();
}

#[wasm_bindgen_test]
fn a_draw_of_no_bytes_gives_none_without_asking_crypto_in_a_worker() {
    conformance::a_draw_of_no_bytes_gives_none_without_asking_crypto();
}
