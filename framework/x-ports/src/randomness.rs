//! The randomness port: random bytes from the host's cryptographic generator, never from the
//! system directly (decisions X-8 and X-35). It is synchronous and waits for nothing. Tests use
//! a seeded generator, so a scenario with randomness gives the same result natively and in WASM.
//! The port's failures are in [`failures`].

pub mod failures;

use x_core::Failure;

pub trait Randomness: Send + Sync {
    /// `length` random bytes, exactly: none for 0. A generator that fails gives no bytes at all,
    /// `randomness_failed`, and never bytes made up in its place.
    fn bytes(&self, length: usize) -> Result<Vec<u8>, Failure>;
}
