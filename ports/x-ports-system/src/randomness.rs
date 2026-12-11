//! The system's randomness.

use x_core::Failure;
use x_ports::randomness::Randomness;
use x_ports::randomness::failures::RANDOMNESS_FAILED;

/// The cryptographic generator of the operating system.
pub struct SystemRandomness;

impl SystemRandomness {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SystemRandomness {
    fn default() -> Self {
        Self::new()
    }
}

impl Randomness for SystemRandomness {
    fn bytes(&self, length: usize) -> Result<Vec<u8>, Failure> {
        let mut bytes = vec![0; length];
        getrandom::fill(&mut bytes).map_err(|error| {
            RANDOMNESS_FAILED.failure(format!(
                "the system's cryptographic generator gave no bytes: {error}"
            ))
        })?;

        Ok(bytes)
    }
}
