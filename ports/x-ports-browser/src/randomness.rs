//! The browser's randomness: `getrandom`, the crate the system port uses too. For
//! `wasm32-unknown-unknown` its `wasm_js` feature (on this crate only, no `--cfg`) selects the
//! backend that calls `globalThis.crypto.getRandomValues`, which a window, a worker and Node
//! all have, and that cuts a long draw into calls of at most 65 536 bytes. A scope without
//! `crypto`, or a call that throws, is `randomness_failed`: `crypto` is missing as a global in
//! Node before 19, and the port answers with a failure there instead of crashing.

use x_core::Failure;
use x_ports::randomness::Randomness;
use x_ports::randomness::failures::RANDOMNESS_FAILED;

/// The cryptographic generator of the browser.
pub struct BrowserRandomness;

impl BrowserRandomness {
    pub fn new() -> Self {
        Self
    }
}

impl Default for BrowserRandomness {
    fn default() -> Self {
        Self::new()
    }
}

impl Randomness for BrowserRandomness {
    fn bytes(&self, length: usize) -> Result<Vec<u8>, Failure> {
        let mut bytes = vec![0; length];
        getrandom::fill(&mut bytes).map_err(|error| {
            RANDOMNESS_FAILED.failure(format!(
                "the browser's cryptographic generator gave no bytes: {error}"
            ))
        })?;

        Ok(bytes)
    }
}
