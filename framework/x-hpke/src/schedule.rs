//! `KeySchedule` of RFC 9180, section 5.1, in `mode_base` for the one suite, and the nonce of
//! sequence number 0 (section 5.2).

use zeroize::Zeroize;

use crate::kdf::{labeled_expand, labeled_extract};

/// The AEAD key (`Nk` = 32) and the base nonce (`Nn` = 12) of a context. It is wiped when
/// dropped.
pub struct Context {
    pub key: [u8; 32],
    pub base_nonce: [u8; 12],
}

impl Drop for Context {
    fn drop(&mut self) {
        self.key.zeroize();
        self.base_nonce.zeroize();
    }
}

/// The sequence number of the one encryption of a context.
const SEQUENCE_NUMBER: u64 = 0;

impl Context {
    /// `ComputeNonce(seq)` of section 5.2: the base nonce XOR the sequence number as a
    /// big-endian integer of the nonce's length.
    pub fn nonce(&self) -> [u8; 12] {
        let mut nonce = self.base_nonce;
        for (byte, sequence) in nonce[4..].iter_mut().zip(SEQUENCE_NUMBER.to_be_bytes()) {
            *byte ^= sequence;
        }
        nonce
    }
}

/// `suite_id` of HPKE: "HPKE" || I2OSP(kem_id, 2) || I2OSP(kdf_id, 2) || I2OSP(aead_id, 2).
pub const SUITE_ID: &[u8] = b"HPKE\x00\x20\x00\x01\x00\x03";

/// The mode byte of `mode_base`.
const MODE_BASE: u8 = 0x00;

/// `KeySchedule(mode_base, shared_secret, info, psk = "", psk_id = "")`.
pub fn key_schedule(shared_secret: &[u8; 32], info: &[u8]) -> Context {
    let psk_id_hash = labeled_extract(SUITE_ID, b"", b"psk_id_hash", b"");
    let info_hash = labeled_extract(SUITE_ID, b"", b"info_hash", info);
    let key_schedule_context = [
        &[MODE_BASE][..],
        psk_id_hash.as_bytes(),
        info_hash.as_bytes(),
    ]
    .concat();
    let secret = labeled_extract(SUITE_ID, shared_secret, b"secret", b"");
    Context {
        key: labeled_expand(&secret, SUITE_ID, b"key", &key_schedule_context),
        base_nonce: labeled_expand(&secret, SUITE_ID, b"base_nonce", &key_schedule_context),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::rfc9180::constants::{BASE_NONCE, INFO, KEY, SHARED_SECRET, bytes, hex_to_vec};

    #[test]
    fn schedules_the_key_and_nonce_of_the_rfc() {
        let context = key_schedule(&bytes(SHARED_SECRET), &hex_to_vec(INFO));
        assert_eq!(hex::encode(context.key), KEY);
        assert_eq!(hex::encode(context.base_nonce), BASE_NONCE);
        // Sequence number 0: the nonce of the first encryption in the RFC.
        assert_eq!(hex::encode(context.nonce()), BASE_NONCE);
    }
}
