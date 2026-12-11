//! The browser's randomness: `crypto.getRandomValues`, which a window, a worker and Node all
//! have. It fills at most 65 536 bytes a call, so a longer draw is made of several calls. A
//! scope without `crypto`, or a call that throws, is `randomness_failed`: unlike `performance`
//! for the clock, which every scope has, `crypto` is missing as a global in Node before 19, and
//! the port answers with a failure there instead of crashing.

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast as _, JsValue};
use x_core::Failure;
use x_ports::randomness::Randomness;
use x_ports::randomness::failures::RANDOMNESS_FAILED;

/// The most bytes one call of `crypto.getRandomValues` fills.
const CALL_LIMIT_BYTES: usize = 65_536;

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
        let crypto = crypto()?;
        let mut bytes = vec![0; length];

        for chunk in bytes.chunks_mut(CALL_LIMIT_BYTES) {
            // The array is a copy of the chunk's size; `getRandomValues` fills it in place.
            let array = Uint8Array::new_with_length(chunk.len() as u32);
            crypto
                .get_random_values_with_array_buffer_view(&array)
                .map_err(|error| {
                    RANDOMNESS_FAILED.failure(format!(
                        "the browser's cryptographic generator threw: {error:?}"
                    ))
                })?;
            array.copy_to(chunk);
        }

        Ok(bytes)
    }
}

/// `crypto` of the window, the worker or Node this code runs in.
fn crypto() -> Result<web_sys::Crypto, Failure> {
    js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("crypto"))
        .ok()
        .and_then(|value| value.dyn_into::<web_sys::Crypto>().ok())
        .ok_or_else(|| {
            RANDOMNESS_FAILED.failure("the global scope has no crypto.getRandomValues()")
        })
}
