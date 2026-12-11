//! The ways a seal or an open fails.

use core::fmt;

/// Why a seal or an open did not produce a result. No variant carries data of the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The recipient's public key is a point of low order: the shared secret would be all
    /// zeros (RFC 9180, section 7.1.4).
    InvalidPublicKey,
    /// The encapsulated key is a point of low order: the shared secret would be all zeros
    /// (RFC 9180, section 7.1.4).
    InvalidEnc,
    /// The ciphertext does not open under this key, `info` and `aad`: a wrong tag, a changed
    /// ciphertext, another `info` or `aad` or another recipient.
    OpenFailed,
    /// The plaintext is longer than the AEAD seals (ChaCha20-Poly1305: 2^38 - 64 bytes).
    PlaintextTooLong,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidPublicKey => "the recipient's public key is a point of low order",
            Self::InvalidEnc => "the encapsulated key is a point of low order",
            Self::OpenFailed => "the ciphertext does not open",
            Self::PlaintextTooLong => "the plaintext is too long to seal",
        })
    }
}

impl core::error::Error for Error {}
