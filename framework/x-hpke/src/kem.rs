//! DHKEM(X25519, HKDF-SHA256), KEM id 0x0020 (RFC 9180, sections 4.1 and 7.1).

use curve25519_dalek::montgomery::MontgomeryPoint;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::error::Error;
use crate::kdf::{labeled_expand, labeled_extract};
use crate::key::{EncapsulatedKey, RecipientPublicKey, RecipientSecretKey};

/// `suite_id` of the KEM: "KEM" || I2OSP(0x0020, 2).
const KEM_SUITE_ID: &[u8] = b"KEM\x00\x20";

/// The shared secret of a multiplication that gave the all-zero point is rejected (RFC 9180,
/// section 7.1.4), compared in constant time.
fn diffie_hellman(secret: &[u8; 32], public: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let shared = Zeroizing::new(MontgomeryPoint(*public).mul_clamped(*secret).0);
    let is_zero = shared.as_slice().ct_eq(&[0; 32]);
    bool::from(!is_zero).then_some(shared)
}

/// `DeriveKeyPair` of RFC 9180, section 7.1.3.
pub fn derive_key_pair(ikm: &[u8; 32]) -> (RecipientSecretKey, RecipientPublicKey) {
    let prk = labeled_extract(KEM_SUITE_ID, b"", b"dkp_prk", ikm);
    let secret = Zeroizing::new(labeled_expand::<32>(&prk, KEM_SUITE_ID, b"sk", b""));
    let public = MontgomeryPoint::mul_base_clamped(*secret).0;
    (
        RecipientSecretKey::from_bytes(*secret),
        RecipientPublicKey::from_bytes(public),
    )
}

/// `ExtractAndExpand` of section 4.1.
fn extract_and_expand(dh: &[u8; 32], kem_context: &[u8]) -> [u8; 32] {
    let prk = labeled_extract(KEM_SUITE_ID, b"", b"eae_prk", dh);
    labeled_expand(&prk, KEM_SUITE_ID, b"shared_secret", kem_context)
}

/// `Encap` with the ephemeral key pair derived from `ikm_e`: the shared secret and `enc`.
pub fn encap(
    recipient: &RecipientPublicKey,
    ikm_e: &[u8; 32],
) -> Result<([u8; 32], EncapsulatedKey), Error> {
    let (secret_e, public_e) = derive_key_pair(ikm_e);
    let dh =
        diffie_hellman(secret_e.as_bytes(), recipient.as_bytes()).ok_or(Error::InvalidPublicKey)?;
    let kem_context = [public_e.as_bytes().as_slice(), recipient.as_bytes()].concat();
    let shared_secret = extract_and_expand(&dh, &kem_context);
    Ok((
        shared_secret,
        EncapsulatedKey::from_bytes(*public_e.as_bytes()),
    ))
}

/// `Decap`: the shared secret of `enc` for the recipient.
pub fn decap(enc: &EncapsulatedKey, recipient: &RecipientSecretKey) -> Result<[u8; 32], Error> {
    let dh = diffie_hellman(recipient.as_bytes(), enc.as_bytes()).ok_or(Error::InvalidEnc)?;
    let public_r = MontgomeryPoint::mul_base_clamped(*recipient.as_bytes()).0;
    let kem_context = [enc.as_bytes().as_slice(), &public_r].concat();
    Ok(extract_and_expand(&dh, &kem_context))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfc9180::constants::{
        IKM_E, IKM_R, PK_EM, PK_RM, SHARED_SECRET, SK_EM, SK_RM, bytes,
    };

    #[test]
    fn derives_the_key_pairs_of_the_rfc() {
        let (secret, public) = derive_key_pair(&bytes(IKM_E));
        assert_eq!(secret.as_bytes(), &bytes::<32>(SK_EM));
        assert_eq!(public.as_bytes(), &bytes::<32>(PK_EM));
        let (secret, public) = derive_key_pair(&bytes(IKM_R));
        assert_eq!(secret.as_bytes(), &bytes::<32>(SK_RM));
        assert_eq!(public.as_bytes(), &bytes::<32>(PK_RM));
    }

    #[test]
    fn encaps_and_decaps_the_shared_secret_of_the_rfc() {
        let (secret_r, public_r) = derive_key_pair(&bytes(IKM_R));
        let (shared_secret, enc) = encap(&public_r, &bytes(IKM_E)).unwrap();
        assert_eq!(shared_secret, bytes::<32>(SHARED_SECRET));
        assert_eq!(enc.as_bytes(), &bytes::<32>(PK_EM));
        assert_eq!(decap(&enc, &secret_r).unwrap(), bytes::<32>(SHARED_SECRET));
    }

    #[test]
    fn rejects_a_point_of_low_order() {
        let (secret, _) = derive_key_pair(&bytes(IKM_R));
        assert_eq!(
            encap(&RecipientPublicKey::from_bytes([0; 32]), &bytes(IKM_E)).unwrap_err(),
            Error::InvalidPublicKey
        );
        assert_eq!(
            decap(&EncapsulatedKey::from_bytes([0; 32]), &secret).unwrap_err(),
            Error::InvalidEnc
        );
    }
}
