//! `LabeledExtract` and `LabeledExpand` of RFC 9180, section 4, over HKDF-SHA256.

use hkdf::{Hkdf, HkdfExtract};
use sha2::Sha256;
use zeroize::Zeroize;

/// The label prefix of every labeled extract and expand (RFC 9180, section 4).
const VERSION_LABEL: &[u8] = b"HPKE-v1";

/// The pseudorandom key of an extract, ready to expand. It is wiped when dropped.
pub struct Prk {
    bytes: [u8; 32],
    hkdf: Hkdf<Sha256>,
}

impl Prk {
    /// The bytes of the key: `LabeledExtract` itself is the value of `psk_id_hash` and
    /// `info_hash` in the key schedule.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.bytes
    }
}

impl Drop for Prk {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

/// `LabeledExtract(salt, label, ikm)`; the labeled input is fed in parts, never joined.
pub fn labeled_extract(suite_id: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]) -> Prk {
    let mut extract = HkdfExtract::<Sha256>::new(Some(salt));
    for part in [VERSION_LABEL, suite_id, label, ikm] {
        extract.input_ikm(part);
    }
    let (bytes, hkdf) = extract.finalize();
    Prk {
        bytes: bytes.into(),
        hkdf,
    }
}

/// `LabeledExpand(prk, label, info, L)` with `L` = `LENGTH`.
pub fn labeled_expand<const LENGTH: usize>(
    prk: &Prk,
    suite_id: &[u8],
    label: &[u8],
    info: &[u8],
) -> [u8; LENGTH] {
    // The two bytes of `L` and HKDF's limit of 255 blocks of 32 bytes, checked at compile time.
    const { assert!(LENGTH <= u16::MAX as usize && LENGTH <= 255 * 32) };
    let length = (LENGTH as u16).to_be_bytes();
    let mut output = [0; LENGTH];
    prk.hkdf
        .expand_multi_info(
            &[&length, VERSION_LABEL, suite_id, label, info],
            &mut output,
        )
        .expect("the length of the expansion is checked at compile time");
    output
}
