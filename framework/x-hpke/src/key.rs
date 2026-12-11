//! The keys of the suite: X25519 keys and the encapsulated key are 32 bytes each (`Nsk`, `Npk`
//! and `Nenc` of RFC 9180, section 7.1).

use core::fmt;

use zeroize::Zeroize;

/// The length of every key of the suite, in bytes.
pub const KEY_LENGTH: usize = 32;

/// A recipient's public key (`pkRm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecipientPublicKey([u8; KEY_LENGTH]);

impl RecipientPublicKey {
    pub fn from_bytes(bytes: [u8; KEY_LENGTH]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LENGTH] {
        &self.0
    }
}

/// The encapsulated key a sender gives with a ciphertext (`enc`, the sender's ephemeral public
/// key).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncapsulatedKey([u8; KEY_LENGTH]);

impl EncapsulatedKey {
    pub fn from_bytes(bytes: [u8; KEY_LENGTH]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LENGTH] {
        &self.0
    }
}

/// A recipient's secret key (`skRm`). It is wiped when dropped and its `Debug` shows nothing.
pub struct RecipientSecretKey([u8; KEY_LENGTH]);

impl RecipientSecretKey {
    pub fn from_bytes(bytes: [u8; KEY_LENGTH]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LENGTH] {
        &self.0
    }
}

impl fmt::Debug for RecipientSecretKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RecipientSecretKey(..)")
    }
}

impl Drop for RecipientSecretKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// The 32 bytes `ikmE` an ephemeral key pair is derived from, secret and good for one [`seal`]
/// (RFC 9180, section 7.1.3). It is neither `Copy` nor `Clone` and [`seal`] takes it by value, so
/// a seed cannot be used twice. A caller draws the bytes from the randomness port. It is wiped
/// when dropped and its `Debug` shows nothing.
///
/// One seal with a seed compiles; this example keeps the names of the one below honest, since
/// stable rustdoc does not check the error code of a `compile_fail` example:
///
/// ```
/// use x_hpke::{EphemeralSeed, derive_key_pair, seal};
///
/// let (_, public) = derive_key_pair(&[1; 32]);
/// let seed = EphemeralSeed::from_bytes([2; 32]);
/// let _ = seal(&public, b"", b"", b"one", seed);
/// ```
///
/// Using a seed for a second seal does not compile:
///
/// ```compile_fail,E0382
/// use x_hpke::{EphemeralSeed, derive_key_pair, seal};
///
/// let (_, public) = derive_key_pair(&[1; 32]);
/// let seed = EphemeralSeed::from_bytes([2; 32]);
/// let _ = seal(&public, b"", b"", b"one", seed);
/// let _ = seal(&public, b"", b"", b"two", seed);
/// ```
///
/// [`seal`]: crate::seal
pub struct EphemeralSeed([u8; KEY_LENGTH]);

impl EphemeralSeed {
    pub fn from_bytes(bytes: [u8; KEY_LENGTH]) -> Self {
        Self(bytes)
    }

    pub(crate) fn as_bytes(&self) -> &[u8; KEY_LENGTH] {
        &self.0
    }
}

impl fmt::Debug for EphemeralSeed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("EphemeralSeed(..)")
    }
}

impl Drop for EphemeralSeed {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
