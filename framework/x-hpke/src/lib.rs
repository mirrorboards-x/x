//! HPKE (RFC 9180) in base mode with the one suite x speaks: KEM 0x0020 DHKEM(X25519,
//! HKDF-SHA256), KDF 0x0001 HKDF-SHA256, AEAD 0x0003 ChaCha20-Poly1305, one [`seal`] or [`open`]
//! with sequence number 0. It is the suite of XS-28 and of `SealedValue` (SE-6). It lies in the
//! framework (decision X-5), where the routers and every host take it.
//!
//! The crate is pure computation: no port, no randomness of its own, no state. The caller gives
//! the 32 bytes the ephemeral key pair is derived from as an [`EphemeralSeed`], which a caller
//! draws from the randomness port, so sealing is deterministic given the seed. A seed is used for
//! one seal and kept secret.
//!
//! HPKE is built here over RustCrypto primitives and not taken from rust-hpke (which the tests use
//! as an independent check): x needs one exact suite, a seal that is deterministic given a seed
//! drawn from the randomness port, and no RNG trait in its API.
//!
//! This crate runs on every host, the browser included (decision X-8).

#![forbid(unsafe_code)]

pub mod error;
pub mod key;

mod kdf;
mod kem;
mod schedule;

#[cfg(test)]
#[path = "../tests/rfc9180/mod.rs"]
mod rfc9180;

use chacha20poly1305::ChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use zeroize::Zeroizing;

pub use error::Error;
pub use key::{EncapsulatedKey, EphemeralSeed, KEY_LENGTH, RecipientPublicKey, RecipientSecretKey};

/// `DeriveKeyPair` of RFC 9180, section 7.1.3: the key pair of a recipient from 32 bytes of
/// input keying material.
pub fn derive_key_pair(ikm: &[u8; KEY_LENGTH]) -> (RecipientSecretKey, RecipientPublicKey) {
    kem::derive_key_pair(ikm)
}

/// `Seal` in `mode_base` with sequence number 0: encrypts `plaintext` to `recipient_public`
/// and returns `enc` with the ciphertext (the tag is its last 16 bytes). `info` and `aad` are
/// bound to the ciphertext; `ikm_e` derives the ephemeral key pair and is consumed.
pub fn seal(
    recipient_public: &RecipientPublicKey,
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
    ikm_e: EphemeralSeed,
) -> Result<(EncapsulatedKey, Vec<u8>), Error> {
    let (shared_secret, enc) = kem::encap(recipient_public, ikm_e.as_bytes())?;
    let shared_secret = Zeroizing::new(shared_secret);
    let context = schedule::key_schedule(&shared_secret, info);
    let ciphertext = ChaCha20Poly1305::new((&context.key).into())
        .encrypt(
            (&context.nonce()).into(),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| Error::PlaintextTooLong)?;
    Ok((enc, ciphertext))
}

/// `Open` in `mode_base` with sequence number 0: the plaintext of `ciphertext` sealed to the
/// recipient with the same `info` and `aad`.
pub fn open(
    recipient_secret: &RecipientSecretKey,
    enc: &EncapsulatedKey,
    info: &[u8],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, Error> {
    let shared_secret = Zeroizing::new(kem::decap(enc, recipient_secret)?);
    let context = schedule::key_schedule(&shared_secret, info);
    ChaCha20Poly1305::new((&context.key).into())
        .decrypt(
            (&context.nonce()).into(),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| Error::OpenFailed)
}
