//! A generator the test seeds: the same seed gives the same bytes, so a scenario with
//! randomness always gives the same result.

use std::sync::{Mutex, PoisonError};

use sha2::{Digest, Sha256};
use x_core::Failure;
use x_ports::randomness::Randomness;

/// The bytes of a SHA-256 block.
const BLOCK_BYTES: usize = 32;

/// A generator whose bytes are one stream fixed by the seed: byte `n` of the stream is byte
/// `n % 32` of `SHA-256(seed as 8 bytes, big-endian || n / 32 as 8 bytes, big-endian)`. Every
/// draw continues the stream where the last one ended, so the bytes do not depend on how the
/// stream is cut into draws.
pub struct SeededRandomness {
    seed: u64,
    position: Mutex<u64>,
}

impl SeededRandomness {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            position: Mutex::new(0),
        }
    }

    fn block(&self, index: u64) -> [u8; BLOCK_BYTES] {
        Sha256::new()
            .chain_update(self.seed.to_be_bytes())
            .chain_update(index.to_be_bytes())
            .finalize()
            .into()
    }
}

impl Randomness for SeededRandomness {
    fn bytes(&self, length: usize) -> Result<Vec<u8>, Failure> {
        let mut position = self.position.lock().unwrap_or_else(PoisonError::into_inner);
        let start = *position;
        *position += length as u64;
        drop(position);

        let mut bytes = Vec::with_capacity(length);
        let mut index = start / BLOCK_BYTES as u64;
        let mut skipped = (start % BLOCK_BYTES as u64) as usize;
        while bytes.len() < length {
            let block = self.block(index);
            let wanted = (length - bytes.len()).min(BLOCK_BYTES - skipped);
            bytes.extend_from_slice(&block[skipped..skipped + wanted]);
            skipped = 0;
            index += 1;
        }

        Ok(bytes)
    }
}
